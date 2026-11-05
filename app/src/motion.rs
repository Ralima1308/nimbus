// The island's motion that can be decided without a window (the design pass
// of 2026-11-04): which change of the orb ticks its ring, and how the card
// place of the open island changes, also as the island folds. island.slint
// plays it, main.rs feeds it at every apply.

use crate::state::Orb;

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
/// (1.0 → 1.08 → 1.0, island.slint's `Orb`).
pub fn ticks(from: Orb, to: Orb) -> bool {
    from != to && matches!(to, Orb::Waiting | Orb::Error | Orb::Finished)
}

/// What stands in the open island's card place, as island.slint picks it.
/// A newer notification or the next question is another card in the same
/// place; ticking an answer or a new step in the overview is not.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Overview,
    /// Do not disturb: on, or picking how long.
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
/// content (island.slint's `content-shown`, 100 ms).
const FOLD: Exit = Exit { rise: 0.0, ms: 100 };
/// A card coming up: 4 px down from above (the refined board).
const ENTER: Entrance = Entrance { from: -4.0, ms: 220 };
/// A card taking the place of one of its kind: the old rises 10 px, the new
/// comes up from 8 px below.
const MAKE_ROOM: Exit = Exit { rise: 10.0, ms: 180 };
const TAKE_PLACE: Entrance = Entrance { from: 8.0, ms: 220 };

/// How the card place changes from one apply to the next: `before` is what it
/// showed in the open island (None while the island was folded or hidden),
/// `after` what it shows now, and `open` whether the island still is open.
/// Opening and folding move the open content as a whole (island.slint's
/// `content-shown` and `content-dy`), the card with it; only a card that goes
/// as the island folds leaves its picture, as its own element is gone at once.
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
        // content-shown and content-dy bring it down with the rest.
        for card in [Place::Overview, Place::Permission, Place::Notice(0)] {
            assert_eq!(motion(None, card), Motion { exit: None, entrance: None });
        }
    }

    #[test]
    fn a_card_going_as_the_island_folds_fades_out_with_the_rest() {
        // A card answered in the terminal, a notification that had its time.
        for (before, after) in [(Place::Permission, Place::Overview), (Place::Notice(0), Place::Overview)] {
            let m = folding(Some(before), after);
            assert_eq!(m.exit, Some(Exit { rise: 0.0, ms: 100 }));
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
}
