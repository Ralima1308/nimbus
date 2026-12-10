// The search bar (Alt+Space, board "Nimbus · Suche"; plan in the owner's
// memory, 2026-11-13). It comes up in the middle of the screen the island
// is on, a quarter of the way down, as Spotlight's (the owner, 2026-12-10:
// no longer dropping out of the island), fading in (motion::search_bar),
// and takes the keyboard while it is up. Alt+Space
// again or Esc takes it back in and gives the keyboard back to the window
// that had it; a click beside it or another window taking the keyboard
// (Alt+Tab) takes it in too. Typing, it finds apps (finder.rs, apps.rs) and
// settings pages (pages.rs), and files and folders from the Windows index
// once typing pauses (files.rs), and grows down into a list of them; Up and
// Down or the pointer pick one, Enter or a click opens it, Ctrl+Enter opens
// a file's folder. A sum (calc.rs) shows its result instead; Enter copies it.
//
// The bar has a window of its own, made on first use, as large as the
// island's; the rest of it lets the pointer through.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::winit_030::winit::platform::windows::WindowExtWindows;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, Model, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, IsWindow, STYLESTRUCT, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, WA_INACTIVE, WM_ACTIVATE,
    WM_STYLECHANGING, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use crate::files::Names;
use crate::finder::{self, Entry};
use crate::{Island, SearchRow, SearchWindow, apps, calc, files, log, motion, pages};

thread_local! {
    static WINDOW: RefCell<Option<SearchWindow>> = const { RefCell::new(None) };
    static WINDOW_HWND: Cell<isize> = const { Cell::new(0) };
    /// Up (or on its way up), and since when it runs; None at rest.
    static RUN: Cell<(bool, Option<Instant>)> = const { Cell::new((false, None)) };
    /// A change asked for during a run, done once it has ended: the other
    /// way, and on closing whether the keyboard goes back.
    static QUEUED: Cell<Option<bool>> = const { Cell::new(None) };
    /// Draws the bar every 16 ms while it moves.
    static FRAMES: Timer = Timer::default();
    /// The window that had the keyboard before the bar took it.
    static PREVIOUS: Cell<isize> = const { Cell::new(0) };
    /// Reads the pointer every 16 ms while the bar is up: the bar takes the
    /// mouse, the rest of its window lets it through.
    static POINTER: Timer = Timer::default();
    /// The apps as last read (apps.rs), and whether a read is under way.
    static APPS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    static READING: Cell<bool> = const { Cell::new(false) };
    /// The hits on show, the best first, and the one picked.
    static HITS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    static PICKED: Cell<usize> = const { Cell::new(0) };
    /// The settings pages, the same each time.
    static PAGES: Vec<Entry> = pages::all();
    /// The calculator's result on show, as it is copied.
    static RESULT: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The files and folders the index gave, for what was typed, and whether
    /// both its answers are in.
    static FILES: RefCell<(String, Vec<Entry>, bool)> = const { RefCell::new((String::new(), Vec::new(), false)) };
    /// What the index was last asked for, while its answers are on their way.
    static INDEX_ASKED: RefCell<String> = const { RefCell::new(String::new()) };
    /// Asks the index once typing has paused, for what is typed then.
    static FILE_WAIT: Timer = Timer::default();
    static ROWS: Rc<VecModel<SearchRow>> = Rc::new(VecModel::default());
    /// The apps' icons by target, and the ones asked for.
    static ICONS: RefCell<HashMap<String, Image>> = RefCell::new(HashMap::new());
    static ASKED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The list's height under the capsule, and its frames while it moves.
    static LIST: RefCell<motion::Grow> = RefCell::new(motion::Grow::new(0.0, Instant::now()));
    static LIST_FRAMES: Timer = Timer::default();
}

/// The list's lines as search.slint draws them: the best hit, a group's
/// label, a hit; with the list's padding, the gaps and the line over it.
const ROW_BEST: f32 = 52.0;
const ROW_LABEL: f32 = 24.0;
const ROW_HIT: f32 = 40.0;
const LIST_PADDING: f32 = 12.0;
const LIST_GAP: f32 = 2.0;
const LIST_LINE: f32 = 1.0;
/// Typing pauses this long before the index is asked.
const FILE_PAUSE: Duration = Duration::from_millis(120);
/// The index gives this many; finder.rs keeps the best of them.
const FILE_LIMIT: u32 = 12;

