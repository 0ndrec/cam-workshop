//! Extraction patterns ("tactics") for customer names and metadata fields.
//!
//! One pattern per line; patterns are tried in order and the first non-empty
//! result wins. Prefixes are case-insensitive:
//!
//! | Pattern | Result |
//! |---|---|
//! | `regex:<re>` or no prefix | first capture group (whole match if the regex has no groups), case-insensitive |
//! | `segment:<n>` / `seg:<n>` | `n`-th non-empty segment, counting from 0; negative `n` counts from the end (`-1` is the last) |
//! | `after:<m>` / `contains:<m>` | text after marker `m` up to the next separator |
//! | `before:<m>` | the segment right before marker `m` |
//! | `between:<a>:<b>` | text between `a` and the next `b` |
//!
//! Segments are separated by `/` for paths (backslashes count as `/`) and by
//! line breaks for metadata text. Results are trimmed of ` /\._-` and inner
//! whitespace runs collapse to one space.
//!
//! Regular expressions use the `regex` crate: matching is linear-time, so a
//! user pattern can never hang a scan. Look-around and back-references are
//! not supported; such a pattern is reported as invalid when parsed.

use std::str::FromStr;

use regex::{Regex, RegexBuilder};

use crate::text;

/// Characters trimmed from both ends of every result.
const TRIM: &[char] = &[' ', '/', '\\', '.', '_', '-'];

/// One parsed pattern line.
#[derive(Debug, Clone)]
enum Pattern {
    Regex(Regex),
    /// Index of a non-empty segment; negative counts from the end.
    Segment(isize),
    After(Regex),
    Before(Regex),
    Between(Regex, Regex),
}

/// A pattern line that could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid pattern `{pattern}`: {reason}")]
pub struct PatternError {
    /// The line as it was written.
    pub pattern: String,
    /// What is wrong with it.
    pub reason: String,
}

#[derive(Clone, Copy)]
enum Kind {
    Regex,
    Segment,
    After,
    Before,
    Between,
}

const PREFIXES: [(&str, Kind); 7] = [
    ("regex:", Kind::Regex),
    ("segment:", Kind::Segment),
    ("seg:", Kind::Segment),
    ("after:", Kind::After),
    ("contains:", Kind::After),
    ("before:", Kind::Before),
    ("between:", Kind::Between),
];

/// Case-insensitive literal matcher (memchr/Teddy-accelerated by `regex`).
fn literal(marker: &str) -> Regex {
    RegexBuilder::new(&regex::escape(marker))
        .case_insensitive(true)
        .build()
        .expect("an escaped literal is a valid regex")
}

impl FromStr for Pattern {
    type Err = PatternError;

    fn from_str(line: &str) -> Result<Self, Self::Err> {
        let line = line.trim();
        let error = |reason: &str| PatternError {
            pattern: line.to_string(),
            reason: reason.to_string(),
        };
        let (kind, rest) = PREFIXES
            .iter()
            .find_map(|&(prefix, kind)| {
                line.get(..prefix.len())
                    .filter(|head| head.eq_ignore_ascii_case(prefix))
                    .map(|_| (kind, &line[prefix.len()..]))
            })
            .unwrap_or((Kind::Regex, line));
        match kind {
            Kind::Regex => RegexBuilder::new(rest)
                .case_insensitive(true)
                .build()
                .map(Pattern::Regex)
                .map_err(|e| error(&e.to_string())),
            Kind::Segment => rest
                .trim()
                .parse()
                .map(Pattern::Segment)
                .map_err(|_not_a_number| error("segment index must be a whole number")),
            Kind::After => Ok(Pattern::After(literal(rest))),
            Kind::Before => Ok(Pattern::Before(literal(rest))),
            Kind::Between => rest
                .split_once(':')
                .map(|(a, b)| Pattern::Between(literal(a), literal(b)))
                .ok_or_else(|| error("expected `between:<start>:<end>`")),
        }
    }
}

