//! The SolidCAM part file (`<project>.PRT`): the CAM tree and the part's
//! machining context.
//!
//! A binary file of the `CT32.` family (like `M.TAB` and the `JA#####`
//! operation files). Its strings are length-prefixed: a little-endian `u32`
//! byte count that includes a terminating NUL. The file opens with the
//! project name, then the number of CAM-tree items and the items in tree
//! order:
//!
//! - an operation: its name, immediately followed by its `JA#####` id;
//! - a setup, or a dividing line the user typed: its name alone; the seventh
//!   byte after it tells them apart. A dividing line right above a setup
//!   (`SIDE 2`, then `Setup_1`) names it. Older versions of SolidCAM have
//!   dividing lines only.
//!
//! The rest of the file is a stream of fields, like `M.TAB`: a `u32` key,
//! then a value; text values are length-prefixed strings. The fields read:
//!
//! | Key | Value |
//! |---|---|
//! | 22 | machine identifier (`HAAS_5X_AB_1(5)`) |
//! | 159 | model type (`SLDASM`) |
//! | 106 | the CAD model's path when the project was saved |
//! | 10642 | the project's own path then (`…\10018-X20048A-00.prz`) |
//! | 10634 | templates folder (`…\Tables\Metric\Templates\Default`): the units |
//! | 10690, 10691 | iMachining machine and work material (with iMachining only) |
//! | 10895 | iMachining database folder |
//!
//! Others seen: 2/3 operation name and id, 57/124 geometry, 123 drill
//! geometry, 10812/10925 stock and target, 11202 setups, 11132/11133
//! properties (`createDate_s` = `01-02-2020 03:04:05`).
//!
//! A file without those keys (another SolidCAM version) is read by position
//! instead: the machine before the model type, the model path after it, and
//! an iMachining material (one that states a hardness) before the
//! iMachining database path.

use std::sync::LazyLock;

use memchr::memmem;
use regex::Regex;

use cam_core::text::Letters;

use super::{builtin_regex, is_geometry_name, is_ja_folder};

