//! G-code tool comments, checked against reference data recorded from the
//! former Python implementation (`fixtures/python`, see
//! `fixtures/README.md`); they must match exactly.

use std::path::PathBuf;

use cam_solidcam::project::{ToolWords, parse_tool_comment};
use serde_json::Value;

fn str_of(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn float_of(v: &Value) -> f64 {
    str_of(v).parse().expect("float")
}

#[test]
fn tool_comments_match_reference() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/python/tap_comments.json");
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    // The Python version knew this word.
    let words = ToolWords::new(&["KEGEL"]);
    for case in cases.as_array().unwrap() {
        let comment = str_of(&case["comment"]);
        let got = parse_tool_comment(comment, &words);
        let want = &case["expected"];
        if want.is_null() {
            assert!(got.is_none(), "{comment:?} should not be a tool");
            continue;
        }
        let got = got.unwrap_or_else(|| panic!("{comment:?} should be a tool"));
        assert_eq!(
            i64::from(got.tool_number),
            want["tool_number"].as_i64().unwrap(),
            "{comment:?}"
        );
        assert_eq!(got.diameter, float_of(&want["diameter"]), "{comment:?}");
        assert_eq!(
            got.corner_radius,
            float_of(&want["corner_radius"]),
            "{comment:?}"
        );
        assert_eq!(got.tool_type, str_of(&want["tool_type"]), "{comment:?}");
        assert_eq!(got.name, str_of(&want["name"]), "{comment:?}");
    }
}
