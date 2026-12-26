//! What the demo shop makes: its tools, its kinds of parts and its projects.
//! Every name is made up.

use crate::shapes::Shape;

/// A tool of the shop.
#[derive(Debug)]
pub struct Tool {
    pub name: &'static str,
    pub kind: &'static str,
    pub diameter: f64,
    pub radius: f64,
    pub flutes: u32,
    pub cutting: f64,
    pub stick_out: f64,
    pub total: f64,
    pub holder: &'static str,
    pub spindle: u32,
}

const fn tool(
    name: &'static str,
    kind: &'static str,
    (diameter, radius, flutes): (f64, f64, u32),
    (cutting, stick_out, total): (f64, f64, f64),
    holder: &'static str,
    spindle: u32,
) -> Tool {
    Tool {
        name,
        kind,
        diameter,
        radius,
        flutes,
        cutting,
        stick_out,
        total,
        holder,
        spindle,
    }
}

const SHELL: &str = "BT40 FMB22x45";
const ER32: &str = "BT40 ER32x70";
const ER16: &str = "BT40 ER16x100";
const TAPS: &str = "BT40 TAP ER25x90";

/// The tools, by pocket: the first is `T1`.
#[rustfmt::skip]
pub const TOOLS: &[Tool] = &[
    tool("FACE MILL 50",      "FACE MILL",      (50.0, 0.8, 5), (10.0, 50.0, 95.0),  SHELL, 3800),
    tool("END MILL 16",       "END MILL",       (16.0, 0.0, 4), (32.0, 48.0, 92.0),  ER32,  4800),
    tool("END MILL 12",       "END MILL",       (12.0, 0.0, 4), (26.0, 40.0, 83.0),  ER32,  6200),
    tool("END MILL 10 LONG",  "END MILL",       (10.0, 0.0, 3), (40.0, 55.0, 100.0), ER32,  6800),
    tool("END MILL 8",        "END MILL",       (8.0, 0.0, 4),  (20.0, 32.0, 63.0),  ER16,  8000),
    tool("END MILL 6",        "END MILL",       (6.0, 0.0, 4),  (13.0, 25.0, 57.0),  ER16,  9500),
    tool("BULL 12 R1",        "BULL NOSE MILL", (12.0, 1.0, 4), (24.0, 42.0, 83.0),  ER32,  6000),
    tool("BALL 8",            "BALL NOSE MILL", (8.0, 4.0, 2),  (16.0, 40.0, 80.0),  ER16,  9000),
    tool("BALL 4 LONG",       "BALL NOSE MILL", (4.0, 2.0, 2),  (8.0, 36.0, 75.0),   ER16,  12_000),
    tool("SPOT DRILL 10x90",  "SPOT DRILL",     (10.0, 0.0, 2), (5.0, 35.0, 70.0),   ER32,  2800),
    tool("DRILL 3.3",         "DRILL",          (3.3, 0.0, 2),  (24.0, 34.0, 62.0),  ER16,  6500),
    tool("DRILL 4.2",         "DRILL",          (4.2, 0.0, 2),  (29.0, 38.0, 74.0),  ER16,  5400),
    tool("DRILL 5.0",         "DRILL",          (5.0, 0.0, 2),  (35.0, 44.0, 82.0),  ER16,  4600),
    tool("DRILL 6.8",         "DRILL",          (6.8, 0.0, 2),  (43.0, 52.0, 91.0),  ER32,  3600),
    tool("DRILL 8.5",         "DRILL",          (8.5, 0.0, 2),  (47.0, 58.0, 103.0), ER32,  2900),
    tool("DRILL 11.0",        "DRILL",          (11.0, 0.0, 2), (55.0, 66.0, 118.0), ER32,  2300),
    tool("TAP M4",            "TAP",            (4.0, 0.0, 3),  (13.0, 32.0, 63.0),  TAPS,  800),
    tool("TAP M5",            "TAP",            (5.0, 0.0, 3),  (15.0, 36.0, 70.0),  TAPS,  700),
    tool("TAP M6",            "TAP",            (6.0, 0.0, 3),  (17.0, 40.0, 80.0),  TAPS,  600),
    tool("TAP M8",            "TAP",            (8.0, 0.0, 3),  (20.0, 46.0, 90.0),  TAPS,  500),
    tool("REAMER 8 H7",       "REAMER",         (8.0, 0.0, 6),  (33.0, 62.0, 117.0), ER32,  450),
    tool("CHAMFER 10x90",     "CHAMFER MILL",   (10.0, 0.0, 4), (5.0, 34.0, 70.0),   ER32,  7000),
    tool("SLOT MILL 40x4",    "SLOT MILL",      (40.0, 0.2, 8), (4.0, 60.0, 110.0),  ER32,  1200),
    tool("BORING HEAD 30-54", "BORING BAR",     (30.0, 0.4, 1), (60.0, 90.0, 130.0), "BT40 BH50x60", 900),
    tool("THREAD MILL G1/4",  "THREAD MILL",    (9.9, 0.0, 4),  (16.0, 38.0, 80.0),  ER32,  4200),
    tool("TAPER BALL R1.5",   "TAPER MILL",     (3.0, 1.5, 3),  (30.0, 48.0, 90.0),  ER16,  14_000),
    tool("ENGRAVER 0.2x60",   "ENGRAVING TOOL", (0.2, 0.0, 1),  (3.0, 28.0, 50.0),   ER16,  12_000),
];