/// Longest string accepted (paths included).
const MAX_STRING: usize = 1024;
/// Gap between two CAM-tree items (their flags), with room to spare.
const MAX_GAP: usize = 64;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PartOperation {
    pub name: String,
    /// The setup or the dividing line above it.
    pub setup: String,
    /// Its operation file (`JA00001`).
    pub ja: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PartFile {
    /// In CAM-tree order.
    pub operations: Vec<PartOperation>,
    /// The setups with operations, by name; without the dividing lines.
    pub setups: Vec<String>,
    pub machine: Option<String>,
    pub model_path: Option<String>,
    pub material: Option<String>,
    /// `mm` or `inch`.
    pub units: Option<&'static str>,
}

/// A SolidCAM part file starts with a `CT<digits>.` marker.
pub(crate) fn is_part_file(bytes: &[u8]) -> bool {
    bytes.starts_with(b"CT")
        && bytes
            .get(2..bytes.len().min(8))
            .and_then(|b| b.iter().position(|&c| c == b'.'))
            .is_some_and(|dot| dot > 0 && bytes[2..2 + dot].iter().all(u8::is_ascii_digit))
}

/// Parse a part file; `None` when `bytes` is not one.
pub(crate) fn parse_part(bytes: &[u8], letters: Letters) -> Option<PartFile> {
    if !is_part_file(bytes) {
        return None;
    }
    let (operations, setups) = tree(bytes, letters);
    let mut part = PartFile {
        operations,
        setups,
        units: units(bytes),
        ..PartFile::default()
    };
    if !fields(bytes, &mut part, letters) {
        context(bytes, &mut part, letters);
    }
    Some(part)
}

/// Keys of the part file's text fields.
mod key {
    pub const MACHINE: u32 = 22;
    pub const MODEL_TYPE: u32 = 159;
    pub const MODEL_PATH: u32 = 106;
    pub const TEMPLATES: u32 = 10634;
    pub const MATERIAL: u32 = 10691;
}

/// Every text field `key` (the key, then a length-prefixed string), with
/// the offset of its key.
fn texts(bytes: &[u8], key: u32, letters: Letters) -> Vec<(usize, String)> {
    memmem::find_iter(bytes, &key.to_le_bytes())
        .filter_map(|at| {
            string_at(bytes, at + 4, letters)
                .map(|(s, _)| (at, s.trim().to_string()))
                .filter(|(_, s)| !s.is_empty())
        })
        .collect()
}

/// Machine, model path and work material from their fields; `false` when
/// the file has none of them (it is then read by position).
fn fields(bytes: &[u8], part: &mut PartFile, letters: Letters) -> bool {
    let is_path = |s: &str| s.contains(['\\', '/']);
    let model_type = texts(bytes, key::MODEL_TYPE, letters)
        .into_iter()
        .find(|(_, s)| !is_path(s) && s.len() <= 16)
        .map(|(at, _)| at);
    // The machine field right before the model type, else the first one.
    let machines: Vec<(usize, String)> = texts(bytes, key::MACHINE, letters)
        .into_iter()
        .filter(|(_, s)| !is_path(s) && !is_geometry_name(s))
        .collect();
    part.machine = model_type
        .and_then(|mt| machines.iter().rev().find(|(at, _)| *at < mt))
        .or(machines.first())
        .map(|(_, s)| s.clone());
    part.model_path = texts(bytes, key::MODEL_PATH, letters)
        .into_iter()
        .find(|(_, s)| is_path(s))
        .map(|(_, s)| s);
    part.material = texts(bytes, key::MATERIAL, letters)
        .into_iter()
        .map(|(_, s)| s)
        .find(|s| !is_path(s) && !is_geometry_name(s));
    if let Some((_, templates)) = texts(bytes, key::TEMPLATES, letters).into_iter().next() {
        part.units = units(templates.as_bytes()).or(part.units);
    }
    part.machine.is_some() || part.model_path.is_some()
}

/// A length-prefixed string at `at`: its text and the offset after it.
fn string_at(bytes: &[u8], at: usize, letters: Letters) -> Option<(String, usize)> {
    let len = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
    if !(2..=MAX_STRING).contains(&len) {
        return None;
    }
    let end = at + 4 + len;
    let body = bytes.get(at + 4..end)?;
    let (body, nul) = body.split_at(len - 1);
    let printable = body.iter().all(|&b| b >= 0x20 && b != 0x7f);
    let readable = body.iter().any(u8::is_ascii_alphanumeric);
    (nul == [0] && printable && readable).then(|| (letters.decode(body).into_owned(), end))
}

/// The next string that starts within `MAX_GAP` bytes of `from`.
fn next_string(bytes: &[u8], from: usize, letters: Letters) -> Option<(usize, String, usize)> {
    (from..from + MAX_GAP).find_map(|at| string_at(bytes, at, letters).map(|(s, end)| (at, s, end)))
}

/// Marks a setup among the CAM-tree items that are no operations: the byte
/// `SETUP_AT` after its name (a dividing line has `0x7e` there).
const SETUP: u8 = 0x83;
const SETUP_AT: usize = 6;

/// The CAM tree: operations with the setup they are in, and the setups.
fn tree(bytes: &[u8], letters: Letters) -> (Vec<PartOperation>, Vec<String>) {
    let mut operations = Vec::new();
    let mut setups = Vec::new();
    // The project name is the first string; the item count is the `u32`
    // right before the first item.
    let Some((_, _, name_end)) =
        (8..256).find_map(|at| string_at(bytes, at, letters).map(|(s, end)| (at, s, end)))
    else {
        return (operations, setups);
    };
    let Some((first, count)) = (name_end..name_end + MAX_GAP).find_map(|at| {
        let count = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
        ((1..=100_000).contains(&count) && string_at(bytes, at + 4, letters).is_some())
            .then_some((at + 4, count))
    }) else {
        return (operations, setups);
    };

    // The other items since the last operation, and whether one is a setup.
    let mut labels: Vec<String> = Vec::new();
    let mut is_setup = false;
    let mut setup = String::new();
    let mut at = first;
    for _ in 0..count {
        let Some((_, name, end)) = next_string(bytes, at, letters) else {
            break;
        };
        match string_at(bytes, end, letters) {
            Some((id, id_end)) if is_ja_folder(&id) => {
                if !labels.is_empty() {
                    setup = setup_label(&labels);
                    labels.clear();
                    if std::mem::take(&mut is_setup) {
                        setups.push(setup.clone());
                    }
                }
                operations.push(PartOperation {
                    name: name.trim().to_string(),
                    setup: setup.clone(),
                    ja: id.trim().to_string(),
                });
                at = id_end;
            }
            _ => {
                labels.push(name.trim().to_string());
                is_setup |= bytes.get(end + SETUP_AT) == Some(&SETUP);
                at = end;
            }
        }
    }
    (operations, setups)
}

static DEFAULT_SETUP: LazyLock<Regex> = LazyLock::new(|| builtin_regex(r"^Setup(_\d+)?$"));

/// The name of a setup from the items that open it: the names the user gave,
/// or the default one (`Setup_1`) when there is no other.
fn setup_label(labels: &[String]) -> String {
    let given: Vec<&str> = labels
        .iter()
        .map(String::as_str)
        .filter(|l| !l.is_empty() && !DEFAULT_SETUP.is_match(l))
        .collect();
    if given.is_empty() {
        labels.last().cloned().unwrap_or_default()
    } else {
        given.join(" / ")
    }
}

fn units(bytes: &[u8]) -> Option<&'static str> {
    if memmem::find(bytes, br"\Tables\Metric\").is_some() {
        Some("mm")
    } else if memmem::find(bytes, br"\Tables\Inch\").is_some() {
        Some("inch")
    } else {
        None
    }
}