/// The bar is up, or on its way up.
pub fn is_up() -> bool {
    RUN.get().0
}

/// Alt+Space: the bar comes up, or goes again and gives the keyboard back.
/// A press during a run follows once the run has ended.
pub fn toggle(island: &Island) {
    let (up, start) = RUN.get();
    if start.is_some() {
        QUEUED.set(if QUEUED.get().is_some() { None } else { Some(true) });
        return;
    }
    if up { close(island, true) } else { open(island) }
}

/// The bar goes, as the island opens for something else (a card, the note).
pub fn put_away(island: &Island) {
    leave(island, true);
}

/// The bar goes: at once, or once it has come up. `give_back` hands the
/// keyboard back to the window that had it.
fn leave(island: &Island, give_back: bool) {
    let (up, start) = RUN.get();    if !up {
        return;
    }
    if start.is_some() {
        QUEUED.set(Some(give_back));
    } else {
        close(island, give_back);
    }
}

/// The bar's top in its window, at rest.
const BAR_TOP: f32 = 16.0;

fn open(island: &Island) {
    let Some(window) = window(island) else { return };
    let previous = unsafe { GetForegroundWindow() } as isize;
    // Never Nimbus' own windows: the keyboard would go nowhere.
    PREVIOUS.set(if previous == WINDOW_HWND.get() || previous == crate::HWND.get() { 0 } else { previous });
    place(&window, island);
    if let Err(err) = window.show() {
        log::line(format!("search: the bar's window does not show: {err}"));
        return;
    }
    run(island, true);
    take_keys(&window);
    watch_pointer();
    read_apps();
}

fn close(island: &Island, give_back: bool) {
    POINTER.with(|t| t.stop());
    RUN.set((false, None));
    set_style(WINDOW_HWND.get() as HWND);
    WINDOW.with_borrow(|w| {
        if let Some(w) = w {
            w.window().with_winit_window(|w| {
                let _ = w.set_cursor_hittest(false);
            });
        }
    });
    HITS.set(Vec::new());
    RESULT.set(None);
    FILE_WAIT.with(|t| t.stop());
    FILES.set((String::new(), Vec::new(), false));
    INDEX_ASKED.set(String::new());
    show_rows(Vec::new(), false, false);
    let previous = PREVIOUS.replace(0) as HWND;
    if give_back && !previous.is_null() && unsafe { IsWindow(previous) } != 0 {
        unsafe { SetForegroundWindow(previous) };
    }
    run(island, false);
}

/// Runs the bar up or down. Without Windows' animation effects it is there,
/// or gone, at once.
fn run(island: &Island, up: bool) {
    RUN.set((up, crate::motion_effects().then(Instant::now)));
    draw(island);
    if RUN.get().1.is_some() {
        let weak = island.as_weak();
        FRAMES.with(|t| {
            t.start(TimerMode::Repeated, Duration::from_millis(16), move || {
                if let Some(island) = weak.upgrade() {
                    draw(&island);
                }
            })
        });
    }
}

/// The bar's window centred on the screen the island is on, the bar a
/// quarter of the way down. Its size in pixels is the island's, taken again
/// at every opening: another resolution or scale changes them (the owner,
/// 2026-12-02).
fn place(window: &SearchWindow, island: &Island) {
    let size = island.window().size();
    window.window().set_size(size);
    let screen = island.window().with_winit_window(|w| w.current_monitor().map(|m| (m.position(), m.size(), m.scale_factor())));
    let Some(Some((at, screen, scale))) = screen else {
        window.window().set_position(island.window().position());
        return;
    };
    let x = at.x + (screen.width as i32 - size.width as i32) / 2;
    let y = at.y + (screen.height as f32 * 0.25 - BAR_TOP * scale as f32) as i32;
    window.window().set_position(slint::PhysicalPosition::new(x, y));
}

