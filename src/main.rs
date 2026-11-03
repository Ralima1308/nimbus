// Nimbus prototype: the island at the top of the screen and its orb, drawn
// natively with Slint, to measure what a native island costs. The orb shows
// a state (still, idle, working, waiting); the pointer over the island opens
// it with a spring. Outside the island the window lets every click through,
// and it never takes the keyboard.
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

slint::slint! {
    export enum OrbState { still, idle, working, waiting }

    // The orb, drawn in a square of any size. Only the states that move use
    // animation-tick(), each inside its own `if`: a still orb asks for no
    // frames at all.
    component Orb inherits Rectangle {
        in property <OrbState> state;
        property <length> core: self.width * 0.56;

        if root.state == OrbState.still || root.state == OrbState.working : Rectangle {
            width: root.core;
            height: self.width;
            border-radius: self.width / 2;
            background: @radial-gradient(circle, #ffffff 0%, #d4d7dd 55%, #6b7079 100%);
        }

        if root.state == OrbState.idle : Rectangle {
            property <float> breath: (1 - cos(mod(animation-tick() / 1ms, 3600) / 3600 * 360deg)) / 2;
            width: root.core * (0.92 + 0.08 * self.breath);
            height: self.width;
            border-radius: self.width / 2;
            opacity: 0.85 + 0.15 * self.breath;
            background: @radial-gradient(circle, #ffffff 0%, #d4d7dd 55%, #6b7079 100%);
        }

        // A blue arc circles the orb.
        if root.state == OrbState.working : arc := Path {
            property <angle> from: mod(animation-tick() / 1ms, 1300) / 1300 * 360deg;
            property <angle> to: self.from + 130deg;
            width: root.width;
            height: root.height;
            viewbox-width: 40;
            viewbox-height: 40;
            fill: transparent;
            stroke: #3b9eff;
            stroke-width: root.width / 14;
            stroke-line-cap: round;
            MoveTo {
                x: 20 + 17 * cos(arc.from);
                y: 20 + 17 * sin(arc.from);
            }
            ArcTo {
                x: 20 + 17 * cos(arc.to);
                y: 20 + 17 * sin(arc.to);
                radius-x: 17;
                radius-y: 17;
                sweep: true;
            }
        }

        // Waiting for you: an amber ring and a pulse.
        if root.state == OrbState.waiting : Rectangle {
            width: root.width * 0.86;
            height: self.width;
            border-radius: self.width / 2;
            border-width: root.width / 16;
            border-color: #f5a524;
        }
        if root.state == OrbState.waiting : Rectangle {
            property <float> pulse: (1 - cos(mod(animation-tick() / 1ms, 1400) / 1400 * 360deg)) / 2;
            width: root.core * (0.8 + 0.2 * self.pulse);
            height: self.width;
            border-radius: self.width / 2;
            opacity: 0.55 + 0.45 * self.pulse;
            background: #f5a524;
        }
    }

    export component Island inherits Window {
        no-frame: true;
        always-on-top: true;
        background: transparent;
        width: 720px;
        height: 320px;
        title: "Nimbus";

        in property <OrbState> state: OrbState.idle;
        in property <bool> open: false;

        // The island grows with a little overshoot and folds the same way.
        property <length> island-w: root.open ? 640px : 288px;
        property <length> island-h: root.open ? 160px : 32px;
        animate island-w, island-h { duration: 420ms; easing: cubic-bezier(0.3, 1.25, 0.4, 1); }

        Rectangle {
            x: (root.width - root.island-w) / 2;
            y: 0;
            width: root.island-w;
            height: root.island-h;
            background: black;
            border-bottom-left-radius: root.open ? 22px : 14px;
            border-bottom-right-radius: self.border-bottom-left-radius;
            animate border-bottom-left-radius { duration: 420ms; }
            clip: true;

            // Folded: the time between the orb and the right edge.
            Text {
                x: 54px;
                y: 0;
                width: parent.width - 108px;
                height: 32px;
                horizontal-alignment: center;
                vertical-alignment: center;
                text: "14:32";
                color: #f5f6f8;
                font-size: 12.5px;
                font-weight: 500;
                opacity: root.open ? 0 : 1;
                animate opacity { duration: 150ms; }
            }

            // Open: one card, as a permission request would look.
            Rectangle {
                x: 12px;
                y: 42px;
                width: 616px;
                height: 106px;
                border-radius: 16px;
                background: #141518;
                opacity: root.open ? 1 : 0;
                animate opacity { duration: 220ms; }

                Text {
                    x: 100px;
                    y: 20px;
                    text: "Claude Code · nimbus";
                    color: #8e939c;
                    font-size: 11.5px;
                }
                Text {
                    x: 100px;
                    y: 38px;
                    text: "Darf Claude das ausführen?";
                    color: #f5f6f8;
                    font-size: 15px;
                    font-weight: 600;
                }
                Text {
                    x: 100px;
                    y: 62px;
                    text: "npm test --workspace";
                    color: #9398a1;
                    font-size: 12px;
                    font-family: "Cascadia Mono";
                }
            }

            Orb {
                x: root.open ? 34px : 21px;
                y: root.open ? 66px : 5px;
                width: root.open ? 58px : 22px;
                height: self.width;
                state: root.state;
                animate x, y, width { duration: 420ms; easing: cubic-bezier(0.3, 1.25, 0.4, 1); }
            }
        }
    }
}

const PANEL_W: f32 = 720.0;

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

    slint::run_event_loop()
}
