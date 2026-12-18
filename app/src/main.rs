// Nimbus prototype: the island at the top of the screen and its orb, drawn
// natively with Slint, to measure what a native island costs. The orb shows
// a state (still, idle, working, waiting); the pointer over the island opens
// it with a spring. Outside the island the window lets every click through,
// and it never takes the keyboard. Hook events come in from nimbus-hook over
// the relay pipe (pipe.rs); the island's state (state.rs) turns them into the
// orb's state and hides the island when nothing has happened for a while.
//
//   nimbus-proto.exe [--state still|idle|working|waiting|error|finished] [--open] [--no-poll]
//
// --state and --open fix the orb and the island for measuring.
//
// The renderer comes from SLINT_BACKEND (README); skia-software is the default.

// No console window next to the island.
#![windows_subsystem = "windows"]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::winit_030::winit::platform::windows::WindowExtWindows;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, ModelRc, PhysicalPosition, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, SetForegroundWindow, SetWindowLongPtrW,
    GWL_EXSTYLE, SM_CXSCREEN, STYLESTRUCT, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_STYLECHANGING, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

mod agents;
mod apps;
mod calc;
mod capture;
mod clock;
mod config_file;
mod downloads;
mod files;
mod finder;
mod hotkeys;
mod instance;
mod log;
mod meter;
mod middle;
mod motion;
mod music;
mod note;
mod notifications;
mod pages;
mod pipe;
mod power;
mod search;
mod settings;
mod calendar;
mod shelf;
mod state;
mod tray;
mod update;

slint::include_modules!();

const PANEL_W: f32 = 720.0;

thread_local! {
    /// The island's state. Only the UI thread touches it.
    static MODEL: RefCell<state::Model> = RefCell::new(state::Model::new());
    /// The agent processes a thread waits on (watch_agents).
    static WATCHED: RefCell<std::collections::HashSet<u32>> = RefCell::new(std::collections::HashSet::new());
    /// Play/pause as pressed, shown at once and until Spotify says the same
    /// or `PLAY_TRUST` passes (the owner, 2026-12-01: "Nie auf den Server
    /// warten"; the button changed only once Spotify had answered).
    static PLAY_PRESSED: Cell<Option<(bool, Instant)>> = const { Cell::new(None) };
    /// A jump in the track as asked, shown at once and until Spotify's
    /// timeline comes round to it or `SEEK_TRUST` passes.
    /// The view as last shown, to put the island on top as it comes back.
    static LAST_VIEW: Cell<Option<state::View>> = const { Cell::new(None) };
    static SEEK_PRESSED: Cell<Option<(Duration, Instant)>> = const { Cell::new(None) };
    /// Moves the progress bar on while the island is open and a song plays;
    /// folded or paused it does not run (nothing to see, nothing to pay).
    static PROGRESS: Timer = Timer::default();
    /// Wakes the model at its next deadline: one single-shot timer, so an
    /// island with nothing pending asks for no wake-ups at all.
    static WAKE: Timer = Timer::default();
    /// The introduction's cards in their order, and which one stands.
    static INTRO_CARDS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    static INTRO_AT: Cell<usize> = const { Cell::new(0) };
    /// The clock counts 24 hours, as the settings say.
    static CLOCK24: Cell<bool> = const { Cell::new(true) };
    /// The settings as loaded and changed since.
    static CONFIG: RefCell<settings::Settings> = RefCell::new(settings::Settings::default());
    /// Whether another app holds the note's and do not disturb's shortcuts.
    static TAKEN: Cell<[bool; 3]> = const { Cell::new([false; 3]) };
    /// Updates as the settings show them (update.rs): where the
    /// check stands, and the newer release once one is known.
    static UPDATE: RefCell<UpdateState> = const { RefCell::new(UpdateState::Idle) };
    static UPDATE_RELEASE: RefCell<Option<update::Release>> = const { RefCell::new(None) };
    /// The change the settings show: for which agent, installing or
    /// removing, and the fingerprint it was computed from.
    static PREVIEW: RefCell<Option<(agents::Agent, bool, String)>> = const { RefCell::new(None) };
    /// Turns the clock over just after each minute.
    static CLOCK: Timer = Timer::default();
    /// The time as the clock shows it.
    static TIME: RefCell<String> = const { RefCell::new(String::new()) };
    /// The folded island's middle and its motion.
    static MIDDLE: RefCell<middle::Middle> = RefCell::new(middle::Middle::new());
    /// Draws the middle every 16 ms while it moves, and stops once it rests.
    static MOTION: Timer = Timer::default();
    /// The island's size and corners and the orb as they open and fold.
    static SHAPE: RefCell<motion::Shape> = RefCell::new(motion::Shape::new([0.0; 6], Instant::now()));
    /// Draws the shape every 16 ms while it moves, and stops once it rests.
    static SHAPE_FRAMES: Timer = Timer::default();
    /// The orb is behind a card (island.slint's `orb-hidden`), as last seen.
    static ORB_HIDDEN: Cell<bool> = const { Cell::new(false) };
    /// The music at the folded island's right end, every
    /// 66 ms while Spotify plays and the folded island shows; the level is
    /// read on the listener's thread (meter.rs).
    static MUSIC: Timer = Timer::default();
    static LISTENER: RefCell<Option<meter::Listener>> = const { RefCell::new(None) };
    /// The model's glances, the call and away, as last played and shown.
    static LAST_GLANCES: Cell<u32> = const { Cell::new(0) };
    static LAST_CALL: Cell<bool> = const { Cell::new(false) };
    static LAST_AWAY: Cell<bool> = const { Cell::new(false) };
    /// The clock's cells of what stands in the middle and of what leaves it.
    static CELLS: [Rc<VecModel<ClockCell>>; 2] = [Rc::new(VecModel::default()), Rc::new(VecModel::default())];
    /// The island's window, for taking and giving back the keyboard.
    static HWND: Cell<isize> = const { Cell::new(0) };
    /// The window takes the keyboard for the open note or settings, and
    /// whether it has had it since: a click elsewhere then closes the note.
    static NOTE_KEYS: Cell<bool> = const { Cell::new(false) };
    /// The note is open, as last shown: it is saved as it goes.
    static NOTE_SHOWN: Cell<bool> = const { Cell::new(false) };
    static NOTE_HAD_FOCUS: Cell<bool> = const { Cell::new(false) };
    /// The window that had the keyboard before the note took it, to have it
    /// back when the note closes (as the search bar does).
    static NOTE_PREVIOUS: Cell<isize> = const { Cell::new(0) };
    /// Saves the note half a second after typing pauses.
    static NOTE_SAVE: Timer = Timer::default();
    /// The orb fixed by --state, for measuring.
    static FIXED: Cell<Option<OrbState>> = const { Cell::new(None) };
    /// Nimbus runs with its package identity: Windows notifications reach it.
    static IDENTITY: Cell<bool> = const { Cell::new(false) };
    /// The apps' logos for the notification card, by AppUserModelId.
    static LOGOS: RefCell<HashMap<String, Image>> = RefCell::new(HashMap::new());
    /// Drains the bar under a notification's card while its close time runs.
    static BAR: Timer = Timer::default();
    /// The name and the ids behind each app row of the settings window.
    static NOTICE_IDS: RefCell<Vec<(String, Vec<String>)>> = const { RefCell::new(Vec::new()) };
    /// What the open island's card place showed at the last apply (motion.rs),
    /// None while the island was folded or hidden.
    static PLACE: RefCell<Option<motion::Place>> = const { RefCell::new(None) };
    /// The orb at the last apply, for its tick.
    static LAST_ORB: Cell<state::Orb> = const { Cell::new(state::Orb::Idle) };
    /// Do not disturb's card on the open island (the picker, or how long
    /// still), put up by the moon or away by Esc; None while it follows do
    /// not disturb, up while that is on. None again each time the island
    /// opens: while it folds, the open content fades out as it stood.
    static DND_CARD: Cell<Option<bool>> = const { Cell::new(None) };
    /// Drops the picture of the card going once it has faded out.
    static GHOST: Timer = Timer::default();
    /// The island holds Esc (hotkeys.rs): it steps back alone, and the poll
    /// leaves Esc to it.
    static ESC_HELD: Cell<bool> = const { Cell::new(false) };
    /// The shelf's parked files (shelf.rs) and their icons, as they came.
    static SHELF: RefCell<shelf::Shelf> = RefCell::new(shelf::Shelf::default());
    static SHELF_ICONS: RefCell<HashMap<std::path::PathBuf, Image>> = RefCell::new(HashMap::new());
    /// When a file was last dragged out of the shelf: its own drag passing
    /// over the island is no file coming in.
    static DRAGGED_OUT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Windows said files are over the island, since the pointer came in
    /// with the button down (`expect_files`).
    static FILES_CAME: Cell<bool> = const { Cell::new(false) };
    /// The calendar's appointments around now (calendar.rs), as last fetched.
    static APPOINTMENTS: RefCell<Vec<calendar::Appointment>> = const { RefCell::new(Vec::new()) };
    /// Which fetch is the latest (one for a link since removed is dropped),
    /// whether it is under way, and what went wrong with the last.
    static CAL_ASKED: Cell<u32> = const { Cell::new(0) };
    static CAL_LOADING: Cell<bool> = const { Cell::new(false) };
    static CAL_ERROR: Cell<Option<&'static str>> = const { Cell::new(None) };
    static CAL_TIMER: Timer = Timer::default();
    /// The island, for centring it again when the screens change.
    static ISLAND: RefCell<Option<slint::Weak<Island>>> = const { RefCell::new(None) };
    /// Centres the island a moment after the screens changed, once winit
    /// has taken the new scale.
    static RECENTRE: Timer = Timer::default();
    /// What uses the microphone and the camera, as last read (capture.rs),
    /// for the model while "Mikrofon und Kamera anzeigen" is on.
    static CAPTURE: RefCell<state::Capture> = RefCell::new(state::Capture::default());
}

/// How long a jump is shown against Spotify's older word.
const SEEK_TRUST: Duration = Duration::from_millis(2500);
/// How often the progress bar moves on: a 4-minute song is 0.2 px a step.
const PROGRESS_STEP: Duration = Duration::from_millis(250);

/// Where the song stands for the progress bar: Spotify's timeline gone on by
/// the clock, or a jump just asked for until Spotify has caught up.
fn song_progress(now: Instant) -> Option<(Duration, music::Timeline)> {
    let (timeline, playing) = MODEL.with_borrow(|m| m.song().and_then(|s| Some((s.timeline?, s.playing))))?;
    let spotify = timeline.now(playing, now);
    let position = match SEEK_PRESSED.get() {
        Some((to, at)) if now.saturating_duration_since(at) < SEEK_TRUST => {
            let asked = timeline.length.min(to + if playing { now.saturating_duration_since(at) } else { Duration::ZERO });
            if spotify.abs_diff(asked) < Duration::from_millis(1500) {
                SEEK_PRESSED.set(None);
                spotify
            } else {
                asked
            }
        }
        _ => {
            SEEK_PRESSED.set(None);
            spotify
        }
    };
    Some((position, timeline))
}

/// The progress bar as it stands now, and its clock running only while the
/// island is open and the song plays.
fn show_progress(ui: &Island) {
    let progress = song_progress(Instant::now());
    let (position, length, seekable) =
        progress.map_or((0.0, 0.0, false), |(p, t)| (p.as_secs_f32(), t.length.as_secs_f32(), t.seekable));
    ui.set_song_pos(position);
    ui.set_song_len(length);
    ui.set_song_seekable(seekable);
    let run = progress.is_some()
        && MODEL.with_borrow(|m| m.view() == state::View::Open && m.song().is_some_and(|s| s.playing));
    PROGRESS.with(|timer| {
        if run && !timer.running() {
            let weak = ui.as_weak();
            timer.start(TimerMode::Repeated, PROGRESS_STEP, move || {
                if let Some(ui) = weak.upgrade() {
                    show_progress(&ui);
                }
            });
        } else if !run && timer.running() {
            timer.stop();
        }
    });
}

/// How long a pressed play/pause is shown against what Spotify says.
const PLAY_TRUST: Duration = Duration::from_millis(1500);

/// What play/pause shows: Spotify's state, or the press while it is fresh
/// and Spotify has not come round to it yet.
fn shown_playing(spotify: bool) -> bool {
    match PLAY_PRESSED.get() {
        Some((pressed, at)) if pressed != spotify && at.elapsed() < PLAY_TRUST => pressed,
        _ => {
            PLAY_PRESSED.set(None);
            spotify
        }
    }
}

/// Spotify's song from the listener's thread, on the UI thread now. A new song
/// drops the old cover until its own arrives.
fn on_song(ui: &Island, song: Option<music::Song>, cover: Option<music::Cover>) {
    let key = song.as_ref().map(|s| (s.title.clone(), s.artist.clone()));
    let changed = MODEL.with_borrow(|m| m.song().map(|s| (s.title.clone(), s.artist.clone())) != key);
    if let Some(cover) = cover {
        let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&cover.rgba, cover.size, cover.size);
        ui.set_cover(Image::from_rgba8(pixels));
        let [r, g, b] = cover.tint;
        ui.set_cover_tint(slint::Color::from_rgb_u8(r, g, b));
    } else if changed {
        ui.set_cover(Image::default());
        ui.set_cover_tint(slint::Color::from_rgb_u8(0x14, 0x15, 0x18));
    }
    if let Some(s) = &song {
        MIDDLE.with_borrow_mut(|m| m.song(&s.title, &s.artist));
    }
    MODEL.with_borrow_mut(|m| m.set_song(song, Instant::now()));
    apply(ui);
}

