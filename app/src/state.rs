// The island's state, without Slint: what the orb shows and whether the island
// is hidden, folded or open. The rules follow coucou-windows' src/island/hooks.ts
// (events per session) and src/island/fsm.ts (hidden, compact, open), cut to
// what Nimbus has: one orb instead of a pill per agent, no greeting, and hover
// opens the island all the way.
//
// Time comes in as an `Instant` with every call, so the tests can move the
// clock. Nothing here starts a timer: `next_deadline` says when `tick` is due,
// and main.rs arms one single-shot timer for it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long the orb shows "finished" before it goes back to idle (hooks.ts).
pub const FINISHED_FOR: Duration = Duration::from_millis(5200);
/// How long the folded island stays before it hides (fsm.ts petitToHiddenDelay).
pub const HIDE_AFTER: Duration = Duration::from_secs(60);

/// What the orb shows. Coucou's thinking counts as working; its question,
/// approval and rate limit count as waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orb {
    Idle,
    Finished,
    Working,
    Error,
    Waiting,
}

impl Orb {
    /// The orb shows the most urgent session: waiting, then error, then
    /// working, then finished, then idle.
    fn urgency(self) -> u8 {
        match self {
            Orb::Idle => 0,
            Orb::Finished => 1,
            Orb::Working => 2,
            Orb::Error => 3,
            Orb::Waiting => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Hidden,
    Compact,
    Open,
}

struct Session {
    orb: Orb,
    /// When "finished" goes back to idle; set by Stop, dropped by the next turn.
    idle_at: Option<Instant>,
}

pub struct Model {
    /// By agent tag (empty for Claude Code) and session id.
    sessions: HashMap<(String, String), Session>,
    view: View,
    /// When the folded island hides.
    hide_at: Option<Instant>,
}

impl Model {
    /// The island starts folded, with no countdown: as in Coucou after its
    /// greeting, it hides only after the pointer has left it or an event has
    /// brought it back.
    pub fn new() -> Self {
        Model { sessions: HashMap::new(), view: View::Compact, hide_at: None }
    }

    pub fn orb(&self) -> Orb {
        self.sessions.values().map(|s| s.orb).max_by_key(|o| o.urgency()).unwrap_or(Orb::Idle)
    }

    pub fn view(&self) -> View {
        self.view
    }

    /// The next moment `tick` has something to do, if any.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.sessions.values().filter_map(|s| s.idle_at).chain(self.hide_at).min()
    }

    pub fn tick(&mut self, now: Instant) {
        for s in self.sessions.values_mut() {
            if s.idle_at.is_some_and(|at| at <= now) {
                s.idle_at = None;
                s.orb = Orb::Idle;
            }
        }
        if self.hide_at.is_some_and(|at| at <= now) {
            self.hide_at = None;
            if self.view == View::Compact {
                self.view = View::Hidden;
            }
        }
    }

    /// Over the island, hidden or folded, it opens all the way.
    pub fn mouse_entered(&mut self) {
        self.hide_at = None;
        self.view = View::Open;
    }

    /// The island folds the moment the pointer leaves, and hides a minute later.
    pub fn mouse_left(&mut self, now: Instant) {
        if self.view == View::Hidden {
            return;
        }
        self.view = View::Compact;
        self.hide_at = Some(now + HIDE_AFTER);
    }

    /// A hidden island comes back folded and hides again a minute later. One
    /// that is on screen keeps its countdown.
    fn reveal(&mut self, now: Instant) {
        if self.view != View::Hidden {
            return;
        }
        self.view = View::Compact;
        self.hide_at = Some(now + HIDE_AFTER);
    }

    /// One hook event, as the relay forwards it.
    pub fn on_hook(&mut self, payload: &Value, now: Instant) {
        let text = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or_default();
        let key = (text("nimbus_agent").to_string(), text("session_id").to_string());
        // The events that start or carry on a turn make the session if it is
        // new; the others only change a session that is already there.
        let starts = matches!(text("hook_event_name"), "SessionStart" | "UserPromptSubmit" | "PreToolUse");
        if starts {
            self.sessions.entry(key.clone()).or_insert(Session { orb: Orb::Idle, idle_at: None });
        }
        let Some(session) = self.sessions.get_mut(&key) else { return };

        // The orb's new state for this session, and whether a hidden island
        // comes back for it.
        let (orb, reveals) = match text("hook_event_name") {
            "SessionStart" => (None, true),
            "UserPromptSubmit" | "PreToolUse" => (Some(Orb::Working), true),
            "PostToolUse" | "PostToolUseFailure" => (Some(Orb::Working), false),
            "Notification" => {
                let message = text("message");
                let lower = message.to_lowercase();
                let waits = lower.contains("rate limit") || lower.contains("limite d") || message.ends_with('?');
                (waits.then_some(Orb::Waiting), false)
            }
            "Stop" => (Some(Orb::Finished), true),
            "StopFailure" => (Some(Orb::Error), true),
            "Interrupt" => (Some(Orb::Idle), false),
            "SessionEnd" => {
                self.sessions.remove(&key);
                return;
            }
            _ => (None, false),
        };
        if let Some(orb) = orb {
            session.orb = orb;
            session.idle_at = (orb == Orb::Finished).then(|| now + FINISHED_FOR);
        }
        if reveals {
            self.reveal(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(m: &mut Model, name: &str, session: &str, now: Instant) {
        m.on_hook(&json!({ "hook_event_name": name, "session_id": session }), now);
    }

    fn notification(m: &mut Model, message: &str, now: Instant) {
        m.on_hook(&json!({ "hook_event_name": "Notification", "session_id": "a", "message": message }), now);
    }

    #[test]
    fn with_no_session_the_orb_is_idle() {
        assert_eq!(Model::new().orb(), Orb::Idle);
    }

    #[test]
    fn a_prompt_or_a_tool_means_working() {
        let now = Instant::now();
        for name in ["UserPromptSubmit", "PreToolUse"] {
            let mut m = Model::new();
            event(&mut m, name, "a", now);
            assert_eq!(m.orb(), Orb::Working, "{name}");
        }
    }

    #[test]
    fn a_finished_tool_keeps_working_and_so_does_a_failed_one() {
        let now = Instant::now();
        for name in ["PostToolUse", "PostToolUseFailure"] {
            let mut m = Model::new();
            event(&mut m, "SessionStart", "a", now);
            event(&mut m, name, "a", now);
            assert_eq!(m.orb(), Orb::Working, "{name}");
        }
    }

    #[test]
    fn only_a_start_a_prompt_or_a_tool_makes_a_session() {
        let now = Instant::now();
        let mut m = Model::new();
        for name in ["PostToolUse", "Stop", "StopFailure", "Notification"] {
            event(&mut m, name, "a", now);
        }
        assert_eq!(m.orb(), Orb::Idle);
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn a_rate_limit_or_a_question_means_waiting() {
        let now = Instant::now();
        for message in ["Claude AI usage limit reached|rate limit", "Limite d'utilisation atteinte", "Proceed?"] {
            let mut m = Model::new();
            event(&mut m, "PreToolUse", "a", now);
            notification(&mut m, message, now);
            assert_eq!(m.orb(), Orb::Waiting, "{message}");
        }
    }

    #[test]
    fn any_other_notification_leaves_the_orb() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        notification(&mut m, "Claude is waiting for your input", now);
        assert_eq!(m.orb(), Orb::Working);
    }

    #[test]
    fn finished_shows_for_5_2_seconds_then_idle() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        event(&mut m, "Stop", "a", now);
        assert_eq!(m.orb(), Orb::Finished);
        assert_eq!(m.next_deadline(), Some(now + FINISHED_FOR));
        m.tick(now + FINISHED_FOR - Duration::from_millis(1));
        assert_eq!(m.orb(), Orb::Finished);
        m.tick(now + FINISHED_FOR);
        assert_eq!(m.orb(), Orb::Idle);
    }

    #[test]
    fn the_next_turn_cancels_the_return_to_idle() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "Stop", "a", now);
        event(&mut m, "UserPromptSubmit", "a", now);
        event(&mut m, "Stop", "a", now);
        event(&mut m, "UserPromptSubmit", "a", now + Duration::from_secs(1));
        m.tick(now + FINISHED_FOR);
        assert_eq!(m.orb(), Orb::Working);
    }

    #[test]
    fn a_failed_turn_is_an_error_until_the_next_turn() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        event(&mut m, "StopFailure", "a", now);
        m.tick(now + Duration::from_secs(600));
        assert_eq!(m.orb(), Orb::Error);
        event(&mut m, "UserPromptSubmit", "a", now);
        assert_eq!(m.orb(), Orb::Working);
    }

