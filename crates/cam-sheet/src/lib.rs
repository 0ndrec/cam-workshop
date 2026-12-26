//! Tool sheets: a project's setups, operations and tools on A4 pages, for
//! the machine.
//!
//! A sheet is an HTML page made from a template (`MiniJinja`: the Jinja2
//! syntax) and the project's data in the index, [`SheetData`]. A Chromium
//! browser — Microsoft Edge, which Windows 10 and 11 have, or Chrome —
//! prints it to PDF without a window ([`save`]); without one the HTML is
//! saved, and prints from any browser.
//!
//! The built-in template ([`BUILTIN_TEMPLATE`]) is A4 portrait. A copy of it
//! can be changed freely; `docs/tool-sheet-template.md` lists what a
//! template can use.

mod options;
mod print;

use std::backtrace::Backtrace;
use std::fmt;
use std::time::Duration;

use base64::Engine;
use cam_core::fmt::{fmt_box, fmt_hms, fmt_kind, fmt_number, parse_hms};
use cam_core::tool_kind::ToolKind;
use cam_db::{OperationRow, ProjectDetails, ToolRow};
use serde::Serialize;

pub use options::{Sections, SheetOptions, ToolColumn};
pub use print::{Output, browser, default_folder, file_name, save};

/// The built-in template: A4 portrait.
pub const BUILTIN_TEMPLATE: &str = include_str!("../templates/tool-sheet.html");

macro_rules! tool_drawings {
    ($($slug:literal),* $(,)?) => {
        /// The side-view drawing of every tool kind (SVG, `currentColor`
        /// strokes), by [`ToolKind::slug`]: the ones the application shows.
        const DRAWINGS: &[(&str, &str)] = &[
            $(($slug, include_str!(concat!("../../../assets/tools/", $slug, ".svg"))),)*
        ];
    };
}

tool_drawings!(
    "end-mill",
    "bull-nose",
    "ball-nose",
    "face-mill",
    "slot-mill",
    "dovetail",
    "taper-mill",
    "chamfer-mill",
    "drill",
    "spot-drill",
    "center-drill",
    "reamer",
    "tap",
    "thread-mill",
    "boring",
    "engraving",
    "other",
);

/// The drawing of a tool kind as inline SVG markup (strokes in the text
/// colour), for `{{ t.icon|safe }}` in a template.
#[must_use]
pub fn tool_drawing(kind: ToolKind) -> &'static str {
    DRAWINGS
        .iter()
        .find(|(slug, _)| *slug == kind.slug())
        .or_else(|| DRAWINGS.last())
        .map_or("", |(_, svg)| svg.trim())
}

/// Name of the setup of operations the CAM tree does not list.
const NOT_IN_TREE: &str = "Not in the CAM tree";

/// Why there is no sheet.
#[derive(Debug)]
pub struct SheetError {
    reason: Reason,
    backtrace: Backtrace,
}

#[derive(Debug, thiserror::Error)]
enum Reason {
    #[error("template, {0}")]
    Template(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("the browser did not write the PDF within {} s", .0.as_secs())]
    Timeout(Duration),
}

impl SheetError {
    pub(crate) fn timeout(limit: Duration) -> Self {
        Reason::Timeout(limit).into()
    }

    /// The template has a mistake or cannot be read; the message says where.
    #[must_use]
    pub fn is_template(&self) -> bool {
        matches!(self.reason, Reason::Template(_))
    }

    /// The browser took too long to print.
    #[must_use]
    pub fn is_timeout(&self) -> bool {
        matches!(self.reason, Reason::Timeout(_))
    }

    /// Where it happened, with `RUST_BACKTRACE` set. The message leaves it
    /// out, as it is shown to people.
    #[must_use]
    pub fn backtrace(&self) -> &Backtrace {
        &self.backtrace
    }
}

impl fmt::Display for SheetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.reason.fmt(f)
    }
}

impl std::error::Error for SheetError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.reason.source()
    }
}

