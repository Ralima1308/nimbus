// Taken from coucou-windows (MIT, © 2026 Louis Raillé): src/views/songtitle.ts (the slide), src/views/clock.ts (turnOrder and the digits' roll) and src/core/spotify.ts (stepSong), with the keyframes worked out here for a timer instead of the browser's animations.

// The folded island's middle: the clock, the session's line, the song or do
// not disturb's moon, and how a change there moves (the design pass of
// 2026-11-04). Another kind of content or another song slides in, the
// session's line crossfades to its next step, and the clock's digits roll
// like a counter's. main.rs draws a frame every 16 ms while something moves,
// and none once it rests.

use std::time::Instant;

use crate::motion::bezier;
use crate::state::{Orb, Power};

// The slide, refined after Apple's guidelines (board "Nimbus · Bewegung,
// verfeinert", the owner's pick 2026-11-05), in ms: the old content goes
// 12 px to the left and fades in 200; the new one starts 120 after the change
// and comes in from 24 px on a spring (400 ms, bounce 0.1), at rest 640
// later (760 after the change).
const OUT: f32 = 200.0;
const OUT_DX: f32 = 12.0;
const IN: f32 = 640.0;
const IN_DELAY: f32 = 120.0;
const IN_DX: f32 = 24.0;
const IN_SPRING: f32 = 400.0;
const IN_BOUNCE: f32 = 0.1;
/// The session's line, a step on: a crossfade, in ms.
const FADE: f32 = 120.0;
// The clock and the song fade out and in where they stand, one after the
// other, in ms: the old one out in 150, then the new one in, in 200 (the
// owner, 2026-11-19: not "seitlich reinknallen", and no growing or
// narrowing either, "einfach ein einfaches aus und einblenden"; overlapping,
// the two texts ran into each other).
const SWAP_OUT: f32 = 150.0;
const SWAP_IN: f32 = 200.0;
// The roll (clock.ts): a digit turns over in 560 ms, each one to its left
// 110 ms later (the carry), springing 12% of its window past its place at 72%
// of its turn.
const TURN: f32 = 560.0;
const STAGGER: f32 = 110.0;
const OVERSHOOT: f32 = 0.12;
const OVERSHOOT_AT: f32 = 0.72;
/// Spotify's songs kept for telling a skip back.
const SONGS_KEPT: usize = 50;

/// What stands in the middle of the folded island.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// The time, "09:05".
    Clock(String),
    /// The session's line and the state it belongs to.
    Session(Orb, String),
    /// "Title · Artist".
    Song(String),
    /// Do not disturb: the minutes left ("24 min"), empty without an end.
    Dnd(String),
    /// Plugged in or out, or the energy saver on, for a few seconds.
    Power(Power),
}

/// How the middle changes.
#[derive(Debug, PartialEq)]
pub enum Change {
    /// At once.
    Cut,
    /// The old content slides off and the new one comes in, right to left;
    /// mirrored for a song skipped back.
    Slide { back: bool },
    /// The clock and the song: the old one fades out where it stands, then
    /// the new one fades in.
    Swap,
    /// The session's line, a step on.
    Fade,
    /// The clock's digits that changed, by their place, rightmost first.
    Roll(Vec<usize>),
}

/// How the middle goes from `from` to `to`, `back` when the song is the one
/// before; None when nothing changes. Another kind slides right to left,
/// another song too, the session's line crossfades, the clock rolls when the
/// two times line up digit for digit, and do not disturb's minutes change in
/// place.
pub fn change(from: &Content, to: &Content, back: bool) -> Option<Change> {
    if from == to {
        return None;
    }
    Some(match (from, to) {
        (Content::Clock(a), Content::Clock(b)) => turn_order(a, b).map(Change::Roll).unwrap_or(Change::Cut),
        (Content::Session(..), Content::Session(..)) => Change::Fade,
        (Content::Song(_), Content::Song(_)) => Change::Slide { back },
        (Content::Clock(_), Content::Song(_)) | (Content::Song(_), Content::Clock(_)) => Change::Swap,
        (Content::Dnd(_), Content::Dnd(_)) | (Content::Power(_), Content::Power(_)) => Change::Cut,
        _ => Change::Slide { back: false },
    })
}

