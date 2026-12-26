//! Reading one SolidCAM project: a `.prz` archive or a project folder.
//!
//! The file list is classified in a single pass; only files that carry
//! metadata are read, and each at most once:
//!
//! | Read fully | Only listed (name + size) |
//! |---|---|
//! | `Version.info`, `*.ctl`, `*.set`, `CheckPnt.txt`, `GemTInf.gtg` | CAD/SolidWorks files, `JA#####` folders |
//! | the part file `<project>.PRT` (next to a project folder) | `*.TAG`, GEM files beyond the first 20 |
//! | `ToolTable.tlp`, `M.TAB`, `*.dat.xml`, programs (`*.TAP`, `*.NC`, as the settings say) | |
//! | `stock.FST`, `target.FST` (first 48 bytes used); `target.stl` without `target.FST` | |
//! | first 20 GEM files (strings for field patterns) | |
//!
//! Operations come from three places, merged by name: the part file's CAM
//! tree (every operation, in order, with its setup), the `*.dat.xml` files
//! (time, length, extent) and the posted programs (type, tool, depth, speed).
//!
//! See `docs/file-formats.md` for the formats.

mod gcode;
mod geometry;
mod part;
mod tables;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use cam_core::extract::{ExtractError, ExtractOptions, FieldPatterns, ReadOptions, iso_local};
use cam_core::model::{
    CamProject, GemData, GemKind, OperationData, TagData, ToolData, ToolpathData, file_name,
};
use cam_core::patterns::PatternSet;
use cam_core::source::{Entry, Source};
use cam_core::text::{self, Letters};
pub use gcode::{ToolWords, parse_tool_comment};

/// Whether a folder with these files is a project: it has `Version.info`, or
/// `CheckPnt.txt` + `GemTInf.gtg`, or a `.ctl` + a `.set` file.
pub(crate) fn is_project_dir(names: &[String]) -> bool {
    let has = |name: &str| names.iter().any(|n| n == name);
    let has_ext = |ext: &str| names.iter().any(|n| n.ends_with(ext));
    has("version.info")
        || (has("checkpnt.txt") && has("gemtinf.gtg"))
        || (has_ext(".ctl") && has_ext(".set"))
}

/// Version of the reading rules ([`CamAdapter::extractor_version`](cam_core::adapter::CamAdapter::extractor_version)).
///
/// 2: the part file (CAM tree, material, model path, units), operations of
/// the posted programs, tool lengths, stock and part sizes.
/// 3: the tool table of archives (`M.TAB`): every tool, with OHL and CL.
/// 4: the machine from `M.TAB`'s machine field (no longer a tool name that
/// looked like one); in archives holding several projects, the files of the
/// project's own folder.
/// 5: the part file's material only when it is an iMachining material; no
/// geometry name (`contour8`) as a machine, material or stock type.
/// 6: the part file's machine, model path, material and units read by their
/// field keys, not by their place in the file.
/// 7: only the tools of the kit: no tool on no device (`ToolTable.tlp`), none
/// nothing refers to (`M.TAB`), none only the programs name; `M.TAB`'s count
/// of the operations each tool is used in.
/// 8: `M.TAB`'s unused tools are back, its counts read either way they are
/// written, tools sharing a number kept when used; an operation's tool from
/// its operation file when no program names it; no placeholder (`0`) as
/// the machine; a project folder's own tool table before a copy's in a
/// sub-folder.
/// 9: text that is not Unicode in the letters of the settings, or those of
/// Windows, in every file (programs and tables too); the program files the
/// settings name.
/// 10: the setups by name, apart from dividing lines of the CAM tree; the
/// tool of operations whose name ends with a dot, posted as sub-programs.
pub(crate) const EXTRACTOR_VERSION: u32 = 10;

/// GEM files whose readable strings feed the field patterns.
const GEM_STRING_FILES: usize = 20;
const GEM_STRINGS_PER_FILE: usize = 20;

/// Entries of interest, found in one pass over the file list.
#[derive(Default)]
struct Entries<'e> {
    version: Option<&'e Entry>,
    control: Option<&'e Entry>,
    settings: Option<&'e Entry>,
    checkpoint: Option<&'e Entry>,
    gem_info: Option<&'e Entry>,
    tool_table: Option<&'e Entry>,
    any_tlp: Option<&'e Entry>,
    m_tab: Option<&'e Entry>,
    /// `*.PRT` files: the SolidCAM part file, or CAD parts of other systems.
    parts: Vec<&'e Entry>,
    stock: Option<&'e Entry>,
    target: Option<&'e Entry>,
    target_fct: Option<&'e Entry>,
    target_stl: Option<&'e Entry>,
    operations: Vec<&'e Entry>,
    /// Operation files (`JA00001`, no extension), by name in upper case.
    operation_files: BTreeMap<String, &'e Entry>,
    programs: Vec<&'e Entry>,
    gems: Vec<&'e Entry>,
}

/// Keep, of the files of one kind, the one that belongs to the project: at
/// the root (a project folder's own files) or in a folder named like the
/// project, else the least nested, else the first. Archives and folders
/// sometimes hold other projects (an assembly's parts, a backup copy) in
/// sub-folders, each with its own `M.TAB`, `ToolTable.tlp`…
fn prefer<'e>(slot: &mut Option<&'e Entry>, entry: &'e Entry, project: &str) {
    let rank = |e: &Entry| {
        let folder = e.path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let own = folder.is_empty()
            || folder
                .rsplit('/')
                .next()
                .is_some_and(|f| f.eq_ignore_ascii_case(project));
        (!own, e.path.matches('/').count())
    };
    match slot {
        Some(current) if rank(current) <= rank(entry) => {}
        _ => *slot = Some(entry),
    }
}