/// A logo's pixels as an image.
fn logo_image(logo: &notifications::Logo) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&logo.rgba, logo.width, logo.height))
}

/// A Windows notification from the listener's thread, on the UI thread now.
fn on_notice(ui: &Island, notice: state::Notice, logo: Option<notifications::Logo>) {
    if let Some(logo) = logo {
        LOGOS.with_borrow_mut(|l| l.insert(notice.app_id.clone(), logo_image(&logo)));
    }
    act(ui, |m, now| {
        m.on_notice(notice, now);
        vec![]
    });
}

/// Where an update check or install stands, for the settings window.
#[derive(Clone, PartialEq)]
enum UpdateState {
    Idle,
    Checking,
    Current,
    Available,
    Installing,
    Failed(String),
}

/// The settings' update row as `UPDATE` has it.
fn show_update(window: &Prefs) {
    let (state, error) = match UPDATE.with_borrow(|u| u.clone()) {
        UpdateState::Idle => (0, String::new()),
        UpdateState::Checking => (1, String::new()),
        UpdateState::Current => (2, String::new()),
        UpdateState::Available => (3, String::new()),
        UpdateState::Installing => (4, String::new()),
        UpdateState::Failed(e) => (5, e),
    };
    window.set_update_state(state);
    window.set_update_error(error.into());
    let version = UPDATE_RELEASE.with_borrow(|r| r.as_ref().map(|r| r.version.clone()).unwrap_or_default());
    window.set_update_version(version.into());
}

fn set_update(state: UpdateState) {
    let ready = state == UpdateState::Available;
    UPDATE.set(state);
    with_prefs(show_update);
    if let Some(ui) = ISLAND.with_borrow(|w| w.as_ref().and_then(|w| w.upgrade())) {
        ui.set_update_ready(ready);
    }
}

/// The logo of Nimbus' own cards (an update), from the package's logo.
fn own_logo() -> Option<Image> {
    let png = include_bytes!("../identity/external/Assets/logo.targetsize-96_altform-unplated.png");
    let rgba = image::load_from_memory(png).ok()?.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba.as_raw(), w, h)))
}

/// Asks GitHub for a newer Nimbus on a thread of its own. After a start
/// (`offer`) a newer one comes up as a card with "Später" and "Aktualisieren";
/// from the settings window's button only the window shows it. The button
/// says "Suche ..." at once.
fn check_updates(ui: &Island, offer: bool) {
    if matches!(UPDATE.with_borrow(|u| u.clone()), UpdateState::Checking | UpdateState::Installing) {
        return;
    }
    set_update(UpdateState::Checking);
    let weak = ui.as_weak();
    let _ = std::thread::Builder::new().name("nimbus-update".into()).spawn(move || {
        let found = update::check();
        let _ = weak.upgrade_in_event_loop(move |ui| match found {
            Ok(latest) => {
                // The newest release's notes on the updates page: what the
                // update brings, or what this version brought.
                let prefs = ui.global::<Prefs>();
                prefs.set_notes_version(latest.version.into());
                prefs.set_notes(latest.notes.as_str().into());
                prefs.set_note_rows(note_rows(&latest.notes));
                match latest.update {
                    Some(release) => offer_update(&ui, release, offer),
                    None => {
                        log::line(format!("update: {} is the newest", update::current()));
                        set_update(UpdateState::Current);
                    }
                }
            }
            Err(err) => {
                log::line(format!("update: check failed: {err}"));
                set_update(UpdateState::Failed("Keine Verbindung zu GitHub".into()));
            }
        });
    });
}

/// A release's notes as the updates page lists them: each category's tag,
/// then its points.
fn note_rows(notes: &str) -> ModelRc<NoteRow> {
    let mut rows = Vec::new();
    for (i, (kind, points)) in update::sections(notes).into_iter().enumerate() {
        let kind = match kind {
            update::Kind::New => 0,
            update::Kind::Improved => 1,
            update::Kind::Fixed => 2,
            update::Kind::Removed => 3,
        };
        rows.push(NoteRow { heading: true, kind, text: "".into(), first: i == 0, last: false });
        let count = points.len();
        rows.extend(points.into_iter().enumerate().map(|(j, p)| NoteRow {
            heading: false,
            kind,
            text: p.into(),
            first: false,
            last: j + 1 == count,
        }));
    }
    ModelRc::new(VecModel::from(rows))
}

/// A newer release: the updates page offers it, and after a start (`offer`)
/// its card with "Später" and "Aktualisieren" comes up.
fn offer_update(ui: &Island, release: update::Release, offer: bool) {
    log::line(format!("update: {} is out (this is {})", release.version, update::current()));
    let version = release.version.clone();
    UPDATE_RELEASE.set(Some(release));
    set_update(UpdateState::Available);
    if offer {
        let app_id = "nimbus:update".to_string();
        if let Some(logo) = own_logo() {
            LOGOS.with_borrow_mut(|l| l.insert(app_id.clone(), logo));
        }
        let notice = state::Notice {
            app_id,
            app: "Nimbus".into(),
            title: format!("Nimbus {version} ist da"),
            body: format!("Installiert ist {}", update::current()),
            action: Some(state::NoticeAction::Update(version)),
        };
        act(ui, |m, now| {
            m.on_update(notice, now);
            vec![]
        });
    }
}

/// Fetches the newer release's installer and starts it; it stops this Nimbus
/// and starts the new one. The settings window says "Wird geladen ..." at once.
fn install_update(ui: &Island) {
    let Some(release) = UPDATE_RELEASE.with_borrow(|r| r.clone()) else { return };
    if UPDATE.with_borrow(|u| *u == UpdateState::Installing) {
        return;
    }
    set_update(UpdateState::Installing);
    log::line(format!("update: installing {}", release.version));
    let weak = ui.as_weak();
    let _ = std::thread::Builder::new().name("nimbus-update".into()).spawn(move || {
        if let Err(err) = update::install(&release) {
            log::line(format!("update: install failed: {err}"));
            let _ = weak.upgrade_in_event_loop(move |_| {
                set_update(UpdateState::Failed("Update fehlgeschlagen".into()));
            });
        }
    });
}

/// What a permission card asks about, on one line: a command of several
/// lines (a heredoc, a PR's text) showed every line and ran under the buttons
/// (the owner, 2026-12-02). Its first line with text, and "…" when more follows.
fn one_line(text: &str) -> String {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default().to_string();
    if lines.next().is_some() { format!("{first} …") } else { first }
}

/// A finished download, from downloads.rs' thread, with its file's icon.
/// The shelf's files to the island, with the icons fetched so far.
fn show_shelf(ui: &Island) {
    let items: Vec<ShelfItem> = SHELF.with_borrow(|s| {
        SHELF_ICONS.with_borrow(|icons| {
            s.items()
                .iter()
                .map(|p| ShelfItem { name: shelf::name(p).into(), icon: icons.get(p).cloned().unwrap_or_default() })
                .collect()
        })
    });
    ui.set_shelf(ModelRc::new(VecModel::from(items)));
}

/// A file dropped on the island goes on the shelf; its icon follows from a
/// thread of its own, as a download's does.
fn park(ui: &Island, path: std::path::PathBuf) {
    if !SHELF.with_borrow_mut(|s| s.park(path.clone())) {
        return;
    }
    show_shelf(ui);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        apps::com();
        const PX: u32 = 64;
        let Some(pixels) = apps::icon(&path.display().to_string(), PX as i32) else { return };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, PX, PX);
            SHELF_ICONS.with_borrow_mut(|i| i.insert(path, Image::from_rgba8_premultiplied(buffer)));
            show_shelf(&ui);
        });
    });
}

/// The pointer came over the island with the button down: something is
/// dragged, most likely files. The island opens as the shelf at once, not
/// first with the session it then fades out (the owner, 2026-12-09: Windows
/// tells of the files only once the island has opened, and moved in and out
/// the two showed through each other). Should Windows tell of no files (a
/// window dragged over it), the island turns back.
fn expect_files(ui: &Island) {
    FILES_CAME.set(false);
    ui.set_shelf_hover(true);
    let weak = ui.as_weak();
    Timer::single_shot(Duration::from_millis(800), move || {
        if let Some(ui) = weak.upgrade() {
            if !FILES_CAME.get() {
                ui.set_shelf_hover(false);
            }
        }
    });
}

/// A parked file moved or deleted since leaves the shelf as the island opens.
/// Looked for on a thread of its own: a file on a share out of reach keeps
/// Windows waiting for seconds.
fn forget_gone(ui: &Island) {
    let parked: Vec<std::path::PathBuf> = SHELF.with_borrow(|s| s.items().to_vec());
    if parked.is_empty() {
        return;
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let gone: Vec<std::path::PathBuf> = parked.into_iter().filter(|p| !p.exists()).collect();
        if gone.is_empty() {
            return;
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            for path in &gone {
                unpark(&ui, path);
            }
        });
    });
}

/// Takes `path` off the shelf.
fn unpark(ui: &Island, path: &std::path::Path) {
    if SHELF.with_borrow_mut(|s| s.take(path)) {
        SHELF_ICONS.with_borrow_mut(|i| i.remove(path));
        show_shelf(ui);
    }
}

fn shelf_path(index: i32) -> Option<std::path::PathBuf> {
    SHELF.with_borrow(|s| s.items().get(usize::try_from(index).ok()?).cloned())
}

/// Files coming over the island and dropped on it (winit's drop target), and
/// the shelf's buttons.
fn wire_shelf(ui: &Island) {
    use slint::winit_030::winit::event::WindowEvent;
    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |_, event| {
        // Its own file passing over the island as it is dragged out.
        let own = DRAGGED_OUT.get().is_some_and(|at| at.elapsed() < Duration::from_millis(500));
        if let Some(ui) = weak.upgrade() {
            match event {
                WindowEvent::HoveredFile(_) if !own => {
                    FILES_CAME.set(true);
                    ui.set_shelf_hover(true);
                }
                WindowEvent::HoveredFileCancelled => ui.set_shelf_hover(false),
                WindowEvent::DroppedFile(path) => {
                    ui.set_shelf_hover(false);
                    if !own {
                        park(&ui, path.clone());
                    }
                }
                _ => {}
            }
        }
        slint::winit_030::EventResult::Propagate
    });
    ui.on_shelf_open(|index| {
        if let Some(path) = shelf_path(index) {
            apps::open(&path.display().to_string());
        }
    });
    let weak = ui.as_weak();
    ui.on_shelf_remove(move |index| {
        if let (Some(ui), Some(path)) = (weak.upgrade(), shelf_path(index)) {
            unpark(&ui, &path);
        }
    });
    let weak = ui.as_weak();
    ui.on_shelf_drag(move |index| {
        let Some(path) = shelf_path(index) else { return };
        let weak = weak.clone();
        // Out of Slint's pointer event first: the shell's drag loop runs
        // until the button goes up.
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade() {
                drag_out(&ui, &path);
            }
        });
    });
}

/// Drags a parked file out. Nimbus stands still meanwhile (the shell's loop
/// runs on this thread, the pointer poll does not), so the island lets the
/// pointer through for the time of it: else it would take the drop meant
/// for what lies under it. Dropped somewhere, the file leaves the shelf (the
/// owner, 2026-12-08); moved or copied as Explorer would (shelf::drag_out).
fn drag_out(ui: &Island, path: &std::path::Path) {
    use slint::platform::{PointerEventButton, WindowEvent};
    ui.window().with_winit_window(|w| {
        let _ = w.set_cursor_hittest(false);
    });
    DRAGGED_OUT.set(Some(Instant::now()));
    let dropped = shelf::drag_out(HWND.get(), path);
    DRAGGED_OUT.set(Some(Instant::now()));
    ui.set_shelf_hover(false);
    // As it was: the poll turns it off once it finds the pointer gone.
    ui.window().with_winit_window(|w| {
        let _ = w.set_cursor_hittest(true);
    });
    // The shell held the mouse: Slint never saw the button go up.
    let away = slint::LogicalPosition::new(-1.0, -1.0);
    ui.window().dispatch_event(WindowEvent::PointerReleased { position: away, button: PointerEventButton::Left });
    ui.window().dispatch_event(WindowEvent::PointerExited);
    match dropped {
        Ok(true) => unpark(ui, path),
        Ok(false) => {}
        Err(err) => log::line(format!("shelf: {} could not be dragged out: {err}", path.display())),
    }
}

fn on_download(ui: &Island, path: std::path::PathBuf, size: u64, icon: Option<(Vec<u8>, u32)>) {
    if !CONFIG.with_borrow(|c| c.show_downloads) {
        return;
    }
    let file = path.display().to_string();
    let app_id = format!("download:{file}");
    LOGOS.with_borrow_mut(|l| {
        // One download's icon at a time.
        l.retain(|id, _| !id.starts_with("download:"));
        if let Some((pixels, px)) = icon {
            let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, px, px);
            l.insert(app_id.clone(), Image::from_rgba8_premultiplied(buffer));
        }
    });
    let notice = state::Notice {
        app_id,
        app: "Downloads".into(),
        title: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        body: format!("Download fertig · {}", downloads::size_text(size)),
        action: Some(state::NoticeAction::Open(file)),
    };
    act(ui, |m, now| {
        m.on_download(notice, now);
        vec![]
    });
}

