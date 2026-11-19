// Taken from coucou-windows (MIT, © 2026 Louis Raillé): src/core/anim.ts (`Spring`, `Tracked`, `cubicBezier`, `closeCurve`) and src/island/island.ts (`animateGeometry`), as `bezier`, `Tracked` and `Shape`.

// The island's motion that can be decided without a window (the design pass
// of 2026-11-04): which change of the orb ticks its ring, how the card place
// of the open island changes, also as the island folds, and the island's
// shape as it opens and folds. island.slint plays it, main.rs feeds it at
// every apply.

use std::time::Instant;

use crate::state::Orb;

/// CSS's cubic-bezier(x1, y1, x2, y2) at `t`, 0 to 1. The curve's x grows
/// with its parameter, so halving finds the point.
pub fn bezier([x1, y1, x2, y2]: [f32; 4], t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let at = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s;
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, (lo + hi) / 2.0)
}

/// Coucou's spring for what grows, SwiftUI's `.spring(response: 0.5,
/// dampingFraction: 0.72)` as the macOS app has it: a little past its place
/// after about 360 ms (3.8 %), at rest to a tenth of a pixel after about 0.95 s.
const RESPONSE: f32 = 0.5;
const DAMPING: f32 = 0.72;
/// Coucou's curve for what shrinks: 340 ms, no overshoot.
const CLOSE_MS: f32 = 340.0;
const CLOSE: [f32; 4] = [0.45, 0.0, 0.2, 1.0];

/// One value of the island's shape on its way to its target, by Coucou's
/// spring or its close curve.
#[derive(Clone, Copy, Debug)]
struct Tracked {
    value: f32,
    target: f32,
    velocity: f32,
    /// On the close curve: where it started, and when.
    curve: Option<(f32, Instant)>,
    moving: bool,
}

impl Tracked {
    fn new(value: f32) -> Self {
        Tracked { value, target: value, velocity: 0.0, curve: None, moving: false }
    }

    /// Springs to `to`; a spring already running keeps its speed, one coming
    /// off the curve starts from rest where it stands.
    fn spring_to(&mut self, to: f32) {
        self.target = to;
        self.curve = None;
        self.moving = true;
    }

    /// Runs the close curve from where it stands to `to`.
    fn curve_to(&mut self, to: f32, now: Instant) {
        self.target = to;
        self.velocity = 0.0;
        self.curve = Some((self.value, now));
        self.moving = true;
    }

    /// `dt` seconds on, the curve read at `now`.
    fn step(&mut self, dt: f32, now: Instant) {
        if !self.moving {
            return;
        }
        if let Some((from, start)) = self.curve {
            let p = (now.saturating_duration_since(start).as_secs_f32() * 1000.0 / CLOSE_MS).min(1.0);
            self.value = from + (self.target - from) * bezier(CLOSE, p);
            if p >= 1.0 {
                self.curve = None;
                self.moving = false;
            }
            return;
        }
        // Sub-stepped at 240 Hz, so a late frame never shakes it.
        let w = std::f32::consts::TAU / RESPONSE;
        let steps = (dt * 240.0).ceil().max(1.0);
        let h = dt / steps;
        for _ in 0..steps as u32 {
            let acc = w * w * (self.target - self.value) - 2.0 * DAMPING * w * self.velocity;
            self.velocity += acc * h;
            self.value += self.velocity * h;
        }
        // At rest within a tenth of a pixel and a pixel a second: nothing on
        // screen moves after that (Coucou waits for 0.01 px and 0.05 px/s,
        // about 20 frames more of the island drawn again).
        if (self.target - self.value).abs() < 0.1 && self.velocity.abs() < 1.0 {
            self.value = self.target;
            self.velocity = 0.0;
            self.moving = false;
        }
    }
}

/// The island's shape as Coucou's island opens and folds: the island's width,
/// height and corner radius, then the orb's x, y and width, in px.
pub struct Shape {
    values: [Tracked; 6],
    /// The last frame, for the spring's step.
    last: Instant,
}

