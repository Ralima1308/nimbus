// Portions derived from Coucou (MIT, © 2026 Louis Raillé); see THIRD_PARTY.md.

// The music, read from the system media controls (the overlay the media keys
// show): Spotify, browsers (YouTube in Edge or Chrome), Apple Music and the
// other players publish what they play there, and Windows hands the sessions
// to any app through GlobalSystemMediaTransportControlsSessionManager. The
// island follows the player Windows names current, the one the media keys
// control (the owner, 2026-12-08; Spotify alone before 0.3.31). Nothing runs
// on a timer: one thread waits for the sessions' change events and hands the
// island what that player plays now.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as MediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::log;

/// The biggest cover read (Spotify's are 640 px JPEGs, ~100 KB).
const COVER_LIMIT: u64 = 3 * 1024 * 1024;
/// The cover is kept this many pixels square: the bar shows it at 28.
const COVER_SIZE: u32 = 64;

/// The player the island follows now, by its AppUserModelId
/// ("SpotifyAB.SpotifyMusic_…!Spotify", "Spotify.exe", "MSEdge", "Chrome"),
/// empty without one: for the meter, the cover's click and the buttons.
static PLAYER: Mutex<String> = Mutex::new(String::new());

/// The player the island follows now; empty without one.
pub fn player() -> String {
    PLAYER.lock().map(|p| p.clone()).unwrap_or_default()
}

fn set_player(id: String) {
    if let Ok(mut p) = PLAYER.lock() {
        *p = id;
    }
}

/// What the current player has loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Where in the track Spotify is, as far as it has said.
    pub timeline: Option<Timeline>,
}

/// The track's length and where Spotify was in it at `at`. Spotify says it
/// only every few seconds and after a jump; while it plays, the island goes
/// on from here by the clock (`Timeline::now`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timeline {
    pub position: Duration,
    pub length: Duration,
    pub at: Instant,
    /// Spotify takes a jump (`Action::Seek`).
    pub seekable: bool,
}

impl Timeline {
    /// Where the track is at `now`: from the last word on, while it plays.
    pub fn now(&self, playing: bool, now: Instant) -> Duration {
        let gone = if playing { now.saturating_duration_since(self.at) } else { Duration::ZERO };
        (self.position + gone).min(self.length)
    }
}

/// A cover, decoded and scaled down: RGBA, `COVER_SIZE` square.
pub struct Cover {
    pub rgba: Vec<u8>,
    pub size: u32,
    /// The cover's leading colour, for the faint tint behind the music.
    pub tint: [u8; 3],
}

pub enum Action {
    Previous,
    PlayPause,
    Next,
    /// To this point in the track.
    Seek(Duration),
}

/// "Song - Remastered 2011 (Live) [Mono]" → "Song" (SpotifyController.shortTitle).
pub fn short_title(raw: &str) -> String {
    let mut s: &str = raw;
    if let Some(i) = s.find(" - ") {
        s = &s[..i];
    }
    loop {
        let t = s.trim();
        let Some(last) = t.chars().last() else { break };
        if last != ')' && last != ']' {
            break;
        }
        let open = if last == ')' { '(' } else { '[' };
        let Some(idx) = t.rfind(open) else { break };
        let candidate = t[..idx].trim();
        if candidate.is_empty() {
            break;
        }
        s = candidate;
    }
    let result = s.trim();
    if result.is_empty() { raw.trim().to_string() } else { result.to_string() }
}

/// "Artist feat. Someone" → "Artist" (SpotifyController.shortArtist).
pub fn short_artist(raw: &str) -> String {
    let lower = raw.to_lowercase();
    for tag in [" feat.", " ft."] {
        if let Some(i) = lower.find(tag) {
            // Lowercasing can move byte offsets; only cut where it lines up.
            if lower.len() == raw.len() && raw.is_char_boundary(i) {
                let result = raw[..i].trim();
                return if result.is_empty() { raw.trim().to_string() } else { result.to_string() };
            }
        }
    }
    raw.trim().to_string()
}

/// The media session ids Spotify registers: "Spotify.exe" (the installer from
/// spotify.com) or "SpotifyAB.SpotifyMusic_…!Spotify" (the Microsoft Store).
pub fn is_spotify_app(app_id: &str) -> bool {
    app_id.to_ascii_lowercase().contains("spotify")
}

/// WinRT needs COM on the calling thread. A thread that has it already keeps it.
fn com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

enum Wake {
    /// The session's track or status moved.
    Changed,
    /// A player appeared or went away, or another became current: find the
    /// current session again.
    Sessions,
}

/// Starts the listener on a thread of its own. `sink` hears the song (None
/// when no player has anything loaded) and, for a new song, its cover, on
/// that thread.
pub fn start(sink: impl Fn(Option<Song>, Option<Cover>) + Send + 'static) {
    let spawned = std::thread::Builder::new().name("nimbus-music".into()).spawn(move || listen(sink));
    if let Err(err) = spawned {
        log::line(format!("music: no listener thread: {err}"));
    }
}