/// Classify every file, and record the ones that need no reading directly
/// on the project (CAD lists, target.stl, JA folders, GEM/TAG listings).
fn classify<'e>(entries: &'e [Entry], p: &mut CamProject, options: &ReadOptions) -> Entries<'e> {
    let mut f = Entries::default();
    let project = p.project_name.clone();
    let mut ja_folders = BTreeSet::new();
    for entry in entries {
        let name = file_name(&entry.path);
        // Office/SolidWorks lock files (`~$part.SLDPRT`) are not project data.
        if name.starts_with("~$") {
            continue;
        }
        for segment in entry.path.split('/').filter(|s| is_ja_folder(s)) {
            if !ja_folders.contains(segment) {
                ja_folders.insert(segment.to_string());
            }
        }
        let lower = name.to_ascii_lowercase();
        let ext = lower.rsplit_once('.').map_or("", |(_, ext)| ext);
        match ext {
            "sldprt" | "sldasm" | "slddrw" => {
                p.solidworks_files.push(entry.path.clone());
                p.cad_files.push(entry.path.clone());
            }
            "step" | "stp" | "x_t" | "prt" | "stl" => p.cad_files.push(entry.path.clone()),
            _ => {}
        }
        if lower == "target.stl" {
            prefer(&mut f.target_stl, entry, &project);
        }
        match ext {
            "prt" => f.parts.push(entry),
            "fst" if lower == "stock.fst" => prefer(&mut f.stock, entry, &project),
            "fst" if lower == "target.fst" => prefer(&mut f.target, entry, &project),
            "fct" if lower == "target.fct" => prefer(&mut f.target_fct, entry, &project),
            "info" if lower.ends_with("version.info") => prefer(&mut f.version, entry, &project),
            "ctl" => prefer(&mut f.control, entry, &project),
            "set" => prefer(&mut f.settings, entry, &project),
            "txt" if lower.ends_with("checkpnt.txt") => prefer(&mut f.checkpoint, entry, &project),
            "gtg" if lower.ends_with("gemtinf.gtg") => prefer(&mut f.gem_info, entry, &project),
            "tlp" => {
                if lower.ends_with("tooltable.tlp") {
                    prefer(&mut f.tool_table, entry, &project);
                }
                prefer(&mut f.any_tlp, entry, &project);
            }
            "tab" if lower.ends_with("m.tab") => prefer(&mut f.m_tab, entry, &project),
            "xml" if lower.ends_with(".dat.xml") => f.operations.push(entry),
            "" if is_ja_folder(name) => {
                let mut kept = f.operation_files.get(&name.to_ascii_uppercase()).copied();
                prefer(&mut kept, entry, &project);
                if let Some(kept) = kept {
                    f.operation_files.insert(name.to_ascii_uppercase(), kept);
                }
            }
            "gem" | "pg" => {
                f.gems.push(entry);
                p.gem_files.push(GemData {
                    path: entry.path.clone(),
                    kind: gem_kind(&lower, ext),
                    index: trailing_number(&lower[..lower.len() - ext.len() - 1]),
                    size: entry.size,
                });
            }
            "tag" => p.tag_files.push(TagData {
                path: entry.path.clone(),
                size: entry.size,
            }),
            ext if options.is_program(ext) => f.programs.push(entry),
            _ => {}
        }
    }
    p.ja_folders = ja_folders.into_iter().collect();
    p.target_stl = f.target_stl.map(|e| e.path.clone());
    f
}

/// A pattern of this program itself.
fn builtin_regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a built-in pattern is valid")
}

/// Reads the files of one project, in the letters it was written with.
struct Reader {
    source: Source,
    letters: Letters,
}

impl Reader {
    fn bytes(&mut self, entry: &Entry) -> Option<Vec<u8>> {
        read(&mut self.source, entry)
    }

    /// The text of a file, empty without one.
    fn text(&mut self, entry: Option<&Entry>) -> String {
        entry
            .and_then(|entry| self.bytes(entry))
            .map_or_default(|bytes| self.letters.decode(&bytes).into_owned())
    }

    /// The dimensions `size` finds in a file.
    fn dimensions(
        &mut self,
        entry: Option<&Entry>,
        size: fn(&[u8]) -> Option<[f64; 3]>,
    ) -> Option<[f64; 3]> {
        self.bytes(entry?).and_then(|bytes| size(&bytes))
    }
}

/// The tools of a project's tables (`ToolTable.tlp`, `M.TAB`).
#[derive(Default)]
struct Kit {
    /// By number.
    tools: BTreeMap<u32, ToolData>,
    /// Tools of `M.TAB` that share a number with one before them.
    same_number: Vec<ToolData>,
    /// Whether the tools carry `M.TAB`'s reference counts (in `uses`).
    counted: bool,
    /// The work material the cutting conditions are for.
    material: Option<String>,
}

