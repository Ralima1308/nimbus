// The folded island's clock: the local time in 24 hours, or 12 with AM/PM as
// the settings say, woken once a minute just after it turns (coucou-windows'
// views/clock.ts tickClock).

use std::time::Duration;

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// "09:05" in 24 hours, "9:05 AM" in 12.
pub fn text(hour: u16, minute: u16, h24: bool) -> String {
    if h24 {
        return format!("{hour:02}:{minute:02}");
    }
    let half = if hour < 12 { "AM" } else { "PM" };
    let h = match hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{h}:{minute:02} {half}")
}

/// From this second and millisecond of the minute to just after the next one
/// begins. The 50 ms keep a timer that fires a touch early from showing the
/// old minute again.
pub fn until_next_minute(second: u16, millis: u16) -> Duration {
    let into = Duration::from_secs(second.min(59).into()) + Duration::from_millis(millis.min(999).into());
    Duration::from_secs(60) - into + Duration::from_millis(50)
}

/// The time now, and how long until the next minute.
pub fn now(h24: bool) -> (String, Duration) {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    (text(t.wHour, t.wMinute, h24), until_next_minute(t.wSecond, t.wMilliseconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_has_two_digits_each() {
        assert_eq!(text(9, 5, true), "09:05");
        assert_eq!(text(0, 0, true), "00:00");
        assert_eq!(text(23, 59, true), "23:59");
    }

    #[test]
    fn twelve_hours_count_from_twelve_with_am_and_pm() {
        assert_eq!(text(0, 5, false), "12:05 AM");
        assert_eq!(text(9, 5, false), "9:05 AM");
        assert_eq!(text(12, 0, false), "12:00 PM");
        assert_eq!(text(19, 30, false), "7:30 PM");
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