/// What uses the microphone and the camera changed, from capture.rs' thread.
fn on_capture(ui: &Island, capture: state::Capture) {
    CAPTURE.set(capture);
    show_capture(ui);
}

/// The model gets what uses the microphone and the camera, or nothing while
/// "Mikrofon und Kamera anzeigen" is off.
fn show_capture(ui: &Island) {
    let shown = if CONFIG.with_borrow(|c| c.show_capture) { CAPTURE.with_borrow(|c| c.clone()) } else { state::Capture::default() };
    act(ui, |m, now| {
        m.set_capture(shown, now);
        vec![]
    });
}

/// The open island's words for what uses them: "Mikrofon · Teams",
/// "Kamera und Mikrofon · Teams".
fn capture_label(capture: &state::Capture) -> String {
    let what = match (capture.cam.is_empty(), capture.mic.is_empty()) {
        (true, true) => return String::new(),
        (false, false) => "Kamera und Mikrofon",
        (false, true) => "Kamera",
        (true, false) => "Mikrofon",
    };
    let mut apps: Vec<&str> = capture.cam.iter().chain(&capture.mic).map(String::as_str).collect();
    apps.sort();
    apps.dedup();
    format!("{what} · {}", apps.join(", "))
}

/// Plugged in or out, or the energy saver on, from Windows' thread.
fn on_power(ui: &Island, power: state::Power) {
    if !CONFIG.with_borrow(|c| c.show_power) {
        return;
    }
    act(ui, |m, now| {
        m.on_power(power, now);
        vec![]
    });
}

/// The window takes the keyboard while the note or the settings are open
/// (`WS_EX_NOACTIVATE` off, brought forward) and gives it back after. The
/// note is saved as it goes.
fn sync_note(ui: &Island) {
    let (note, settings) = MODEL.with_borrow(|m| (m.note_open(), m.settings_open()));
    if NOTE_SHOWN.replace(note) && !note {
        NOTE_SAVE.with(|t| t.stop());
        save_note(ui);
    }
    // A shortcut that records lets go when the settings go.
    if !settings && ui.global::<Prefs>().get_recording() != 0 {
        ui.global::<Prefs>().invoke_cancel_record();
    }
    ui.set_settings(settings);
    ui.set_intro(MODEL.with_borrow(|m| m.intro_open()));
    let open = note || settings;
    if open != NOTE_KEYS.get() {
        NOTE_KEYS.set(open);
        NOTE_HAD_FOCUS.set(false);
        set_island_style();
        let island = HWND.get() as windows_sys::Win32::Foundation::HWND;
        if open {
            let previous = unsafe { GetForegroundWindow() } as isize;
            NOTE_PREVIOUS.set(if previous == HWND.get() { 0 } else { previous });
            take_keyboard(island, if note { "note" } else { "settings" });
        }
        if !open {
            // Closed with Esc or its key, the island still has the keyboard:
            // it goes back to the window that had it. Otherwise the island
            // stayed in front, and the next opening found it there already,
            // so Windows did not activate it again and the note had no focus
            // (the owner, 2026-12-01). A click elsewhere has handed it on.
            let previous = NOTE_PREVIOUS.replace(0) as windows_sys::Win32::Foundation::HWND;
            if unsafe { GetForegroundWindow() } == island
                && !previous.is_null()
                && unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(previous) } != 0
            {
                unsafe { SetForegroundWindow(previous) };
            }
        }
    }
    if note && !ui.get_note_open() {
        ui.set_note_focus_asked(ui.get_note_focus_asked() + 1);
    }
    ui.set_note_open(note);
}

/// A window comes to the front with the keyboard: the island for the note,
/// the settings window from the gear, Spotify from the cover. Windows may refuse a plain
/// SetForegroundWindow (the owner, 2026-12-01: note opened by mouse, pointer
/// off the island, Esc, Ctrl+Alt+K: the note had no focus; the settings
/// opened from the island stayed behind); then it borrows the input of the
/// window in front for the moment of the switch. `what` names it in the log.
fn take_keyboard(island: windows_sys::Win32::Foundation::HWND, what: &str) {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows_sys::Win32::UI::WindowsAndMessaging::{BringWindowToTop, GetWindowThreadProcessId};
    unsafe {
        SetForegroundWindow(island);
        if GetForegroundWindow() == island {
            return;
        }
        let front = GetForegroundWindow();
        let theirs = GetWindowThreadProcessId(front, std::ptr::null_mut());
        let ours = GetCurrentThreadId();
        let attached = theirs != 0 && theirs != ours && AttachThreadInput(ours, theirs, 1) != 0;
        BringWindowToTop(island);
        SetForegroundWindow(island);
        SetFocus(island);
        if attached {
            AttachThreadInput(ours, theirs, 0);
        }
        log::line(if GetForegroundWindow() == island {
            format!("{what}: the keyboard taken over the window in front")
        } else {
            format!("{what}: Windows did not hand it the keyboard")
        });
    }
}

/// A click on the cover: the player comes to the front with the keyboard,
/// its window restored if minimised. Closed to the tray, it has no window to
/// show; Spotify's "spotify:" link or the app's Start menu entry brings it
/// up then.
fn show_player() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ASFW_ANY, AllowSetForegroundWindow, IsIconic, SW_RESTORE, ShowWindow,
    };
    let window = music::player_window();
    if window.is_null() {
        let player = music::player();
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        if music::is_spotify_app(&player) {
            apps::open("spotify:");
        } else if player.contains('!') {
            apps::open(&format!("shell:AppsFolder\\{player}"));
        }
        return;
    }
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
    }
    take_keyboard(window, "player");
}

/// The island's extended style: a tool window, so never in the taskbar or
/// Alt+Tab whatever activates it, and one that takes the keyboard only while
/// the note is open.
fn island_ex_style(ex: u32) -> u32 {
    let ex = (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
    if NOTE_KEYS.get() { ex & !WS_EX_NOACTIVATE } else { ex | WS_EX_NOACTIVATE }
}

fn set_island_style() {
    let hwnd = HWND.get() as windows_sys::Win32::Foundation::HWND;
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, island_ex_style(ex) as isize);
    }
}

/// winit writes the whole extended style anew whenever one of its flags
/// changes (each `set_cursor_hittest` of the pointer poll), with
/// WS_EX_APPWINDOW and without WS_EX_NOACTIVATE. Every such change passes
/// through here and keeps the island's own bits.
unsafe extern "system" fn keep_island_style(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows_sys::Win32::Foundation::LRESULT {
    if msg == WM_STYLECHANGING && wparam as i32 == GWL_EXSTYLE {
        let style = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
        style.styleNew = island_ex_style(style.styleNew);
    }
    // A screen plugged in or out, another resolution or primary screen, or
    // another scale: centred again, after winit has handled it (not from
    // inside its window procedure).
    if msg == WM_DISPLAYCHANGE || msg == WM_DPICHANGED {
        RECENTRE.with(|t| {
            t.start(TimerMode::SingleShot, Duration::from_millis(150), || {
                if let Some(ui) = ISLAND.with_borrow(|w| w.as_ref().and_then(|w| w.upgrade())) {
                    centre_island(&ui);
                }
            })
        });
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Top centre of the primary screen. The window's width in pixels follows
/// the scale, which counts only once winit has made the window: before, Slint
/// says 1.0, and at 125 % the island stood 90 px right of the centre (the
/// owner's laptop, 2026-11-10).
fn centre_island(ui: &Island) {
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let panel_w = (PANEL_W * ui.window().scale_factor()).round() as i32;
    let at = PhysicalPosition::new((screen_w - panel_w) / 2, 0);
    if ui.window().position() != at {
        ui.window().set_position(at);
    }
}

fn save_note(ui: &Island) {
    if !ui.get_note_readonly() {
        note::write(&ui.get_note_text());
    }
}

/// The note button, Ctrl+Alt+K: the note opens, or closes again.
fn toggle_note(ui: &Island) {
    // The note takes the card place from do not disturb's card: closed, the
    // island shows the overview, not that card again (the owner, 2026-11-15:
    // note, moon, note, note landed on the picker).
    if !MODEL.with_borrow(|m| m.note_open()) {
        DND_CARD.set(Some(false));
    }
    act(ui, |m, now| {
        if m.note_open() { m.close_note(now) } else { m.open_note() }
        vec![]
    });
}

/// The settings in the island (`Prefs`), wired once at the start.
fn wire_prefs(island: &Island) {
    island.global::<Prefs>().on_intro_show({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                show_intro(&ui);
            }
        }
    });
            let window = island.global::<Prefs>();
            window.set_clock24(CLOCK24.get());
            CONFIG.with_borrow(|c| {
                window.set_show_capture(c.show_capture);
                window.set_show_power(c.show_power);
                window.set_show_downloads(c.show_downloads);
            });
            show_shortcuts(&window);
            window.set_app_version(update::current().into());
            show_update(&window);
            let weak = island.as_weak();
            window.on_update_check(move || {
                if let Some(ui) = weak.upgrade() {
                    check_updates(&ui, false);
                }
            });
            let weak = island.as_weak();
            window.on_update_install(move || {
                if let Some(ui) = weak.upgrade() {
                    install_update(&ui);
                }
            });
            window.on_agent_preview(|index, install| {
                let Some(&agent) = agents::ALL.get(index as usize) else { return };
                let title = format!("{} {}", agent.name(), if install { "einrichten" } else { "entfernen" });
                with_prefs(|w| {
                    w.set_preview_title(title.into());
                    match agent.preview(install) {
                        Ok(plan) => {
                            let backup = std::path::Path::new(&plan.backup)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default();
                            w.set_preview_path(plan.path.into());
                            w.set_preview_diff(diff_lines(plan.diff.trim_end()));
                            w.set_preview_backup(backup.into());
                            w.set_preview_error("".into());
                            PREVIEW.set(Some((agent, install, plan.fingerprint)));
                        }
                        Err(err) => {
                            w.set_preview_path("".into());
                            w.set_preview_diff(ModelRc::default());
                            w.set_preview_backup("".into());
                            w.set_preview_error(err.into());
                            PREVIEW.set(None);
                        }
                    }
                    w.set_preview_open(true);
                });
            });
            window.on_preview_cancel(|| {
                PREVIEW.set(None);
                with_prefs(|w| w.set_preview_open(false));
            });
            window.on_preview_write(|| {
                let Some((agent, install, fingerprint)) = PREVIEW.take() else { return };
                with_prefs(|w| match agent.write(install, &fingerprint) {
                    Ok(_) => {
                        w.set_preview_open(false);
                        w.set_agents_note(if install { agent.after_write() } else { "" }.into());
                        show_agents(w);
                    }
                    Err(err) => w.set_preview_error(err.into()),
                });
            });
            window.on_record(|which| {
                // The old shortcuts let go while a new one is pressed.
                hotkeys::set(vec![(hotkeys::Key::Note, None), (hotkeys::Key::DoNotDisturb, None), (hotkeys::Key::Search, None)]);
                with_prefs(|w| w.set_recording(which));
            });
            window.on_cancel_record(|| {
                with_prefs(|w| w.set_recording(0));
                hotkeys::set(bindings());
            });
            window.on_key_captured(|text, ctrl, alt, shift, win| {
                let Some(combo) = hotkeys::Combo::from_key_event(&text, ctrl, alt, shift, win) else { return false };
                // 1 the note, 2 do not disturb, 3 the search bar; one combo serves one.
                let mut which = 0;
                with_prefs(|w| which = w.get_recording());
                let taken_by_other = CONFIG.with_borrow(|c| {
                    [(1, c.note_key), (2, c.dnd_key), (3, c.search_key)].iter().any(|(k, other)| *k != which && *other == combo)
                });
                if taken_by_other {
                    return false;
                }
                CONFIG.with_borrow_mut(|c| {
                    match which {
                        1 => c.note_key = combo,
                        2 => c.dnd_key = combo,
                        _ => c.search_key = combo,
                    }
                    settings::save(c);
                });
                with_prefs(|w| {
                    w.set_recording(0);
                    show_shortcuts(w);
                });
                hotkeys::set(bindings());
                true
            });
            let island_weak = island.as_weak();
            window.on_clock24_toggled(move |on| {
                CLOCK24.set(on);
                CONFIG.with_borrow_mut(|c| {
                    c.clock24 = on;
                    settings::save(c);
                });
                if let Some(ui) = island_weak.upgrade() {
                    tick_clock(&ui);
                }
            });
            let island_weak = island.as_weak();
            window.on_show_capture_toggled(move |on| {
                CONFIG.with_borrow_mut(|c| {
                    c.show_capture = on;
                    settings::save(c);
                });
                if let Some(ui) = island_weak.upgrade() {
                    show_capture(&ui);
                }
            });
            window.on_show_power_toggled(|on| {
                CONFIG.with_borrow_mut(|c| {
                    c.show_power = on;
                    settings::save(c);
                });
            });
            let weak = island.as_weak();
            window.on_calendar_paste(move || {
                let Some(ui) = weak.upgrade() else { return };
                match apps::paste().as_deref().and_then(calendar::web_link) {
                    Some(link) => {
                        CONFIG.with_borrow_mut(|c| {
                            c.calendar = link;
                            settings::save(c);
                        });
                        CAL_ERROR.set(None);
                        fetch_calendar(&ui);
                    }
                    None => {
                        // Said for a few seconds, then the row is as before.
                        const NONE: &str = "Kein Link in der Zwischenablage";
                        CAL_ERROR.set(Some(NONE));
                        show_calendar(&ui);
                        let weak = ui.as_weak();
                        Timer::single_shot(Duration::from_secs(4), move || {
                            if CAL_ERROR.get() == Some(NONE) {
                                CAL_ERROR.set(None);
                                if let Some(ui) = weak.upgrade() {
                                    show_calendar(&ui);
                                }
                            }
                        });
                    }
                }
            });
            let weak = island.as_weak();
            window.on_calendar_remove(move || {
                let Some(ui) = weak.upgrade() else { return };
                CONFIG.with_borrow_mut(|c| {
                    c.calendar.clear();
                    settings::save(c);
                });
                CAL_ERROR.set(None);
                fetch_calendar(&ui);
            });
            window.on_show_downloads_toggled(|on| {
                CONFIG.with_borrow_mut(|c| {
                    c.show_downloads = on;
                    settings::save(c);
                });
            });
            window.on_autostart_toggled(|on| {
                settings::set_autostart(on);
                with_prefs(|w| w.set_autostart(settings::autostart()));
            });
            window.on_notices_toggled(|on| {
                CONFIG.with_borrow_mut(|c| {
                    c.notifications = on;
                    settings::save(c);
                });
                sync_notice_filter();
                // Turned on, Windows asks once whether Nimbus may read them.
                notifications::listen(on);
            });
            window.on_notice_app_toggled(|index, on| {
                let Some((name, ids)) = NOTICE_IDS.with_borrow(|rows| rows.get(index as usize).cloned()) else { return };
                CONFIG.with_borrow_mut(|c| {
                    for id in ids {
                        if on {
                            c.notification_apps.insert(id, name.clone());
                        } else {
                            c.notification_apps.remove(&id);
                        }
                    }
                    settings::save(c);
                });
                sync_notice_filter();
                if on {
                    notifications::ask();
                }
            });
}

fn with_prefs(f: impl FnOnce(&Prefs)) {
    if let Some(ui) = ISLAND.with_borrow(|w| w.as_ref().and_then(|w| w.upgrade())) {
        f(&ui.global::<Prefs>());
    }
}

/// The preview's diff line by line, each coloured by its leading "+" or "-".
fn diff_lines(diff: &str) -> ModelRc<DiffLine> {
    let lines: Vec<DiffLine> = diff
        .lines()
        .map(|line| DiffLine {
            text: line.into(),
            kind: match line.as_bytes().first() {
                Some(b'+') => DiffKind::Added,
                Some(b'-') => DiffKind::Removed,
                _ => DiffKind::Same,
            },
        })
        .collect();
    ModelRc::new(VecModel::from(lines))
}

/// The agents' rows on the settings window.
fn show_agents(window: &Prefs) {
    let rows: Vec<AgentRow> = agents::ALL
        .iter()
        .map(|a| AgentRow { name: a.name().into(), found: a.found(), installed: a.installed() })
        .collect();
    window.set_agents(ModelRc::new(VecModel::from(rows)));
}

/// The model hears which apps' notifications come up, as the settings have them.
fn sync_notice_filter() {
    let (on, apps) = CONFIG.with_borrow(|c| (c.notifications, c.notification_apps.keys().cloned().collect::<Vec<_>>()));
    MODEL.with_borrow_mut(|m| m.set_notice_filter(on, apps));
}

/// The notifications' switch and apps on the settings window: those switched
/// on at once, all of them once Windows has listed them (about a second, on a
/// thread of its own). Without the package identity, a warning instead.
fn show_notice_apps(window: &Prefs) {
    window.set_notices_on(CONFIG.with_borrow(|c| c.notifications));
    window.set_notices_identity(IDENTITY.get());
    if !IDENTITY.get() {
        set_notice_rows(window, Vec::new());
        return;
    }
    set_notice_rows(window, notifications::rows(&CONFIG.with_borrow(|c| c.notification_apps.clone()), Vec::new()));
    let Some(weak) = ISLAND.with_borrow(|w| w.clone()) else { return };
    let spawned = std::thread::Builder::new().name("nimbus-notification-apps".into()).spawn(move || {
        let apps = notifications::apps();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_notice_rows(&ui.global::<Prefs>(), notifications::rows(&CONFIG.with_borrow(|c| c.notification_apps.clone()), apps));
        });
    });
    if let Err(err) = spawned {
        log::line(format!("notifications: no thread for the list of apps: {err}"));
    }
}

