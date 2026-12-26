//! The documents SolidWorks has open, read from its window titles.
//!
//! SolidCAM runs inside SolidWorks, and the CAM-Part it shows is an assembly
//! SolidWorks has open: `<CAM-Part>.SLDASM`, in the CAM-Part's folder (or in
//! the folder a `.prz` archive is unpacked to). SolidWorks names the active
//! document in its main window's title, and every open document in the
//! title of the document's own window:
//!
//! ```text
//! SOLIDWORKS Premium 2024 SP3.0 - [S100000001-00.SLDASM *]
//! S100000001-00.SLDASM
//! ```
//!
//! Without file extensions shown in Windows, the names come without them.
//! Reading titles asks nothing of SolidWorks and needs no COM.

use std::path::Path;

/// The names of the documents every running SolidWorks has open, without
/// their extension (`S100000001-00`), the active ones first; empty when
/// SolidWorks is not running.
#[must_use]
pub fn open_documents() -> Vec<String> {
    let mut documents: Vec<(String, bool)> = Vec::new();
    for (title, main) in imp::solidworks_titles() {
        let Some(name) = document_name(&title, main) else {
            continue;
        };
        match documents
            .iter_mut()
            .find(|(known, _)| known.eq_ignore_ascii_case(&name))
        {
            Some((_, active)) => *active |= main,
            None => documents.push((name, main)),
        }
    }
    documents.sort_by_key(|(_, active)| !active);
    documents.into_iter().map(|(name, _)| name).collect()
}

/// Whether SolidWorks has the CAM-Part assembly of the project at `path` open.
///
/// Then its lock file `~$<name>.SLDASM` sits next to the assembly, in the
/// project folder (or the folder an archive is unpacked to, beside it).
#[must_use]
pub fn is_locked(path: &Path, name: &str) -> bool {
    let lock = format!("~${name}.SLDASM");
    let folder = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.with_extension("")
    };
    folder.join(&lock).exists() || folder.join(name).join(&lock).exists()
}

/// The document a SolidWorks window title names: in brackets in the main
/// window's title, the whole title of a document window. Modified marks
/// (` *`) and the SolidWorks extensions are dropped.
#[must_use]
pub fn document_name(title: &str, main_window: bool) -> Option<String> {
    let name = if main_window {
        let open = title.rfind('[')?;
        let close = title[open..].find(']')? + open;
        &title[open + 1..close]
    } else {
        title
    };
    let name = name.trim().trim_end_matches('*').trim_end();
    let lower = name.to_ascii_lowercase();
    let name = [".sldasm", ".sldprt"]
        .iter()
        .find(|ext| lower.ends_with(*ext))
        .map_or(name, |ext| &name[..name.len() - ext.len()]);
    let name = name.trim();
    let plausible = !name.is_empty()
        && name.len() <= 255
        && !name.contains(['\\', '/', ':', '<', '>', '|', '"', '?', '\n']);
    plausible.then(|| name.to_string())
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    };
    use windows::core::{BOOL, PWSTR};

    /// Titles of SolidWorks' visible top-level windows (`true`) and of their
    /// child windows (`false`).
    pub fn solidworks_titles() -> Vec<(String, bool)> {
        let mut top: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `top`, which outlives the call.
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&raw mut top as isize));
        }
        let mut titles = Vec::new();
        for hwnd in top {
            // SAFETY: plain window queries on a handle EnumWindows gave.
            if unsafe { !IsWindowVisible(hwnd).as_bool() } || !is_solidworks(hwnd) {
                continue;
            }
            titles.push((title(hwnd), true));
            let mut children: Vec<HWND> = Vec::new();
            // SAFETY: as above, for the child windows.
            unsafe {
                let _ = EnumChildWindows(
                    Some(hwnd),
                    Some(collect),
                    LPARAM(&raw mut children as isize),
                );
            }
            titles.extend(
                children
                    .into_iter()
                    .map(title)
                    .filter(|t| !t.is_empty())
                    .map(|t| (t, false)),
            );
        }
        titles
    }

    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the `Vec<HWND>` the enumerating call passed.
        let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
        list.push(hwnd);
        true.into()
    }

    fn title(hwnd: HWND) -> String {
        let mut buffer = [0u16; 512];
        // SAFETY: the buffer's length bounds the copy.
        let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
        String::from_utf16_lossy(&buffer[..usize::try_from(len).unwrap_or(0)])
    }

    /// Characters kept of a program's path.
    const PATH_LEN: u32 = 1024;

    /// Whether the window belongs to `SLDWORKS.exe`.
    fn is_solidworks(hwnd: HWND) -> bool {
        let mut pid = 0u32;
        // SAFETY: plain queries; the process handle is closed before returning.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let mut buffer = [0u16; PATH_LEN as usize];
            let mut len = PATH_LEN;
            let named = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &raw mut len,
            );
            let _ = CloseHandle(process);
            named.is_ok()
                && String::from_utf16_lossy(&buffer[..len as usize])
                    .rsplit(['\\', '/'])
                    .next()
                    .is_some_and(|exe| exe.eq_ignore_ascii_case("SLDWORKS.exe"))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn solidworks_titles() -> Vec<(String, bool)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_titles() {
        let main = |t: &str| document_name(t, true);
        let child = |t: &str| document_name(t, false);
        assert_eq!(
            main("SOLIDWORKS Premium 2024 SP3.0 - [S100000001-00.SLDASM *]").as_deref(),
            Some("S100000001-00")
        );
        assert_eq!(
            main("SOLIDWORKS Premium 2019 SP2.0 - [10012-X20034A-00]").as_deref(),
            Some("10012-X20034A-00"),
            "extensions hidden in Windows"
        );
        assert_eq!(main("SOLIDWORKS Premium 2024 SP3.0"), None, "no document");
        assert_eq!(
            child("ABC123456_005-REV-C.SLDASM").as_deref(),
            Some("ABC123456_005-REV-C")
        );
        assert_eq!(child("CAM.sldprt *").as_deref(), Some("CAM"));
        assert_eq!(child(r"C:\Parts\x.SLDPRT"), None);
        assert_eq!(child(""), None);
    }
}