fn listen(sink: impl Fn(Option<Song>, Option<Cover>)) {
    com();
    let manager = match Manager::RequestAsync().and_then(|op| op.join()) {
        Ok(m) => m,
        Err(err) => {
            log::line(format!("music: no media sessions: {err}"));
            return;
        }
    };
    let (tx, rx): (Sender<Wake>, Receiver<Wake>) = mpsc::channel();
    {
        let tx = tx.clone();
        let _ = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Wake::Sessions);
            Ok(())
        }));
    }
    {
        let tx = tx.clone();
        let _ = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Wake::Sessions);
            Ok(())
        }));
    }

    let mut bound: Option<(Session, [Option<i64>; 3])> = None;
    let mut rebind = true;
    let mut last: Option<Song> = None;
    let mut cover_for = String::new();
    loop {
        if rebind {
            if let Some((session, [media, playback, timeline])) = bound.take() {
                if let Some(t) = media {
                    let _ = session.RemoveMediaPropertiesChanged(t);
                }
                if let Some(t) = playback {
                    let _ = session.RemovePlaybackInfoChanged(t);
                }
                if let Some(t) = timeline {
                    let _ = session.RemoveTimelinePropertiesChanged(t);
                }
            }
            let found = find_session(&manager);
            let id = found.as_ref().and_then(|s| s.SourceAppUserModelId().ok()).map(|id| id.to_string_lossy()).unwrap_or_default();
            if id != player() {
                log::line(format!("music: following {}", if id.is_empty() { "no player" } else { id.as_str() }));
                set_player(id);
            }
            bound = found.map(|session| {
                let tokens = [
                    session.MediaPropertiesChanged(&wake_on(&tx)).ok(),
                    session.PlaybackInfoChanged(&wake_on(&tx)).ok(),
                    session.TimelinePropertiesChanged(&wake_on(&tx)).ok(),
                ];
                (session, tokens)
            });
            rebind = false;
        }

        let read = bound.as_ref().and_then(|(s, _)| read(s).ok());
        let song = read.as_ref().and_then(|(song, _)| song.clone());
        // A player may add the thumbnail a moment after the title (Spotify
        // does); the next event brings it then.
        let key = song.as_ref().map(|s| format!("{}\u{1f}{}", s.title, s.artist)).unwrap_or_default();
        let cover = match (&read, key != cover_for) {
            (Some((Some(_), props)), true) => {
                let cover = cover(props);
                if cover.is_some() {
                    cover_for = key;
                }
                cover
            }
            _ => None,
        };
        if song != last || cover.is_some() {
            sink(song.clone(), cover);
            last = song;
        }

        // Events come in bursts (a new track moves everything): one read each.
        match rx.recv() {
            Ok(Wake::Changed) => {}
            Ok(Wake::Sessions) => rebind = true,
            Err(_) => return,
        }
        while let Ok(more) = rx.try_recv() {
            if let Wake::Sessions = more {
                rebind = true;
            }
        }
    }
}

/// A handler that wakes the listener, for any of the session's events.
fn wake_on<A: windows::core::RuntimeType + 'static>(tx: &Sender<Wake>) -> TypedEventHandler<Session, A> {
    let tx = tx.clone();
    TypedEventHandler::new(move |_, _| {
        let _ = tx.send(Wake::Changed);
        Ok(())
    })
}

/// The session Windows names current: the one the media keys control.
fn find_session(manager: &Manager) -> Option<Session> {
    manager.GetCurrentSession().ok()
}

/// The song as the session has it now, and its media properties for the cover.
fn read(session: &Session) -> windows::core::Result<(Option<Song>, MediaProperties)> {
    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let title = props.Title()?.to_string_lossy();
    let artist = props.Artist().map(|a| a.to_string_lossy()).unwrap_or_default();
    let info = session.GetPlaybackInfo().ok();
    // Spotify's titles lose their versions and their featured artists; a
    // video's title ("Artist - Song (Official Video)") and its channel stay
    // as they are, as cutting at " - " would leave the artist alone.
    let spotify = session.SourceAppUserModelId().is_ok_and(|id| is_spotify_app(&id.to_string_lossy()));
    let song = (!title.trim().is_empty()).then(|| Song {
        title: if spotify { short_title(&title) } else { title.trim().to_string() },
        artist: if spotify { short_artist(&artist) } else { artist.trim().to_string() },
        playing: info.as_ref().and_then(|i| i.PlaybackStatus().ok()).is_some_and(|s| s == Status::Playing),
        timeline: timeline(session, info.as_ref().and_then(|i| i.Controls().ok()?.IsPlaybackPositionEnabled().ok())),
    });
    Ok((song, props))
}