/// An operation: its name in the CAM tree, its type as the post names it, the
/// pocket of its tool, its time in seconds and its lowest Z.
#[derive(Debug, Clone, Copy)]
pub struct Operation {
    pub name: &'static str,
    pub kind: &'static str,
    pub tool: u32,
    pub seconds: u32,
    pub z: f64,
}

const fn op(name: &'static str, kind: &'static str, tool: u32, seconds: u32, z: f64) -> Operation {
    Operation {
        name,
        kind,
        tool,
        seconds,
        z,
    }
}

/// A setup and its operations.
pub type Setup = (&'static str, &'static [Operation]);

#[rustfmt::skip]
const FLANGE: &[Setup] = &[
    ("SIDE 1 - HUB", &[
        op("FACE TOP", "FACE", 1, 74, 0.0),
        op("ROUGH HUB", "PROFILE", 2, 412, -24.0),
        op("BORE ROUGH", "POCKET", 3, 236, -41.0),
        op("FINISH HUB", "PROFILE", 3, 128, -24.0),
        op("BORE FINISH", "BORING", 24, 92, -41.0),
        op("CHAMFER HUB", "PROFILE", 22, 38, -2.0),
    ]),
    ("SIDE 2 - BOLT CIRCLE", &[
        op("FACE BACK", "FACE", 1, 81, 0.0),
        op("OUTSIDE FINISH", "PROFILE", 2, 164, -17.0),
        op("SPOT BOLT CIRCLE", "DRILL", 10, 41, -4.0),
        op("DRILL BOLT CIRCLE", "DRILL", 16, 97, -20.0),
        op("CHAMFER EDGES", "PROFILE", 22, 52, -1.5),
    ]),
];

#[rustfmt::skip]
const HOUSING: &[Setup] = &[
    ("SIDE 1 - FOOT", &[
        op("FACE FOOT", "FACE", 1, 96, 0.0),
        op("SPOT FOOT HOLES", "DRILL", 10, 22, -4.0),
        op("DRILL FOOT 11", "DRILL", 16, 48, -24.0),
        op("COUNTERBORE", "POCKET", 3, 86, -6.0),
    ]),
    ("SIDE 2 - BORE", &[
        op("FACE FRONT", "FACE", 1, 118, 0.0),
        op("ROUGH OUTSIDE", "PROFILE", 2, 536, -42.0),
        op("BORE ROUGH", "POCKET", 2, 344, -42.0),
        op("FINISH OUTSIDE", "PROFILE", 3, 207, -42.0),
        op("BORE FINISH H7", "BORING", 24, 141, -16.0),
        op("SPOT M6", "DRILL", 10, 31, -3.2),
        op("DRILL M6", "DRILL", 13, 54, -16.0),
        op("TAP M6 HOLES", "TAPPING", 19, 43, -12.0),
        op("CHAMFER EDGES", "PROFILE", 22, 66, -1.5),
    ]),
    ("SIDE 3 - BACK", &[
        op("FACE BACK", "FACE", 1, 104, 0.0),
        op("CHAMFER BACK", "PROFILE", 22, 58, -1.5),
    ]),
];