impl From<Reason> for SheetError {
    fn from(reason: Reason) -> Self {
        Self {
            reason,
            backtrace: Backtrace::capture(),
        }
    }
}

impl From<std::io::Error> for SheetError {
    fn from(e: std::io::Error) -> Self {
        Reason::from(e).into()
    }
}

impl From<minijinja::Error> for SheetError {
    fn from(e: minijinja::Error) -> Self {
        let place = e.line().map_or_default(|l| format!("line {l}: "));
        let detail = e.detail().map_or_default(|d| format!(" ({d})"));
        Reason::Template(format!("{place}{}{detail}", e.kind())).into()
    }
}

/// Everything a template can use.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SheetData {
    /// What the sheet calls itself.
    pub title: String,
    /// Shop name from the settings (may be empty).
    pub shop: String,
    /// When the sheet was made: `2026-11-21 15:30`.
    pub generated: String,
    /// Which sections to show.
    pub show: Sections,
    /// What the boxes to sign are for.
    pub signatures: Vec<String>,
    /// The project.
    pub project: ProjectInfo,
    /// Tool table columns, in order.
    pub columns: Vec<ColumnInfo>,
    /// Its tools.
    pub tools: Vec<ToolInfo>,
    /// Its operations, by setup.
    pub setups: Vec<SetupInfo>,
    /// The finished part as a PNG `data:` URI; empty without a model.
    pub picture: String,
    /// The drawing of every tool kind (inline SVG), by slug: `icons.drill`,
    /// `icons["end-mill"]`.
    pub icons: std::collections::BTreeMap<&'static str, &'static str>,
    /// The tool column the built-in template draws the icons in: `type`, or
    /// `number` when the type is not shown.
    pub icon_column: &'static str,
}

/// Values of the project; empty strings where unknown.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ProjectInfo {
    /// Its name.
    pub name: String,
    /// Path of its file or folder.
    pub path: String,
    /// The customer.
    pub customer: String,
    /// The machine it is made for.
    pub machine: String,
    /// The post-processor of its programs.
    pub post_processor: String,
    /// The material of the stock.
    pub material: String,
    /// The stock type a rule found and/or its size: `50 × 40 × 30.5 mm`.
    pub stock: String,
    /// Size of the finished part: `40 × 35 × 29 mm`.
    pub part_size: String,
    /// `mm` or `inch`.
    pub units: String,
    /// The CAM system's name and version.
    pub cam: String,
    /// The same, under the name earlier templates use.
    pub solidcam: String,
    /// `5 (AB)`.
    pub axes: String,
    /// `2024-05-06 07:08`.
    pub modified: String,
    /// Where the CAD model was when the project was saved.
    pub model_path: String,
    /// `1:50:25`, or `≥ 0:12:30` when some operations have no time.
    pub cycle: String,
    /// `10 of 141 operations timed`, when some have no time.
    pub cycle_note: String,
    /// How many operations it has.
    pub operation_count: usize,
    /// How many tools the sheet lists.
    pub tool_count: usize,
    /// How many setups it has.
    pub setup_count: usize,
    /// The setups by name; empty when the project does not say.
    pub setup_names: Vec<String>,
}

/// A column of the tool table.
#[derive(Debug, Clone, Serialize)]
pub struct ColumnInfo {
    /// Its name in the settings.
    pub key: &'static str,
    /// Its heading.
    pub label: &'static str,
    /// Its values are numbers, to be aligned to the right.
    pub numeric: bool,
}

/// A tool; empty strings where a value is unknown.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ToolInfo {
    /// Its number.
    pub number: i64,
    /// `T5`.
    pub label: String,
    /// The cutter type, or the kind read from the name.
    pub kind: String,
    /// The kind's slug (`bull-nose`) and drawing (inline SVG).
    pub kind_slug: &'static str,
    /// The drawing of the kind (inline SVG).
    pub icon: &'static str,
    /// Diameter.
    pub diameter: String,
    /// Corner radius.
    pub radius: String,
    /// Its name.
    pub name: String,
    /// Holder.
    pub holder: String,
    /// Cutting length (CL).
    pub cut_length: String,
    /// Outside holder length (OHL).
    pub stick_out: String,
    /// How many operations use it.
    pub uses: String,
    /// Number of flutes.
    pub flutes: String,
    /// The values of [`SheetData::columns`], in order.
    pub cells: Vec<String>,
}

