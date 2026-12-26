//! Single-pass scan of posted G-code: tool declarations in comments, the
//! operations with the tool each uses, and the rotary axes that actually move.
//!
//! SolidCAM posts open every operation with a header between dashed comment
//! lines, after the tool change it needs:
//!
//! ```text
//! N1 T1 M6
//! (---------------------)
//! (ROUGH-CONTOUR - PROFILE)          operation name (`_` as `-`) - type
//! (---------------------)
//! G0 X-21. Y-24.7 S2122 M3
//! ```
//!
//! Programs with sub-programs call each operation from the main program
//! (`M98 P5006 (FIN-contour20)`) after its tool change, and put the header
//! and the moves in the sub-program further down.
//!
//! Works on raw bytes line by line; only comments are decoded, so a program
//! is never copied or split into strings.

use std::sync::LazyLock;

use memchr::{memchr, memmem, memrchr};
use regex::Regex;

use cam_core::model::{RotaryAxes, ToolData, ToolSource};
use cam_core::text::{self, Letters};

use super::builtin_regex;

/// One operation of a posted program: its header and the moves after it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct OperationBlock {
    /// As posted, e.g. `ROUGH-CONTOUR2 Z-30.`.
    pub name: String,
    /// e.g. `PROFILE`, `SPIRAL-POCKET`.
    pub kind: String,
    /// The tool changed to before the header.
    pub tool: Option<u32>,
    /// Lowest Z of the block's absolute moves.
    pub min_z: Option<f64>,
    /// Highest spindle speed in the block (or the one set just before it).
    pub spindle: Option<u32>,
}

#[derive(Debug, Default)]
pub(crate) struct GcodeScan {
    /// Every tool declared in a comment, in program order.
    pub tools: Vec<ToolData>,
    /// Operation names from `M98` call comments.
    pub operations: Vec<String>,
    /// First declared tool, preferring the first one that has a diameter.
    pub primary: Option<ToolData>,
    pub axes: RotaryAxes,
    /// Operation headers, in program order.
    pub blocks: Vec<OperationBlock>,
    /// Sub-program calls (`M98`, `M97`): the comment (an operation name) and
    /// the tool in use.
    pub calls: Vec<(String, Option<u32>)>,
}

/// `(NAME - TYPE)`: the type is upper-case words joined by `-`.
static HEADER: LazyLock<Regex> =
    LazyLock::new(|| builtin_regex(r"^\s*(.*\S)\s+-\s+([A-Z][A-Z0-9]*(?:-[A-Z0-9]+)*)\s*$"));

/// `words`: see [`ToolWords`].
pub(crate) fn scan(program: &[u8], letters: Letters, words: &ToolWords) -> GcodeScan {
    let mut out = GcodeScan::default();
    let m98 = memmem::Finder::new(b"M98");
    let m97 = memmem::Finder::new(b"M97");
    let mut state = Modal::default();
    // The previous non-empty line was a dashed comment (`(-----)`).
    let mut after_dashes = false;
    // The block the moves belong to: from its header to the next tool
    // change or program end.
    let mut current: Option<usize> = None;
    for line in program.split(|&b| b == b'\n' || b == b'\r') {
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        let dashes = is_dashed_comment(trimmed);
        let mut comment_text = None;
        if let (Some(open), Some(close)) = (memchr(b'(', line), memrchr(b')', line))
            && close > open
        {
            let comment = &line[open + 1..close];
            if contains_ignore_ascii_case(comment, b"TOOL")
                && let Some(tool) = parse_tool_comment(&letters.decode(comment), words)
            {
                if out
                    .primary
                    .as_ref()
                    .is_none_or(|p| p.diameter == 0.0 && tool.diameter != 0.0)
                {
                    out.primary = Some(tool.clone());
                }
                out.tools.push(tool);
            }
            // Sub-program calls: `M98` (external), `M97` (Haas, local).
            let m98_call = m98.find(line).is_some();
            if m98_call || m97.find(line).is_some() {
                let comment = letters.decode(comment);
                let name = tidy(&comment);
                if !name.is_empty() {
                    // Not tidied: `R+3.` is how the header's name ends too.
                    let called = text::collapse_whitespace(&comment).trim().to_string();
                    out.calls.push((called, state.tool));
                    if m98_call {
                        out.operations.push(name);
                    }
                }
            }
            comment_text = Some(comment);
        }
        // A header is a whole-line comment right after a dashed one.
        if after_dashes
            && !dashes
            && trimmed.starts_with(b"(")
            && trimmed.ends_with(b")")
            && let Some(comment) = comment_text
            && let Some(c) = HEADER.captures(&letters.decode(comment))
        {
            out.blocks.push(OperationBlock {
                name: c[1].to_string(),
                kind: c[2].to_string(),
                tool: state.tool,
                min_z: None,
                spindle: state.spindle,
            });
            current = Some(out.blocks.len() - 1);
        }
        after_dashes = dashes;
        if state.line(line, current.and_then(|i| out.blocks.get_mut(i))) {
            current = None;
        }
        out.axes |= rotary_axes(line);
    }
    out
}