#[rustfmt::skip]
const BRACKET: &[Setup] = &[
    ("SETUP 1 - BASE", &[
        op("FACE BASE", "FACE", 1, 58, 0.0),
        op("ROUGH INSIDE", "HSR", 2, 388, -62.0),
        op("FINISH INSIDE", "PROFILE", 4, 176, -62.0),
        op("SLOTS", "SLOT", 5, 94, -11.0),
        op("CENTRE HOLE", "POCKET", 5, 61, -11.0),
        op("RIBS", "HSS", 8, 243, -46.0),
    ]),
    ("SETUP 2 - FLANGE", &[
        op("FACE FLANGE", "FACE", 1, 47, 0.0),
        op("SEAT", "POCKET", 3, 112, -5.0),
        op("SPOT HOLES", "DRILL", 10, 26, -3.8),
        op("DRILL HOLES", "DRILL", 14, 39, -14.0),
        op("CHAMFER ALL", "PROFILE", 22, 71, -1.0),
    ]),
];

#[rustfmt::skip]
const MANIFOLD: &[Setup] = &[
    ("A0 - TOP", &[
        op("FACE TOP", "FACE", 1, 88, 0.0),
        op("SPOT TOP", "DRILL", 10, 74, -3.0),
        op("DRILL M5", "DRILL", 12, 162, -15.0),
        op("TAP M5 HOLES", "TAPPING", 18, 148, -11.0),
        op("VALVE BORES", "POCKET", 5, 266, -30.0),
    ]),
    ("A90 - PORTS", &[
        op("FACE FRONT", "FACE", 1, 83, 0.0),
        op("SPOT PORTS", "DRILL", 10, 28, -5.0),
        op("DRILL PORTS", "DRILL", 16, 91, -28.0),
        op("PORT SEATS", "POCKET", 3, 154, -14.0),
        op("THREAD G1/4", "THREAD-MILL", 25, 187, -13.0),
    ]),
    ("A180 - BACK", &[
        op("FACE BACK", "FACE", 1, 83, 0.0),
        op("DRILL MOUNTING", "DRILL", 14, 64, -20.0),
        op("TAP M8 HOLES", "TAPPING", 20, 52, -16.0),
        op("CHAMFER BODY", "PROFILE", 22, 97, -1.0),
        op("ENGRAVE PORT NUMBERS", "ENGRAVING", 27, 124, -0.2),
    ]),
];

#[rustfmt::skip]
const COVER: &[Setup] = &[
    ("INSIDE", &[
        op("FACE TOP", "FACE", 1, 66, 0.0),
        op("ROUGH POCKET", "HSR", 3, 427, -15.0),
        op("REST CORNERS", "HSR", 6, 158, -15.0),
        op("FINISH WALLS", "PROFILE", 6, 121, -15.0),
        op("FINISH FLOOR", "POCKET", 5, 97, -15.0),
        op("SPOT ALL", "DRILL", 10, 38, -3.0),
        op("DRILL M4", "DRILL", 11, 46, -14.0),
        op("TAP M4 HOLES", "TAPPING", 17, 39, -9.0),
        op("DRILL SCREWS 5.0", "DRILL", 13, 51, -24.0),
        op("OUTSIDE", "PROFILE", 3, 142, -23.0),
        op("CHAMFER TOP", "PROFILE", 22, 58, -1.0),
    ]),
    ("OUTSIDE", &[
        op("FACE OFF STOCK", "FACE", 1, 92, 0.0),
        op("CHAMFER BACK", "PROFILE", 22, 44, -0.6),
        op("ENGRAVE PART NUMBER", "ENGRAVING", 27, 83, -0.2),
    ]),
];

#[rustfmt::skip]
const BLADES: &[Setup] = &[
    ("OP10 - 5-AXIS", &[
        op("ROUGH HUB 3+2", "HSR", 7, 1_248, -44.0),
        op("ROUGH CHANNELS", "MULTIBLADE", 8, 2_935, -38.0),
        op("SEMI BLADES", "SWARF", 8, 1_410, -36.0),
        op("FINISH BLADES", "SWARF", 26, 3_274, -36.0),
        op("FINISH HUB", "MULTIBLADE", 9, 2_186, -40.0),
        op("LEADING EDGES", "SIM-5X", 9, 642, -12.0),
        op("BORE 8 H7", "DRILL", 14, 48, -50.0),
        op("REAM 8 H7", "DRILL", 21, 36, -50.0),
        op("BALANCING CUT", "PROFILE", 5, 118, -2.0),
    ]),
    ("OP20 - BACK FACE", &[
        op("FACE BACK", "FACE", 1, 102, 0.0),
        op("BACK CONTOUR", "PROFILE", 5, 173, -3.0),
        op("CHAMFER BORE", "PROFILE", 22, 24, -0.8),
    ]),
];