pub(crate) fn read_project(
    path: &Path,
    p: &mut CamProject,
    options: &ExtractOptions,
) -> Result<(), ExtractError> {
    let (source, entries) = Source::open(path, p.is_compressed)?;
    if !p.is_compressed {
        // A folder's size and date are those of its contents.
        p.file_size = entries.iter().map(|e| e.size).sum();
        let newest = entries.iter().filter_map(|e| e.modified).max();
        p.modified_date =
            iso_local(newest.or_else(|| std::fs::metadata(path).ok()?.modified().ok()));
    }
    let files = classify(&entries, p, &options.read);
    let mut reader = Reader {
        source,
        letters: Letters::new(options.read.code_page),
    };

    p.version_info = reader.text(files.version).trim().to_string();
    let control = reader.text(files.control);
    let settings = reader.text(files.settings);
    p.checkpoint_data = reader.text(files.checkpoint);
    p.gem_tooltip_info = reader.text(files.gem_info);

    // The order matters: the first to name the machine is believed.
    let mut kit = read_tool_tables(&mut reader, &files, p);
    let part = read_part_file(&mut reader, &files, path, p);
    let material = part
        .as_ref()
        .and_then(|part| part.material.clone())
        .or(kit.material.take());
    read_operation_files(&mut reader, &files, p);

    let words = ToolWords::new(&options.read.tool_words);
    let (posted_tools, posted) = read_programs(&mut reader, &files, &words, p);
    // With a tool table, it alone says which tools the project has: a tool
    // only the programs name is gone from it (they were posted before it
    // changed) and is no tool of the project.
    let has_table = !kit.tools.is_empty();
    for tool in posted_tools.into_values() {
        if !has_table || kit.tools.contains_key(&tool.tool_number) {
            merge_tool(&mut kit.tools, tool);
        }
    }
    p.tools = kit.tools.into_values().chain(kit.same_number).collect();
    p.tools.sort_by_key(|t| t.tool_number);
    // Without a CAM tree, the programs list the operations.
    let tree = part
        .as_ref()
        .is_some_and(|part| !part.operations.is_empty());
    posted.apply(&mut p.operations, !tree);
    if let Some(part) = &part {
        find_unposted_tools(&mut reader, &files, part, p);
    }
    tool_usage(p, kit.counted);

    p.stock_size = reader.dimensions(files.stock, geometry::fst_size);
    p.part_size = reader
        .dimensions(files.target, geometry::fst_size)
        .or_else(|| reader.dimensions(files.target_fct, geometry::fst_size))
        .or_else(|| reader.dimensions(files.target_stl, geometry::stl_size));

    // Readable strings of the first GEM files feed the field patterns.
    let mut gem_strings = Vec::new();
    for entry in files.gems.iter().take(GEM_STRING_FILES) {
        if let Some(bytes) = reader.bytes(entry) {
            gem_strings.extend(
                text::printable_runs(&bytes, 4)
                    .take(GEM_STRINGS_PER_FILE)
                    .map(str::to_string),
            );
        }
    }
    infer_metadata(
        p,
        &Sources {
            control: &control,
            settings: &settings,
            gem_strings: &gem_strings,
            material: material.as_deref(),
        },
        &options.fields,
    );
    Ok(())
}

/// The tools of the project's tables. The tool library is authoritative;
/// `M.TAB` is the table of archives, and fills the gaps where there are both.
fn read_tool_tables(reader: &mut Reader, files: &Entries, p: &mut CamProject) -> Kit {
    let mut kit = Kit::default();
    if let Some(entry) = files.tool_table.or(files.any_tlp)
        && let Some(bytes) = reader.bytes(entry)
    {
        let table = tables::parse_tool_table(&bytes, file_name(&entry.path), reader.letters);
        if let Some(id) = table.machine {
            apply_machine_identifier(p, &id);
        }
        kit.material = table.material;
        for tool in table.tools {
            merge_tool(&mut kit.tools, tool);
        }
    }
    if let Some(entry) = files.m_tab
        && let Some(bytes) = reader.bytes(entry)
    {
        let (strings, identifier) = tables::parse_mtab(&bytes, reader.letters);
        p.m_tab_data = strings;
        if p.machine.is_empty()
            && let Some(id) = identifier
        {
            apply_machine_identifier(p, &id);
        }
        // Its reference counts stay in `uses` until `tool_usage` reads them.
        let mut numbers = BTreeSet::new();
        for t in tables::mtab_tools(&bytes, reader.letters) {
            let mut tool = t.tool;
            tool.uses = t.references;
            kit.counted |= t.references.is_some();
            if numbers.insert(tool.tool_number) {
                merge_tool(&mut kit.tools, tool);
            } else {
                kit.same_number.push(tool);
            }
        }
    }
    kit
}

/// The part file: inside an archive, next to a project folder. Other `*.PRT`
/// files are CAD parts (NX, Creo) and are not read.
fn read_part_file(
    reader: &mut Reader,
    files: &Entries,
    path: &Path,
    p: &mut CamProject,
) -> Option<part::PartFile> {
    let is_of_project = |entry: &&Entry| {
        let name = file_name(&entry.path);
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        stem.eq_ignore_ascii_case(&p.project_name) || (p.is_compressed && !entry.path.contains('/'))
    };
    let inside = files
        .parts
        .iter()
        .copied()
        .filter(is_of_project)
        .find_map(|entry| {
            let bytes = reader.bytes(entry)?;
            part::parse_part(&bytes, reader.letters).map(|part| (entry.path.clone(), part))
        });
    let part = match inside {
        Some((rel, part)) => {
            // It is no CAD file.
            p.cad_files.retain(|f| *f != rel);
            part
        }
        None if !p.is_compressed => sibling_part_file(path, reader.letters)?,
        None => return None,
    };
    if p.machine.is_empty()
        && let Some(id) = &part.machine
    {
        apply_machine_identifier(p, id);
    }
    p.model_path = part.model_path.clone().unwrap_or_default();
    p.units = part.units.unwrap_or_default().to_string();
    p.setups.clone_from(&part.setups);
    for op in &part.operations {
        p.operations
            .entry(op.name.clone())
            .or_insert_with(|| OperationData {
                job_name: op.name.clone(),
                setup: op.setup.clone(),
                ..OperationData::default()
            });
    }
    Some(part)
}

