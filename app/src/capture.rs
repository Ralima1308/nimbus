// What uses the microphone and the camera (the owner, 2026-11-15). Windows
// 26H2 no longer writes this to the consent store in the registry (its last
// entries there are from 2026-11-06; a Discord call left none), so it is
// asked where it happens:
// - the microphone: an app recording has an active audio session on a
//   capture device (WASAPI: IAudioSessionManager2 per device);
// - the camera: Media Foundation's sensor activity monitor reports which
//   processes stream from a camera.
// Both call back on Windows' threads; a thread of Nimbus' own reads the
// sessions again then and reports when the apps differ. Nothing on a timer.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE,
    DEVICE_STATE_ACTIVE, EDataFlow, ERole, IAudioSessionControl, IAudioSessionControl2, IAudioSessionEvents,
    IAudioSessionEvents_Impl, IAudioSessionManager2, IAudioSessionNotification, IAudioSessionNotification_Impl,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eCapture,
};
use windows::Win32::Media::MediaFoundation::{
    IMFSensorActivitiesReport, IMFSensorActivitiesReportCallback, IMFSensorActivitiesReportCallback_Impl,
    IMFSensorActivityMonitor, MF_VERSION, MFCreateSensorActivityMonitor, MFSTARTUP_LITE, MFStartup,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::core::{BOOL, GUID, Interface, PCWSTR, Ref, implement};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};

use crate::log;
use crate::state::Capture;

/// Windows changes sessions in a few steps: read once they have settled.
const SETTLE: Duration = Duration::from_millis(150);

/// What woke the reading thread.
enum Wake {
    /// A session started, changed its state or went.
    Sessions,
    /// A capture device came, went or changed: its sessions are asked anew.
    Devices,
    /// A camera's processes streaming now, by the camera's symbolic link.
    Camera(String, HashSet<u32>),
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reports what uses the microphone and the camera once at the start and at
/// each change, from a thread of its own.
pub fn start(report: impl Fn(Capture) + Send + 'static) {
    let _ = std::thread::Builder::new().name("nimbus-capture".into()).spawn(move || {
        if let Err(err) = watch(report) {
            log::line(format!("capture: stopped: {err}"));
        }
    });
}

fn watch(report: impl Fn(Capture)) -> windows::core::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
    let (tx, rx) = channel();
    // The camera: kept alive while Nimbus runs.
    let _monitor: Option<IMFSensorActivityMonitor> = unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE)
            .and_then(|_| {
                let callback: IMFSensorActivitiesReportCallback = CameraWatch { tx: tx.clone() }.into();
                let monitor = MFCreateSensorActivityMonitor(&callback)?;
                monitor.Start()?;
                Ok(monitor)
            })
            .inspect_err(|err| log::line(format!("capture: no camera monitor: {err}")))
            .ok()
    };
    let devices: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let device_watch: IMMNotificationClient = DeviceWatch { tx: tx.clone() }.into();
    unsafe { devices.RegisterEndpointNotificationCallback(&device_watch)? };
    let mut audio = Audio::new(tx);
    audio.open(&devices);
    let mut cameras: HashMap<String, HashSet<u32>> = HashMap::new();
    let mut names = Names::default();
    let mut last: Option<Capture> = None;
    loop {
        let mic = audio.recording();
        let cam: HashSet<u32> = cameras.values().flatten().copied().collect();
        let now = Capture { mic: names.of(&mic), cam: names.of(&cam) };
        if last.as_ref() != Some(&now) {
            log::line(format!("capture: microphone {:?}, camera {:?}", now.mic, now.cam));
            report(now.clone());
            last = Some(now);
        }
        let Ok(first) = rx.recv() else { return Ok(()) };
        std::thread::sleep(SETTLE);
        let mut reopen = false;
        for wake in std::iter::once(first).chain(drain(&rx)) {
            match wake {
                Wake::Sessions => {}
                Wake::Devices => reopen = true,
                Wake::Camera(link, pids) => {
                    cameras.insert(link, pids);
                }
            }
        }
        if reopen {
            audio.open(&devices);
        }
    }
}

fn drain(rx: &Receiver<Wake>) -> Vec<Wake> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

