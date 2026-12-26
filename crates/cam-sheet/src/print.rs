//! Saving a sheet: a Chromium browser prints the HTML to PDF without a
//! window (`--headless --print-to-pdf`); the page size comes from the
//! template's CSS (`@page { size: A4 portrait }`).
//!
//! `msedge.exe` hands the job to a browser process and returns at once, so
//! the PDF is waited for: it is done when it exists and stops growing.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crate::SheetError;

/// How long the browser may take to write a PDF.
const PRINT_TIMEOUT: Duration = Duration::from_secs(45);
/// How often it is looked at.
const PRINT_POLL: Duration = Duration::from_millis(150);

/// What [`save`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// The sheet as a PDF.
    Pdf(PathBuf),
    /// No browser to print with: the HTML, which prints from any browser.
    Html(PathBuf),
}

impl Output {
    /// Where it is.
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Output::Pdf(p) | Output::Html(p) => p,
        }
    }
}

/// A Chromium browser that prints to PDF: Microsoft Edge (part of Windows
/// 10 and 11), else Google Chrome.
#[must_use]
pub fn browser() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let roots = [
        env("ProgramFiles(x86)"),
        env("ProgramFiles"),
        env("LOCALAPPDATA"),
    ];
    let programs = [
        r"Microsoft\Edge\Application\msedge.exe",
        r"Google\Chrome\Application\chrome.exe",
    ];
    programs.iter().find_map(|program| {
        roots
            .iter()
            .flatten()
            .map(|root| root.join(program))
            .find(|path| path.is_file())
    })
}

/// File name of a project's sheet, without extension: characters Windows
/// does not allow are replaced.
#[must_use]
pub fn file_name(project: &str) -> String {
    let name: String = project
        .trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let name = name.trim_end_matches(['.', ' ']);
    format!(
        "{} - tool sheet",
        if name.is_empty() { "project" } else { name }
    )
}

/// Where sheets go unless the settings say otherwise.
pub fn default_folder() -> PathBuf {
    dirs::document_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("CAM-Workshop")
        .join("Tool sheets")
}

/// `folder\name.ext`, replacing an earlier sheet; when that one cannot be
/// removed (open in a viewer), `name (2).ext` and so on.
fn target(folder: &Path, name: &str, ext: &str) -> PathBuf {
    for n in 1..100 {
        let path = if n == 1 {
            folder.join(format!("{name}.{ext}"))
        } else {
            folder.join(format!("{name} ({n}).{ext}"))
        };
        if !path.exists() || std::fs::remove_file(&path).is_ok() {
            return path;
        }
    }
    folder.join(format!("{name} ({}).{ext}", std::process::id()))
}

/// Save `html` in `folder` as `name.pdf`, printed by `browser`, or as
/// `name.html` without one.
///
/// # Errors
///
/// If the folder or the file cannot be written, the browser does not start, or it does not finish
/// in time.
pub fn save(
    html: &str,
    folder: &Path,
    name: &str,
    browser: Option<&Path>,
) -> Result<Output, SheetError> {
    /// Sheets this process printed, for the names of their pages.
    static COUNT: AtomicU32 = AtomicU32::new(0);
    std::fs::create_dir_all(folder)?;
    let Some(browser) = browser else {
        let path = target(folder, name, "html");
        std::fs::write(&path, html)?;
        return Ok(Output::Html(path));
    };
    let page = std::env::temp_dir().join(format!(
        "cam-workshop-sheet-{}-{}.html",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&page, html)?;
    let pdf = target(folder, name, "pdf");
    let printed = print_pdf(browser, &page, &pdf);
    let _ = std::fs::remove_file(&page);
    printed.map(|()| Output::Pdf(pdf))
}

fn print_pdf(browser: &Path, page: &Path, pdf: &Path) -> Result<(), SheetError> {
    // A profile of its own, so a running browser and its windows are not
    // involved.
    let profile = std::env::temp_dir().join("cam-workshop-print");
    let mut command = Command::new(browser);
    command.args([
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--no-pdf-header-footer",
        "--hide-scrollbars",
    ]);
    command.arg(format!("--user-data-dir={}", profile.display()));
    command.arg(format!("--print-to-pdf={}", pdf.display()));
    command.arg(file_url(page));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW)
    };
    tracing::debug!(
        name: "sheet.print.started",
        { page.path = %page.display(), browser.path = %browser.display() },
        "browser prints the sheet"
    );
    let started = Instant::now();
    let mut child = command.spawn()?;

    let mut last_size = None;
    loop {
        std::thread::sleep(PRINT_POLL);
        let size = std::fs::metadata(pdf)
            .ok()
            .map(|m| m.len())
            .filter(|s| *s > 0);
        let exited = child.try_wait().ok().flatten().is_some();
        if size.is_some() && size == last_size && exited {
            return Ok(());
        }
        last_size = size;
        if started.elapsed() > PRINT_TIMEOUT {
            let _ = child.kill();
            return Err(SheetError::timeout(PRINT_TIMEOUT));
        }
    }
}

/// `file:///C:/Users/…` with the bytes a URL cannot hold escaped.
pub(crate) fn file_url(path: &Path) -> String {
    let text = path.display().to_string().replace('\\', "/");
    let mut url = String::from("file:///");
    for byte in text.trim_start_matches('/').bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                url.push(byte as char);
            }
            _ => {
                let _ = write!(url, "%{byte:02X}");
            }
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_urls() {
        assert_eq!(
            file_name("10012-X20034A-00"),
            "10012-X20034A-00 - tool sheet"
        );
        assert_eq!(file_name(r"a/b:c*"), "a_b_c_ - tool sheet");
        assert_eq!(file_name(" . "), "project - tool sheet");
        assert_eq!(
            file_url(Path::new(r"C:\Users\Łucja\Temp\a b.html")),
            "file:///C:/Users/%C5%81ucja/Temp/a%20b.html"
        );
    }

    #[test]
    fn without_a_browser_the_html_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let out = save("<p>x</p>", dir.path(), "p - tool sheet", None).unwrap();
        assert_eq!(out, Output::Html(dir.path().join("p - tool sheet.html")));
        // Saving again replaces it.
        let again = save("<p>y</p>", dir.path(), "p - tool sheet", None).unwrap();
        assert_eq!(again, out);
        assert_eq!(std::fs::read_to_string(out.path()).unwrap(), "<p>y</p>");
    }
}
