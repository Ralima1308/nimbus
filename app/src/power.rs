// Plugged in or out, and Windows' energy saver turning on (the owner,
// 2026-11-15: the battery warning follows Windows' own energy saver and its
// threshold, not one of Nimbus'). Windows calls back on a thread of its own
// when either changes (PowerSettingRegisterNotification); right after
// registering it reports the current state, which matches what was read at
// the start and so counts as no change. A machine without a battery (the PC)
// watches nothing.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows_sys::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, GetSystemPowerStatus, POWERBROADCAST_SETTING, PowerSettingRegisterNotification,
    SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_POWERSETTINGCHANGE};
use windows_sys::core::GUID;

use crate::log;
use crate::state::Power;

/// The power source: 0 mains, 1 battery, 2 a short-term source (winnt.h).
const GUID_ACDC_POWER_SOURCE: GUID = GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548);
/// The energy saver: 0 off, 1 standard, 2 high savings (winnt.h of SDK
/// 10.0.26100, "used instead of GUID_POWER_SAVING_STATUS starting in
/// Germanium").
const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);
/// The battery saver before Germanium (24H2): 0 off, 1 on.
const GUID_POWER_SAVING_STATUS: GUID = GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5);

/// Plugged in, the battery reports charging a moment later: read after this.
const SETTLE: Duration = Duration::from_millis(1500);

struct Watch {
    report: Box<dyn Fn(Power) + Send + Sync>,
    /// On mains, and the energy saver on, as last known.
    last: Mutex<(bool, bool)>,
}

static WATCH: OnceLock<Watch> = OnceLock::new();

/// The battery: its charge in percent, charging, and on mains. None without
/// one, or while Windows does not know its charge.
struct Battery {
    percent: u8,
    charging: bool,
    mains: bool,
    saver: bool,
}

fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return None;
    }
    // 128: no system battery; 255: unknown.
    if s.BatteryFlag & 128 != 0 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100 {
        return None;
    }
    Some(Battery {
        percent: s.BatteryLifePercent,
        charging: s.BatteryFlag & 8 != 0,
        mains: s.ACLineStatus == 1,
        saver: s.SystemStatusFlag == 1,
    })
}

/// Reports each change on a thread of Windows'. Nothing without a battery.
pub fn start(report: impl Fn(Power) + Send + Sync + 'static) {
    let Some(now) = battery() else {
        log::line("power: no battery, nothing to watch");
        return;
    };
    if WATCH.set(Watch { report: Box::new(report), last: Mutex::new((now.mains, now.saver)) }).is_err() {
        return;
    }
    register(&GUID_ACDC_POWER_SOURCE, "power source");
    if !register(&GUID_ENERGY_SAVER_STATUS, "energy saver") {
        register(&GUID_POWER_SAVING_STATUS, "battery saver");
    }
}

fn register(guid: &GUID, what: &str) -> bool {
    // Windows keeps the pointer: the parameters live as long as Nimbus.
    let params: &'static mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(changed),
        Context: std::ptr::null_mut(),
    }));
    let mut handle = std::ptr::null_mut();
    let rc = unsafe {
        PowerSettingRegisterNotification(guid, DEVICE_NOTIFY_CALLBACK, (params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(), &mut handle)
    };
    if rc != 0 {
        log::line(format!("power: could not watch the {what}: error {rc}"));
    }
    rc == 0
}

fn same(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

unsafe extern "system" fn changed(_context: *const core::ffi::c_void, kind: u32, setting: *const core::ffi::c_void) -> u32 {
    if kind != PBT_POWERSETTINGCHANGE || setting.is_null() {
        return 0;
    }
    let setting = unsafe { &*(setting as *const POWERBROADCAST_SETTING) };
    if setting.DataLength < 4 {
        return 0;
    }
    let value = unsafe { std::ptr::read_unaligned(setting.Data.as_ptr() as *const u32) };
    let Some(watch) = WATCH.get() else { return 0 };
    let guid = setting.PowerSetting;
    if same(&guid, &GUID_ACDC_POWER_SOURCE) {
        let mains = value == 0;
        let changed = {
            let mut last = watch.last.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut last.0, mains) != mains
        };
        if changed {
            log::line(format!("power: {}", if mains { "plugged in" } else { "unplugged" }));
            // Off Windows' thread: the battery says charging only a moment later.
            let _ = std::thread::Builder::new().name("nimbus-power".into()).spawn(move || {
                if mains {
                    std::thread::sleep(SETTLE);
                }
                let Some(b) = battery() else { return };
                let power = match (b.mains, b.charging) {
                    (true, true) => Power::Charging(b.percent),
                    (true, false) => Power::Plugged(b.percent),
                    (false, _) => Power::Battery(b.percent),
                };
                (watch.report)(power);
            });
        }
    } else if same(&guid, &GUID_ENERGY_SAVER_STATUS) || same(&guid, &GUID_POWER_SAVING_STATUS) {
        let on = value != 0;
        let changed = {
            let mut last = watch.last.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut last.1, on) != on
        };
        if changed {
            log::line(format!("power: energy saver {}", if on { "on" } else { "off" }));
        }
        if changed && on {
            if let Some(b) = battery() {
                (watch.report)(Power::Saver(b.percent));
            }
        }
    }
    0
}