/// The places of the digits that change from one time to the next, rightmost
/// first: the order a counter turns them. None when the two don't line up
/// digit for digit (another format), which shows the new time at once.
pub fn turn_order(from: &str, to: &str) -> Option<Vec<usize>> {
    let (from, to): (Vec<char>, Vec<char>) = (from.chars().collect(), to.chars().collect());
    if from.len() != to.len() {
        return None;
    }
    let mut order = Vec::new();
    for i in (0..to.len()).rev() {
        if from[i] == to[i] {
            continue;
        }
        if !from[i].is_ascii_digit() || !to[i].is_ascii_digit() {
            return None;
        }
        order.push(i);
    }
    Some(order)
}

/// The leaving content `ms` into the slide: how far it has moved (px, right
/// is +) and its opacity, going right to left.
fn slide_out(ms: f32) -> (f32, f32) {
    let p = bezier([0.4, 0.0, 1.0, 1.0], (ms / OUT).clamp(0.0, 1.0));
    (-OUT_DX * p, 1.0 - p)
}

/// The coming content `ms` into the slide, as `slide_out`: it starts a moment
/// after the change and comes in from the right on a spring.
fn slide_in(ms: f32) -> (f32, f32) {
    let t = ms - IN_DELAY;
    if t <= 0.0 {
        return (IN_DX, 0.0);
    }
    if t >= IN {
        return (0.0, 1.0);
    }
    let p = crate::motion::spring(t, IN_SPRING, IN_BOUNCE);
    (IN_DX * (1.0 - p), p.min(1.0))
}

/// The leaving content's opacity `ms` into the swap.
fn swap_out(ms: f32) -> f32 {
    1.0 - bezier([0.4, 0.0, 1.0, 1.0], (ms / SWAP_OUT).clamp(0.0, 1.0))
}

/// The coming content's opacity `ms` into the swap: once the old one is gone.
fn swap_in(ms: f32) -> f32 {
    bezier([0.0, 0.0, 0.2, 1.0], ((ms - SWAP_OUT) / SWAP_IN).clamp(0.0, 1.0))
}

/// The coming line's opacity `ms` into the crossfade.
fn fade(ms: f32) -> f32 {
    (ms / FADE).clamp(0.0, 1.0)
}

/// Where a digit stands `ms` into its turn, in windows: -1 above its window
/// (the old digit still in place, a window below), 0 in place.
fn roll(ms: f32) -> f32 {
    let t = ms / TURN;
    if t <= 0.0 {
        -1.0
    } else if t < OVERSHOOT_AT {
        -1.0 + (1.0 + OVERSHOOT) * bezier([0.25, 0.6, 0.35, 1.0], t / OVERSHOOT_AT)
    } else if t < 1.0 {
        OVERSHOOT * (1.0 - bezier([0.4, 0.0, 0.6, 1.0], (t - OVERSHOOT_AT) / (1.0 - OVERSHOOT_AT)))
    } else {
        0.0
    }
}

/// How long a roll of `digits` digits lasts, in ms.
fn roll_length(digits: usize) -> f32 {
    digits.saturating_sub(1) as f32 * STAGGER + TURN
}

/// A cell of the clock as the island draws it: a digit in a window of its
/// own, or a run of the rest (":", " PM").
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub text: String,
    /// The digit turning out, a window below the new one; empty at rest.
    pub old: String,
    pub digit: bool,
    /// Where the new digit stands, in windows: -1 above, 0 in place.
    pub turn: f32,
}

/// The clock's cells for `text`, still, and the cell each character is in.
fn cells(text: &str) -> (Vec<Cell>, Vec<usize>) {
    let mut cells: Vec<Cell> = Vec::new();
    let mut places = Vec::new();
    for ch in text.chars() {
        let digit = ch.is_ascii_digit();
        match cells.last_mut() {
            Some(last) if !digit && !last.digit => last.text.push(ch),
            _ => cells.push(Cell { text: ch.to_string(), old: String::new(), digit, turn: 0.0 }),
        }
        places.push(cells.len() - 1);
    }
    (cells, places)
}