impl Pattern {
    /// The raw (untrimmed) result of this pattern on `text`, borrowed from it.
    fn find<'t>(&self, text: &'t str, sep: char) -> Option<&'t str> {
        match self {
            Pattern::Regex(re) => {
                let caps = re.captures(text)?;
                // A group that did not take part in the match means "no result".
                caps.get(usize::from(caps.len() > 1)).map(|m| m.as_str())
            }
            Pattern::Segment(n) => {
                let mut segments = text.split(sep).filter(|s| !s.is_empty());
                match usize::try_from(*n) {
                    Ok(n) => segments.nth(n),
                    Err(_) => segments.rev().nth(n.unsigned_abs() - 1),
                }
            }
            Pattern::After(marker) => {
                let hit = marker.find(text)?;
                text[hit.end()..].trim_matches(sep).split(sep).next()
            }
            Pattern::Before(marker) => {
                let hit = marker.find(text)?;
                text[..hit.start()].trim_matches(sep).rsplit(sep).next()
            }
            Pattern::Between(start, end) => {
                let from = start.find(text)?.end();
                let to = end.find_at(text, from)?.start();
                Some(&text[from..to])
            }
        }
    }
}

/// The non-empty segments of a path, as `seg:` rules count them (`\` and `/`
/// both separate; the drive is segment 0).
#[must_use]
pub fn path_segments(path: &str) -> Vec<&str> {
    path.split(['/', '\\']).filter(|s| !s.is_empty()).collect()
}

/// What a rule looks for, as rule editors present it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleKind {
    /// The `n`-th segment from the start (`seg:n`, 0 = drive / first line).
    SegmentFromStart,
    /// The `n`-th segment from the end (`seg:-n`, 1 = the last one).
    SegmentFromEnd,
    /// What follows a marker text.
    After,
    /// What comes before a marker text.
    Before,
    /// What is between two marker texts.
    Between,
    /// What a regular expression matches.
    Regex,
}

impl RuleKind {
    /// Every kind, in the order to offer them.
    pub const ALL: [RuleKind; 6] = [
        RuleKind::SegmentFromStart,
        RuleKind::SegmentFromEnd,
        RuleKind::After,
        RuleKind::Before,
        RuleKind::Between,
        RuleKind::Regex,
    ];
}

/// One pattern line in structured form: what a rule editor shows and edits.
/// [`Rule::to_line`] gives back the stored text form, so settings stay
/// readable by the pattern engine and by older versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// What it looks for.
    pub kind: RuleKind,
    /// Segment number, marker text or regular expression.
    pub value: String,
    /// End marker of [`RuleKind::Between`].
    pub end: String,
}

impl Rule {
    /// A rule without an end marker.
    pub fn new(kind: RuleKind, value: impl Into<String>) -> Self {
        Rule {
            kind,
            value: value.into(),
            end: String::new(),
        }
    }

    /// Read a pattern line; anything without a known prefix is a regular
    /// expression, as for the engine.
    #[must_use]
    pub fn from_line(line: &str) -> Rule {
        let line = line.trim();
        let (kind, rest) = PREFIXES
            .iter()
            .find_map(|&(prefix, kind)| {
                line.get(..prefix.len())
                    .filter(|head| head.eq_ignore_ascii_case(prefix))
                    .map(|_| (kind, &line[prefix.len()..]))
            })
            .unwrap_or((Kind::Regex, line));
        match kind {
            Kind::Regex => Rule::new(RuleKind::Regex, rest),
            Kind::Segment => {
                let rest = rest.trim();
                match rest.strip_prefix('-') {
                    Some(n) => Rule::new(RuleKind::SegmentFromEnd, n.trim()),
                    None => Rule::new(RuleKind::SegmentFromStart, rest),
                }
            }
            Kind::After => Rule::new(RuleKind::After, rest),
            Kind::Before => Rule::new(RuleKind::Before, rest),
            Kind::Between => {
                let (start, end) = rest.split_once(':').unwrap_or((rest, ""));
                Rule {
                    kind: RuleKind::Between,
                    value: start.to_string(),
                    end: end.to_string(),
                }
            }
        }
    }

