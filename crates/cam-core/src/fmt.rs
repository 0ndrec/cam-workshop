//! Display formatting shared by the UI, CSV export and CLI.

/// Human-readable byte count: `532 B`, `5.7 MB`, `1.0 TB` (binary units).
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "one decimal is shown; f64 is exact up to 8 PB"
)]
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    for unit in &UNITS[..UNITS.len() - 1] {
        if value < 1024.0 {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.0;
    }
    format!("{value:.1} {}", UNITS[UNITS.len() - 1])
}

/// Tool diameter: `Ø12`, `Ø5.98`, `Ø0.001`; `-` when absent, zero or not finite.
#[must_use]
pub fn fmt_diameter(diameter: Option<f64>) -> String {
    match diameter {
        Some(d) if d != 0.0 && d.is_finite() => {
            let fixed = format!("{d:.3}");
            let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
            format!("Ø{trimmed}")
        }
        _ => "-".to_string(),
    }
}

/// A length to at most `decimals` places, trailing zeros dropped: `35.5`,
/// `-25`, `0.021`.
#[must_use]
pub fn fmt_number(value: f64, decimals: usize) -> String {
    let fixed = format!("{value:.decimals$}");
    let trimmed = if fixed.contains('.') {
        fixed.trim_end_matches('0').trim_end_matches('.')
    } else {
        &fixed
    };
    match trimmed {
        "-0" => "0".to_string(),
        t => t.to_string(),
    }
}

/// Seconds of a SolidCAM time (`h:mm:ss`, spaces allowed).
#[must_use]
pub fn parse_hms(time: &str) -> Option<u64> {
    let mut parts = time.split(':').map(|p| p.trim().parse::<u64>());
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(Ok(h)), Some(Ok(m)), Some(Ok(s)), None) => Some(h * 3600 + m * 60 + s),
        _ => None,
    }
}

/// `h:mm:ss`.
#[must_use]
pub fn fmt_hms(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// Seconds as a time to plan with: `14 h 20 min`, `45 s`. What is over a full
/// minute is left out, so the text never says more than there is.
#[must_use]
pub fn fmt_span(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) => format!("{seconds} s"),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Seconds of a time as people type it: `1:30:00` and `1:30` (hours first),
/// `1h 30m`, `45s`, `1.5 h`; a plain number is minutes.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "checked to be finite and below 1e15; the parts have no sign"
)]
pub fn parse_duration(text: &str) -> Option<u64> {
    let text = text.trim().to_lowercase();
    if text.contains(':') {
        let parts: Vec<u64> = text
            .split(':')
            .map(|p| {
                let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
                digits.then(|| p.parse().ok()).flatten()
            })
            .collect::<Option<_>>()?;
        let (h, m, s) = match parts[..] {
            [h, m] => (h, m, 0),
            [h, m, s] => (h, m, s),
            _ => return None,
        };
        return (m < 60 && s < 60)
            .then(|| h.checked_mul(3600)?.checked_add(m * 60 + s))
            .flatten();
    }
    let mut seconds = 0.0;
    let mut rest = text.as_str();
    let mut last_unit = f64::INFINITY;
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ','))
            .unwrap_or(rest.len());
        let value: f64 = rest[..end].replace(',', ".").parse().ok()?;
        rest = rest[end..].trim_start();
        let end = rest
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(rest.len());
        let unit = match &rest[..end] {
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
            // Only alone: `1h 30` could be anything.
            "" if last_unit.is_infinite() && rest.is_empty() => 60.0,
            _ => return None,
        };
        if unit >= last_unit {
            return None;
        }
        last_unit = unit;
        seconds += value * unit;
        rest = rest[end..].trim_start();
    }
    (last_unit.is_finite() && seconds < 1e15).then(|| seconds.round() as u64)
}

