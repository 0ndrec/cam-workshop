//! Structured project files: operation XML, the `ToolTable.tlp` tool library
//! and the binary `M.TAB` tool table.

use std::sync::LazyLock;

use memchr::memmem;
use regex::Regex;
use roxmltree::{Document, Node};

use cam_core::model::{OperationData, ToolData, ToolSource};
use cam_core::text::{self, Letters};

use super::builtin_regex;

/// One operation from a `JA*.dat.xml` file; `None` without a job name.
pub(crate) fn parse_operation(bytes: &[u8], letters: Letters) -> Option<OperationData> {
    let xml = letters.decode(bytes);
    let doc = Document::parse(&xml)
        .inspect_err(|e| {
            tracing::debug!(
                name: "operation.file.invalid",
                { error = %e },
                "operation file is no XML"
            );
        })
        .ok()?;
    let root = doc.root_element();
    let field = |name: &str| {
        root.children()
            .find(|n| n.has_tag_name(name))
            .and_then(|n| n.text())
            .map_or("", str::trim)
    };
    let number = |name: &str| text::parse_f64(field(name)).unwrap_or(0.0);
    let job_name = field("JobName");
    if job_name.is_empty() {
        return None;
    }
    Some(OperationData {
        job_name: job_name.to_string(),
        time_total: field("Time").to_string(),
        length_total: number("Length"),
        time_xy: field("TimeXY").to_string(),
        length_xy: number("LengthXY"),
        bbox_min: [number("Bx0"), number("By0"), number("Bz0")],
        bbox_max: [number("Bx1"), number("By1"), number("Bz1")],
        ..OperationData::default()
    })
}

/// What a `ToolTable.tlp` says.
#[derive(Debug, Default)]
pub(crate) struct ToolTable {
    /// Machine/post identifier, from the root's `Machine` attribute.
    pub machine: Option<String>,
    /// Work material the cutting conditions are for (`WorkMaterial`).
    pub material: Option<String>,
    /// The tools of the kit (see [`in_kit`]).
    pub tools: Vec<ToolData>,
}

/// Parse a `ToolTable.tlp` (XML that calls itself ISO-8859-1, in the letters of
/// the Windows that wrote it).
pub(crate) fn parse_tool_table(bytes: &[u8], file_name: &str, letters: Letters) -> ToolTable {
    let xml = letters.decode(bytes);
    // The file opens with a bogus `<!--xml version...-->` line; start at the root.
    let start = xml
        .find("<ToolsItemsManager")
        .or_else(|| xml.find('<'))
        .unwrap_or(0);
    let doc = match Document::parse(&xml[start..]) {
        Ok(doc) => doc,
        Err(e) => {
            tracing::debug!(
                name: "tool_table.invalid",
                { file.name = file_name, error = %e },
                "tool table is no XML"
            );
            return ToolTable::default();
        }
    };
    let root = doc.root_element();
    let attribute = |node: Node<'_, '_>, name: &str| {
        node.attribute(name)
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
    };
    ToolTable {
        machine: attribute(root, "Machine"),
        material: root
            .descendants()
            .filter(|n| n.has_tag_name("CC"))
            .find_map(|cc| attribute(cc, "WorkMaterial")),
        tools: kit(root)
            .into_iter()
            .filter_map(|comp| tool_from_comp(comp, file_name))
            .collect(),
    }
}

/// The tools of the kit: the root's components (the components nested in a
/// tool are its holder and cutter), those [`in_kit`] when any is.
fn kit<'a, 'i>(root: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    let is_tool = |n: &Node<'_, '_>| n.has_tag_name("CompTool") && n.has_attribute("ToolNumber");
    let mut tools: Vec<Node> = root
        .children()
        .filter(|n| n.has_tag_name("Components"))
        .flat_map(|c| c.children())
        .filter(is_tool)
        .collect();
    if tools.is_empty() {
        tools = root.descendants().filter(is_tool).collect();
    }
    if tools.iter().any(|t| in_kit(*t)) {
        tools.retain(|t| in_kit(*t));
    }
    tools
}