/// The operations of the `JA*.dat.xml` files, in the setups the CAM tree
/// lists them in.
fn read_operation_files(reader: &mut Reader, files: &Entries, p: &mut CamProject) {
    for entry in &files.operations {
        let Some(op) = reader
            .bytes(entry)
            .and_then(|bytes| tables::parse_operation(&bytes, reader.letters))
        else {
            continue;
        };
        match p.operations.get_mut(&op.job_name) {
            Some(listed) => {
                *listed = OperationData {
                    setup: std::mem::take(&mut listed.setup),
                    ..op
                };
            }
            None => {
                p.operations.insert(op.job_name.clone(), op);
            }
        }
    }
}

/// The posted programs: the tools they declare, by number, and what they say
/// about the operations.
fn read_programs(
    reader: &mut Reader,
    files: &Entries,
    words: &ToolWords,
    p: &mut CamProject,
) -> (BTreeMap<u32, ToolData>, Posted) {
    let mut tools: BTreeMap<u32, ToolData> = BTreeMap::new();
    let mut posted = Posted::default();
    for entry in &files.programs {
        let Some(bytes) = reader.bytes(entry) else {
            continue;
        };
        let mut scan = gcode::scan(&bytes, reader.letters, words);
        let program = file_name(&entry.path);
        posted.add(&scan);
        for mut tool in std::mem::take(&mut scan.tools) {
            tool.file_name = program.to_string();
            merge_tool(&mut tools, tool);
        }
        p.rotary_axes |= scan.axes;
        p.toolpaths.push(ToolpathData {
            path: entry.path.clone(),
            tool_number: scan.primary.as_ref().map(|t| t.tool_number),
            tool_diameter: scan.primary.as_ref().map_or(0.0, |t| t.diameter),
            tool_name: scan.primary.map_or_default(|t| {
                if t.name.is_empty() {
                    t.tool_type
                } else {
                    t.name
                }
            }),
            operations: scan.operations,
        });
    }
    (tools, posted)
}

/// Operations no program names a tool for: their operation file does (archives
/// up to SolidCAM 2019), when it is a tool of the table.
fn find_unposted_tools(
    reader: &mut Reader,
    files: &Entries,
    part: &part::PartFile,
    p: &mut CamProject,
) {
    for op in &part.operations {
        let Some(listed) = p.operations.get_mut(&op.name) else {
            continue;
        };
        if listed.tool_number.is_none() {
            listed.tool_number = files
                .operation_files
                .get(&op.ja.to_ascii_uppercase())
                .and_then(|entry| reader.bytes(entry))
                .and_then(|bytes| tables::ja_tool_number(&bytes))
                .filter(|n| p.tools.iter().any(|t| t.tool_number == *n));
        }
    }
}

/// The part file next to a project folder: `<folder>.PRT`.
fn sibling_part_file(folder: &Path, letters: Letters) -> Option<part::PartFile> {
    let name = folder.file_name()?.to_string_lossy();
    let parent = folder.parent()?;
    ["PRT", "prt"].iter().find_map(|ext| {
        let bytes = std::fs::read(parent.join(format!("{name}.{ext}"))).ok()?;
        part::parse_part(&bytes, letters)
    })
}

/// Name under which posted programs and the CAM tree agree: posts write
/// operation names upper-case with `-` for `_`.
fn operation_key(name: &str) -> String {
    text::collapse_whitespace(name.trim())
        .to_uppercase()
        .replace('_', "-")
}

/// What the posted programs say about each operation, by [`operation_key`].
#[derive(Default)]
struct Posted {
    operations: indexmap::IndexMap<String, PostedOperation>,
}

#[derive(Default)]
struct PostedOperation {
    /// As posted (upper case), for operations only the programs know.
    name: String,
    kind: String,
    /// The tool in use at the header.
    tool: Option<u32>,
    /// The tool in use where the main program calls the operation; wins over
    /// `tool`, since a sub-program's header follows the main program's last
    /// tool change.
    called_with: Option<u32>,
    min_z: Option<f64>,
    spindle: Option<u32>,
}

impl Posted {
    fn add(&mut self, scan: &gcode::GcodeScan) {
        for block in &scan.blocks {
            let op = self
                .operations
                .entry(operation_key(&block.name))
                .or_default();
            if op.kind.is_empty() {
                op.name.clone_from(&block.name);
                op.kind.clone_from(&block.kind);
            }
            op.tool = op.tool.or(block.tool);
            op.min_z = match (op.min_z, block.min_z) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            op.spindle = op.spindle.max(block.spindle);
        }
        for (name, tool) in &scan.calls {
            if let Some(tool) = tool {
                let op = self.operations.entry(operation_key(name)).or_default();
                op.called_with = op.called_with.or(Some(*tool));
            }
        }
    }

    /// Describe `operations`; with `add_unlisted`, add the posted operations
    /// they lack.
    fn apply(self, operations: &mut indexmap::IndexMap<String, OperationData>, add_unlisted: bool) {
        let keys: BTreeMap<String, String> = operations
            .keys()
            .map(|name| (operation_key(name), name.clone()))
            .collect();
        for (key, posted) in self.operations {
            let op = match keys.get(&key) {
                Some(name) => &mut operations[name],
                // A name only from a call comment is not known to be an operation.
                None if add_unlisted && !posted.kind.is_empty() => operations
                    .entry(posted.name.clone())
                    .or_insert_with(|| OperationData {
                        job_name: posted.name.clone(),
                        ..OperationData::default()
                    }),
                None => continue,
            };
            op.kind = posted.kind;
            op.tool_number = posted.called_with.or(posted.tool);
            op.min_z = posted.min_z;
            op.spindle = posted.spindle;
        }
    }
}