/// The bar where it stands now, coming up or going.
fn draw(island: &Island) {
    let (up, start) = RUN.get();
    let ms = start.map_or(f32::INFINITY, |s| s.elapsed().as_secs_f32() * 1000.0);
    let (scale, shown) = motion::search_bar(ms, up);
    WINDOW.with_borrow(|w| {
        if let Some(w) = w {
            w.set_bar_top(BAR_TOP + motion::BAR_H * (1.0 - scale) / 2.0);
            w.set_bar_w(motion::BAR_W * scale);
            w.set_bar_h(motion::BAR_H * scale);
            w.set_shown(shown);
        }
    });
    if ms < if up { motion::BAR_OPEN_MS } else { motion::BAR_CLOSE_MS } {
        return;
    }
    FRAMES.with(|t| t.stop());
    RUN.set((up, None));
    if !up {
        // Hidden, not dropped: dropping it freed nothing measurable; the
        // ~8 MB after the first search are Windows' shell, COM and index
        // libraries (2026-11-13).
        WINDOW.with_borrow(|w| {
            if let Some(w) = w {
                let _ = w.hide();
                w.set_query("".into());
            }
        });
    }
    match QUEUED.take() {
        Some(give_back) if up => close(island, give_back),
        Some(_) => open(island),
        None => {}
    }
}

/// The bar's window takes the keyboard, its field the focus. Windows lets
/// it: the Alt+Space that opened the bar was the last input. On the first
/// opening its window is not made yet; then the window does it once it is.
fn take_keys(window: &SearchWindow) {
    let hwnd = WINDOW_HWND.get() as HWND;
    if hwnd.is_null() {
        return;
    }
    set_style(hwnd);
    if unsafe { SetForegroundWindow(hwnd) } == 0 {
        log::line("search: Windows did not hand the bar the keyboard");
    }
    behind_island();
    window.invoke_focus_field();
}

/// The bar takes the mouse while the pointer is on it; beside it, the click
/// goes to the window below, which then has the keyboard, and the bar goes.
fn watch_pointer() {
    let over = Cell::new(false);
    POINTER.with(|t| {
        t.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            let mut p = POINT { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut p) } == 0 {
                return;
            }
            WINDOW.with_borrow(|w| {
                let Some(w) = w else { return };
                let at = w.window().position();
                let scale = w.window().scale_factor();
                let (x, y) = ((p.x - at.x) as f32 / scale, (p.y - at.y) as f32 / scale);
                let top = w.get_bar_top();
                let bottom = top + w.get_bar_h() + w.get_list_h();
                let inside = (x - crate::PANEL_W / 2.0).abs() <= w.get_bar_w() / 2.0 && y >= top && y <= bottom;
                if over.replace(inside) != inside {
                    w.window().with_winit_window(|w| {
                        let _ = w.set_cursor_hittest(inside);
                    });
                }
            });
        })
    });
}

/// The bar's window, made on first use.
fn window(island: &Island) -> Option<SearchWindow> {
    WINDOW.with_borrow_mut(|slot| {
        if slot.is_none() {
            let window = match SearchWindow::new() {
                Ok(w) => w,
                Err(err) => {
                    log::line(format!("search: no window for the bar: {err}"));
                    return None;
                }
            };
            window.window().set_size(island.window().size());
            let weak_island = island.as_weak();
            window.on_escape(move || {
                if let Some(island) = weak_island.upgrade() {
                    leave(&island, true);
                }
            });
            window.set_rows(ROWS.with(|r| r.clone()).into());
            window.on_edited(find);
            window.on_step(|by| {
                let n = HITS.with_borrow(|h| h.len());
                if n > 0 {
                    pick((PICKED.get() as i32 + by).clamp(0, n as i32 - 1) as usize);
                }
            });
            window.on_hover(|hit| pick(hit.max(0) as usize));
            let weak_island = island.as_weak();
            window.on_open(move |hit, ctrl| {
                let Some(island) = weak_island.upgrade() else { return };
                // The result goes onto the clipboard, the keyboard back to
                // where it is pasted.
                if let Some(result) = RESULT.with_borrow(|r| r.clone()) {
                    if !apps::copy(&result) {
                        log::line("search: the result could not be copied");
                    }
                    leave(&island, true);
                    return;
                }
                let index = if hit < 0 { PICKED.get() } else { hit as usize };
                let Some(entry) = HITS.with_borrow(|h| h.get(index).cloned()) else { return };
                let file = matches!(entry.group, finder::Group::Files | finder::Group::Folders);
                if ctrl && file {
                    apps::show_in_folder(&entry.target);
                } else {
                    apps::open(&shell_path(&entry));
                }
                // What opened takes the keyboard; the bar goes.
                leave(&island, false);
            });
            let weak = window.as_weak();
            let styled = slint::spawn_local(async move {
                let Some(window) = weak.upgrade() else { return };
                let Ok(w) = window.window().winit_window().await else {
                    log::line("search: no winit window, its style stays as winit made it");
                    return;
                };
                w.set_skip_taskbar(true);
                let _ = w.set_cursor_hittest(false);
                if let Ok(handle) = w.window_handle() {
                    if let RawWindowHandle::Win32(h) = handle.as_raw() {
                        let hwnd = h.hwnd.get() as HWND;
                        WINDOW_HWND.set(hwnd as isize);
                        unsafe { SetWindowSubclass(hwnd, Some(keep_style), 1, 0) };
                        set_style(hwnd);
                        behind_island();
                        if is_up() {
                            take_keys(&window);
                        }
                    }
                }
            });
            if let Err(err) = styled {
                log::line(format!("search: its style could not wait for the window: {err}"));
            }
            *slot = Some(window);
        }
        slot.as_ref().map(|w| w.clone_strong())
    })
}

