//! Any files as projects: NC programs, drawings, models, whatever the jobs of
//! a shop are.
//!
//! [`AnyFile`] is the adapter. Which files are projects is the user's choice,
//! by extension ([`DiscoverOptions::files`]). Of a file it tells what is
//! certain whatever wrote it: name, folder, size and date, the kind (`NC
//! file`), and the comments at its top, word for word. They are searched, and
//! the rules of the settings can find the machine or the material in them.
//! What the file *does* (operations, tools, axes) is not read, and the project
//! says so ([`CamProject::plain_file`]).
//!
//! [`DiscoverOptions::files`]: cam_core::scan::DiscoverOptions::files

use std::fs::File;
use std::io::Read;
use std::path::Path;

use cam_core::adapter::CamAdapter;
use cam_core::extract::{ExtractError, ExtractOptions};
use cam_core::model::CamProject;
use cam_core::text::{Letters, collapse_whitespace};
use nclex::dialect::Dialect;
use nclex::lex::{TokenKind, tokens};

/// Raise it whenever a change alters what is read.
const EXTRACTOR_VERSION: u32 = 1;

/// How much of a file is searched for comments.
const HEAD: u64 = 64 * 1024;
/// Comments kept.
const COMMENTS: usize = 100;

/// The adapter for files of no CAM system.
#[derive(Debug, Clone, Copy)]
pub struct AnyFile;