/// The capture devices' session managers, and the sessions on them, each
/// with the watch on its state.
struct Audio {
    tx: Sender<Wake>,
    managers: Vec<(IAudioSessionManager2, IAudioSessionNotification)>,
    sessions: HashMap<String, (IAudioSessionControl, IAudioSessionEvents)>,
}

impl Audio {
    fn new(tx: Sender<Wake>) -> Self {
        Audio { tx, managers: Vec::new(), sessions: HashMap::new() }
    }

    /// The active capture devices' session managers, anew.
    fn open(&mut self, devices: &IMMDeviceEnumerator) {
        self.close();
        let found = unsafe { devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) };
        let Ok(found) = found else { return };
        let count = unsafe { found.GetCount() }.unwrap_or(0);
        for i in 0..count {
            let manager = unsafe { found.Item(i).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)) };
            let Ok(manager) = manager else { continue };
            // Windows tells of new sessions only once they have been asked for.
            let _ = unsafe { manager.GetSessionEnumerator() };
            let watch: IAudioSessionNotification = SessionsWatch { tx: self.tx.clone() }.into();
            if unsafe { manager.RegisterSessionNotification(&watch) }.is_ok() {
                self.managers.push((manager, watch));
            }
        }
    }

    fn close(&mut self) {
        for (control, watch) in self.sessions.drain().map(|(_, s)| s) {
            let _ = unsafe { control.UnregisterAudioSessionNotification(&watch) };
        }
        for (manager, watch) in self.managers.drain(..) {
            let _ = unsafe { manager.UnregisterSessionNotification(&watch) };
        }
    }

    /// The processes recording now. Each session met is watched for its
    /// state from now on; one that has expired is let go.
    fn recording(&mut self) -> HashSet<u32> {
        let own = std::process::id();
        let mut pids = HashSet::new();
        let mut seen = HashSet::new();
        for (manager, _) in &self.managers {
            let Ok(list) = (unsafe { manager.GetSessionEnumerator() }) else { continue };
            let count = unsafe { list.GetCount() }.unwrap_or(0);
            for i in 0..count {
                let Ok(control) = (unsafe { list.GetSession(i) }) else { continue };
                let Ok(control2) = control.cast::<IAudioSessionControl2>() else { continue };
                let Some(id) = session_id(&control2) else { continue };
                let state = unsafe { control.GetState() }.unwrap_or(AudioSessionStateExpired);
                if state == AudioSessionStateExpired {
                    continue;
                }
                seen.insert(id.clone());
                if !self.sessions.contains_key(&id) {
                    let watch: IAudioSessionEvents = SessionWatch { tx: self.tx.clone() }.into();
                    if unsafe { control.RegisterAudioSessionNotification(&watch) }.is_ok() {
                        self.sessions.insert(id, (control.clone(), watch));
                    }
                }
                // S_OK (0): Windows' own sounds.
                if state == AudioSessionStateActive && unsafe { control2.IsSystemSoundsSession() }.0 != 0 {
                    if let Ok(pid) = unsafe { control2.GetProcessId() } {
                        if pid != 0 && pid != own {
                            pids.insert(pid);
                        }
                    }
                }
            }
        }
        let gone: Vec<String> = self.sessions.keys().filter(|id| !seen.contains(*id)).cloned().collect();
        for id in gone {
            if let Some((control, watch)) = self.sessions.remove(&id) {
                let _ = unsafe { control.UnregisterAudioSessionNotification(&watch) };
            }
        }
        pids
    }
}

fn session_id(control: &IAudioSessionControl2) -> Option<String> {
    let id = unsafe { control.GetSessionInstanceIdentifier() }.ok()?;
    let text = unsafe { id.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(id.0 as *const _)) };
    text
}

#[implement(IAudioSessionNotification)]
struct SessionsWatch {
    tx: Sender<Wake>,
}