impl Shape {
    pub fn new(at: [f32; 6], now: Instant) -> Self {
        Shape { values: at.map(Tracked::new), last: now }
    }

    /// Heads for `to`. The island's width, height and corners spring where
    /// they grow and run the close curve where they shrink; the orb springs
    /// either way, as Coucou's Mochi does. False when every target was there
    /// already.
    pub fn aim(&mut self, to: [f32; 6], now: Instant) -> bool {
        if !self.values.iter().any(|v| v.moving) {
            self.last = now;
        }
        let mut changed = false;
        for (i, (v, to)) in self.values.iter_mut().zip(to).enumerate() {
            if to == v.target {
                continue;
            }
            changed = true;
            if i < 3 && to < v.target {
                v.curve_to(to, now);
            } else {
                v.spring_to(to);
            }
        }
        changed
    }

    /// At `to` at once (Windows' animation effects off).
    pub fn set(&mut self, to: [f32; 6]) {
        self.values = to.map(Tracked::new);
    }

    /// The orb (its x, y and width) at `to` at once while the island moves
    /// on: it comes back from behind a card already in its place.
    pub fn place_orb(&mut self, to: [f32; 3]) {
        for (v, to) in self.values[3..].iter_mut().zip(to) {
            *v = Tracked::new(to);
        }
    }

    /// Where each value is heading.
    pub fn targets(&self) -> [f32; 6] {
        self.values.map(|v| v.target)
    }

    /// Where it stands at `now`, and whether it still moves.
    pub fn frame(&mut self, now: Instant) -> ([f32; 6], bool) {
        let dt = now.saturating_duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        for v in &mut self.values {
            v.step(dt, now);
        }
        (self.values.map(|v| v.value), self.values.iter().any(|v| v.moving))
    }
}

/// One length that grows on Coucou's spring and shrinks on its close
/// curve, as the island does: the search bar's list of hits.
pub struct Grow {
    value: Tracked,
    last: Instant,
}

impl Grow {
    pub fn new(at: f32, now: Instant) -> Self {
        Grow { value: Tracked::new(at), last: now }
    }

    /// Heads for `to`; at once without animation effects.
    pub fn aim(&mut self, to: f32, now: Instant, effects: bool) {
        if !effects {
            self.value = Tracked::new(to);
            return;
        }
        if to == self.value.target {
            return;
        }
        if !self.value.moving {
            self.last = now;
        }
        if to < self.value.target { self.value.curve_to(to, now) } else { self.value.spring_to(to) }
    }

    /// Where it stands at `now`, and whether it still moves.
    pub fn frame(&mut self, now: Instant) -> (f32, bool) {
        let dt = now.saturating_duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        self.value.step(dt, now);
        (self.value.value, self.value.moving)
    }
}

/// A spring as Apple describes it (WWDC23 "Animate with springs"): how far it
/// has come `ms` into its run, for a perceptual `duration` and a `bounce`
/// from 0 (no overshoot) to 1; 0 at the start, 1 at rest, a little past 1
/// while it overshoots. Board "Nimbus · Bewegung, verfeinert".
pub fn spring(ms: f32, duration: f32, bounce: f32) -> f32 {
    if ms <= 0.0 {
        return 0.0;
    }
    let damping = 1.0 - bounce.clamp(0.0, 0.99);
    let w0 = std::f32::consts::TAU / duration;
    let t = ms;
    if damping < 1.0 {
        let wd = w0 * (1.0 - damping * damping).sqrt();
        1.0 - (-damping * w0 * t).exp() * ((wd * t).cos() + damping * w0 / wd * (wd * t).sin())
    } else {
        1.0 - (-w0 * t).exp() * (1.0 + w0 * t)
    }
}

/// A change into waiting, error or finished ticks the ring once
/// (1.0 → 1.04 → 1.0, island.slint's `Orb`).
pub fn ticks(from: Orb, to: Orb) -> bool {
    from != to && matches!(to, Orb::Waiting | Orb::Error | Orb::Finished)
}

