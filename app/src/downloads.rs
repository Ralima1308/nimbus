// A finished download (the owner, 2026-11-15): a thread watches the top of
// the Downloads folder (ReadDirectoryChangesW, file names only, nothing on a
// timer). Browsers write a file under a passing name and give it its own at
// the end: Chrome and Edge "x.zip.crdownload", Firefox "x.zip.part" next to an
// empty "x.zip". That rename is the download finishing. A file that comes in
// under its own name (a copy, an app writing straight there) counts once it
// has settled: not empty, not growing, and no passing name of it beside it. A
// file copied into the folder by hand shows too; the folder cannot tell.

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ACTION_ADDED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

use crate::log;

/// A file under its own name counts once it has not grown for this long.
const SETTLE: Duration = Duration::from_millis(1000);
/// The same file finishing again this soon (a browser writing it twice) shows once.
const AGAIN: Duration = Duration::from_secs(10);

/// The passing names of browsers' downloads under way: only a rename from one
/// of these finishes a download (Word saving a file there renames its
/// "~WRD0001.tmp" over it).
const PASSING: [&str; 6] = [".crdownload", ".part", ".partial", ".download", ".opdownload", ".!ut"];

fn downloading(name: &str) -> bool {
    let lower = name.to_lowercase();
    PASSING.iter().any(|ext| lower.ends_with(ext))
}

/// A name a download goes by while under way, or one never meant to be seen
/// (an app's temporary file, Office's lock file).
pub fn passing(name: &str) -> bool {
    let lower = name.to_lowercase();
    downloading(&lower)
        || lower.ends_with(".tmp")
        || lower.starts_with('~')
        || lower.starts_with("unconfirmed ")
        || lower.starts_with('.')
        || lower == "desktop.ini"
        || lower == "thumbs.db"
}

/// What a change in the folder means: a file that may have finished, by name,
/// and whether it was renamed from a passing name (finished at once) rather
/// than added under its own (to settle first).
#[derive(Debug, PartialEq)]
pub enum Seen {
    Renamed(String),
    Added(String),
}

pub fn seen(action: u32, old: Option<&str>, name: &str) -> Option<Seen> {
    if passing(name) {
        return None;
    }
    match action {
        FILE_ACTION_RENAMED_NEW_NAME if old.is_some_and(downloading) => Some(Seen::Renamed(name.to_string())),
        FILE_ACTION_ADDED => Some(Seen::Added(name.to_string())),
        _ => None,
    }
}

/// The Downloads folder, where Windows keeps it (it may have been moved).
fn folder() -> Option<PathBuf> {
    let mut path = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut path) };
    if hr < 0 || path.is_null() {
        return None;
    }
    let len = (0..).take_while(|&i| unsafe { *path.add(i) } != 0).count();
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(path, len) });
    unsafe { CoTaskMemFree(Some(path as *const _)) };
    Some(PathBuf::from(text))
}

/// Reports each finished download's path and size from threads of its own.
pub fn start(report: impl Fn(PathBuf, u64) + Send + Sync + 'static) {
    let Some(dir) = folder() else {
        log::line("downloads: no Downloads folder, nothing to watch");
        return;
    };
    log::line(format!("downloads: watching {}", dir.display()));
    let report = Arc::new(report);
    let _ = std::thread::Builder::new().name("nimbus-downloads".into()).spawn(move || {
        let wide: Vec<u16> = dir.as_os_str().encode_wide_nul();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            log::line("downloads: could not open the folder");
            return;
        }
        let shown: Arc<Mutex<Vec<(PathBuf, Instant)>>> = Arc::default();
        // u32-aligned, as Windows writes FILE_NOTIFY_INFORMATION records.
        let mut buffer = vec![0u32; 16 * 1024];
        loop {
            let mut written = 0u32;
            let ok = unsafe {
                ReadDirectoryChangesW(
                    handle,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 4) as u32,
                    0,
                    FILE_NOTIFY_CHANGE_FILE_NAME,
                    &mut written,
                    std::ptr::null_mut(),
                    None,
                )
            };
            if ok == 0 {
                log::line("downloads: watching the folder failed, stopped");
                return;
            }
            // 0 written: too many changes at once for the buffer; they are lost.
            let mut old: Option<String> = None;
            let mut at = 0usize;
            let bytes = buffer.as_ptr() as *const u8;
            while written > 0 {
                let record = unsafe { &*(bytes.add(at) as *const FILE_NOTIFY_INFORMATION) };
                let name_ptr = unsafe { bytes.add(at + std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName)) } as *const u16;
                let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name_ptr, record.FileNameLength as usize / 2) });
                if record.Action == FILE_ACTION_RENAMED_OLD_NAME {
                    old = Some(name);
                } else {
                    if let Some(seen) = seen(record.Action, old.as_deref(), &name) {
                        check(dir.clone(), seen, report.clone(), shown.clone());
                    }
                    old = None;
                }
                if record.NextEntryOffset == 0 {
                    break;
                }
                at += record.NextEntryOffset as usize;
            }
        }
    });
}