fn set_notice_rows(window: &Prefs, rows: Vec<notifications::Row>) {
    let on = CONFIG.with_borrow(|c| c.notification_apps.clone());
    let apps: Vec<NoticeApp> = rows
        .iter()
        .map(|r| NoticeApp {
            name: r.name.as_str().into(),
            logo: r.logo.as_ref().map(logo_image).unwrap_or_default(),
            on: r.ids.iter().any(|id| on.contains_key(id)),
        })
        .collect();
    NOTICE_IDS.set(rows.into_iter().map(|r| (r.name, r.ids)).collect());
    window.set_notice_apps(ModelRc::new(VecModel::from(apps)));
}

/// The shortcuts' keys and whether another app holds them, on the settings window.
fn show_shortcuts(window: &Prefs) {
    CONFIG.with_borrow(|c| {
        window.set_note_keys(c.note_key.label().into());
        window.set_dnd_keys(c.dnd_key.label().into());
        window.set_search_keys(c.search_key.label().into());
    });
    let [note, dnd, search] = TAKEN.get();
    window.set_note_taken(note);
    window.set_dnd_taken(dnd);
    window.set_search_taken(search);
}

/// The shortcuts as the settings have them, for the shortcuts' thread.
fn bindings() -> Vec<(hotkeys::Key, Option<hotkeys::Combo>)> {
    CONFIG.with_borrow(|c| {
        vec![
            (hotkeys::Key::Note, Some(c.note_key)),
            (hotkeys::Key::DoNotDisturb, Some(c.dnd_key)),
            (hotkeys::Key::Search, Some(c.search_key)),
        ]
    })
}

/// "Einstellungen" in the tray, a double-click on its icon, or the gear:
/// the island opens on the settings, read anew. The gear closes them again.
fn show_settings(ui: &Island, toggle: bool) {
    if MODEL.with_borrow(|m| m.settings_open()) {
        if toggle {
            close_settings(ui);
        }
        return;
    }
    let window = ui.global::<Prefs>();
    window.set_autostart(settings::autostart());
    window.set_agents_note("".into());
    show_agents(&window);
    show_notice_apps(&window);
    // The gear's blue dot leads to the update.
    if UPDATE.with_borrow(|u| *u == UpdateState::Available) {
        window.set_page(5);
    }
    // Closed, they show the overview, not do not disturb's card again.
    DND_CARD.set(Some(false));
    act(ui, |m, _| {
        m.open_settings();
        vec![]
    });
}

/// The introduction (issue #16): on the first start, and from "Zeigen" in
/// the settings. The agents' card only when one of them is on this machine.
fn show_intro(ui: &Island) {
    let mut cards = vec![0, 1, 2, 3, 4];
    if agents::ALL.iter().any(|a| a.found()) {
        cards.push(5);
    }
    cards.push(6);
    INTRO_CARDS.set(cards);
    INTRO_AT.set(0);
    let keys = CONFIG.with_borrow(|c| c.search_key.label());
    ui.set_intro_key_text(keys.clone().into());
    let keys: Vec<slint::SharedString> = keys.split(" + ").map(Into::into).collect();
    ui.set_intro_keys(ModelRc::new(VecModel::from(keys)));
    if MODEL.with_borrow(|m| m.settings_open()) {
        PREVIEW.set(None);
        ui.global::<Prefs>().set_preview_open(false);
    }
    DND_CARD.set(Some(false));
    log::line("introduction shown");
    show_intro_card(ui);
    act(ui, |m, _| {
        m.open_intro();
        vec![]
    });
}

fn show_intro_card(ui: &Island) {
    let at = INTRO_AT.get();
    INTRO_CARDS.with_borrow(|cards| {
        ui.set_intro_count(cards.len() as i32);
        ui.set_intro_card(cards.get(at).copied().unwrap_or(0));
    });
    ui.set_intro_at(at as i32);
    ui.set_intro_time(clock::now(CLOCK24.get()).0.into());
}

/// "Weiter", and "Fertig" on the last card.
fn intro_next(ui: &Island) {
    let at = INTRO_AT.get() + 1;
    if at >= INTRO_CARDS.with_borrow(Vec::len) {
        end_intro(ui);
    } else {
        INTRO_AT.set(at);
        show_intro_card(ui);
    }
}

/// Finished, skipped or clicked away: it does not come back by itself.
fn end_intro(ui: &Island) {
    act(ui, |m, now| {
        m.close_intro(now);
        vec![]
    });
}

fn close_settings(ui: &Island) {
    PREVIEW.set(None);
    ui.global::<Prefs>().set_preview_open(false);
    act(ui, |m, now| {
        m.close_settings(now);
        vec![]
    });
}

/// The calendar fetched anew from its link (calendar.rs) on a thread of its
/// own; the last appointments stay while it fails.
fn fetch_calendar(ui: &Island) {
    let link = CONFIG.with_borrow(|c| c.calendar.clone());
    let asked = CAL_ASKED.get().wrapping_add(1);
    CAL_ASKED.set(asked);
    if link.is_empty() {
        CAL_LOADING.set(false);
        APPOINTMENTS.with_borrow_mut(Vec::clear);
        show_calendar(ui);
        return;
    }
    CAL_LOADING.set(true);
    show_calendar(ui);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let host = calendar::host(&link);
        let now = calendar::now();
        let got = calendar::fetch(&link).map(|text| {
            let mut zones = calendar::WindowsZones::default();
            let (list, shape) =
                calendar::appointments(&text, now - 86_400, now + 2 * 86_400, &mut |zone, wall| zones.utc(zone, wall));
            log::line(format!(
                "calendar from {host}: {} events, {} series ({} left out), zones {:?}, unknown zones {:?}, {} appointments around now",
                shape.events,
                shape.series,
                shape.skipped,
                shape.zones,
                zones.unknown,
                list.len()
            ));
            list
        });
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if CAL_ASKED.get() != asked {
                return;
            }
            CAL_LOADING.set(false);
            match got {
                Ok(list) => {
                    APPOINTMENTS.set(list);
                    CAL_ERROR.set(None);
                }
                Err(err) => {
                    log::line(format!("calendar from {host}: {err}"));
                    CAL_ERROR.set(Some(if err == calendar::NOT_A_CALENDAR { "Kein Kalender unter dem Link" } else { "Nicht erreichbar" }));
                }
            }
            show_calendar(&ui);
        });
    });
}

/// The appointments where they show: the folded island's line ten minutes
/// before one, the open island's next two today, and the settings' row.
fn show_calendar(ui: &Island) {
    let now = calendar::now();
    let today = calendar::local(now).day;
    let (line, agenda, left) = APPOINTMENTS.with_borrow(|list| {
        let line = calendar::soon(list, now).map(|(a, minutes)| match minutes {
            // The folded island is narrow: the title gives way to the minutes.
            0 => format!("{} · jetzt", calendar::short_title(&a.title, 12)),
            m => format!("{} · in {m} min", calendar::short_title(&a.title, 12)),
        });
        let today: Vec<&calendar::Appointment> =
            calendar::ahead(list, now).filter(|a| calendar::local(a.start).day == today).collect();
        let agenda: Vec<AgendaItem> = today
            .iter()
            .take(2)
            .map(|a| {
                let at = calendar::local(a.start);
                AgendaItem {
                    time: format!("{:02}:{:02}", at.second / 3600, at.second / 60 % 60).into(),
                    title: calendar::short_title(&a.title, 60).into(),
                }
            })
            .collect();
        (line, agenda, today.len())
    });
    act(ui, |m, now| {
        m.set_appointment(line, now);
        vec![]
    });
    ui.set_agenda(ModelRc::new(VecModel::from(agenda)));
    let prefs = ui.global::<Prefs>();
    let host = CONFIG.with_borrow(|c| if c.calendar.is_empty() { String::new() } else { calendar::host(&c.calendar) });
    let error = CAL_ERROR.get();
    prefs.set_calendar_failed(error.is_some());
    prefs.set_calendar_host(host.as_str().into());
    let note = match (error, host.is_empty(), CAL_LOADING.get(), left) {
        (Some(error), ..) => error.to_string(),
        (None, true, ..) => String::new(),
        (None, false, true, _) => "Wird geladen ...".into(),
        (None, false, false, 0) => "Heute keine Termine mehr".into(),
        (None, false, false, 1) => "Heute noch 1 Termin".into(),
        (None, false, false, n) => format!("Heute noch {n} Termine"),
    };
    prefs.set_calendar_note(note.into());
}