/// What stands in the open island's card place, as island.slint picks it.
/// A newer notification or the next question is another card in the same
/// place; ticking an answer or a new step in the overview is not.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Overview,
    /// Do not disturb's card: how long it still lasts, or the picker.
    DoNotDisturb,
    Note,
    /// Claude's permission card.
    Permission,
    /// Claude's question card, by the question on screen.
    Question(usize),
    /// A notification's card, by how many came before it.
    Notice(u32),
}

impl Place {
    /// Claude's cards share one place, the notifications another.
    fn kind(&self) -> u8 {
        match self {
            Place::Overview => 0,
            Place::DoNotDisturb => 1,
            Place::Note => 2,
            Place::Permission | Place::Question(_) => 3,
            Place::Notice(_) => 4,
        }
    }
}

/// The card going: it fades out over `ms`, rising by `rise` px.
#[derive(Debug, PartialEq)]
pub struct Exit {
    pub rise: f32,
    pub ms: i64,
}

/// The card coming up: it fades in over `ms`, sliding from `from` px (above
/// when negative) into place.
#[derive(Debug, PartialEq)]
pub struct Entrance {
    pub from: f32,
    pub ms: i64,
}

#[derive(Debug, PartialEq)]
pub struct Motion {
    pub exit: Option<Exit>,
    pub entrance: Option<Entrance>,
}

/// A card going back to the overview, or to a card of another kind.
const LEAVE: Exit = Exit { rise: 0.0, ms: 150 };
/// A card going as the island folds: it fades out with the rest of the open
/// content (island.slint's `content-shown`, 200 ms).
const FOLD: Exit = Exit { rise: 0.0, ms: 200 };
/// A card coming up: 4 px down from above (the refined board).
const ENTER: Entrance = Entrance { from: -4.0, ms: 220 };
/// A card taking the place of one of its kind: the old rises 10 px, the new
/// comes up from 8 px below.
const MAKE_ROOM: Exit = Exit { rise: 10.0, ms: 180 };
const TAKE_PLACE: Entrance = Entrance { from: 8.0, ms: 220 };

/// How the card place changes from one apply to the next: `before` is what it
/// showed in the open island (None while the island was folded or hidden),
/// `after` what it shows now, and `open` whether the island still is open.
/// Opening and folding fade the open content as a whole (island.slint's
/// `content-shown`), the card with it; only a card that goes as the island
/// folds leaves its picture, as its own element is gone at once.
pub fn cards(before: Option<&Place>, after: &Place, open: bool) -> Motion {
    let (exit, entrance) = match before {
        None => (None, None),
        Some(a) if a == after => (None, None),
        Some(_) if !open => (Some(FOLD), None),
        Some(a) if a.kind() == after.kind() => (Some(MAKE_ROOM), Some(TAKE_PLACE)),
        Some(_) => (Some(LEAVE), Some(ENTER)),
    };
    Motion { exit, entrance }
}

/// The search bar (Alt+Space, board "Nimbus · Suche", variant A of the
/// prototype the owner picked on 2026-11-13): it drops out of the island as a
/// drop, its neck tears, and it widens into the bar 10 px under the island,
/// a little past its width and back (Liquid Glass's split, Spotlight's
/// settle). Closing, it narrows into a drop again and flows back in.
pub const BAR_W: f32 = 560.0;
pub const BAR_H: f32 = 44.0;
/// The gap between the island's bottom edge and the bar at rest.
pub const BAR_GAP: f32 = 10.0;
/// The neck tears once the gap is this wide.
const TEAR: f32 = 9.0;
/// How long opening and closing run until all rests.
pub const BAR_OPEN_MS: f32 = 1000.0;
pub const BAR_CLOSE_MS: f32 = 400.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    /// The bar's top below the island's bottom edge (negative: still in it).
    pub top: f32,
    pub w: f32,
    pub h: f32,
    /// The field's content, 0 to 1.
    pub content: f32,
}

impl Bar {
    pub const UP: Bar = Bar { top: BAR_GAP, w: BAR_W, h: BAR_H, content: 1.0 };
    pub const GONE: Bar = Bar { top: 0.0, w: 0.0, h: 0.0, content: 0.0 };
}

