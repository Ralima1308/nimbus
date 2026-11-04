// Taken from coucou-windows (MIT, © 2026 Louis Raillé): src-tauri/src/note.rs, with its own folder and the write beside the file done here (Coucou's config_file::replace).

// The island's note: one free text, typed in quickly and deleted later, kept in
// %APPDATA%\Nimbus\note.txt. On this machine only, on purpose: notes from the
// work laptop must not travel anywhere else.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::log;

fn path() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("Nimbus").join("note.txt")
}

/// The note, empty when there is none yet. A file that is there but cannot be
/// read (or is not text) is an error, so the island never writes over it.
fn read_from(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        read => read,
    }
}

/// Written beside the file and renamed over it: a crash leaves the last version whole.
/// The settings are written the same way.
pub fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = path.with_file_name(format!("{name}.nimbus-{}", std::process::id()));
    let result = std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// The note, or None when note.txt is there and cannot be read: the island
/// then shows nothing and never saves.
pub fn read() -> Option<String> {
    read_from(&path())
        .map_err(|err| log::line(format!("could not read the note: {err}")))
        .ok()
}

pub fn write(text: &str) {
    if let Err(err) = replace(&path(), text.as_bytes()) {
        log::line(format!("could not save the note: {err}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nimbus-note-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        names.sort();
        names
    }

    #[test]
    fn no_note_yet_reads_empty_and_creates_nothing() {
        let dir = scratch("missing");
        assert_eq!(read_from(&dir.join("note.txt")).unwrap(), "");
        assert!(names(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_note_reads_back_as_written_and_the_next_one_replaces_it() {
        let dir = scratch("round-trip");
        let file = dir.join("note.txt");
        let text = "Zeile eins\r\n- zwei ✓\n";
        replace(&file, text.as_bytes()).unwrap();
        assert_eq!(read_from(&file).unwrap(), text);
        replace(&file, b"").unwrap();
        assert_eq!(read_from(&file).unwrap(), "");
        // No temporary file left beside it.
        assert_eq!(names(&dir), ["note.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_note_that_is_not_text_is_an_error_and_stays_as_it_is() {
        let dir = scratch("not-text");
        let file = dir.join("note.txt");
        std::fs::write(&file, [0x66, 0xFC, 0x72]).unwrap();
        assert!(read_from(&file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), [0x66, 0xFC, 0x72]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
