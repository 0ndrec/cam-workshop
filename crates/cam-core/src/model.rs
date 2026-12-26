//! Data model of an extracted project, common to all CAM systems.

use std::fmt;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// One machining operation: listed by the part file's CAM tree, timed by its
/// `*.dat.xml` file, and described by the posted program.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OperationData {
    /// Its name in the CAM tree; unique in the project.
    pub job_name: String,
    /// Machining time as SolidCAM writes it, e.g. `0:02:18`.
    pub time_total: String,
    /// Length of the tool path, in the units of the project.
    pub length_total: f64,
    /// The part of the time spent moving in X and Y.
    pub time_xy: String,
    /// The part of the length in X and Y.
    pub length_xy: f64,
    /// Lowest corner (X, Y, Z) of the space the tool moves in; the origin, as
    /// [`bbox_max`](Self::bbox_max), when that is not told.
    pub bbox_min: [f64; 3],
    /// Highest corner (X, Y, Z) of the space the tool moves in.
    pub bbox_max: [f64; 3],
    /// What groups the operation in the CAM tree: its setup, or a dividing
    /// line above it. See [`CamProject::setups`].
    pub setup: String,
    /// Operation type as the post names it: `PROFILE`, `DRILL`, `POCKET`, …
    pub kind: String,
    /// Tool the posted program uses for the operation.
    pub tool_number: Option<u32>,
    /// Lowest Z of the operation's absolute moves in the posted program.
    pub min_z: Option<f64>,
    /// Highest spindle speed (`S`) of the operation.
    pub spindle: Option<u32>,
}

/// One posted G-code program (`*.TAP` / `*.NC`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolpathData {
    /// Path inside the project, `/`-separated.
    pub path: String,
    /// The program's primary tool (first declared one, preferring one with a diameter).
    pub tool_number: Option<u32>,
    /// Its diameter; `0` when the program does not say.
    pub tool_diameter: f64,
    /// Its name in the program.
    pub tool_name: String,
    /// Operation names from `M98` sub-program call comments, in program order.
    pub operations: Vec<String>,
}

impl ToolpathData {
    /// Name of the program's file.
    #[must_use]
    pub fn file_name(&self) -> &str {
        file_name(&self.path)
    }
}

/// What a GEM geometry file describes, judged by its name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GemKind {
    /// An outline to machine.
    Contour,
    /// Holes to drill.
    Drill,
    /// Faces to machine.
    Faces,
    /// The raw material.
    Stock,
    /// The finished part.
    Target,
    /// A tool.
    Tool,
    /// The name does not tell.
    #[default]
    Unknown,
}

/// One GEM geometry file (`*.GEM` / `*.PG`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GemData {
    /// Path inside the project, `/`-separated.
    pub path: String,
    /// What it describes.
    pub kind: GemKind,
    /// Trailing number of the file stem (`contour12.GEM` -> 12).
    pub index: u32,
    /// Size in bytes.
    pub size: u64,
}

/// One `*.TAG` file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagData {
    /// Path inside the project, `/`-separated.
    pub path: String,
    /// Size in bytes.
    pub size: u64,
}

/// Where a tool definition was read from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolSource {
    /// `ToolTable.tlp`, the authoritative tool library.
    Tlp,
    /// `M.TAB`, the tool table archives carry instead of `ToolTable.tlp`.
    Mtab,
    /// Header comments of posted G-code.
    Tap,
    /// Not told.
    #[default]
    Unknown,
}

impl ToolSource {
    /// Its name in the index; empty when not known.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ToolSource::Tlp => "tlp",
            ToolSource::Mtab => "mtab",
            ToolSource::Tap => "tap",
            ToolSource::Unknown => "",
        }
    }
}

/// A cutting tool. Two may share a number (`M.TAB` allows it).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolData {
    /// The number it is called by (`T5`).
    pub tool_number: u32,
    /// Diameter; `0` when not told, as all lengths of a tool.
    pub diameter: f64,
    /// The name the tool table or the program gives it.
    pub name: String,
    /// File the tool was read from (`ToolTable.tlp`, `1.TAP`, …).
    pub file_name: String,
    /// Cutter type, e.g. `END MILL`, `DRILL`, `BULL NOSE MILL`.
    pub tool_type: String,
    /// Holder, e.g. `BT40 ER 32x100`.
    pub holder: String,
    /// Corner radius.
    pub corner_radius: f64,
    /// Number of flutes; `0` when not told.
    pub flutes: u32,
    /// Where this was read from.
    pub source: ToolSource,
    /// Cutting (flute) length, from the tool library.
    pub cutting_length: f64,
    /// Overall length of the cutter, from the tool library.
    pub total_length: f64,
    /// Outside holder length (OHL, stick-out): stated in `M.TAB`; in
    /// `ToolTable.tlp`, the overall length less the depth the cutter is
    /// mounted to.
    pub stick_out: f64,
    /// Operations that use the tool: `M.TAB`'s count of every operation, or
    /// else the posted operations; `None` when neither says.
    pub uses: Option<u32>,
    /// Lowest Z the tool reaches in the posted programs.
    pub min_z: Option<f64>,
}

/// Rotary axes that actually move in the posted G-code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RotaryAxes {
    /// The A axis moves.
    pub a: bool,
    /// The B axis moves.
    pub b: bool,
    /// The C axis moves.
    pub c: bool,
}

impl RotaryAxes {
    /// How many of them move.
    #[must_use]
    pub fn count(self) -> u8 {
        u8::from(self.a) + u8::from(self.b) + u8::from(self.c)
    }
}

