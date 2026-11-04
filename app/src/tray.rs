// The tray icon: the orb with its ring (icon 1 of the board "Nimbus ·
// Identität"), a menu with "Einstellungen" and "Nimbus beenden", and a
// double-click that opens the settings. It lives on a thread of its own with a
// hidden window and its own message loop: winit owns the island's.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, HICON, HWND_MESSAGE, ICONINFO, MF_SEPARATOR, MF_STRING, MSG,
    RegisterClassW, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP,
    WM_LBUTTONDBLCLK, WM_RBUTTONUP, WNDCLASSW,
};

use crate::log;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Settings,
    Quit,
}

/// The tray's message to its hidden window.
const TRAY_MESSAGE: u32 = WM_APP + 1;
const ITEM_SETTINGS: usize = 1;
const ITEM_QUIT: usize = 2;

static SINK: OnceLock<Box<dyn Fn(Action) + Send + Sync>> = OnceLock::new();
/// The hidden window the icon belongs to, for taking it out again.
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The icon's pixels, BGRA and 16 px square: a white dot and a ring around it,
/// three quarters opaque, both softened at their edges.
pub fn icon_pixels() -> Vec<u8> {
    const SIZE: usize = 16;
    let mut pixels = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (dx, dy) = (x as f32 + 0.5 - 8.0, y as f32 + 0.5 - 8.0);
            let d = (dx * dx + dy * dy).sqrt();
            let dot = (3.0 - d + 0.5).clamp(0.0, 1.0);
            let ring = (0.65 - (d - 6.2).abs() + 0.5).clamp(0.0, 1.0) * 0.75;
            let alpha = (dot.max(ring) * 255.0).round() as u8;
            let i = (y * SIZE + x) * 4;
            pixels[i..i + 4].copy_from_slice(&[255, 255, 255, alpha]);
        }
    }
    pixels
}

fn icon() -> HICON {
    let pixels = icon_pixels();
    unsafe {
        let color = CreateBitmap(16, 16, 1, 32, pixels.as_ptr().cast());
        let mask = CreateBitmap(16, 16, 1, 1, std::ptr::null());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == TRAY_MESSAGE {
        let event = (lparam & 0xFFFF) as u32;
        let action = match event {
            WM_LBUTTONDBLCLK => Some(Action::Settings),
            WM_RBUTTONUP => unsafe { menu(hwnd) },
            _ => None,
        };
        if let (Some(action), Some(sink)) = (action, SINK.get()) {
            sink(action);
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The tray's menu at the pointer. The hidden window comes forward first, or
/// the menu would not close on a click elsewhere.
unsafe fn menu(hwnd: HWND) -> Option<Action> {
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, ITEM_SETTINGS, wide("Einstellungen").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, ITEM_QUIT, wide("Nimbus beenden").as_ptr());
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, std::ptr::null());
        DestroyMenu(menu);
        match picked as usize {
            ITEM_SETTINGS => Some(Action::Settings),
            ITEM_QUIT => Some(Action::Quit),
            _ => None,
        }
    }
}

/// Puts the icon in the tray, on a thread of its own. `sink` hears the menu's
/// picks and the double-click, on that thread.
pub fn start(sink: impl Fn(Action) + Send + Sync + 'static) {
    if SINK.set(Box::new(sink)).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new().name("nimbus-tray".into()).spawn(|| unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide("NimbusTray");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(window_proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            log::line("tray: no window");
            return;
        }
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = 1;
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = TRAY_MESSAGE;
        data.hIcon = icon();
        for (slot, unit) in data.szTip.iter_mut().zip(wide("Nimbus")) {
            *slot = unit;
        }
        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            log::line("tray: the icon could not be added");
            return;
        }
        WINDOW.store(hwnd as isize, Ordering::Relaxed);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    if let Err(err) = spawned {
        log::line(format!("tray: no thread: {err}"));
    }
}

/// Takes the icon out of the tray. Called before Nimbus quits: an icon left
/// behind would stay until the pointer passes over it.
pub fn remove() {
    let hwnd = WINDOW.swap(0, Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    unsafe {
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd as HWND;
        data.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_a_dot_in_a_ring_and_clear_between() {
        let px = icon_pixels();
        let alpha = |x: usize, y: usize| px[(y * 16 + x) * 4 + 3];
        assert_eq!(alpha(8, 8), 255, "the dot");
        assert!(alpha(8, 1) > 150, "the ring, three quarters opaque");
        assert_eq!(alpha(8, 12), 0, "clear between dot and ring");
        assert_eq!(alpha(0, 0), 0, "clear in the corner");
    }
}