/// The clock's cells `ms` into a roll from `from`: each digit in `order`
/// turns over `STAGGER` after the one before it.
fn rolled(text: &str, from: &str, order: &[usize], ms: f32) -> Vec<Cell> {
    let (mut cells, places) = cells(text);
    let old: Vec<char> = from.chars().collect();
    for (rank, &i) in order.iter().enumerate() {
        let t = ms - rank as f32 * STAGGER;
        if let (Some(&c), Some(&o), true) = (places.get(i), old.get(i), t < TURN) {
            cells[c].old = o.to_string();
            cells[c].turn = roll(t);
        }
    }
    cells
}

/// The cells of `content` when it is the clock, still.
fn still_cells(content: &Content) -> Vec<Cell> {
    match content {
        Content::Clock(text) => cells(text).0,
        _ => Vec::new(),
    }
}

/// Spotify's songs in the order they played, for telling a skip back from
/// the next song: like a browser's history.
#[derive(Default)]
struct Songs {
    keys: Vec<String>,
    /// The current song's place in `keys`; None before the first.
    at: Option<usize>,
    /// The song on show, ad or not; None before the first.
    current: Option<String>,
}

impl Songs {
    /// A song reported, playing or not: true when it is the one before. An ad
    /// stays out of the history.
    fn step(&mut self, key: &str, ad: bool) -> bool {
        if self.current.as_deref() == Some(key) {
            return false;
        }
        self.current = Some(key.to_string());
        if ad {
            return false;
        }
        let next = self.at.map_or(0, |at| at + 1);
        if let Some(at) = self.at.filter(|&at| at > 0 && self.keys[at - 1] == key) {
            self.at = Some(at - 1);
            return true;
        }
        if self.keys.get(next).is_some_and(|k| k == key) {
            self.at = Some(next);
        } else if !self.at.and_then(|at| self.keys.get(at)).is_some_and(|k| k == key) {
            // A new song (the one from before an ad counts as on): what was
            // ahead of here is forgotten.
            self.keys.truncate(next);
            self.keys.push(key.to_string());
            if self.keys.len() > SONGS_KEPT {
                self.keys.remove(0);
            }
            self.at = Some(self.keys.len() - 1);
        }
        false
    }
}

/// What moves, since when.
enum Moving {
    Slide { start: Instant, back: bool },
    Swap(Instant),
    Fade(Instant),
    /// The clock's digits turning over from the time before.
    Roll { start: Instant, from: String, order: Vec<usize> },
}

/// The content leaving, from where it stood when it began to.
struct Leaving {
    content: Content,
    dx: f32,
    opacity: f32,
}

/// One layer of the middle at a moment: moved `dx` px (right is +), at
/// `opacity`, with the clock's cells when it is the clock.
#[derive(Debug, PartialEq)]
pub struct Layer {
    pub content: Content,
    pub dx: f32,
    pub opacity: f32,
    pub cells: Vec<Cell>,
}

/// The middle as the island draws it at a moment.
#[derive(Debug)]
pub struct Frame {
    /// What stands there, or comes in.
    pub now: Layer,
    /// What leaves, while it shows.
    pub leaving: Option<Layer>,
    /// Something slides: the middle's ends soften.
    pub sliding: bool,
    /// Another frame follows.
    pub moving: bool,
}

/// The middle and its motion.
pub struct Middle {
    now: Content,
    leaving: Option<Leaving>,
    moving: Option<Moving>,
    /// On screen at the last change: the island folded.
    shown: bool,
    songs: Songs,
    /// The last song reported was the one before.
    back: bool,
}

fn ms(start: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(start).as_secs_f32() * 1000.0
}

fn mirror(dx: f32, back: bool) -> f32 {
    if back { -dx } else { dx }
}

impl Middle {
    pub fn new() -> Self {
        Middle {
            now: Content::Clock(String::new()),
            leaving: None,
            moving: None,
            shown: false,
            songs: Songs::default(),
            back: false,
        }
    }

    /// Spotify reported a song, playing or not: if it is the one before, it
    /// slides in the other way.
    pub fn song(&mut self, title: &str, artist: &str) {
        self.back = self.songs.step(&format!("{title}\u{1f}{artist}"), artist.is_empty());
    }