/// A setup and its operations.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SetupInfo {
    /// Empty when the project has one setup the CAM tree does not name.
    pub name: String,
    /// How many operations it has.
    pub count: usize,
    /// Their time, marked `≥` when some have none.
    pub time: String,
    /// Its operations, in order.
    pub operations: Vec<OperationInfo>,
}

/// An operation; empty strings where a value is unknown.
#[derive(Debug, Clone, Default, Serialize)]
pub struct OperationInfo {
    /// 1, 2, … through the whole project.
    pub number: usize,
    /// Its name in the CAM tree.
    pub name: String,
    /// Its type, as the post names it.
    pub kind: String,
    /// `T5`.
    pub tool: String,
    /// The drawing of the tool's kind (inline SVG); empty when the tool is
    /// not in the tool list.
    pub icon: &'static str,
    /// Its time: `0:02:18`.
    pub time: String,
}

fn number(value: Option<f64>) -> String {
    value.map_or_default(|v| fmt_number(v, 2))
}

/// Time of `ops`: the sum of the known times, marked `≥` when some are not.
fn time_of<'a>(ops: impl IntoIterator<Item = &'a OperationRow>) -> (String, usize, usize) {
    let (mut seconds, mut timed, mut total) = (0, 0, 0);
    for op in ops {
        total += 1;
        if let Some(s) = parse_hms(&op.time_total) {
            seconds += s;
            timed += 1;
        }
    }
    let time = match timed {
        0 => String::new(),
        n if n < total => format!("≥ {}", fmt_hms(seconds)),
        _ => fmt_hms(seconds),
    };
    (time, timed, total)
}

fn tool_info(t: &ToolRow, columns: &[ToolColumn]) -> ToolInfo {
    let tool_kind = ToolKind::of(&t.tool_type, &t.name);
    let kind = if t.tool_type.trim().is_empty() {
        tool_kind.label().to_string()
    } else {
        t.tool_type.clone()
    };
    let mut info = ToolInfo {
        number: t.tool_number,
        label: format!("T{}", t.tool_number),
        kind,
        kind_slug: tool_kind.slug(),
        icon: tool_drawing(tool_kind),
        diameter: t
            .diameter
            .filter(|d| *d > 0.0)
            .map_or_default(|d| fmt_number(d, 3)),
        radius: number(t.corner_radius.filter(|r| *r > 0.0)),
        name: t.name.clone(),
        holder: t.holder.clone(),
        cut_length: number(t.cutting_length),
        stick_out: number(t.stick_out),
        uses: t.uses.map_or_default(|n| n.to_string()),
        flutes: t
            .flutes
            .filter(|f| *f > 0)
            .map_or_default(|f| f.to_string()),
        cells: Vec::new(),
    };
    info.cells = columns
        .iter()
        .map(|c| match c {
            ToolColumn::Number => info.label.clone(),
            ToolColumn::Type => info.kind.clone(),
            ToolColumn::Diameter => info.diameter.clone(),
            ToolColumn::Radius => info.radius.clone(),
            ToolColumn::Name => info.name.clone(),
            ToolColumn::CutLength => info.cut_length.clone(),
            ToolColumn::StickOut => info.stick_out.clone(),
            ToolColumn::Uses => info.uses.clone(),
            ToolColumn::Flutes => info.flutes.clone(),
            ToolColumn::Holder => info.holder.clone(),
            ToolColumn::Check => String::new(),
        })
        .collect();
    info
}