/// A comment of dashes only: `(-----)`.
fn is_dashed_comment(line: &[u8]) -> bool {
    line.len() >= 5
        && line.starts_with(b"(")
        && line.ends_with(b")")
        && line[1..line.len() - 1]
            .iter()
            .all(|&b| b == b'-' || b == b' ')
        && line.contains(&b'-')
}

/// Modal state that operation blocks need.
#[derive(Debug, Default)]
struct Modal {
    /// The tool in the spindle (last `M6`).
    tool: Option<u32>,
    /// The last `T` word: the tool an `M6` without one changes to.
    next_tool: Option<u32>,
    /// Incremental moves (`G91`) until the next `G90`.
    incremental: bool,
    /// The last spindle speed.
    spindle: Option<u32>,
}

impl Modal {
    /// Follow one line; Z and S words go to `block`. Returns whether the line
    /// ends the block: a tool change, or the end of a (sub-)program.
    fn line(&mut self, line: &[u8], mut block: Option<&mut OperationBlock>) -> bool {
        let mut ends = false;
        let mut tool_change = false;
        let mut t = None;
        // Z words of lines that are not moves in the work coordinates:
        // reference returns, machine coordinates, offsets, macro arguments.
        let mut not_a_move = false;
        let mut z = None;
        for (letter, value) in words(line) {
            match letter {
                b'G' => match value {
                    b"90" => self.incremental = false,
                    b"91" => self.incremental = true,
                    b"28" | b"30" | b"53" | b"10" | b"52" | b"92" | b"65" | b"66" => {
                        not_a_move = true;
                    }
                    _ => {}
                },
                b'M' => match value {
                    b"6" | b"06" => tool_change = true,
                    b"97" | b"98" => not_a_move = true,
                    b"99" | b"30" | b"2" | b"02" => {
                        not_a_move = true;
                        ends = true;
                    }
                    _ => {}
                },
                b'T' => t = text::parse_u32(&String::from_utf8_lossy(value)),
                b'S' => {
                    if let Some(s) = text::parse_u32(&String::from_utf8_lossy(value)) {
                        self.spindle = Some(s);
                        if let Some(b) = block.as_deref_mut() {
                            b.spindle = Some(b.spindle.map_or(s, |old| old.max(s)));
                        }
                    }
                }
                b'Z' => z = text::parse_f64(&String::from_utf8_lossy(value)),
                _ => {}
            }
        }
        if t.is_some() {
            self.next_tool = t;
        }
        if tool_change {
            self.tool = t.or(self.next_tool);
        }
        if let (Some(z), false, false, Some(b)) = (z, not_a_move, self.incremental, block) {
            b.min_z = Some(b.min_z.map_or(z, |old| old.min(z)));
        }
        ends || tool_change
    }
}

/// Address words of a line outside comments: `(letter, number)`.
fn words(line: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut depth = 0usize;
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < line.len() {
            let b = line[i];
            match b {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b';' if depth == 0 => return None,
                b'A'..=b'Z' if depth == 0 => {
                    let start = i + 1;
                    let mut j = start;
                    if matches!(line.get(j), Some(b'+' | b'-')) {
                        j += 1;
                    }
                    while j < line.len() && (line[j].is_ascii_digit() || line[j] == b'.') {
                        j += 1;
                    }
                    if line[start..j].iter().any(u8::is_ascii_digit) {
                        i = j;
                        return Some((b, &line[start..j]));
                    }
                }
                _ => {}
            }
            i += 1;
        }
        None
    })
}

