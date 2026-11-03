// Step 1 of the Nimbus prototype: can Slint draw a frameless, always-on-top
// window whose background is see-through pixel by pixel, and with which
// renderer? Pick one with SLINT_BACKEND (winit-femtovg, winit-skia,
// winit-software, ...).

// No console window next to the island.
#![windows_subsystem = "windows"]

slint::slint! {
    export component Probe inherits Window {
        no-frame: true;
        always-on-top: true;
        background: transparent;
        width: 720px;
        height: 320px;

        Rectangle {
            x: (parent.width - 288px) / 2;
            y: 0;
            width: 288px;
            height: 32px;
            background: black;
            border-bottom-left-radius: 14px;
            border-bottom-right-radius: 14px;
        }
        Rectangle {
            x: (parent.width - 288px) / 2 + 22px;
            y: 6px;
            width: 20px;
            height: 20px;
            border-radius: 10px;
            background: @radial-gradient(circle, #ffffff 0%, #d4d7dd 55%, #6b7079 100%);
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let probe = Probe::new()?;
    let screen_w = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
        )
    };
    let scale = probe.window().scale_factor();
    let w = (720.0 * scale) as i32;
    probe.window().set_position(slint::PhysicalPosition::new((screen_w - w) / 2, 0));
    probe.run()
}
