//! Behaviour checks against reference data recorded from the former Python
//! implementation (`fixtures/python`, see `fixtures/README.md`).
//!
//! Display formatting must match exactly. Extraction patterns must match except where the port deliberately differs:
//! exotic Unicode case mapping/whitespace, and regex syntax the linear-time
//! `regex` engine rejects (look-around, back-references). Any other
//! difference fails the test.

use std::path::PathBuf;

use cam_core::fmt::{fmt_diameter, human_size};
use cam_core::patterns::PatternSet;
use serde_json::Value;

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/python")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).expect("valid JSON")
}

fn str_of(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn float_of(v: &Value) -> f64 {
    str_of(v).parse().expect("float")
}

#[test]
fn human_size_matches_reference() {
    for case in fixture("fmt.json")["human_size"].as_array().unwrap() {
        let Ok(n) = u64::try_from(case["n"].as_i64().unwrap()) else {
            continue;
        };
        assert_eq!(human_size(n), str_of(&case["expected"]), "human_size({n})");
    }
}

#[test]
fn fmt_diameter_matches_reference() {
    for case in fixture("fmt.json")["fmt_diameter"].as_array().unwrap() {
        let x = &case["x"];
        let value = match x {
            Value::Null => None,
            Value::Number(n) => n.as_f64(),
            _ => Some(float_of(x)),
        };
        if value.is_some_and(|v| !v.is_finite()) {
            continue; // deliberate: non-finite diameters display as "-"
        }
        assert_eq!(
            fmt_diameter(value),
            str_of(&case["expected"]),
            "fmt_diameter({x})"
        );
    }
}

/// Input outside ASCII text, Armenian and common punctuation, where Python's
/// and Rust's Unicode case/whitespace rules differ (e.g. `ß`, `ǆ`, `\x1c`).
fn exotic(s: &str) -> bool {
    s.chars().any(|c| {
        !(c.is_ascii_graphic()
            || matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '«' | '»')
            || ('\u{531}'..='\u{586}').contains(&c))
    })
}

#[derive(Default, Debug)]
struct Tally {
    same: usize,
    python_raised: usize,
    exotic_unicode: usize,
    rejected_regex_syntax: usize,
    /// `seg:-n` (from the end) is an extension; Python rejected it.
    negative_segment: usize,
}

fn is_negative_segment(line: &str) -> bool {
    let line = line.trim().to_ascii_lowercase();
    ["seg:", "segment:"].iter().any(|p| {
        line.strip_prefix(p)
            .is_some_and(|n| n.trim().starts_with('-'))
    })
}

fn compare(
    cases: &[Value],
    input_key: &str,
    run: impl Fn(&PatternSet, &str) -> Option<String>,
) -> Tally {
    let mut tally = Tally::default();
    let mut unexplained = Vec::new();
    for case in cases {
        let input = str_of(&case[input_key]);
        let lines: Vec<&str> = case["patterns"]
            .as_array()
            .unwrap()
            .iter()
            .map(str_of)
            .collect();
        let Some(want) = case["expected"].get("ok").map(str_of) else {
            tally.python_raised += 1;
            continue;
        };
        let (set, errors) = PatternSet::parse(&lines);
        let got = run(&set, input).unwrap_or_default();
        if got == want {
            tally.same += 1;
        } else if exotic(input) || exotic(want) {
            tally.exotic_unicode += 1;
        } else if !errors.is_empty() {
            tally.rejected_regex_syntax += 1;
        } else if lines.iter().any(|l| is_negative_segment(l)) {
            tally.negative_segment += 1;
        } else {
            unexplained.push(format!(
                "{input:?} {lines:?}\n    got:  {got:?}\n    want: {want:?}"
            ));
        }
    }
    assert!(
        unexplained.is_empty(),
        "{} unexplained differences:\n{}",
        unexplained.len(),
        unexplained
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    tally
}

#[test]
fn customer_patterns_compatible() {
    let fx = fixture("patterns.json");
    let tally = compare(fx["customer"].as_array().unwrap(), "path", |s, p| {
        s.customer_name(p)
    });
    println!("customer: {tally:?}");
    assert!(tally.same >= 800, "{tally:?}");
}

#[test]
fn field_patterns_compatible() {
    let fx = fixture("patterns.json");
    let tally = compare(fx["field"].as_array().unwrap(), "text", |s, t| {
        s.field_value(t)
    });
    println!("field: {tally:?}");
    assert!(tally.same >= 600, "{tally:?}");
}
