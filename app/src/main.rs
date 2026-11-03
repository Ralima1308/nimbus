// Nimbus prototype: the island at the top of the screen and its orb, drawn
// natively with Slint, to measure what a native island costs. The orb shows
// a state (still, idle, working, waiting); the pointer over the island opens
// it with a spring. Outside the island the window lets every click through,
// and it never takes the keyboard. Hook events come in from nimbus-hook over
// the relay pipe (pipe.rs) and set the orb's state.
//
//   nimbus-proto.exe [--state still|idle|working|waiting] [--open] [--no-poll]
//
// The renderer comes from SLINT_BACKEND (README); skia-software is the default.

// No console window next to the island.
#![windows_subsystem = "windows"]

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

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

slint::include_modules!();

const PANEL_W: f32 = 720.0;

/// What the island does with a hook event until it has cards: the orb follows
/// the turn, and a permission request is declined at once, so the agent asks in
/// its terminal straight away.
fn on_hook(ui: &Island, event: pipe::Event) {
    let pipe::Event::Hook(payload) = event else { return };
    match payload.get("hook_event_name").and_then(|v| v.as_str()).unwrap_or_default() {
        "UserPromptSubmit" | "PreToolUse" => ui.set_state(OrbState::Working),
        "Stop" | "SessionEnd" => ui.set_state(OrbState::Idle),
        "PermissionRequest" => {
            if let Some(id) = payload.get("request_id").and_then(|v| v.as_str()) {
                pipe::decline(id);
            }
        }
        _ => {}
    }
}

fn arg_state(args: &[String]) -> OrbState {
    match args.iter().position(|a| a == "--state").and_then(|i| args.get(i + 1)).map(String::as_str) {
        Some("still") => OrbState::Still,
        Some("working") => OrbState::Working,
        Some("waiting") => OrbState::Waiting,
        _ => OrbState::Idle,
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().collect();
    if std::env::var_os("SLINT_BACKEND").is_none() {
        slint::BackendSelector::new().backend_name("winit".into()).renderer_name("skia-software".into()).select()?;
    }

    let island = Island::new()?;
    island.set_state(arg_state(&args));
    let pinned_open = args.iter().any(|a| a == "--open");
    island.set_open(pinned_open);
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
                ui.set_open(inside);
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
