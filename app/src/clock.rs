// The folded island's clock: the local time, 24 hours, woken once a minute
// just after it turns (coucou-windows' views/clock.ts tickClock). Choosing 12
// hours comes with the settings window.

use std::time::Duration;

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// "09:05".
pub fn text(hour: u16, minute: u16) -> String {
    format!("{hour:02}:{minute:02}")
}

/// From this second and millisecond of the minute to just after the next one
/// begins. The 50 ms keep a timer that fires a touch early from showing the
/// old minute again.
pub fn until_next_minute(second: u16, millis: u16) -> Duration {
    let into = Duration::from_secs(second.min(59).into()) + Duration::from_millis(millis.min(999).into());
    Duration::from_secs(60) - into + Duration::from_millis(50)
}

/// The time now, and how long until the next minute.
pub fn now() -> (String, Duration) {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    (text(t.wHour, t.wMinute), until_next_minute(t.wSecond, t.wMilliseconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_has_two_digits_each() {
        assert_eq!(text(9, 5), "09:05");
        assert_eq!(text(0, 0), "00:00");
        assert_eq!(text(23, 59), "23:59");
    }

    #[test]
    fn the_clock_wakes_just_after_the_minute_turns() {
        assert_eq!(until_next_minute(0, 0), Duration::from_millis(60_050));
        assert_eq!(until_next_minute(59, 999), Duration::from_millis(51));
        assert_eq!(until_next_minute(30, 500), Duration::from_millis(29_550));
    }

    #[test]
    fn a_leap_second_still_waits_a_moment() {
        assert_eq!(until_next_minute(60, 0), Duration::from_millis(1050));
    }
}
