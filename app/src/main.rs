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
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, SetForegroundWindow, SetWindowLongPtrW,
    GWL_EXSTYLE, SM_CXSCREEN, STYLESTRUCT, WM_STYLECHANGING, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

mod agents;
mod clock;
mod config_file;
mod hotkeys;
mod log;
mod music;
mod note;
mod notifications;
mod pipe;
mod settings;
mod state;
mod tray;

slint::include_modules!();

const PANEL_W: f32 = 720.0;

thread_local! {
    /// The island's state. Only the UI thread touches it.
    static MODEL: RefCell<state::Model> = RefCell::new(state::Model::new());
    /// Wakes the model at its next deadline: one single-shot timer, so an
    /// island with nothing pending asks for no wake-ups at all.
    static WAKE: Timer = Timer::default();
    /// The clock counts 24 hours, as the settings say.
    static CLOCK24: Cell<bool> = const { Cell::new(true) };
    /// The settings as loaded and changed since.
    static CONFIG: RefCell<settings::Settings> = RefCell::new(settings::Settings::default());
    /// Whether another app holds the note's and do not disturb's shortcuts.
    static TAKEN: Cell<(bool, bool)> = const { Cell::new((false, false)) };
    /// The settings window, made once and shown from the tray.
    static SETTINGS: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
    /// The change the settings window shows: for which agent, installing or
    /// removing, and the fingerprint it was computed from.
    static PREVIEW: RefCell<Option<(agents::Agent, bool, String)>> = const { RefCell::new(None) };
    /// Turns the clock over just after each minute.
    static CLOCK: Timer = Timer::default();
    /// The island's window, for taking and giving back the keyboard.
    static HWND: Cell<isize> = const { Cell::new(0) };
    /// The window takes the keyboard for the open note, and whether it has
    /// had it since: a click elsewhere then closes the note.
    static NOTE_KEYS: Cell<bool> = const { Cell::new(false) };
    static NOTE_HAD_FOCUS: Cell<bool> = const { Cell::new(false) };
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
}

/// Spotify's song from the listener's thread, on the UI thread now. A new song
/// drops the old cover until its own arrives.
fn on_song(ui: &Island, song: Option<music::Song>, cover: Option<music::Cover>) {
    let key = song.as_ref().map(|s| (s.title.clone(), s.artist.clone()));
    let changed = MODEL.with_borrow(|m| m.song().map(|s| (s.title.clone(), s.artist.clone())) != key);
    if let Some(cover) = cover {
        let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&cover.rgba, cover.size, cover.size);
        ui.set_cover(Image::from_rgba8(pixels));
    } else if changed {
        ui.set_cover(Image::default());
    }
    MODEL.with_borrow_mut(|m| m.set_song(song));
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

/// The window takes the keyboard while the note is open (`WS_EX_NOACTIVATE`
/// off, brought forward) and gives it back after, saving the note.
fn sync_note(ui: &Island) {
    let open = MODEL.with_borrow(|m| m.note_open());
    if open != NOTE_KEYS.get() {
        NOTE_KEYS.set(open);
        NOTE_HAD_FOCUS.set(false);
        set_island_style();
        if open {
            unsafe { SetForegroundWindow(HWND.get() as windows_sys::Win32::Foundation::HWND) };
        }
        if !open {
            NOTE_SAVE.with(|t| t.stop());
            save_note(ui);
        }
    }
    ui.set_note_open(open);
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
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn save_note(ui: &Island) {
    if !ui.get_note_readonly() {
        note::write(&ui.get_note_text());
    }
}

/// The note button, Ctrl+Alt+K: the note opens, or closes again.
fn toggle_note(ui: &Island) {
    act(ui, |m, now| {
        if m.note_open() { m.close_note(now) } else { m.open_note() }
        vec![]
    });
}

/// The tray icon's pixels as an image, for the windows' icon.
fn app_icon() -> Image {
    let bgra = tray::icon_pixels();
    let rgba: Vec<u8> = bgra.chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, 16, 16))
}

