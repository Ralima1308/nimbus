// Taken from coucou-windows (MIT, © 2026 Louis Raillé): src-tauri/src/notifications.rs and src/core/notifications.ts (appRows), with one thread taking commands, a callback instead of Tauri's events, and the logos decoded into pixels.

// Windows notifications, for the island's notification card (state.rs).
//
// Windows tells an app of a new notification (UserNotificationListener's
// NotificationChanged) only when the app has a package identity: the sparse
// package in app/identity, registered over nimbus.exe's folder
// (scripts/register-identity.ps1). Without it nothing is started. Nothing is
// polled: one thread sleeps until Windows reports a notification or the
// settings window turns a switch.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, Sender};

use windows::ApplicationModel::{AppDisplayInfo, AppInfo};
use windows::Foundation::{Size, TypedEventHandler};
use windows::Storage::Streams::{DataReader, RandomAccessStreamReference};
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus as Access};
use windows::UI::Notifications::{
    KnownNotificationBindings, NotificationKinds, UserNotification, UserNotificationChangedEventArgs,
    UserNotificationChangedKind,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
    ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW, RegQueryInfoKeyW,
};
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, IShellItem, IShellItemImageFactory, KF_FLAG_DEFAULT, SHCreateItemInKnownFolder,
    SHLoadIndirectString, SIGDN_NORMALDISPLAY, SIIGBF_ICONONLY,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::log;
use crate::state::Notice;

/// An app's logo file, at most this many bytes.
const LOGO_LIMIT: u64 = 256 * 1024;
/// Logos are kept at most this many pixels square: the card shows them at 58.
const LOGO_SIZE: u32 = 96;

/// An app's logo, decoded: straight RGBA, at most `LOGO_SIZE` square.
#[derive(Clone, Debug, PartialEq)]
pub struct Logo {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// An app Windows knows for notifications.
pub struct App {
    pub id: String,
    pub name: String,
    pub logo: Option<Logo>,
}

/// One switch in the settings window: an app, by name, with every id Windows
/// knows it under.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub ids: Vec<String>,
    pub logo: Option<Logo>,
}

/// The settings window's rows, by name: the apps switched on (id → name) and
/// those Windows reports, which name them anew. An app under several ids (XBOX)
/// is one row, so switching it covers each.
pub fn rows(on: &BTreeMap<String, String>, apps: Vec<App>) -> Vec<Row> {
    let mut named: BTreeMap<String, (String, Option<Logo>)> =
        on.iter().map(|(id, name)| (id.clone(), (name.clone(), None))).collect();
    for app in apps {
        named.insert(app.id, (app.name, app.logo));
    }
    let mut rows: Vec<Row> = Vec::new();
    for (id, (name, logo)) in named {
        match rows.iter_mut().find(|r| r.name == name) {
            Some(row) => {
                row.ids.push(id);
                if row.logo.is_none() {
                    row.logo = logo;
                }
            }
            None => rows.push(Row { name, ids: vec![id], logo }),
        }
    }
    rows.sort_by_key(|r| r.name.to_lowercase());
    rows
}

/// A toast's texts → its title (the first) and body (the rest, one line).
pub fn split_texts(texts: &[String]) -> (String, String) {
    let mut lines = texts.iter().map(|t| t.trim()).filter(|t| !t.is_empty());
    let title = lines.next().unwrap_or_default().to_string();
    let body = lines.collect::<Vec<_>>().join(" · ");
    (title, body.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Windows' own senders (Bluetooth, AutoPlay, Windows Update, Windows Security,
/// …): left out of the settings window's list, which is for apps.
pub fn windows_own(app_id: &str) -> bool {
    app_id.starts_with("Windows.") || app_id.starts_with("Microsoft.Windows.")
}

enum Wake {
    /// Listen while notifications are switched on, or stop.
    Listen(bool),
    /// A switch was turned on: Windows asks once whether Nimbus may read notifications.
    Ask,
    /// Windows has a new notification.
    Added(u32),
}

static WAKE: OnceLock<Sender<Wake>> = OnceLock::new();

/// WinRT needs COM on the calling thread.
fn com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// Starts the thread, listening at once when `on`. `sink` hears each new
/// notification with its app's logo, on that thread. Only with the package
/// identity: without it Windows reports nothing.
pub fn start(on: bool, sink: impl Fn(Notice, Option<Logo>) + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    let wake = tx.clone();
    let spawned = std::thread::Builder::new().name("nimbus-notifications".into()).spawn(move || run(wake, rx, sink));
    if let Err(err) = spawned {
        log::line(format!("notifications: no listener thread: {err}"));
        return;
    }
    let _ = WAKE.set(tx);
    if on {
        listen(true);
    }
}

/// "Benachrichtigungen zeigen" turned on or off.
pub fn listen(on: bool) {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(Wake::Listen(on));
    }
}

/// An app was switched on: Windows asks once for the access, if it has not.
pub fn ask() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(Wake::Ask);
    }
}