impl CamAdapter for AnyFile {
    fn id(&self) -> &'static str {
        "file"
    }

    fn name(&self) -> &'static str {
        "File"
    }

    /// None of its own: the user chooses them.
    fn file_extensions(&self) -> &'static [&'static str] {
        &[]
    }

    fn is_project_dir(&self, _: &[String]) -> bool {
        false
    }

    fn takes_any_file(&self) -> bool {
        true
    }

    fn extractor_version(&self) -> u32 {
        EXTRACTOR_VERSION
    }

    fn read(
        &self,
        path: &Path,
        project: &mut CamProject,
        options: &ExtractOptions,
    ) -> Result<(), ExtractError> {
        project.plain_file = true;
        project.is_compressed = false;
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        project.cam_version = format!("{} file", extension.to_uppercase())
            .trim()
            .to_string();
        if extension.eq_ignore_ascii_case("stl") {
            // The file is its own model.
            project.target_stl = Some(file_name(path));
        }

        let mut head = Vec::new();
        File::open(path)?.take(HEAD).read_to_end(&mut head)?;
        if !is_text(&head) {
            return Ok(());
        }
        let text = Letters::new(options.read.code_page).decode(&head);
        project.version_info = comments(&text).join("\n");
        let fields = &options.fields;
        for (field, rules) in [
            (&mut project.machine, &fields.machine),
            (&mut project.post_processor, &fields.post_processor),
            (&mut project.material, &fields.material),
            (&mut project.raw_stock_type, &fields.raw_stock_type),
        ] {
            *field = rules.field_value(&project.version_info).unwrap_or_default();
        }
        Ok(())
    }

    /// The one file such a project has is itself.
    fn read_file(&self, project: &Path, rel: &str) -> Result<Vec<u8>, ExtractError> {
        if rel != file_name(project) {
            return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
        }
        Ok(std::fs::read(project)?)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Whether a file that begins like this is text: it has no control characters
/// but those of printers and of punched tape (`DC1`–`DC4`, end of file).
fn is_text(head: &[u8]) -> bool {
    !head.starts_with(b"%PDF-")
        && head
            .iter()
            .all(|b| !b.is_ascii_control() || matches!(b, b'\t'..=b'\r' | 0x11..=0x14 | 0x1A))
}

/// The comments of a program, `(…)` and `;…`, in order.
///
/// Only of lines that are understood to the last character: the brackets of a
/// formula or of another language are no comment.
fn comments(text: &str) -> Vec<String> {
    let dialect = Dialect::generic_iso();
    let mut found: Vec<String> = Vec::new();
    for line in text.lines() {
        // HEIDENHAIN programs number their lines: `12 ;TOOL LIST`.
        let line = line.trim_start();
        let line = match line.trim_start_matches(|c: char| c.is_ascii_digit()) {
            rest if rest.starts_with(' ') => rest,
            _ => line,
        };
        let tokens: Vec<_> = tokens(line, &dialect).collect();
        if tokens.iter().any(|t| {
            t.diagnostic().is_some() || matches!(t.kind(), TokenKind::Macro | TokenKind::Other)
        }) {
            continue;
        }
        for token in tokens {
            if token.kind() != TokenKind::Comment {
                continue;
            }
            let comment = token.text();
            let comment = comment
                .strip_prefix('(')
                .and_then(|c| c.strip_suffix(')'))
                .or_else(|| comment.strip_prefix(';'))
                .unwrap_or(comment);
            let comment = collapse_whitespace(comment);
            let comment = comment.trim();
            if comment.chars().any(char::is_alphanumeric) && !found.iter().any(|f| f == comment) {
                found.push(comment.to_string());
                if found.len() == COMMENTS {
                    return found;
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use cam_core::patterns::PatternSet;
    use pretty_assertions::assert_eq;

    use super::*;

    fn read(name: &str, content: &[u8], options: &ExtractOptions) -> CamProject {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        cam_core::extract::extract_as(&AnyFile, &path, options)
    }

    #[test]
    fn a_program_tells_its_comments_only() {
        let options = ExtractOptions {
            fields: cam_core::extract::FieldPatterns {
                material: PatternSet::parse(&["after:MATERIAL:"]).0,
                ..Default::default()
            },
            ..ExtractOptions::default()
        };
        let program = b"%\r\nO1000 (PLATE 12-34  REV B)\r\n(MATERIAL: S235)\r\n(-----)\r\n\
            N10 T1 M6 (6MM ENDMILL)\r\nG0 X10. Z-5.\r\n(PLATE 12-34 REV B)\r\nM30\r\n%\r\n";
        let p = read("Plate.NC", program, &options);
        assert_eq!(
            p.version_info,
            "PLATE 12-34 REV B\nMATERIAL: S235\n6MM ENDMILL"
        );
        assert_eq!(p.material, "S235");
        assert_eq!(
            (p.project_name.as_str(), p.cam_version.as_str()),
            ("Plate", "NC file")
        );
        assert_eq!((p.system.as_str(), p.error), ("file", None));
        assert!(p.plain_file && !p.is_compressed);
        assert!(p.tools.is_empty() && p.operations.is_empty());
    }

    #[test]
    fn comments_of_other_controls() {
        assert_eq!(
            comments(
                ";PLATE 12-34\nT=\"DRILL 5\" M6 ;DRILL\nCYCLE83(10,0,2)\nR1=(R2+3)\nMSG(\"A\")\nG0 X1 ;TOP\n"
            ),
            ["PLATE 12-34", "TOP"]
        );
        assert_eq!(
            comments(
                "0 BEGIN PGM PLATE MM\n1 ;PLATE 12-34\n2 L X+10 (Q1) R0\n3 END PGM PLATE MM\n"
            ),
            ["PLATE 12-34"]
        );
        assert_eq!(
            comments("; layer_height = 0.2\nG28 ; home\n"),
            ["layer_height = 0.2", "home"]
        );
    }

    /// Brackets and semicolons mean other things in other files.
    #[test]
    fn other_texts_have_no_comments() {
        for text in [
            "ISO-10303-21;\nHEADER;\nFILE_NAME('a.step','2024',('B'));\n#10=CARTESIAN_POINT('',(0.,1.,2.));\n",
            "int cut(double x);\nif (a) { b(); }\n",
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n",
            "part;qty\n1;2\nA;5\n",
            "{\"a\": [1, 2]}\n<a b=\"(c)\"/>\n",
            "IF[#1EQ2]GOTO10\n#100=#1+(2)\n",
        ] {
            assert_eq!(comments(text), Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn files_that_are_no_text() {
        for (name, content) in [
            ("a.pdf", &b"%PDF-1.7\n(TITLE)\n"[..]),
            ("a.dwg", b"AC1032\0\0(TITLE)\n"),
            ("empty.nc", b""),
        ] {
            let p = read(name, content, &ExtractOptions::default());
            assert_eq!((p.version_info.as_str(), p.error), ("", None), "{name}");
        }
        // Programs punched for a reader.
        assert!(is_text(b"\x12%\r\n(A)\r\n%\x14\x1a"));
    }

    #[test]
    fn an_stl_is_its_own_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Cup.STL");
        std::fs::write(&path, b"solid cup\nendsolid cup\n").unwrap();
        let p = cam_core::extract::extract_as(&AnyFile, &path, &ExtractOptions::default());
        let stl = p.target_stl.unwrap();
        assert_eq!(
            AnyFile.read_file(&path, &stl).unwrap(),
            std::fs::read(&path).unwrap()
        );
        AnyFile.read_file(&path, "../other.stl").unwrap_err();
    }
}
