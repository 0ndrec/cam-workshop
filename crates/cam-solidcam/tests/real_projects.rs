//! Extraction of the sample projects in `test_data/`, checked against what the
//! former Python implementation extracted from the same files
//! (`fixtures/local/extract.json`) and against what the samples are known to
//! hold (`fixtures/local/samples.json`: their names and values). Skipped when
//! one is missing: all three are customer data and not in git, so nothing here
//! names a sample.

#![expect(
    clippy::float_cmp,
    reason = "numbers are read as they are written, nothing is calculated"
)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use cam_core::adapter::Adapters;
use cam_core::extract::ExtractOptions;
use cam_core::model::{CamProject, ToolData, ToolSource};
use cam_core::scan::{self, DiscoverOptions};
use pretty_assertions::assert_eq;
use serde_json::Value;

const SOLIDCAM: Adapters = Adapters(&[&cam_solidcam::SolidCam]);

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// What the samples are known to hold.
fn samples() -> Option<Value> {
    let path = repo().join("fixtures/local/samples.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("skipped: fixtures/local/samples.json missing");
        return None;
    };
    Some(serde_json::from_str(&text).unwrap())
}

fn load() -> Option<(Vec<CamProject>, Vec<Value>)> {
    let test_data = repo().join("test_data");
    let reference = repo().join("fixtures/local/extract.json");
    if !test_data.is_dir() || !reference.is_file() {
        eprintln!("skipped: test_data/ or fixtures/local/extract.json missing");
        return None;
    }
    let found = scan::discover(SOLIDCAM, &[&test_data], &DiscoverOptions::default());
    let projects = scan::extract_all(&found, &ExtractOptions::default());
    let reference: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(reference).unwrap()).unwrap();
    Some((
        projects,
        reference.into_iter().map(|r| r["full"].clone()).collect(),
    ))
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| s(v).parse().unwrap_or(0.0))
}

fn size(v: &Value) -> [f64; 3] {
    [f(&v[0]), f(&v[1]), f(&v[2])]
}

fn number(v: &Value) -> u32 {
    v.as_u64().and_then(|n| n.try_into().ok()).unwrap()
}

/// A JSON object as (key, value) pairs.
fn pairs(v: &Value) -> impl Iterator<Item = (&str, &Value)> {
    v.as_object().unwrap().iter().map(|(k, v)| (k.as_str(), v))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| s(x).to_string())
        .collect()
}

fn is_lock_file(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|n| n.starts_with("~$"))
}