/// The track's timeline, its last word placed on this clock. None without a
/// length (an ad, a player that does not say).
fn timeline(session: &Session, seekable: Option<bool>) -> Option<Timeline> {
    let t = session.GetTimelineProperties().ok()?;
    let ticks = |span: windows::Foundation::TimeSpan| Duration::from_nanos(span.Duration.max(0) as u64 * 100);
    let (start, end, position) = (ticks(t.StartTime().ok()?), ticks(t.EndTime().ok()?), ticks(t.Position().ok()?));
    let length = end.checked_sub(start).filter(|l| !l.is_zero())?;
    // LastUpdatedTime: 100 ns ticks since 1601 (UTC), as the system clock.
    let said = t.LastUpdatedTime().ok()?.UniversalTime;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_nanos() as i64 / 100 + 116_444_736_000_000_000;
    let ago = Duration::from_nanos((now - said).clamp(0, 3_600 * 10_000_000) as u64 * 100);
    let at = Instant::now().checked_sub(ago).unwrap_or_else(Instant::now);
    Some(Timeline { position: position.saturating_sub(start).min(length), length, at, seekable: seekable.unwrap_or(false) })
}

/// The track's cover, decoded and scaled to `COVER_SIZE`.
fn cover(props: &MediaProperties) -> Option<Cover> {
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > COVER_LIMIT {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    let image = image::load_from_memory(&bytes).ok()?;
    let square = image.resize_to_fill(COVER_SIZE, COVER_SIZE, image::imageops::FilterType::Triangle);
    let rgba = square.to_rgba8().into_raw();
    let tint = tint(&rgba);
    Some(Cover { rgba, size: COVER_SIZE, tint })
}

/// Whether `exe` (a full path) is the program of the player `id` (its
/// AppUserModelId): a packaged app's exe lies in its package's folder
/// ("…\WindowsApps\SpotifyAB.SpotifyMusic_1.2…\Spotify.exe" for
/// "SpotifyAB.SpotifyMusic_…!Spotify"); a desktop app's id names its exe
/// ("Spotify.exe", "MSEdge", "Chrome"). Firefox registers a hash and matches
/// nothing.
pub fn is_player_exe(id: &str, exe: &str) -> bool {
    let (id, exe) = (id.to_lowercase(), exe.to_lowercase());
    let file = exe.rsplit('\\').next().unwrap_or_default();
    let stem = file.strip_suffix(".exe").unwrap_or(file);
    if id.is_empty() || stem.is_empty() {
        return false;
    }
    if is_spotify_app(&id) && stem == "spotify" {
        return true;
    }
    match id.split_once('!') {
        Some((family, _)) => {
            let name = family.rsplit_once('_').map_or(family, |(name, _)| name);
            exe.contains("\\windowsapps\\") && exe.contains(&format!("\\{name}_"))
        }
        None => {
            let named = id.rsplit('\\').next().unwrap_or_default();
            named.strip_suffix(".exe").unwrap_or(named) == stem
        }
    }
}

/// The current player's main window: a visible top-level window of its
/// program with a title, not owned by another. Minimised counts; closed to
/// the tray it is hidden and there is none.
pub fn player_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
    };
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() || GetWindowTextLengthW(hwnd) == 0 {
                return 1;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let id = &*(found as *const (String, HWND));
            if crate::capture::exe_path(pid).is_some_and(|path| is_player_exe(&id.0, &path)) {
                (*(found as *mut (String, HWND))).1 = hwnd;
                return 0;
            }
            1
        }
    }
    let mut found: (String, HWND) = (player(), std::ptr::null_mut());
    if found.0.is_empty() {
        return found.1;
    }
    unsafe { EnumWindows(Some(each), &mut found as *mut (String, HWND) as LPARAM) };
    found.1
}