/// A tool of the kit is loaded on a device of the machine (its magazine:
/// `LoadedOnDeviceId`) or belongs to one (`DeviceId`). The file also keeps
/// tools on no device, which SolidCAM does not list as the project's: in the
/// samples, tools no operation uses and the old copies of renumbered tools
/// (`T13` beside its copy `T190`).
fn in_kit(tool: Node<'_, '_>) -> bool {
    ["LoadedOnDeviceId", "DeviceId"].into_iter().any(|name| {
        tool.attribute(name)
            .and_then(text::parse_u32)
            .is_some_and(|device| device != 0)
    })
}

fn tool_from_comp(comp: Node<'_, '_>, file_name: &str) -> Option<ToolData> {
    let tool_number = text::parse_u32(comp.attribute("ToolNumber")?).unwrap_or(0);
    // The holder is the first nested CompTool with a Name; the cutter is the
    // (last) nested CompTool that carries a Description.
    let mut holder = "";
    let mut cutter = None;
    for sub in comp
        .descendants()
        .skip(1)
        .filter(|n| n.has_tag_name("CompTool"))
    {
        if sub.attribute("Description").is_some_and(|d| !d.is_empty()) {
            cutter = Some(sub);
        } else if holder.is_empty() {
            holder = sub.attribute("Name").unwrap_or("");
        }
    }
    let cutter_type = cutter.and_then(|c| c.attribute("Name")).unwrap_or("");
    let description = cutter
        .and_then(|c| c.attribute("Description"))
        .unwrap_or("");
    let shape = cutter.and_then(|c| {
        c.children()
            .find(|n| n.has_tag_name("Shape"))
            .or_else(|| c.descendants().find(|n| n.has_tag_name("Shape")))
    });
    let shape_value = |name: &str| {
        shape
            .and_then(|s| s.descendants().find(|n| n.has_tag_name(name)))
            .and_then(|n| n.attribute("Val"))
            .and_then(text::parse_f64)
            .unwrap_or(0.0)
    };
    let tidy = |s: &str| {
        text::collapse_whitespace(s)
            .trim_matches([' ', '.', '-', '*', '_'])
            .to_string()
    };
    let name = [tidy(description), tidy(cutter_type)]
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or_else(|| format!("Tool {tool_number}"));
    let total_length = shape_value("TL");
    // How deep the cutter sits in the holder: `<Mounting><MountingPos z=…>`.
    let mounted = cutter
        .and_then(|c| c.children().find(|n| n.has_tag_name("Mounting")))
        .and_then(|m| m.children().find(|n| n.has_tag_name("MountingPos")))
        .and_then(|p| p.attribute("z"))
        .and_then(text::parse_f64)
        .unwrap_or(0.0);
    let stick_out = if mounted > 0.0 && total_length > mounted {
        total_length - mounted
    } else {
        0.0
    };
    Some(ToolData {
        cutting_length: shape_value("CL"),
        total_length,
        stick_out,
        tool_number,
        diameter: shape_value("D"),
        name: text::truncate_chars(&name, 120).to_string(),
        file_name: file_name.to_string(),
        tool_type: cutter_type.to_uppercase(),
        holder: holder.to_string(),
        corner_radius: shape_value("R"),
        flutes: shape
            .and_then(|s| s.attribute("NumFlutes"))
            .and_then(text::parse_u32)
            .unwrap_or(0),
        source: ToolSource::Tlp,
        ..ToolData::default()
    })
}

/// Keys 302 and 303 that open a tool of `M.TAB`; its number follows.
const MTAB_TOOL: [u8; 8] = [0x2e, 0x01, 0, 0, 0x2f, 0x01, 0, 0];
/// Key of the machine identifier in the header of `M.TAB`.
const MTAB_MACHINE: u32 = 11001;
/// Key of a tool's reference count in `M.TAB` (see [`mtab_tools`]).
const MTAB_REFERENCES: u32 = 10472;