    #[test]
    fn an_interrupt_goes_back_to_idle() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        event(&mut m, "Interrupt", "a", now);
        assert_eq!(m.orb(), Orb::Idle);
    }

    #[test]
    fn a_session_that_ends_is_forgotten() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        event(&mut m, "Stop", "a", now);
        event(&mut m, "SessionEnd", "a", now);
        assert_eq!(m.orb(), Orb::Idle);
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn the_most_urgent_session_wins() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "idle", now);
        event(&mut m, "Interrupt", "idle", now);
        event(&mut m, "PreToolUse", "done", now);
        event(&mut m, "Stop", "done", now);
        assert_eq!(m.orb(), Orb::Finished);
        event(&mut m, "PreToolUse", "busy", now);
        assert_eq!(m.orb(), Orb::Working);
        event(&mut m, "PreToolUse", "broken", now);
        event(&mut m, "StopFailure", "broken", now);
        assert_eq!(m.orb(), Orb::Error);
        event(&mut m, "PreToolUse", "a", now);
        notification(&mut m, "Proceed?", now);
        assert_eq!(m.orb(), Orb::Waiting);
    }

    #[test]
    fn sessions_of_different_agents_are_kept_apart() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "same", now);
        m.on_hook(&json!({ "hook_event_name": "Stop", "session_id": "same", "nimbus_agent": "codex" }), now);
        assert_eq!(m.orb(), Orb::Working);
    }

    #[test]
    fn the_island_starts_folded_and_stays_until_the_pointer_has_left() {
        let now = Instant::now();
        let mut m = Model::new();
        assert_eq!(m.view(), View::Compact);
        m.tick(now + HIDE_AFTER * 10);
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn hover_opens_and_leaving_folds_then_hides_a_minute_later() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_entered();
        assert_eq!(m.view(), View::Open);
        m.mouse_left(now);
        assert_eq!(m.view(), View::Compact);
        m.tick(now + HIDE_AFTER - Duration::from_millis(1));
        assert_eq!(m.view(), View::Compact);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
    }

    #[test]
    fn the_pointer_over_a_hidden_island_opens_it() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        m.mouse_entered();
        assert_eq!(m.view(), View::Open);
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn an_open_island_does_not_hide() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_left(now);
        m.mouse_entered();
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Open);
    }

    #[test]
    fn an_event_brings_a_hidden_island_back_folded_for_a_minute() {
        let now = Instant::now();
        for name in ["SessionStart", "UserPromptSubmit", "PreToolUse", "Stop", "StopFailure"] {
            let mut m = Model::new();
            event(&mut m, "SessionStart", "a", now);
            m.mouse_left(now);
            m.tick(now + HIDE_AFTER);
            let later = now + HIDE_AFTER * 2;
            event(&mut m, name, "a", later);
            assert_eq!(m.view(), View::Compact, "{name}");
            m.tick(later + HIDE_AFTER);
            assert_eq!(m.view(), View::Hidden, "{name}");
        }
    }

    #[test]
    fn a_tool_result_or_a_notification_leaves_a_hidden_island_hidden() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        event(&mut m, "PostToolUse", "a", now + HIDE_AFTER);
        notification(&mut m, "Proceed?", now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
    }

    #[test]
    fn an_event_on_a_folded_island_keeps_its_countdown() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_left(now);
        event(&mut m, "PreToolUse", "a", now + Duration::from_secs(30));
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
    }
}
