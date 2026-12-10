// The apps the search bar finds: Windows' own list of them, the folder
// shell:AppsFolder (classic programs and Store apps, as the Start menu has
// them), their icons and starting one. Read on a thread of its own each
// time the bar comes up (a few hundred entries, well under a second); the
// UI thread keeps the last list.

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIGDN,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, SIIGBF_ICONONLY,
};
use windows::core::{HSTRING, Interface};

use crate::finder::{Entry, Group};

/// COM for the calling thread (the list's and the icons' threads).
pub fn com() {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

/// Every app in shell:AppsFolder, without the uninstallers some programs
/// put beside themselves in the Start menu.
pub fn list() -> windows::core::Result<Vec<Entry>> {
    let mut apps = Vec::new();
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from("shell:AppsFolder"), None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut item = [None];
            let mut fetched = 0;
            if items.Next(&mut item, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = item[0].take() else { break };
            let (Some(name), Some(target)) = (text(&item, SIGDN_NORMALDISPLAY), text(&item, SIGDN_PARENTRELATIVEPARSING)) else {
                continue;
            };
            let lower = name.to_lowercase();
            if lower.contains("uninstall") || lower.contains("deinstall") {
                continue;
            }
            apps.push(Entry { name, target, group: Group::Apps, detail: String::new() });
        }
    }
    Ok(apps)
}

fn text(item: &IShellItem, kind: SIGDN) -> Option<String> {
    unsafe {
        let p = item.GetDisplayName(kind).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// The icon of what `path` names (an app as "shell:AppsFolder\\<target>",
/// a file, a folder), `px` square, as premultiplied RGBA rows top down.
pub fn icon(path: &str, px: i32) -> Option<Vec<u8>> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let factory: IShellItemImageFactory = item.cast().ok()?;
        let bitmap = factory.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY).ok()?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: px,
                biHeight: -px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (px * px * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(dc, bitmap, 0, px as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        if rows != px {
            return None;
        }
        // BGRA to RGBA.
        for p in pixels.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        Some(pixels)
    }
}

/// Opens `path` as the shell does: an app as the Start menu would start it
/// ("shell:AppsFolder\\<target>"), a settings page ("ms-settings:display"),
/// a file with its app. Returns at once; a failure is logged.
pub fn open(path: &str) {
    shell(path, None);
}

/// Opens the folder `path` is in, with `path` picked (Ctrl+Enter on a file).
pub fn show_in_folder(path: &str) {
    shell("explorer.exe", Some(format!("/select,\"{path}\"")));
}

/// Runs the shell on a thread of its own. The shell may ask first (the
/// security warning before a downloaded program) and waits for the answer;
/// on Nimbus' own thread the island stood still meanwhile, over the warning
/// and taking its clicks (the owner, 2026-12-07: the screen locked up).
fn shell(file: &str, args: Option<String>) {
    let (file, args) = (file.to_string(), args);
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, path) = (wide("open"), wide(&file));
        let args = args.as_deref().map(wide);
        // The shell wants an apartment of its own (ShellExecute's docs).
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let done = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                path.as_ptr(),
                args.as_ref().map_or(std::ptr::null(), |a| a.as_ptr()),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if done as isize <= 32 {
            crate::log::line(format!("could not open {file} ({})", done as isize));
        }
    });
}

/// The text on the clipboard, None without one.
pub fn paste() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let memory = GetClipboardData(CF_UNICODETEXT as u32);
        let mut text = None;
        if !memory.is_null() {
            let from = GlobalLock(memory) as *const u16;
            if !from.is_null() {
                let mut len = 0;
                while *from.add(len) != 0 {
                    len += 1;
                }
                text = Some(String::from_utf16_lossy(std::slice::from_raw_parts(from, len)));
                GlobalUnlock(memory);
            }
        }
        CloseClipboard();
        text
    }
}

/// Puts `text` on the clipboard (the calculator's result).
pub fn copy(text: &str) -> bool {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        let mut done = false;
        if !memory.is_null() {
            let to = GlobalLock(memory) as *mut u16;
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), to, wide.len());
                GlobalUnlock(memory);
                done = !SetClipboardData(CF_UNICODETEXT as u32, memory as _).is_null();
            }
            if !done {
                GlobalFree(memory);
            }
        }
        CloseClipboard();
        done
    }
}
