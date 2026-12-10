// The music at the folded island's right end and the orb's beat (the owner,
// 2026-11-18/19; first built for the blob of PR #43): how loud the current
// player plays now (music.rs: Spotify, a browser, …), read from Windows' peak
// meter of its audio sessions on the default playback device on a thread of
// its own, and the four bar heights drawn from it. A player whose program
// cannot be told from its id (Firefox) is heard by every app's sound.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::Interface;

use crate::log;

/// While nothing is heard, the player's sessions are looked up again this
/// often: it may have started since, or moved to another device (a headset
/// plugged in), which leaves the old session silent.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// The listener reads the level this often, as the bars are drawn.
const READ_EVERY: Duration = Duration::from_millis(33);

/// Spotify's level, read on a thread of its own while the music shows: a
/// lookup of its sessions took 63 ms on the laptop (2026-11-18), too long
/// for the UI thread in the middle of a motion. Dropping it stops the
/// thread.
pub struct Listener {
    level: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
}

impl Listener {
    pub fn start() -> Listener {
        Listener::spawn(|| {
            let mut meter = Meter::new();
            move || meter.level()
        })
    }

    /// Reads with what `make` gives, on its thread, until dropped.
    fn spawn<F: FnMut() -> f32>(make: impl FnOnce() -> F + Send + 'static) -> Listener {
        let level = Arc::new(AtomicU32::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopped) = (level.clone(), stop.clone());
        let spawned = std::thread::Builder::new().name("nimbus-meter".into()).spawn(move || {
            let mut read = make();
            while !stopped.load(Ordering::Relaxed) {
                shared.store(read().to_bits(), Ordering::Relaxed);
                std::thread::sleep(READ_EVERY);
            }
        });
        if let Err(err) = spawned {
            log::line(format!("music: the meter's thread did not start: {err}"));
        }
        Listener { level, stop }
    }

    /// The last level read, 0 to 1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Spotify's peak meters, read on the thread that made them (the
/// listener's).
pub struct Meter {
    meters: Vec<IAudioMeterInformation>,
    looked: Option<Instant>,
    logged: bool,
    /// The player the meters belong to: another one is looked up at once.
    player: String,
}

impl Meter {
    pub fn new() -> Meter {
        crate::apps::com();
        Meter { meters: Vec::new(), looked: None, logged: false, player: String::new() }
    }

    /// How loud Spotify plays now, 0 to 1: the highest peak of its sessions
    /// on the default playback device; 0 when there is none.
    pub fn level(&mut self) -> f32 {
        let player = crate::music::player();
        let heard = self.peak();
        let same = player == self.player;
        if same && (heard > 0.0 || self.looked.is_some_and(|at| at.elapsed() < LOOK_EVERY)) {
            return heard;
        }
        self.looked = Some(Instant::now());
        self.player = player;
        match player_meters(&self.player) {
            Ok(meters) => self.meters = meters,
            Err(err) => {
                self.meters.clear();
                if !std::mem::replace(&mut self.logged, true) {
                    log::line(format!("music: the player's level cannot be read: {err}"));
                }
            }
        }
        self.peak()
    }

    fn peak(&self) -> f32 {
        self.meters.iter().filter_map(|m| unsafe { m.GetPeakValue() }.ok()).fold(0.0, f32::max).clamp(0.0, 1.0)
    }
}

/// The peak meters of the player's audio sessions on the default playback
/// device; every app's but Nimbus' when none of them is the player's program.
fn player_meters(player: &str) -> windows::core::Result<Vec<IAudioMeterInformation>> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        let own = std::process::id();
        let (mut mine, mut every) = (Vec::new(), Vec::new());
        for i in 0..sessions.GetCount()? {
            let Ok(session) = sessions.GetSession(i) else { continue };
            let Ok(pid) = session.cast::<IAudioSessionControl2>().and_then(|s| s.GetProcessId()) else { continue };
            let Ok(meter) = session.cast::<IAudioMeterInformation>() else { continue };
            if pid == 0 || pid == own {
                continue;
            }
            if crate::capture::exe_path(pid).is_some_and(|path| crate::music::is_player_exe(player, &path)) {
                mine.push(meter);
            } else {
                every.push(meter);
            }
        }
        Ok(if !mine.is_empty() || player.is_empty() { mine } else { every })
    }
}

/// Heights in px of the music's four bars for a `level` from 0 to 1, `t`
/// seconds on: 4 px at silence, up to 14 px loud, each bar with its own
/// slow wobble so the four do not move in step.
pub fn bars(level: f32, t: f32) -> [f32; 4] {
    const SPEED: [f32; 4] = [5.3, 7.1, 6.2, 8.4];
    const PHASE: [f32; 4] = [0.0, 1.7, 3.1, 4.6];
    // The square root, as the ear hears a peak's amplitude.
    let loud = level.clamp(0.0, 1.0).sqrt();
    std::array::from_fn(|i| {
        let wobble = 0.775 + 0.225 * (t * SPEED[i] + PHASE[i]).sin();
        4.0 + 10.0 * (loud * wobble).min(1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times() -> impl Iterator<Item = f32> {
        (0..1200).map(|i| i as f32 * 0.05)
    }

    #[test]
    fn silence_lays_the_bars_down() {
        for t in [0.0, 0.3, 1.7] {
            assert_eq!(bars(0.0, t), [4.0; 4]);
        }
    }

    #[test]
    fn loud_music_moves_them_within_their_range() {
        assert!(times().all(|t| bars(1.0, t).iter().all(|h| (4.0..=14.0).contains(h))));
        assert!(times().any(|t| {
            let b = bars(1.0, t);
            b.iter().any(|h| (h - b[0]).abs() > 0.5)
        }), "the four do not move in step");
    }

    #[test]
    fn louder_is_taller() {
        let mean = |level: f32| times().map(|t| bars(level, t).iter().sum::<f32>()).sum::<f32>();
        assert!(mean(0.8) > mean(0.2));
    }

    #[test]
    fn the_listener_reads_on_its_own_thread_until_dropped() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, Ordering};
        let reads = Arc::new(AtomicU32::new(0));
        let counted = reads.clone();
        let listener = Listener::spawn(move || {
            move || {
                counted.fetch_add(1, Ordering::Relaxed);
                0.5
            }
        });
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(listener.level(), 0.5);
        assert!(reads.load(Ordering::Relaxed) >= 2, "it keeps reading");
        drop(listener);
        std::thread::sleep(Duration::from_millis(100));
        let after = reads.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(reads.load(Ordering::Relaxed), after, "it stopped");
    }

    /// Spotify's level now, and how long a lookup of its sessions takes on
    /// the thread that reads it (run by hand, while it plays and while it
    /// is paused: `cargo test -- --ignored --nocapture spotify_level`).
    #[test]
    #[ignore]
    fn spotify_level_now() {
        let mut meter = Meter::new();
        for _ in 0..10 {
            let start = Instant::now();
            let level = meter.level();
            println!("{level:.3} in {:?}", start.elapsed());
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}
