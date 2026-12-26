//! Small byte/text helpers for project files.

use std::borrow::Cow;

use encoding_rs::Encoding;

/// The code pages text of project files can be in, with the letters they are
/// for.
pub const CODE_PAGES: [(u16, &str); 14] = [
    (1252, "Western European"),
    (1250, "Central European"),
    (1251, "Cyrillic"),
    (1253, "Greek"),
    (1254, "Turkish"),
    (1255, "Hebrew"),
    (1256, "Arabic"),
    (1257, "Baltic"),
    (1258, "Vietnamese"),
    (874, "Thai"),
    (932, "Japanese"),
    (936, "Chinese, simplified"),
    (950, "Chinese, traditional"),
    (949, "Korean"),
];

fn encoding(code_page: u16) -> Option<&'static Encoding> {
    use encoding_rs::{
        BIG5, EUC_KR, GBK, SHIFT_JIS, WINDOWS_874, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
        WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
    };
    Some(match code_page {
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1252 => WINDOWS_1252,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        _ => return None,
    })
}

/// The code page Windows uses for text that is not Unicode.
#[cfg(windows)]
fn windows_code_page() -> Option<u16> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        safe fn GetACP() -> u32;
    }
    u16::try_from(GetACP()).ok()
}

#[cfg(not(windows))]
fn windows_code_page() -> Option<u16> {
    None
}

/// Decodes the text of project files: UTF-8 when it is valid UTF-8, else the
/// letters of a Windows code page.
#[derive(Debug, Clone, Copy)]
pub struct Letters(
    /// `None`: Western letters, but words of Hebrew ones read as such.
    Option<&'static Encoding>,
);

impl Letters {
    /// The letters of `code_page`; without one, those Windows uses.
    #[must_use]
    pub fn new(code_page: Option<u16>) -> Self {
        Self::choose(code_page, windows_code_page())
    }

    fn choose(chosen: Option<u16>, windows: Option<u16>) -> Self {
        // A Western Windows says little: its shop may still have files with
        // Hebrew names.
        let regional = windows.filter(|page| *page != 1252);
        Letters(chosen.or(regional).and_then(encoding))
    }

    /// The text in `bytes`.
    #[must_use]
    pub fn decode(self, bytes: &[u8]) -> Cow<'_, str> {
        match (std::str::from_utf8(bytes), self.0) {
            (Ok(text), _) => Cow::Borrowed(text),
            (Err(_), Some(encoding)) => encoding.decode_without_bom_handling(bytes).0,
            (Err(_), None) => Cow::Owned(western_or_hebrew(bytes)),
        }
    }
}

/// Western letters stand between ASCII ones (`Fräser`), Hebrew ones make
/// whole words: a run of two or more of them, with no ASCII letter next to
/// it, is read as Windows-1255.
fn western_or_hebrew(bytes: &[u8]) -> String {
    let hebrew = |b: &u8| (0xE0..=0xFA).contains(b);
    let mut text = String::with_capacity(bytes.len() + 8);
    let mut at = 0;
    while at < bytes.len() {
        let high = bytes[at..].iter().take_while(|b| !b.is_ascii()).count();
        if high == 0 {
            text.push(char::from(bytes[at]));
            at += 1;
            continue;
        }
        let run = &bytes[at..at + high];
        let letter = |b: Option<&u8>| b.is_some_and(u8::is_ascii_alphabetic);
        let alone = !letter(at.checked_sub(1).map(|i| &bytes[i])) && !letter(bytes.get(at + high));
        let encoding = if high >= 2 && alone && run.iter().all(hebrew) {
            encoding_rs::WINDOWS_1255
        } else {
            encoding_rs::WINDOWS_1252
        };
        text.push_str(&encoding.decode_without_bom_handling(run).0);
        at += high;
    }
    text
}

/// Lazily yield runs of printable ASCII (`0x20..=0x7E`) at least `min_len` long.
///
/// Callers that only need the first few runs (`.take(n)`) stop scanning early.
pub fn printable_runs(bytes: &[u8], min_len: usize) -> impl Iterator<Item = &str> {
    bytes
        .split(|b| !(0x20..=0x7e).contains(b))
        .filter(move |run| run.len() >= min_len)
        // ASCII is UTF-8, so none is dropped here.
        .filter_map(|run| std::str::from_utf8(run).ok())
}