    /// The middle as it is now, `shown` while the island is folded. A change
    /// on screen starts its motion; off screen, or coming on, it is there at
    /// once, and a motion running then ends.
    pub fn show(&mut self, content: Content, shown: bool, now: Instant) {
        let back = std::mem::take(&mut self.back);
        let was = std::mem::replace(&mut self.shown, shown);
        if !(was && shown) {
            self.now = content;
            self.leaving = None;
            self.moving = None;
            return;
        }
        self.settle(now);
        let Some(change) = change(&self.now, &content, back) else { return };
        // While content slides in, it changes in place: a step of the session,
        // a minute, and another song or kind while the old content still
        // leaves or before the new one starts. After that another song or
        // kind makes it leave in its turn: there is room for one leaving.
        if let Some(Moving::Slide { start, .. }) = self.moving
            && (!matches!(change, Change::Slide { .. } | Change::Swap) || ms(start, now) < OUT.max(IN_DELAY))
        {
            self.now = content;
            return;
        }
        // So too while the clock or the song fades in.
        if let Some(Moving::Swap(start)) = self.moving
            && (!matches!(change, Change::Slide { .. } | Change::Swap) || ms(start, now) < SWAP_OUT)
        {
            self.now = content;
            return;
        }
        let (dx, opacity) = self.coming(now);
        let from = std::mem::replace(&mut self.now, content);
        match change {
            Change::Cut => {
                self.leaving = None;
                self.moving = None;
            }
            Change::Slide { back } => {
                self.leaving = Some(Leaving { content: from, dx, opacity });
                self.moving = Some(Moving::Slide { start: now, back });
            }
            Change::Swap => {
                self.leaving = Some(Leaving { content: from, dx, opacity });
                self.moving = Some(Moving::Swap(now));
            }
            Change::Fade => {
                self.leaving = Some(Leaving { content: from, dx, opacity });
                self.moving = Some(Moving::Fade(now));
            }
            Change::Roll(order) => {
                self.leaving = None;
                self.moving = match from {
                    Content::Clock(from) => Some(Moving::Roll { start: now, from, order }),
                    _ => None,
                };
            }
        }
    }

    /// Where what stands there, or comes in, is at `now`: moved and faded.
    fn coming(&self, now: Instant) -> (f32, f32) {
        match &self.moving {
            Some(Moving::Slide { start, back }) => {
                let (dx, opacity) = slide_in(ms(*start, now));
                (mirror(dx, *back), opacity)
            }
            Some(Moving::Swap(start)) => (0.0, swap_in(ms(*start, now))),
            Some(Moving::Fade(start)) => (0.0, fade(ms(*start, now))),
            _ => (0.0, 1.0),
        }
    }

    /// Rests once the motion has run its course by `now`.
    fn settle(&mut self, now: Instant) {
        let ended = match &self.moving {
            None => true,
            Some(Moving::Slide { start, .. }) => ms(*start, now) >= IN_DELAY + IN,
            Some(Moving::Swap(start)) => ms(*start, now) >= SWAP_OUT + SWAP_IN,
            Some(Moving::Fade(start)) => ms(*start, now) >= FADE,
            Some(Moving::Roll { start, order, .. }) => ms(*start, now) >= roll_length(order.len()),
        };
        if ended {
            self.moving = None;
            self.leaving = None;
        }
    }

