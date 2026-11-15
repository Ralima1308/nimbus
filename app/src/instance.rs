// One Nimbus per user session. A second start (the Start menu again, the Run
// key next to a running one) finds the named event the first one made, sets
// it and quits; the first one hears it and shows its island (the owner,
// 2026-11-15: two islands stacked on each other). The name lives in the
// session's own namespace, so other users' Nimbus are not in the way.

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};

use crate::log;

const NAME: &str = "Local\\Nimbus-started-again";

/// This process is the Nimbus of this session.
pub struct First(isize);

/// The first Nimbus of this session, or None after telling the running one
/// that it was started again: then this process quits.
pub fn claim() -> Option<First> {
    let name: Vec<u16> = NAME.encode_utf16().chain(Some(0)).collect();
    // Auto-reset, not set: each SetEvent wakes the waiting thread once.
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    if event.is_null() {
        // Without the event Nimbus still runs; a second start is not caught.
        log::line("instance: no event, a second start is not caught");
        return Some(First(0));
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { SetEvent(event) };
        return None;
    }
    Some(First(event as isize))
}

impl First {
    /// `again` runs, on a thread of its own, each time Nimbus is started again.
    pub fn listen(self, again: impl Fn() + Send + 'static) {
        if self.0 == 0 {
            return;
        }
        let event = self.0;
        let spawned = std::thread::Builder::new().name("nimbus-instance".into()).spawn(move || {
            while unsafe { WaitForSingleObject(event as HANDLE, INFINITE) } == WAIT_OBJECT_0 {
                again();
            }
        });
        if let Err(err) = spawned {
            log::line(format!("instance: no thread: {err}"));
        }
    }
}