/// Just behind the island, both on top of every other window.
pub fn behind_island() {
    let (bar, island) = (WINDOW_HWND.get() as HWND, crate::HWND.get() as HWND);
    if !bar.is_null() && !island.is_null() {
        unsafe { SetWindowPos(bar, island, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

/// A tool window, never in the taskbar or Alt+Tab, that takes the keyboard
/// only while the bar is up.
fn ex_style(ex: u32) -> u32 {
    let ex = (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
    if is_up() { ex & !WS_EX_NOACTIVATE } else { ex | WS_EX_NOACTIVATE }
}

fn set_style(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style(ex) as isize);
    }
}

/// Keeps `ex_style` whatever winit writes into the extended style (as
/// `keep_island_style` in main.rs), and takes the bar in once another window
/// has the keyboard.
unsafe extern "system" fn keep_style(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if msg == WM_STYLECHANGING && wparam as i32 == GWL_EXSTYLE {
        let style = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
        style.styleNew = ex_style(style.styleNew);
    }
    // Active again: the field takes the focus, which the hidden window lost.
    if msg == WM_ACTIVATE && (wparam & 0xFFFF) as u32 != WA_INACTIVE {
        let _ = slint::invoke_from_event_loop(|| {
            WINDOW.with_borrow(|w| {
                if let Some(w) = w {
                    w.invoke_focus_field();
                }
            });
        });
    }
    if msg == WM_ACTIVATE && (wparam & 0xFFFF) as u32 == WA_INACTIVE {
        // Not from inside the window procedure: on the event loop's next turn.
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(island) = crate::ISLAND.with_borrow(|w| w.as_ref().and_then(|w| w.upgrade())) {
                leave(&island, false);
            }
        });
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Reads the apps on a thread of their own; the hits follow once they are in.
fn read_apps() {
    if READING.replace(true) {
        return;
    }
    let spawned = std::thread::Builder::new().name("nimbus-apps".into()).spawn(|| {
        apps::com();
        let list = apps::list().map_err(|e| e.to_string());
        let _ = slint::invoke_from_event_loop(move || {
            READING.set(false);
            match list {
                Ok(list) => APPS.set(list),
                Err(err) => log::line(format!("search: the apps could not be read: {err}")),
            }
            // Also after an error: the bar no longer waits on them.
            if is_up() {
                find();
            }
        });
    });
    if spawned.is_err() {
        READING.set(false);
    }
}

/// One line of the list: its kind (0 the best hit, 1 a group's label, 2 a
/// hit, 3 the calculator's result), its text, its detail, and the entry for
/// its icon.
type Line = (i32, String, String, Option<Entry>);

/// The hits for what is typed now, or the result of a sum.
fn find() {
    let query = WINDOW.with_borrow(|w| w.as_ref().map(|w| w.get_query().to_string())).unwrap_or_default();
    if let Some(value) = calc::eval(&query) {
        let result = calc::format(value);
        HITS.set(Vec::new());
        RESULT.set(Some(result.clone()));
        PICKED.set(0);
        show_rows(vec![(3, format!("= {result}"), String::new(), None)], false, false);
        return;
    }
    RESULT.set(None);
    let mut entries = APPS.with_borrow(|apps| apps.clone());
    PAGES.with(|p| entries.extend(p.iter().cloned()));
    let typed = query.trim().to_string();
    let files_in = FILES.with_borrow(|(q, found, done)| {
        if *q == typed {
            entries.extend(found.iter().cloned());
        }
        *q == typed && *done
    });
    if !files_in && INDEX_ASKED.with_borrow(|a| *a != typed) {
        ask_index(typed.clone());
    }
    // Still on its way: the apps, read for the first time, or the index's
    // answers for what is typed. Until then "Suche …", not "Keine Treffer"
    // (the owner, 2026-11-16: Zoom not found at once looked like a typo).
    let searching = (READING.get() && APPS.with_borrow(|a| a.is_empty())) || !files_in;
    let found = finder::find(&entries, &query);
    let mut lines: Vec<Line> = Vec::new();
    if let Some(best) = &found.best {
        lines.push((0, best.name.clone(), format!("{} · bester Treffer", best.group.kind()), Some(best.clone())));
    }
    for (group, entries) in &found.groups {
        lines.push((1, group.label().into(), String::new(), None));
        for e in entries {
            lines.push((2, e.name.clone(), e.detail.clone(), Some(e.clone())));
        }
    }
    HITS.set(found.hits().into_iter().cloned().collect());
    PICKED.set(0);
    let none = lines.is_empty() && !query.trim().is_empty();
    show_rows(lines, none, searching);
}

/// Asks the index for `typed` once typing has paused: names that start with
/// it, then names that hold it, which come in after them. The hits follow
/// each answer, if that is still what is typed.
fn ask_index(typed: String) {
    INDEX_ASKED.set(typed.clone());
    FILE_WAIT.with(|t| {
        t.start(TimerMode::SingleShot, FILE_PAUSE, move || {
            let typed = typed.clone();
            if typed.is_empty() {
                FILES.set((typed, Vec::new(), true));
                return;
            }
            let asked = typed.clone();
            let spawned = std::thread::Builder::new().name("nimbus-files".into()).spawn(move || {
                apps::com();
                let mut found: Vec<Entry> = Vec::new();
                for names in [Names::Starting, Names::Containing] {
                    match files::search(&typed, names, FILE_LIMIT) {
                        Ok(more) => {
                            for e in more {
                                if !found.iter().any(|f| f.target == e.target) {
                                    found.push(e);
                                }
                            }
                        }
                        Err(err) => log::line(format!("search: the index did not answer: {err}")),
                    }
                    let (typed, found, done) = (typed.clone(), found.clone(), matches!(names, Names::Containing));
                    let _ = slint::invoke_from_event_loop(move || show_files(typed, found, done));
                }
            });
            if let Err(err) = spawned {
                log::line(format!("search: the index could not be asked: {err}"));
                show_files(asked, Vec::new(), true);
            }
        })
    });
}

/// The index's files for `typed` come in, if that is still what is typed,
/// under the hits on show: what was picked stays. `done`: both answers.
fn show_files(typed: String, found: Vec<Entry>, done: bool) {
    let now = WINDOW.with_borrow(|w| w.as_ref().map(|w| w.get_query().trim().to_string())).unwrap_or_default();
    if !is_up() || now != typed {
        // Typed on before it came: asked again once it is typed again, or
        // "Suche …" would stay for good (typed away and straight back).
        INDEX_ASKED.with_borrow_mut(|a| {
            if *a == typed {
                a.clear();
            }
        });
        return;
    }
    // Typed away and back again, a second asking's first answer comes after
    // the first asking's both: what is in stays.
    if !done && FILES.with_borrow(|(q, _, was_done)| *q == typed && *was_done) {
        return;
    }
    FILES.set((typed, found, done));
    let picked = PICKED.get();
    find();
    let n = HITS.with_borrow(|h| h.len());
    if picked < n {
        pick(picked);
    }
}

/// What the shell opens for a hit, and draws its icon from.
fn shell_path(entry: &Entry) -> String {
    match entry.group {
        finder::Group::Apps => format!("shell:AppsFolder\\{}", entry.target),
        _ => entry.target.clone(),
    }
}

/// Puts the list's lines up and lets the list grow or shrink to them.
/// `none`: nothing to show for what is typed, "Suche …" while `searching`.
fn show_rows(lines: Vec<Line>, none: bool, searching: bool) {
    let height = if lines.is_empty() && !none {
        0.0
    } else if none {
        LIST_LINE + LIST_PADDING + ROW_HIT
    } else {
        let sum: f32 = lines.iter().map(|l| match l.0 { 0 | 3 => ROW_BEST, 1 => ROW_LABEL, _ => ROW_HIT }).sum();
        LIST_LINE + LIST_PADDING + sum + LIST_GAP * (lines.len() as f32 - 1.0)
    };
    let mut hit = 0;
    let rows: Vec<SearchRow> = lines
        .iter()
        .map(|(kind, title, detail, entry)| {
            let number = if *kind == 1 { -1 } else { hit += 1; hit - 1 };
            let shown = entry.as_ref().filter(|e| e.group != finder::Group::Settings);
            SearchRow {
                kind: *kind,
                title: title.as_str().into(),
                detail: detail.as_str().into(),
                icon: shown.map_or_else(Image::default, |e| icon(&shell_path(e))),
                settings: entry.as_ref().is_some_and(|e| e.group == finder::Group::Settings),
                hit: number,
            }
        })
        .collect();
    ROWS.with(|r| r.set_vec(rows));
    WINDOW.with_borrow(|w| {
        if let Some(w) = w {
            w.set_picked(PICKED.get() as i32);
            w.set_none(none);
            w.set_searching(searching);
        }
    });
    LIST.with_borrow_mut(|l| l.aim(height, Instant::now(), crate::motion_effects()));
    LIST_FRAMES.with(|t| {
        if !t.running() {
            t.start(TimerMode::Repeated, Duration::from_millis(16), draw_list);
        }
    });
    draw_list();
}

fn draw_list() {
    let (h, moving) = LIST.with_borrow_mut(|l| l.frame(Instant::now()));
    WINDOW.with_borrow(|w| {
        if let Some(w) = w {
            w.set_list_h(h);
        }
    });
    if !moving {
        LIST_FRAMES.with(|t| t.stop());
    }
}

fn pick(hit: usize) {
    PICKED.set(hit);
    WINDOW.with_borrow(|w| {
        if let Some(w) = w {
            w.set_picked(hit as i32);
        }
    });
}

/// The app's icon once it is read; asked for the first time it shows.
fn icon(target: &str) -> Image {
    if let Some(image) = ICONS.with_borrow(|i| i.get(target).cloned()) {
        return image;
    }
    if ASKED.with_borrow_mut(|a| a.insert(target.to_string())) {
        let scale = WINDOW.with_borrow(|w| w.as_ref().map_or(1.0, |w| w.window().scale_factor()));
        let px = (32.0 * scale).round() as i32;
        let target = target.to_string();
        let _ = std::thread::Builder::new().name("nimbus-icon".into()).spawn(move || {
            apps::com();
            let Some(pixels) = apps::icon(&target, px) else { return };
            let _ = slint::invoke_from_event_loop(move || {
                let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, px as u32, px as u32);
                let image = Image::from_rgba8_premultiplied(buffer);
                ICONS.with_borrow_mut(|i| i.insert(target.clone(), image.clone()));
                // The line on show takes it.
                let hits = HITS.with_borrow(|h| h.iter().map(|e| e.target.clone()).collect::<Vec<_>>());
                ROWS.with(|rows| {
                    for i in 0..rows.row_count() {
                        let Some(mut row) = rows.row_data(i) else { continue };
                        if row.hit >= 0 && hits.get(row.hit as usize) == Some(&target) {
                            row.icon = image.clone();
                            rows.set_row_data(i, row);
                        }
                    }
                });
            });
        });
    }
    Image::default()
}
