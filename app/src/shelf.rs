// The shelf: files dragged onto the island are parked there, by their path
// only (nothing is copied), until they are dragged out again (the owner,
// 2026-12-08).
//
// Dropping in comes through winit's own drop target on the island: real
// files and folders only, as Explorer gives them (a Teams contact or an
// Outlook attachment is no file). Dragging out hands the file to the shell's
// drag loop, which shows its picture under the pointer.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE};
use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop};
use windows::core::HSTRING;

/// As many as the island's row shows, each at least as wide as its icon.
pub const MAX: usize = 12;

/// The parked files, the first parked first.
#[derive(Debug, Default)]
pub struct Shelf {
    items: Vec<PathBuf>,
}

impl Shelf {
    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    /// Parks `path` at the end. Once only; when the shelf is full the oldest
    /// makes room. False when it was there already.
    pub fn park(&mut self, path: PathBuf) -> bool {
        if self.items.contains(&path) {
            return false;
        }
        if self.items.len() == MAX {
            self.items.remove(0);
        }
        self.items.push(path);
        true
    }

    /// Takes `path` off the shelf; false when it was not on it.
    pub fn take(&mut self, path: &Path) -> bool {
        let before = self.items.len();
        self.items.retain(|p| p != path);
        self.items.len() != before
    }

    /// Lets go of the files `exists` no longer finds (moved, deleted).
    /// True when one went.
    pub fn forget_gone(&mut self, exists: impl Fn(&Path) -> bool) -> bool {
        let before = self.items.len();
        self.items.retain(|p| exists(p));
        self.items.len() != before
    }
}

/// The name a parked file shows: its file name, a drive as it is ("D:\").
pub fn name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string())
}

/// Drags the file at `path` from the island until the button goes up.
/// Blocks meanwhile (the shell's drag loop runs on this thread, and nothing
/// else of Nimbus does): true when it was dropped somewhere.
///
/// It goes as a file dragged in Explorer goes (the owner, 2026-12-10): moved
/// onto the same drive, copied onto another; the drop's target decides, as
/// Explorer's does. Explorer moves it itself and then tells of no effect, so
/// a file no longer there was dropped too. Nimbus never deletes a file: a
/// target that only says "moved" leaves the original where it lies.
pub fn drag_out(hwnd: isize, path: &Path) -> Result<bool, String> {
    let effect = unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).map_err(|e| e.to_string())?;
        let data: IDataObject = item.BindToHandler(None, &BHID_DataObject).map_err(|e| e.to_string())?;
        SHDoDragDrop(Some(HWND(hwnd as *mut _)), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE)
            .map_err(|e| e.to_string())?
    };
    Ok(effect != DROPEFFECT_NONE || !path.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn a_file_is_parked_once_in_the_order_it_came() {
        let mut shelf = Shelf::default();
        assert!(shelf.park(p(r"C:\a.pdf")));
        assert!(shelf.park(p(r"C:\b.png")));
        assert!(!shelf.park(p(r"C:\a.pdf")), "already there");
        assert_eq!(shelf.items(), [p(r"C:\a.pdf"), p(r"C:\b.png")]);
    }

    #[test]
    fn a_full_shelf_lets_the_oldest_go() {
        let mut shelf = Shelf::default();
        for i in 0..MAX {
            shelf.park(p(&format!(r"C:\{i}.txt")));
        }
        shelf.park(p(r"C:\new.txt"));
        assert_eq!(shelf.items().len(), MAX);
        assert_eq!(shelf.items()[0], p(r"C:\1.txt"));
        assert_eq!(shelf.items()[MAX - 1], p(r"C:\new.txt"));
    }

    #[test]
    fn a_file_taken_or_gone_leaves_the_shelf() {
        let mut shelf = Shelf::default();
        shelf.park(p(r"C:\a.pdf"));
        shelf.park(p(r"C:\b.png"));
        shelf.park(p(r"C:\c.zip"));
        assert!(shelf.take(&p(r"C:\b.png")));
        assert!(!shelf.take(&p(r"C:\b.png")));
        assert!(shelf.forget_gone(|f| f != p(r"C:\a.pdf")));
        assert!(!shelf.forget_gone(|_| true));
        assert_eq!(shelf.items(), [p(r"C:\c.zip")]);
    }

    #[test]
    fn a_parked_file_shows_its_name() {
        assert_eq!(name(&p(r"C:\Users\x\Downloads\Rechnung.pdf")), "Rechnung.pdf");
        assert_eq!(name(&p(r"C:\Users\x\Projekte")), "Projekte");
        assert_eq!(name(&p(r"D:\")), r"D:\");
    }
}