    /// The stored text form.
    #[must_use]
    pub fn to_line(&self) -> String {
        match self.kind {
            RuleKind::SegmentFromStart => format!("seg:{}", self.value.trim()),
            RuleKind::SegmentFromEnd => format!("seg:-{}", self.value.trim()),
            RuleKind::After => format!("after:{}", self.value),
            RuleKind::Before => format!("before:{}", self.value),
            RuleKind::Between => format!("between:{}:{}", self.value, self.end),
            RuleKind::Regex => format!("regex:{}", self.value),
        }
    }

    /// Why this rule cannot be used, if it cannot.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        let value = self.value.trim();
        match self.kind {
            RuleKind::SegmentFromStart => value
                .parse::<usize>()
                .is_err()
                .then(|| "enter a number: 0 is the drive, 1 the next folder…".to_string()),
            RuleKind::SegmentFromEnd => {
                (!value.parse::<usize>().is_ok_and(|n| n >= 1)).then(|| {
                    "enter a number from 1: 1 is the project itself, 2 its folder…".to_string()
                })
            }
            RuleKind::After | RuleKind::Before if value.is_empty() => {
                Some("enter the text to look for".to_string())
            }
            RuleKind::Between if value.is_empty() || self.end.is_empty() => {
                Some("enter both the start and the end text".to_string())
            }
            RuleKind::Between if self.value.contains(':') => {
                Some("the start text cannot contain `:`".to_string())
            }
            RuleKind::Regex if value.is_empty() => Some("enter a regular expression".to_string()),
            _ => self.to_line().parse::<Pattern>().err().map(|e| e.reason),
        }
    }
}

/// An ordered list of patterns.
#[derive(Debug, Clone, Default)]
pub struct PatternSet(Vec<Pattern>);

impl PatternSet {
    /// Parse pattern lines; blank lines are skipped, invalid ones are returned
    /// as errors (the rest of the set is still usable).
    pub fn parse<S: AsRef<str>>(lines: &[S]) -> (Self, Vec<PatternError>) {
        let mut patterns = Vec::with_capacity(lines.len());
        let mut errors = Vec::new();
        for line in lines
            .iter()
            .map(AsRef::as_ref)
            .filter(|l| !l.trim().is_empty())
        {
            match line.parse() {
                Ok(p) => patterns.push(p),
                Err(e) => errors.push(e),
            }
        }
        (PatternSet(patterns), errors)
    }

    /// Whether there is no pattern.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// How many patterns there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// First non-empty cleaned result of the patterns on `text`.
    #[must_use]
    pub fn apply(&self, text: &str, sep: char) -> Option<String> {
        self.0.iter().find_map(|p| {
            let cleaned = p.find(text, sep)?.trim_matches(TRIM);
            (!cleaned.is_empty()).then(|| text::collapse_whitespace(cleaned))
        })
    }

    /// Customer name from a project path: all-caps names are kept as they
    /// are, anything else is title-cased; at most 100 characters.
    #[must_use]
    pub fn customer_name(&self, path: &str) -> Option<String> {
        if self.is_empty() || path.is_empty() {
            return None;
        }
        let path = if path.contains('\\') {
            path.replace('\\', "/").into()
        } else {
            std::borrow::Cow::Borrowed(path)
        };
        let name = self.apply(&path, '/')?;
        let name = if name.chars().nth(1).is_some() && text::is_all_caps(&name) {
            name
        } else {
            text::title_case(&name)
        };
        Some(text::truncate_chars(&name, 100).to_string())
    }