/// Parse a decimal: surrounding whitespace and trailing dots are
/// ignored (`"6."`, `" 1.5. "`); non-finite values are rejected.
#[must_use]
pub fn parse_f64(s: &str) -> Option<f64> {
    let t = s.trim().trim_end_matches('.');
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parse a non-negative integer written as a decimal (`"20"`, `"20.0"`).
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the range is checked first; a fraction is dropped on purpose"
)]
pub fn parse_u32(s: &str) -> Option<u32> {
    parse_f64(s)
        .filter(|v| (0.0..=f64::from(u32::MAX)).contains(v))
        .map(|v| v as u32)
}

/// Collapse every run of whitespace into a single space.
#[must_use]
pub fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// Title case: a letter that follows a non-letter is uppercased, any other
/// letter is lowercased (`"o'neil 3d" -> "O'Neil 3D"`).
#[must_use]
pub fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_letter = false;
    for c in s.chars() {
        if prev_letter {
            out.extend(c.to_lowercase());
        } else {
            out.extend(c.to_uppercase());
        }
        prev_letter = c.is_alphabetic();
    }
    out
}

/// At least one uppercase letter and no lowercase ones (`"NASA 2024"`).
pub fn is_all_caps(s: &str) -> bool {
    s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase)
}

/// The first `n` characters of `s`.
#[must_use]
pub fn truncate_chars(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_runs_stop_at_control_bytes() {
        let runs: Vec<&str> = printable_runs(b"CT32.\0HAAS_5X\x01ab\x02FACE D50", 3).collect();
        assert_eq!(runs, ["CT32.", "HAAS_5X", "FACE D50"]);
    }

    #[test]
    fn letters_of_code_pages() {
        let cyrillic = [0xC0, 0xC1, 0xE0, 0xE1, b' ', b'5'];
        let cyrillic_text = "\u{410}\u{411}\u{430}\u{431} 5";
        let hebrew = [0xE0, 0xEC, 0xE1, 0xE9, b' ', b'5'];
        let german = b"Fr\xE4ser \xD85";
        let french = b"cr\xE9\xE9e";
        let read = |chosen, windows, bytes: &[u8]| {
            Letters::choose(chosen, windows).decode(bytes).into_owned()
        };
        // The one chosen, whatever Windows uses.
        assert_eq!(read(Some(1251), Some(1252), &cyrillic), cyrillic_text);
        assert_eq!(read(Some(1255), Some(1251), &hebrew), "אלבי 5");
        assert_eq!(read(Some(1252), Some(1255), &hebrew), "àìáé 5");
        // Automatic: a regional Windows has its own letters.
        assert_eq!(read(None, Some(1251), &cyrillic), cyrillic_text);
        assert_eq!(read(None, Some(1255), &hebrew), "אלבי 5");
        // A Western one, or UTF-8: Western letters and Hebrew words.
        for windows in [Some(1252), Some(65001), None] {
            assert_eq!(read(None, windows, german), "Fräser Ø5");
            assert_eq!(read(None, windows, french), "créée");
            assert_eq!(read(None, windows, &hebrew), "אלבי 5");
        }
        // UTF-8 is read as such in any case.
        assert_eq!(read(Some(1251), None, "Ø5 אלבי".as_bytes()), "Ø5 אלבי");
        for (page, name) in CODE_PAGES {
            assert!(encoding(page).is_some(), "{page} {name}");
        }
    }

    #[test]
    fn numbers() {
        assert_eq!(parse_f64("6."), Some(6.0));
        assert_eq!(parse_f64(" 1.5. "), Some(1.5));
        assert_eq!(parse_f64("."), None);
        assert_eq!(parse_f64("inf"), None);
        assert_eq!(parse_u32("20.0"), Some(20));
        assert_eq!(parse_u32("-1"), None);
    }

    #[test]
    fn case_helpers() {
        assert_eq!(title_case("o'neil 3d prints"), "O'Neil 3D Prints");
        assert_eq!(title_case("αβγ δεζ"), "Αβγ Δεζ");
        assert!(is_all_caps("NASA 2024"));
        assert!(!is_all_caps("2024"));
        assert_eq!(collapse_whitespace("a \t\n b"), "a b");
        assert_eq!(truncate_chars("αβγ", 2), "αβ");
    }
}