#[test]
fn discovers_all_sample_projects() {
    let (Some((projects, reference)), Some(known)) = (load(), samples()) else {
        return;
    };
    let mut got: Vec<String> = projects
        .iter()
        .map(|p| p.source_path.to_lowercase())
        .collect();
    let mut want: Vec<String> = reference
        .iter()
        .map(|r| s(&r["source_path"]).to_lowercase())
        .collect();
    got.sort();
    want.sort();
    // The samples added later are not in the reference: every reference
    // project is found, and nothing else.
    let later = |path: &String| path.contains(s(&known["later_folder"]));
    let (added, found): (Vec<String>, Vec<String>) = got.into_iter().partition(later);
    assert_eq!(found, want);
    assert_eq!(
        added.len(),
        number(&known["later_count"]) as usize,
        "{added:#?}"
    );
    assert!(projects.iter().all(|p| p.error.is_none()));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one list of checks over the same projects"
)]
fn extracted_values_match_reference() {
    let (Some((projects, reference)), Some(known)) = (load(), samples()) else {
        return;
    };
    let out_of_kit = &known["out_of_kit"];
    for want in &reference {
        let path = s(&want["source_path"]);
        let p = projects
            .iter()
            .find(|p| p.source_path.eq_ignore_ascii_case(path))
            .unwrap_or_else(|| panic!("{path} not extracted"));
        let ctx = &p.source_path;

        assert_eq!(p.project_name, s(&want["project_name"]), "{ctx}");
        assert_eq!(
            p.is_compressed,
            want["is_compressed"].as_bool().unwrap(),
            "{ctx}"
        );
        assert_eq!(p.cam_version, s(&want["solidcam_version"]), "{ctx}");
        assert_eq!(p.machine, s(&want["machine"]), "{ctx}");
        assert_eq!(p.post_processor, s(&want["post_processor"]), "{ctx}");
        // The port reads the work material SolidCAM was given (part file,
        // tool library); Python found none in the samples.
        if !s(&want["material"]).is_empty() {
            assert_eq!(p.material, s(&want["material"]), "{ctx}");
        }
        assert_eq!(p.raw_stock_type, s(&want["raw_stock_type"]), "{ctx}");
        assert_eq!(p.version_info, s(&want["version_info"]).trim(), "{ctx}");
        assert_eq!(
            p.checkpoint_data.trim(),
            s(&want["checkpoint_data"]).trim(),
            "{ctx}"
        );
        assert_eq!(
            p.gem_tooltip_info.trim(),
            s(&want["gem_tooltip_info"]).trim(),
            "{ctx}"
        );
        assert_eq!(p.m_tab_data, s(&want["m_tab_data"]), "{ctx}");
        assert_eq!(
            p.target_stl.as_deref().unwrap_or(""),
            s(&want["raw_files"]["target_stl"]),
            "{ctx}"
        );
        assert_eq!(p.ja_folders, strings(&want["ja_folders"]), "{ctx}");
        assert_eq!(
            p.gem_files.len(),
            want["gem_files"].as_array().unwrap().len(),
            "{ctx}"
        );
        assert_eq!(
            p.tag_files.len(),
            want["tag_files"].as_array().unwrap().len(),
            "{ctx}"
        );
        assert_eq!(
            p.toolpaths.len(),
            want["tap_files"].as_array().unwrap().len(),
            "{ctx}"
        );

        // CAD lists: the port skips Office/SolidWorks lock files (`~$...`)
        // and the SolidCAM part file (`<project>.PRT`), which is no CAD file.
        let part_file = format!("{}.prt", p.project_name).to_lowercase();
        for (got, key) in [
            (&p.cad_files, "cad_files"),
            (&p.solidworks_files, "solidworks_files"),
        ] {
            let want: BTreeSet<String> = strings(&want[key])
                .into_iter()
                .filter(|x| !is_lock_file(x) && x.to_lowercase() != part_file)
                .collect();
            let got: BTreeSet<String> = got.iter().cloned().collect();
            assert_eq!(got, want, "{ctx} {key}");
        }

        if p.is_compressed {
            assert_eq!(p.file_size, want["file_size"].as_u64().unwrap(), "{ctx}");
            assert_eq!(p.modified_date, s(&want["modified_date"]), "{ctx}");
        }

        // Python listed the operations that have a `*.dat.xml`; the port
        // lists the whole CAM tree (or, without a part file, the posted
        // operations too). Every operation Python had is there, unchanged.
        let want_ops = want["operations"].as_array().unwrap();
        assert!(p.operations.len() >= want_ops.len(), "{ctx} operations");
        for w in want_ops {
            let name = s(&w["job_name"]);
            let op = &p.operations[name];
            assert_eq!(op.time_total, s(&w["time_total"]).trim(), "{ctx} {name}");
            assert_eq!(op.time_xy, s(&w["time_xy"]).trim(), "{ctx} {name}");
            assert_eq!(op.length_total, f(&w["length_total"]), "{ctx} {name}");
            assert_eq!(op.length_xy, f(&w["length_xy"]), "{ctx} {name}");
            for i in 0..3 {
                assert_eq!(op.bbox_min[i], f(&w["bbox_min"][i]), "{ctx} {name}");
                assert_eq!(op.bbox_max[i], f(&w["bbox_max"][i]), "{ctx} {name}");
            }
        }

        // Archives: the port reads their tool table (`M.TAB`), which lists
        // every tool of the project with the name, type and holder the
        // programmer gave it; Python only had the posted programs' comments.
        // Every tool Python found is there, with the same diameter, but for
        // the tools out of the kit (`ToolTable.tlp` keeps them on no device),
        // which no operation uses.
        let want_tools = want["tools"].as_array().unwrap();
        let want_numbers: Vec<u32> = want_tools
            .iter()
            .map(|t| number(&t["tool_number"]))
            .collect();
        let extra: Vec<&ToolData> = p
            .tools
            .iter()
            .filter(|t| !want_numbers.contains(&t.tool_number))
            .collect();
        assert!(
            extra.iter().all(|t| t.source == ToolSource::Mtab),
            "{ctx}: tools only the tool table has"
        );
        for w in want_tools {
            let n = number(&w["tool_number"]);
            let Some(t) = p.tools.iter().find(|t| t.tool_number == n) else {
                assert!(
                    !p.operations.values().any(|op| op.tool_number == Some(n)),
                    "{ctx} T{n} missing, yet an operation uses it"
                );
                continue;
            };
            // One tool table has two tools of a number: Python took the
            // first, which is out of the kit; the kit's is another.
            if p.project_name == s(&out_of_kit["name"]) && n == number(&out_of_kit["number"]) {
                assert_eq!(t.name, s(&out_of_kit["tool"]));
                continue;
            }
            assert_eq!(t.diameter, f(&w["diameter"]), "{ctx} T{n}");
            if t.source == ToolSource::Mtab {
                continue;
            }
            assert_eq!(t.corner_radius, f(&w["corner_radius"]), "{ctx} T{n}");
            assert_eq!(
                u64::from(t.flutes),
                w["flutes"].as_u64().unwrap(),
                "{ctx} T{n}"
            );
            assert_eq!(t.name, s(&w["name"]), "{ctx} T{n}");
            assert_eq!(t.tool_type, s(&w["tool_type"]), "{ctx} T{n}");
            assert_eq!(t.holder, s(&w["holder"]), "{ctx} T{n}");
            assert_eq!(t.source.as_str(), s(&w["source"]), "{ctx} T{n}");
            if p.is_compressed {
                // Folder walk order may differ, which changes the first-seen program.
                assert_eq!(t.file_name, s(&w["file_name"]), "{ctx} T{n}");
            }
        }

        // Python kept one toolpath per file name (the last one); compare those.
        for w in want["toolpaths"].as_array().unwrap() {
            let name = s(&w["file_name"]);
            let same_name: Vec<_> = p
                .toolpaths
                .iter()
                .filter(|t| t.file_name() == name)
                .collect();
            assert!(!same_name.is_empty(), "{ctx} toolpath {name}");
            if same_name.len() == 1 {
                let t = same_name[0];
                // The port also reads `( TOOL-1 D12. … )` and
                // `(T21 TOOL-TYPE …)` declarations, where Python found no tool.
                if w["tool_number"].as_u64().unwrap() != 0 {
                    assert_eq!(
                        u64::from(t.tool_number.unwrap_or(0)),
                        w["tool_number"].as_u64().unwrap(),
                        "{ctx} {name}"
                    );
                    assert_eq!(t.tool_diameter, f(&w["tool_diameter"]), "{ctx} {name}");
                    assert_eq!(t.tool_name, s(&w["tool_name"]), "{ctx} {name}");
                }
                assert_eq!(t.operations, strings(&w["operations"]), "{ctx} {name}");
            }
        }
    }
}