    /// A metadata field (machine, material, …) from text; at most 200 characters.
    #[must_use]
    pub fn field_value(&self, text: &str) -> Option<String> {
        let value = self.apply(text, '\n')?;
        Some(text::truncate_chars(&value, 200).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(lines: &[&str]) -> PatternSet {
        let (set, errors) = PatternSet::parse(lines);
        assert!(errors.is_empty(), "{errors:?}");
        set
    }

    #[test]
    fn segments_from_the_end() {
        let path = r"D:\jobs\nasa\project043\part.prz";
        assert_eq!(
            set(&["seg:-1"]).customer_name(path).as_deref(),
            Some("Part.Prz")
        );
        assert_eq!(
            set(&["seg:-3"]).customer_name(path).as_deref(),
            Some("Nasa")
        );
        assert_eq!(set(&["seg:-9"]).customer_name(path), None, "past the start");
        assert_eq!(
            path_segments(path),
            ["D:", "jobs", "nasa", "project043", "part.prz"]
        );
        assert_eq!(
            PatternSet::parse(&["seg:x"]).1[0].reason,
            "segment index must be a whole number"
        );
    }

    #[test]
    fn rules_round_trip_through_lines() {
        for line in [
            "seg:2",
            "seg:-3",
            "after:MACHINE:",
            "before:/project",
            "between:jobs/:/project",
            "regex:jobs/([^/]+)",
        ] {
            let rule = Rule::from_line(line);
            assert_eq!(rule.to_line(), line, "{rule:?}");
            assert_eq!(rule.problem(), None, "{line}");
        }
        assert_eq!(Rule::from_line("SEG: -2").kind, RuleKind::SegmentFromEnd);
        assert_eq!(Rule::from_line("contains:x").to_line(), "after:x");
        assert_eq!(
            Rule::from_line("jobs/(\\w+)").to_line(),
            "regex:jobs/(\\w+)"
        );
        assert!(Rule::new(RuleKind::SegmentFromEnd, "0").problem().is_some());
        assert!(
            Rule::new(RuleKind::SegmentFromStart, "two")
                .problem()
                .is_some()
        );
        assert!(Rule::new(RuleKind::Regex, "(").problem().is_some());
        let half = Rule {
            kind: RuleKind::Between,
            value: "a".into(),
            end: String::new(),
        };
        assert!(half.problem().is_some());
    }

    #[test]
    fn every_mode() {
        let path = r"D:\solidcam_jobs\nasa\project043\program\part.prz";
        for p in [
            "segment:2",
            "SEG: 2 ",
            "after:solidcam_jobs",
            "contains:SOLIDCAM_JOBS",
            "before:/project043",
            "between:jobs/:/project",
            "regex:jobs/([^/]+)",
            "jobs/([^/]+)",
        ] {
            assert_eq!(
                set(&[p]).customer_name(path).as_deref(),
                Some("Nasa"),
                "{p}"
            );
        }
        assert_eq!(
            set(&["seg:2"]).customer_name("D:/jobs/NASA/x").as_deref(),
            Some("NASA")
        );
    }

    #[test]
    fn first_non_empty_result_wins() {
        let s = set(&["segment:9", "regex:(zzz)", "seg:1"]);
        assert_eq!(s.customer_name("a/b/c").as_deref(), Some("B"));
    }

    #[test]
    fn invalid_lines_are_reported_and_skipped() {
        let (s, errors) = PatternSet::parse(&["regex:(", "segment:x", "between:only", "", "seg:0"]);
        assert_eq!(errors.len(), 3);
        assert_eq!(s.len(), 1);
        // Look-around is not supported by the linear-time engine.
        assert_eq!(PatternSet::parse(&["regex:(?<=jobs/)x"]).1.len(), 1);
    }

    #[test]
    fn optional_group_that_did_not_match_is_no_result() {
        let s = set(&["regex:(a)?nasa", "seg:0"]);
        assert_eq!(s.customer_name("x/nasa/y").as_deref(), Some("X"));
    }

    #[test]
    fn field_values() {
        let text = "Machine: DMG MORI NHX 5000\nMaterial: Aluminum  6061\n";
        assert_eq!(
            set(&["after:material:"]).field_value(text).as_deref(),
            Some("Aluminum 6061")
        );
        assert_eq!(
            set(&["regex:machine:\\s*(.+)"])
                .field_value(text)
                .as_deref(),
            Some("DMG MORI NHX 5000")
        );
        assert_eq!(
            set(&["segment:1"]).field_value(text).as_deref(),
            Some("Material: Aluminum 6061")
        );
    }
}
