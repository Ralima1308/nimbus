// Global shortcuts. RegisterHotKey without a window posts WM_HOTKEY to the
// calling thread's queue, so the shortcuts get a thread of their own with its
// own message loop: winit owns the island's. New bindings from the settings
// window reach that thread as a thread message, and it says for each one
// whether it got it: a shortcut another app holds (Coucou, while it runs) is
// not registered, and the settings window shows "Belegt".
//
// Esc is held the same way, but only while the island asks for it
// (`hold_escape`: the pointer over the open island, or the note with the
// keyboard). A registered key goes to its thread alone, so the Esc that steps
// the island back never reaches the window in front as well (a terminal would
// cancel Claude's prompt or turn).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, PeekMessageW, PM_NOREMOVE, PostThreadMessageW, WM_APP, WM_HOTKEY};

use crate::log;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// The note opens, or closes again (Coucou's Ctrl+Alt+K).
    Note,
    /// Do not disturb on without an end, or off (Coucou's Ctrl+Alt+F).
    DoNotDisturb,
    /// The search bar comes up, or goes again (Alt+Space).
    Search,
}

impl Key {
    fn id(self) -> i32 {
        match self {
            Key::Note => 2,
            Key::DoNotDisturb => 1,
            Key::Search => 4,
        }
    }
}

/// A key with its modifiers. The key is a Windows virtual-key code: A–Z,
/// 0–9, F1–F24 and Space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: u32,
}

const VK_F1: u32 = 0x70;
const VK_SPACE: u32 = 0x20;
/// Slint's F1, as its key events carry it; F2–F24 follow.
const SLINT_F1: u32 = 0xF704;

fn key_name(vk: u32) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).map(String::from),
        VK_F1..=0x87 => Some(format!("F{}", vk - VK_F1 + 1)),
        VK_SPACE => Some("Space".into()),
        _ => None,
    }
}

fn key_from_name(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    if upper == "SPACE" || upper == " " {
        return Some(VK_SPACE);
    }
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some(VK_F1 + n - 1);
    }
    let mut chars = upper.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c as u32),
        _ => None,
    }
}

impl Combo {
    pub const fn ctrl_alt(key: u8) -> Combo {
        Combo { ctrl: true, alt: true, shift: false, win: false, key: key as u32 }
    }

    pub const ALT_SPACE: Combo = Combo { ctrl: false, alt: true, shift: false, win: false, key: VK_SPACE };

    /// A key event of the settings window: its text and modifiers. None for a
    /// key that cannot be a shortcut, or one without Ctrl, Alt or Win.
    pub fn from_key_event(text: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<Combo> {
        let mut chars = text.chars();
        let c = chars.next()? as u32;
        if chars.next().is_some() || !(ctrl || alt || win) {
            return None;
        }
        let key = match c {
            SLINT_F1..=0xF71B => VK_F1 + c - SLINT_F1,
            _ => key_from_name(&char::from_u32(c)?.to_string())?,
        };
        Some(Combo { ctrl, alt, shift, win, key })
    }

    fn parts(&self, ctrl: &'static str) -> Vec<String> {
        let mut parts: Vec<String> = Vec::new();
        for (on, name) in [(self.ctrl, ctrl), (self.alt, "Alt"), (self.shift, "Shift"), (self.win, "Win")] {
            if on {
                parts.push(name.into());
            }
        }
        parts.push(key_name(self.key).unwrap_or_default());
        parts
    }

    /// As the settings window shows it: "Strg + Alt + K", "Alt + Leertaste".
    pub fn label(&self) -> String {
        let mut parts = self.parts("Strg");
        if self.key == VK_SPACE {
            parts.pop();
            parts.push("Leertaste".into());
        }
        parts.join(" + ")
    }

    /// As settings.json keeps it: "Ctrl+Alt+K".
    pub fn to_text(&self) -> String {
        self.parts("Ctrl").join("+")
    }

    pub fn parse(text: &str) -> Option<Combo> {
        let mut combo = Combo { ctrl: false, alt: false, shift: false, win: false, key: 0 };
        for part in text.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" => combo.ctrl = true,
                "alt" => combo.alt = true,
                "shift" => combo.shift = true,
                "win" => combo.win = true,
                _ if combo.key == 0 => combo.key = key_from_name(part)?,
                _ => return None,
            }
        }
        (combo.key != 0 && (combo.ctrl || combo.alt || combo.win)).then_some(combo)
    }

    fn modifiers(&self) -> u32 {
        let mut m = MOD_NOREPEAT;
        for (on, flag) in [(self.ctrl, MOD_CONTROL), (self.alt, MOD_ALT), (self.shift, MOD_SHIFT), (self.win, MOD_WIN)] {
            if on {
                m |= flag;
            }
        }
        m
    }
}

pub enum Event {
    Pressed(Key),
    /// A binding was registered (true) or another app holds it (false).
    Registered(Key, bool),
    /// Esc, while the island holds it.
    Escape,
    /// Whether the island holds Esc now: false once let go, or when another
    /// app holds it.
    EscapeHeld(bool),
}

