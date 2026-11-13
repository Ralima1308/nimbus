// The Windows settings pages the search bar finds: their German names as
// Windows 11 shows them, where they are, and the ms-settings: page that
// opens each (learn.microsoft.com, "Launch the Windows Settings app").

use crate::finder::{Entry, Group};

const PAGES: &[(&str, &str, &str)] = &[
    ("Bildschirm", "System", "ms-settings:display"),
    ("Sound", "System", "ms-settings:sound"),
    ("Benachrichtigungen", "System", "ms-settings:notifications"),
    ("Energie und Akku", "System", "ms-settings:powersleep"),
    ("Speicher", "System", "ms-settings:storagesense"),
    ("Multitasking", "System", "ms-settings:multitasking"),
    ("Zwischenablage", "System", "ms-settings:clipboard"),
    ("Remotedesktop", "System", "ms-settings:remotedesktop"),
    ("Nachtmodus", "System › Bildschirm", "ms-settings:nightlight"),
    ("Info", "System", "ms-settings:about"),
    ("Bluetooth und Geräte", "", "ms-settings:bluetooth"),
    ("Drucker und Scanner", "Bluetooth und Geräte", "ms-settings:printers"),
    ("Maus", "Bluetooth und Geräte", "ms-settings:mousetouchpad"),
    ("Touchpad", "Bluetooth und Geräte", "ms-settings:devices-touchpad"),
    ("Kameras", "Bluetooth und Geräte", "ms-settings:camera"),
    ("WLAN", "Netzwerk und Internet", "ms-settings:network-wifi"),
    ("Ethernet", "Netzwerk und Internet", "ms-settings:network-ethernet"),
    ("VPN", "Netzwerk und Internet", "ms-settings:network-vpn"),
    ("Proxy", "Netzwerk und Internet", "ms-settings:network-proxy"),
    ("Mobiler Hotspot", "Netzwerk und Internet", "ms-settings:network-mobilehotspot"),
    ("Flugzeugmodus", "Netzwerk und Internet", "ms-settings:network-airplanemode"),
    ("Hintergrund", "Personalisierung", "ms-settings:personalization-background"),
    ("Farben", "Personalisierung", "ms-settings:colors"),
    ("Designs", "Personalisierung", "ms-settings:themes"),
    ("Sperrbildschirm", "Personalisierung", "ms-settings:lockscreen"),
    ("Start", "Personalisierung", "ms-settings:personalization-start"),
    ("Taskleiste", "Personalisierung", "ms-settings:taskbar"),
    ("Schriftarten", "Personalisierung", "ms-settings:fonts"),
    ("Installierte Apps", "Apps", "ms-settings:appsfeatures"),
    ("Standard-Apps", "Apps", "ms-settings:defaultapps"),
    ("Autostart", "Apps", "ms-settings:startupapps"),
    ("Ihre Infos", "Konten", "ms-settings:yourinfo"),
    ("Anmeldeoptionen", "Konten", "ms-settings:signinoptions"),
    ("Datum und Uhrzeit", "Zeit und Sprache", "ms-settings:dateandtime"),
    ("Sprache und Region", "Zeit und Sprache", "ms-settings:regionlanguage"),
    ("Eingabe", "Zeit und Sprache", "ms-settings:typing"),
    ("Rechtschreibung", "Zeit und Sprache › Eingabe", "ms-settings:typing"),
    ("Textgröße", "Barrierefreiheit", "ms-settings:easeofaccess-display"),
    ("Visuelle Effekte", "Barrierefreiheit", "ms-settings:easeofaccess-visualeffects"),
    ("Datenschutz und Sicherheit", "", "ms-settings:privacy"),
    ("Mikrofon", "Datenschutz und Sicherheit", "ms-settings:privacy-microphone"),
    ("Windows-Sicherheit", "Datenschutz und Sicherheit", "ms-settings:windowsdefender"),
    ("Windows Update", "", "ms-settings:windowsupdate"),
];

/// Every page as something the bar can find.
pub fn all() -> Vec<Entry> {
    PAGES
        .iter()
        .map(|(name, place, page)| Entry {
            name: name.to_string(),
            target: page.to_string(),
            group: Group::Settings,
            detail: if place.is_empty() { "Einstellungen".to_string() } else { place.to_string() },
        })
        .collect()
}