fn run(tx: Sender<Wake>, rx: Receiver<Wake>, sink: impl Fn(Notice, Option<Logo>)) {
    com();
    let listener = match UserNotificationListener::Current() {
        Ok(l) => l,
        Err(err) => {
            log::line(format!("notifications: no listener: {err}"));
            return;
        }
    };
    let mut token: Option<i64> = None;
    // An app's logo is looked up once.
    let mut logos: HashMap<String, Option<Logo>> = HashMap::new();
    for wake in rx {
        match wake {
            Wake::Ask => {
                allowed(&listener);
            }
            Wake::Listen(true) => {
                if token.is_some() || !allowed(&listener) {
                    continue;
                }
                let tx = tx.clone();
                let handler = TypedEventHandler::<UserNotificationListener, UserNotificationChangedEventArgs>::new(
                    move |_, args| {
                        if let Some(args) = args.as_ref() {
                            if args.ChangeKind()? == UserNotificationChangedKind::Added {
                                let _ = tx.send(Wake::Added(args.UserNotificationId()?));
                            }
                        }
                        Ok(())
                    },
                );
                match listener.NotificationChanged(&handler) {
                    Ok(t) => {
                        token = Some(t);
                        log::line("notifications: listening");
                    }
                    // 0x80070490 without the package identity.
                    Err(err) => log::line(format!("notifications: cannot listen ({err})")),
                }
            }
            Wake::Listen(false) => {
                if let Some(t) = token.take() {
                    let _ = listener.RemoveNotificationChanged(t);
                    log::line("notifications: stopped");
                }
            }
            Wake::Added(id) => {
                if token.is_none() {
                    continue;
                }
                let Ok(n) = listener.GetNotification(id) else { continue };
                let Some((notice, display)) = read(&n) else { continue };
                let logo = logos.entry(notice.app_id.clone()).or_insert_with(|| logo(&display, &notice.app_id)).clone();
                sink(notice, logo);
            }
        }
    }
}

/// Whether Nimbus may read notifications; asked of the user the first time
/// (Windows remembers the answer).
fn allowed(listener: &UserNotificationListener) -> bool {
    let mut access = listener.GetAccessStatus().unwrap_or(Access::Unspecified);
    if access != Access::Allowed {
        access = listener.RequestAccessAsync().and_then(|op| op.join()).unwrap_or(access);
    }
    if access != Access::Allowed {
        log::line(format!("notifications: access {access:?} (Windows settings → Privacy → Notifications)"));
    }
    access == Access::Allowed
}

fn read(n: &UserNotification) -> Option<(Notice, AppDisplayInfo)> {
    let info = n.AppInfo().ok()?;
    let app_id = info.AppUserModelId().ok()?.to_string();
    let display = info.DisplayInfo().ok()?;
    let binding =
        n.Notification().ok()?.Visual().ok()?.GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?).ok()?;
    let texts: Vec<String> = binding
        .GetTextElements()
        .ok()?
        .into_iter()
        .map(|t| t.Text().map(|s| s.to_string()).unwrap_or_default())
        .collect();
    let (title, body) = split_texts(&texts);
    if title.is_empty() {
        return None;
    }
    let app = display.DisplayName().map(|s| s.to_string()).unwrap_or_default();
    Some((Notice { app_id, app, title, body, file: None }, display))
}