fn contains_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// Rotary axes addressed by `A`/`B`/`C` words on a motion line.
///
/// Comments (`(...)`, `; ...`) are skipped, and lines that call a macro or
/// sub-program or set offsets (`G65`, `G66`, `G10`, `M98`, `M99`) are ignored:
/// their `A`/`B`/`C` words are arguments, not axis moves (the former
/// implementation took a 3-axis job with a probing macro for a 5-axis one).
fn rotary_axes(line: &[u8]) -> RotaryAxes {
    let mut axes = RotaryAxes::default();
    let mut depth = 0usize;
    let mut i = 0;
    while i < line.len() {
        let b = line[i];
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => break,
            b'A'..=b'Z' if depth == 0 => {
                let mut j = i + 1;
                if matches!(line.get(j), Some(b'+' | b'-')) {
                    j += 1;
                }
                let digits = j;
                while j < line.len() && (line[j].is_ascii_digit() || line[j] == b'.') {
                    j += 1;
                }
                if line[digits..j].iter().any(u8::is_ascii_digit) {
                    match (b, &line[i + 1..j]) {
                        (b'G', b"65" | b"66" | b"10") | (b'M', b"98" | b"99") => {
                            return RotaryAxes::default();
                        }
                        (b'A', _) => axes.a = true,
                        (b'B', _) => axes.b = true,
                        (b'C', _) => axes.c = true,
                        _ => {}
                    }
                    i = j;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    axes
}

/// `TOOL 20`, `TOOL20`, `TOOL-1`, `TOOL #3`; or `T21 TOOL-TYPE …`.
static TOOL_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| builtin_regex(r"(?i)\bTOOL[\s#-]*(\d+)|^\s*T(\d+)\s+TOOL-TYPE\b"));
static DIAMETER: LazyLock<Regex> = LazyLock::new(|| builtin_regex(r"(?i)\bDIA\s*([\d.]+)"));
static D_VALUE: LazyLock<Regex> = LazyLock::new(|| builtin_regex(r"(?i)\bD\s*([\d.]+)"));
static RADIUS: LazyLock<Regex> = LazyLock::new(|| builtin_regex(r"(?i)\bR\s*([\d.]+)"));
static TOOL_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    builtin_regex(
        r"(?i)\b(BULL\s*NOSE\s*MILL|BALL\s*(?:NOSE\s*)?MILL|FACE\s*MILL|SLOT\s*MILL|TAPER\s*MILL|THREAD\s*MILL|CHAMFER\s*MILL|END\s*MILL|SPOT\s*DRILL|CENTER\s*DRILL|COUNTER\s*SINK|COUNTERSINK|REAMER|BORING|BORE|DRILL|TAP|ENGRAVE|CHAMFER|BALL|BULL|MILL)\b",
    )
});
/// Tokens removed from a comment to leave a readable tool name.
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    builtin_regex(
        r"(?i)\bTOOL[\s#-]*\d+\b|^\s*T\d+\s+TOOL-TYPE\b|\b(?:DIA|ER|SL|CL|TL|SD|AD|R|D|L|H)\s*\+?\d[\d.]*",
    )
});

/// The shop's own words for dimensions in tool names: with `KEGEL`, the name in
/// `CHAMFER MILL D12 KEGEL 90` is `CHAMFER MILL`.
#[derive(Debug, Clone, Default)]
pub struct ToolWords(Option<Regex>);

impl ToolWords {
    /// From the words as they were typed; empty ones do not count.
    pub fn new<S: AsRef<str>>(words: &[S]) -> Self {
        let words: Vec<String> = words
            .iter()
            .map(|w| regex::escape(w.as_ref().trim()))
            .filter(|w| !w.is_empty())
            .collect();
        ToolWords(if words.is_empty() {
            None
        } else {
            Regex::new(&format!(r"(?i)\b(?:{})\s*\+?\d[\d.]*", words.join("|"))).ok()
        })
    }
}