/// Shows the time, and the date for the open idle island, and wakes again
/// just after the next minute begins.
fn tick_clock(ui: &Island) {
    let (time, next) = clock::now(CLOCK24.get());
    TIME.set(time);
    ui.set_today(clock::today().into());
    show_calendar(ui);
    show_middle(ui, motion_effects());
    let weak = ui.as_weak();
    CLOCK.with(|t| {
        t.start(TimerMode::SingleShot, next, move || {
            if let Some(ui) = weak.upgrade() {
                tick_clock(&ui);
            }
        })
    });
}

/// The folded island's middle as the model and the clock have it: a change
/// there on screen starts its motion (middle.rs) while Windows' motion
/// `effects` are on.
fn show_middle(ui: &Island, effects: bool) {
    let now = Instant::now();
    let (folded, shown) = MODEL.with_borrow(|m| (m.folded(now), m.view() == state::View::Compact));
    let content = match folded {
        state::Folded::Dnd(minutes) => middle::Content::Dnd(minutes.map(|m| format!("{m} min")).unwrap_or_default()),
        state::Folded::Power(power) => middle::Content::Power(power),
        // What was missed, white as a calm session's line.
        state::Folded::Back(line) => middle::Content::Session(state::Orb::Idle, line),
        state::Folded::Session(orb, line) => middle::Content::Session(orb, line),
        state::Folded::Appointment(line) => middle::Content::Appointment(line),
        state::Folded::Song(song) => middle::Content::Song(song),
        state::Folded::Clock => middle::Content::Clock(TIME.with_borrow(|t| t.clone())),
    };
    // Without motion effects a change there is at once, as off screen.
    let moves = shown && effects;
    MIDDLE.with_borrow_mut(|m| m.show(content, moves, now));
    draw_middle(ui);
}

/// Draws the middle where its motion stands, every 16 ms until it rests.
fn draw_middle(ui: &Island) {
    let frame = MIDDLE.with_borrow_mut(|m| m.frame(Instant::now()));
    CELLS.with(|[now, gone]| {
        ui.set_mid_now(middle_layer(&frame.now, now));
        if let Some(leaving) = &frame.leaving {
            ui.set_mid_gone(middle_layer(leaving, gone));
        }
    });
    ui.set_mid_leaving(frame.leaving.is_some());
    ui.set_mid_sliding(frame.sliding);
    MOTION.with(|t| {
        if !frame.moving {
            t.stop();
        } else if !t.running() {
            let weak = ui.as_weak();
            t.start(TimerMode::Repeated, Duration::from_millis(16), move || {
                if let Some(ui) = weak.upgrade() {
                    draw_middle(&ui);
                }
            });
        }
    });
}

/// Where island.slint wants the island's size and corners and the orb.
fn shape_targets(ui: &Island) -> [f32; 6] {
    [ui.get_island_w_to(), ui.get_island_h_to(), ui.get_island_r_to(), ui.get_orb_x_to(), ui.get_orb_y_to(), ui.get_orb_w_to()]
}

/// A target changed: the shape heads there, at once without motion effects
/// (as the last apply read them). Each target has its own `changed`, so after
/// the first call of one change the others find nothing new to draw.
fn follow_shape(ui: &Island) {
    let mut to = shape_targets(ui);
    let still = ui.get_reduce_motion();
    // The orb behind a card (the note, do not disturb's, a notification's)
    // stays as it was, and comes back into the open island already at its
    // new place and size: it grew and shrank as it faded (the owner,
    // 2026-11-16). Folding, it springs as ever.
    let hidden = ui.get_orb_hidden();
    let back = ORB_HIDDEN.replace(hidden) && !hidden && ui.get_open();
    let moved = SHAPE.with_borrow_mut(|s| {
        if still {
            s.set(to);
            return true;
        }
        if hidden {
            to[3..].copy_from_slice(&s.targets()[3..]);
        }
        let moved = s.aim(to, Instant::now());
        if back {
            s.place_orb([to[3], to[4], to[5]]);
        }
        moved || back
    });
    if moved {
        draw_shape(ui);
    }
}

/// Draws the shape where it stands, every 16 ms until it rests.
fn draw_shape(ui: &Island) {
    let ([w, h, r, x, y, d], moving) = SHAPE.with_borrow_mut(|s| s.frame(Instant::now()));
    ui.set_island_w(w);
    ui.set_island_h(h);
    ui.set_island_r(r);
    ui.set_orb_x(x);
    ui.set_orb_y(y);
    ui.set_orb_w(d);
    SHAPE_FRAMES.with(|t| {
        if !moving {
            t.stop();
        } else if !t.running() {
            let weak = ui.as_weak();
            t.start(TimerMode::Repeated, Duration::from_millis(16), move || {
                if let Some(ui) = weak.upgrade() {
                    draw_shape(&ui);
                }
            });
        }
    });
}

/// While Spotify plays and the island is folded on screen, its bars follow
/// the music, 15 times a second: each frame costs about 2 ms (measured
/// 2026-11-18), so half a px steps, and nothing is set that did not change,
/// so silence draws nothing. Nothing moves while the owner is away: the orb
/// sleeps, nobody looks. Without motion effects the bars stand at 6, 10, 8,
/// 12 px. (The orb's ring swelled with the music too until the owner saw
/// none of it beside the bars, 2026-11-19.)
fn show_music(ui: &Island, folded: bool, effects: bool) {
    let (playing, away) = MODEL.with_borrow(|m| (m.music_wide(), m.away()));
    MUSIC.with(|t| {
        if !(playing && folded && effects && !away) {
            t.stop();
            LISTENER.set(None);
            set_bars(ui, if effects { [4.0; 4] } else { [6.0, 10.0, 8.0, 12.0] });
            return;
        }
        if t.running() {
            return;
        }
        LISTENER.set(Some(meter::Listener::start()));
        let start = Instant::now();
        let mut shown = [4.0f32; 4];
        let weak = ui.as_weak();
        t.start(TimerMode::Repeated, Duration::from_millis(66), move || {
            let Some(ui) = weak.upgrade() else { return };
            let level = LISTENER.with_borrow(|l| l.as_ref().map_or(0.0, |l| l.level()));
            let to = meter::bars(level, start.elapsed().as_secs_f32());
            let next: [f32; 4] = std::array::from_fn(|i| motion::settle(shown[i], to[i], 0.5));
            if next != shown {
                shown = next;
                set_bars(&ui, shown);
            }
        });
    });
}

fn set_bars(ui: &Island, [a, b, c, d]: [f32; 4]) {
    ui.set_bar_0(a);
    ui.set_bar_1(b);
    ui.set_bar_2(c);
    ui.set_bar_3(d);
}

/// One layer of the middle for the island, its clock's cells put into `cells`
/// row by row: a row that did not change keeps its items.
fn middle_layer(layer: &middle::Layer, cells: &VecModel<ClockCell>) -> MiddleLayer {
    use slint::Model;
    let rows: Vec<ClockCell> = layer
        .cells
        .iter()
        .map(|c| ClockCell { text: c.text.as_str().into(), old: c.old.as_str().into(), digit: c.digit, turn: c.turn })
        .collect();
    if cells.row_count() != rows.len() {
        cells.set_vec(rows);
    } else {
        for (i, row) in rows.into_iter().enumerate() {
            if cells.row_data(i).as_ref() != Some(&row) {
                cells.set_row_data(i, row);
            }
        }
    }
    let (kind, text, orb) = match &layer.content {
        middle::Content::Clock(_) => (MiddleKind::Clock, String::new(), state::Orb::Idle),
        middle::Content::Session(orb, line) => (MiddleKind::Session, line.clone(), *orb),
        middle::Content::Song(song) => (MiddleKind::Song, song.clone(), state::Orb::Idle),
        middle::Content::Dnd(left) => (MiddleKind::Dnd, left.clone(), state::Orb::Idle),
        middle::Content::Appointment(line) => (MiddleKind::Appointment, line.clone(), state::Orb::Idle),
        middle::Content::Power(power) => {
            let (text, orb) = power_line(*power);
            (MiddleKind::Power, text, orb)
        }
    };
    let level = match &layer.content {
        middle::Content::Power(
            state::Power::Charging(p) | state::Power::Plugged(p) | state::Power::Battery(p) | state::Power::Saver(p),
        ) => f32::from(*p) / 100.0,
        _ => 0.0,
    };
    MiddleLayer { kind, text: text.into(), state: orb_state(orb), level, dx: layer.dx, opacity: layer.opacity }
}

/// The power line's words, and its colour as a session state's: charging
/// green, the energy saver amber, the rest white.
fn power_line(power: state::Power) -> (String, state::Orb) {
    match power {
        state::Power::Charging(p) => (format!("Lädt · {p} %"), state::Orb::Finished),
        state::Power::Plugged(p) => (format!("Netzteil · {p} %"), state::Orb::Idle),
        state::Power::Battery(p) => (format!("Akku · {p} %"), state::Orb::Idle),
        state::Power::Saver(p) => (format!("Energiesparmodus · {p} %"), state::Orb::Waiting),
    }
}

fn orb_state(orb: state::Orb) -> OrbState {
    match orb {
        state::Orb::Idle => OrbState::Idle,
        state::Orb::Finished => OrbState::Finished,
        state::Orb::Working => OrbState::Working,
        state::Orb::Error => OrbState::Error,
        state::Orb::Waiting => OrbState::Waiting,
    }
}

/// What the open island's card place shows, or would show while the island is
/// folded or hidden, as island.slint picks it: the note, Claude's card, a
/// notification, do not disturb, else the overview.
fn card_place() -> motion::Place {
    MODEL.with_borrow(|m| {
        if m.note_open() {
            motion::Place::Note
        } else if let Some(card) = m.card() {
            match &card.ask {
                state::Ask::Approval(_) => motion::Place::Permission,
                state::Ask::Questions { index, .. } => motion::Place::Question(*index),
            }
        } else if let Some(shown) = m.notice() {
            motion::Place::Notice(shown.more)
        } else if dnd_card() {
            motion::Place::DoNotDisturb
        } else {
            motion::Place::Overview
        }
    })
}

/// Do not disturb's card is up on the open island, unless something before
/// it in the card place covers it.
fn dnd_card() -> bool {
    DND_CARD.get().unwrap_or_else(|| MODEL.with_borrow(|m| m.dnd() != state::Dnd::Off))
}

/// Esc on the open island: one step back to Nimbus' overview. The note
/// closes, or do not disturb's card goes (do not disturb stays as it is);
/// a card of Claude's or a notification stays.
fn step_back(ui: &Island) {
    if MODEL.with_borrow(|m| m.settings_open()) {
        let prefs = ui.global::<Prefs>();
        if prefs.get_recording() != 0 {
            prefs.invoke_cancel_record();
        } else if prefs.get_preview_open() {
            prefs.invoke_preview_cancel();
        } else {
            close_settings(ui);
        }
        return;
    }
    match card_place() {
        motion::Place::Note => toggle_note(ui),
        motion::Place::DoNotDisturb => {
            DND_CARD.set(Some(false));
            apply(ui);
        }
        _ => {}
    }
}

/// The card going: its picture, and where it stood in the island and how
/// tall it was (a question card grows), to fade it out right there.
struct Ghost {
    picture: Image,
    y: f32,
    width: f32,
    height: f32,
}

/// A picture of the card place as it stands, without the orb: the window
/// drawn once more, cut to the card where it stands and as large as it is
/// (`card-spot` in island.slint).
fn card_picture(ui: &Island) -> Option<Ghost> {
    ui.set_picturing(true);
    let shot = ui.window().take_snapshot();
    ui.set_picturing(false);
    let shot = shot.ok()?;
    let scale = ui.window().scale_factor();
    let at = ui.get_card_at();
    let (x, y) = ((at.x * scale).round(), (at.y * scale).round());
    let (w, h) = ((ui.get_card_w() * scale).round() as u32, (ui.get_card_h() * scale).round() as u32);
    if w == 0 || h == 0 || x < 0.0 || y < 0.0 || x as u32 + w > shot.width() || y as u32 + h > shot.height() {
        return None;
    }
    let (x, y, stride) = (x as usize, y as usize, shot.width() as usize);
    let src = shot.as_slice();
    let mut picture = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    for (row, line) in picture.make_mut_slice().chunks_mut(w as usize).enumerate() {
        let from = (y + row) * stride + x;
        for (out, p) in line.iter_mut().zip(&src[from..from + w as usize]) {
            *out = Rgba8Pixel { a: 255, ..*p };
        }
    }
    Some(Ghost { picture: Image::from_rgba8(picture), y: ui.get_card_y(), width: ui.get_card_w(), height: ui.get_card_h() })
}