/// The operations by setup: runs of the same one, in the order of the CAM tree.
fn setups(tools: &[ToolRow], operations: &[OperationRow]) -> Vec<SetupInfo> {
    let mut setups: Vec<SetupInfo> = Vec::new();
    let mut start = 0;
    while start < operations.len() {
        let setup = &operations[start].setup;
        let end = operations[start..]
            .iter()
            .position(|o| o.setup != *setup)
            .map_or(operations.len(), |n| start + n);
        let ops = &operations[start..end];
        setups.push(SetupInfo {
            name: match setup.as_str() {
                // The CAM tree comes first: what stands before its first name
                // is in it, what follows its last one is not.
                "" if start > 0 => NOT_IN_TREE.to_string(),
                name => name.to_string(),
            },
            count: ops.len(),
            time: time_of(ops).0,
            operations: ops
                .iter()
                .enumerate()
                .map(|(i, o)| OperationInfo {
                    number: start + i + 1,
                    name: o.job_name.clone(),
                    kind: fmt_kind(&o.kind),
                    tool: o.tool_number.map_or_default(|t| format!("T{t}")),
                    // Two tools of one number (`M.TAB` allows it): an
                    // operation names the number only, so no drawing.
                    icon: match o.tool_number.map(|n| {
                        tools
                            .iter()
                            .filter(|t| t.tool_number == n)
                            .collect::<Vec<_>>()
                    }) {
                        Some(same) if same.len() == 1 => {
                            tool_drawing(ToolKind::of(&same[0].tool_type, &same[0].name))
                        }
                        _ => "",
                    },
                    time: o.time_total.clone(),
                })
                .collect(),
        });
        start = end;
    }
    setups
}

/// What the sheet says about the project itself.
fn project_info(
    details: &ProjectDetails,
    operations: &[OperationRow],
    tool_count: usize,
) -> ProjectInfo {
    let r = &details.row;
    let units = details.units.as_str();
    let stock_size = details.stock_size.map(|s| fmt_box(s, units));
    let stock = match (r.raw_stock_type.trim(), stock_size) {
        ("", Some(size)) => size,
        (kind, Some(size)) => format!("{kind} · {size}"),
        (kind, None) => kind.to_string(),
    };
    let axes = match r.axes {
        Some(n) if !details.rotary_axes.is_empty() => format!("{n} ({})", details.rotary_axes),
        Some(n) => n.to_string(),
        None => String::new(),
    };
    let (cycle, timed, total) = time_of(operations);
    ProjectInfo {
        name: r.project_name.clone(),
        path: r.file_path.clone(),
        customer: r.customer.clone(),
        machine: r.machine.clone(),
        post_processor: r.post_processor.clone(),
        material: r.material.clone(),
        stock,
        part_size: details.part_size.map_or_default(|s| fmt_box(s, units)),
        units: details.units.clone(),
        cam: r.cam_version.clone(),
        solidcam: r.cam_version.clone(),
        axes,
        modified: r
            .modified_date
            .get(..16)
            .unwrap_or(&r.modified_date)
            .replace('T', " "),
        model_path: details.model_path.clone(),
        cycle,
        cycle_note: if timed > 0 && timed < total {
            format!("{timed} of {total} operations timed")
        } else {
            String::new()
        },
        operation_count: operations.len(),
        tool_count,
        setup_count: details.setups.len(),
        setup_names: details.setups.clone(),
    }
}

