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
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::winit_030::winit::platform::windows::WindowExtWindows;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, PhysicalPosition, Timer, TimerMode};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, SM_CXSCREEN,
    WS_EX_NOACTIVATE,
};

mod log;
mod pipe;
mod state;

slint::include_modules!();

const PANEL_W: f32 = 720.0;

thread_local! {
    /// The island's state. Only the UI thread touches it.
    static MODEL: RefCell<state::Model> = RefCell::new(state::Model::new());
    /// Wakes the model at its next deadline: one single-shot timer, so an
    /// island with nothing pending asks for no wake-ups at all.
    static WAKE: Timer = Timer::default();
    /// The orb fixed by --state, for measuring.
    static FIXED: Cell<Option<OrbState>> = const { Cell::new(None) };
}

/// Shows the model on the island and arms the timer for its next deadline.
fn apply(ui: &Island) {
    let (orb, view, due) = MODEL.with_borrow(|m| (m.orb(), m.view(), m.next_deadline()));
    ui.set_state(FIXED.get().unwrap_or(match orb {
        state::Orb::Idle => OrbState::Idle,
        state::Orb::Finished => OrbState::Finished,
        state::Orb::Working => OrbState::Working,
        state::Orb::Error => OrbState::Error,
        state::Orb::Waiting => OrbState::Waiting,
    }));
    ui.set_open(view == state::View::Open);
    ui.set_shown(view != state::View::Hidden);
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

/// A hook event goes to the model. Until the island has cards, a permission
/// request is declined at once, so the agent asks in its terminal straight away.
fn on_hook(ui: &Island, event: pipe::Event) {
    let pipe::Event::Hook(payload) = event else { return };
    if payload.get("hook_event_name").and_then(|v| v.as_str()) == Some("PermissionRequest") {
        if let Some(id) = payload.get("request_id").and_then(|v| v.as_str()) {
            pipe::decline(id);
        }
        return;
    }
    MODEL.with_borrow_mut(|m| m.on_hook(&payload, Instant::now()));
    apply(ui);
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

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().collect();
    if std::env::var_os("SLINT_BACKEND").is_none() {
        slint::BackendSelector::new().backend_name("winit".into()).renderer_name("skia-software".into()).select()?;
    }

    let island = Island::new()?;
    FIXED.set(arg_state(&args));
    let pinned_open = args.iter().any(|a| a == "--open");
    if pinned_open {
        MODEL.with_borrow_mut(|m| m.mouse_entered());
    }
    apply(&island);
    island.show()?;

    // Top centre of the primary screen.
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let panel_w = (PANEL_W * island.window().scale_factor()) as i32;
    island.window().set_position(PhysicalPosition::new((screen_w - panel_w) / 2, 0));

    // Never in the taskbar or Alt+Tab, never takes the keyboard, and lets
    // clicks through until the pointer is over the island.
    island.window().with_winit_window(|w| {
        w.set_skip_taskbar(true);
        let _ = w.set_cursor_hittest(false);
        if let Ok(handle) = w.window_handle() {
            if let RawWindowHandle::Win32(h) = handle.as_raw() {
                let hwnd = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE as isize);
                }
            }
        }
    });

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
            let (w, h) = if ui.get_open() { (640.0, 160.0) } else { (288.0, 32.0) };
            let inside = x >= (PANEL_W - w) / 2.0 && x <= (PANEL_W + w) / 2.0 && (0.0..=h).contains(&y);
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
    pipe::start(move |event| {
        let _ = weak.upgrade_in_event_loop(move |ui| on_hook(&ui, event));
    });

    slint::run_event_loop()
}