/// An operation type as a post names it, for reading: `SPIRAL-POCKET` →
/// `Spiral pocket`, `HSS-MORPH-BETWEEN-CURVES` → `HSS morph between curves`.
#[must_use]
pub fn fmt_kind(kind: &str) -> String {
    const ACRONYMS: [&str; 7] = ["HSS", "HSM", "HSR", "SIM", "3D", "4X", "5X"];
    let words: Vec<String> = kind
        .split(['-', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            if ACRONYMS.contains(&w) {
                w.to_string()
            } else {
                w.to_lowercase()
            }
        })
        .collect();
    let text = words.join(" ");
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Box size: `50 × 40 × 30.5 mm` (`units` may be empty).
#[must_use]
pub fn fmt_box(size: [f64; 3], units: &str) -> String {
    let [x, y, z] = size.map(|v| fmt_number(v, 2));
    format!("{x} × {y} × {z} {units}").trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_kinds() {
        assert_eq!(parse_hms("  0:02:18"), Some(138));
        assert_eq!(parse_hms("1:59:50"), Some(7190));
        assert_eq!(parse_hms(""), None);
        assert_eq!(parse_hms("2:18"), None);
        assert_eq!(fmt_hms(7328), "2:02:08");
    }

    #[test]
    fn typed_times() {
        for (text, seconds) in [
            ("1:30:05", 5405),
            ("0:18", 18 * 60),
            (" 90 ", 90 * 60),
            ("2,5", 150),
            ("1h 30m", 5400),
            ("1h30m10s", 5410),
            ("1.5 h", 5400),
            ("45 sec", 45),
            ("20 min", 1200),
            ("0", 0),
        ] {
            assert_eq!(parse_duration(text), Some(seconds), "{text}");
            // What the application shows can be typed again.
            assert_eq!(parse_duration(&fmt_hms(seconds)), Some(seconds));
        }
        for (seconds, text) in [
            (0, "0 s"),
            (59, "59 s"),
            (119, "1 min"),
            (7200, "2 h"),
            (51_650, "14 h 20 min"),
        ] {
            assert_eq!(fmt_span(seconds), text);
            assert_eq!(
                parse_duration(text),
                Some(seconds - seconds % 60 * u64::from(seconds > 59))
            );
        }
        for text in [
            "", "abc", "-5", "1:75", "1:2:3:4", "1:", ":30", "1h 30", "30m 1h", "5 days", "1..5",
            "1 h 1 h", ".", "1e5", "+1:30",
        ] {
            assert_eq!(parse_duration(text), None, "{text}");
        }
    }

    #[test]
    fn kinds() {
        assert_eq!(fmt_kind("PROFILE"), "Profile");
        assert_eq!(fmt_kind("SPIRAL-POCKET"), "Spiral pocket");
        assert_eq!(
            fmt_kind("HSS-MORPH-BETWEEN-CURVES"),
            "HSS morph between curves"
        );
        assert_eq!(fmt_kind(""), "");
    }

    #[test]
    fn numbers_and_boxes() {
        assert_eq!(fmt_number(35.5, 2), "35.5");
        assert_eq!(fmt_number(-25.0, 2), "-25");
        assert_eq!(fmt_number(-0.0001, 2), "0");
        assert_eq!(fmt_number(12.345, 1), "12.3");
        assert_eq!(fmt_number(2122.0, 0), "2122");
        assert_eq!(fmt_box([50.0, 40.0, 30.5], "mm"), "50 × 40 × 30.5 mm");
        assert_eq!(fmt_box([45.999, 1.0, 2.0], ""), "46 × 1 × 2");
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(532), "532 B");
        assert_eq!(human_size(1024), "1.0 KB");
        assert_eq!(human_size(6_014_942), "5.7 MB");
        assert_eq!(human_size(1 << 50), "1.0 PB");
    }

    #[test]
    fn diameters() {
        assert_eq!(fmt_diameter(None), "-");
        assert_eq!(fmt_diameter(Some(0.0)), "-");
        assert_eq!(fmt_diameter(Some(12.0)), "Ø12");
        assert_eq!(fmt_diameter(Some(5.98)), "Ø5.98");
        assert_eq!(fmt_diameter(Some(f64::NAN)), "-");
    }
}