/// How many operations use each tool, and the lowest Z each reaches.
///
/// `M.TAB` counts every operation ([`table_uses`]; `counted`: the tools
/// carry its raw counts in `uses`); the operations that name a tool (by
/// program or operation file) are counted too, and the larger count wins.
/// Tools sharing a number keep the table's count and get no lowest Z: an
/// operation names the number only. Without a table, when some operations
/// name no tool, a tool none names may still be used: its count stays
/// unknown rather than 0.
fn tool_usage(p: &mut CamProject, counted: bool) {
    let mut by_number: BTreeMap<u32, u32> = BTreeMap::new();
    for n in p.operations.values().filter_map(|op| op.tool_number) {
        *by_number.entry(n).or_default() += 1;
    }
    let any = !by_number.is_empty();
    let complete = any && p.operations.values().all(|op| op.tool_number.is_some());
    let raw: Vec<(u32, Option<u32>)> = p
        .tools
        .iter()
        .map(|t| (t.tool_number, if counted { t.uses } else { None }))
        .collect();
    let table = table_uses(&raw, p.operations.len(), &by_number);
    let shared = |n: u32| raw.iter().filter(|(m, _)| *m == n).count() > 1;
    for (i, tool) in p.tools.iter_mut().enumerate() {
        let n = tool.tool_number;
        let shared = shared(n);
        if !shared {
            for z in p
                .operations
                .values()
                .filter(|op| op.tool_number == Some(n))
                .filter_map(|op| op.min_z)
            {
                tool.min_z = Some(tool.min_z.map_or(z, |m: f64| m.min(z)));
            }
        }
        let named = by_number.get(&n).copied().unwrap_or(0);
        let named = (any && !shared && (named > 0 || complete)).then_some(named);
        tool.uses = match (table[i], named) {
            (Some(t), Some(o)) => Some(t.max(o)),
            (t, o) => t.or(o),
        };
    }
}

/// Operations per tool from `M.TAB`'s reference counts.
///
/// Entries count them one of two ways: most add one for a tool that is used
/// (unused tools 0, a tool of two operations 3; no tool has 1), some count
/// the operations alone. In the 19 sample archives the counts less one add
/// up to the number of operations (less those without a tool) in all but
/// one, whose counts add up to it as they are, and where 8 tools have 1. A
/// file counts the operations alone when a tool has 1, when a program uses
/// a tool more often than the count less one allows, or when the counts
/// as they are still fit the operations.
///
/// `raw` is (tool number, count) per tool, `named` the operations naming
/// each number; the result is each tool's operations.
fn table_uses(
    raw: &[(u32, Option<u32>)],
    operations: usize,
    named: &BTreeMap<u32, u32>,
) -> Vec<Option<u32>> {
    let counts = || raw.iter().filter_map(|(n, r)| r.map(|r| (*n, r)));
    let total: u64 = counts().map(|(_, r)| u64::from(r)).sum();
    let of_number = |n: u32| {
        counts()
            .filter(|(m, _)| *m == n)
            .map(|(_, r)| r)
            .sum::<u32>()
    };
    let plain = counts().any(|(_, r)| r == 1)
        || named.iter().any(|(&n, &c)| {
            let r = of_number(n);
            r > 0 && c >= r
        })
        || (operations > 0 && total <= operations as u64);
    raw.iter()
        .map(|(_, r)| r.map(|r| if plain { r } else { r.saturating_sub(1) }))
        .collect()
}

fn read(source: &mut Source, entry: &Entry) -> Option<Vec<u8>> {
    source
        .read(entry)
        .inspect_err(|e| {
            tracing::debug!(
                name: "project.file.unreadable",
                { file.path = entry.path, error = %e },
                "file of a project could not be read"
            );
        })
        .ok()
}

/// Insert `tool` by number; a later, sparser observation only fills fields the
/// existing entry lacks, and replaces a placeholder name (`Tool N`).
fn merge_tool(table: &mut BTreeMap<u32, ToolData>, tool: ToolData) {
    use std::collections::btree_map::Entry::{Occupied, Vacant};
    match table.entry(tool.tool_number) {
        Vacant(slot) => {
            slot.insert(tool);
        }
        Occupied(mut slot) => {
            let e = slot.get_mut();
            if e.diameter == 0.0 {
                e.diameter = tool.diameter;
            }
            if e.corner_radius == 0.0 {
                e.corner_radius = tool.corner_radius;
            }
            if e.flutes == 0 {
                e.flutes = tool.flutes;
            }
            for (mine, theirs) in [
                (&mut e.cutting_length, tool.cutting_length),
                (&mut e.total_length, tool.total_length),
                (&mut e.stick_out, tool.stick_out),
            ] {
                if *mine == 0.0 {
                    *mine = theirs;
                }
            }
            for (mine, theirs) in [
                (&mut e.tool_type, tool.tool_type),
                (&mut e.holder, tool.holder),
                (&mut e.file_name, tool.file_name),
            ] {
                if mine.is_empty() {
                    *mine = theirs;
                }
            }
            if !tool.name.is_empty() && (e.name.is_empty() || e.name.starts_with("Tool ")) {
                e.name = tool.name;
            }
            if e.uses.is_none() {
                e.uses = tool.uses;
            }
        }
    }
}