/// Plays how the card place changes (motion.rs): the card going leaves a
/// picture of itself that fades out, the one coming up slides in. Runs before
/// the island shows anything of the model, so the picture is the card going.
fn move_cards(ui: &Island, effects: bool) {
    let open = MODEL.with_borrow(|m| m.view() == state::View::Open);
    if open && PLACE.with_borrow(|p| p.is_none()) {
        // Opening: do not disturb's card follows do not disturb again. Not on
        // folding, so the open content fades out as it stood.
        DND_CARD.set(None);
    }
    let after = card_place();
    let before = PLACE.replace(open.then(|| after.clone()));
    if !effects {
        return;
    }
    let motion = motion::cards(before.as_ref(), &after, open);
    if let Some(exit) = motion.exit {
        if let Some(ghost) = card_picture(ui) {
            let n = ui.get_ghosts() + 1;
            ui.set_ghost(ghost.picture);
            ui.set_ghost_y(ghost.y);
            ui.set_ghost_w(ghost.width);
            ui.set_ghost_h(ghost.height);
            ui.set_ghost_rise(exit.rise);
            ui.set_ghost_for(exit.ms);
            ui.set_ghosts(n);
            ui.set_ghost_run(n as f32);
            let weak = ui.as_weak();
            GHOST.with(|t| {
                t.start(TimerMode::SingleShot, Duration::from_millis(exit.ms as u64 + 50), move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_ghost(Image::default());
                    }
                })
            });
        }
    }
    if let Some(entrance) = motion.entrance {
        let n = ui.get_entrances() + 1;
        ui.set_enter_from(entrance.from);
        ui.set_enter_for(entrance.ms);
        ui.set_entrances(n);
        ui.set_enter_run(n as f32);
    }
}

/// Text as Windows draws its own: ClearType's subpixel edges in the order of
/// the screen's subpixels while ClearType is on, else grey edges (the owner,
/// 2026-11-07: Slint's grey ones looked "runterskaliert"). Read at the start;
/// the renderer is patched for it in vendor/ (vendor/README.md).
fn text_edges() {
    use i_slint_renderer_skia::lcd_text::{self, Order};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETFONTSMOOTHING, SPI_GETFONTSMOOTHINGORIENTATION, SPI_GETFONTSMOOTHINGTYPE, SystemParametersInfoW,
    };
    let read = |what| {
        let mut value: u32 = 0;
        let ok = unsafe { SystemParametersInfoW(what, 0, (&mut value as *mut u32).cast(), 0) } != 0;
        ok.then_some(value)
    };
    // FE_FONTSMOOTHINGCLEARTYPE, FE_FONTSMOOTHINGORIENTATIONRGB.
    let cleartype = read(SPI_GETFONTSMOOTHING).is_some_and(|on| on != 0) && read(SPI_GETFONTSMOOTHINGTYPE) == Some(2);
    let order = cleartype.then(|| if read(SPI_GETFONTSMOOTHINGORIENTATION) == Some(0) { Order::Bgr } else { Order::Rgb });
    lcd_text::set(order);
    // With ClearType, its contrast and gamma as well, as DirectWrite has them.
    let tone = order.and_then(|_| directwrite_tone());
    if let Some((contrast, gamma)) = tone {
        lcd_text::set_tone(contrast, gamma);
    }
    let tone = tone.map_or(String::new(), |(contrast, gamma)| format!(", contrast {contrast}, gamma {gamma}"));
    log::line(format!("text edges: {}{tone}", order.map_or("grey".to_string(), |o| format!("ClearType {o:?}"))));
}

/// The text contrast and gamma Windows draws ClearType text with: DirectWrite's
/// default rendering parameters (the ClearType tuner's values, 0.5 and 1.8
/// where it never ran).
fn directwrite_tone() -> Option<(f32, f32)> {
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory};
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let params = factory.CreateRenderingParams().ok()?;
        Some((params.GetEnhancedContrast(), params.GetGamma()))
    }
}

/// The island on top of every window, as a topmost window should be. Windows
/// pushed it under ordinary windows now and then (the owner, 2026-12-03:
/// "verschwindet unter Apps"; its topmost flag stayed set while it stood under
/// Teams, Word and the browsers), so it takes its place again whenever
/// another app comes to the front, and as it reveals itself: an event of
/// Windows, no timer. Not while a game, a full-screen video or a
/// presentation is in front, which the island leaves alone. The search bar
/// goes back just behind it.
fn keep_on_top() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos,
    };
    let hwnd = HWND.get() as windows_sys::Win32::Foundation::HWND;
    if hwnd.is_null() || game_in_front() {
        return;
    }
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
    search::behind_island();
}

/// Another app's window came to the front (Nimbus' own are skipped).
fn watch_foreground() {
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    };
    unsafe extern "system" fn changed(
        _: HWINEVENTHOOK,
        _: u32,
        _: windows_sys::Win32::Foundation::HWND,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        keep_on_top();
    }
    // A window to the front, and one back from the taskbar: two hooks, since
    // the events between those two (clicks, menus, moves) are none of ours.
    for event in [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND] {
        let hook = unsafe {
            SetWinEventHook(
                event,
                event,
                std::ptr::null_mut(),
                Some(changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_null() {
            log::line("island: no foreground hook, Windows may push the island under other windows");
        }
    }
}

/// Game mode: a full-screen app is in front, as Windows tells it to hold back
/// its own notifications. That covers games in full screen and in borderless
/// windowed full screen, also full-screen videos and presentations (the
/// owner, 2026-11-15: a game's hidden pointer kept opening the island).
/// Measured with Fortnite in windowed full screen: busy the whole time it was
/// in front; its pointer was hidden only a third of the time and never
/// clipped, so neither of those tells a game.
///
/// Busy alone is not enough: Windows says it while any window anywhere is in
/// full screen, also a Remote Desktop on the second screen behind the
/// Explorer (the owner, 2026-12-04: the island would not open). So the
/// window in front must be that full-screen window itself, on the island's
/// screen; and a Remote Desktop is work, never a game.
fn game_in_front() -> bool {
    use windows_sys::Win32::UI::Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
    match notification_state() {
        Some(QUNS_PRESENTATION_MODE) => true,
        Some(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN) => full_screen_in_front(),
        _ => false,
    }
}

/// Whether this session is locked, from its own lock flag (Windows 8 and
/// later; Windows 7 had it the wrong way round). Unknown counts as unlocked.
fn session_locked() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory, WTSINFOEXW,
        WTSQuerySessionInformationW, WTSSessionInfoEx,
    };
    let mut buffer: windows_sys::core::PWSTR = std::ptr::null_mut();
    let mut bytes = 0u32;
    let read = unsafe {
        WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut buffer, &mut bytes)
    };
    if read == 0 || buffer.is_null() {
        return false;
    }
    let locked = (bytes as usize) >= size_of::<WTSINFOEXW>() && {
        let info = unsafe { &*(buffer as *const WTSINFOEXW) };
        info.Level == 1 && unsafe { info.Data.WTSInfoExLevel1.SessionFlags } as u32 == WTS_SESSIONSTATE_LOCK
    };
    unsafe { WTSFreeMemory(buffer.cast()) };
    locked
}

/// The window in front fills the island's screen and is no Remote Desktop.
fn full_screen_in_front() -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowRect, GetWindowThreadProcessId};
    let front = unsafe { GetForegroundWindow() };
    if front.is_null() || front == unsafe { GetShellWindow() } {
        return false;
    }
    let island = HWND.get() as windows_sys::Win32::Foundation::HWND;
    let screen = unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) };
    if !island.is_null() && screen != unsafe { MonitorFromWindow(island, MONITOR_DEFAULTTONEAREST) } {
        return false;
    }
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..unsafe { std::mem::zeroed() } };
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetMonitorInfoW(screen, &mut info) } == 0 || unsafe { GetWindowRect(front, &mut rect) } == 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(front, &mut pid) };
    let exe = capture::exe_path(pid).unwrap_or_default();
    let m = info.rcMonitor;
    covers([rect.left, rect.top, rect.right, rect.bottom], [m.left, m.top, m.right, m.bottom]) && !remote_desktop(&exe)
}

/// A window's rectangle covers the whole screen's (left, top, right, bottom).
fn covers(window: [i32; 4], screen: [i32; 4]) -> bool {
    window[0] <= screen[0] && window[1] <= screen[1] && window[2] >= screen[2] && window[3] >= screen[3]
}

/// Remote Desktop's clients: the classic one and the Windows App's.
fn remote_desktop(exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    matches!(name.as_str(), "mstsc.exe" | "msrdc.exe")
}

/// What Windows says of the user's state for notifications (QUNS_*), for
/// game mode and its log line.
fn notification_state() -> Option<i32> {
    use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;
    let mut state = 0;
    (unsafe { SHQueryUserNotificationState(&mut state) } >= 0).then_some(state)
}

/// Windows' "Animationseffekte" (Settings, Accessibility, Visual effects):
/// off, nothing on the island moves (board "Nimbus · Bewegung, verfeinert", 8).
/// Read once at every apply (and by the clock each minute), so a change there
/// counts from the next one; the shape reads it back from `reduce-motion`.
fn motion_effects() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut on: i32 = 1;
    let read = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
    read == 0 || on != 0
}

/// Shows the model on the island and arms the timer for its next deadline.
fn apply(ui: &Island) {
    let effects = motion_effects();
    ui.set_reduce_motion(!effects);
    ui.global::<Motion>().set_still(!effects);
    move_cards(ui, effects);
    sync_note(ui);
    let (orb, view, due, folded) = MODEL.with_borrow(|m| (m.orb(), m.view(), m.next_deadline(), m.folded(Instant::now())));
    // The island opens for a card or the note: the search bar goes.
    if view == state::View::Open && search::is_up() {
        search::put_away(ui);
    }
    ui.set_state(FIXED.get().unwrap_or(orb_state(orb)));
    if motion::ticks(LAST_ORB.replace(orb), orb) && FIXED.get().is_none() && effects {
        let n = ui.get_orb_ticks() + 1;
        ui.set_orb_ticks(n);
        ui.set_orb_tick_run(n as f32);
    }
    ui.set_dnd(matches!(folded, state::Folded::Dnd(_)));
    ui.set_dnd_shown(dnd_card());
    if let state::Folded::Dnd(minutes) = &folded {
        ui.set_dnd_left(minutes.map(|m| format!("{m} min")).unwrap_or_default().into());
    }
    show_middle(ui, effects);
    MODEL.with_borrow(|m| {
        // The camera's green dot and the microphone's orange one.
        let capture = m.capture();
        ui.set_cam(!capture.cam.is_empty());
        ui.set_mic(!capture.mic.is_empty());
        ui.set_capture_label(capture_label(capture).into());
        // In a call the orb at rest wears the dot's colour, the camera's
        // first, and ticks once as the call starts.
        let call = !capture.cam.is_empty() || !capture.mic.is_empty();
        ui.set_rest_color(if !capture.cam.is_empty() {
            slint::Color::from_rgb_u8(0x30, 0xd1, 0x58)
        } else if call {
            slint::Color::from_rgb_u8(0xff, 0x9f, 0x0a)
        } else {
            slint::Color::from_rgb_u8(0xf5, 0xf6, 0xf8)
        });
        if !LAST_CALL.replace(call) && call && orb == state::Orb::Idle && effects {
            let n = ui.get_orb_ticks() + 1;
            ui.set_orb_ticks(n);
            ui.set_orb_tick_run(n as f32);
        }
        // A glance for each notification without a card.
        if LAST_GLANCES.replace(m.glances()) != m.glances() && effects {
            let n = ui.get_glances() + 1;
            ui.set_glances(n);
            ui.set_glance_run(n as f32);
        }
        // Asleep while the owner is away; back, it wakes with a tick.
        if LAST_AWAY.replace(m.away()) && !m.away() && orb == state::Orb::Idle && effects {
            let n = ui.get_orb_ticks() + 1;
            ui.set_orb_ticks(n);
            ui.set_orb_tick_run(n as f32);
        }
        ui.set_asleep(m.away());
        ui.set_music_wide(m.music_wide());
        ui.set_music(m.song().is_some());
        if let Some(song) = m.song() {
            ui.set_song_title(song.title.as_str().into());
            ui.set_song_artist(song.artist.as_str().into());
            ui.set_playing(shown_playing(song.playing));
        }
    });
    // "Alles ruhig": nothing in the card place, no session. The open island
    // is shorter then, also after a taller card went (the pointer poll keeps
    // the space it left).
    let quiet = card_place() == motion::Place::Overview && MODEL.with_borrow(|m| m.overview().is_none());
    ui.set_calm(quiet);
    ui.set_open(view == state::View::Open);
    show_progress(ui);
    ui.set_shown(view != state::View::Hidden);
    // Coming back on screen, on top of everything again.
    if LAST_VIEW.replace(Some(view)) != Some(view) && view != state::View::Hidden {
        keep_on_top();
    }
    show_music(ui, view == state::View::Compact, effects);
    MODEL.with_borrow(|m| {
        show_card(ui, m.card(), m.notice());
        show_overview(ui, m.overview());
    });
    // The bar under a notification's card drains while its close time runs.
    let draining = MODEL.with_borrow(|m| m.notice_until().is_some());
    ui.set_notice_left(MODEL.with_borrow(|m| m.notice_left(Instant::now())));
    BAR.with(|t| {
        if !draining {
            t.stop();
        } else if !t.running() {
            let weak = ui.as_weak();
            t.start(TimerMode::Repeated, Duration::from_millis(16), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_notice_left(MODEL.with_borrow(|m| m.notice_left(Instant::now())));
                }
            });
        }
    });
    WAKE.with(|t| match due {
        Some(at) => {
            let weak = ui.as_weak();
            t.start(TimerMode::SingleShot, at.saturating_duration_since(Instant::now()), move || {
                let Some(ui) = weak.upgrade() else { return };
                MODEL.with_borrow_mut(|m| m.tick(Instant::now()));
                apply(&ui);
            });
        }
        None => t.stop(),
    });
}

