//! CSV export of search results.
//!
//! Same columns as the Python version (UTF-8 with BOM so Excel detects the
//! encoding, `\r\n` line ends, booleans as `Yes`/`No`), plus `axes` and the
//! CAM system (`system`) at the end.

use std::borrow::Cow;
use std::io::{self, Write};

use crate::projects::ProjectRow;

const HEADER: [&str; 15] = [
    "project_name",
    "customer",
    "file_path",
    "file_size",
    "modified_date",
    "scam_version",
    "machine",
    "post_processor",
    "material",
    "raw_stock_type",
    "total_operations",
    "has_5axis",
    "is_compressed",
    "axes",
    "system",
];

/// Quote a field when it contains a separator, quote or line break.
fn field(value: &str) -> Cow<'_, str> {
    if value.contains([',', '"', '\n', '\r']) {
        Cow::Owned(format!("\"{}\"", value.replace('"', "\"\"")))
    } else {
        Cow::Borrowed(value)
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "Yes" } else { "No" }
}

/// Write `rows` as CSV.
///
/// # Errors
///
/// If `out` cannot be written.
pub fn write_csv<W: Write>(rows: &[ProjectRow], out: W) -> io::Result<()> {
    let mut out = io::BufWriter::new(out);
    out.write_all(b"\xEF\xBB\xBF")?;
    out.write_all(HEADER.join(",").as_bytes())?;
    out.write_all(b"\r\n")?;
    for r in rows {
        let cells: [Cow<'_, str>; 15] = [
            field(&r.project_name),
            field(&r.customer),
            field(&r.file_path),
            r.file_size.to_string().into(),
            field(&r.modified_date),
            field(&r.cam_version),
            field(&r.machine),
            field(&r.post_processor),
            field(&r.material),
            field(&r.raw_stock_type),
            r.total_operations.map_or_default(|n| n.to_string()).into(),
            if r.is_plain_file() {
                ""
            } else {
                yes_no(r.has_5axis)
            }
            .into(),
            yes_no(r.is_compressed).into(),
            r.axes.map_or_default(|a| a.to_string()).into(),
            field(&r.system),
        ];
        out.write_all(cells.join(",").as_bytes())?;
        out.write_all(b"\r\n")?;
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_layout() {
        let rows = [ProjectRow {
            project_name: "A, \"B\"".into(),
            file_path: "C:\\x.prz".into(),
            file_size: 12,
            total_operations: Some(3),
            has_5axis: true,
            axes: Some(5),
            system: "solidcam".into(),
            ..ProjectRow::default()
        }];
        let mut out = Vec::new();
        write_csv(&rows, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let mut lines = text.split("\r\n");
        assert!(
            lines
                .next()
                .unwrap()
                .starts_with("\u{feff}project_name,customer,file_path")
        );
        assert_eq!(
            lines.next().unwrap(),
            "\"A, \"\"B\"\"\",,C:\\x.prz,12,,,,,,,3,Yes,No,5,solidcam"
        );
        assert_eq!(lines.next(), Some(""));
    }
}
