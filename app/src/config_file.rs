// Taken from coucou-windows (MIT, © 2026 Louis Raillé): src-tauri/src/config_file.rs, JSON edits only, the messages in German.

// The one careful way Nimbus changes a file that belongs to somebody else: an
// agent's hook config (Claude Code's settings.json, Codex's and Antigravity's
// hooks.json).
//
// The rules (CLAUDE.md) are applied here once, for everyone:
//   * read strictly: a file we cannot read or parse is an error, never "empty";
//   * the change is computed from the exact bytes the user was shown, identified
//     by a fingerprint, and refused if the file moved since;
//   * an edit refuses values of an unexpected type instead of replacing them;
//   * a dated backup of the current bytes is taken first and must succeed;
//   * the new contents are written beside the target and renamed over it,
//     through a symlink to the file it points at.
//
// Nothing here decides *what* to change: callers hand in an `Edit` per file.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// What an edit wants a file to become.
pub struct Change {
    /// The current contents as the diff shows them.
    pub before: String,
    /// The new contents.
    pub after: String,
}

/// Computes the change for one file from its current bytes (`None`: no file).
pub type Edit<'a> = Box<dyn Fn(Option<&[u8]>) -> Result<Change, String> + 'a>;

/// One file and what to do with it.
pub struct FileEdit<'a> {
    pub path: PathBuf,
    pub edit: Edit<'a>,
}

/// What the user looks at before anything is written.
#[derive(Debug)]
pub struct Plan {
    pub diff: String,
    /// Where the file will be copied first; empty when there is none yet.
    pub backup: String,
    /// The file that changes.
    pub path: String,
    /// Identifies the exact bytes the diff was computed from; handed back to
    /// `apply` so only what the user actually looked at is ever written.
    pub fingerprint: String,
}

/// The bytes of `path`, `None` when there is no such file. Anything else (a
/// lock, a permission problem, a directory in its place) is an error: not
/// knowing what is in a file is not the same as it being empty.
pub fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("{} lässt sich nicht lesen: {err}", path.display())),
    }
}

/// A JSON config as an object. A missing, empty or whitespace-only file is an
/// empty object; a UTF-8 BOM (PowerShell 5, Notepad) is stripped. Anything
/// else that is not a JSON object is refused.
pub fn parse_json(bytes: Option<&[u8]>, label: &str) -> Result<Value, String> {
    let Some(bytes) = bytes else { return Ok(json!({})) };
    let text = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if text.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    match serde_json::from_slice::<Value>(text) {
        Ok(v) if v.is_object() => Ok(v),
        Ok(_) => Err(format!("{label} ist kein JSON-Objekt. Nimbus hat nichts geändert.")),
        Err(err) => Err(format!("{label} ist kein gültiges JSON ({err}). Nimbus hat nichts geändert.")),
    }
}

pub fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// An `Edit` for a JSON file: `change` gets the parsed object and returns the
/// new one. The diff compares both pretty-printed.
pub fn json_edit<'a>(label: String, change: impl Fn(&Value) -> Result<Value, String> + 'a) -> Edit<'a> {
    Box::new(move |bytes| {
        let current = parse_json(bytes, &label)?;
        let mut after = pretty(&change(&current)?);
        after.push('\n');
        // A file that is not there yet shows as all additions.
        let before = if bytes.is_some() { pretty(&current) } else { String::new() };
        Ok(Change { before, after })
    })
}

/// Identifies the exact bytes a preview was computed from. FNV-1a is plenty:
/// the question is only "is this still the file I showed the user?".
pub fn fingerprint(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    format!("{hash:016x}")
}

/// A missing file and an empty one are told apart: creating a file someone
/// else just created must be refused too.
fn fingerprint_of(bytes: Option<&[u8]>) -> String {
    match bytes {
        Some(b) => fingerprint(b),
        None => "none".into(),
    }
}

/// The diff, backup and fingerprint for an edit. Nothing is written.
pub fn preview(file: &FileEdit) -> Result<Plan, String> {
    let current = read(&file.path)?;
    let change = (file.edit)(current.as_deref())?;
    Ok(Plan {
        diff: unified_diff(&change.before, change.after.trim_end_matches('\n')),
        backup: if current.is_some() { backup_name(&file.path, &stamp(), 0).display().to_string() } else { String::new() },
        path: file.path.display().to_string(),
        fingerprint: fingerprint_of(current.as_deref()),
    })
}

/// Applies the edit the user confirmed. Returns the backup taken, if any.
///
/// A file that changed since the preview (another tool, the user's own
/// editor) stops everything: the only thing worse than not installing is
/// silently reverting somebody else's edit.
pub fn apply(file: &FileEdit, expected: &str) -> Result<Option<PathBuf>, String> {
    let current = read(&file.path)?;
    if fingerprint_of(current.as_deref()) != expected {
        return Err(format!(
            "{} hat sich seit der Vorschau geändert. Nichts geschrieben: bitte die neue Vorschau ansehen.",
            file.path.display()
        ));
    }
    let change = (file.edit)(current.as_deref())?;
    let backup = match &current {
        Some(bytes) => Some(back_up(&file.path, bytes).map_err(|e| {
            format!("Die Sicherung von {} ging schief, nichts geschrieben: {e}", file.path.display())
        })?),
        None => None,
    };
    replace(&file.path, change.after.as_bytes())
        .map_err(|e| format!("{} ließ sich nicht schreiben: {e}", file.path.display()))?;
    Ok(backup)
}