/// The open island without a card, as the board "Nimbus · Übersicht" (A) has it.
fn show_overview(ui: &Island, overview: Option<state::Overview>) {
    let Some(o) = overview else {
        ui.set_ov_who("".into());
        ui.set_ov_other("".into());
        return;
    };
    ui.set_ov_who(format!("{} · {}", o.agent, o.project).into());
    ui.set_ov_heading(o.heading.into());
    ui.set_ov_state(orb_state(o.orb));
    ui.set_ov_older1(o.older.first().cloned().unwrap_or_default().into());
    ui.set_ov_older2(o.older.get(1).cloned().unwrap_or_default().into());
    ui.set_ov_last(o.last.into());
    let (other_state, mut other) = o.others.first().cloned().unwrap_or((state::Orb::Idle, String::new()));
    if o.others.len() > 1 {
        other += &format!(" · +{}", o.others.len() - 1);
    }
    ui.set_ov_other(other.into());
    ui.set_ov_other_state(orb_state(other_state));
}

/// A Windows notification's card (board "Nimbus · Benachrichtigungen", A).
fn show_notice(ui: &Island, shown: Option<&state::ShownNotice>) {
    let Some(shown) = shown else {
        ui.set_card(CardKind::None);
        return;
    };
    let n = &shown.notice;
    ui.set_card(CardKind::Notice);
    ui.set_notice_logo(LOGOS.with_borrow(|l| l.get(&n.app_id).cloned()).unwrap_or_default());
    ui.set_notice_app(format!("{} · gerade eben", n.app).into());
    ui.set_notice_more(if shown.more > 0 { format!("+{}", shown.more) } else { String::new() }.into());
    ui.set_notice_title(n.title.as_str().into());
    ui.set_notice_body(n.body.as_str().into());
    let (no, yes) = match &n.action {
        Some(state::NoticeAction::Open(_)) => ("Verwerfen", "Öffnen"),
        Some(state::NoticeAction::Update(_)) => ("Später", "Aktualisieren"),
        None => ("", ""),
    };
    ui.set_notice_file(n.action.is_some());
    ui.set_notice_no(no.into());
    ui.set_notice_yes(yes.into());
}

/// The card's lines and answers, as the cards board on the mockup canvas has
/// them; without one, a notification's.
fn show_card(ui: &Island, card: Option<&state::Card>, notice: Option<&state::ShownNotice>) {
    let Some(card) = card else {
        show_notice(ui, notice);
        return;
    };
    let from = format!("{} · {}", card.agent, card.project);
    match &card.ask {
        state::Ask::Approval(target) => {
            let asker = if card.agent == "Codex" { "Codex" } else { "Claude" };
            ui.set_card(CardKind::Approval);
            ui.set_who(from.into());
            ui.set_heading(format!("Darf {asker} das ausführen?").into());
            ui.set_detail(one_line(target).into());
        }
        state::Ask::Questions { list, index, picked, .. } => {
            let question = &list[*index];
            let mut who = format!("{from} · fragt");
            if list.len() > 1 {
                who += &format!(" ({} von {})", index + 1, list.len());
            }
            if question.multi {
                who += " · mehrere möglich";
            }
            let answers: Vec<Answer> = question
                .options
                .iter()
                .zip(picked)
                .map(|(label, on)| Answer { label: label.as_str().into(), picked: *on })
                .collect();
            ui.set_card(CardKind::Question);
            ui.set_who(who.into());
            ui.set_heading(question.text.as_str().into());
            ui.set_answers(ModelRc::new(VecModel::from(answers)));
            ui.set_multi(question.multi);
            ui.set_any_picked(picked.iter().any(|on| *on));
        }
    }
}

/// Tells the relay pipe what the island decided.
fn send(replies: Vec<state::Reply>) {
    for reply in replies {
        match reply {
            state::Reply::Ack(id) => pipe::acknowledge(&id),
            state::Reply::Decline(id) => pipe::decline(&id),
            state::Reply::Decide(id, decision) => pipe::answer(&id, decision),
            state::Reply::Answer(id, answers) => pipe::answer_question(&id, &answers),
        }
    }
}

/// Runs one change on the model, shows it, then tells the relay: a card is on
/// screen before its request is acknowledged.
fn act(ui: &Island, change: impl FnOnce(&mut state::Model, Instant) -> Vec<state::Reply>) {
    let replies = MODEL.with_borrow_mut(|m| change(m, Instant::now()));
    apply(ui);
    send(replies);
}

/// Each agent process a session runs in gets a thread that waits for its end
/// (the owner, 2026-12-04: closed sessions stayed in the island until Nimbus
/// restarted, as a closed window sends no SessionEnd). No polling: the thread
/// sleeps in WaitForSingleObject.
fn watch_agents(ui: &Island) {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError};
    use windows_sys::Win32::System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    for pid in MODEL.with_borrow(|m| m.agent_pids()) {
        if !WATCHED.with_borrow_mut(|w| w.insert(pid)) {
            continue;
        }
        let weak = ui.as_weak();
        let gone = move || {
            let _ = weak.upgrade_in_event_loop(move |ui| {
                WATCHED.with_borrow_mut(|w| w.remove(&pid));
                act(&ui, |m, now| {
                    m.agent_gone(pid, now);
                    vec![]
                });
            });
        };
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if process.is_null() {
            // Already gone; any other refusal leaves the session as it was.
            if unsafe { GetLastError() } == ERROR_INVALID_PARAMETER {
                gone();
            }
            continue;
        }
        let handle = process as isize;
        let spawned = std::thread::Builder::new().name("nimbus-agent-watch".into()).spawn(move || {
            let process = handle as windows_sys::Win32::Foundation::HANDLE;
            unsafe {
                WaitForSingleObject(process, INFINITE);
                CloseHandle(process);
            }
            gone();
        });
        if let Err(err) = spawned {
            log::line(format!("agents: no watch thread for {pid}: {err}"));
        }
    }
}

fn on_hook(ui: &Island, event: pipe::Event) {
    match event {
        pipe::Event::Hook(payload) => {
            act(ui, |m, now| m.on_hook(&payload, now));
            watch_agents(ui);
        }
        pipe::Event::ApprovalGone(id) => act(ui, |m, now| {
            m.approval_gone(&id, now);
            vec![]
        }),
    }
}

/// The card's buttons, each run on the model.
fn wire_card(ui: &Island) {
    fn on(ui: &Island, change: fn(&mut state::Model, Instant) -> Vec<state::Reply>) -> impl Fn() + 'static {
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                act(&ui, change);
            }
        }
    }
    ui.on_allow(on(ui, |m, now| m.decide(true, now)));
    ui.on_deny(on(ui, |m, now| m.decide(false, now)));
    ui.on_done(on(ui, |m, now| m.done(now)));
    ui.on_terminal(on(ui, |m, now| m.to_terminal(now)));
    ui.on_later(on(ui, |m, _| {
        m.later();
        vec![]
    }));
    // A download's card: "Öffnen" opens the file, "Verwerfen" only puts the
    // card away (the file stays).
    for open in [true, false] {
        let weak = ui.as_weak();
        let button = move || {
            let Some(ui) = weak.upgrade() else { return };
            let action = MODEL.with_borrow_mut(|m| m.end_action(open, Instant::now()));
            apply(&ui);
            match action {
                Some(state::NoticeAction::Open(file)) => apps::open(&file),
                Some(state::NoticeAction::Update(_)) => install_update(&ui),
                None => {}
            }
        };
        if open { ui.on_notice_open(button) } else { ui.on_notice_discard(button) }
    }
    let weak = ui.as_weak();
    ui.on_pick(move |option| {
        if let Some(ui) = weak.upgrade() {
            act(&ui, |m, now| m.pick(option as usize, now));
        }
    });
}

fn arg_state(args: &[String]) -> Option<OrbState> {
    match args.iter().position(|a| a == "--state").and_then(|i| args.get(i + 1)).map(String::as_str)? {
        "still" => Some(OrbState::Still),
        "idle" => Some(OrbState::Idle),
        "working" => Some(OrbState::Working),
        "waiting" => Some(OrbState::Waiting),
        "error" => Some(OrbState::Error),
        "finished" => Some(OrbState::Finished),
        _ => None,
    }
}