trait WideNul {
    fn encode_wide_nul(&self) -> Vec<u16>;
}

impl WideNul for std::ffi::OsStr {
    fn encode_wide_nul(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0)).collect()
    }
}

/// A file that may have finished, looked at on a thread of its own: one
/// renamed from its passing name has; one added under its own name once it
/// has settled. Hidden and system files and empty ones never count.
fn check(dir: PathBuf, seen: Seen, report: Arc<dyn Fn(PathBuf, u64) + Send + Sync>, shown: Arc<Mutex<Vec<(PathBuf, Instant)>>>) {
    let _ = std::thread::Builder::new().name("nimbus-download".into()).spawn(move || {
        let (name, settle) = match seen {
            Seen::Renamed(name) => (name, false),
            Seen::Added(name) => (name, true),
        };
        let path = dir.join(&name);
        let size = |p: &Path| std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| (m.len(), m.file_attributes()));
        let mut last = None;
        if settle {
            loop {
                std::thread::sleep(SETTLE);
                let now = size(&path);
                if now.is_none() || now == last {
                    break;
                }
                last = now;
            }
            // Still under way under a passing name beside it (Firefox).
            if PASSING.iter().any(|ext| dir.join(format!("{name}{ext}")).exists()) {
                return;
            }
        }
        // 2 hidden, 4 system.
        let Some((len, attributes)) = size(&path) else { return };
        if len == 0 || attributes & 6 != 0 {
            return;
        }
        {
            let mut shown = shown.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            shown.retain(|(_, at)| now.duration_since(*at) < AGAIN);
            if shown.iter().any(|(p, _)| *p == path) {
                return;
            }
            shown.push((path.clone(), now));
        }
        log::line(format!("downloads: finished {name} ({len} bytes)"));
        report(path, len);
    });
}

/// A size as the card says it: "12,4 MB", "830 KB", "1,2 GB".
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["Bytes", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} Bytes")
    } else if value < 10.0 {
        format!("{:.1} {}", value, UNITS[unit]).replace('.', ",")
    } else {
        format!("{:.0} {}", value, UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_from_a_passing_name_finishes_a_download() {
        assert_eq!(seen(FILE_ACTION_RENAMED_NEW_NAME, Some("a.zip.crdownload"), "a.zip"), Some(Seen::Renamed("a.zip".into())));
        assert_eq!(seen(FILE_ACTION_RENAMED_NEW_NAME, Some("a.zip.part"), "a.zip"), Some(Seen::Renamed("a.zip".into())));
        // Chrome first names it "Unconfirmed 12345.crdownload", then "a.zip.crdownload".
        assert_eq!(seen(FILE_ACTION_RENAMED_NEW_NAME, Some("Unconfirmed 12345.crdownload"), "a.zip.crdownload"), None);
        // The user renaming a file there is no download, nor Word saving one.
        assert_eq!(seen(FILE_ACTION_RENAMED_NEW_NAME, Some("a.zip"), "b.zip"), None);
        assert_eq!(seen(FILE_ACTION_RENAMED_NEW_NAME, Some("~WRD0001.tmp"), "Bericht.docx"), None);
    }

    #[test]
    fn a_file_added_under_its_own_name_is_looked_at() {
        assert_eq!(seen(FILE_ACTION_ADDED, None, "Rechnung.pdf"), Some(Seen::Added("Rechnung.pdf".into())));
        assert_eq!(seen(FILE_ACTION_ADDED, None, "a.zip.crdownload"), None);
        assert_eq!(seen(FILE_ACTION_ADDED, None, "~$Bericht.docx"), None);
        assert_eq!(seen(FILE_ACTION_ADDED, None, "desktop.ini"), None);
    }

    #[test]
    fn sizes_read_as_the_card_says_them() {
        assert_eq!(size_text(512), "512 Bytes");
        assert_eq!(size_text(830 * 1024), "830 KB");
        assert_eq!(size_text(12_400_000), "12 MB");
        assert_eq!(size_text(5_000_000), "4,8 MB");
        assert_eq!(size_text(1_300_000_000), "1,2 GB");
    }
}