    /// The middle at `now`; once its motion has ended, at rest.
    pub fn frame(&mut self, now: Instant) -> Frame {
        self.settle(now);
        let (dx, opacity) = self.coming(now);
        let mut cells = still_cells(&self.now);
        let leaving = |l: &Leaving, dx: f32, opacity: f32| Layer {
            content: l.content.clone(),
            dx,
            opacity,
            cells: still_cells(&l.content),
        };
        let mut gone = None;
        match &self.moving {
            Some(Moving::Slide { start, back }) => {
                let t = ms(*start, now);
                if let Some(l) = self.leaving.as_ref().filter(|_| t < OUT) {
                    let (out, faded) = slide_out(t);
                    gone = Some(leaving(l, l.dx + mirror(out, *back), l.opacity * faded));
                }
            }
            Some(Moving::Swap(start)) => {
                let t = ms(*start, now);
                if let Some(l) = self.leaving.as_ref().filter(|_| t < SWAP_OUT) {
                    gone = Some(leaving(l, l.dx, l.opacity * swap_out(t)));
                }
            }
            Some(Moving::Fade(start)) => {
                let faded = 1.0 - fade(ms(*start, now));
                gone = self.leaving.as_ref().map(|l| leaving(l, l.dx, l.opacity * faded));
            }
            Some(Moving::Roll { start, from, order }) => {
                if let Content::Clock(text) = &self.now {
                    cells = rolled(text, from, order, ms(*start, now));
                }
            }
            None => {}
        }
        Frame {
            now: Layer { content: self.now.clone(), dx, opacity, cells },
            leaving: gone,
            sliding: matches!(self.moving, Some(Moving::Slide { .. })),
            moving: self.moving.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    fn clock(text: &str) -> Content {
        Content::Clock(text.into())
    }

    fn session(line: &str) -> Content {
        Content::Session(Orb::Working, line.into())
    }

    /// A middle on screen, standing at `content`.
    fn folded(content: Content, now: Instant) -> Middle {
        let mut m = Middle::new();
        m.show(content, true, now);
        m
    }

    #[test]
    fn a_counter_turns_the_rightmost_digit_first() {
        assert_eq!(turn_order("09:05", "09:06"), Some(vec![4]));
        assert_eq!(turn_order("09:59", "10:00"), Some(vec![4, 3, 1, 0]));
        assert_eq!(turn_order("9:05 AM", "9:06 AM"), Some(vec![3]));
        assert_eq!(turn_order("09:05", "09:05"), Some(vec![]));
    }

    #[test]
    fn times_that_do_not_line_up_show_at_once() {
        assert_eq!(turn_order("9:59 AM", "10:00 AM"), None);
        assert_eq!(turn_order("11:59 AM", "12:00 PM"), None);
        assert_eq!(turn_order("09:05", "9:05 AM"), None);
        assert_eq!(turn_order("", "09:05"), None);
        assert_eq!(change(&clock("09:05"), &clock("9:05 AM"), false), Some(Change::Cut));
    }

    #[test]
    fn each_change_has_its_motion() {
        let song = |s: &str| Content::Song(s.into());
        assert_eq!(change(&clock("09:05"), &session("Edit · a.rs"), false), Some(Change::Slide { back: false }));
        assert_eq!(change(&session("Fertig"), &clock("09:05"), false), Some(Change::Slide { back: false }));
        assert_eq!(change(&song("A · X"), &Content::Dnd("15 min".into()), true), Some(Change::Slide { back: false }));
        assert_eq!(change(&song("A · X"), &song("B · Y"), false), Some(Change::Slide { back: false }));
        assert_eq!(change(&song("B · Y"), &song("A · X"), true), Some(Change::Slide { back: true }));
        assert_eq!(change(&session("Edit · a.rs"), &session("Bash · cargo test"), false), Some(Change::Fade));
        let waiting = Content::Session(Orb::Waiting, "Edit · a.rs".into());
        assert_eq!(change(&session("Edit · a.rs"), &waiting, false), Some(Change::Fade));
        assert_eq!(change(&clock("09:05"), &clock("09:06"), false), Some(Change::Roll(vec![4])));
        let dnd = |s: &str| Content::Dnd(s.into());
        assert_eq!(change(&dnd("24 min"), &dnd("23 min"), false), Some(Change::Cut));
        assert_eq!(change(&song("A · X"), &song("A · X"), true), None);
    }

    #[test]
    fn the_curves_meet_cubic_bezier() {
        assert!(close(bezier([0.0, 0.0, 1.0, 1.0], 0.3), 0.3));
        // CSS's ease halfway.
        assert!(close(bezier([0.25, 0.1, 0.25, 1.0], 0.5), 0.8024));
        assert_eq!(bezier([0.4, 0.0, 0.6, 1.0], 0.0), 0.0);
        assert_eq!(bezier([0.4, 0.0, 0.6, 1.0], 1.0), 1.0);
    }

    #[test]
    fn the_old_content_slides_off_and_fades() {
        assert_eq!(slide_out(0.0), (0.0, 1.0));
        let (dx, opacity) = slide_out(100.0);
        assert!(dx < 0.0 && dx > -12.0 && opacity > 0.0 && opacity < 1.0);
        let (dx, opacity) = slide_out(200.0);
        assert!(close(dx, -12.0) && close(opacity, 0.0));
    }

    #[test]
    fn the_new_content_waits_a_moment_then_springs_in() {
        assert_eq!(slide_in(0.0), (24.0, 0.0));
        assert_eq!(slide_in(120.0), (24.0, 0.0));
        let (dx, opacity) = slide_in(320.0);
        assert!(dx > 0.0 && dx < 12.0 && opacity > 0.5);
        assert_eq!(slide_in(760.0), (0.0, 1.0));
    }

    #[test]
    fn a_digit_turns_over_and_springs_past_its_place() {
        assert_eq!(roll(0.0), -1.0);
        assert!(close(roll(0.72 * 560.0), 0.12));
        assert!(roll(0.9 * 560.0) > 0.0);
        assert_eq!(roll(560.0), 0.0);
    }

    #[test]
    fn the_clock_is_digits_in_windows_and_runs_of_the_rest() {
        let (cells, places) = cells("9:05 PM");
        let texts: Vec<_> = cells.iter().map(|c| (c.text.as_str(), c.digit)).collect();
        assert_eq!(texts, [("9", true), (":", false), ("0", true), ("5", true), (" PM", false)]);
        assert_eq!(places, [0, 1, 2, 3, 4, 4, 4]);
    }

    #[test]
    fn each_digit_to_the_left_turns_a_little_later() {
        let cells = rolled("10:00", "09:59", &[4, 3, 1, 0], 110.0);
        assert_eq!((cells[4].old.as_str(), cells[4].turn), ("9", roll(110.0)));
        assert_eq!((cells[3].old.as_str(), cells[3].turn), ("5", -1.0));
        assert_eq!((cells[1].old.as_str(), cells[1].turn), ("9", -1.0));
        assert_eq!((cells[0].old.as_str(), cells[0].turn), ("0", -1.0));
        assert_eq!(cells[2].old, "");
        // The rightmost has turned while the leftmost still turns.
        let cells = rolled("10:00", "09:59", &[4, 3, 1, 0], 600.0);
        assert_eq!((cells[4].old.as_str(), cells[4].turn), ("", 0.0));
        assert_eq!(cells[0].old, "0");
    }

    #[test]
    fn a_minute_on_screen_rolls_and_then_rests() {
        let start = Instant::now();
        let mut m = folded(clock("09:59"), start);
        m.show(clock("10:00"), true, start);
        let frame = m.frame(after(start, 100));
        assert!(frame.moving && !frame.sliding && frame.leaving.is_none());
        assert_eq!(frame.now.cells[4].old, "9");
        let frame = m.frame(after(start, 3 * 110 + 560));
        assert!(!frame.moving);
        assert!(frame.now.cells.iter().all(|c| c.old.is_empty() && c.turn == 0.0));
    }

    #[test]
    fn another_kind_slides_in_and_then_rests() {
        let start = Instant::now();
        let mut m = folded(clock("09:05"), start);
        m.show(session("Edit · a.rs"), true, start);
        let frame = m.frame(after(start, 100));
        assert!(frame.moving && frame.sliding);
        let gone = frame.leaving.unwrap();
        assert_eq!(gone.content, clock("09:05"));
        assert_eq!(gone.cells.len(), 5);
        assert!(gone.dx < 0.0);
        assert_eq!((frame.now.dx, frame.now.opacity), (24.0, 0.0));
        // The old one is gone long before the new one rests.
        assert!(m.frame(after(start, 420)).leaving.is_none());
        let frame = m.frame(after(start, 863));
        assert!(!frame.moving && !frame.sliding && frame.leaving.is_none());
        assert_eq!((frame.now.dx, frame.now.opacity), (0.0, 1.0));
    }

    #[test]
    fn the_clock_and_the_song_fade_out_and_in_where_they_stand() {
        let song = || Content::Song("A · X".into());
        assert_eq!(change(&clock("09:05"), &song(), false), Some(Change::Swap));
        assert_eq!(change(&song(), &clock("09:05"), false), Some(Change::Swap));
        assert_eq!(change(&clock("09:05"), &session("Edit · a.rs"), false), Some(Change::Slide { back: false }), "other kinds still slide");
        let start = Instant::now();
        let mut m = folded(clock("09:05"), start);
        m.show(song(), true, start);
        let frame = m.frame(after(start, 75));
        assert!(frame.moving && !frame.sliding, "nothing passes the ends");
        let gone = frame.leaving.unwrap();
        assert_eq!(gone.content, clock("09:05"));
        assert!(gone.opacity > 0.0 && gone.opacity < 1.0 && gone.dx == 0.0, "the clock fades out where it stands");
        assert_eq!((frame.now.opacity, frame.now.dx), (0.0, 0.0), "the song waits until the clock is gone");
        assert!(m.frame(after(start, 150)).leaving.is_none(), "one after the other: they never overlap");
        let frame = m.frame(after(start, 250));
        assert!(frame.now.opacity > 0.0 && frame.now.opacity < 1.0 && frame.now.dx == 0.0, "the song fades in where it stands");
        let frame = m.frame(after(start, 350));
        assert!(!frame.moving);
        assert_eq!((frame.now.opacity, frame.now.dx), (1.0, 0.0));
    }

    #[test]
    fn a_song_skipped_back_slides_the_other_way() {
        let start = Instant::now();
        let mut m = folded(Content::Song("B · Y".into()), start);
        m.back = true;
        m.show(Content::Song("A · X".into()), true, start);
        let frame = m.frame(after(start, 100));
        assert!(frame.leaving.unwrap().dx > 0.0);
        assert!(close(frame.now.dx, -24.0));
    }

    #[test]
    fn a_step_of_the_session_crossfades() {
        let start = Instant::now();
        let mut m = folded(session("Edit · a.rs"), start);
        m.show(session("Bash · cargo test"), true, start);
        let frame = m.frame(after(start, 60));
        assert!(frame.moving && !frame.sliding);
        assert!(close(frame.now.opacity, 0.5) && frame.now.dx == 0.0);
        let gone = frame.leaving.unwrap();
        assert!(close(gone.opacity, 0.5) && gone.dx == 0.0);
        assert!(!m.frame(after(start, 120)).moving);
    }

    #[test]
    fn a_step_during_a_crossfade_fades_on_from_where_it_was() {
        let start = Instant::now();
        let mut m = folded(session("Edit · a.rs"), start);
        m.show(session("Bash · cargo test"), true, start);
        m.show(session("Read · b.rs"), true, after(start, 30));
        let gone = m.frame(after(start, 30)).leaving.unwrap();
        assert_eq!(gone.content, session("Bash · cargo test"));
        assert!(close(gone.opacity, 0.25));
    }

    #[test]
    fn what_comes_in_changes_in_place() {
        let start = Instant::now();
        let mut m = folded(Content::Song("A · X".into()), start);
        m.show(clock("09:05"), true, start);
        // A minute turns while the clock comes in: it shows the new time, no roll.
        m.show(clock("09:06"), true, after(start, 300));
        let frame = m.frame(after(start, 300));
        assert!(frame.moving && frame.now.cells.iter().all(|c| c.old.is_empty()));
        assert_eq!(frame.now.content, clock("09:06"));
        // Another kind before the clock shows: the song goes on leaving.
        let mut m = folded(Content::Song("A · X".into()), start);
        m.show(clock("09:05"), true, start);
        m.show(session("Edit · a.rs"), true, after(start, 80));
        let frame = m.frame(after(start, 80));
        assert_eq!(frame.leaving.unwrap().content, Content::Song("A · X".into()));
        assert_eq!(frame.now.content, session("Edit · a.rs"));
        assert!(!m.frame(after(start, 863)).moving);
    }

    #[test]
    fn what_still_leaves_goes_on_leaving() {
        // Line A gives way to the clock and, 150 ms later while A still fades
        // out, the clock to the power line: it comes in in the clock's place,
        // A stays.
        let start = Instant::now();
        let mut m = folded(session("Edit · a.rs"), start);
        m.show(clock("09:05"), true, start);
        m.show(Content::Power(Power::Charging(78)), true, after(start, 150));
        let frame = m.frame(after(start, 150));
        let gone = frame.leaving.unwrap();
        assert_eq!(gone.content, session("Edit · a.rs"));
        assert!(gone.opacity > 0.25);
        assert_eq!(frame.now.content, Content::Power(Power::Charging(78)));
        assert!(m.frame(after(start, 200)).leaving.is_none());
    }

    #[test]
    fn content_that_shows_leaves_from_where_it_stands() {
        let start = Instant::now();
        let mut m = folded(Content::Song("A · X".into()), start);
        m.show(clock("09:05"), true, start);
        let at = after(start, 500);
        let stood = m.frame(at).now.dx;
        m.show(session("Edit · a.rs"), true, at);
        let frame = m.frame(at);
        let gone = frame.leaving.unwrap();
        assert_eq!(gone.content, clock("09:05"));
        assert!(close(gone.dx, stood));
        assert_eq!((frame.now.dx, frame.now.opacity), (24.0, 0.0));
        assert!(!m.frame(after(start, 500 + 863)).moving);
    }

    #[test]
    fn off_screen_a_change_is_there_at_once() {
        let start = Instant::now();
        // The island open or hidden.
        let mut m = folded(clock("09:05"), start);
        m.show(clock("09:06"), false, start);
        assert!(!m.frame(start).moving);
        // Coming back on screen with something else.
        m.show(session("Edit · a.rs"), true, start);
        let frame = m.frame(start);
        assert!(!frame.moving && frame.leaving.is_none());
        assert_eq!(frame.now.content, session("Edit · a.rs"));
    }

    #[test]
    fn opening_the_island_ends_a_slide() {
        let start = Instant::now();
        let mut m = folded(clock("09:05"), start);
        m.show(session("Edit · a.rs"), true, start);
        assert!(m.frame(after(start, 100)).moving);
        m.show(session("Edit · a.rs"), false, after(start, 100));
        let frame = m.frame(after(start, 100));
        assert!(!frame.moving && frame.leaving.is_none());
        assert_eq!((frame.now.dx, frame.now.opacity), (0.0, 1.0));
    }

    #[test]
    fn a_clock_coming_back_shows_its_time_at_once() {
        let start = Instant::now();
        let mut m = folded(clock("09:05"), start);
        m.show(Content::Song("A · X".into()), true, start);
        m.show(Content::Song("A · X".into()), true, after(start, 1000));
        m.show(clock("09:06"), true, after(start, 60_000));
        let frame = m.frame(after(start, 60_100));
        assert!(frame.moving);
        assert!(frame.now.cells.iter().all(|c| c.old.is_empty() && c.turn == 0.0));
    }

    #[test]
    fn the_same_middle_again_starts_nothing() {
        let start = Instant::now();
        let mut m = folded(session("Edit · a.rs"), start);
        m.show(session("Edit · a.rs"), true, after(start, 10));
        assert!(!m.frame(after(start, 10)).moving);
    }

    #[test]
    fn songs_skipped_back_and_on_are_told_apart() {
        let mut s = Songs::default();
        assert!(!s.step("A", false));
        assert!(!s.step("B", false));
        assert!(!s.step("C", false));
        assert!(s.step("B", false));
        assert!(s.step("A", false));
        // On again through the same songs.
        assert!(!s.step("B", false));
        assert!(!s.step("B", false));
        // Back, then a new song: what was ahead is forgotten.
        assert!(s.step("A", false));
        assert!(!s.step("D", false));
        assert_eq!(s.keys, ["A", "D"]);
        assert!(s.step("A", false));
    }

    #[test]
    fn an_ad_stays_out_of_the_songs() {
        let mut s = Songs::default();
        s.step("A", false);
        s.step("B", false);
        assert!(!s.step("Spotify", true));
        // The song from before the ad counts as on.
        assert!(!s.step("B", false));
        assert!(s.step("A", false));
        assert_eq!(s.keys, ["A", "B"]);
    }

    #[test]
    fn the_songs_keep_the_last_fifty() {
        let mut s = Songs::default();
        for i in 0..60 {
            s.step(&i.to_string(), false);
        }
        assert_eq!(s.keys.len(), SONGS_KEPT);
        assert_eq!(s.keys[0], "10");
        assert!(s.step("58", false));
    }
}