/// The settings window, made on its first use.
fn settings_window(island: &Island) -> Option<SettingsWindow> {
    SETTINGS.with_borrow_mut(|slot| {
        if slot.is_none() {
            let window = SettingsWindow::new().ok()?;
            window.set_app_icon(app_icon());
            window.set_clock24(CLOCK24.get());
            show_shortcuts(&window);
            window.on_agent_preview(|index, install| {
                let Some(&agent) = agents::ALL.get(index as usize) else { return };
                let title = format!("{} {}", agent.name(), if install { "einrichten" } else { "entfernen" });
                with_settings_window(|w| {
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
                with_settings_window(|w| w.set_preview_open(false));
            });
            window.on_preview_write(|| {
                let Some((agent, install, fingerprint)) = PREVIEW.take() else { return };
                with_settings_window(|w| match agent.write(install, &fingerprint) {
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
                hotkeys::set(vec![(hotkeys::Key::Note, None), (hotkeys::Key::DoNotDisturb, None)]);
                with_settings_window(|w| w.set_recording(which));
            });
            window.on_cancel_record(|| {
                with_settings_window(|w| w.set_recording(0));
                hotkeys::set(bindings());
            });
            window.on_key_captured(|text, ctrl, alt, shift, win| {
                let Some(combo) = hotkeys::Combo::from_key_event(&text, ctrl, alt, shift, win) else { return false };
                let which = SETTINGS.with_borrow(|s| s.as_ref().map(|w| w.get_recording()).unwrap_or(0));
                let taken_by_other = CONFIG.with_borrow(|c| if which == 1 { c.dnd_key == combo } else { c.note_key == combo });
                if taken_by_other {
                    return false;
                }
                CONFIG.with_borrow_mut(|c| {
                    if which == 1 {
                        c.note_key = combo;
                    } else {
                        c.dnd_key = combo;
                    }
                    settings::save(c);
                });
                with_settings_window(|w| {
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
            let weak = window.as_weak();
            window.on_autostart_toggled(move |on| {
                settings::set_autostart(on);
                if let Some(w) = weak.upgrade() {
                    w.set_autostart(settings::autostart());
                }
            });
            let weak = window.as_weak();
            window.on_drag(move || {
                if let Some(w) = weak.upgrade() {
                    w.window().with_winit_window(|winit| {
                        let _ = winit.drag_window();
                    });
                }
            });
            let weak = window.as_weak();
            window.on_close_window(move || {
                if let Some(w) = weak.upgrade() {
                    let _ = w.hide();
                }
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
            *slot = Some(window);
        }
        slot.as_ref().map(|w| w.clone_strong())
    })
}

fn with_settings_window(f: impl FnOnce(&SettingsWindow)) {
    SETTINGS.with_borrow(|s| {
        if let Some(w) = s.as_ref() {
            f(w);
        }
    });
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

/// The agents' rows and whether Coucou still runs, on the settings window.
fn show_agents(window: &SettingsWindow) {
    let rows: Vec<AgentRow> = agents::ALL
        .iter()
        .map(|a| AgentRow { name: a.name().into(), found: a.found(), installed: a.installed() })
        .collect();
    window.set_agents(ModelRc::new(VecModel::from(rows)));
    window.set_coucou_running(agents::coucou_running());
}

/// The model hears which apps' notifications come up, as the settings have them.
fn sync_notice_filter() {
    let (on, apps) = CONFIG.with_borrow(|c| (c.notifications, c.notification_apps.keys().cloned().collect::<Vec<_>>()));
    MODEL.with_borrow_mut(|m| m.set_notice_filter(on, apps));
}

/// The notifications' switch and apps on the settings window: those switched
/// on at once, all of them once Windows has listed them (about a second, on a
/// thread of its own). Without the package identity, a warning instead.
fn show_notice_apps(window: &SettingsWindow) {
    window.set_notices_on(CONFIG.with_borrow(|c| c.notifications));
    window.set_notices_identity(IDENTITY.get());
    if !IDENTITY.get() {
        set_notice_rows(window, Vec::new());
        return;
    }
    set_notice_rows(window, notifications::rows(&CONFIG.with_borrow(|c| c.notification_apps.clone()), Vec::new()));
    let weak = window.as_weak();
    let spawned = std::thread::Builder::new().name("nimbus-notification-apps".into()).spawn(move || {
        let apps = notifications::apps();
        let _ = weak.upgrade_in_event_loop(move |w| {
            set_notice_rows(&w, notifications::rows(&CONFIG.with_borrow(|c| c.notification_apps.clone()), apps));
        });
    });
    if let Err(err) = spawned {
        log::line(format!("notifications: no thread for the list of apps: {err}"));
    }
}

fn set_notice_rows(window: &SettingsWindow, rows: Vec<notifications::Row>) {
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
fn show_shortcuts(window: &SettingsWindow) {
    CONFIG.with_borrow(|c| {
        window.set_note_keys(c.note_key.label().into());
        window.set_dnd_keys(c.dnd_key.label().into());
    });
    let (note, dnd) = TAKEN.get();
    window.set_note_taken(note);
    window.set_dnd_taken(dnd);
}

/// The shortcuts as the settings have them, for the shortcuts' thread.
fn bindings() -> Vec<(hotkeys::Key, Option<hotkeys::Combo>)> {
    CONFIG.with_borrow(|c| vec![(hotkeys::Key::Note, Some(c.note_key)), (hotkeys::Key::DoNotDisturb, Some(c.dnd_key))])
}

/// "Einstellungen" in the tray, or a double-click on its icon.
fn show_settings(island: &Island) {
    let Some(window) = settings_window(island) else { return };
    window.set_autostart(settings::autostart());
    window.set_agents_note("".into());
    show_agents(&window);
    show_notice_apps(&window);
    let _ = window.show();
    window.window().with_winit_window(|w| w.focus_window());
}

/// Shows the time and wakes again just after the next minute begins.
fn tick_clock(ui: &Island) {
    let (time, next) = clock::now(CLOCK24.get());
    ui.set_clock(time.into());
    let weak = ui.as_weak();
    CLOCK.with(|t| {
        t.start(TimerMode::SingleShot, next, move || {
            if let Some(ui) = weak.upgrade() {
                tick_clock(&ui);
            }
        })
    });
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

/// Shows the model on the island and arms the timer for its next deadline.
fn apply(ui: &Island) {
    sync_note(ui);
    let (orb, view, due, folded) = MODEL.with_borrow(|m| (m.orb(), m.view(), m.next_deadline(), m.folded(Instant::now())));
    ui.set_state(FIXED.get().unwrap_or(orb_state(orb)));
    ui.set_dnd(matches!(folded, state::Folded::Dnd(_)));
    if let state::Folded::Dnd(minutes) = &folded {
        ui.set_dnd_left(minutes.map(|m| format!("{m} min")).unwrap_or_default().into());
    }
    let (line_state, line, song_line) = match folded {
        state::Folded::Dnd(_) => (state::Orb::Idle, String::new(), String::new()),
        state::Folded::Session(orb, line) => (orb, line, String::new()),
        state::Folded::Song(song) => (state::Orb::Idle, String::new(), song),
        state::Folded::Clock => (state::Orb::Idle, String::new(), String::new()),
    };
    ui.set_line(line.into());
    ui.set_line_state(orb_state(line_state));
    ui.set_song_line(song_line.into());
    MODEL.with_borrow(|m| {
        ui.set_music(m.song().is_some());
        if let Some(song) = m.song() {
            ui.set_song_title(song.title.as_str().into());
            ui.set_song_artist(song.artist.as_str().into());
            ui.set_playing(song.playing);
        }
    });
    ui.set_open(view == state::View::Open);
    ui.set_shown(view != state::View::Hidden);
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
            ui.set_detail(target.as_str().into());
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

fn on_hook(ui: &Island, event: pipe::Event) {
    match event {
        pipe::Event::Hook(payload) => act(ui, |m, now| m.on_hook(&payload, now)),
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
    let identity = package_identity();
    IDENTITY.set(identity.is_some());
    log::line(match identity {
        Some(name) => format!("package identity: {name}"),
        None => "no package identity".to_string(),
    });
    if std::env::var_os("SLINT_BACKEND").is_none() {
        slint::BackendSelector::new().backend_name("winit".into()).renderer_name("skia-software".into()).select()?;
    }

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
    CLOCK24.set(loaded.clock24);
    CONFIG.set(loaded);
    sync_notice_filter();
    tick_clock(&island);
    let weak_tray = island.as_weak();
    tray::start(move |action| {
        let _ = weak_tray.upgrade_in_event_loop(move |ui| match action {
            tray::Action::Settings => show_settings(&ui),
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
    let weak_keys = island.as_weak();
    hotkeys::start(bindings(), move |event| {
        let _ = weak_keys.upgrade_in_event_loop(move |ui| match event {
            hotkeys::Event::Pressed(hotkeys::Key::DoNotDisturb) => act(&ui, |m, now| m.toggle_dnd(now)),
            hotkeys::Event::Pressed(hotkeys::Key::Note) => toggle_note(&ui),
            hotkeys::Event::Registered(key, ok) => {
                let (note, dnd) = TAKEN.get();
                TAKEN.set(match key {
                    hotkeys::Key::Note => (!ok, dnd),
                    hotkeys::Key::DoNotDisturb => (note, !ok),
                });
                with_settings_window(show_shortcuts);
            }
        });
    });
    match note::read() {
        Some(text) => island.set_note_text(text.into()),
        None => island.set_note_readonly(true),
    }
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
    island.on_play_pause(|| music::control(music::Action::PlayPause));
    island.on_next(|| music::control(music::Action::Next));
    apply(&island);
    island.show()?;

    // Top centre of the primary screen.
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let panel_w = (PANEL_W * island.window().scale_factor()) as i32;
    island.window().set_position(PhysicalPosition::new((screen_w - panel_w) / 2, 0));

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
        if let Ok(handle) = w.window_handle() {
            if let RawWindowHandle::Win32(h) = handle.as_raw() {
                let hwnd = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
                HWND.set(hwnd as isize);
                unsafe { SetWindowSubclass(hwnd, Some(keep_island_style), 1, 0) };
                set_island_style();
            }
        }
    });
    if let Err(err) = styled {
        log::line(format!("island: its style could not wait for the window: {err}"));
    }

    // The pointer is read 30 times a second: a click-through window hears
    // nothing of it. Over the island the window takes the mouse and opens.
    let poll = Timer::default();
    if !args.iter().any(|a| a == "--no-poll") {
        let weak = island.as_weak();
        let over = Rc::new(Cell::new(false));
        poll.start(TimerMode::Repeated, Duration::from_millis(30), move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut p = POINT { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut p) } == 0 {
                return;
            }
            let at = ui.window().position();
            let scale = ui.window().scale_factor();
            let (x, y) = ((p.x - at.x) as f32 / scale, (p.y - at.y) as f32 / scale);
            let (w, h) = if ui.get_open() { (640.0, ui.get_open_h()) } else { (288.0, 32.0) };
            let inside = x >= (PANEL_W - w) / 2.0 && x <= (PANEL_W + w) / 2.0 && (0.0..=h).contains(&y);
            // The open note closes on a click beside the island, or once
            // another window has taken the keyboard from it (Alt+Tab).
            if NOTE_KEYS.get() {
                let pressed = |key| unsafe { GetAsyncKeyState(key as i32) } as u16 & 0x8000 != 0;
                let clicked_beside = !inside && (pressed(VK_LBUTTON) || pressed(VK_RBUTTON));
                let ours = unsafe { GetForegroundWindow() } as isize == HWND.get();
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
            if inside == over.get() {
                return;
            }
            over.set(inside);
            if !pinned_open {
                MODEL.with_borrow_mut(|m| if inside { m.mouse_entered() } else { m.mouse_left(Instant::now()) });
                apply(&ui);
            }
            ui.window().with_winit_window(|w| {
                let _ = w.set_cursor_hittest(inside);
            });
        });
    }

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