/// One of the bar's buttons, on a thread of its own: the request waits on Windows.
pub fn control(action: Action) {
    let _ = std::thread::Builder::new().name("nimbus-music-control".into()).spawn(move || {
        com();
        let Some(session) = Manager::RequestAsync().and_then(|op| op.join()).ok().and_then(|m| find_session(&m)) else {
            return;
        };
        let request = match action {
            Action::Previous => session.TrySkipPreviousAsync(),
            Action::PlayPause => session.TryTogglePlayPauseAsync(),
            Action::Next => session.TrySkipNextAsync(),
            Action::Seek(to) => session.TryChangePlaybackPositionAsync((to.as_nanos() / 100) as i64),
        };
        if let Err(err) = request.and_then(|op| op.join()) {
            log::line(format!("music: control failed: {err}"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_is_known_by_its_program() {
        let store = r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.230.1135.0_x64__zpdnekdrzrea0\Spotify.exe";
        assert!(is_player_exe("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", store));
        assert!(is_player_exe("Spotify.exe", r"C:\Users\a\AppData\Roaming\Spotify\Spotify.exe"));
        assert!(is_player_exe("MSEdge", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"));
        assert!(is_player_exe("Chrome", r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        let apple = r"C:\Program Files\WindowsApps\AppleInc.AppleMusicWin_1.0.0.0_x64__nzyj5cx40ttqa\AppleMusic.exe";
        assert!(is_player_exe("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", apple));
        assert!(!is_player_exe("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", store));
        assert!(!is_player_exe("MSEdge", r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert!(!is_player_exe("308046B0AF4A39CB", r"C:\Program Files\Mozilla Firefox\firefox.exe"));
        assert!(!is_player_exe("", r"C:\x\chrome.exe"));
    }

    #[test]
    fn a_title_loses_its_version_and_brackets() {
        assert_eq!(short_title("Kids - Remastered 2011"), "Kids");
        assert_eq!(short_title("Song (Live) [Mono]"), "Song");
        assert_eq!(short_title("(Intro)"), "(Intro)");
        assert_eq!(short_title("Plain"), "Plain");
    }

    #[test]
    fn an_artist_loses_the_featured_ones() {
        assert_eq!(short_artist("MGMT feat. Someone"), "MGMT");
        assert_eq!(short_artist("A ft. B"), "A");
        assert_eq!(short_artist("Daft Punk"), "Daft Punk");
    }

    #[test]
    fn the_timeline_goes_on_by_the_clock_only_while_it_plays() {
        let at = Instant::now();
        let t = Timeline { position: Duration::from_secs(60), length: Duration::from_secs(200), at, seekable: true };
        let later = at + Duration::from_secs(5);
        assert_eq!(t.now(true, later), Duration::from_secs(65));
        assert_eq!(t.now(false, later), Duration::from_secs(60));
        // Never past the end, never before the word.
        assert_eq!(t.now(true, at + Duration::from_secs(500)), Duration::from_secs(200));
        assert_eq!(t.now(true, at - Duration::from_secs(1)), Duration::from_secs(60));
    }

    /// Run by hand with a player open: `cargo test -p nimbus -- --ignored live_player`.
    #[test]
    #[ignore]
    fn live_player_window() {
        com();
        let manager = Manager::RequestAsync().unwrap().join().unwrap();
        let id = find_session(&manager).and_then(|s| s.SourceAppUserModelId().ok()).map(|i| i.to_string_lossy());
        set_player(id.unwrap_or_default());
        println!("player {:?}", player());
        let hwnd = player_window();
        let mut title = [0u16; 256];
        let len = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, title.as_mut_ptr(), 256) };
        println!("player window {hwnd:?}: {}", String::from_utf16_lossy(&title[..len.max(0) as usize]));
        assert!(!hwnd.is_null());
    }

    #[test]
    fn spotify_is_found_by_its_session_id() {
        assert!(is_spotify_app("Spotify.exe"));
        assert!(is_spotify_app("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(!is_spotify_app("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"));
    }
}

/// The colour a cover leads with: each pixel weighs by how vivid it is
/// (saturation times brightness, squared), so a few strong colours win over
/// a grey or black field and the mix does not turn muddy. A cover with no
/// colour at all gives its plain average, a grey.
pub fn tint(rgba: &[u8]) -> [u8; 3] {
    let (mut sum, mut weight, mut plain) = ([0f64; 3], 0f64, [0f64; 3]);
    let mut count = 0f64;
    for px in rgba.chunks_exact(4) {
        let (r, g, b) = (px[0] as f64, px[1] as f64, px[2] as f64);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let vivid = if max == 0.0 { 0.0 } else { (max - min) / max * max / 255.0 };
        let w = vivid * vivid;
        for (i, c) in [r, g, b].into_iter().enumerate() {
            sum[i] += c * w;
            plain[i] += c;
        }
        weight += w;
        count += 1.0;
    }
    if count == 0.0 {
        return [0, 0, 0];
    }
    let pick = if weight > count * 0.002 { sum.map(|c| c / weight) } else { plain.map(|c| c / count) };
    pick.map(|c| c.round().clamp(0.0, 255.0) as u8)
}

#[cfg(test)]
mod tint_tests {
    use super::tint;

    #[test]
    fn a_strong_colour_wins_over_a_dark_field() {
        // Nine black pixels and one red: the tint is red, not a dark brown.
        let mut rgba = vec![0u8; 40];
        rgba[36..40].copy_from_slice(&[220, 30, 30, 255]);
        assert_eq!(tint(&rgba), [220, 30, 30]);
    }

    #[test]
    fn a_grey_cover_gives_its_average() {
        let rgba = [100u8, 100, 100, 255, 140, 140, 140, 255];
        assert_eq!(tint(&rgba), [120, 120, 120]);
    }
}