impl std::ops::BitOrAssign for RotaryAxes {
    fn bitor_assign(&mut self, rhs: Self) {
        self.a |= rhs.a;
        self.b |= rhs.b;
        self.c |= rhs.c;
    }
}

impl fmt::Display for RotaryAxes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [(self.a, 'A'), (self.b, 'B'), (self.c, 'C')] {
            if on {
                write!(f, "{name}")?;
            }
        }
        Ok(())
    }
}

/// Everything extracted from one project (a file or a folder). What a system
/// does not tell stays empty.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about a project, each stored under its name"
)]
pub struct CamProject {
    /// [`CamAdapter::id`](crate::adapter::CamAdapter::id) of the system it is of
    /// (`solidcam`); empty when none knows it.
    pub system: String,
    /// [`CamAdapter::extractor_version`](crate::adapter::CamAdapter::extractor_version)
    /// of the rules it was read with.
    pub extractor_version: u32,
    /// Canonical path of the file or folder; the project's identity.
    pub source_path: String,
    /// Name of the project: of its file or folder.
    pub project_name: String,
    /// The customer, found in the path by the rules.
    pub customer: String,
    /// It is one file (an archive), not a folder.
    pub is_compressed: bool,
    /// It is a file of no CAM system: its operations, tools, setups and axes
    /// are not read, which is not the same as having none.
    pub plain_file: bool,
    /// File size, or the total size of a project folder's files.
    pub file_size: u64,
    /// Local time, ISO 8601 without zone (`2024-05-06T07:08:09`).
    pub modified_date: String,

    /// The CAM system's name and version, e.g. `SolidCAM 2024SP3 HF1 Build :
    /// 157219`; for a file of no system its kind, `NC file`.
    pub cam_version: String,

    // Text of the project's files, which field rules search.
    /// SolidCAM's `Version.info`, trimmed; the comments of a plain file.
    pub version_info: String,
    /// The text of SolidCAM's checkpoint file.
    pub checkpoint_data: String,
    /// The text of SolidCAM's notes about its geometry files.
    pub gem_tooltip_info: String,
    /// Readable strings of the binary `M.TAB` tool table, one per line.
    pub m_tab_data: String,

    /// The machine it is made for.
    pub machine: String,
    /// The post-processor of its programs.
    pub post_processor: String,
    /// The material of the stock.
    pub material: String,
    /// What kind of stock it is, when a rule finds it.
    pub raw_stock_type: String,
    /// Where the CAD model was when the project was saved, from the part file.
    pub model_path: String,
    /// `mm` or `inch`, from the part file's table paths.
    pub units: String,
    /// The setups with operations, by name, in CAM-tree order; empty when the
    /// project does not say.
    pub setups: Vec<String>,
    /// Bounding-box size (X, Y, Z) of the stock, from `stock.FST`.
    pub stock_size: Option<[f64; 3]>,
    /// Bounding-box size (X, Y, Z) of the finished part, from `target.FST`
    /// or the target STL.
    pub part_size: Option<[f64; 3]>,

    /// Rotary axes moving in the G-code (ignoring macro-call arguments).
    pub rotary_axes: RotaryAxes,
    /// The machine identifier is a 5-axis one (`…5X…`, `(5)`).
    pub five_axis_machine: bool,
    /// 5-axis job: 5-axis machine, two or more moving rotary axes, or an
    /// operation named "5axis"/"5-axis".
    pub has_5axis: bool,

    /// Keyed by job name, in discovery order.
    pub operations: IndexMap<String, OperationData>,
    /// The posted programs.
    pub toolpaths: Vec<ToolpathData>,
    /// The geometry files.
    pub gem_files: Vec<GemData>,
    /// The `*.TAG` files.
    pub tag_files: Vec<TagData>,
    /// Paths of the SolidWorks files inside the project.
    pub solidworks_files: Vec<String>,
    /// Paths of all CAD files inside the project.
    pub cad_files: Vec<String>,
    /// Operation folders (`JA#####`), sorted.
    pub ja_folders: Vec<String>,
    /// Sorted by tool number.
    pub tools: Vec<ToolData>,
    /// Path of `target.stl` inside the project.
    pub target_stl: Option<String>,

    /// Why extraction failed; the project is still indexed with what was read.
    pub error: Option<String>,
}

impl CamProject {
    /// Number of axes the job uses: 3, 4 or 5; `None` when not known.
    #[must_use]
    pub fn axes(&self) -> Option<u8> {
        if self.plain_file {
            None
        } else if self.has_5axis {
            Some(5)
        } else {
            Some(3 + self.rotary_axes.count().min(2))
        }
    }

    /// Number of operations; `None` when not known.
    #[must_use]
    pub fn operation_count(&self) -> Option<usize> {
        (!self.plain_file).then_some(self.operations.len())
    }
}

/// Progress of a scan, reported to the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanProgress {
    /// Projects to read.
    pub total: usize,
    /// Projects read so far.
    pub processed: usize,
    /// Projects that are new in the index.
    pub added: usize,
    /// Projects that replaced what the index had.
    pub updated: usize,
    /// Projects that could not be read whole.
    pub errors: usize,
    /// Path of the project read last.
    pub current: String,
    /// Nothing more comes.
    pub finished: bool,
    /// What to say of the scan once it is finished.
    pub message: String,
}

/// The last `/`-separated component of a path.
#[must_use]
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