/// The data of a project's sheet. `picture` is a PNG of the part (see
/// [`picture`]); `generated` the time to print on it.
#[must_use]
pub fn build(
    details: &ProjectDetails,
    tools: &[ToolRow],
    operations: &[OperationRow],
    options: &SheetOptions,
    picture: Option<&[u8]>,
    generated: &str,
) -> SheetData {
    let uses_known = tools.iter().any(|t| t.uses.is_some());
    let shown: Vec<&ToolRow> = tools
        .iter()
        .filter(|t| !(options.used_tools_only && uses_known && t.uses == Some(0)))
        .collect();
    // Columns no tool has a value for are left out (lengths in archives,
    // which have no tool library); the number, the name and the check box
    // always stay.
    let columns: Vec<ToolColumn> = options
        .tool_columns
        .iter()
        .copied()
        .filter(|c| {
            matches!(c, ToolColumn::Number | ToolColumn::Name | ToolColumn::Check)
                || shown
                    .iter()
                    .any(|t| !tool_info(t, &[*c]).cells[0].is_empty())
        })
        .collect();

    SheetData {
        title: match options.title.trim() {
            "" => SheetOptions::default().title,
            title => title.to_string(),
        },
        signatures: options.signers.clone(),
        shop: options.shop.trim().to_string(),
        generated: generated.to_string(),
        show: options.sections,
        project: project_info(details, operations, shown.len()),
        columns: columns
            .iter()
            .map(|c| ColumnInfo {
                key: c.key(),
                label: c.label(),
                numeric: c.numeric(),
            })
            .collect(),
        tools: shown.iter().map(|t| tool_info(t, &columns)).collect(),
        setups: setups(tools, operations),
        icons: ToolKind::ALL
            .iter()
            .map(|k| (k.slug(), tool_drawing(*k)))
            .collect(),
        icon_column: if columns.contains(&ToolColumn::Type)
            || !columns.contains(&ToolColumn::Number)
        {
            "type"
        } else {
            "number"
        },
        picture: picture.map_or_default(|png| {
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(png)
            )
        }),
    }
}