/// From 0 before `from` to 1 after `from + length`.
fn part(ms: f32, from: f32, length: f32) -> f32 {
    ((ms - from) / length).clamp(0.0, 1.0)
}

/// The bar `ms` into opening or closing; at rest once the run has ended.
pub fn search_bar(ms: f32, opening: bool) -> Bar {
    if opening {
        if ms >= BAR_OPEN_MS {
            return Bar::UP;
        }
        let h = BAR_H * spring(ms, 320.0, 0.2);
        Bar {
            top: -20.0 + (BAR_GAP + 20.0) * spring(ms, 360.0, 0.22),
            w: h + (BAR_W - BAR_H) * spring(ms - 110.0, 440.0, 0.18),
            h,
            content: part(ms, 240.0, 160.0),
        }
    } else {
        if ms >= BAR_CLOSE_MS {
            return Bar::GONE;
        }
        let narrow = bezier([0.45, 0.0, 0.2, 1.0], part(ms, 0.0, 220.0));
        let h = BAR_H * (1.0 - bezier([0.4, 0.0, 1.0, 1.0], part(ms, 170.0, 200.0)));
        Bar {
            top: BAR_GAP - (BAR_GAP + 20.0) * bezier([0.4, 0.0, 0.6, 1.0], part(ms, 100.0, 260.0)),
            w: h + (BAR_W - BAR_H) * (1.0 - narrow),
            h,
            content: 1.0 - part(ms, 0.0, 90.0),
        }
    }
}

/// The neck between the island's bottom edge at `yb` and the bar (its top at
/// `yb + bar.top`, centred on `cx`), as SVG path commands in the window's
/// px: the filled shape, and its two sides for the key line. None once torn,
/// or while there is no drop.
pub fn neck(cx: f32, yb: f32, bar: &Bar) -> Option<(String, String)> {
    if bar.h < 2.0 || bar.top >= TEAR {
        return None;
    }
    // 1 while the drop touches the island, 0 as the neck tears.
    let s = ((TEAR - bar.top) / TEAR).clamp(0.0, 1.0);
    let top = yb + bar.top;
    let r = bar.h / 2.0;
    // The bar's half width at height y: a capsule.
    let half = |y: f32| {
        let d = (top + r - y).abs().min(r);
        (bar.w / 2.0 - r) + (r * r - d * d).max(0.0).sqrt()
    };
    // The neck meets the drop a little below its top, where it is wide.
    let foot = (top + (bar.h * 0.25).min(8.0)).max(yb + 2.0);
    if foot >= top + bar.h {
        return None;
    }
    let base = (bar.w.min(bar.h * 1.6) / 2.0).min(28.0);
    let ab = (half(foot) - 0.5).max(0.0);
    let at = base + 10.0 * s;
    let waist = (base * 0.55 * s.powf(0.6)).min(ab * 0.95).min(at * 0.95);
    let ym = (yb + foot) / 2.0;
    let side = |k: f32| {
        format!(
            "M {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2}",
            cx + k * at, yb - 1.5, cx + k * waist, yb - 1.0, cx + k * waist, ym, cx + k * waist, foot, cx + k * ab, foot
        )
    };
    let fill = format!(
        "M {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2} Z",
        cx - at, yb - 1.5, cx - waist, yb - 1.0, cx - waist, ym, cx - waist, foot, cx - ab, foot + 1.0,
        cx + ab, foot + 1.0, cx + waist, foot, cx + waist, ym, cx + waist, yb - 1.0, cx + at, yb - 1.5
    );
    Some((fill, format!("{} {}", side(-1.0), side(1.0))))
}