/// Collapse whitespace and trim decorative punctuation.
fn tidy(s: &str) -> String {
    text::collapse_whitespace(s)
        .trim_matches([' ', '.', '-', '*', '_'])
        .to_string()
}

/// Parse one G-code comment that declares a tool.
///
/// Handles the conventions of SolidCAM posts, e.g. `* TOOL 20 DIA1.5 END MILL *`, `*TOOL 20 - DIA 1.5 R 0.*`,
/// `---- Tool 17 -- FAST MILL 6 L 30 ER 16 L 100 D6. L30. ----`.
pub fn parse_tool_comment(comment: &str, words: &ToolWords) -> Option<ToolData> {
    let number = TOOL_NUMBER.captures(comment)?;
    let tool_number = number.get(1).or(number.get(2))?.as_str().parse().ok()?;
    let value = |re: &Regex| re.captures(comment).and_then(|c| text::parse_f64(&c[1]));
    let diameter = value(&DIAMETER).or_else(|| value(&D_VALUE)).unwrap_or(0.0);
    let corner_radius = value(&RADIUS).unwrap_or(0.0);
    let tool_type = TOOL_TYPE
        .captures(comment)
        .map_or_default(|c| tidy(&c[1]).to_uppercase());
    let name = NOISE.replace_all(comment, " ");
    let mut name = match &words.0 {
        Some(words) => tidy(&words.replace_all(&name, " ")),
        None => tidy(&name),
    };
    if name.is_empty() {
        name.clone_from(&tool_type);
    }
    Some(ToolData {
        tool_number,
        diameter,
        name: text::truncate_chars(&name, 120).to_string(),
        tool_type,
        corner_radius,
        source: ToolSource::Tap,
        ..ToolData::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axes(line: &str) -> String {
        rotary_axes(line.as_bytes()).to_string()
    }

    #[test]
    fn rotary_words_on_motion_lines_only() {
        assert_eq!(axes("G0 A90. C-45.5"), "AC");
        assert_eq!(axes("N10 G1 X10. B-30. F200."), "B");
        assert_eq!(axes("G65 P9023 A24. T30 H0.5"), "");
        assert_eq!(
            axes("G65P7000 X0. Y0. Z0. A0. B1. C0 D0 E0 (C=TIKUN_X)"),
            ""
        );
        assert_eq!(axes("M98 P1000 (A1 B2 OPERATION)"), "");
        assert_eq!(axes("(TOOL 20 DIA1.5 BALL) G1 X1."), "");
        assert_eq!(axes("G1 X1. ; A90 in a comment"), "");
        assert_eq!(axes("G43.4 H1 A0. C0."), "AC");
    }

    #[test]
    fn scan_collects_tools_operations_and_axes() {
        let program = b"%\r\nO1000\r\n(* TOOL 20 DIA1.5 END MILL *)\r\n(TOOL 3 DRILL D6.8)\r\nM98 P1001 (F-contour44)\r\nG0 A90.\r\n";
        let s = scan(program, Letters::new(None), &ToolWords::default());
        assert_eq!(s.tools.len(), 2);
        assert_eq!(s.primary.as_ref().map(|t| t.tool_number), Some(20));
        assert_eq!(s.operations, ["F-contour44"]);
        assert_eq!(s.axes.to_string(), "A");
    }

    #[test]
    fn operation_blocks_with_their_tools() {
        let program = b"%\nO1000 (1000.TAP)\n( TOOL-1 D12. CORE MILL 12 L 40 ER 32 L 100 )\n\
            G90 G17\nN1 T1 M6\nT12 (NEXT  TOOL)\nG0 X-21. Y-24.7 S2122 M3\nG43 H1 Z10. M8\n\
            (---------------------)\n(ROUGH-CONTOUR - PROFILE)\n(---------------------)\n\
            G1 Z-5. F300\nG91 G1 Z-20.\nG90\nG1 Z-30.5\nG91 G28 Z0\nG90\nM1\n\
            N2 M6\nG43 H12 Z10. S3000 M3\n(-------)\n(DRILL 3.4-CEN D 3.4 - DRILL)\n(-------)\n\
            G81 Z-12. R2. F80\nG80\nM30\n";
        let s = scan(program, Letters::new(None), &ToolWords::default());
        assert_eq!(s.tools.len(), 1, "TOOL-1 is a declaration");
        assert_eq!(s.tools[0].name, "CORE MILL 12");
        assert_eq!(
            s.blocks,
            [
                OperationBlock {
                    name: "ROUGH-CONTOUR".into(),
                    kind: "PROFILE".into(),
                    tool: Some(1),
                    min_z: Some(-30.5),
                    spindle: Some(2122),
                },
                OperationBlock {
                    name: "DRILL 3.4-CEN D 3.4".into(),
                    kind: "DRILL".into(),
                    tool: Some(12),
                    min_z: Some(-12.0),
                    spindle: Some(3000),
                },
            ],
            "incremental moves and reference returns are no depth; M6 alone takes the T word before it"
        );
    }

    #[test]
    fn calls_carry_the_tool_and_sub_programs_the_moves() {
        let program = b"O1000\nT17 M6\nM98 P5006 (FIN-contour20 R-0.05)\nT18 M6\nM98 P5007 (ROUGH-contour36)\nM30\n\
            O5006\n(----------)\n(FIN-CONTOUR20 R-0.05 - PROFILE)\n(----------)\nG1 Z-3.\nM99\n\
            O5007\n(----------)\n(ROUGH-CONTOUR36 - POCKET)\n(----------)\nG1 Z-4.\nM99\n";
        let s = scan(program, Letters::new(None), &ToolWords::default());
        assert_eq!(
            s.calls,
            [
                ("FIN-contour20 R-0.05".to_string(), Some(17)),
                ("ROUGH-contour36".to_string(), Some(18)),
            ]
        );
        let depths: Vec<_> = s
            .blocks
            .iter()
            .map(|b| (b.name.as_str(), b.min_z))
            .collect();
        assert_eq!(
            depths,
            [
                ("FIN-CONTOUR20 R-0.05", Some(-3.0)),
                ("ROUGH-CONTOUR36", Some(-4.0))
            ]
        );
    }

    #[test]
    fn position_comments_are_no_headers() {
        let s = scan(
            b"(-----)\n(B90. A90.)\n(-----)\n(*HOME NO3 - POSITION 2*)\n(-----)\n(SIDE - 2)\n",
            Letters::new(None),
            &ToolWords::default(),
        );
        assert!(s.blocks.is_empty(), "{:?}", s.blocks);
    }

    #[test]
    fn tool_comments() {
        let t = parse_tool_comment("T21 TOOL-TYPE BULL NOSE MILL", &ToolWords::default()).unwrap();
        assert_eq!(
            (t.tool_number, t.tool_type.as_str(), t.name.as_str()),
            (21, "BULL NOSE MILL", "BULL NOSE MILL")
        );
        assert!(parse_tool_comment("NEXT  TOOL", &ToolWords::default()).is_none());
        let t = parse_tool_comment("* TOOL 20 DIA1.5 END MILL *", &ToolWords::default()).unwrap();
        assert_eq!(
            (
                t.tool_number,
                t.diameter,
                t.tool_type.as_str(),
                t.name.as_str()
            ),
            (20, 1.5, "END MILL", "END MILL")
        );
        let t = parse_tool_comment(
            "---- Tool 17 -- FAST MILL 6 L 30 ER 16 L 100 D6. L30. ----",
            &ToolWords::default(),
        )
        .unwrap();
        assert_eq!(
            (t.tool_number, t.diameter, t.name.as_str()),
            (17, 6.0, "FAST MILL 6")
        );
        assert!(parse_tool_comment("no tool here", &ToolWords::default()).is_none());
        // The shop's own words for dimensions.
        let comment = "TOOL 9 DRILL 6 KEGEL 90 L 40 (KEGELSPITZE)";
        let name = |words: &[&str]| {
            let words = ToolWords::new(words);
            parse_tool_comment(comment, &words).unwrap().name
        };
        assert_eq!(name(&[]), "DRILL 6 KEGEL 90 (KEGELSPITZE)");
        assert_eq!(name(&["kegel", " "]), "DRILL 6 (KEGELSPITZE)");
    }
}