/// The first 4-byte field `key` (the key, the byte count 4, the value).
fn mtab_u32(bytes: &[u8], key: u32) -> Option<u32> {
    let mut field = key.to_le_bytes().to_vec();
    field.extend(4u32.to_le_bytes());
    let at = memmem::find(bytes, &field)? + 8;
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The first text field `key` of `M.TAB` bytes: the key, a `u32` byte
/// count, the text and a NUL.
fn mtab_text(bytes: &[u8], key: u32, letters: Letters) -> Option<String> {
    memmem::find_iter(bytes, &key.to_le_bytes()).find_map(|at| {
        let len = u32::from_le_bytes(bytes.get(at + 4..at + 8)?.try_into().ok()?);
        let len = usize::try_from(len)
            .ok()
            .filter(|l| (2..=256).contains(l))?;
        let body = bytes.get(at + 8..at + 8 + len)?;
        let (body, nul) = body.split_at(len - 1);
        (nul == [0] && body.iter().all(|&b| b >= 0x20 && b != 0x7f))
            .then(|| {
                text::collapse_whitespace(&letters.decode(body))
                    .trim()
                    .to_string()
            })
            .filter(|t| !t.is_empty())
    })
}

/// The tools of a binary `M.TAB`, the tool table archives carry instead of
/// `ToolTable.tlp` (every tool of the project, posted or not).
///
/// The file is a stream of fields: a little-endian `u32` key, then an `f32`
/// (lengths) or a `u32` byte count and the bytes (text, NUL included). A tool
/// opens with keys 302 and 303 and its number; its fields include:
///
/// | Key | Value | Key | Value |
/// |---|---|---|---|
/// | 305 | name (`MILL D12 R0.75`) | 321 | diameter |
/// | 402 | cutter type | 322 | corner radius |
/// | 429 | holder (`BT40 SRK 12x50`) | 327 | outside holder length (OHL) |
/// | 10702, 435 | holder base (`BT40`) | 432 | overall length |
/// | 10472 | references | 433 | cutting length (CL) |
///
/// The references count the operations that use the tool, posted or not,
/// most files with one more for a used tool (see `table_uses` in the
/// extractor). Tools no operation uses have 0: they are tools of the table
/// all the same (a machine's standard set, of which a part uses a few).
///
/// Two records may share a number (the DEF samples have two `T20`). Those
/// operations refer to are all kept, each a tool of its own (`DEF10002A`
/// uses both its `T20`s, a mill and a drill); a record of a number no
/// operation uses is kept only when it is the first of that number.
pub(crate) fn mtab_tools(bytes: &[u8], letters: Letters) -> Vec<MtabTool> {
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    let starts: Vec<usize> = memmem::find_iter(bytes, &MTAB_TOOL)
        .filter(|&at| u32_at(at + 8).is_some_and(|n| (1..100_000).contains(&n)))
        .collect();
    let tools: Vec<MtabTool> = starts
        .iter()
        .enumerate()
        .filter_map(|(i, &start)| {
            let end = starts.get(i + 1).copied().unwrap_or(bytes.len());
            let record = &bytes[start..end];
            let number = u32_at(start + 8)?;
            // The first field of `key` in the record.
            let positions =
                |key: u32| memmem::find_iter(record, &key.to_le_bytes()).collect::<Vec<_>>();
            let length = |key: u32| -> f64 {
                positions(key)
                    .into_iter()
                    .find_map(|at| {
                        let v = f32::from_le_bytes(record.get(at + 4..at + 8)?.try_into().ok()?);
                        (v.is_finite() && (0.0..=10_000.0).contains(&v)).then_some(v)
                    })
                    // Values are stored as f32: 0.75, not 0.75000001.
                    .map_or(0.0, |v| (f64::from(v) * 1e4).round() / 1e4)
            };
            let text = |key: u32| mtab_text(record, key, letters);
            let references = mtab_u32(record, MTAB_REFERENCES);
            let tool_type = text(402).unwrap_or_default().to_uppercase();
            let name = text(305)
                .or_else(|| (!tool_type.is_empty()).then(|| tool_type.clone()))
                .unwrap_or_else(|| format!("Tool {number}"));
            Some(ToolData {
                tool_number: number,
                diameter: length(321),
                name: text::truncate_chars(&name, 120).to_string(),
                file_name: "M.TAB".to_string(),
                tool_type,
                holder: text(429)
                    .or_else(|| text(10702))
                    .or_else(|| text(435))
                    .unwrap_or_default(),
                corner_radius: length(322),
                source: ToolSource::Mtab,
                cutting_length: length(433),
                total_length: length(432),
                stick_out: length(327),
                ..ToolData::default()
            })
            .map(|tool| MtabTool { tool, references })
        })
        .collect::<Vec<_>>();
    let used = |t: &MtabTool| t.references.is_some_and(|r| r > 0);
    let mut kept: Vec<MtabTool> = Vec::with_capacity(tools.len());
    for tool in tools {
        let number = tool.tool.tool_number;
        let same: Vec<usize> = (0..kept.len())
            .filter(|&i| kept[i].tool.tool_number == number)
            .collect();
        match same.as_slice() {
            [] => kept.push(tool),
            // An unused first record gives way to a used one.
            [only] if !used(&kept[*only]) && used(&tool) => kept[*only] = tool,
            _ if used(&tool) => kept.push(tool),
            _ => {}
        }
    }
    kept
}

/// Keys of an operation file (`JA#####`, archives up to SolidCAM 2019) that
/// hold the number of the operation's tool, each as `[key][4][number]`.
const JA_TOOL: [u32; 3] = [10259, 10263, 10271];

/// The number of the tool an operation file names: field 10259 when it is
/// set and the other two agree. SolidCAM 2024 files keep 0 there.
pub(crate) fn ja_tool_number(bytes: &[u8]) -> Option<u32> {
    let [first, others @ ..] = JA_TOOL.map(|key| mtab_u32(bytes, key));
    let number = first.filter(|&n| n > 0)?;
    others
        .iter()
        .all(|o| o.is_none_or(|o| o == number))
        .then_some(number)
}

/// A tool of `M.TAB` with its reference count (field 10472).
#[derive(Debug, Clone)]
pub(crate) struct MtabTool {
    pub tool: ToolData,
    pub references: Option<u32>,
}

/// Machine/controller brands that identify a SolidCAM machine-post token.
static MACHINE_BRAND: LazyLock<Regex> = LazyLock::new(|| {
    builtin_regex(
        r"(?i)HAAS|DMG|DMU|DMC|MAZAK|MORI|NLX|NHX|FANUC|OKUMA|MAKINO|MATSUURA|HERMLE|GROB|DECKEL|HURCO|BROTHER|DOOSAN|MILLTURN|SPINNER|CHIRON|KERN|WILLEMIN|KITAMURA|BRIDGEPORT|FADAL|TORNOS|CITIZEN|STAR|HEIDENHAIN|SIEMENS|FIDIA",
    )
});
static VERSION_MARKER: LazyLock<Regex> = LazyLock::new(|| builtin_regex(r"^CT\d+\.?$"));

/// Mine the binary `M.TAB`: up to 400 of its readable strings joined by
/// newlines (searchable), and the machine/post identifier.
///
/// The identifier is the header's machine field (key 11001), before the
/// first tool. A file without that field only gets a guess from its header
/// strings (a machine brand, or `_` and a digit) — never from the tools'
/// names, which follow the header and often look alike (`ROUGH_12 AL`).
pub(crate) fn parse_mtab(bytes: &[u8], letters: Letters) -> (String, Option<String>) {
    let strings: Vec<&str> = text::printable_runs(bytes, 3)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(400)
        .collect();
    let header = &bytes[..memmem::find(bytes, &MTAB_TOOL).unwrap_or(bytes.len())];
    // Some files hold a placeholder there (`0`).
    let identifier = mtab_text(header, MTAB_MACHINE, letters)
        .filter(|id| id.chars().any(char::is_alphabetic))
        .or_else(|| {
            text::printable_runs(header, 3)
                .map(str::trim)
                .take(8)
                .find(|s| {
                    !VERSION_MARKER.is_match(s)
                        && (MACHINE_BRAND.is_match(s)
                            || (s.contains('_') && s.bytes().any(|b| b.is_ascii_digit())))
                })
                .map(str::to_string)
        });
    (strings.join("\n"), identifier)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn operation_xml() {
        let xml = b"<?xml version=\"1.0\"?><Op><JobName>F_contour46</JobName><Time>  0:02:18</Time><Length>1124.11</Length><Bx0>-11.359</Bx0><Bz1>2.</Bz1></Op>";
        let op = parse_operation(xml, Letters::new(None)).unwrap();
        assert_eq!(op.job_name, "F_contour46");
        assert_eq!(op.time_total, "0:02:18");
        assert_eq!(op.length_total, 1124.11);
        assert_eq!(op.bbox_min[0], -11.359);
        assert_eq!(op.bbox_max[2], 2.0);
        assert!(parse_operation(b"<Op><Time>1</Time></Op>", Letters::new(None)).is_none());
    }

    #[test]
    fn tool_table() {
        let tlp = "<!--xml version=\"1.0\"-->\n<ToolsItemsManager Machine=\"Haas_3X_SUB_M97\">\
            <CompTool ToolNumber=\"20\"><CompTool Name=\"BT40 ER 32x100\">\
            <CompTool Name=\"bull nose mill\" Description=\"CORE MILL 12 L 40 ER 32 L 100\">\
            <Mounting><MountingPos z=\"40\"/></Mounting>\
            <Shape NumFlutes=\"5\"><LenParams><CL Val=\"25\"/><D Val=\"12\"/><R Val=\"0.5\"/>\
            <TL Val=\"80\"/></LenParams></Shape>\
            <CuttingConditionsList><CC WorkMaterial=\"\"/><CC WorkMaterial=\"Alloy Steels_200BHN-93HRB\"/>\
            </CuttingConditionsList>\
            </CompTool></CompTool></CompTool></ToolsItemsManager>";
        let table = parse_tool_table(tlp.as_bytes(), "ToolTable.tlp", Letters::new(None));
        assert_eq!(table.machine.as_deref(), Some("Haas_3X_SUB_M97"));
        assert_eq!(table.material.as_deref(), Some("Alloy Steels_200BHN-93HRB"));
        let tools = table.tools;
        assert_eq!(tools.len(), 1);
        let t = &tools[0];
        assert_eq!(
            (t.cutting_length, t.total_length, t.stick_out),
            (25.0, 80.0, 40.0),
            "80 long, 40 of it in the holder"
        );
        assert_eq!(
            (t.tool_number, t.diameter, t.corner_radius, t.flutes),
            (20, 12.0, 0.5, 5)
        );
        assert_eq!(
            (t.tool_type.as_str(), t.holder.as_str()),
            ("BULL NOSE MILL", "BT40 ER 32x100")
        );
        assert_eq!(t.name, "CORE MILL 12 L 40 ER 32 L 100");
    }

    /// Tools on no device of the machine are not in the kit.
    #[test]
    fn tools_outside_the_kit() {
        let tool = |number: u32, device: u32, loaded: u32, name: &str| {
            format!(
                "<CompTool ToolNumber=\"{number}\" DeviceId=\"{device}\" LoadedOnDeviceId=\"{loaded}\">\
                 <Components><CompTool Name=\"BT40\"/><CompTool Name=\"end mill\" Description=\"{name}\"/>\
                 </Components></CompTool>"
            )
        };
        let tlp = |tools: &[String]| {
            format!(
                "<!--xml-->\n<ToolsItemsManager Istoolkit=\"1\"><Components>{}</Components></ToolsItemsManager>",
                tools.concat()
            )
        };
        let numbers = |xml: String| -> Vec<u32> {
            parse_tool_table(xml.as_bytes(), "ToolTable.tlp", Letters::new(None))
                .tools
                .iter()
                .map(|t| t.tool_number)
                .collect()
        };
        assert_eq!(
            numbers(tlp(&[
                tool(13, 0, 0, "FINISH 12"),
                tool(17, 1, 0, "FAST MILL 6"),
                tool(20, 0, 1, "CORE MILL 12"),
                tool(190, 0, 1, "FINISH 12"),
            ])),
            [17, 20, 190],
            "T13 is on no device"
        );
        // A file whose tools are all on no device lists them all.
        assert_eq!(
            numbers(tlp(&[tool(1, 0, 0, "A"), tool(2, 0, 0, "B")])),
            [1, 2]
        );
    }

    /// An `M.TAB` tool as SolidCAM writes it: keys 302, 303, the number, then
    /// text and length fields among others.
    pub(crate) fn mtab_tool(
        number: u32,
        name: &str,
        kind: &str,
        holder: &str,
        lengths: [(u32, f32); 5],
    ) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(MTAB_TOOL);
        b.extend(number.to_le_bytes());
        let text = |b: &mut Vec<u8>, key: u32, value: &str| {
            b.extend(key.to_le_bytes());
            b.extend(u32::try_from(value.len() + 1).unwrap().to_le_bytes());
            b.extend(value.as_bytes());
            b.push(0);
        };
        b.extend([0x6e, 0x2a, 0, 0, 4, 0, 0, 0, 1, 0, 0, 0]);
        text(&mut b, 305, name);
        text(&mut b, 429, holder);
        for (key, value) in lengths {
            b.extend(key.to_le_bytes());
            b.extend(value.to_le_bytes());
        }
        text(&mut b, 402, kind);
        b
    }

    #[test]
    fn mtab_tool_table() {
        let mut bytes = b"CT32.\0\x02HAAS_UMC500_M97\0".to_vec();
        bytes.extend(mtab_tool(
            41,
            "MILL D12 R0.75",
            "BULL NOSE MILL",
            "BT40 SRK 12x50",
            [
                (321, 12.0),
                (322, 0.75),
                (327, 30.0),
                (432, 80.0),
                (433, 24.0),
            ],
        ));
        bytes.extend(mtab_tool(
            42,
            "CENTER D8",
            "SPOT DRILL",
            "",
            [(321, 8.0), (322, 0.0), (327, 25.0), (432, 60.0), (433, 4.0)],
        ));
        let tools: Vec<ToolData> = mtab_tools(&bytes, Letters::new(None))
            .into_iter()
            .map(|t| t.tool)
            .collect();
        assert_eq!(tools.len(), 2);
        let t = &tools[0];
        assert_eq!(
            (
                t.tool_number,
                t.name.as_str(),
                t.tool_type.as_str(),
                t.holder.as_str()
            ),
            (41, "MILL D12 R0.75", "BULL NOSE MILL", "BT40 SRK 12x50")
        );
        assert_eq!(
            (
                t.diameter,
                t.corner_radius,
                t.stick_out,
                t.total_length,
                t.cutting_length
            ),
            (12.0, 0.75, 30.0, 80.0, 24.0)
        );
        assert_eq!(t.source, ToolSource::Mtab);
        assert_eq!((tools[1].tool_number, tools[1].stick_out), (42, 25.0));
        assert_eq!(
            mtab_tools(&bytes, Letters::new(None))[0].references,
            None,
            "no references field"
        );
        assert!(mtab_tools(b"no tools here", Letters::new(None)).is_empty());
    }

    /// Every record is a tool, referred to or not; of two records of one
    /// number, the one referred to.
    #[test]
    fn mtab_references() {
        let tool = |number: u32, references: u32| {
            let mut b = mtab_tool(number, "FIN 6", "END MILL", "", [(321, 6.0); 5]);
            b.extend(MTAB_REFERENCES.to_le_bytes());
            b.extend(4u32.to_le_bytes());
            b.extend(references.to_le_bytes());
            b
        };
        let mut bytes = b"CT32.\0".to_vec();
        for (number, references) in [
            (1, 3),
            (8, 1),
            (9, 0),
            (20, 0),
            (12, 11),
            (20, 4),
            (20, 2),
            (12, 0),
        ] {
            bytes.extend(tool(number, references));
        }
        let tools: Vec<(u32, Option<u32>)> = mtab_tools(&bytes, Letters::new(None))
            .iter()
            .map(|t| (t.tool.tool_number, t.references))
            .collect();
        assert_eq!(
            tools,
            [
                (1, Some(3)),
                (8, Some(1)),
                (9, Some(0)),
                (20, Some(4)),
                (12, Some(11)),
                (20, Some(2))
            ],
            "both used T20s, not the unused one nor a second T12"
        );
    }

    #[test]
    fn mtab_machine_field_not_tool_names() {
        // The header's machine field, even when it looks like no machine.
        let mut b = b"CT32.\0\x02\0".to_vec();
        b.extend(MTAB_MACHINE.to_le_bytes());
        b.extend(8u32.to_le_bytes());
        b.extend(b"MILL 3X\0");
        b.extend(mtab_tool(
            1,
            "ROUGH_12 AL",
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
        assert_eq!(
            parse_mtab(&b, Letters::new(None)).1.as_deref(),
            Some("MILL 3X")
        );

        // No machine field: a tool name is never taken for the machine.
        let mut b = b"CT32.\0\x02\0".to_vec();
        b.extend(mtab_tool(
            1,
            "ROUGH_12 AL",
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
        b.extend(mtab_tool(
            9,
            "FLY_20",
            "FACE MILL",
            "",
            [
                (321, 20.0),
                (322, 0.0),
                (327, 30.0),
                (432, 60.0),
                (433, 5.0),
            ],
        ));
        let (strings, machine) = parse_mtab(&b, Letters::new(None));
        assert!(strings.contains("ROUGH_12 AL"));
        assert_eq!(machine, None);

        // A Hebrew machine name (Windows-1255) stays readable.
        let mut b = b"CT32.\0".to_vec();
        b.extend(MTAB_MACHINE.to_le_bytes());
        b.extend(6u32.to_le_bytes());
        b.extend([0xE4, 0xE0, 0xF1, b' ', b'5', 0]);
        assert_eq!(
            parse_mtab(&b, Letters::new(None)).1.as_deref(),
            Some("האס 5")
        );
    }

    #[test]
    fn ja_tool_numbers() {
        let field = |key: u32, value: u32| {
            let mut b = key.to_le_bytes().to_vec();
            b.extend(4u32.to_le_bytes());
            b.extend(value.to_le_bytes());
            b
        };
        let file = |fields: &[(u32, u32)]| {
            let mut b = b"CT32.\0".to_vec();
            for &(k, v) in fields {
                b.extend([0x11, 0x27, 0, 0]);
                b.extend(field(k, v));
            }
            b
        };
        assert_eq!(
            ja_tool_number(&file(&[(10259, 20), (10263, 20), (10271, 20)])),
            Some(20)
        );
        assert_eq!(ja_tool_number(&file(&[(10259, 0)])), None, "SolidCAM 2024");
        assert_eq!(
            ja_tool_number(&file(&[(10259, 20), (10263, 7)])),
            None,
            "disagreeing fields"
        );
        assert_eq!(ja_tool_number(b"CT32."), None);
    }

    #[test]
    fn mtab_identifier() {
        let (data, id) = parse_mtab(
            b"\x00CT32.\x00\x01HAAS_5X_AB_1(5)\x00FACE D50\x00",
            Letters::new(None),
        );
        assert_eq!(id.as_deref(), Some("HAAS_5X_AB_1(5)"));
        assert_eq!(data, "CT32.\nHAAS_5X_AB_1(5)\nFACE D50");
    }
}
