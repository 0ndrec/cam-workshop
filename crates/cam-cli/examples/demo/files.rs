//! The files of a project, laid out as SolidCAM writes them
//! (`docs/file-formats.md`).
//!
//! They hold what CAM-workshop reads and nothing else: SolidCAM itself cannot
//! open them.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::Path;
use std::time::SystemTime;

use anyhow::Result;
use cam_core::fmt::fmt_hms;

use crate::mesh::Point3;
use crate::parts::{Layout, Operation, Part, TOOLS, Tool};

/// Feed the lengths of the tool paths are reckoned with, in mm/s.
const FEED: u32 = 14;

/// The tool in a pocket.
fn tool_in(part: &Part, pocket: u32) -> &'static Tool {
    let swapped = part.swaps.iter().find(|(at, _)| *at == pocket);
    let number = swapped.map_or(pocket, |(_, tool)| *tool);
    &TOOLS[number as usize - 1]
}

/// The pockets a project uses, with the number of operations.
fn pockets(part: &Part) -> Vec<(u32, u32)> {
    let mut used: Vec<(u32, u32)> = Vec::new();
    for op in operations(part) {
        match used.iter_mut().find(|(pocket, _)| *pocket == op.tool) {
            Some((_, count)) => *count += 1,
            None => used.push((op.tool, 1)),
        }
    }
    used.sort_unstable();
    used
}

fn operations(part: &Part) -> impl Iterator<Item = Operation> {
    part.shape
        .setups()
        .iter()
        .flat_map(|(_, operations)| operations.iter().copied())
}

/// Write the project into `folder`, changed at `modified`.
pub fn write(part: &Part, folder: &Path, modified: SystemTime) -> Result<()> {
    let files = contents(part);
    match part.layout {
        Layout::Archive => {
            let path = folder.join(format!("{}.prz", part.name));
            let mut zip = zip::ZipWriter::new(File::create(&path)?);
            let options = zip::write::SimpleFileOptions::default();
            for (name, bytes) in files {
                zip.start_file(name, options)?;
                zip.write_all(&bytes)?;
            }
            zip.finish()?.set_modified(modified)?;
        }
        Layout::Folder => {
            fs::create_dir_all(folder.join(part.name))?;
            for (name, bytes) in files {
                let mut file = File::create(folder.join(name))?;
                file.write_all(&bytes)?;
                file.set_modified(modified)?;
            }
        }
    }
    Ok(())
}

/// Every file of the project, by its path beside the part file.
fn contents(part: &Part) -> Vec<(String, Vec<u8>)> {
    let name = part.name;
    let inside = |file: &str| format!("{name}/{file}");
    let mesh = part.shape.mesh();
    let bounds = mesh.bounds();
    let mut files = vec![
        (format!("{name}.PRT"), part_file(part)),
        (
            inside("Version.info"),
            format!("SolidWorks\r\n{}\r\n", version(part)).into_bytes(),
        ),
        (
            inside(&format!("{name}.set")),
            format!("Stock: {}\r\n", part.stock).into_bytes(),
        ),
        (
            inside(&format!("{}.TAP", part.number())),
            program(part, bounds).into_bytes(),
        ),
        (inside("target.STL"), mesh.to_stl()),
        (inside("stock.FST"), stock(bounds)),
    ];
    for (id, op) in (1..).zip(operations(part)) {
        let file = inside(&format!("JA{id:05}.dat.xml"));
        files.push((file, operation_file(part, op, bounds).into_bytes()));
    }
    files.push(match part.layout {
        Layout::Archive => (inside("M.TAB"), tool_table(part)),
        Layout::Folder => (inside("ToolTable.tlp"), tool_library(part).into_bytes()),
    });
    files
}

/// Older projects are of older versions.
fn version(part: &Part) -> &'static str {
    match part.days {
        0..25 => "SolidCAM 2024 SP3",
        25..50 => "SolidCAM 2023 SP2",
        _ => "SolidCAM 2022 SP4",
    }
}

/// A text with its length before it and a NUL after it.
fn text(value: &str) -> Vec<u8> {
    let length = u32::try_from(value.len() + 1).expect("a short text");
    let mut bytes = length.to_le_bytes().to_vec();
    bytes.extend(value.as_bytes());
    bytes.push(0);
    bytes
}

