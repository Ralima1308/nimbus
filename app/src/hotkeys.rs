// Global shortcuts. RegisterHotKey without a window posts WM_HOTKEY to the
// calling thread's queue, so the shortcuts get a thread of their own with its
// own message loop: winit owns the island's. A shortcut another app holds
// (Coucou, while it runs) is not registered; the log says so and the island's
// buttons still work.

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

use crate::log;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    /// Ctrl+Alt+K: the note opens, or closes again (Coucou's).
    Note,
    /// Ctrl+Alt+F: do not disturb on without an end, or off (Coucou's).
    DoNotDisturb,
}

/// Each shortcut: its id for RegisterHotKey, its key, and its name for the log.
const KEYS: [(i32, u32, Key, &str); 2] =
    [(1, b'F' as u32, Key::DoNotDisturb, "Ctrl+Alt+F"), (2, b'K' as u32, Key::Note, "Ctrl+Alt+K")];

/// Registers the shortcuts on a thread of their own. `sink` hears each press, on that thread.
pub fn start(sink: impl Fn(Key) + Send + 'static) {
    let spawned = std::thread::Builder::new().name("nimbus-hotkeys".into()).spawn(move || {
        let mut any = false;
        for (id, vk, _, name) in KEYS {
            if unsafe { RegisterHotKey(std::ptr::null_mut(), id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, vk) } == 0 {
                log::line(format!("shortcut {name} is taken by another app; the island's button still works"));
            } else {
                any = true;
            }
        }
        if !any {
            return;
        }
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
            if msg.message == WM_HOTKEY {
                if let Some((_, _, key, _)) = KEYS.iter().find(|(id, ..)| *id as usize == msg.wParam) {
                    sink(*key);
                }
            }
        }
    });
    if let Err(err) = spawned {
        log::line(format!("shortcuts: no thread: {err}"));
    }
}