#[rustfmt::skip]
const SPROCKET: &[Setup] = &[
    ("SIDE 1 - TEETH", &[
        op("FACE TOP", "FACE", 1, 62, 0.0),
        op("ROUGH HUB", "HSR", 2, 351, -19.0),
        op("BORE", "BORING", 24, 104, -30.0),
        op("WINDOWS", "POCKET", 4, 298, -29.0),
        op("ROUGH TEETH", "PROFILE", 5, 462, -29.0),
        op("FINISH TEETH", "PROFILE", 6, 517, -29.0),
        op("CHAMFER TEETH", "PROFILE", 22, 139, -20.0),
        op("KEYWAY", "SLOT", 23, 86, -12.0),
    ]),
    ("SIDE 2 - BACK", &[
        op("FACE BACK", "FACE", 1, 71, 0.0),
        op("CHAMFER BACK", "PROFILE", 22, 133, -0.8),
    ]),
];

#[rustfmt::skip]
const CLEVIS: &[Setup] = &[
    ("SETUP 1 - FORK", &[
        op("FACE TOP", "FACE", 1, 44, 0.0),
        op("ROUGH OUTSIDE", "HSR", 2, 613, -66.0),
        op("ROUGH FORK", "SLOT", 4, 274, -46.0),
        op("FINISH FORK", "PROFILE", 4, 188, -46.0),
        op("RADII", "HSS", 8, 326, -20.0),
    ]),
    ("SETUP 2 - PIN BORE", &[
        op("SPOT BORE", "DRILL", 10, 14, -4.0),
        op("DRILL BORE", "DRILL", 16, 42, -58.0),
        op("BORE PIN", "PROFILE", 5, 96, -58.0),
        op("CHAMFER BORES", "PROFILE", 22, 34, -1.0),
    ]),
    ("SETUP 3 - SHANK", &[
        op("SHANK ROUGH", "PROFILE", 2, 241, -26.0),
        op("SHANK FINISH", "PROFILE", 3, 119, -26.0),
        op("DRILL SCREWS", "DRILL", 14, 58, -24.0),
        op("CHAMFER SHANK", "PROFILE", 22, 29, -1.0),
    ]),
];

#[rustfmt::skip]
const HEAT_SINK: &[Setup] = &[
    ("FINS", &[
        op("FACE TOP", "FACE", 1, 53, 0.0),
        op("ROUGH FINS", "SLOT", 6, 684, -13.0),
        op("FINISH FINS", "SLOT", 6, 731, -26.0),
        op("SPOT CORNERS", "DRILL", 10, 18, -28.4),
        op("DRILL CORNERS", "DRILL", 12, 27, -36.0),
        op("OUTSIDE", "PROFILE", 3, 118, -35.0),
        op("DEBURR", "PROFILE", 22, 164, -0.4),
    ]),
    ("BASE", &[
        op("FACE BASE", "FACE", 1, 77, 0.0),
        op("FLY FINISH", "FACE", 2, 142, -0.1),
    ]),
];

#[rustfmt::skip]
const RING: &[Setup] = &[
    ("SIDE 1", &[
        op("FACE TOP", "FACE", 1, 49, 0.0),
        op("OUTSIDE", "PROFILE", 2, 196, -12.0),
        op("SEAT ROUGH", "POCKET", 3, 227, -8.0),
        op("SEAT FINISH", "PROFILE", 5, 143, -8.0),
        op("SPOT M4", "DRILL", 10, 47, -2.6),
        op("DRILL M4", "DRILL", 11, 88, -12.0),
        op("TAP M4 HOLES", "TAPPING", 17, 79, -8.0),
        op("CHAMFER RIM", "PROFILE", 22, 41, -1.0),
    ]),
    ("SIDE 2", &[
        op("FACE BACK", "FACE", 1, 57, 0.0),
        op("CHAMFER BACK", "PROFILE", 22, 36, -0.5),
    ]),
];