fn field(key: u32, value: &str) -> Vec<u8> {
    let mut bytes = key.to_le_bytes().to_vec();
    bytes.extend(text(value));
    bytes
}

/// The part file: the CAM tree, the machine, the model, the material, units.
fn part_file(part: &Part) -> Vec<u8> {
    let mut b = b"CT32.\0\x02\0\x22\0\0\0\x05\0\0\0".to_vec();
    b.resize(0x32, 0);
    b.extend(text(part.name));
    b.extend([0; 20]);
    let setups = part.shape.setups();
    let items = setups.len() * 2 + operations(part).count();
    b.extend(u32::try_from(items).expect("a few items").to_le_bytes());
    let mut id = 0;
    for (number, (setup, operations)) in setups.iter().enumerate() {
        // A line the programmer typed names the setup below it.
        let line = |code: u8| [1, 0, 0, 0, 0, 0, code, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        b.extend(text(setup));
        b.extend(line(0x7e));
        b.extend(text(&format!("Setup_{number}")));
        b.extend(line(0x83));
        for op in *operations {
            id += 1;
            b.extend(text(op.name));
            b.extend(text(&format!("JA{id:05}")));
            b.extend([0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
    }
    b.extend([0xff; 4]);
    b.extend([0; 12]);
    b.extend(field(22, part.post));
    b.extend([0; 8]);
    b.extend(field(159, "SLDPRT"));
    let model = format!(r"S:\Models\{}\{}.SLDPRT", part.folder, part.name);
    b.extend(field(106, &model));
    b.extend([0; 8]);
    b.extend(field(10691, part.material));
    b.extend(field(10634, r"C:\SolidCAM2024\Tables\Metric\Templates"));
    b
}

/// The tool table of archives (`M.TAB`).
#[expect(
    clippy::cast_possible_truncation,
    reason = "the file holds single precision"
)]
fn tool_table(part: &Part) -> Vec<u8> {
    let mut b = b"CT32.\0\x02\0".to_vec();
    b.extend(field(11001, part.post));
    for (pocket, uses) in pockets(part) {
        let tool = tool_in(part, pocket);
        b.extend(302_u32.to_le_bytes());
        b.extend(303_u32.to_le_bytes());
        b.extend(pocket.to_le_bytes());
        b.extend(field(305, tool.name));
        b.extend(field(429, tool.holder));
        for (key, value) in [
            (321_u32, tool.diameter),
            (322, tool.radius),
            (327, tool.stick_out),
            (432, tool.total),
            (433, tool.cutting),
        ] {
            b.extend(key.to_le_bytes());
            b.extend((value as f32).to_le_bytes());
        }
        b.extend(field(402, tool.kind));
        // One more than the operations that use it.
        for value in [10472, 4, uses + 1] {
            b.extend(value.to_le_bytes());
        }
    }
    b
}

/// The tool library of project folders (`ToolTable.tlp`).
fn tool_library(part: &Part) -> String {
    let mut xml = format!(
        "<!--xml version=\"1.0\" encoding=\"ISO-8859-1\"-->\n\
         <ToolsItemsManager Istoolkit=\"1\" Machine=\"{}\">\n<Components>\n",
        part.post
    );
    for (pocket, _) in pockets(part) {
        let t = tool_in(part, pocket);
        let _ = writeln!(
            xml,
            "<CompTool ToolNumber=\"{pocket}\" LoadedOnDeviceId=\"1\"><Components>\
             <CompTool Name=\"{}\"><Components><CompTool Name=\"{}\" Description=\"{}\">\
             <Shape NumFlutes=\"{}\"><LenParams><D Val=\"{}\"/><R Val=\"{}\"/><CL Val=\"{}\"/>\
             <TL Val=\"{}\"/></LenParams></Shape><Mounting><MountingPos z=\"{}\"/></Mounting>\
             </CompTool></Components></CompTool></Components></CompTool>",
            t.holder,
            t.kind,
            t.name,
            t.flutes,
            t.diameter,
            t.radius,
            t.cutting,
            t.total,
            t.total - t.stick_out,
        );
    }
    xml.push_str("</Components>\n</ToolsItemsManager>\n");
    xml
}

fn seconds(part: &Part, op: Operation) -> u32 {
    op.seconds * part.effort / 100
}

/// Time, length and extent of an operation (`JA00001.dat.xml`).
fn operation_file(part: &Part, op: Operation, [low, high]: [Point3; 2]) -> String {
    let time = seconds(part, op);
    let moving = time * 4 / 5;
    format!(
        "<?xml version=\"1.0\"?>\n<Operation>\n<JobName>{}</JobName>\n<Time>{}</Time>\n\
         <Length>{}</Length>\n<TimeXY>{}</TimeXY>\n<LengthXY>{}</LengthXY>\n\
         <Bx0>{:.2}</Bx0><By0>{:.2}</By0><Bz0>{:.2}</Bz0>\n\
         <Bx1>{:.2}</Bx1><By1>{:.2}</By1><Bz1>{:.2}</Bz1>\n</Operation>\n",
        op.name,
        fmt_hms(time.into()),
        time * FEED,
        fmt_hms(moving.into()),
        moving * FEED,
        low[0],
        low[1],
        op.z,
        high[0],
        high[1],
        25.0,
    )
}

/// The posted program: the tools, then each operation after its tool change.
fn program(part: &Part, [low, high]: [Point3; 2]) -> String {
    let mut nc = format!("%\nO{} ({})\n", part.number(), part.name.to_uppercase());
    for (pocket, _) in pockets(part) {
        let t = tool_in(part, pocket);
        let _ = writeln!(
            nc,
            "( TOOL-{pocket} D{} R{}. {} )",
            t.diameter, t.radius, t.name
        );
    }
    nc.push_str("G17 G40 G49 G80 G90\n");
    let mut line = 1;
    let mut loaded = 0;
    for (turn, (setup, operations)) in (0..).zip(part.shape.setups()) {
        let _ = writeln!(nc, "({setup})");
        if part.post.ends_with("4X") {
            let _ = writeln!(nc, "G0 A{}.", turn * 90);
        }
        for op in *operations {
            if op.tool != loaded {
                let _ = writeln!(nc, "N{line} T{} M6", op.tool);
                loaded = op.tool;
            }
            let dashes = "-".repeat(28);
            let name = op.name.replace('_', "-");
            let _ = writeln!(nc, "({dashes})\n({name} - {})\n({dashes})", op.kind);
            let turned = matches!(op.kind, "MULTIBLADE" | "SWARF" | "SIM-5X");
            let rotary = if turned { " B-32.5 C118.4" } else { "" };
            let _ = writeln!(
                nc,
                "G0 G54 X{:.3} Y{:.3} S{} M3\nG43 H{} Z25. M8\nG0 Z2.\nG1 Z{:.3} F400.\n\
                 G1 X{:.3} F850.{rotary}\nG1 Y{:.3}\nG0 Z25.\nM9",
                low[0],
                low[1],
                tool_in(part, op.tool).spindle,
                op.tool,
                op.z,
                high[0],
                high[1],
            );
            line += 1;
        }
    }
    nc.push_str("G91 G28 Z0.\nG90\nM30\n%\n");
    nc
}

/// The box of the stock: the part and a little more.
fn stock([low, high]: [Point3; 2]) -> Vec<u8> {
    let more = low.map(|v| (v - 2.0).floor()).into_iter();
    more.chain(high.map(|v| (v + 2.0).ceil()))
        .flat_map(f64::to_le_bytes)
        .collect()
}

/// A program somebody wrote by hand for the lathe.
pub fn turned(name: &str, bore: u32, length: u32) -> String {
    format!(
        "%\nO2000 ({name})\n(FROM BAR, WRITTEN AT THE MACHINE)\nG21 G40 G80 G99\n\
         N1 T0101 (FACE AND TURN)\nG96 S180 M3\nG0 X50. Z2.\nG1 Z-{length}. F0.2\nG0 X100. Z100.\n\
         N2 T0303 (BORE {bore})\nG97 S900 M3\nG0 X{bore}. Z2.\nG1 Z-{length}. F0.12\nG0 Z100.\nM30\n%\n"
    )
}