/// An image file's pixels, scaled down to `LOGO_SIZE`.
fn decode(bytes: &[u8]) -> Option<Logo> {
    let image = image::load_from_memory(bytes).ok()?;
    let image = if image.width() > LOGO_SIZE || image.height() > LOGO_SIZE {
        image.resize(LOGO_SIZE, LOGO_SIZE, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let rgba = image.to_rgba8();
    Some(Logo { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}

/// The bytes behind a WinRT image, when there are at most `LOGO_LIMIT` of them.
fn read_image(image: &RandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = image.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > LOGO_LIMIT {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

/// The logo from the app's package; a desktop app has none there.
fn logo(display: &AppDisplayInfo, id: &str) -> Option<Logo> {
    let side = LOGO_SIZE as f32;
    let packaged = || decode(&read_image(&display.GetLogo(Size { Width: side, Height: side }).ok()?)?);
    packaged().or_else(|| desktop_logo(id))
}

/// A desktop app's logo: the image it registered with its AppUserModelId,
/// else its Start menu icon.
fn desktop_logo(id: &str) -> Option<Logo> {
    let registered = || {
        let path = registered_value(id, w!("IconUri"))?;
        // A plain file; "ms-resource://…" and "@{…}" are a package's.
        if path.starts_with("ms-") || path.starts_with('@') {
            return None;
        }
        let bytes = std::fs::read(path).ok().filter(|b| b.len() as u64 <= LOGO_LIMIT)?;
        decode(&bytes)
    };
    registered().or_else(|| start_menu_icon(id))
}

fn start_menu_icon(id: &str) -> Option<Logo> {
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, &HSTRING::from(id)) }.ok()?;
    let side = LOGO_SIZE as i32;
    let bitmap = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY) }.ok()?;
    let logo = rgba(bitmap);
    unsafe {
        let _ = DeleteObject(bitmap.into());
    }
    logo
}

/// A bitmap's pixels, top row first, as straight RGBA.
fn rgba(bitmap: HBITMAP) -> Option<Logo> {
    let mut info = BITMAP::default();
    let size = std::mem::size_of::<BITMAP>() as i32;
    if unsafe { GetObjectW(bitmap.into(), size, Some((&mut info as *mut BITMAP).cast())) } == 0 {
        return None;
    }
    let (width, height) = (info.bmWidth, info.bmHeight);
    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative: top row first.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let lines = unsafe {
        let dc = GetDC(None);
        let lines = GetDIBits(dc, bitmap, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        lines
    };
    if lines == 0 {
        return None;
    }
    // BGRA with the colours premultiplied by alpha; an icon without alpha is opaque.
    let opaque = pixels.chunks_exact(4).all(|p| p[3] == 0);
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
        let alpha = p[3] as u32;
        if opaque {
            p[3] = 255;
        } else if alpha > 0 && alpha < 255 {
            for c in &mut p[..3] {
                *c = (*c as u32 * 255 / alpha).min(255) as u8;
            }
        }
    }
    Some(Logo { rgba: pixels, width: width as u32, height: height as u32 })
}

/// The apps to switch on in the settings window: those with notifications in
/// Windows' centre now, and those Windows keeps notification settings for,
/// without Windows' own. Blocks for about a second: run it on a thread of its own.
pub fn apps() -> Vec<App> {
    com();
    let mut apps: Vec<App> = Vec::new();
    let list = UserNotificationListener::Current()
        .and_then(|l| l.GetNotificationsAsync(NotificationKinds::Toast))
        .and_then(|op| op.join());
    if let Ok(list) = list {
        for n in list {
            let Ok(info) = n.AppInfo() else { continue };
            let Ok(id) = info.AppUserModelId().map(|s| s.to_string()) else { continue };
            if apps.iter().any(|a| a.id == id) {
                continue;
            }
            let Ok(display) = info.DisplayInfo() else { continue };
            let name = display.DisplayName().map(|s| s.to_string()).unwrap_or_else(|_| id.clone());
            let logo = logo(&display, &id);
            apps.push(App { id, name, logo });
        }
    }
    // So an app can be switched on before its first notification reaches Nimbus.
    for id in registered() {
        if !apps.iter().any(|a| a.id == id) {
            apps.extend(named(id));
        }
    }
    apps.retain(|a| !windows_own(&a.id));
    apps
}

/// Where Windows keeps each app's notification settings (Settings → System →
/// Notifications): a key named by its AppUserModelId. An id with a backslash
/// is a path of keys, so a key with values is an app and one without only
/// leads to them.
const SETTINGS_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings");

/// Closes the key when dropped.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open(parent: HKEY, path: PCWSTR) -> Option<Key> {
    let mut key = HKEY::default();
    let rc = unsafe { RegOpenKeyExW(parent, path, None, KEY_READ, &mut key) };
    (rc == ERROR_SUCCESS).then_some(Key(key))
}

/// The apps Windows keeps notification settings for, by AppUserModelId.
fn registered() -> Vec<String> {
    fn walk(key: &Key, prefix: &str, ids: &mut Vec<String>) {
        // A key's name has at most 255 characters.
        let mut buf = [0u16; 256];
        for i in 0.. {
            let mut len = buf.len() as u32;
            let rc = unsafe { RegEnumKeyExW(key.0, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
            if rc != ERROR_SUCCESS {
                break;
            }
            let name = String::from_utf16_lossy(&buf[..len as usize]);
            let id = if prefix.is_empty() { name } else { format!("{prefix}\\{name}") };
            let Some(sub) = open(key.0, PCWSTR(buf.as_ptr())) else { continue };
            let mut values = 0u32;
            unsafe {
                let _ = RegQueryInfoKeyW(sub.0, None, None, None, None, None, None, Some(&mut values), None, None, None, None);
            }
            if values > 0 {
                ids.push(id);
            } else {
                walk(&sub, &id, ids);
            }
        }
    }
    let mut ids = Vec::new();
    if let Some(root) = open(HKEY_CURRENT_USER, SETTINGS_KEY) {
        walk(&root, "", &mut ids);
    }
    ids
}

/// The app behind an id, when it can still be named: a packaged app by its
/// package, a desktop app by its Start menu entry or its registered
/// AppUserModelId. The rest (uninstalled apps, tray icons) are left out.
fn named(id: String) -> Option<App> {
    let display = AppInfo::GetFromAppUserModelId(&HSTRING::from(id.as_str())).and_then(|info| info.DisplayInfo());
    if let Ok(display) = display {
        let name = display.DisplayName().map(|s| s.to_string()).unwrap_or_default();
        if !name.is_empty() {
            let logo = logo(&display, &id);
            return Some(App { id, name, logo });
        }
    }
    let name = start_menu_name(&id).or_else(|| registered_name(&id))?;
    let logo = desktop_logo(&id);
    Some(App { id, name, logo })
}

fn start_menu_name(id: &str) -> Option<String> {
    let item: IShellItem =
        unsafe { SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, &HSTRING::from(id)) }.ok()?;
    let name = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok()?;
    let text = unsafe { name.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(name.0 as _)) };
    text.filter(|t| !t.is_empty())
}

/// A value an app registered with its AppUserModelId (HKCU, then HKLM).
fn registered_value(id: &str, value: PCWSTR) -> Option<String> {
    let path = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{id}"));
    let mut buf = [0u16; 512];
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| {
        let mut size = std::mem::size_of_val(&buf) as u32;
        let rc = unsafe {
            RegGetValueW(root, &path, value, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
        };
        (rc == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
    })
}

/// The DisplayName an app registered with its AppUserModelId; one like
/// "@C:\…\x.dll,-12" is a string resource.
fn registered_name(id: &str) -> Option<String> {
    let found = registered_value(id, w!("DisplayName"))?;
    let name = if found.starts_with('@') {
        let mut out = [0u16; 512];
        unsafe { SHLoadIndirectString(&HSTRING::from(found.as_str()), &mut out, None) }.ok()?;
        String::from_utf16_lossy(&out[..out.iter().position(|&c| c == 0).unwrap_or(out.len())])
    } else {
        found
    };
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_first_text_is_the_title_and_the_rest_one_line() {
        let (title, body) = split_texts(&texts(&["Anna Weber", "Hast du kurz Zeit?\nEs geht um", "den Release."]));
        assert_eq!(title, "Anna Weber");
        assert_eq!(body, "Hast du kurz Zeit? Es geht um · den Release.");
    }

    #[test]
    fn empty_texts_are_skipped() {
        let (title, body) = split_texts(&texts(&["", "  ", "Sprint Review", ""]));
        assert_eq!(title, "Sprint Review");
        assert_eq!(body, "");
        assert_eq!(split_texts(&[]), (String::new(), String::new()));
    }

    #[test]
    fn windows_own_senders_are_not_apps() {
        for id in [
            "Windows.SystemToast.Bthprops",
            "Windows.SystemToast.WindowsUpdate.MoNotification2",
            "Windows.Defender.SecurityCenter",
            "Microsoft.Windows.DynamicLightingToastHandler",
        ] {
            assert!(windows_own(id), "{id}");
        }
        for id in [
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App",
            "MSTeams_8wekyb3d8bbwe!MSTeams",
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe",
        ] {
            assert!(!windows_own(id), "{id}");
        }
    }

    fn app(id: &str, name: &str, logo: bool) -> App {
        let logo = logo.then(|| Logo { rgba: vec![0; 4], width: 1, height: 1 });
        App { id: id.into(), name: name.into(), logo }
    }

    #[test]
    fn one_name_is_one_row_with_each_id_and_sorted_by_name() {
        let on = BTreeMap::new();
        let list = rows(&on, vec![app("Microsoft.Xbox.App", "XBOX", false), app("Microsoft.Xbox.AppL", "XBOX", true), app("b", "anna", false)]);
        assert_eq!(list.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["anna", "XBOX"]);
        assert_eq!(list[1].ids, ["Microsoft.Xbox.App", "Microsoft.Xbox.AppL"]);
        assert!(list[1].logo.is_some(), "the first logo of the row");
    }

    #[test]
    fn an_app_switched_on_keeps_its_row_and_windows_names_it_anew() {
        let on = BTreeMap::from([("gone".to_string(), "Gone".to_string()), ("mail".to_string(), "Old Mail".to_string())]);
        let list = rows(&on, vec![app("mail", "Mail", false)]);
        assert_eq!(list.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Gone", "Mail"]);
        assert_eq!(list[1].ids, ["mail"]);
    }
}
