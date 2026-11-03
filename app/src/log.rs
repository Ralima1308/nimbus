// Taken from coucou-windows (MIT, © 2026 Louis Raillé): src-tauri/src/log.rs, with its own folder and the local time read here.

// A small append-only log at %LOCALAPPDATA%\Nimbus\nimbus.log. Nothing leaves
// the machine.

use std::io::Write;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

pub fn line(message: impl AsRef<str>) {
    // Tests leave the user's log alone.
    if cfg!(test) {
        return;
    }
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    let stamp = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let dir = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("Nimbus");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("nimbus.log");
    // Keep it from growing forever: start fresh past ~1 MB.
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{stamp} {}", message.as_ref());
    }
}