impl IAudioSessionNotification_Impl for SessionsWatch_Impl {
    fn OnSessionCreated(&self, _session: Ref<IAudioSessionControl>) -> windows::core::Result<()> {
        let _ = self.tx.send(Wake::Sessions);
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
struct SessionWatch {
    tx: Sender<Wake>,
}

impl IAudioSessionEvents_Impl for SessionWatch_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> windows::core::Result<()> {
        let _ = self.tx.send(Wake::Sessions);
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> windows::core::Result<()> {
        let _ = self.tx.send(Wake::Sessions);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceWatch {
    tx: Sender<Wake>,
}

impl IMMNotificationClient_Impl for DeviceWatch_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        let _ = self.tx.send(Wake::Devices);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        let _ = self.tx.send(Wake::Devices);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        let _ = self.tx.send(Wake::Devices);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

#[implement(IMFSensorActivitiesReportCallback)]
struct CameraWatch {
    tx: Sender<Wake>,
}

impl IMFSensorActivitiesReportCallback_Impl for CameraWatch_Impl {
    fn OnActivitiesReport(&self, reports: Ref<IMFSensorActivitiesReport>) -> windows::core::Result<()> {
        let Some(reports) = reports.as_ref() else { return Ok(()) };
        for i in 0..unsafe { reports.GetCount() }? {
            let report = unsafe { reports.GetActivityReport(i) }?;
            let mut link = [0u16; 512];
            let mut len = 0u32;
            unsafe { report.GetSymbolicLink(&mut link, &mut len) }?;
            let link = String::from_utf16_lossy(&link[..(len as usize).min(link.len())]).trim_end_matches('\0').to_string();
            let mut pids = HashSet::new();
            for j in 0..unsafe { report.GetProcessCount() }? {
                let activity = unsafe { report.GetProcessActivity(j) }?;
                if unsafe { activity.GetStreamingState() }?.as_bool() {
                    pids.insert(unsafe { activity.GetProcessId() }?);
                }
            }
            let _ = self.tx.send(Wake::Camera(link, pids));
        }
        Ok(())
    }
}

/// The apps' names, kept by exe once found.
#[derive(Default)]
struct Names {
    known: HashMap<String, String>,
}

impl Names {
    /// The names of the apps these processes are, sorted, each once.
    fn of(&mut self, pids: &HashSet<u32>) -> Vec<String> {
        let mut apps: Vec<String> = pids.iter().filter_map(|pid| exe_path(*pid)).map(|path| self.name(&path)).collect();
        apps.sort();
        apps.dedup();
        apps
    }

    /// An exe's file description ("Discord", "Microsoft Teams"), else its name.
    fn name(&mut self, path: &str) -> String {
        if let Some(name) = self.known.get(path) {
            return name.clone();
        }
        let name = file_description(path).unwrap_or_else(|| {
            let file = path.rsplit('\\').next().unwrap_or(path);
            let lower = file.to_lowercase();
            if lower.ends_with(".exe") { file[..file.len() - 4].to_string() } else { file.to_string() }
        });
        self.known.insert(path.to_string(), name.clone());
        name
    }
}

pub(crate) fn exe_path(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(process) };
    (ok != 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}

fn file_description(path: &str) -> Option<String> {
    let path = wide(path);
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut()) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |sub: &str| -> Option<(*const u8, u32)> {
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let ok = unsafe { VerQueryValueW(data.as_ptr().cast(), wide(sub).as_ptr(), &mut ptr, &mut len) };
        (ok != 0 && !ptr.is_null() && len > 0).then_some((ptr as *const u8, len))
    };
    // The first language and code page the file has.
    let (ptr, len) = query(r"\VarFileInfo\Translation")?;
    if len < 4 {
        return None;
    }
    let (lang, page) = unsafe { (std::ptr::read_unaligned(ptr as *const u16), std::ptr::read_unaligned(ptr.add(2) as *const u16)) };
    let (ptr, len) = query(&format!(r"\StringFileInfo\{lang:04x}{page:04x}\FileDescription"))?;
    let text = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    let name = String::from_utf16_lossy(&text[..end]).trim().to_string();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What records from a microphone now (run by hand during a call:
    /// `cargo test -- --ignored --nocapture capture`).
    #[test]
    #[ignore]
    fn what_records_now() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.unwrap();
        let devices: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        let (tx, _rx) = channel();
        let mut audio = Audio::new(tx);
        audio.open(&devices);
        let pids = audio.recording();
        println!("devices {}, sessions {}, recording {:?}", audio.managers.len(), audio.sessions.len(), Names::default().of(&pids));
        audio.close();
    }
}