/// The package identity Windows gives nimbus.exe while the sparse package in
/// app/identity is registered over its folder (scripts/register-identity.ps1).
/// Listening to Windows notifications needs it.
fn package_identity() -> Option<String> {
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    let mut len = 0u32;
    // Asked with no room, it says how much it needs, or that there is no package.
    unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
    if len == 0 {
        return None;
    }
    let mut name = vec![0u16; len as usize];
    if unsafe { GetCurrentPackageFullName(&mut len, name.as_mut_ptr()) } != 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&name[..len as usize - 1]))
}

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().collect();
    // Before anything logs: a Nimbus that never ran here has neither its log
    // nor its settings. Updates and uninstalling keep both.
    let first_start = !log::exists() && !settings::exists();
    // One Nimbus per session: started again, the running one shows itself.
    let Some(first) = instance::claim() else {
        log::line("started again: the running Nimbus shows itself, this one quits");
        return Ok(());
    };
    let identity = package_identity();
    IDENTITY.set(identity.is_some());
    log::line(match identity {
        Some(name) => format!("package identity: {name}"),
        None => "no package identity".to_string(),
    });
    if std::env::var_os("SLINT_BACKEND").is_none() {
        slint::BackendSelector::new().backend_name("winit".into()).renderer_name("skia-software".into()).select()?;
    }
    text_edges();

    let island = Island::new()?;
    FIXED.set(arg_state(&args));
    let pinned_open = args.iter().any(|a| a == "--open");
    if pinned_open {
        MODEL.with_borrow_mut(|m| m.mouse_entered());
    }
    wire_card(&island);
    // The relay the agents' hooks run, beside its folder's other files.
    agents::ensure_relay();
    let loaded = settings::load();
    if first_start {
        // Written now, the introduction comes once, also should the log
        // start afresh later.
        settings::save(&loaded);
    }
    CLOCK24.set(loaded.clock24);
    CONFIG.set(loaded);
    sync_notice_filter();
    CELLS.with(|[now, gone]| {
        island.set_mid_now_cells(ModelRc::from(now.clone()));
        island.set_mid_gone_cells(ModelRc::from(gone.clone()));
    });
    tick_clock(&island);
    // The calendar a little after the start, then every quarter of an hour.
    let weak = island.as_weak();
    Timer::single_shot(Duration::from_secs(5), move || {
        if let Some(ui) = weak.upgrade() {
            fetch_calendar(&ui);
        }
    });
    let weak = island.as_weak();
    CAL_TIMER.with(|t| {
        t.start(TimerMode::Repeated, Duration::from_secs(15 * 60), move || {
            if let Some(ui) = weak.upgrade() {
                fetch_calendar(&ui);
            }
        })
    });
    if first_start {
        // A moment after the start, once Windows has settled.
        let weak = island.as_weak();
        Timer::single_shot(Duration::from_secs(2), move || {
            if let Some(ui) = weak.upgrade() {
                show_intro(&ui);
            }
        });
    }
    island.on_intro_next({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                intro_next(&ui);
            }
        }
    });
    island.on_intro_skip({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                end_intro(&ui);
            }
        }
    });
    let weak_tray = island.as_weak();
    tray::start(move |action| {
        let _ = weak_tray.upgrade_in_event_loop(move |ui| match action {
            tray::Action::Settings => show_settings(&ui, false),
            tray::Action::Quit => {
                // A note still open keeps what was typed last.
                if NOTE_KEYS.get() {
                    save_note(&ui);
                }
                tray::remove();
                let _ = slint::quit_event_loop();
            }
        });
    });
    island.on_dnd_for({
        let weak = island.as_weak();
        move |minutes| {
            let Some(ui) = weak.upgrade() else { return };
            act(&ui, |m, now| {
                let dnd = match minutes {
                    0 => state::Dnd::Endless,
                    n => state::Dnd::Until(now + Duration::from_secs(n as u64 * 60)),
                };
                m.set_dnd(dnd, now)
            });
        }
    });
    island.on_dnd_off({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                act(&ui, |m, now| m.set_dnd(state::Dnd::Off, now));
            }
        }
    });
    island.on_dnd_pick({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                DND_CARD.set(Some(!dnd_card()));
                apply(&ui);
            }
        }
    });
    let weak_keys = island.as_weak();
    hotkeys::start(bindings(), move |event| {
        let _ = weak_keys.upgrade_in_event_loop(move |ui| match event {
            hotkeys::Event::Pressed(hotkeys::Key::DoNotDisturb) => act(&ui, |m, now| m.toggle_dnd(now)),
            hotkeys::Event::Pressed(hotkeys::Key::Note) => toggle_note(&ui),
            hotkeys::Event::Escape => step_back(&ui),
            hotkeys::Event::Pressed(hotkeys::Key::Search) => search::toggle(&ui),
            hotkeys::Event::EscapeHeld(held) => ESC_HELD.set(held),
            hotkeys::Event::Registered(key, ok) => {
                let mut taken = TAKEN.get();
                taken[match key {
                    hotkeys::Key::Note => 0,
                    hotkeys::Key::DoNotDisturb => 1,
                    hotkeys::Key::Search => 2,
                }] = !ok;
                TAKEN.set(taken);
                with_prefs(show_shortcuts);
            }
        });
    });
    match note::read() {
        Some(text) => island.set_note_text(text.into()),
        None => island.set_note_readonly(true),
    }
    // The gear at the top right: the settings in the island, as from the tray.
    island.on_settings_open({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                show_settings(&ui, true);
            }
        }
    });
    island.on_settings_close({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                close_settings(&ui);
            }
        }
    });
    island.on_note_toggle({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                toggle_note(&ui);
            }
        }
    });
    island.on_note_edited({
        let weak = island.as_weak();
        move || {
            let weak = weak.clone();
            NOTE_SAVE.with(|t| {
                t.start(TimerMode::SingleShot, Duration::from_millis(500), move || {
                    if let Some(ui) = weak.upgrade() {
                        save_note(&ui);
                    }
                })
            });
        }
    });
    island.on_previous(|| music::control(music::Action::Previous));
    island.on_play_pause({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                let next = !ui.get_playing();
                PLAY_PRESSED.set(Some((next, Instant::now())));
                ui.set_playing(next);
                let weak = ui.as_weak();
                // Back to what Spotify says if it never comes round.
                Timer::single_shot(PLAY_TRUST + Duration::from_millis(50), move || {
                    if let Some(ui) = weak.upgrade() {
                        apply(&ui);
                    }
                });
            }
            music::control(music::Action::PlayPause);
        }
    });
    island.on_next(|| music::control(music::Action::Next));
    island.on_show_player(show_player);
    // A jump in the track: the bar stands there at once, Spotify follows.
    island.on_seek({
        let weak = island.as_weak();
        move |seconds| {
            let to = Duration::from_secs_f32(seconds.max(0.0));
            SEEK_PRESSED.set(Some((to, Instant::now())));
            if let Some(ui) = weak.upgrade() {
                show_progress(&ui);
            }
            music::control(music::Action::Seek(to));
        }
    });
    island.on_shape_moved({
        let weak = island.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                follow_shape(&ui);
            }
        }
    });
    apply(&island);
    SHAPE.with_borrow_mut(|s| s.set(shape_targets(&island)));
    draw_shape(&island);
    island.show()?;

    // Top centre of the primary screen, again once the window has its scale.
    centre_island(&island);
    ISLAND.set(Some(island.as_weak()));
    wire_prefs(&island);

    // Never in the taskbar or Alt+Tab, never takes the keyboard, and lets
    // clicks through until the pointer is over the island. winit makes the
    // window only once the event loop runs, so this waits for it. The button
    // the first show made goes with set_skip_taskbar; the tool window's style
    // keeps it away from then on.
    let weak_style = island.as_weak();
    let styled = slint::spawn_local(async move {
        let Some(ui) = weak_style.upgrade() else { return };
        let Ok(w) = ui.window().winit_window().await else {
            log::line("island: no winit window, its style stays as winit made it");
            return;
        };
        w.set_skip_taskbar(true);
        let _ = w.set_cursor_hittest(false);
        centre_island(&ui);
        if let Ok(handle) = w.window_handle() {
            if let RawWindowHandle::Win32(h) = handle.as_raw() {
                let hwnd = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
                HWND.set(hwnd as isize);
                unsafe { SetWindowSubclass(hwnd, Some(keep_island_style), 1, 0) };
                watch_foreground();
                set_island_style();
            }
        }
    });
    if let Err(err) = styled {
        log::line(format!("island: its style could not wait for the window: {err}"));
    }


    wire_shelf(&island);

    // The pointer is read 60 times a second: a click-through window hears
    // nothing of it. Over the island the window takes the mouse and opens.
    let poll = Timer::default();
    if !args.iter().any(|a| a == "--no-poll") {
        let weak = island.as_weak();
        let over = Rc::new(Cell::new(false));
        let esc_down = Cell::new(false);
        let esc_wanted = Cell::new(false);
        let ticks = Cell::new(0u32);
        let game = Cell::new(false);
        // How far down the open island reaches for the pointer (below).
        let reach = Cell::new(0.0f32);
        poll.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            let Some(ui) = weak.upgrade() else { return };
            // Game mode and the owner away, read about once a second
            // (game_in_front, state::is_away); before the pointer, which
            // cannot be read while the session is locked.
            if ticks.replace(ticks.get().wrapping_add(1)) % 60 == 0 {
                let now_game = game_in_front();
                if game.replace(now_game) != now_game {
                    if now_game {
                        // Which of them, and what is in front: short spells came
                        // up on the work laptop with no game (2026-12-03).
                        let front = unsafe { GetForegroundWindow() };
                        let mut pid = 0u32;
                        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(front, &mut pid) };
                        let exe = capture::exe_path(pid).unwrap_or_default();
                        let exe = exe.rsplit('\\').next().unwrap_or_default().to_string();
                        log::line(format!(
                            "game mode on: a full-screen app is in front (state {}, {exe})",
                            notification_state().unwrap_or(-1)
                        ));
                    } else {
                        log::line("game mode off");
                        // Windows may have pushed the island down meanwhile.
                        keep_on_top();
                    }
                    // Music neither keeps nor brings the island over it.
                    MODEL.with_borrow_mut(|m| m.set_full_screen(now_game, Instant::now()));
                    apply(&ui);
                }
                let mut input = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
                let idle = if unsafe { GetLastInputInfo(&mut input) } != 0 {
                    Duration::from_millis(u64::from(unsafe { GetTickCount() }.wrapping_sub(input.dwTime)))
                } else {
                    Duration::ZERO
                };
                let call = MODEL.with_borrow(|m| !m.capture().mic.is_empty() || !m.capture().cam.is_empty());
                let away = state::is_away(idle, call, now_game, session_locked());
                if MODEL.with_borrow(|m| m.away()) != away {
                    log::line(if away { "away: Nimbus sleeps" } else { "back" });
                    MODEL.with_borrow_mut(|m| m.set_away(away, Instant::now()));
                    apply(&ui);
                }
            }
            let mut p = POINT { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut p) } == 0 {
                return;
            }
            let at = ui.window().position();
            let scale = ui.window().scale_factor();
            let (x, y) = ((p.x - at.x) as f32 / scale, (p.y - at.y) as f32 / scale);
            let within = |w: f32, h: f32| x >= (PANEL_W - w) / 2.0 && x <= (PANEL_W + w) / 2.0 && (0.0..=h).contains(&y);
            // Open, the island also covers what it has just left: shrinking
            // (Esc from the note or do not disturb's card to "Alles ruhig")
            // would leave a still pointer below it and fold it. That space
            // counts until the pointer has been over the island as it is now.
            let (w, h) = if ui.get_open() {
                // As wide as island.slint makes the open island (`open-w`).
                let open_w = ui.get_island_w_to();
                let open_h = ui.get_open_h();
                if within(open_w, open_h) || reach.get() < open_h {
                    reach.set(open_h);
                }
                (open_w, reach.get())
            } else {
                reach.set(0.0);
                // Folded: 288 × 36, wider while music plays.
                (ui.get_island_w_to(), ui.get_island_h_to())
            };
            // In game mode the pointer never counts as over the island (the
            // note with the keyboard aside, which a shortcut brought up): it
            // does not open, and clicks go through to the game.
            let inside = within(w, h) && (!game.get() || NOTE_KEYS.get());
            let pressed = |key| unsafe { GetAsyncKeyState(key as i32) } as u16 & 0x8000 != 0;
            // Whether the island is the window in front: asked only while the
            // note has the keyboard, the one time it counts.
            let ours = NOTE_KEYS.get() && unsafe { GetForegroundWindow() } as isize == HWND.get();
            if ui.get_note_active() != ours {
                ui.set_note_active(ours);
            }
            // Esc steps back (step_back): over the open island, or in the
            // note while it has the keyboard. The island holds the key then
            // (hotkeys.rs), so it goes to the island alone; the island has
            // the keyboard only for the note. Should another app hold Esc,
            // it is read here, in the note only, once a press: anywhere else
            // it would also reach the window in front.
            let want_esc = (inside && ui.get_open()) || ours;
            if esc_wanted.replace(want_esc) != want_esc {
                hotkeys::hold_escape(want_esc);
            }
            let esc = pressed(VK_ESCAPE);
            if !esc_down.replace(esc) && esc && ours && !ESC_HELD.get() {
                step_back(&ui);
            }
            // The open note closes on a click beside the island, or once
            // another window has taken the keyboard from it (Alt+Tab). The
            // settings stay until their cross or Esc: Windows' question
            // whether Nimbus may read notifications takes the keyboard too.
            if NOTE_KEYS.get() && MODEL.with_borrow(|m| m.note_open()) {
                let clicked_beside = !inside && (pressed(VK_LBUTTON) || pressed(VK_RBUTTON));
                if ours {
                    NOTE_HAD_FOCUS.set(true);
                }
                if clicked_beside || (!ours && NOTE_HAD_FOCUS.get()) {
                    act(&ui, |m, now| {
                        m.close_note(now);
                        vec![]
                    });
                }
            }
            // The introduction ends on a click beside the island.
            if !inside && (pressed(VK_LBUTTON) || pressed(VK_RBUTTON)) && MODEL.with_borrow(|m| m.intro_open()) {
                end_intro(&ui);
            }
            if inside == over.get() {
                return;
            }
            over.set(inside);
            if inside && pressed(VK_LBUTTON) {
                expect_files(&ui);
            }
            if !pinned_open {
                MODEL.with_borrow_mut(|m| if inside { m.mouse_entered() } else { m.mouse_left(Instant::now()) });
                apply(&ui);
            }
            if inside {
                forget_gone(&ui);
            }
            ui.window().with_winit_window(|w| {
                let _ = w.set_cursor_hittest(inside);
            });
        });
    }

    // Once a little after the start: a newer Nimbus? Not at once, so the
    // start stays quick and the network is up after a log-in.
    let weak_update = island.as_weak();
    Timer::single_shot(Duration::from_secs(10), move || {
        if let Some(ui) = weak_update.upgrade() {
            check_updates(&ui, true);
        }
    });

    // Each event goes from the pipe's thread to the UI thread.
    let weak = island.as_weak();
    // Spotify's song, from the listener's thread to the UI thread.
    let weak_music = island.as_weak();
    music::start(move |song, cover| {
        let _ = weak_music.upgrade_in_event_loop(move |ui| on_song(&ui, song, cover));
    });

    pipe::start(move |event| {
        let _ = weak.upgrade_in_event_loop(move |ui| on_hook(&ui, event));
    });

    // Finished downloads, with their file's icon, from their threads.
    let weak_downloads = island.as_weak();
    downloads::start(move |path, size| {
        apps::com();
        const PX: u32 = 128;
        let icon = apps::icon(&path.display().to_string(), PX as i32).map(|p| (p, PX));
        let _ = weak_downloads.upgrade_in_event_loop(move |ui| on_download(&ui, path, size, icon));
    });

    // What uses the microphone and the camera, from its thread.
    let weak_capture = island.as_weak();
    capture::start(move |capture| {
        let _ = weak_capture.upgrade_in_event_loop(move |ui| on_capture(&ui, capture));
    });

    // The power source and the energy saver, from Windows' thread.
    let weak_power = island.as_weak();
    power::start(move |power| {
        let _ = weak_power.upgrade_in_event_loop(move |ui| on_power(&ui, power));
    });

    // Started again from the Start menu: the island shows that it is there.
    let weak_again = island.as_weak();
    first.listen(move || {
        let _ = weak_again.upgrade_in_event_loop(|ui| {
            log::line("started again: island shown");
            MODEL.with_borrow_mut(|m| m.started_again(Instant::now()));
            apply(&ui);
        });
    });

    // Windows notifications, from the listener's thread to the UI thread.
    if IDENTITY.get() {
        let weak_notices = island.as_weak();
        notifications::start(CONFIG.with_borrow(|c| c.notifications), move |notice, logo| {
            let _ = weak_notices.upgrade_in_event_loop(move |ui| on_notice(&ui, notice, logo));
        });
    } else {
        log::line("notifications: no package identity, not listening");
    }

    slint::run_event_loop()
}

#[cfg(test)]
mod one_line_tests {
    use super::one_line;

    #[test]
    fn a_command_of_several_lines_shows_its_first() {
        assert_eq!(one_line("git push -q\nprintf 'x'\n"), "git push -q …");
        assert_eq!(one_line("\n  cargo test  \n"), "cargo test");
        assert_eq!(one_line("cargo test"), "cargo test");
        assert_eq!(one_line(""), "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_covers_its_screen_only_whole() {
        let screen = [0, 0, 1920, 1080];
        assert!(covers([0, 0, 1920, 1080], screen));
        assert!(covers([-8, -8, 1928, 1088], screen), "a maximised frame overhangs");
        assert!(!covers([0, 0, 1920, 1040], screen), "the taskbar shows");
        assert!(!covers([1920, 0, 3840, 1080], screen), "the other screen");
    }

    #[test]
    fn a_remote_desktop_is_no_game() {
        assert!(remote_desktop(r"C:\Windows\System32\mstsc.exe"));
        assert!(remote_desktop(r"C:\Program Files\WindowsApps\x\MSRDC.EXE"));
        assert!(!remote_desktop(r"C:\Games\FortniteClient-Win64-Shipping.exe"));
        assert!(!remote_desktop(""));
    }
}