#[rustfmt::skip]
const JAWS: &[Setup] = &[
    ("ON THE VISE", &[
        op("FACE JAWS", "FACE", 1, 38, 0.0),
        op("SEAT ROUGH", "PROFILE", 2, 147, -14.0),
        op("SEAT FINISH", "PROFILE", 3, 82, -14.0),
        op("RELIEF", "SLOT", 6, 45, -14.4),
        op("DEBURR", "PROFILE", 22, 28, -0.5),
    ]),
];

impl Shape {
    /// How it is made.
    pub fn setups(self) -> &'static [Setup] {
        match self {
            Shape::Flange(..) => FLANGE,
            Shape::Housing(_) => HOUSING,
            Shape::Bracket(_) => BRACKET,
            Shape::Manifold(_) => MANIFOLD,
            Shape::Cover(..) => COVER,
            Shape::Impeller(..) | Shape::Blisk(..) => BLADES,
            Shape::Sprocket(_) => SPROCKET,
            Shape::Clevis(_) => CLEVIS,
            Shape::HeatSink(..) => HEAT_SINK,
            Shape::Ring(_) => RING,
            Shape::Jaws(_) => JAWS,
        }
    }
}

/// How a project is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// One `.prz` file.
    Archive,
    /// A folder.
    Folder,
}

/// A project of the shop.
#[derive(Debug)]
pub struct Part {
    /// The folder of the customer, under `Jobs`.
    pub folder: &'static str,
    pub name: &'static str,
    pub shape: Shape,
    /// The machine as its post-processor calls it.
    pub post: &'static str,
    pub material: &'static str,
    pub stock: &'static str,
    /// How much longer it takes than others of its kind, in percent.
    pub effort: u32,
    /// Changed so many days ago.
    pub days: u32,
    pub layout: Layout,
    /// Pockets that hold another tool than in the rest of the shop.
    pub swaps: &'static [(u32, u32)],
}

const VF2: &str = "HAAS_VF2";
const HERMLE: &str = "HERMLE_C32_5X";
const MAKINO: &str = "MAKINO_A51_4X";
const BROTHER: &str = "BROTHER_S700";

/// How the shop calls its machines, and their posts.
pub const MACHINES: [(&str, &str); 4] = [
    (VF2, "Haas VF-2"),
    (HERMLE, "Hermle C32"),
    (MAKINO, "Makino a51"),
    (BROTHER, "Brother S700"),
];

const ACME: &str = "Acme Pumps";
const GLOBEX: &str = "Globex Aerospace";
const INITECH: &str = "Initech Robotics";
const LARKFIELD: &str = "Larkfield Marine";
const PINEHILL: &str = "Pinehill Optics";
pub const FIXTURES: &str = "Shop Fixtures";

const ALU: &str = "Aluminium 6061-T6";
const ALU_7075: &str = "Aluminium 7075-T651";
const STAINLESS: &str = "Stainless steel 316L";
const STEEL: &str = "Steel C45";
const CAST: &str = "Cast iron GG25";
const TITANIUM: &str = "Titanium Ti-6Al-4V";
const BRONZE: &str = "Bronze CuSn12";

const PLATE: &str = "Sawn plate";
const BAR: &str = "Round bar";
const BLOCK: &str = "Sawn block";
const CASTING: &str = "Casting";