/// `(5)` axis-count suffix of a machine identifier.
static AXIS_SUFFIX: LazyLock<Regex> = LazyLock::new(|| builtin_regex(r"\(\d+\)\s*$"));
/// 5-axis markers in a machine identifier: `5X`, `5 X`, `(5)`.
static FIVE_AXIS_MARKER: LazyLock<Regex> =
    LazyLock::new(|| builtin_regex(r"(?i)\b5\s*X\b|\(\s*5\s*\)"));

/// Record a SolidCAM machine identifier (e.g. `HAAS_5X_AB_1(5)`): it selects
/// both the machine and the post-processor. Never overwrites existing values.
fn apply_machine_identifier(p: &mut CamProject, identifier: &str) {
    let id = identifier.trim();
    if id.is_empty() || is_geometry_name(id) {
        return;
    }
    if p.post_processor.is_empty() {
        p.post_processor = text::truncate_chars(id, 200).to_string();
    }
    if p.machine.is_empty() {
        let display = AXIS_SUFFIX.replace(id, "").replace('_', " ");
        let display = display.trim();
        p.machine =
            text::truncate_chars(if display.is_empty() { id } else { display }, 200).to_string();
    }
    p.five_axis_machine |= FIVE_AXIS_MARKER.is_match(id);
}

static DEFAULT_FIELD_PATTERNS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
    [
        // Whole words: `mat` is no material inside `format`.
        r"(?i)\b(?:machine|cnc)\s*[:=\-]\s*([^\r\n]{2,60})",
        r"(?i)\bpost\s*(?:processor|proc)?\s*[:=\-]\s*([^\r\n]{2,60})",
        r"(?i)\b(?:material|mat)\s*[:=\-]\s*([^\r\n]{2,60})",
        r"(?i)\bstock\s*[:=\-]\s*([^\r\n]{2,60})",
    ]
    .map(builtin_regex)
});

/// Text the field patterns run against, and values SolidCAM states.
struct Sources<'a> {
    control: &'a str,
    settings: &'a str,
    gem_strings: &'a [String],
    /// The work material of the part file or the tool library; used when no
    /// user pattern finds one, before the built-in pattern.
    material: Option<&'a str>,
}

fn infer_metadata(p: &mut CamProject, sources: &Sources, patterns: &FieldPatterns) {
    let Sources {
        control,
        settings,
        gem_strings,
        material,
    } = *sources;
    if !p.version_info.is_empty() {
        let line = p
            .version_info
            .lines()
            .find_map(|l| l.find("SolidCAM").map(|i| &l[i..]))
            .or_else(|| p.version_info.lines().next())
            .unwrap_or("");
        p.cam_version = line.trim().to_string();
    }

    // Text the field patterns run against, in a fixed source order.
    let mut blob = String::new();
    for part in [
        settings,
        control,
        p.checkpoint_data.as_str(),
        p.m_tab_data.as_str(),
        p.gem_tooltip_info.as_str(),
        p.version_info.as_str(),
    ] {
        if !part.is_empty() {
            if !blob.is_empty() {
                blob.push('\n');
            }
            blob.push_str(part);
        }
    }
    for s in gem_strings {
        blob.push('\n');
        blob.push_str(s);
    }

    let fields: [(&mut String, &PatternSet); 4] = [
        (&mut p.machine, &patterns.machine),
        (&mut p.post_processor, &patterns.post_processor),
        (&mut p.material, &patterns.material),
        (&mut p.raw_stock_type, &patterns.raw_stock_type),
    ];
    // Values SolidCAM states, in `fields` order.
    let stated: [Option<&str>; 4] = [None, None, material, None];
    for (((field, user), default), stated) in fields
        .into_iter()
        .zip(DEFAULT_FIELD_PATTERNS.iter())
        .zip(stated)
    {
        if !field.is_empty() {
            continue;
        }
        let value = user
            .field_value(&blob)
            .or_else(|| stated.map(|m| text::truncate_chars(m, 200).to_string()))
            .or_else(|| {
                default
                    .captures(&blob)
                    .map(|c| text::truncate_chars(c[1].trim(), 200).to_string())
            });
        // A geometry name (`contour8`) is never a field's value.
        if let Some(value) = value.filter(|v| !v.is_empty() && !is_geometry_name(v)) {
            *field = value;
        }
    }

    let five_axis_operation = p.operations.keys().any(|name| {
        let lower = name.to_lowercase();
        lower.contains("5axis") || lower.contains("5-axis")
    });
    p.has_5axis = p.five_axis_machine || p.rotary_axes.count() >= 2 || five_axis_operation;
}

/// A SolidCAM geometry or tool-path name (`contour8`, `F_contour12_1`,
/// `drill3`, `HSS_MC_faces5`, `stock`): never a machine, material or stock
/// type, although such names fill the files around those values.
fn is_geometry_name(value: &str) -> bool {
    static GEOMETRY: LazyLock<Regex> = LazyLock::new(|| {
        builtin_regex(
            r"(?i)^(?:[a-z]{1,4}_)*(?:contour|drill|faces?|stock|target|chain|curve|sketch|wcs|coordsys|setup)[\d_]*$",
        )
    });
    GEOMETRY.is_match(value.trim())
}

fn is_ja_folder(segment: &str) -> bool {
    let b = segment.as_bytes();
    b.len() == 7 && b.starts_with(b"JA") && b[2..].iter().all(u8::is_ascii_digit)
}

fn gem_kind(lower_name: &str, ext: &str) -> GemKind {
    if lower_name.contains("contour") {
        GemKind::Contour
    } else if lower_name.contains("drill") {
        GemKind::Drill
    } else if lower_name.contains("face") {
        GemKind::Faces
    } else if lower_name.contains("stock") {
        GemKind::Stock
    } else if lower_name.contains("target") {
        GemKind::Target
    } else if ext == "pg" {
        GemKind::Tool
    } else {
        GemKind::Unknown
    }
}