/// Material names of the iMachining database carry a hardness
/// (`Alloy Steels_200BHN-93HRB`).
static MATERIAL: LazyLock<Regex> =
    LazyLock::new(|| builtin_regex(r"(?i)\d\s*BHN|\bHR[ABC]\b|\d\s*HR[ABC]"));

/// Machine, model path and work material: the strings around the model type.
fn context(bytes: &[u8], part: &mut PartFile, letters: Letters) {
    let Some(marker) = memmem::find_iter(bytes, b"SLD")
        .filter_map(|i| i.checked_sub(4))
        .find_map(|at| {
            string_at(bytes, at, letters)
                .filter(|(s, _)| {
                    s.eq_ignore_ascii_case("SLDASM") || s.eq_ignore_ascii_case("SLDPRT")
                })
                .map(|(_, end)| (at, end))
        })
    else {
        return;
    };
    let (marker_at, marker_end) = marker;

    // The machine identifier is the string that ends right before the marker.
    part.machine = (marker_at.saturating_sub(MAX_STRING + 4)..marker_at)
        .rev()
        .find_map(|at| string_at(bytes, at, letters).filter(|(_, end)| *end == marker_at))
        .map(|(s, _)| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.contains(['\\', '/']) && !is_geometry_name(s));

    // Then the model path, the iMachining machine and material, and the
    // iMachining database path.
    let mut strings = Vec::new();
    let mut at = marker_end;
    while strings.len() < 5 {
        let Some((_, s, end)) = next_string(bytes, at, letters) else {
            break;
        };
        let database = s.to_ascii_lowercase().ends_with(r"\idatabase");
        strings.push(s);
        if database {
            break;
        }
        at = end;
    }
    let Some(model) = strings.first().filter(|s| s.contains(['\\', '/'])) else {
        return;
    };
    part.model_path = Some(model.trim().to_string());
    if let Some(database) = strings
        .iter()
        .position(|s| s.to_ascii_lowercase().ends_with(r"\idatabase"))
    {
        // With iMachining, its machine and work material sit there; other
        // projects have other strings in that place (geometry names), so
        // only a material of the iMachining database counts: it states a
        // hardness (`Alloy Steels_200BHN-93HRB`).
        part.material = strings[1..database]
            .iter()
            .rev()
            .map(|s| s.trim())
            .find(|s| MATERIAL.is_match(s) && !is_geometry_name(s))
            .map(str::to_string);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A text field: its key, then a length-prefixed string.
    pub(crate) fn field(key: u32, s: &str) -> Vec<u8> {
        let mut out = key.to_le_bytes().to_vec();
        out.extend(lp(s));
        out
    }

    /// A length-prefixed string.
    pub(crate) fn lp(s: &str) -> Vec<u8> {
        let mut out = u32::try_from(s.len() + 1).unwrap().to_le_bytes().to_vec();
        out.extend_from_slice(s.as_bytes());
        out.push(0);
        out
    }

    /// A part file laid out like the SolidCAM 2024 samples.
    pub(crate) fn sample() -> Vec<u8> {
        part_file(&[
            ("Setup", None),
            ("ROUGH_contour", Some("JA00001")),
            ("DRILL 3_CEN D 3", Some("JA00002")),
            ("SIDE 2", None),
            ("Setup_1", None),
            ("CHAMFER_contour5", Some("JA00003")),
        ])
    }

    /// `items` of the CAM tree: operations with their id, setups (`Setup…`)
    /// and dividing lines without one.
    fn part_file(items: &[(&str, Option<&str>)]) -> Vec<u8> {
        let mut b = b"CT32.\0\x02\0\x22\0\0\0\x05\0\0\0".to_vec();
        b.resize(0x32, 0);
        b.extend(lp("S100000001-00"));
        b.extend([0; 20]);
        b.extend(u32::try_from(items.len()).unwrap().to_le_bytes());
        for (name, id) in items {
            b.extend(lp(name));
            if let Some(id) = id {
                b.extend(lp(id));
                b.extend([0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            } else {
                let code = if name.starts_with("Setup") {
                    0x83
                } else {
                    0x7e
                };
                b.extend([1, 0, 0, 0, 0, 0, code, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            }
        }
        b.extend([0xff, 0xff, 0xff, 0xff, 6, 0x23, 8, 0, 0x55, 0, 0, 0, 1]);
        b.extend(field(124, "contour"));
        b.extend([0; 7]);
        b.extend(field(22, "DOOSAN_DNM-4500"));
        b.extend([0x2c, 0, 0, 0, 0, 0, 0, 0]);
        b.extend(field(159, "SLDASM"));
        b.extend(field(
            106,
            r"C:\Solidcam_jobs\ACME\S100000001-00-REV-A\MODEL\S100000001-00.SLDPRT",
        ));
        b.extend([0x29, 0, 0, 1, 0, 0, 0, 0]);
        b.extend(field(10690, "Haas_SS"));
        b.extend(field(10691, "Alloy Steels_200BHN-93HRB"));
        b.extend(field(
            10895,
            r"C:\Users\Public\Documents\SolidCAM\SolidCAM2024\Tables\iDatabase",
        ));
        b.extend([7; 40]);
        b.extend(field(
            10634,
            r"C:\Users\Public\Documents\SolidCAM\SolidCAM2024\Tables\Metric\Templates\Default",
        ));
        b
    }

    #[test]
    fn tree_and_context() {
        let part = parse_part(&sample(), Letters::new(None)).unwrap();
        let ops: Vec<(&str, &str)> = part
            .operations
            .iter()
            .map(|o| (o.name.as_str(), o.setup.as_str()))
            .collect();
        assert_eq!(
            ops,
            [
                ("ROUGH_contour", "Setup"),
                ("DRILL 3_CEN D 3", "Setup"),
                ("CHAMFER_contour5", "SIDE 2"),
            ]
        );
        assert_eq!(part.setups, ["Setup", "SIDE 2"]);
        assert_eq!(part.machine.as_deref(), Some("DOOSAN_DNM-4500"));
        assert_eq!(
            part.model_path.as_deref(),
            Some(r"C:\Solidcam_jobs\ACME\S100000001-00-REV-A\MODEL\S100000001-00.SLDPRT")
        );
        assert_eq!(part.material.as_deref(), Some("Alloy Steels_200BHN-93HRB"));
        assert_eq!(part.units, Some("mm"));
    }

    #[test]
    fn without_imachining_there_is_no_material() {
        let mut b = b"CT32.\0\x02\0\x1d\0\0\0\x01\0\0\0".to_vec();
        b.resize(0x32, 0);
        b.extend(lp("10018-X20048A-00"));
        b.extend([0; 20]);
        b.extend(1u32.to_le_bytes());
        b.extend(lp("F_contour"));
        b.extend(lp("JA00004"));
        b.extend([0; 14]);
        b.extend(lp("HAAS_UMC500_M97"));
        b.extend(lp("SLDASM"));
        b.extend(lp(r"C:\PARTS\ACME\10018.SLDPRT"));
        b.extend(lp(
            r"C:\Users\Public\Documents\SolidCAM\SolidCAM2017\Tables\iDatabase",
        ));
        let part = parse_part(&b, Letters::new(None)).unwrap();
        assert_eq!(part.operations.len(), 1);
        assert_eq!(part.operations[0].setup, "", "one setup, never named");
        assert_eq!(part.machine.as_deref(), Some("HAAS_UMC500_M97"));
        assert_eq!(part.material, None);
        assert_eq!(part.units, None);
    }

    /// Projects without iMachining have geometry names where the material
    /// would be: they are no material.
    #[test]
    fn geometry_names_are_no_material() {
        let mut b = b"CT32.\0\x02\0\x22\0\0\0\x05\0\0\0".to_vec();
        b.resize(0x32, 0);
        b.extend(lp("DEF10001A"));
        b.extend([0; 20]);
        b.extend(1u32.to_le_bytes());
        b.extend(lp("F_contour8"));
        b.extend(lp("JA00004"));
        b.extend([0; 14]);
        b.extend(lp("Machine-5X"));
        b.extend(lp("SLDASM"));
        b.extend(lp(r"C:\PARTS\DEF10001A.SLDPRT"));
        b.extend(lp("contour86"));
        b.extend(lp("contour8"));
        b.extend(lp(
            r"C:\Users\Public\Documents\SolidCAM\SolidCAM2020\Tables\iDatabase",
        ));
        let part = parse_part(&b, Letters::new(None)).unwrap();
        assert_eq!(part.machine.as_deref(), Some("Machine-5X"));
        assert_eq!(part.material, None);
    }

    /// Fields are read by key wherever they are, and their neighbours do not
    /// matter: a geometry name next to the material field is no material.
    #[test]
    fn fields_by_key() {
        let mut b = b"CT32.\0\x02\0".to_vec();
        b.extend(field(124, "contour86"));
        b.extend(field(22, "Machine-5X"));
        b.extend(field(159, "SLDPRT"));
        b.extend(field(106, r"D:\Jobs\Acme Corp\DEF10001A\model.SLDPRT"));
        b.extend(field(124, "contour8"));
        b.extend(field(
            10895,
            r"C:\Users\Public\Documents\SolidCAM\SolidCAM2020\Tables\iDatabase",
        ));
        b.extend(field(
            10634,
            r"C:\SolidCAM2020\Tables\Inch\Templates\Default",
        ));
        let part = parse_part(&b, Letters::new(None)).unwrap();
        assert_eq!(part.machine.as_deref(), Some("Machine-5X"));
        assert_eq!(
            part.model_path.as_deref(),
            Some(r"D:\Jobs\Acme Corp\DEF10001A\model.SLDPRT")
        );
        assert_eq!(part.material, None, "no material field");
        assert_eq!(part.units, Some("inch"));

        b.extend(field(10691, "Titanium Alloys_300BHN"));
        assert_eq!(
            parse_part(&b, Letters::new(None))
                .unwrap()
                .material
                .as_deref(),
            Some("Titanium Alloys_300BHN")
        );
    }

    /// Dividing lines group the operations, but are no setups; setups without
    /// operations are left out.
    #[test]
    fn dividing_lines_are_no_setups() {
        let tree = |items: &[(&str, Option<&str>)]| {
            let part = parse_part(&part_file(items), Letters::new(None)).unwrap();
            let groups: Vec<String> = part.operations.into_iter().map(|o| o.setup).collect();
            (groups, part.setups)
        };
        let (groups, setups) = tree(&[
            ("F_contour", Some("JA00001")),
            ("TURNED OVER", None),
            ("F_contour1", Some("JA00002")),
        ]);
        assert_eq!(groups, ["", "TURNED OVER"]);
        assert_eq!(setups, [] as [std::string::String; 0]);
        let (groups, setups) = tree(&[
            ("Setup", None),
            ("F_contour", Some("JA00001")),
            ("FINISHING", None),
            ("F_contour1", Some("JA00002")),
            ("Setup_1", None),
        ]);
        assert_eq!(groups, ["Setup", "FINISHING"]);
        assert_eq!(setups, ["Setup"]);
    }

    #[test]
    fn setup_labels() {
        let l = |v: &[&str]| {
            setup_label(
                &v.iter()
                    .map(std::string::ToString::to_string)
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(l(&["Setup"]), "Setup");
        assert_eq!(l(&["SIDE 2 ROUGHING", "Setup_1"]), "SIDE 2 ROUGHING");
        assert_eq!(l(&["PREPARATION 1"]), "PREPARATION 1");
    }

    #[test]
    fn other_files_are_not_part_files() {
        assert!(is_part_file(b"CT32.\0"));
        assert!(!is_part_file(b"ISO-10303-21;"));
        assert!(!is_part_file(b"CT.\0"));
        assert!(parse_part(b"\x00\x01binary NX part", Letters::new(None)).is_none());
    }
}