const fn part(
    folder: &'static str,
    name: &'static str,
    shape: Shape,
    (post, material, stock): (&'static str, &'static str, &'static str),
    (effort, days): (u32, u32),
) -> Part {
    Part {
        folder,
        name,
        shape,
        post,
        material,
        stock,
        effort,
        days,
        layout: Layout::Archive,
        swaps: &[],
    }
}

impl Part {
    /// The number of its program: `1042` for `AP-1042 Bearing housing`.
    pub fn number(&self) -> String {
        let digits = self.name.chars().skip_while(|c| !c.is_ascii_digit());
        let digits: String = digits.take_while(char::is_ascii_digit).collect();
        format!("{digits:0>4}")
    }

    const fn swapped(self, swaps: &'static [(u32, u32)]) -> Self {
        Self { swaps, ..self }
    }

    const fn in_folder(self) -> Self {
        Self {
            layout: Layout::Folder,
            ..self
        }
    }
}

#[rustfmt::skip]
pub const PARTS: &[Part] = &[
    part(ACME, "AP-1061 Impeller 120", Shape::Impeller(120.0, 7), (HERMLE, STAINLESS, BAR), (100, 1)),
    part(ACME, "AP-1042 Bearing housing", Shape::Housing(52.0), (VF2, CAST, CASTING), (100, 3)).swapped(&[(3, 7)]),
    part(ACME, "AP-1055 Pump flange DN50", Shape::Flange(125.0, 54.0, 4), (VF2, STAINLESS, BAR), (100, 9)),
    part(ACME, "AP-1056 Pump flange DN80", Shape::Flange(160.0, 82.0, 8), (VF2, STAINLESS, BAR), (134, 9)).swapped(&[(3, 7), (16, 15)]),
    part(ACME, "AP-1068 Valve manifold", Shape::Manifold(132.0), (MAKINO, ALU, BLOCK), (100, 16)),
    part(ACME, "AP-1070 Seal cover", Shape::Cover(120.0, 90.0), (BROTHER, ALU, PLATE), (86, 31)),
    part(GLOBEX, "GX-2201 Turbine blisk", Shape::Blisk(170.0, 31), (HERMLE, TITANIUM, BAR), (236, 4)),
    part(GLOBEX, "GX-2207 Compressor wheel 90", Shape::Impeller(90.0, 9), (HERMLE, ALU_7075, BAR), (62, 12)),
    part(GLOBEX, "GX-2210 Hinge clevis", Shape::Clevis(48.0), (VF2, ALU_7075, BLOCK), (100, 6)).in_folder(),
    part(GLOBEX, "GX-2214 Gearbox cover", Shape::Cover(190.0, 130.0), (MAKINO, ALU_7075, PLATE), (172, 22)),
    part(GLOBEX, "GX-2218 Sensor bracket", Shape::Bracket(64.0), (BROTHER, ALU_7075, BLOCK), (74, 40)),
    part(INITECH, "IR-310 Joint bracket", Shape::Bracket(96.0), (VF2, ALU, BLOCK), (100, 2)).in_folder(),
    part(INITECH, "IR-318 Motor heat sink", Shape::HeatSink(110.0, 13), (BROTHER, ALU, BLOCK), (100, 11)).swapped(&[(6, 5)]),
    part(INITECH, "IR-322 Drive sprocket 28T", Shape::Sprocket(28), (VF2, STEEL, BAR), (100, 14)),
    part(INITECH, "IR-323 Drive sprocket 22T", Shape::Sprocket(22), (VF2, STEEL, BAR), (81, 14)),
    part(INITECH, "IR-325 Gripper ring", Shape::Ring(100.0), (BROTHER, ALU, PLATE), (90, 25)),
    part(INITECH, "IR-330 Controller housing", Shape::Cover(150.0, 100.0), (BROTHER, ALU, PLATE), (118, 5)),
    part(LARKFIELD, "LM-077 Shaft seal ring", Shape::Ring(140.0), (VF2, BRONZE, BAR), (132, 52)),
    part(LARKFIELD, "LM-081 Hydraulic manifold", Shape::Manifold(176.0), (MAKINO, STAINLESS, BLOCK), (188, 8)),
    part(LARKFIELD, "LM-084 Rudder clevis", Shape::Clevis(60.0), (VF2, STAINLESS, BLOCK), (164, 19)),
    part(LARKFIELD, "LM-090 Outlet flange DN100", Shape::Flange(200.0, 104.0, 8), (MAKINO, BRONZE, CASTING), (148, 67)),
    part(PINEHILL, "PO-512 Lens mount ring", Shape::Ring(78.0), (BROTHER, ALU, BAR), (76, 7)),
    part(PINEHILL, "PO-515 Camera heat sink", Shape::HeatSink(72.0, 9), (BROTHER, ALU, BLOCK), (58, 34)),
    part(PINEHILL, "PO-519 Mirror bracket", Shape::Bracket(80.0), (HERMLE, TITANIUM, BLOCK), (210, 28)),
    part(FIXTURES, "FX-01 Soft jaws 125", Shape::Jaws(125.0), (VF2, ALU, BLOCK), (100, 45)).in_folder(),
    part(FIXTURES, "FX-04 Fixture plate housing", Shape::Housing(44.0), (VF2, STEEL, PLATE), (88, 90)),
];

/// Programs of no CAM system: a name, and what it turns.
pub const TURNED: [(&str, u32, u32); 2] = [("BUSHING 20x35", 18, 35), ("SPACER 42x8", 37, 8)];