/// Trailing decimal number of a file stem (`contour12` -> 12), 0 if none.
fn trailing_number(stem: &str) -> u32 {
    let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    stem[stem.len() - digits..].parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SolidCam;
    use cam_core::extract::extract_as;

    /// An `M.TAB` with a machine field and one tool.
    fn mtab(machine: Option<&str>, tool_name: &str) -> Vec<u8> {
        let mut b = b"CT32.\0\x02\0".to_vec();
        if let Some(machine) = machine {
            b.extend(11001u32.to_le_bytes());
            b.extend(u32::try_from(machine.len() + 1).unwrap().to_le_bytes());
            b.extend(machine.as_bytes());
            b.push(0);
        }
        b.extend(tables::tests::mtab_tool(
            1,
            tool_name,
            "END MILL",
            "",
            [
                (321, 12.0),
                (322, 0.0),
                (327, 40.0),
                (432, 80.0),
                (433, 24.0),
            ],
        ));
        b
    }

    /// An archive that holds another project too, in a sub-folder listed
    /// first: the machine comes from the project's own `M.TAB`, and a tool
    /// name never becomes the machine.
    #[test]
    fn nested_archives_use_the_projects_own_files() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("10027A-01.prz");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in [
            (
                "ASSEM/OTHER-PART/M.TAB",
                mtab(Some("DOOSAN_DNM-4500"), "FLY_20"),
            ),
            (
                "10027A-01/M.TAB",
                mtab(Some("HAAS_UMC500_M97"), "ROUGH_12 AL"),
            ),
            ("10027A-01/Version.info", b"SolidCAM 2019SP2 HF8".to_vec()),
        ] {
            zip.start_file(name, stored).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap();
        let p = extract_as(&SolidCam, &path, &ExtractOptions::default());
        assert_eq!(p.error, None);
        assert_eq!(p.post_processor, "HAAS_UMC500_M97");
        assert_eq!(p.machine, "HAAS UMC500 M97");
        assert_eq!(p.tools[0].name, "ROUGH_12 AL");

        // Without a machine field, no machine: not the first tool's name.
        let path = dir.path().join("p.prz");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("p/M.TAB", stored).unwrap();
        zip.write_all(&mtab(None, "ROUGH_12 AL")).unwrap();
        zip.finish().unwrap();
        let p = extract_as(&SolidCam, &path, &ExtractOptions::default());
        assert_eq!((p.machine.as_str(), p.post_processor.as_str()), ("", ""));
    }

    /// With a tool table, a tool only the programs name (posted before the
    /// table changed) is no tool of the project; its operation keeps it.
    #[test]
    fn tools_only_the_programs_name() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("P1");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("Version.info"), "SolidCAM 2019").unwrap();
        std::fs::write(
            project.join("1000.TAP"),
            "%\nO1000\n( TOOL-1 D12. FIN D12 )\n( TOOL-7 D5. DRILL 5 )\nN1 T1 M6\n(-----)\n(F-CONTOUR - PROFILE)\n(-----)\nG0 X0 Y0 S2000 M3\nG1 Z-5. F100\n\
             N2 T7 M6\n(-----)\n(OLD-DRILL - DRILLING)\n(-----)\nG0 X0 Y0 S1000 M3\nG1 Z-2. F50\nM30\n%\n",
        )
        .unwrap();
        let numbers = |p: &CamProject| p.tools.iter().map(|t| t.tool_number).collect::<Vec<_>>();
        let p = extract_as(&SolidCam, &project, &ExtractOptions::default());
        assert_eq!(numbers(&p), [1, 7], "no table: the programs' tools");

        std::fs::write(project.join("M.TAB"), mtab(None, "FIN D12")).unwrap();
        let p = extract_as(&SolidCam, &project, &ExtractOptions::default());
        assert_eq!(numbers(&p), [1]);
        assert_eq!(p.tools[0].name, "FIN D12");
        assert_eq!(p.operations["OLD-DRILL"].tool_number, Some(7));
    }

    /// The tool of the call, not of the program's last tool change, whatever
    /// the name ends with.
    #[test]
    fn operations_in_sub_programs() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("P3");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("Version.info"), "SolidCAM 2024").unwrap();
        let sub = |n: u32, name: &str| {
            format!("O{n}\n(-----)\n({name} - PROFILE)\n(-----)\nG1 Z-1.\nM99\n")
        };
        let program = "T4 M6\nM98 P1 (FLOOR-contour7 R+3.)\nT5 M6\nM98 P2 (FIN-contour8)\nM30\n"
            .to_string()
            + &sub(1, "FLOOR-CONTOUR7 R+3.")
            + &sub(2, "FIN-CONTOUR8");
        std::fs::write(project.join("1000.TAP"), program).unwrap();
        let p = extract_as(&SolidCam, &project, &ExtractOptions::default());
        let tools: Vec<_> = p.operations.values().map(|o| o.tool_number).collect();
        assert_eq!(tools, [Some(4), Some(5)]);
    }

    /// Which files are programs depends on the post-processor.
    #[test]
    fn programs_of_other_posts() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("P2");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("Version.info"), "SolidCAM 2024").unwrap();
        std::fs::write(project.join("P2.MPF"), "( TOOL-3 D8. FIN D8 )\nG1 Z-5.\n").unwrap();
        let tools = |options: &ExtractOptions| extract_as(&SolidCam, &project, options).tools.len();
        let mut options = ExtractOptions::default();
        assert_eq!(tools(&options), 0);
        options.read.programs.push("mpf".into());
        assert_eq!(tools(&options), 1);
    }

    /// Most `M.TAB` files add one for a used tool, some count the operations
    /// alone (a tool with 1, or a program using a tool as often as counted).
    #[test]
    fn table_counts_either_way() {
        let raw =
            |pairs: &[(u32, u32)]| pairs.iter().map(|&(n, r)| (n, Some(r))).collect::<Vec<_>>();
        let uses = |v: &[u32]| v.iter().map(|&u| Some(u)).collect::<Vec<_>>();
        let none = BTreeMap::new();
        // 10018: 15 operations, counts 2…4.
        let plus_one = raw(&[(40, 2), (41, 3), (42, 4), (43, 0)]);
        assert_eq!(table_uses(&plus_one, 6, &none), uses(&[1, 2, 3, 0]));
        // DEF10003A: tools of one operation count 1.
        assert_eq!(
            table_uses(&raw(&[(2, 9), (6, 1), (28, 0)]), 42, &none),
            uses(&[9, 1, 0])
        );
        // Operations name T2 twice where the count less one says once.
        let named = [(2, 2)].into_iter().collect();
        assert_eq!(
            table_uses(&raw(&[(2, 2), (3, 3)]), 0, &named),
            uses(&[2, 3])
        );
        // Two T20s, used 3 and 1 times: 4 operations name T20.
        let named = [(20, 4)].into_iter().collect();
        assert_eq!(
            table_uses(&raw(&[(20, 4), (20, 2)]), 4, &named),
            uses(&[3, 1])
        );
        assert_eq!(table_uses(&[(5, None)], 3, &none), [None]);
    }

    /// A backup copy of the project inside its folder does not lend the
    /// project its tool table.
    #[test]
    fn a_folders_own_tool_table() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("S1000");
        let copy = project.join("old").join("S1000");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(project.join("Version.info"), "SolidCAM 2024").unwrap();
        let tlp = |number: u32, name: &str| {
            format!(
                "<!--xml-->\n<ToolsItemsManager Istoolkit=\"1\"><Components>\
                 <CompTool ToolNumber=\"{number}\" LoadedOnDeviceId=\"1\"><Components>\
                 <CompTool Name=\"end mill\" Description=\"{name}\"/></Components></CompTool>\
                 </Components></ToolsItemsManager>"
            )
        };
        std::fs::write(project.join("ToolTable.tlp"), tlp(5, "FIN 6")).unwrap();
        std::fs::write(copy.join("ToolTable.tlp"), tlp(9, "OLD DRILL")).unwrap();
        let p = extract_as(&SolidCam, &project, &ExtractOptions::default());
        let tools: Vec<(u32, &str)> = p
            .tools
            .iter()
            .map(|t| (t.tool_number, t.name.as_str()))
            .collect();
        assert_eq!(tools, [(5, "FIN 6")]);
    }

    #[test]
    fn machine_identifier() {
        let mut p = CamProject::default();
        apply_machine_identifier(&mut p, "HAAS_5X_AB_1(5)");
        assert_eq!(
            (p.machine.as_str(), p.post_processor.as_str()),
            ("HAAS 5X AB 1", "HAAS_5X_AB_1(5)")
        );
        assert!(p.five_axis_machine);
        let mut p = CamProject::default();
        apply_machine_identifier(&mut p, "HAAS-4X_post");
        assert!(!p.five_axis_machine);
    }

    #[test]
    fn geometry_names() {
        for name in [
            "contour8",
            "contour99",
            "F_contour12_1",
            "D_drill3_2",
            "HSS_MC_faces5",
            "stock",
            "faces",
        ] {
            assert!(is_geometry_name(name), "{name}");
        }
        for value in [
            "Alloy Steels_200BHN-93HRB",
            "HAAS_5X_AB_1(5)",
            "Machine-5X",
            "Aluminium 6061",
            "Block 100x50",
        ] {
            assert!(!is_geometry_name(value), "{value}");
        }
    }

    #[test]
    fn project_dir_rules() {
        let is = |names: &[&str]| {
            is_project_dir(
                &names
                    .iter()
                    .map(std::string::ToString::to_string)
                    .collect::<Vec<_>>(),
            )
        };
        assert!(is(&["version.info"]));
        assert!(is(&["checkpnt.txt", "gemtinf.gtg"]));
        assert!(is(&["a.ctl", "a.set"]));
        assert!(!is(&["a.ctl", "checkpnt.txt"]));
        assert!(!is(&[]));
    }

    #[test]
    fn helpers() {
        assert!(is_ja_folder("JA00005"));
        assert!(!is_ja_folder("JA0113"));
        assert_eq!(trailing_number("contour12"), 12);
        assert_eq!(trailing_number("contour"), 0);
        assert_eq!(gem_kind("stock1.gem", "gem"), GemKind::Stock);
    }

    #[test]
    fn merge_prefers_richer_sources() {
        let mut table = BTreeMap::new();
        merge_tool(
            &mut table,
            ToolData {
                tool_number: 5,
                name: "Tool 5".into(),
                ..Default::default()
            },
        );
        merge_tool(
            &mut table,
            ToolData {
                tool_number: 5,
                diameter: 6.0,
                name: "DRILL".into(),
                ..Default::default()
            },
        );
        merge_tool(
            &mut table,
            ToolData {
                tool_number: 5,
                diameter: 9.0,
                name: "OTHER".into(),
                ..Default::default()
            },
        );
        let t = &table[&5];
        assert_eq!((t.diameter, t.name.as_str()), (6.0, "DRILL"));
    }
}