/// Down to the second: installing then removing in the same minute must not
/// quietly overwrite the first backup.
fn stamp() -> String {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// `settings.json.bak-20260102-030405`, then `-1`, `-2`… while that is taken.
fn backup_name(path: &Path, stamp: &str, n: u32) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match n {
        0 => path.with_file_name(format!("{name}.bak-{stamp}")),
        n => path.with_file_name(format!("{name}.bak-{stamp}-{n}")),
    }
}

/// Copies `bytes` (the very bytes the change was computed from) beside
/// `path`. A backup that already exists is never written over, and one that
/// could not be written whole is removed rather than left looking faithful.
fn back_up(path: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let stamp = stamp();
    for n in 0..100 {
        let copy = backup_name(path, &stamp, n);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&copy) {
            Ok(mut file) => {
                let written = write_whole(&mut file, bytes);
                drop(file);
                if let Err(err) = written {
                    let _ = std::fs::remove_file(&copy);
                    return Err(err);
                }
                return Ok(copy);
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(ErrorKind::AlreadyExists, "too many backups this second"))
}

fn write_whole(file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    file.write_all(bytes)?;
    file.sync_all()
}

/// The file a symlinked config points at, else `path` itself.
fn resolve_link(path: &Path) -> PathBuf {
    let is_link = std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(false);
    if is_link { std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()) } else { path.to_path_buf() }
}

/// Replaces `path` with `bytes`: written beside it and renamed over it, so a
/// crash or a full disk leaves the original intact rather than half a file.
fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // A dotfiles setup often makes a config a symlink: write to the file it
    // points at, so the link survives the rename.
    let resolved = resolve_link(path);
    let path = resolved.as_path();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = path.with_file_name(format!("{name}.nimbus-{}", std::process::id()));
    let result = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)
        .and_then(|mut f| write_whole(&mut f, bytes))
        .and_then(|()| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Config files are short, so a plain O(n·m) LCS is the simplest honest diff.
/// Three lines of context stay around each change.
pub fn unified_diff(before: &str, after: &str) -> String {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let mut out: Vec<String> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(format!("  {}", a[i]));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push(format!("- {}", a[i]));
            i += 1;
        } else {
            out.push(format!("+ {}", b[j]));
            j += 1;
        }
    }
    out.extend(a[i..].iter().map(|l| format!("- {l}")));
    out.extend(b[j..].iter().map(|l| format!("+ {l}")));

    let changed: Vec<usize> =
        out.iter().enumerate().filter(|(_, l)| l.starts_with('+') || l.starts_with('-')).map(|(i, _)| i).collect();
    if changed.is_empty() {
        return "Keine Änderung.".into();
    }
    let mut keep = vec![false; out.len()];
    for idx in changed {
        for k in idx.saturating_sub(3)..(idx + 4).min(out.len()) {
            keep[k] = true;
        }
    }
    let mut result = String::new();
    let mut gap = false;
    for (idx, line) in out.iter().enumerate() {
        if keep[idx] {
            result.push_str(line);
            result.push('\n');
            gap = false;
        } else if !gap {
            result.push_str("  …\n");
            gap = true;
        }
    }
    result
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A fresh directory of our own.
    pub fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nimbus-cfg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn add_key(path: PathBuf) -> FileEdit<'static> {
        FileEdit {
            path,
            edit: json_edit("test.json".into(), |v| {
                let mut v = v.clone();
                v["added"] = json!(true);
                Ok(v)
            }),
        }
    }

    #[test]
    fn a_change_is_written_after_a_backup_of_the_old_bytes() {
        let dir = scratch("write");
        let file = dir.join("test.json");
        std::fs::write(&file, "{\n  \"theirs\": 1\n}").unwrap();
        let edit = add_key(file.clone());
        let plan = preview(&edit).unwrap();
        assert!(plan.diff.contains("+   \"added\": true"), "{}", plan.diff);
        let backup = apply(&edit, &plan.fingerprint).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "{\n  \"theirs\": 1\n}");
        let now: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(now, json!({ "theirs": 1, "added": true }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_changed_since_the_preview_is_left_alone() {
        let dir = scratch("moved");
        let file = dir.join("test.json");
        std::fs::write(&file, "{}").unwrap();
        let edit = add_key(file.clone());
        let plan = preview(&edit).unwrap();
        std::fs::write(&file, "{\"someone\": \"else\"}").unwrap();
        assert!(apply(&edit, &plan.fingerprint).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"someone\": \"else\"}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_json_is_refused_and_untouched() {
        let dir = scratch("broken");
        let file = dir.join("test.json");
        std::fs::write(&file, "{ not json").unwrap();
        assert!(preview(&add_key(file.clone())).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_file_needs_no_backup() {
        let dir = scratch("new");
        let edit = add_key(dir.join("sub").join("test.json"));
        let plan = preview(&edit).unwrap();
        assert_eq!(plan.backup, "");
        assert_eq!(apply(&edit, &plan.fingerprint).unwrap(), None);
        assert!(dir.join("sub").join("test.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