/// The bindings the thread is to register next; None leaves that key free
/// (while the settings window records a new one).
static PENDING: Mutex<Vec<(Key, Option<Combo>)>> = Mutex::new(Vec::new());
static THREAD: AtomicU32 = AtomicU32::new(0);
const APPLY: u32 = WM_APP + 2;
/// Esc held (wParam 1) or let go (0).
const ESCAPE: u32 = WM_APP + 3;
/// Esc's id, next to the shortcuts' 1 and 2.
const ESCAPE_ID: i32 = 3;


/// Registers the bindings on a thread of their own. `sink` hears each press
/// and how each registration went, on that thread.
pub fn start(bindings: Vec<(Key, Option<Combo>)>, sink: impl Fn(Event) + Send + 'static) {
    *PENDING.lock().unwrap() = bindings;
    let spawned = std::thread::Builder::new().name("nimbus-hotkeys".into()).spawn(move || {
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // The thread's queue exists once it has peeked at it.
        unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
        THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
        let mut bound: Vec<(Key, Combo)> = Vec::new();
        apply(&mut bound, &sink);
        let mut escape = false;
        let mut escape_logged = false;
        while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
            match msg.message {
                WM_HOTKEY if msg.wParam == ESCAPE_ID as usize => sink(Event::Escape),
                WM_HOTKEY => {
                    if let Some((key, _)) = bound.iter().find(|(k, _)| k.id() as usize == msg.wParam) {
                        sink(Event::Pressed(*key));
                    }
                }
                APPLY => apply(&mut bound, &sink),
                ESCAPE if (msg.wParam != 0) != escape => {
                    if escape {
                        unsafe { UnregisterHotKey(std::ptr::null_mut(), ESCAPE_ID) };
                        escape = false;
                    } else {
                        escape = unsafe { RegisterHotKey(std::ptr::null_mut(), ESCAPE_ID, MOD_NOREPEAT, VK_ESCAPE as u32) } != 0;
                        if !escape && !escape_logged {
                            log::line("Esc is taken by another app; over the island it steps back only in the note");
                            escape_logged = true;
                        }
                    }
                    sink(Event::EscapeHeld(escape));
                }
                _ => {}
            }
        }
    });
    if let Err(err) = spawned {
        log::line(format!("shortcuts: no thread: {err}"));
    }
}

/// New bindings, from the settings window.
pub fn set(bindings: Vec<(Key, Option<Combo>)>) {
    *PENDING.lock().unwrap() = bindings;
    post(APPLY, 0);
}

/// Holds Esc for the island, or lets it go again. The thread answers with
/// `Event::EscapeHeld` when that changed something.
pub fn hold_escape(on: bool) {
    post(ESCAPE, on as usize);
}

fn post(message: u32, w: usize) {
    let thread = THREAD.load(Ordering::Relaxed);
    if thread != 0 {
        unsafe { PostThreadMessageW(thread, message, w, 0) };
    }
}

fn apply(bound: &mut Vec<(Key, Combo)>, sink: &impl Fn(Event)) {
    let wanted = std::mem::take(&mut *PENDING.lock().unwrap());
    for (key, _) in bound.drain(..) {
        unsafe { UnregisterHotKey(std::ptr::null_mut(), key.id()) };
    }
    for (key, combo) in wanted {
        let Some(combo) = combo else { continue };
        let ok = unsafe { RegisterHotKey(std::ptr::null_mut(), key.id(), combo.modifiers(), combo.key) } != 0;
        if ok {
            bound.push((key, combo));
        } else {
            log::line(format!("shortcut {} is taken by another app; the island's button still works", combo.to_text()));
        }
        sink(Event::Registered(key, ok));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_combo_reads_back_as_written() {
        for text in ["Ctrl+Alt+K", "Ctrl+Shift+Win+F12", "Alt+7"] {
            assert_eq!(Combo::parse(text).unwrap().to_text(), text);
        }
        assert_eq!(Combo::ctrl_alt(b'F').label(), "Strg + Alt + F");
        assert_eq!(Combo::parse("Alt+Space"), Some(Combo::ALT_SPACE));
        assert_eq!(Combo::ALT_SPACE.to_text(), "Alt+Space");
        assert_eq!(Combo::ALT_SPACE.label(), "Alt + Leertaste");
        assert_eq!(Combo::from_key_event(" ", false, true, false, false), Some(Combo::ALT_SPACE));
    }

    #[test]
    fn a_combo_needs_ctrl_alt_or_win_and_one_key() {
        assert_eq!(Combo::parse("Shift+K"), None);
        assert_eq!(Combo::parse("K"), None);
        assert_eq!(Combo::parse("Ctrl+Alt"), None);
        assert_eq!(Combo::parse("Ctrl+K+L"), None);
        assert_eq!(Combo::parse("Ctrl+Enter"), None);
    }

    #[test]
    fn a_key_event_becomes_a_combo() {
        assert_eq!(Combo::from_key_event("k", true, true, false, false), Some(Combo::ctrl_alt(b'K')));
        let f5 = char::from_u32(SLINT_F1 + 4).unwrap().to_string();
        assert_eq!(Combo::from_key_event(&f5, true, false, false, false).unwrap().to_text(), "Ctrl+F5");
        assert_eq!(Combo::from_key_event("k", false, false, true, false), None, "Shift alone is typing");
        assert_eq!(Combo::from_key_event("", true, true, false, false), None, "a modifier alone");
    }
}