/// One frame of a value of the music's bars on its way to `to`, in
/// steps of `step`: up at once, down by 30 % of the way but at least one step,
/// so it lands and then stays (a value that does not change draws nothing).
pub fn settle(shown: f32, to: f32, step: f32) -> f32 {
    let to = (to / step).round() * step;
    if to >= shown {
        to
    } else {
        (shown - ((shown - to) * 0.3).max(step)).max(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_starts_at_rest_overshoots_a_little_and_settles() {
        assert_eq!(spring(0.0, 400.0, 0.1), 0.0);
        let peak = (1..200).map(|i| spring(i as f32 * 5.0, 400.0, 0.1)).fold(0.0_f32, f32::max);
        assert!(peak > 1.0 && peak < 1.01, "bounce 0.1 barely shows: {peak}");
        assert!((spring(1000.0, 400.0, 0.1) - 1.0).abs() < 0.002);
        // Without bounce it never passes its place.
        assert!((1..200).all(|i| spring(i as f32 * 5.0, 280.0, 0.0) <= 1.0));
    }

    const FOLDED: [f32; 6] = [288.0, 36.0, 16.0, 17.0, 3.0, 30.0];
    const OPEN: [f32; 6] = [640.0, 160.0, 22.0, 34.0, 66.0, 58.0];

    /// The shape from `from` heading for `to`, frame by frame every 16 ms:
    /// each frame's values, until it rests (at most 3 s).
    fn run(from: [f32; 6], to: [f32; 6]) -> Vec<[f32; 6]> {
        let t0 = Instant::now();
        let mut shape = Shape::new(from, t0);
        shape.aim(to, t0);
        let mut frames = Vec::new();
        for i in 1..=190 {
            let (values, moving) = shape.frame(t0 + std::time::Duration::from_millis(i * 16));
            frames.push(values);
            if !moving {
                break;
            }
        }
        frames
    }

    /// How far value `i` has come in `frame`, 0 at `from`, 1 at `to`.
    fn progress(frame: &[f32; 6], i: usize) -> f32 {
        (frame[i] - FOLDED[i]) / (OPEN[i] - FOLDED[i])
    }

    #[test]
    fn opening_springs_as_coucous_island() {
        let frames = run(FOLDED, OPEN);
        // 96 ms and 208 ms in: SwiftUI's spring (0.5 s, 0.72) is at 40 % and 88 %.
        assert!((progress(&frames[5], 0) - 0.40).abs() < 0.03, "{}", progress(&frames[5], 0));
        assert!((progress(&frames[12], 1) - 0.88).abs() < 0.03, "{}", progress(&frames[12], 1));
        let peak = frames.iter().map(|f| progress(f, 0)).fold(0.0_f32, f32::max);
        assert!(peak > 1.03 && peak < 1.045, "a little past its place: {peak}");
        assert!(frames.len() < 65, "at rest within about a second: {} frames", frames.len());
        assert_eq!(*frames.last().unwrap(), OPEN);
    }

    #[test]
    fn folding_runs_the_close_curve_and_the_orb_springs() {
        let frames = run(OPEN, FOLDED);
        // The island: 340 ms, never past its place.
        for i in 0..3 {
            assert!(frames.windows(2).all(|w| w[1][i] <= w[0][i]), "value {i} only shrinks");
            assert!(frames.iter().all(|f| f[i] >= FOLDED[i]), "value {i} never under its place");
            assert_eq!(frames[21][i], FOLDED[i], "value {i} is there at 352 ms");
        }
        // The orb springs: a little under its folded size before it rests.
        assert!(frames.iter().any(|f| f[5] < FOLDED[5]));
        assert_eq!(*frames.last().unwrap(), FOLDED);
    }

    #[test]
    fn opening_again_while_it_folds_starts_where_it_stands() {
        let t0 = Instant::now();
        let at = |ms| t0 + std::time::Duration::from_millis(ms);
        let mut shape = Shape::new(OPEN, t0);
        shape.aim(FOLDED, t0);
        let (mid, _) = shape.frame(at(160));
        shape.aim(OPEN, at(160));
        let (next, moving) = shape.frame(at(176));
        assert!(moving);
        for i in 0..6 {
            assert!((next[i] - mid[i]).abs() < 6.0, "value {i} jumps: {} → {}", mid[i], next[i]);
        }
    }

    #[test]
    fn a_taller_open_island_springs_and_a_shorter_one_curves() {
        // The music bar coming up, a card going.
        let mut taller = OPEN;
        taller[1] = 212.0;
        let frames = run(OPEN, taller);
        assert!(frames.iter().any(|f| f[1] > 212.0));
        let frames = run(taller, OPEN);
        assert!(frames.iter().all(|f| f[1] >= 160.0));
    }

    #[test]
    fn the_orb_placed_at_once_leaves_the_island_moving() {
        let t0 = Instant::now();
        let mut shape = Shape::new(OPEN, t0);
        let calm = [640.0, 112.0, 22.0, 43.0, 51.0, 40.0];
        shape.aim(calm, t0);
        shape.place_orb([43.0, 51.0, 40.0]);
        let (now, moving) = shape.frame(t0 + std::time::Duration::from_millis(48));
        assert_eq!(&now[3..], &[43.0, 51.0, 40.0]);
        assert!(moving && now[1] > 112.0, "the island still shrinks");
        assert_eq!(shape.targets(), calm);
    }

    #[test]
    fn without_motion_effects_the_shape_is_there_at_once() {
        let t0 = Instant::now();
        let mut shape = Shape::new(FOLDED, t0);
        shape.set(OPEN);
        assert_eq!(shape.frame(t0), (OPEN, false));
    }

    #[test]
    fn aiming_again_at_the_same_shape_changes_nothing() {
        let t0 = Instant::now();
        let mut shape = Shape::new(FOLDED, t0);
        assert!(shape.aim(OPEN, t0));
        assert!(!shape.aim(OPEN, t0));
    }

    /// The change in an island that stays open (or opens).
    fn motion(before: Option<Place>, after: Place) -> Motion {
        cards(before.as_ref(), &after, true)
    }

    /// The change as the island folds (or stays folded).
    fn folding(before: Option<Place>, after: Place) -> Motion {
        cards(before.as_ref(), &after, false)
    }

    #[test]
    fn a_change_into_waiting_error_or_finished_ticks() {
        assert!(ticks(Orb::Working, Orb::Waiting));
        assert!(ticks(Orb::Waiting, Orb::Error));
        assert!(ticks(Orb::Working, Orb::Finished));
        assert!(ticks(Orb::Idle, Orb::Error));
    }

    #[test]
    fn no_change_and_a_change_into_working_or_idle_do_not_tick() {
        assert!(!ticks(Orb::Waiting, Orb::Waiting));
        assert!(!ticks(Orb::Finished, Orb::Finished));
        assert!(!ticks(Orb::Idle, Orb::Working));
        assert!(!ticks(Orb::Waiting, Orb::Working));
        assert!(!ticks(Orb::Finished, Orb::Idle));
    }

    #[test]
    fn opening_leaves_the_card_to_the_open_content() {
        // content-shown fades it in with the rest.
        for card in [Place::Overview, Place::Permission, Place::Notice(0)] {
            assert_eq!(motion(None, card), Motion { exit: None, entrance: None });
        }
    }

    #[test]
    fn a_card_going_as_the_island_folds_fades_out_with_the_rest() {
        // A card answered in the terminal, a notification that had its time.
        for (before, after) in [(Place::Permission, Place::Overview), (Place::Notice(0), Place::Overview)] {
            let m = folding(Some(before), after);
            assert_eq!(m.exit, Some(Exit { rise: 0.0, ms: 200 }));
            assert_eq!(m.entrance, None);
        }
    }

    #[test]
    fn a_card_staying_as_the_island_folds_takes_no_picture() {
        // "Später", the pointer leaving the overview: the card itself fades.
        for place in [Place::Question(0), Place::Overview, Place::DoNotDisturb] {
            assert_eq!(folding(Some(place.clone()), place), Motion { exit: None, entrance: None });
        }
        assert_eq!(folding(None, Place::Overview), Motion { exit: None, entrance: None });
    }

    #[test]
    fn a_card_going_back_to_the_overview_fades_out_and_the_overview_comes_down() {
        let m = motion(Some(Place::Question(0)), Place::Overview);
        assert_eq!(m.exit, Some(Exit { rise: 0.0, ms: 150 }));
        assert_eq!(m.entrance, Some(Entrance { from: -4.0, ms: 220 }));
    }

    #[test]
    fn a_card_over_the_overview_comes_down_from_above() {
        for card in [Place::Permission, Place::Notice(0), Place::Note, Place::DoNotDisturb] {
            let m = motion(Some(Place::Overview), card);
            assert_eq!(m.exit, Some(Exit { rise: 0.0, ms: 150 }));
            assert_eq!(m.entrance, Some(Entrance { from: -4.0, ms: 220 }));
        }
    }

    #[test]
    fn a_newer_notification_takes_the_place_of_the_shown_one() {
        let m = motion(Some(Place::Notice(0)), Place::Notice(1));
        assert_eq!(m.exit, Some(Exit { rise: 10.0, ms: 180 }));
        assert_eq!(m.entrance, Some(Entrance { from: 8.0, ms: 220 }));
    }

    #[test]
    fn a_question_takes_the_place_of_a_permission_card_and_of_the_question_before() {
        for (before, after) in [(Place::Permission, Place::Question(0)), (Place::Question(0), Place::Question(1))] {
            let m = motion(Some(before), after);
            assert_eq!(m.exit, Some(Exit { rise: 10.0, ms: 180 }));
            assert_eq!(m.entrance, Some(Entrance { from: 8.0, ms: 220 }));
        }
    }

    #[test]
    fn claudes_card_over_a_notification_is_not_the_same_place() {
        let m = motion(Some(Place::Notice(2)), Place::Permission);
        assert_eq!(m.exit, Some(Exit { rise: 0.0, ms: 150 }));
        assert_eq!(m.entrance, Some(Entrance { from: -4.0, ms: 220 }));
    }

    #[test]
    fn the_same_card_stays_still() {
        // Ticking an answer, a new step in the overview, the minutes of do not
        // disturb: the place shows the same card.
        for place in [Place::Question(1), Place::Overview, Place::DoNotDisturb, Place::Note, Place::Notice(3)] {
            assert_eq!(motion(Some(place.clone()), place), Motion { exit: None, entrance: None });
        }
    }

    #[test]
    fn the_search_bar_drops_out_tears_off_and_rests_under_the_island() {
        let start = search_bar(0.0, true);
        assert!(start.h == 0.0 && start.top < 0.0);
        let frames: Vec<Bar> = (0..=62).map(|i| search_bar(i as f32 * 16.0, true)).collect();
        // The neck shows while the drop hangs at the island, then tears.
        let necked: Vec<bool> = frames.iter().map(|b| neck(360.0, 31.0, b).is_some()).collect();
        let first = necked.iter().position(|n| *n).expect("a neck");
        let torn = first + necked[first..].iter().position(|n| !n).expect("it tears");
        assert!(necked[torn..].iter().all(|n| !n), "it stays torn");
        // A little past its width, then at rest.
        assert!(frames.iter().any(|b| b.w > BAR_W + 4.0));
        assert_eq!(search_bar(BAR_OPEN_MS, true), Bar::UP);
    }

    #[test]
    fn closing_flows_back_into_the_island() {
        let frames: Vec<Bar> = (0..=25).map(|i| search_bar(i as f32 * 16.0, false)).collect();
        assert!(frames.windows(2).all(|w| w[1].w <= w[0].w + 0.01), "it only narrows");
        assert!(frames.iter().any(|b| neck(360.0, 31.0, b).is_some()), "the neck forms again");
        assert_eq!(search_bar(BAR_CLOSE_MS, false), Bar::GONE);
    }

    #[test]
    fn the_music_rises_at_once_falls_softly_and_lands_in_steps() {
        assert_eq!(settle(4.0, 11.3, 0.5), 11.5, "up at once, to half a px");
        assert_eq!(settle(14.0, 4.0, 0.5), 11.0, "down by 30 % of the way");
        assert_eq!(settle(4.5, 4.0, 0.5), 4.0, "at least a step: it lands");
        let mut h = 14.0;
        for _ in 0..20 {
            h = settle(h, 4.0, 0.5);
        }
        assert_eq!(h, 4.0, "and stays");
        assert_eq!(settle(0.0, 0.73, 0.05), 0.75);
    }
}
