// Nimbus's settings (board "Nimbus · Einstellungen"): %APPDATA%\Nimbus\settings.json,
// and "Mit Windows starten", which is kept where Windows reads it: the Run key
// of the current user. Reading it back from there means the switch can never
// say something the registry does not.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

use crate::hotkeys::Combo;
use crate::{log, note};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Nimbus";

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The clock counts 24 hours (19:30), or 12 with AM/PM.
    pub clock24: bool,
    /// The shortcuts for the note, for do not disturb and for the search bar.
    pub note_key: Combo,
    pub dnd_key: Combo,
    pub search_key: Combo,
    /// Windows notifications come up on the island ("Benachrichtigungen zeigen").
    pub notifications: bool,
    /// The apps whose notifications come up, by AppUserModelId, with the name
    /// Windows gives them (for the list while Windows does not report them).
    pub notification_apps: BTreeMap<String, String>,
    /// A dot for the microphone and the camera in use ("Mikrofon und Kamera
    /// anzeigen"), the power line ("Akku anzeigen"), and a finished
    /// download's card ("Downloads anzeigen"). All on at first.
    pub show_capture: bool,
    pub show_power: bool,
    pub show_downloads: bool,
    /// The published calendar's link (calendar.rs), empty without one. It
    /// lets anyone who has it read the calendar: kept here and nowhere else.
    pub calendar: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            clock24: true,
            note_key: Combo::ctrl_alt(b'K'),
            dnd_key: Combo::ctrl_alt(b'F'),
            search_key: Combo::ALT_SPACE,
            notifications: false,
            notification_apps: BTreeMap::new(),
            show_capture: true,
            show_power: true,
            show_downloads: true,
            calendar: String::new(),
        }
    }
}

fn path() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("Nimbus").join("settings.json")
}

/// The settings in a settings.json's text. Anything missing or unreadable
/// keeps its default.
/// Whether settings.json is there. The first start writes it, so the
/// introduction comes once, also when the log has started afresh since.
pub fn exists() -> bool {
    path().exists()
}

pub fn parse(text: &str) -> Settings {
    let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let defaults = Settings::default();
    let combo = |key: &str| value.get("shortcuts").and_then(|s| s.get(key)).and_then(Value::as_str).and_then(Combo::parse);
    Settings {
        clock24: value.get("clock24").and_then(Value::as_bool).unwrap_or(defaults.clock24),
        note_key: combo("note").unwrap_or(defaults.note_key),
        dnd_key: combo("doNotDisturb").unwrap_or(defaults.dnd_key),
        search_key: combo("search").unwrap_or(defaults.search_key),
        notifications: value.get("notifications").and_then(Value::as_bool).unwrap_or(defaults.notifications),
        notification_apps: value
            .get("notificationApps")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(id, name)| Some((id.clone(), name.as_str()?.to_string())))
            .collect(),
        show_capture: value.get("showCapture").and_then(Value::as_bool).unwrap_or(defaults.show_capture),
        show_power: value.get("showPower").and_then(Value::as_bool).unwrap_or(defaults.show_power),
        show_downloads: value.get("showDownloads").and_then(Value::as_bool).unwrap_or(defaults.show_downloads),
        calendar: value.get("calendar").and_then(Value::as_str).unwrap_or_default().to_string(),
    }
}

pub fn to_json(settings: &Settings) -> String {
    let value = json!({
        "clock24": settings.clock24,
        "shortcuts": {
            "note": settings.note_key.to_text(),
            "doNotDisturb": settings.dnd_key.to_text(),
            "search": settings.search_key.to_text(),
        },
        "notifications": settings.notifications,
        "notificationApps": settings.notification_apps,
        "showCapture": settings.show_capture,
        "showPower": settings.show_power,
        "showDownloads": settings.show_downloads,
        "calendar": settings.calendar,
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

pub fn load() -> Settings {
    std::fs::read_to_string(path()).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(settings: &Settings) {
    if let Err(err) = note::replace(&path(), to_json(settings).as_bytes()) {
        log::line(format!("could not save the settings: {err}"));
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// This exe, quoted, as the Run key starts it.
fn command() -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    format!("\"{exe}\"")
}

/// "Mit Windows starten": the Run key starts this very exe.
pub fn autostart() -> bool {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let mut buffer = [0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if read != 0 {
        return false;
    }
    let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len]).eq_ignore_ascii_case(&command())
}

pub fn set_autostart(on: bool) {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let result = unsafe {
        if on {
            let data = wide(&command());
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr())
        }
    };
    // Turning off a value that is not there is fine (2: not found).
    if result != 0 && !(result == 2 && !on) {
        log::line(format!("could not change the Run key: error {result}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_broken_settings_keep_their_defaults() {
        assert_eq!(parse(""), Settings::default());
        assert_eq!(parse("not json"), Settings::default());
        assert_eq!(parse(r#"{"clock24": "yes"}"#), Settings::default());
        assert_eq!(parse(r#"{"shortcuts": {"note": "Shift+K"}}"#), Settings::default());
        assert!(Settings::default().clock24);
        assert_eq!(Settings::default().note_key.to_text(), "Ctrl+Alt+K");
    }

    #[test]
    fn the_settings_read_back_as_written() {
        let s = Settings {
            clock24: false,
            note_key: Combo::parse("Ctrl+Shift+N").unwrap(),
            search_key: Combo::parse("Win+Space").unwrap(),
            ..Settings::default()
        };
        assert_eq!(parse(&to_json(&s)), s);
        let apps = BTreeMap::from([("MSTeams_8wekyb3d8bbwe!MSTeams".to_string(), "Microsoft Teams".to_string())]);
        let s = Settings { notifications: true, notification_apps: apps, ..Settings::default() };
        assert_eq!(parse(&to_json(&s)), s);
        let s = Settings { show_capture: false, show_power: false, show_downloads: false, ..Settings::default() };
        assert_eq!(parse(&to_json(&s)), s);
    }

    #[test]
    fn notifications_start_off_with_no_app_and_unknown_keys_are_ignored() {
        let old = r#"{"clock24": false, "shortcuts": {"note": "Ctrl+Alt+K"}, "somethingElse": [1]}"#;
        let s = parse(old);
        assert!(!s.clock24);
        assert!(!s.notifications);
        assert!(s.notification_apps.is_empty());
        let odd = parse(r#"{"notifications": true, "notificationApps": {"a": "A", "b": 3}}"#);
        assert!(odd.notifications);
        assert_eq!(odd.notification_apps, BTreeMap::from([("a".to_string(), "A".to_string())]));
    }
}