/// Rotary-axis detection ignores macro-call arguments.
///
/// The folder samples only use `A` as an argument of the `G65 P9023` probing
/// macro and never rotate, so they are 3-axis jobs; the former implementation
/// flagged them as 5-axis. In the 5-axis jobs two rotary axes move, or the
/// machine is a 5-axis one.
#[test]
fn axis_detection_on_samples() {
    let (Some((projects, _)), Some(known)) = (load(), samples()) else {
        return;
    };
    for p in &projects {
        println!(
            "{:<22} {:<20} rotary={:<3} axes={:?} 5x={}",
            p.project_name,
            p.machine,
            p.rotary_axes.to_string(),
            p.axes(),
            p.has_5axis
        );
        let (rotary, axes) = match &known["rotary"][&p.project_name] {
            Value::Null => ("", 3),
            five => (s(&five[0]), u8::try_from(number(&five[1])).unwrap()),
        };
        assert_eq!(p.rotary_axes.to_string(), rotary, "{}", p.source_path);
        assert_eq!(p.axes(), Some(axes), "{}", p.source_path);
        assert_eq!(p.has_5axis, axes == 5, "{}", p.source_path);
    }
}

/// The part file, the posted programs and the solids give what the
/// `*.dat.xml` files lack: every operation with its setup and tool, the
/// material, the stock and part sizes, the tool lengths.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one list of checks over the same projects"
)]
fn part_file_programs_and_solids() {
    let (Some((projects, _)), Some(known)) = (load(), samples()) else {
        return;
    };
    let find = |name: &Value| {
        projects
            .iter()
            .find(|p| p.project_name == s(name))
            .unwrap_or_else(|| panic!("{name}"))
    };
    let tool = |p: &CamProject, n: &Value| -> ToolData {
        p.tools
            .iter()
            .find(|t| t.tool_number == number(n))
            .unwrap_or_else(|| panic!("{} T{n}", p.project_name))
            .clone()
    };
    let uses = |p: &CamProject, want: &Value| {
        for (n, count) in pairs(want) {
            let t = p.tools.iter().find(|t| t.tool_number.to_string() == n);
            assert_eq!(
                t.unwrap().uses,
                Some(number(count)),
                "{} T{n}",
                p.project_name
            );
        }
    };

    // A folder, its part file next to it.
    let want = &known["folder"];
    let p = find(&want["name"]);
    assert_eq!(p.material, s(&want["material"]));
    assert_eq!(p.units, "mm");
    assert!(
        p.model_path.contains(s(&want["model_path_part"])),
        "{}",
        p.model_path
    );
    assert_eq!(p.stock_size, Some(size(&want["stock"])));
    assert_eq!(p.part_size, Some(size(&want["part"])));
    for (setup, count) in pairs(&want["setups"]) {
        let in_setup = p.operations.values().filter(|o| o.setup == setup).count();
        assert_eq!(in_setup, number(count) as usize, "the CAM tree: {setup}");
    }
    let setups: Vec<&str> = pairs(&want["setups"]).map(|(setup, _)| setup).collect();
    assert_eq!(p.setups, setups);

    // An archive of an older SolidCAM: lines that divide the CAM tree, no
    // setups.
    let want = &known["dividing_lines"];
    let p = find(&want["name"]);
    let mut lines: Vec<&str> = p.operations.values().map(|o| o.setup.as_str()).collect();
    lines.dedup();
    let known_lines = want["lines"].as_array().unwrap().iter().map(s);
    assert_eq!(
        lines,
        [""].into_iter().chain(known_lines).collect::<Vec<_>>()
    );
    assert_eq!(p.setups, [] as [std::string::String; 0]);

    let want = &known["folder"];
    let p = find(&want["name"]);
    let w = &want["operation"];
    let op = &p.operations[s(&w["name"])];
    assert_eq!(
        (op.kind.as_str(), op.tool_number, op.min_z),
        (
            s(&w["kind"]),
            Some(number(&w["tool"])),
            Some(f(&w["min_z"]))
        )
    );
    let w = &want["tool"];
    let t = tool(p, &w["number"]);
    assert_eq!(
        (t.cutting_length, t.total_length, t.stick_out, t.uses),
        (
            f(&w["cl"]),
            f(&w["tl"]),
            f(&w["ohl"]),
            Some(number(&w["uses"]))
        )
    );

    // An archive whose programs call the operations with M97.
    let want = &known["archive"];
    let p = find(&want["name"]);
    assert!(p.operations.values().all(|o| o.tool_number.is_some()));
    for (name, n) in pairs(&want["operation_tools"]) {
        assert_eq!(p.operations[name].tool_number, Some(number(n)), "{name}");
    }
    assert_eq!(p.stock_size, Some(size(&want["stock"])));
    assert!(p.part_size.is_some(), "from the target STL");
    assert!(
        !p.cad_files
            .iter()
            .any(|f| f.to_lowercase().ends_with(".prt")),
        "the part file is no CAD file"
    );
    // The tool table `M.TAB`, with OHL and CL as SolidCAM states them.
    let w = &want["tool"];
    let t = tool(p, &w["number"]);
    assert_eq!(
        (
            t.stick_out,
            t.cutting_length,
            t.total_length,
            t.corner_radius
        ),
        (f(&w["ohl"]), f(&w["cl"]), f(&w["tl"]), f(&w["r"]))
    );
    assert_eq!(t.name, s(&w["name"]));

    // `M.TAB` counts every operation of each tool, posted or not; the
    // programs and operation files name the tool of all but a few
    // operations (no operation file, or none that says): (counted, named).
    for (name, want) in pairs(&known["counts"]) {
        let p = find(&Value::from(name));
        let sum: u32 = p.tools.iter().map(|t| t.uses.unwrap_or(0)).sum();
        let with_tool: Vec<_> = p
            .operations
            .values()
            .filter_map(|o| o.tool_number.map(|n| (o, n)))
            .collect();
        assert_eq!(
            (sum, with_tool.len()),
            (number(&want[0]), number(&want[1]) as usize),
            "{name}"
        );
        for (op, n) in with_tool {
            assert!(
                p.tools.iter().any(|t| t.tool_number == n),
                "{name} {} T{n}",
                op.job_name
            );
        }
    }

    // Few operations posted: every tool of the table is listed, used or not.
    let want = &known["mostly_unposted"];
    let p = find(&want["name"]);
    assert_eq!(p.tools.len(), number(&want["tools"]) as usize);
    uses(p, &want["uses"]);
    let w = &want["tool"];
    let t = tool(p, &w["number"]);
    assert_eq!((t.stick_out, t.cutting_length), (f(&w["ohl"]), f(&w["cl"])));
    assert_eq!(t.holder, s(&w["holder"]));

    // Counts written as they are (no one added for a used tool).
    let want = &known["plain_counts"];
    uses(find(&want["name"]), &want["uses"]);

    // Two tools of one number, both used; the machine field holds `0`.
    let want = &known["shared_number"];
    let p = find(&want["name"]);
    let same: Vec<(&str, Option<u32>)> = p
        .tools
        .iter()
        .filter(|t| t.tool_number == number(&want["number"]))
        .map(|t| (t.name.as_str(), t.uses))
        .collect();
    let both: Vec<(&str, Option<u32>)> = want["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (s(&t[0]), Some(number(&t[1]))))
        .collect();
    assert_eq!(same, both);
    assert_eq!(p.machine, s(&want["machine"]));

    // An unused second tool of a number is no tool.
    let want = &known["unused_duplicate"];
    let same = find(&want["name"])
        .tools
        .iter()
        .filter(|t| t.tool_number == number(&want["number"]))
        .count();
    assert_eq!(same, 1);

    // No programs: the operation files name the tools.
    let want = &known["no_programs"];
    let op = find(&want["name"]).operations.values().next().unwrap();
    assert_eq!(op.tool_number, Some(number(&want["tool"])));
}

/// `target_stl` names a file that `read_file` can read back, both from
/// archives and from folders.
#[test]
fn target_stl_is_readable() {
    let Some((projects, _)) = load() else {
        return;
    };
    let mut checked = 0;
    for p in &projects {
        let Some(rel) = &p.target_stl else { continue };
        let bytes = SOLIDCAM
            .read_file(std::path::Path::new(&p.source_path), rel)
            .unwrap_or_else(|e| panic!("{}: {rel}: {e}", p.source_path));
        let binary = bytes.len() >= 84
            && 84 + 50 * u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize
                == bytes.len();
        assert!(
            binary || bytes.starts_with(b"solid"),
            "{rel} is not an STL file"
        );
        checked += 1;
    }
    assert!(checked > 0, "no sample project has a target STL");
    SOLIDCAM
        .read_file(
            std::path::Path::new(&projects[0].source_path),
            "no/such.file",
        )
        .unwrap_err();
}