/// An isometric picture of the part in `stl`, as PNG, for the sheet.
#[must_use]
pub fn picture(stl: &[u8]) -> Option<Vec<u8>> {
    const WIDTH: u32 = 900;
    const HEIGHT: u32 = 600;
    let mesh = cam_mesh::Mesh::from_stl(stl).ok()?;
    let frame = cam_mesh::render(
        &mesh,
        &cam_mesh::View::default(),
        &cam_mesh::Palette::default(),
        WIDTH,
        HEIGHT,
    );
    let mut rgba = frame.bgra;
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let image = image::RgbaImage::from_raw(frame.width, frame.height, rgba)?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

/// The page: `template` (`MiniJinja`, HTML-escaped) filled with `data`.
///
/// # Errors
///
/// If the template has a mistake.
pub fn render(template: &str, data: &SheetData) -> Result<String, SheetError> {
    let mut env = minijinja::Environment::new();
    env.set_auto_escape_callback(|_| minijinja::AutoEscape::Html);
    env.add_template("sheet.html", template)?;
    Ok(env
        .get_template("sheet.html")?
        .render(minijinja::value::Serde(data))?)
}

/// The template the options name, or the built-in one.
///
/// # Errors
///
/// If the user's own template cannot be read.
pub fn template(options: &SheetOptions) -> Result<String, SheetError> {
    let path = options.template.trim();
    if path.is_empty() {
        return Ok(BUILTIN_TEMPLATE.to_string());
    }
    std::fs::read_to_string(path)
        .map_err(|e| Reason::Template(format!("cannot read {path}: {e}")).into())
}

#[cfg(test)]
mod tests {
    use cam_db::ProjectRow;

    use super::*;

    fn sample() -> (ProjectDetails, Vec<ToolRow>, Vec<OperationRow>) {
        let details = ProjectDetails {
            row: ProjectRow {
                project_name: "S100000001-00".into(),
                file_path: r"D:\Jobs\S100000001-00".into(),
                machine: "DOOSAN DNM-4500".into(),
                material: "Alloy Steels_200BHN-93HRB".into(),
                axes: Some(3),
                modified_date: "2024-05-06T07:08:09".into(),
                ..ProjectRow::default()
            },
            units: "mm".into(),
            stock_size: Some([50.0, 40.0, 30.5]),
            setups: vec!["Setup".into(), "SIDE 2".into()],
            ..ProjectDetails::default()
        };
        let tool = |n: i64, uses: i64| ToolRow {
            tool_number: n,
            diameter: Some(12.0),
            tool_type: "END MILL".into(),
            name: format!("FINISH 12 <{n}>"),
            cutting_length: Some(24.0),
            stick_out: Some(35.0),
            uses: Some(uses),
            min_z: Some(-29.5),
            ..ToolRow::default()
        };
        let op = |setup: &str, name: &str, time: &str, tool: i64| OperationRow {
            setup: setup.into(),
            job_name: name.into(),
            time_total: time.into(),
            kind: "SPIRAL-POCKET".into(),
            tool_number: Some(tool),
            min_z: Some(-12.0),
            spindle: Some(2122),
            ..OperationRow::default()
        };
        (
            details,
            vec![tool(1, 2), tool(16, 0)],
            vec![
                op("Setup", "ROUGH_contour", "0:01:00", 1),
                op("Setup", "FIN_contour", "", 1),
                op("SIDE 2", "CHAMFER_contour5", "0:00:30", 1),
            ],
        )
    }

    #[test]
    fn data_of_a_project() {
        let (details, tools, ops) = sample();
        let data = build(
            &details,
            &tools,
            &ops,
            &SheetOptions::default(),
            None,
            "now",
        );
        assert_eq!(data.project.stock, "50 × 40 × 30.5 mm");
        assert_eq!(data.project.cycle, "≥ 0:01:30");
        assert_eq!(data.project.cycle_note, "2 of 3 operations timed");
        assert_eq!(data.project.setup_count, 2);
        assert_eq!(data.tools.len(), 1, "T16 is used by no operation");
        let t = &data.tools[0];
        assert_eq!(t.cells[..3], ["T1", "END MILL", "12"]);
        assert_eq!(data.columns.len(), t.cells.len());
        let names: Vec<&str> = data.setups.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Setup", "SIDE 2"]);
        let op = &data.setups[1].operations[0];
        assert_eq!(
            (op.number, op.kind.as_str(), op.tool.as_str()),
            (3, "Spiral pocket", "T1")
        );
        // Depths and speeds are of the posted programs, which can be older
        // than the operations: the sheet has neither.
        let html = render(BUILTIN_TEMPLATE, &data).unwrap();
        for absent in ["Min Z", "RPM", "-29.5", "-12", "2122"] {
            assert!(!html.contains(absent), "{absent}");
        }
    }

    /// Two tools numbered 20: both are listed; the operations of T20 get
    /// no drawing, which could be either's.
    #[test]
    fn tools_sharing_a_number() {
        let (details, mut tools, mut ops) = sample();
        let mut drill = tools[0].clone();
        drill.tool_type = "DRILL".into();
        drill.name = "DRILL_4.2".into();
        tools[0].tool_number = 20;
        drill.tool_number = 20;
        tools.push(drill);
        for op in &mut ops {
            op.tool_number = Some(20);
        }
        let data = build(
            &details,
            &tools,
            &ops,
            &SheetOptions::default(),
            None,
            "now",
        );
        let listed: Vec<&str> = data.tools.iter().map(|t| t.cells[0].as_str()).collect();
        assert_eq!(listed, ["T20", "T20"]);
        assert!(
            data.setups[0]
                .operations
                .iter()
                .all(|o| o.icon.is_empty() && o.tool == "T20")
        );
    }

    #[test]
    fn empty_columns_are_left_out() {
        let (details, mut tools, ops) = sample();
        for t in &mut tools {
            t.cutting_length = None;
            t.stick_out = None;
        }
        let data = build(
            &details,
            &tools,
            &ops,
            &SheetOptions::default(),
            None,
            "now",
        );
        let keys: Vec<&str> = data.columns.iter().map(|c| c.key).collect();
        assert!(!keys.contains(&"cut_length") && !keys.contains(&"stick_out"));
        assert!(!keys.contains(&"holder"), "no tool has a holder");
        assert!(keys.contains(&"number") && keys.contains(&"check"));
        assert_eq!(data.tools[0].cells.len(), keys.len());
    }

    #[test]
    fn builtin_template_renders_and_escapes() {
        let (details, tools, ops) = sample();
        let mut options = SheetOptions {
            shop: "ACME <Tools>".into(),
            used_tools_only: false,
            ..SheetOptions::default()
        };
        let data = build(
            &details,
            &tools,
            &ops,
            &options,
            Some(b"png"),
            "2026-11-21 15:30",
        );
        let html = render(BUILTIN_TEMPLATE, &data).unwrap();
        assert!(html.contains("size: A4 portrait"), "an A4 portrait page");
        assert!(html.contains("S100000001-00"));
        assert!(html.contains("ACME &lt;Tools&gt;"), "values are escaped");
        assert!(
            html.contains("FINISH 12 &lt;16&gt;"),
            "every tool when asked"
        );
        assert!(html.contains("SIDE 2"));
        assert!(html.contains("data:image/png;base64,cG5n"));
        assert!(html.contains("Alloy Steels_200BHN-93HRB"));

        assert!(html.contains("<h2>Operations</h2>"));

        // Sections can be left out.
        options.sections.picture = false;
        options.sections.notes = false;
        options.sections.operations = false;
        let data = build(&details, &tools, &ops, &options, Some(b"png"), "now");
        let html = render(BUILTIN_TEMPLATE, &data).unwrap();
        assert!(!html.contains("data:image/png"));
        assert!(!html.contains("class=\"notes\""));
        assert!(!html.contains("<h2>Operations</h2>"), "no operation list");
        assert!(html.contains("<h2>Tools</h2>"));
    }

    #[test]
    fn every_kind_has_a_drawing() {
        for kind in ToolKind::ALL {
            let svg = tool_drawing(kind);
            assert!(
                svg.starts_with("<svg") && svg.contains("currentColor"),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn icons_next_to_tool_types() {
        let (details, tools, ops) = sample();
        let mut options = SheetOptions::default();
        let data = build(&details, &tools, &ops, &options, None, "now");
        assert_eq!(data.tools[0].kind_slug, "end-mill");
        assert!(data.setups[0].operations[0].icon.starts_with("<svg"));
        assert_eq!(data.icons.len(), ToolKind::ALL.len());
        assert_eq!(data.icon_column, "type");
        let html = render(BUILTIN_TEMPLATE, &data).unwrap();
        // One drawing per tool row and per operation of a known tool.
        let drawings = html.matches("<span class=\"icon\"><svg").count();
        assert_eq!(drawings, data.tools.len() + ops.len(), "{html}");

        // Without the type column the drawing goes next to the number.
        options.set_column(ToolColumn::Type, false);
        let data = build(&details, &tools, &ops, &options, None, "now");
        assert_eq!(data.icon_column, "number");
        assert!(
            render(BUILTIN_TEMPLATE, &data)
                .unwrap()
                .contains("<span class=\"icon\"><svg")
        );

        options.sections.icons = false;
        let data = build(&details, &tools, &ops, &options, None, "now");
        assert!(!render(BUILTIN_TEMPLATE, &data).unwrap().contains("<svg"));
    }

    #[test]
    fn names_of_the_setups() {
        let (mut details, tools, ops) = sample();
        let html = |details: &ProjectDetails, summary: bool, setups: bool| {
            let mut options = SheetOptions::default();
            options.sections.summary = summary;
            options.sections.setups = setups;
            let data = build(details, &tools, &ops, &options, None, "now");
            render(BUILTIN_TEMPLATE, &data).unwrap()
        };
        let count = "<tr><th>Setups</th><td>2</td></tr>";
        let names = "<tr><th>Setups</th><td><div>Setup</div><div>SIDE 2</div></td></tr>";
        let (off, on) = (html(&details, true, false), html(&details, true, true));
        assert!(off.contains(count) && !off.contains(names));
        assert!(on.contains(names) && !on.contains(count));
        // Without the rest of the summary too.
        let alone = html(&details, false, true);
        assert!(alone.contains(names) && !alone.contains("<th>Machine</th>"));
        assert!(!html(&details, false, false).contains(r#"class="facts""#));
        // A project that does not say: no line, neither names nor a number.
        details.setups.clear();
        assert!(!html(&details, true, true).contains("<th>Setups</th>"));
        assert!(!html(&details, true, false).contains("<th>Setups</th>"));
        assert!(!html(&details, false, true).contains(r#"class="facts""#));
        // Settings saved before the option.
        let old: SheetOptions = serde_json::from_str(r#"{"sections":{"notes":false}}"#).unwrap();
        assert!(!old.sections.setups && old.sections.summary);
    }

    /// Operations before the first name of the CAM tree are in it; those after
    /// the last one, without a name, are not.
    #[test]
    fn groups_of_operations() {
        let (details, tools, _) = sample();
        let op = |setup: &str| OperationRow {
            setup: setup.into(),
            ..OperationRow::default()
        };
        let names = |ops: &[OperationRow]| -> Vec<String> {
            let data = build(&details, &tools, ops, &SheetOptions::default(), None, "now");
            data.setups.into_iter().map(|s| s.name).collect()
        };
        assert_eq!(names(&[op(""), op("TURNED OVER")]), ["", "TURNED OVER"]);
        assert_eq!(names(&[op("Setup"), op("")]), ["Setup", NOT_IN_TREE]);
        assert_eq!(names(&[op(""), op("")]), [""]);
    }

    /// The title and the boxes to sign are the shop's; without a title the
    /// sheet has the usual one.
    #[test]
    fn title_and_boxes_from_the_settings() {
        let (details, tools, ops) = sample();
        let html = |title: &str, signers: &[&str]| {
            let options = SheetOptions {
                title: title.into(),
                signers: signers
                    .iter()
                    .map(std::string::ToString::to_string)
                    .collect(),
                ..SheetOptions::default()
            };
            let data = build(&details, &tools, &ops, &options, None, "now");
            render(BUILTIN_TEMPLATE, &data).unwrap()
        };
        let own = html("Setup card", &["Setter", "Quality & date"]);
        assert!(own.contains("Setup card") && !own.contains("Tool sheet"));
        assert!(own.contains("<div>Setter</div><div>Quality &amp; date</div>"));
        assert!(!own.contains("Programmer"));
        assert!(html(" ", &[]).contains("Tool sheet"));
        // Options saved before these existed keep the sheet as it was.
        let old: SheetOptions = serde_json::from_str(r#"{"shop":"ACME"}"#).unwrap();
        assert_eq!(old.signers, SheetOptions::default().signers);
        assert_eq!(old.title, "Tool sheet");
    }

    /// The legend example of docs/tool-sheet-template.md works.
    #[test]
    fn documented_icon_examples_render() {
        let (details, tools, ops) = sample();
        let options = SheetOptions {
            used_tools_only: false,
            ..SheetOptions::default()
        };
        let data = build(&details, &tools, &ops, &options, None, "now");
        let legend = render(
            "{% for slug in tools|map(attribute=\"kind_slug\")|unique %}{{ slug }};{% endfor %}             {{ icons[\"end-mill\"]|safe }}|{{ icons.drill|safe }}",
            &data,
        )
        .unwrap();
        assert!(legend.starts_with("end-mill;"), "{legend}");
        assert_eq!(legend.matches("<svg").count(), 2);
    }

    #[test]
    fn template_errors_say_where() {
        let data = SheetData::default();
        let err = render("<p>{{ project.name }</p>", &data).unwrap_err();
        assert!(err.to_string().contains("line 1"), "{err}");
        let missing = template(&SheetOptions {
            template: r"Z:\nowhere\sheet.html".into(),
            ..SheetOptions::default()
        });
        missing.unwrap_err();
    }

    #[test]
    fn picture_of_a_cube() {
        // Two triangles of a square are enough for a picture.
        let mut stl = vec![0u8; 80];
        stl.extend(2u32.to_le_bytes());
        for tri in [
            [[0f32, 0., 0.], [10., 0., 0.], [10., 10., 0.]],
            [[0., 0., 0.], [10., 10., 0.], [0., 10., 0.]],
        ] {
            stl.extend([0u8; 12]);
            for v in tri {
                stl.extend(v.iter().flat_map(|c| c.to_le_bytes()));
            }
            stl.extend([0, 0]);
        }
        let png = picture(&stl).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert_eq!(picture(b"not a mesh"), None);
    }
}
