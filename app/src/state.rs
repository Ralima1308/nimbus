// The island's state, without Slint: what the orb shows and whether the island
// is hidden, folded or open: events per session, one orb for all agents, no
// greeting, and hover opens the island all the way; the card waiting for an
// answer (PermissionRequest) and its buttons.
//
// Time comes in as an `Instant` with every call, so the tests can move the
// clock. Nothing here starts a timer: `next_deadline` says when `tick` is due,
// and main.rs arms one single-shot timer for it.
//
// Windows notifications (notifications.rs): a card that opens the island and
// folds by itself, from the apps switched on only, waiting behind Claude's card or the
// open note, dropped in do not disturb.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::Value;

pub use crate::music::Song;

/// How long the orb shows "finished" before it goes back to idle (hooks.ts).
pub const FINISHED_FOR: Duration = Duration::from_millis(5200);
/// How long the folded island stays before it hides (fsm.ts petitToHiddenDelay).
pub const HIDE_AFTER: Duration = Duration::from_secs(60);
/// A card comes up under a pointer that was busy with something else: clicks
/// in this first moment are not meant for it (views.ts CLICK_GUARD_MS).
pub const CLICK_GUARD: Duration = Duration::from_millis(600);
/// How long a notification's card stays open.
pub const NOTICE_FOR: Duration = Duration::from_secs(3);
/// A finished download's card stays longer: it asks "Verwerfen" or "Öffnen"
/// (the owner, 2026-11-15).
pub const DOWNLOAD_FOR: Duration = Duration::from_secs(8);
/// How long the power line stands in the folded middle.
pub const POWER_FOR: Duration = Duration::from_secs(4);
/// Without keyboard or mouse this long, the owner is away and Nimbus sleeps
/// (the owner, 2026-11-18: "Paar Minuten kein Tastendruck?").
pub const AWAY_AFTER: Duration = Duration::from_secs(5 * 60);
/// Back, what was missed stands in the folded middle this long.
pub const BACK_FOR: Duration = Duration::from_secs(6);

/// Whether the owner is away: `AWAY_AFTER` without keyboard or mouse while
/// no call runs and nothing fills the screen (a video or a call is watched or
/// listened to without a key), or at once while the session is locked.
/// Telling a lock by a missing foreground window failed both ways on the
/// laptop (2026-11-19: locked, Windows still named one; unlocking, it named
/// none for a moment, and Nimbus fell asleep again a second after waking), so
/// `locked` comes from the session's own lock flag (main.rs).
///
/// At once, because a working or waiting orb asks for a frame each tick: with
/// the screens off after a lock, no refresh paces those frames, and the
/// compositor drew them flat out on a full core in turbo, the fan loud
/// (the owner's work laptop, 2026-12-18). Asleep, the orb stands still.
pub fn is_away(idle: Duration, call: bool, full_screen: bool, locked: bool) -> bool {
    locked || (idle >= AWAY_AFTER && !call && !full_screen)
}

/// What happened while the owner was away.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Missed {
    finished: u32,
    failed: u32,
    notices: u32,
    downloads: u32,
}

impl Missed {
    /// "Verpasst · 2 fertig" for one kind; of several, the first two, as
    /// "1 fertig · 2 Nachrichten": the folded middle holds about 180 px, and
    /// more was cut with an ellipsis that ate the counts (the review of
    /// 2026-11-19). None when nothing happened.
    fn line(&self) -> Option<String> {
        let one = |n: u32, single: &str, more: &str| (n > 0).then(|| format!("{n} {}", if n == 1 { single } else { more }));
        let parts: Vec<String> = [
            one(self.finished, "fertig", "fertig"),
            one(self.failed, "Fehler", "Fehler"),
            one(self.notices, "Nachricht", "Nachrichten"),
            one(self.downloads, "Download", "Downloads"),
        ]
        .into_iter()
        .flatten()
        .collect();
        match parts.as_slice() {
            [] => None,
            [one] => Some(format!("Verpasst · {one}")),
            [first, second, ..] => Some(format!("{first} · {second}")),
        }
    }
}

/// Agents whose permission requests the relay waits on (hook/src/reply.rs
/// `takes_decisions`; Claude's desktop app runs the same hooks as Claude Code).
const DECIDING_AGENTS: [&str; 3] = ["", "claude-desktop", "codex"];
/// Only Claude Code takes a question's answers from the island.
const ASKING_AGENTS: [&str; 2] = ["", "claude-desktop"];
/// Events after which a waiting request of the same session is moot (hooks.ts TURN_OVER).
const TURN_OVER: [&str; 5] = ["Stop", "StopFailure", "UserPromptSubmit", "SessionEnd", "Interrupt"];
/// The fields that say what a permission authorises, most specific first
/// (hooks.ts APPROVAL_FIELDS).
const APPROVAL_FIELDS: [&str; 7] = ["command", "file_path", "path", "url", "query", "pattern", "prompt"];

/// What main.rs tells the relay pipe.
#[derive(Debug, PartialEq)]
pub enum Reply {
    /// The card is on screen.
    Ack(String),
    /// Nobody answers it here: the terminal asks.
    Decline(String),
    /// Allow or Deny was clicked: `allow` or `deny`.
    Decide(String, &'static str),
    /// Each question's text with the picked label, or labels for a pick-several one.
    Answer(String, HashMap<String, Value>),
}

/// One question of an AskUserQuestion call.
#[derive(Debug)]
pub struct Question {
    pub text: String,
    pub options: Vec<String>,
    pub multi: bool,
}

pub enum Ask {
    /// What Allow authorises: the tool and its command, path or URL.
    Approval(String),
    Questions {
        list: Vec<Question>,
        /// The question on screen.
        index: usize,
        answers: HashMap<String, Value>,
        /// What is ticked in a pick-several question.
        picked: Vec<bool>,
    },
}

/// The card on screen, or folded away and still waiting.
pub struct Card {
    request_id: String,
    key: (String, String),
    /// "Claude Code", "Claude" or "Codex".
    pub agent: &'static str,
    pub project: String,
    pub ask: Ask,
    /// What the folded island says while a permission card waits: "npm test ausführen?".
    asks: String,
    /// Since when the current question or request is on screen.
    shown_at: Instant,
    /// "Später": folded without an answer.
    folded: bool,
}

impl Card {
    /// The folded island's line while this card waits: the permission asked
    /// for, or the question on screen.
    fn waiting_line(&self) -> String {
        match &self.ask {
            Ask::Approval(_) => self.asks.clone(),
            Ask::Questions { list, index, .. } => one_line(&list[*index].text, 60),
        }
    }
}

/// A Windows notification, as notifications.rs reads it. Its app's logo stays
/// with main.rs, by `app_id`.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub app_id: String,
    /// The app's name: "Windows PowerShell".
    pub app: String,
    pub title: String,
    pub body: String,
    /// A card with two buttons, a no and a yes ("Verwerfen" / "Öffnen",
    /// "Später" / "Aktualisieren"): what the yes does. It stays `DOWNLOAD_FOR`.
    pub action: Option<NoticeAction>,
}

/// What a card's yes button does.
#[derive(Clone, Debug, PartialEq)]
pub enum NoticeAction {
    /// A finished download (downloads.rs): opens the file at this path.
    Open(String),
    /// A newer Nimbus (update.rs): installs this version.
    Update(String),
}

impl Notice {
    /// How long its card stands before the island folds.
    pub fn close_time(&self) -> Duration {
        if self.action.is_some() { DOWNLOAD_FOR } else { NOTICE_FOR }
    }
}

/// What uses the microphone and the camera now, by the apps' names
/// (capture.rs). The folded island shows a dot for each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capture {
    pub mic: Vec<String>,
    pub cam: Vec<String>,
}

/// What Windows reported of the power (power.rs), for the folded middle, with
/// the battery's percentage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    /// Plugged in and charging.
    Charging(u8),
    /// Plugged in, not charging (full, or held at a limit).
    Plugged(u8),
    /// Unplugged.
    Battery(u8),
    /// Windows turned the energy saver on.
    Saver(u8),
}

/// The notification card on screen.
pub struct ShownNotice {
    pub notice: Notice,
    /// How many came before it while the card was up: "+2".
    pub more: u32,
    /// When the island folds; None while the pointer is on it.
    until: Option<Instant>,
    /// When it came up: a download's buttons take no click in its first
    /// moment (`CLICK_GUARD`).
    shown_at: Instant,
}

fn agent_name(tag: &str) -> &'static str {
    match tag {
        "claude-desktop" => "Claude",
        "codex" => "Codex",
        _ => "Claude Code",
    }
}

fn last_component(path: &str) -> &str {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default()
}

fn project_name(cwd: &str) -> String {
    let name = last_component(cwd);
    if name.is_empty() { "Session".to_string() } else { name.to_string() }
}

/// Text on one line, at most `max` characters (the island elides it further).
fn one_line(text: &str, max: usize) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// The tools whose PostToolUse means a file was written.
const WRITE_TOOLS: [&str; 4] = ["Edit", "MultiEdit", "Write", "NotebookEdit"];

/// What a tool does, short, as the folded island shows it: "Edit · island.ts",
/// "Bash · cargo test" (hooks.ts stepLabel, with the tool's own name as on the
/// mockup).
fn step_label(tool: &str, input: &Value) -> String {
    let field = |k: &str| input.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty());
    let target = field("command")
        .map(|c| one_line(c, 40))
        .or_else(|| field("path").or_else(|| field("file_path")).map(|p| last_component(p).to_string()))
        .or_else(|| field("query").map(|q| one_line(q, 40)));
    match target {
        Some(t) => format!("{tool} · {t}"),
        None => tool.to_string(),
    }
}

fn approval_target(tool: &str, input: &Value) -> String {
    APPROVAL_FIELDS
        .iter()
        .find_map(|f| input.get(f).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()))
        .map_or_else(|| tool.to_string(), |v| format!("{tool} · {v}"))
}

/// The questions of an AskUserQuestion call, if the island can show every one
/// of them with options to pick (hooks.ts askedQuestions).
fn asked_questions(input: &Value) -> Option<Vec<Question>> {
    let mut list = Vec::new();
    for raw in input.get("questions")?.as_array()? {
        let text = raw.get("question").and_then(Value::as_str).unwrap_or_default();
        let options: Vec<String> = raw
            .get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|o| o.get("label").and_then(Value::as_str).filter(|l| !l.is_empty()).map(String::from))
            .collect();
        // A question the relay cut short would be answered under the wrong text.
        if text.is_empty() || text.ends_with('…') || options.len() < 2 {
            return None;
        }
        let multi = raw.get("multiSelect").and_then(Value::as_bool).unwrap_or(false);
        list.push(Question { text: text.to_string(), options, multi });
    }
    (!list.is_empty()).then_some(list)
}

/// What the orb shows. Thinking counts as working; a question, an approval
/// and a rate limit count as waiting.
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

/// What holds the island open: the note and the settings with the keyboard,
/// the introduction without it (issue #16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    Note,
    Settings,
    Intro,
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
    /// What it does now: the prompt, then each tool with its target.
    step: String,
    /// The two steps before, newest first.
    older: Vec<String>,
    /// The files this turn wrote, by path.
    files: Vec<String>,
    /// What a Notification that waits for you said.
    asks: String,
    /// The turn's answer, on one line: Stop's `last_assistant_message`.
    last: String,
    /// The folder it runs in, by name.
    project: String,
    /// When it last heard an event: of two equally urgent sessions, the newer shows.
    seq: u64,
    /// The agent's process (the relay's `nimbus_agent_pid`): once it is gone,
    /// so is the session, SessionEnd or not.
    pid: Option<u32>,
}

impl Session {
    fn new() -> Self {
        Session {
            orb: Orb::Idle,
            idle_at: None,
            step: String::new(),
            older: Vec::new(),
            files: Vec::new(),
            asks: String::new(),
            last: String::new(),
            project: String::new(),
            seq: 0,
            pid: None,
        }
    }

    /// A new step; the one before fades into `older`.
    fn set_step(&mut self, step: String) {
        if !self.step.is_empty() {
            self.older.insert(0, std::mem::take(&mut self.step));
            self.older.truncate(2);
        }
        self.step = step;
    }

    fn files_label(&self) -> String {
        match self.files.len() {
            0 => "Fertig".to_string(),
            1 => "Fertig · 1 Datei".to_string(),
            n => format!("Fertig · {n} Dateien"),
        }
    }
}

/// The open island without a card: the session the orb shows, in focus
/// (board "Nimbus · Übersicht", direction A).
#[derive(Debug, PartialEq)]
pub struct Overview {
    pub agent: &'static str,
    pub project: String,
    pub orb: Orb,
    /// What it does, or how its turn ended.
    pub heading: String,
    /// The two steps before, newest first (while it works, waits or failed).
    pub older: Vec<String>,
    /// Claude's answer after the turn, until the next prompt.
    pub last: String,
    /// The other sessions, most urgent first: "Codex · my-project · fertig".
    pub others: Vec<(Orb, String)>,
}

fn state_word(orb: Orb) -> &'static str {
    match orb {
        Orb::Idle => "ruhig",
        Orb::Finished => "fertig",
        Orb::Working => "arbeitet",
        Orb::Error => "Fehler",
        Orb::Waiting => "wartet",
    }
}

pub struct Model {
    /// By agent tag (empty for Claude Code) and session id.
    sessions: HashMap<(String, String), Session>,
    view: View,
    /// When the folded island hides.
    hide_at: Option<Instant>,
    /// The pointer is over the island.
    hovered: bool,
    /// One card, one request: a second request goes back to its terminal.
    card: Option<Card>,
    /// Counts events, for `Session::seq`.
    seq: u64,
    /// What Spotify has loaded, if anything.
    song: Option<Song>,
    dnd: Dnd,
    /// When the minutes left of do not disturb drop by one, for the island's count.
    dnd_minute_at: Option<Instant>,
    /// The note or the settings are open: they hold the island open and a
    /// card back.
    holding: Option<Hold>,
    /// Notifications come up at all ("Benachrichtigungen zeigen"), and from
    /// which apps, by AppUserModelId.
    notices_on: bool,
    notice_apps: HashSet<String>,
    /// The notification card on screen.
    notice: Option<ShownNotice>,
    /// The newest notification that came behind a card or the open note, and
    /// since when its close time counts.
    held: Option<(Notice, Instant)>,
    /// The search bar is up under the island (Alt+Space): the island stays
    /// folded on screen, the pointer does not open it.
    capture: Capture,
    /// The power line and until when it stands.
    power: Option<(Power, Instant)>,
    /// The owner is away (`is_away`): Nimbus sleeps and counts what happens.
    away: bool,
    missed: Missed,
    /// Back: what was missed, and until when it stands.
    back: Option<(String, Instant)>,
    /// An appointment about to begin or just begun (calendar.rs, `soon`):
    /// "Daily · in 10 min".
    appointment: Option<String>,
    /// How often the orb has glanced at a notification without a card.
    glances: u32,
    /// A full-screen app is in front (main.rs's game mode).
    full_screen: bool,
}

/// Do not disturb (board "Nimbus · Notiz und Nicht stören"): no cards and no reveals; permission requests go straight to
/// their terminal. The orb still follows the sessions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dnd {
    Off,
    Until(Instant),
    Endless,
}

/// What stands in the middle of the folded island: do not disturb first (the
/// board "Nimbus · Notiz und Nicht stören"), then the power line for its few
/// seconds, then the session's line, then the song that plays, then the clock
/// (board "Nimbus · Musik", E1).
#[derive(Debug, PartialEq)]
pub enum Folded {
    /// The minutes left, None without an end.
    Dnd(Option<u64>),
    Power(Power),
    /// Back after being away: what was missed (`Missed::line`).
    Back(String),
    /// An appointment about to begin: "Daily · in 10 min".
    Appointment(String),
    Session(Orb, String),
    Song(String),
    Clock,
}

/// Whole minutes left until `at`, rounded up: "24 min" until the 24th has passed.
fn minutes_left(at: Instant, now: Instant) -> u64 {
    at.saturating_duration_since(now).as_millis().div_ceil(60_000) as u64
}

/// The next moment the minutes left until `at` drop by one.
fn next_minute(at: Instant, now: Instant) -> Option<Instant> {
    let left = at.saturating_duration_since(now);
    if left.is_zero() {
        return None;
    }
    let into = left.as_millis() % 60_000;
    Some(now + Duration::from_millis(if into == 0 { 60_000 } else { into as u64 }))
}

impl Model {
    /// The island starts folded, with no countdown: it hides only after the pointer has left it or an event has
    /// brought it back.
    pub fn new() -> Self {
        Model {
            sessions: HashMap::new(),
            view: View::Compact,
            hide_at: None,
            hovered: false,
            card: None,
            seq: 0,
            song: None,
            dnd: Dnd::Off,
            dnd_minute_at: None,
            holding: None,
            notices_on: false,
            notice_apps: HashSet::new(),
            notice: None,
            held: None,
            capture: Capture::default(),
            power: None,
            away: false,
            missed: Missed::default(),
            back: None,
            appointment: None,
            glances: 0,
            full_screen: false,
        }
    }

    /// Counts the orb's glances: main.rs plays one for each new count.
    pub fn glances(&self) -> u32 {
        self.glances
    }

    pub fn away(&self) -> bool {
        self.away
    }

    /// The owner went away or came back (main.rs asks `is_away` once a
    /// second). Back, what was missed stands in the folded middle for
    /// `BACK_FOR` and brings a hidden island back; with nothing missed
    /// Nimbus only wakes.
    pub fn set_away(&mut self, away: bool, now: Instant) {
        if away == self.away {
            return;
        }
        self.away = away;
        let missed = std::mem::take(&mut self.missed);
        if !away {
            if let Some(line) = missed.line() {
                self.back = Some((line, now + BACK_FOR));
                self.reveal(now);
            }
        }
    }

    pub fn note_open(&self) -> bool {
        self.holding == Some(Hold::Note)
    }

    pub fn settings_open(&self) -> bool {
        self.holding == Some(Hold::Settings)
    }

    pub fn intro_open(&self) -> bool {
        self.holding == Some(Hold::Intro)
    }

    /// The first start, or "Zeigen" in the settings: the island opens on the
    /// introduction alone, in place of the note or the settings.
    pub fn open_intro(&mut self) {
        self.hold(Hold::Intro);
    }

    /// The introduction ends ("Fertig", "Überspringen", a click beside it).
    pub fn close_intro(&mut self, now: Instant) {
        if self.intro_open() {
            self.let_go(now);
        }
    }

    /// The note button or Ctrl+Alt+K: the island opens on the note, in place
    /// of a notification's card (and of the settings).
    pub fn open_note(&mut self) {
        self.hold(Hold::Note);
    }

    /// The gear or "Einstellungen" in the tray: the island opens on the
    /// settings alone, in place of the note.
    pub fn open_settings(&mut self) {
        self.hold(Hold::Settings);
    }

    fn hold(&mut self, hold: Hold) {
        self.holding = Some(hold);
        self.notice = None;
        self.hide_at = None;
        self.view = View::Open;
    }

    /// The settings go (their cross, the gear, Esc), as the note goes.
    pub fn close_settings(&mut self, now: Instant) {
        if self.settings_open() {
            self.let_go(now);
        }
    }

    /// The note goes (its button, Ctrl+Alt+K, Esc, a click elsewhere).
    pub fn close_note(&mut self, now: Instant) {
        if self.note_open() {
            self.let_go(now);
        }
    }

    /// The note or the settings go. A card they held back comes up now;
    /// otherwise the island folds unless the pointer is on it. A notification
    /// held back counts its close time from now, and comes up unless a card
    /// still holds it.
    fn let_go(&mut self, now: Instant) {
        self.holding = None;
        match &self.card {
            Some(card) if !card.folded => self.view = View::Open,
            _ if !self.hovered => self.fold(now),
            _ => self.fold_if_empty(now),
        }
        if let Some((_, since)) = &mut self.held {
            *since = now;
        }
        self.release_held(now);
    }

    /// The settings: notifications on or off, and the apps switched on.
    pub fn set_notice_filter(&mut self, on: bool, apps: impl IntoIterator<Item = String>) {
        self.notices_on = on;
        self.notice_apps = apps.into_iter().collect();
    }

    /// A Windows notification. From an app switched on, it opens the island on
    /// its card, or waits behind Claude's card or the open note (the newest
    /// only). Do not disturb drops it: Windows keeps it in its centre.
    pub fn on_notice(&mut self, notice: Notice, now: Instant) {
        if !self.notices_on {
            return;
        }
        // From an app without a card, the orb glances at it, as someone
        // looks up at a sound (the owner, 2026-11-19: Nimbus did nothing
        // outside agent coding). Not under do not disturb, not while hidden.
        if !self.notice_apps.contains(&notice.app_id) {
            if self.dnd == Dnd::Off && self.view != View::Hidden {
                self.glances += 1;
            }
            return;
        }
        if self.away {
            self.missed.notices += 1;
        }
        self.take_notice(notice, now);
    }

    /// A newer Nimbus (update.rs, once after a start): its card as a
    /// notification's, with "Später" and "Aktualisieren". Never forced: do not
    /// disturb drops it, the settings window still offers it.
    pub fn on_update(&mut self, notice: Notice, now: Instant) {
        self.take_notice(notice, now);
    }

    /// A finished download (main.rs passes only those it is to show): its
    /// card as a notification's, with "Verwerfen" and "Öffnen".
    pub fn on_download(&mut self, notice: Notice, now: Instant) {
        if self.away {
            self.missed.downloads += 1;
        }
        self.take_notice(notice, now);
    }

    fn take_notice(&mut self, notice: Notice, now: Instant) {
        if self.dnd != Dnd::Off {
            return;
        }
        if self.card.is_some() || self.holding.is_some() {
            self.held = Some((notice, now));
            return;
        }
        self.show_notice(notice, now);
    }

    /// The card comes up, in place of one on screen, whose count it carries
    /// on. Its close time starts now, or once the pointer has left.
    fn show_notice(&mut self, notice: Notice, now: Instant) {
        let more = self.notice.as_ref().map_or(0, |shown| shown.more + 1);
        let until = (!self.hovered).then(|| now + notice.close_time());
        self.notice = Some(ShownNotice { notice, more, until, shown_at: now });
        self.view = View::Open;
        self.hide_at = None;
    }

    /// The notification that waited comes up once neither a card nor the note
    /// holds it, unless it is older than its close time by then.
    fn release_held(&mut self, now: Instant) {
        if self.card.is_some() || self.holding.is_some() || self.dnd != Dnd::Off {
            return;
        }
        let Some((notice, since)) = self.held.take() else { return };
        if now.saturating_duration_since(since) <= notice.close_time() {
            self.show_notice(notice, now);
        }
    }

    /// The notification card on screen, while no other card is.
    pub fn notice(&self) -> Option<&ShownNotice> {
        self.notice.as_ref()
    }

    /// What is left of the card's close time, from 1 to 0, for the bar that
    /// drains under it; 1 while the pointer holds it.
    pub fn notice_left(&self, now: Instant) -> f32 {
        match (&self.notice, self.notice_until()) {
            (Some(shown), Some(until)) => {
                until.saturating_duration_since(now).as_secs_f32() / shown.notice.close_time().as_secs_f32()
            }
            _ => 1.0,
        }
    }

    /// "Verwerfen" (false) or "Öffnen" (true) on a download's card: the card
    /// goes, and the island folds unless the pointer is on it. The file to
    /// open, if it was "Öffnen". Nothing in the card's first moment. The file
    /// is never deleted.
    pub fn end_action(&mut self, yes: bool, now: Instant) -> Option<NoticeAction> {
        let shown = self.notice.as_ref()?;
        if shown.notice.action.is_none() || now.saturating_duration_since(shown.shown_at) < CLICK_GUARD {
            return None;
        }
        let action = self.notice.take().and_then(|shown| shown.notice.action);
        if !self.hovered {
            self.fold(now);
        }
        if yes { action } else { None }
    }

    /// The apps that use the microphone and the camera changed. One starting
    /// to (none before) brings a hidden island back folded, with its minute.
    pub fn set_capture(&mut self, capture: Capture, now: Instant) {
        let starts = (self.capture.mic.is_empty() && !capture.mic.is_empty())
            || (self.capture.cam.is_empty() && !capture.cam.is_empty());
        self.capture = capture;
        if starts {
            self.reveal(now);
        }
    }

    pub fn capture(&self) -> &Capture {
        &self.capture
    }

    /// Plugged in or out, or the energy saver on: the line stands in the
    /// folded middle for `POWER_FOR` and brings a hidden island back. Not
    /// under do not disturb.
    pub fn on_power(&mut self, power: Power, now: Instant) {
        if self.dnd != Dnd::Off {
            return;
        }
        self.power = Some((power, now + POWER_FOR));
        self.reveal(now);
    }

    /// The card's close time runs: when the island folds.
    pub fn notice_until(&self) -> Option<Instant> {
        self.notice.as_ref().and_then(|n| n.until)
    }

    /// Do not disturb as it stands.
    pub fn dnd(&self) -> Dnd {
        self.dnd
    }

    /// Turns do not disturb on (a duration from the picker, or without an end)
    /// or off. Turning it on hands a waiting card back to its terminal, drops
    /// the notifications, and folds the island.
    pub fn set_dnd(&mut self, dnd: Dnd, now: Instant) -> Vec<Reply> {
        self.dnd = dnd;
        self.dnd_minute_at = match dnd {
            Dnd::Until(at) => next_minute(at, now),
            _ => None,
        };
        if dnd == Dnd::Off {
            self.fold_if_empty(now);
            return vec![];
        }
        self.holding = None;
        self.notice = None;
        self.held = None;
        let replies = self.card.as_ref().map(|c| vec![Reply::Decline(c.request_id.clone())]).unwrap_or_default();
        self.end_card(now);
        self.hovered = false;
        self.fold(now);
        replies
    }

    /// Ctrl+Alt+F: on without an end, or off.
    pub fn toggle_dnd(&mut self, now: Instant) -> Vec<Reply> {
        let next = if self.dnd == Dnd::Off { Dnd::Endless } else { Dnd::Off };
        self.set_dnd(next, now)
    }

    /// The minutes do not disturb has left, None without an end or when off.
    pub fn dnd_minutes(&self, now: Instant) -> Option<u64> {
        match self.dnd {
            Dnd::Until(at) => Some(minutes_left(at, now)),
            _ => None,
        }
    }

    /// Spotify's song changed, started, paused, or went away. Music keeps
    /// Nimbus on screen (the owner, 2026-11-19: "man übersieht ihn", it hid a
    /// minute after every fold): starting to play brings a hidden island back
    /// (a new song alone does not), and once it pauses the folded island's
    /// minute runs again. Not under do not disturb.
    pub fn set_song(&mut self, song: Option<Song>, now: Instant) {
        let was = self.playing();
        self.song = song;
        let is = self.playing();
        if is && !was && !self.full_screen {
            self.reveal(now);
        }
        if was && !is {
            self.start_minute(now);
        }
    }

    /// An appointment comes up or goes (calendar.rs, `soon`): its coming
    /// brings a hidden island back and keeps it on screen, as music does,
    /// until the appointment has begun a few minutes ago.
    pub fn set_appointment(&mut self, line: Option<String>, now: Instant) {
        let was = self.appointment.is_some();
        self.appointment = line;
        let is = self.appointment.is_some();
        if is && !was && !self.full_screen {
            self.reveal(now);
        }
        if was && !is {
            self.start_minute(now);
        }
    }

    /// A full-screen app came to the front or went (main.rs's game mode):
    /// music then neither keeps nor brings the island over it, and its
    /// minute starts (the review of 2026-11-19: it stood over games).
    pub fn set_full_screen(&mut self, full: bool, now: Instant) {
        self.full_screen = full;
        if full {
            self.start_minute(now);
        }
    }

    /// Music no longer keeps the folded island: its minute starts, unless
    /// something else holds it (the pointer, the search bar, a card folded
    /// with "Später") or the minute already runs.
    fn start_minute(&mut self, now: Instant) {
        if self.view == View::Compact && self.hide_at.is_none() && self.card.is_none() && !self.hovered {
            self.hide_at = Some(now + HIDE_AFTER);
        }
    }

    fn playing(&self) -> bool {
        self.song.as_ref().is_some_and(|s| s.playing)
    }

    /// The folded island widens while Spotify plays and shows it (the
    /// owner, 2026-11-19, in place of the blob of PR #43).
    pub fn music_wide(&self) -> bool {
        self.playing()
    }

    /// The song for the open island's bar, playing or paused.
    pub fn song(&self) -> Option<&Song> {
        self.song.as_ref()
    }

    pub fn folded(&self, now: Instant) -> Folded {
        if self.dnd != Dnd::Off {
            return Folded::Dnd(self.dnd_minutes(now));
        }
        if let Some((power, until)) = self.power {
            if until > now {
                return Folded::Power(power);
            }
        }
        if let Some((line, until)) = &self.back {
            if *until > now {
                return Folded::Back(line.clone());
            }
        }
        if let Some(line) = &self.appointment {
            return Folded::Appointment(line.clone());
        }
        if let Some((orb, line)) = self.line() {
            return Folded::Session(orb, line);
        }
        match &self.song {
            Some(song) if song.playing && song.artist.is_empty() => Folded::Song(song.title.clone()),
            Some(song) if song.playing => Folded::Song(format!("{} · {}", song.title, song.artist)),
            _ => Folded::Clock,
        }
    }

    pub fn orb(&self) -> Orb {
        self.sessions.values().map(|s| s.orb).max_by_key(|o| o.urgency()).unwrap_or(Orb::Idle)
    }

    /// The line the folded island shows in place of the clock, with the state
    /// it belongs to: the session the orb shows (the newer of two equally
    /// urgent ones). None while that session is idle.
    pub fn line(&self) -> Option<(Orb, String)> {
        let (key, s) = self.focus()?;
        let text = match s.orb {
            Orb::Idle => return None,
            Orb::Working => s.step.clone(),
            Orb::Waiting => match &self.card {
                Some(card) if &card.key == key => card.waiting_line(),
                _ => s.asks.clone(),
            },
            Orb::Finished => s.files_label(),
            Orb::Error => "Fehlgeschlagen".to_string(),
        };
        (!text.is_empty()).then_some((s.orb, text))
    }

    /// The session the orb shows: the most urgent, of equals the newer.
    fn focus(&self) -> Option<(&(String, String), &Session)> {
        self.sessions.iter().max_by_key(|(_, s)| (s.orb.urgency(), s.seq))
    }

    /// What the open island shows when no card waits. None without a session.
    pub fn overview(&self) -> Option<Overview> {
        let (key, s) = self.focus()?;
        let ended = !s.last.is_empty() || matches!(s.orb, Orb::Finished);
        let heading = match s.orb {
            Orb::Working if s.step.is_empty() => "Arbeitet".to_string(),
            Orb::Working => s.step.clone(),
            Orb::Waiting => s.asks.clone(),
            Orb::Error => "Fehlgeschlagen".to_string(),
            Orb::Finished => s.files_label(),
            Orb::Idle if ended => s.files_label(),
            Orb::Idle => "Alles ruhig".to_string(),
        };
        let shows_steps = matches!(s.orb, Orb::Working | Orb::Waiting | Orb::Error);
        let mut others: Vec<_> = self.sessions.iter().filter(|(k, _)| *k != key).collect();
        others.sort_by_key(|(_, o)| std::cmp::Reverse((o.orb.urgency(), o.seq)));
        Some(Overview {
            agent: agent_name(&key.0),
            project: if s.project.is_empty() { "Session".to_string() } else { s.project.clone() },
            orb: s.orb,
            heading,
            older: if shows_steps { s.older.clone() } else { Vec::new() },
            last: if shows_steps { String::new() } else { s.last.clone() },
            others: others
                .into_iter()
                .map(|(k, o)| {
                    let project = if o.project.is_empty() { "Session" } else { &o.project };
                    (o.orb, format!("{} · {project} · {}", agent_name(&k.0), state_word(o.orb)))
                })
                .collect(),
        })
    }

    pub fn view(&self) -> View {
        self.view
    }

    pub fn card(&self) -> Option<&Card> {
        self.card.as_ref()
    }

    /// The next moment `tick` has something to do, if any.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.sessions
            .values()
            .filter_map(|s| s.idle_at)
            .chain(self.hide_at)
            .chain(self.dnd_minute_at)
            .chain(self.notice_until())
            .chain(self.power.map(|(_, until)| until))
            .chain(self.back.as_ref().map(|(_, until)| *until))
            .min()
    }

    pub fn tick(&mut self, now: Instant) {
        if let Dnd::Until(at) = self.dnd {
            if at <= now {
                self.dnd = Dnd::Off;
                self.dnd_minute_at = None;
                self.fold_if_empty(now);
            } else if self.dnd_minute_at.is_some_and(|m| m <= now) {
                self.dnd_minute_at = next_minute(at, now);
            }
        }
        for s in self.sessions.values_mut() {
            if s.idle_at.is_some_and(|at| at <= now) {
                s.idle_at = None;
                s.orb = Orb::Idle;
            }
        }
        if self.power.is_some_and(|(_, until)| until <= now) {
            self.power = None;
        }
        if self.back.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.back = None;
        }
        if self.hide_at.is_some_and(|at| at <= now) {
            self.hide_at = None;
            // Music keeps it on screen; its minute starts once the song pauses.
            if self.view == View::Compact
                && !((self.playing() || self.appointment.is_some()) && self.dnd == Dnd::Off && !self.full_screen)
            {
                self.view = View::Hidden;
            }
        }
        // The notification's card has had its time: the island folds.
        if self.notice_until().is_some_and(|at| at <= now) {
            self.notice = None;
            self.fold(now);
        }
    }

    /// Over the island, hidden or folded, it opens all the way. A
    /// notification's card stays while the pointer is on it.
    pub fn mouse_entered(&mut self) {
        self.hovered = true;
        self.hide_at = None;
        // Also with nothing to show: the calm island, the buttons and the
        // date (the owner, 2026-12-04; folded from 2026-12-01).
        self.view = View::Open;
        if let Some(shown) = &mut self.notice {
            shown.until = None;
        }
    }

    /// Whether the open island has anything to show: a session, a card, a
    /// notification, the note, do not disturb or a song.
    fn has_content(&self) -> bool {
        !self.sessions.is_empty()
            || self.card.is_some()
            || self.notice.is_some()
            || self.holding.is_some()
            || self.dnd != Dnd::Off
            || self.song.is_some()
    }

    /// An open island left with nothing to show folds (the last session
    /// ended, the note closed, do not disturb went off), unless the pointer
    /// is over it: then it shows the calm island. It hides a minute after the
    /// pointer has left, not before.
    fn fold_if_empty(&mut self, now: Instant) {
        if self.view == View::Open && !self.has_content() && !self.hovered {
            self.view = View::Compact;
            self.hide_at = (!self.hovered).then(|| now + HIDE_AFTER);
        }
    }

    /// The island folds the moment the pointer leaves, and hides a minute
    /// later. A card waiting for an answer keeps it open; one folded away with
    /// "Später" folds it again and keeps it on screen. A notification's card
    /// stays open for its whole close time again.
    pub fn mouse_left(&mut self, now: Instant) {
        self.hovered = false;
        if self.holding.is_some() {
            return;
        }
        match &self.card {
            Some(card) if !card.folded => {}
            Some(_) => self.view = View::Compact,
            None => match &mut self.notice {
                Some(shown) => shown.until = Some(now + shown.notice.close_time()),
                None => self.fold(now),
            },
        }
    }

    /// Folded, hidden a minute later. A hidden island stays hidden.
    fn fold(&mut self, now: Instant) {
        // The open note or settings hold the island open.
        if self.view == View::Hidden || self.holding.is_some() {
            return;
        }
        self.view = View::Compact;
        self.hide_at = Some(now + HIDE_AFTER);
    }

    /// Nimbus was started again (the Start menu while it runs): the island
    /// shows that it is there. A hidden one comes back folded, also under do
    /// not disturb, as it was asked for; a folded one starts its minute anew.
    pub fn started_again(&mut self, now: Instant) {
        match self.view {
            View::Hidden => {
                self.view = View::Compact;
                self.hide_at = Some(now + HIDE_AFTER);
            }
            View::Compact if self.hide_at.is_some() => self.hide_at = Some(now + HIDE_AFTER),
            _ => {}
        }
    }

    /// A hidden island comes back folded and hides again a minute later. One
    /// that is on screen keeps its countdown.
    fn reveal(&mut self, now: Instant) {
        // Do not disturb: the orb changes, the island stays put.
        if self.view != View::Hidden || self.dnd != Dnd::Off {
            return;
        }
        self.view = View::Compact;
        self.hide_at = Some(now + HIDE_AFTER);
    }

    /// The card goes: its session carries on, and the island folds unless the
    /// pointer is on it, or a notification that waited behind it comes up.
    fn end_card(&mut self, now: Instant) {
        let Some(card) = self.card.take() else { return };
        if let Some(s) = self.sessions.get_mut(&card.key) {
            s.orb = Orb::Working;
            s.idle_at = None;
        }
        if !self.hovered {
            self.fold(now);
        }
        self.release_held(now);
    }

    /// The relay stopped waiting on this request: the card would answer nothing.
    pub fn approval_gone(&mut self, request_id: &str, now: Instant) {
        if self.card.as_ref().is_some_and(|c| c.request_id == request_id) {
            self.end_card(now);
        }
    }

    /// Clicks in the card's first moment are dropped. Returns the card if a
    /// click may act on it.
    fn clickable(&mut self, now: Instant) -> Option<&mut Card> {
        self.card.as_mut().filter(|c| now.saturating_duration_since(c.shown_at) >= CLICK_GUARD)
    }

    /// Allow (`true`) or Deny on a permission card.
    pub fn decide(&mut self, allow: bool, now: Instant) -> Vec<Reply> {
        let Some(card) = self.clickable(now) else { return vec![] };
        if !matches!(card.ask, Ask::Approval(_)) {
            return vec![];
        }
        let reply = Reply::Decide(card.request_id.clone(), if allow { "allow" } else { "deny" });
        self.end_card(now);
        vec![reply]
    }

    /// An option of the question on screen. In a pick-one question it is the
    /// answer; in a pick-several one it is ticked or unticked.
    pub fn pick(&mut self, option: usize, now: Instant) -> Vec<Reply> {
        let Some(card) = self.clickable(now) else { return vec![] };
        let Ask::Questions { list, index, picked, .. } = &mut card.ask else { return vec![] };
        let question = &list[*index];
        let Some(label) = question.options.get(option).cloned() else { return vec![] };
        if question.multi {
            picked[option] = !picked[option];
            return vec![];
        }
        self.answer(Value::String(label), now)
    }

    /// "Fertig" of a pick-several question: what is ticked is the answer.
    pub fn done(&mut self, now: Instant) -> Vec<Reply> {
        let Some(card) = self.clickable(now) else { return vec![] };
        let Ask::Questions { list, index, picked, .. } = &card.ask else { return vec![] };
        let question = &list[*index];
        let chosen: Vec<Value> = question
            .options
            .iter()
            .zip(picked)
            .filter(|(_, on)| **on)
            .map(|(label, _)| Value::String(label.clone()))
            .collect();
        if !question.multi || chosen.is_empty() {
            return vec![];
        }
        self.answer(Value::Array(chosen), now)
    }

    /// Records the answer to the question on screen, then shows the next one,
    /// or sends them all after the last.
    fn answer(&mut self, answer: Value, now: Instant) -> Vec<Reply> {
        let Some(card) = self.card.as_mut() else { return vec![] };
        let Ask::Questions { list, index, answers, picked } = &mut card.ask else { return vec![] };
        answers.insert(list[*index].text.clone(), answer);
        *index += 1;
        if *index < list.len() {
            *picked = vec![false; list[*index].options.len()];
            card.shown_at = now;
            return vec![];
        }
        let reply = Reply::Answer(card.request_id.clone(), std::mem::take(answers));
        self.end_card(now);
        vec![reply]
    }

    /// "Im Terminal": the request goes back to the terminal at once.
    pub fn to_terminal(&mut self, now: Instant) -> Vec<Reply> {
        let Some(card) = &self.card else { return vec![] };
        let reply = Reply::Decline(card.request_id.clone());
        self.end_card(now);
        vec![reply]
    }

    /// "Später": the island folds, the request keeps waiting, and the island
    /// stays on screen until it is answered.
    pub fn later(&mut self) {
        let Some(card) = self.card.as_mut() else { return };
        card.folded = true;
        self.view = View::Compact;
        self.hide_at = None;
    }

    /// The agents' processes the sessions run in, to watch for their end.
    pub fn agent_pids(&self) -> Vec<u32> {
        let mut pids: Vec<u32> = self.sessions.values().filter_map(|s| s.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        pids
    }

    /// An agent's process has ended (its window or terminal closed): its
    /// sessions go, as on SessionEnd, and a card of theirs with them, its
    /// relay gone too.
    pub fn agent_gone(&mut self, pid: u32, now: Instant) {
        let gone: Vec<(String, String)> =
            self.sessions.iter().filter(|(_, s)| s.pid == Some(pid)).map(|(k, _)| k.clone()).collect();
        if gone.is_empty() {
            return;
        }
        if self.card.as_ref().is_some_and(|c| gone.contains(&c.key)) {
            self.end_card(now);
        }
        for key in gone {
            self.sessions.remove(&key);
        }
        self.fold_if_empty(now);
    }

    /// One hook event, as the relay forwards it, and what to tell the relay.
    pub fn on_hook(&mut self, payload: &Value, now: Instant) -> Vec<Reply> {
        let text = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or_default();
        let tag = text("nimbus_agent");
        let key = (tag.to_string(), text("session_id").to_string());
        let name = text("hook_event_name");
        let mut replies = Vec::new();

        // The turn that asked is over (answered in the terminal, interrupted,
        // a new prompt), so the card would be lying: it goes, and the relay is
        // released without a decision.
        if TURN_OVER.contains(&name) && self.card.as_ref().is_some_and(|c| c.key == key) {
            let card = self.card.as_ref().unwrap();
            replies.push(Reply::Decline(card.request_id.clone()));
            self.end_card(now);
        }
        // The question was answered in the terminal.
        if name == "PostToolUse"
            && text("tool_name") == "AskUserQuestion"
            && self.card.as_ref().is_some_and(|c| c.key == key && matches!(c.ask, Ask::Questions { .. }))
        {
            self.end_card(now);
        }

        if name == "PermissionRequest" {
            replies.extend(self.permission_request(payload, key, now));
            return replies;
        }

        // The events that start or carry on a turn make the session if it is
        // new; the others only change a session that is already there.
        if matches!(name, "SessionStart" | "UserPromptSubmit" | "PreToolUse") {
            self.sessions.entry(key.clone()).or_insert_with(Session::new);
        }
        let Some(session) = self.sessions.get_mut(&key) else { return replies };
        self.seq += 1;
        session.seq = self.seq;
        if let Some(pid) = payload.get("nimbus_agent_pid").and_then(Value::as_u64) {
            session.pid = u32::try_from(pid).ok();
        }

        // What the folded island says about the session.
        let tool = text("tool_name");
        let input = payload.get("tool_input").unwrap_or(&Value::Null);
        if !last_component(text("cwd")).is_empty() {
            session.project = last_component(text("cwd")).to_string();
        }
        match name {
            "UserPromptSubmit" => {
                session.step.clear();
                session.older.clear();
                session.set_step(one_line(text("prompt"), 60));
                session.files.clear();
                session.asks.clear();
                session.last.clear();
            }
            "PreToolUse" => session.set_step(step_label(if tool.is_empty() { "Tool" } else { tool }, input)),
            "Stop" => {
                let answer = payload.get("last_assistant_message").and_then(Value::as_str).unwrap_or(text("message"));
                session.last = one_line(answer, 400);
            }
            "PostToolUse" if WRITE_TOOLS.contains(&tool) => {
                if let Some(path) = input.get("file_path").and_then(Value::as_str) {
                    if !session.files.iter().any(|f| f == path) {
                        session.files.push(path.to_string());
                    }
                }
            }
            "Notification" => session.asks = one_line(text("message"), 60),
            _ => {}
        }

        // The orb's new state for this session, and whether a hidden island
        // comes back for it.
        let (orb, reveals) = match name {
            "SessionStart" => (None, true),
            "UserPromptSubmit" | "PreToolUse" => (Some(Orb::Working), true),
            "PostToolUse" | "PostToolUseFailure" => (Some(Orb::Working), false),
            "Notification" => {
                let message = text("message");
                let lower = message.to_lowercase();
                let waits = lower.contains("rate limit") || message.ends_with('?');
                (waits.then_some(Orb::Waiting), false)
            }
            "Stop" => (Some(Orb::Finished), true),
            "StopFailure" => (Some(Orb::Error), true),
            "Interrupt" => (Some(Orb::Idle), false),
            "SessionEnd" => {
                self.sessions.remove(&key);
                self.fold_if_empty(now);
                return replies;
            }
            _ => (None, false),
        };
        if let Some(orb) = orb {
            session.orb = orb;
            session.idle_at = (orb == Orb::Finished).then(|| now + FINISHED_FOR);
        }
        if self.away {
            match orb {
                Some(Orb::Finished) => self.missed.finished += 1,
                Some(Orb::Error) => self.missed.failed += 1,
                _ => {}
            }
        }
        if reveals {
            self.reveal(now);
        }
        replies
    }

    /// A permission request: its card comes up over whatever is open, or the
    /// request goes straight back to the terminal.
    fn permission_request(&mut self, payload: &Value, key: (String, String), now: Instant) -> Vec<Reply> {
        let Some(id) = payload.get("request_id").and_then(Value::as_str) else { return vec![] };
        // An agent the relay does not wait on, or a second request while a
        // card is up: a card would leave someone looking at a request nobody
        // can answer.
        // Do not disturb: no card on a screen others may be watching.
        if !DECIDING_AGENTS.contains(&key.0.as_str())
            || self.dnd != Dnd::Off
            || self.card.as_ref().is_some_and(|c| c.request_id != id)
        {
            return vec![Reply::Decline(id.to_string())];
        }
        let tool = payload.get("tool_name").and_then(Value::as_str).unwrap_or("Tool");
        let input = payload.get("tool_input").unwrap_or(&Value::Null);
        let questions = (tool == "AskUserQuestion" && ASKING_AGENTS.contains(&key.0.as_str()))
            .then(|| asked_questions(input))
            .flatten();
        let ask = match questions {
            Some(list) => {
                let picked = vec![false; list[0].options.len()];
                Ask::Questions { list, index: 0, answers: HashMap::new(), picked }
            }
            None => Ask::Approval(approval_target(tool, input)),
        };
        let asks = match input.get("command").and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty()) {
            Some(command) => format!("{} ausführen?", one_line(command, 40)),
            None => format!("{}?", step_label(tool, input)),
        };
        let session = self.sessions.entry(key.clone()).or_insert_with(Session::new);
        session.orb = Orb::Waiting;
        session.idle_at = None;
        let cwd = payload.get("cwd").and_then(Value::as_str).unwrap_or_default();
        if !last_component(cwd).is_empty() {
            session.project = last_component(cwd).to_string();
        }
        // Claude's card takes the place of a notification's.
        self.notice = None;
        self.card = Some(Card {
            request_id: id.to_string(),
            agent: agent_name(&key.0),
            project: project_name(payload.get("cwd").and_then(Value::as_str).unwrap_or_default()),
            key,
            ask,
            asks,
            shown_at: now,
            folded: false,
        });
        self.view = View::Open;
        self.hide_at = None;
        vec![Reply::Ack(id.to_string())]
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
        for message in ["Claude AI usage limit reached|rate limit", "Proceed?"] {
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
    fn a_session_goes_with_its_agents_process() {
        let now = Instant::now();
        let mut m = Model::new();
        let hook = |name: &str, session: &str, pid: u32| {
            json!({ "hook_event_name": name, "session_id": session, "nimbus_agent_pid": pid })
        };
        m.on_hook(&hook("PreToolUse", "a", 10), now);
        m.on_hook(&hook("Stop", "a", 10), now);
        m.on_hook(&hook("PreToolUse", "b", 20), now);
        assert_eq!(m.agent_pids(), vec![10, 20]);
        m.agent_gone(20, now);
        assert_eq!(m.agent_pids(), vec![10]);
        assert_eq!(m.orb(), Orb::Finished);
        m.agent_gone(10, now);
        assert_eq!(m.orb(), Orb::Idle);
        assert!(m.agent_pids().is_empty());
        // A process nobody runs in changes nothing.
        m.agent_gone(99, now);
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
        event(&mut m, "SessionStart", "a", now);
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
    fn with_nothing_to_show_the_pointer_opens_the_calm_island() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_entered();
        assert_eq!(m.view(), View::Open);
        m.mouse_left(now);
        assert_eq!(m.view(), View::Compact);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        m.mouse_entered();
        assert_eq!(m.view(), View::Open, "a hidden island comes back open");
    }

    #[test]
    fn an_open_island_left_with_nothing_to_show_stays_open_under_the_pointer() {
        let now = Instant::now();
        let mut m = Model::new();
        m.open_note();
        m.mouse_entered();
        m.close_note(now);
        assert_eq!(m.view(), View::Open, "the note closed: the calm island");
        assert_eq!(m.next_deadline(), None, "no hiding under the pointer");
        m.set_dnd(Dnd::Endless, now);
        m.mouse_entered();
        m.set_dnd(Dnd::Off, now);
        assert_eq!(m.view(), View::Open, "do not disturb went off");
        event(&mut m, "SessionStart", "a", now);
        event(&mut m, "SessionEnd", "a", now);
        assert_eq!(m.view(), View::Open, "the last session ended");
        // Away from the pointer it folds as before.
        m.mouse_left(now);
        m.set_dnd(Dnd::Endless, now);
        m.set_dnd(Dnd::Off, now);
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn the_pointer_over_a_hidden_island_opens_it() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "SessionStart", "a", now);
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
        event(&mut m, "SessionStart", "a", now);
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
    fn started_again_a_hidden_island_comes_back_folded_for_a_minute() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_dnd(Dnd::Endless, now);
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        let later = now + HIDE_AFTER * 2;
        m.started_again(later);
        assert_eq!(m.view(), View::Compact, "also under do not disturb");
        m.tick(later + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
    }

    #[test]
    fn started_again_a_folded_island_starts_its_minute_anew_and_an_open_one_stays() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "SessionStart", "a", now);
        m.mouse_left(now);
        let later = now + HIDE_AFTER / 2;
        m.started_again(later);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Compact);
        m.tick(later + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        m.mouse_entered();
        m.started_again(later);
        assert_eq!(m.view(), View::Open);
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

    fn request(m: &mut Model, id: &str, tool: &str, input: Value, now: Instant) -> Vec<Reply> {
        m.on_hook(
            &json!({ "hook_event_name": "PermissionRequest", "session_id": "a", "request_id": id,
                     "cwd": "C:\\Users\\me\\nimbus", "tool_name": tool, "tool_input": input }),
            now,
        )
    }

    fn bash(m: &mut Model, id: &str, now: Instant) -> Vec<Reply> {
        request(m, id, "Bash", json!({ "command": "cargo test" }), now)
    }

    fn questions(m: &mut Model, id: &str, list: Value, now: Instant) -> Vec<Reply> {
        request(m, id, "AskUserQuestion", json!({ "questions": list }), now)
    }

    fn one_question(multi: bool) -> Value {
        json!([{ "question": "Which one?", "multiSelect": multi,
                 "options": [{ "label": "A" }, { "label": "B" }, { "label": "C" }] }])
    }

    #[test]
    fn a_permission_request_opens_its_card_and_acknowledges_it() {
        let now = Instant::now();
        let mut m = Model::new();
        assert_eq!(bash(&mut m, "r1", now), vec![Reply::Ack("r1".into())]);
        assert_eq!(m.view(), View::Open);
        assert_eq!(m.orb(), Orb::Waiting);
        let card = m.card().unwrap();
        assert_eq!((card.agent, card.project.as_str()), ("Claude Code", "nimbus"));
        assert!(matches!(&card.ask, Ask::Approval(t) if t == "Bash · cargo test"));
    }

    #[test]
    fn what_allow_authorises_is_the_most_specific_field() {
        let now = Instant::now();
        let mut m = Model::new();
        request(&mut m, "r1", "Write", json!({ "file_path": " C:\\x\\.env ", "prompt": "p" }), now);
        assert!(matches!(&m.card().unwrap().ask, Ask::Approval(t) if t == "Write · C:\\x\\.env"));
        let mut m = Model::new();
        request(&mut m, "r1", "Odd", json!({}), now);
        assert!(matches!(&m.card().unwrap().ask, Ask::Approval(t) if t == "Odd"));
    }

    #[test]
    fn an_agent_the_relay_does_not_wait_on_goes_back_to_its_terminal() {
        let now = Instant::now();
        let mut m = Model::new();
        let payload = json!({ "hook_event_name": "PermissionRequest", "session_id": "a",
                              "request_id": "r1", "nimbus_agent": "antigravity", "tool_name": "Bash" });
        assert_eq!(m.on_hook(&payload, now), vec![Reply::Decline("r1".into())]);
        assert!(m.card().is_none());
    }

    #[test]
    fn codex_gets_a_card_too() {
        let now = Instant::now();
        let mut m = Model::new();
        let payload = json!({ "hook_event_name": "PermissionRequest", "session_id": "a",
                              "request_id": "r1", "nimbus_agent": "codex", "tool_name": "Bash" });
        assert_eq!(m.on_hook(&payload, now), vec![Reply::Ack("r1".into())]);
        assert_eq!(m.card().unwrap().agent, "Codex");
    }

    #[test]
    fn a_second_request_never_replaces_the_card() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        assert_eq!(bash(&mut m, "r2", now), vec![Reply::Decline("r2".into())]);
        assert_eq!(m.card().unwrap().request_id, "r1");
    }

    #[test]
    fn clicks_in_the_first_moment_are_dropped() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        assert!(m.decide(true, now + CLICK_GUARD - Duration::from_millis(1)).is_empty());
        assert!(m.card().is_some());
        assert_eq!(m.decide(true, now + CLICK_GUARD), vec![Reply::Decide("r1".into(), "allow")]);
    }

    #[test]
    fn an_answered_card_goes_and_its_session_works_on() {
        let now = Instant::now();
        let later = now + CLICK_GUARD;
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        assert_eq!(m.decide(false, later), vec![Reply::Decide("r1".into(), "deny")]);
        assert!(m.card().is_none());
        assert_eq!(m.orb(), Orb::Working);
        assert_eq!(m.view(), View::Compact);
        assert_eq!(m.next_deadline(), Some(later + HIDE_AFTER));
    }

    #[test]
    fn an_answered_card_under_the_pointer_stays_open() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        m.mouse_entered();
        m.decide(true, now + CLICK_GUARD);
        assert_eq!(m.view(), View::Open);
    }

    #[test]
    fn a_waiting_card_keeps_the_island_open_when_the_pointer_leaves() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        m.mouse_entered();
        m.mouse_left(now);
        assert_eq!(m.view(), View::Open);
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn a_card_folded_with_later_stays_on_screen_when_the_music_pauses() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_song(Some(Song { title: "Kids".into(), artist: "MGMT".into(), playing: true, timeline: None }), now);
        bash(&mut m, "r1", now);
        m.later();
        m.set_song(Some(Song { title: "Kids".into(), artist: "MGMT".into(), playing: false, timeline: None }), now);
        m.tick(now + HIDE_AFTER * 2);
        assert_eq!(m.view(), View::Compact, "the request still waits");
    }

    #[test]
    fn later_folds_the_card_and_keeps_the_island_on_screen() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        m.later();
        assert_eq!(m.view(), View::Compact);
        m.tick(now + HIDE_AFTER * 10);
        assert_eq!(m.view(), View::Compact);
        assert_eq!(m.orb(), Orb::Waiting);
        // Over it the card is back; leaving folds it again.
        m.mouse_entered();
        assert_eq!(m.view(), View::Open);
        m.mouse_left(now);
        assert_eq!(m.view(), View::Compact);
        assert_eq!(m.decide(true, now + CLICK_GUARD), vec![Reply::Decide("r1".into(), "allow")]);
    }

    #[test]
    fn in_the_terminal_hands_the_request_back() {
        let now = Instant::now();
        let mut m = Model::new();
        questions(&mut m, "r1", one_question(false), now);
        assert_eq!(m.to_terminal(now), vec![Reply::Decline("r1".into())]);
        assert!(m.card().is_none());
    }

    #[test]
    fn the_end_of_the_turn_takes_the_card_down_and_releases_the_relay() {
        let now = Instant::now();
        for name in TURN_OVER {
            let mut m = Model::new();
            bash(&mut m, "r1", now);
            let replies = m.on_hook(&json!({ "hook_event_name": name, "session_id": "a" }), now);
            assert_eq!(replies, vec![Reply::Decline("r1".into())], "{name}");
            assert!(m.card().is_none(), "{name}");
        }
    }

    #[test]
    fn another_sessions_turn_leaves_the_card() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        assert!(m.on_hook(&json!({ "hook_event_name": "Stop", "session_id": "b" }), now).is_empty());
        assert!(m.card().is_some());
    }

    #[test]
    fn a_request_the_relay_gave_up_on_takes_its_card_down() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        m.approval_gone("other", now);
        assert!(m.card().is_some());
        m.approval_gone("r1", now);
        assert!(m.card().is_none());
    }

    #[test]
    fn a_question_answered_in_the_terminal_takes_its_card_down() {
        let now = Instant::now();
        let mut m = Model::new();
        questions(&mut m, "r1", one_question(false), now);
        let done = json!({ "hook_event_name": "PostToolUse", "session_id": "a", "tool_name": "AskUserQuestion" });
        m.on_hook(&done, now);
        assert!(m.card().is_none());
    }

    #[test]
    fn one_click_answers_a_pick_one_question() {
        let now = Instant::now();
        let mut m = Model::new();
        questions(&mut m, "r1", one_question(false), now);
        let replies = m.pick(1, now + CLICK_GUARD);
        let answers = HashMap::from([("Which one?".to_string(), json!("B"))]);
        assert_eq!(replies, vec![Reply::Answer("r1".into(), answers)]);
    }

    #[test]
    fn several_questions_are_asked_one_after_another() {
        let now = Instant::now();
        let mut m = Model::new();
        let list = json!([
            { "question": "First?", "options": [{ "label": "A" }, { "label": "B" }] },
            { "question": "Second?", "options": [{ "label": "C" }, { "label": "D" }] },
        ]);
        questions(&mut m, "r1", list, now);
        let t1 = now + CLICK_GUARD;
        assert!(m.pick(0, t1).is_empty());
        assert!(matches!(&m.card().unwrap().ask, Ask::Questions { index: 1, .. }));
        // The next question has its own first moment.
        assert!(m.pick(1, t1).is_empty());
        let replies = m.pick(1, t1 + CLICK_GUARD);
        let answers = HashMap::from([("First?".to_string(), json!("A")), ("Second?".to_string(), json!("D"))]);
        assert_eq!(replies, vec![Reply::Answer("r1".into(), answers)]);
    }

    #[test]
    fn a_pick_several_question_ticks_and_sends_on_done() {
        let now = Instant::now();
        let t = now + CLICK_GUARD;
        let mut m = Model::new();
        questions(&mut m, "r1", one_question(true), now);
        assert!(m.done(t).is_empty(), "nothing ticked yet");
        m.pick(0, t);
        m.pick(2, t);
        m.pick(0, t);
        m.pick(1, t);
        let answers = HashMap::from([("Which one?".to_string(), json!(["B", "C"]))]);
        assert_eq!(m.done(t), vec![Reply::Answer("r1".into(), answers)]);
    }

    #[test]
    fn a_question_the_island_cannot_show_whole_is_a_permission_card() {
        let now = Instant::now();
        for list in [
            json!([{ "question": "Cut short…", "options": [{ "label": "A" }, { "label": "B" }] }]),
            json!([{ "question": "Only one?", "options": [{ "label": "A" }] }]),
            json!([]),
        ] {
            let mut m = Model::new();
            questions(&mut m, "r1", list, now);
            assert!(matches!(&m.card().unwrap().ask, Ask::Approval(_)));
        }
    }

    #[test]
    fn only_claude_code_asks_questions_on_the_island() {
        let now = Instant::now();
        let mut m = Model::new();
        let payload = json!({ "hook_event_name": "PermissionRequest", "session_id": "a", "request_id": "r1",
                              "nimbus_agent": "codex", "tool_name": "AskUserQuestion",
                              "tool_input": { "questions": one_question(false) } });
        m.on_hook(&payload, now);
        assert!(matches!(&m.card().unwrap().ask, Ask::Approval(_)));
    }

    #[test]
    fn a_card_over_a_hidden_island_opens_it() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        bash(&mut m, "r1", now + HIDE_AFTER);
        assert_eq!(m.view(), View::Open);
    }

    fn tool(m: &mut Model, session: &str, name: &str, tool: &str, input: Value, now: Instant) {
        m.on_hook(&json!({ "hook_event_name": name, "session_id": session, "tool_name": tool, "tool_input": input }), now);
    }

    #[test]
    fn an_idle_island_shows_the_clock() {
        let now = Instant::now();
        let mut m = Model::new();
        assert_eq!(m.line(), None);
        event(&mut m, "SessionStart", "a", now);
        assert_eq!(m.line(), None);
    }

    #[test]
    fn a_prompt_shows_on_one_line_until_the_first_tool() {
        let now = Instant::now();
        let mut m = Model::new();
        m.on_hook(&json!({ "hook_event_name": "UserPromptSubmit", "session_id": "a", "prompt": "Run\n  the   tests" }), now);
        assert_eq!(m.line(), Some((Orb::Working, "Run the tests".into())));
    }

    #[test]
    fn a_tool_shows_with_its_target() {
        let now = Instant::now();
        let cases = [
            ("Bash", json!({ "command": "cargo test --workspace" }), "Bash · cargo test --workspace"),
            ("Edit", json!({ "file_path": "C:\\nimbus\\app\\src\\state.rs" }), "Edit · state.rs"),
            ("Glob", json!({ "pattern": "*.rs", "path": "C:\\nimbus\\app\\" }), "Glob · app"),
            ("WebSearch", json!({ "query": "slint elide" }), "WebSearch · slint elide"),
            ("TodoWrite", json!({}), "TodoWrite"),
        ];
        for (name, input, line) in cases {
            let mut m = Model::new();
            tool(&mut m, "a", "PreToolUse", name, input, now);
            assert_eq!(m.line(), Some((Orb::Working, line.into())), "{name}");
        }
    }

    #[test]
    fn finished_counts_the_files_the_turn_wrote() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "UserPromptSubmit", "a", now);
        for path in ["C:\\x\\a.rs", "C:\\x\\b.rs", "C:\\x\\a.rs"] {
            tool(&mut m, "a", "PostToolUse", "Edit", json!({ "file_path": path }), now);
        }
        tool(&mut m, "a", "PostToolUse", "Read", json!({ "file_path": "C:\\x\\c.rs" }), now);
        event(&mut m, "Stop", "a", now);
        assert_eq!(m.line(), Some((Orb::Finished, "Fertig · 2 Dateien".into())));
        // The next turn counts afresh.
        event(&mut m, "UserPromptSubmit", "a", now);
        tool(&mut m, "a", "PostToolUse", "Write", json!({ "file_path": "C:\\x\\d.rs" }), now);
        event(&mut m, "Stop", "a", now);
        assert_eq!(m.line(), Some((Orb::Finished, "Fertig · 1 Datei".into())));
        event(&mut m, "UserPromptSubmit", "a", now);
        event(&mut m, "Stop", "a", now);
        assert_eq!(m.line(), Some((Orb::Finished, "Fertig".into())));
    }

    #[test]
    fn finished_gives_way_to_the_clock_with_the_orb() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        event(&mut m, "Stop", "a", now);
        m.tick(now + FINISHED_FOR);
        assert_eq!(m.line(), None);
    }

    #[test]
    fn a_failed_turn_says_so() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        event(&mut m, "StopFailure", "a", now);
        assert_eq!(m.line(), Some((Orb::Error, "Fehlgeschlagen".into())));
    }

    #[test]
    fn a_waiting_notification_shows_what_it_asks() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "PreToolUse", "a", now);
        notification(&mut m, "Proceed with the migration?", now);
        assert_eq!(m.line(), Some((Orb::Waiting, "Proceed with the migration?".into())));
    }

    #[test]
    fn a_permission_card_asks_for_its_command() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        assert_eq!(m.line(), Some((Orb::Waiting, "cargo test ausführen?".into())));
        let mut m = Model::new();
        request(&mut m, "r1", "Write", json!({ "file_path": "C:\\x\\.env" }), now);
        assert_eq!(m.line(), Some((Orb::Waiting, "Write · .env?".into())));
    }

    #[test]
    fn a_question_card_shows_the_question_on_screen() {
        let now = Instant::now();
        let mut m = Model::new();
        let list = json!([
            { "question": "First?", "options": [{ "label": "A" }, { "label": "B" }] },
            { "question": "Second?", "options": [{ "label": "C" }, { "label": "D" }] },
        ]);
        questions(&mut m, "r1", list, now);
        assert_eq!(m.line(), Some((Orb::Waiting, "First?".into())));
        m.pick(0, now + CLICK_GUARD);
        assert_eq!(m.line(), Some((Orb::Waiting, "Second?".into())));
    }

    #[test]
    fn the_line_follows_the_orb_and_the_newer_session() {
        let now = Instant::now();
        let mut m = Model::new();
        tool(&mut m, "a", "PreToolUse", "Bash", json!({ "command": "one" }), now);
        tool(&mut m, "b", "PreToolUse", "Bash", json!({ "command": "two" }), now);
        assert_eq!(m.line(), Some((Orb::Working, "Bash · two".into())));
        tool(&mut m, "a", "PreToolUse", "Bash", json!({ "command": "three" }), now);
        assert_eq!(m.line(), Some((Orb::Working, "Bash · three".into())));
        // A finished session is less urgent than a working one.
        event(&mut m, "Stop", "a", now);
        assert_eq!(m.line(), Some((Orb::Working, "Bash · two".into())));
    }

    fn at(m: &mut Model, session: &str, agent: &str, name: &str, extra: Value, now: Instant) {
        let mut payload = json!({ "hook_event_name": name, "session_id": session, "nimbus_agent": agent,
                                  "cwd": format!("C:\\code\\{session}") });
        for (k, v) in extra.as_object().unwrap() {
            payload[k] = v.clone();
        }
        m.on_hook(&payload, now);
    }

    #[test]
    fn without_a_session_there_is_no_overview() {
        assert_eq!(Model::new().overview(), None);
    }

    #[test]
    fn a_working_session_shows_its_step_and_the_two_before() {
        let now = Instant::now();
        let mut m = Model::new();
        at(&mut m, "nimbus", "", "UserPromptSubmit", json!({ "prompt": "Fix the tests" }), now);
        for f in ["a.rs", "b.rs", "c.rs"] {
            at(&mut m, "nimbus", "", "PreToolUse", json!({ "tool_name": "Read", "tool_input": { "file_path": f } }), now);
        }
        let o = m.overview().unwrap();
        assert_eq!((o.agent, o.project.as_str(), o.orb), ("Claude Code", "nimbus", Orb::Working));
        assert_eq!(o.heading, "Read · c.rs");
        assert_eq!(o.older, vec!["Read · b.rs".to_string(), "Read · a.rs".to_string()]);
        assert_eq!(o.last, "");
    }

    #[test]
    fn a_new_prompt_starts_the_steps_afresh() {
        let now = Instant::now();
        let mut m = Model::new();
        at(&mut m, "nimbus", "", "PreToolUse", json!({ "tool_name": "Read", "tool_input": { "file_path": "a.rs" } }), now);
        at(&mut m, "nimbus", "", "UserPromptSubmit", json!({ "prompt": "Next" }), now);
        let o = m.overview().unwrap();
        assert_eq!(o.heading, "Next");
        assert!(o.older.is_empty());
    }

    #[test]
    fn after_the_turn_claudes_answer_stays_until_the_next_prompt() {
        let now = Instant::now();
        let mut m = Model::new();
        at(&mut m, "nimbus", "", "UserPromptSubmit", json!({ "prompt": "Go" }), now);
        at(&mut m, "nimbus", "", "PostToolUse", json!({ "tool_name": "Write", "tool_input": { "file_path": "C:\\x\\a.rs" } }), now);
        at(&mut m, "nimbus", "", "Stop", json!({ "last_assistant_message": "All done.\n\nThe tests pass." }), now);
        let o = m.overview().unwrap();
        assert_eq!((o.orb, o.heading.as_str(), o.last.as_str()), (Orb::Finished, "Fertig · 1 Datei", "All done. The tests pass."));
        assert!(o.older.is_empty());
        m.tick(now + FINISHED_FOR);
        let o = m.overview().unwrap();
        assert_eq!((o.orb, o.heading.as_str(), o.last.as_str()), (Orb::Idle, "Fertig · 1 Datei", "All done. The tests pass."));
        at(&mut m, "nimbus", "", "UserPromptSubmit", json!({ "prompt": "More" }), now);
        assert_eq!(m.overview().unwrap().last, "");
    }

    #[test]
    fn a_session_with_no_turn_yet_is_calm() {
        let now = Instant::now();
        let mut m = Model::new();
        at(&mut m, "nimbus", "", "SessionStart", json!({}), now);
        assert_eq!(m.overview().unwrap().heading, "Alles ruhig");
    }

    #[test]
    fn a_waiting_session_shows_what_it_asks() {
        let now = Instant::now();
        let mut m = Model::new();
        at(&mut m, "nimbus", "", "PreToolUse", json!({ "tool_name": "Bash", "tool_input": { "command": "x" } }), now);
        at(&mut m, "nimbus", "", "Notification", json!({ "message": "Proceed?" }), now);
        let o = m.overview().unwrap();
        assert_eq!((o.orb, o.heading.as_str()), (Orb::Waiting, "Proceed?"));
        assert_eq!(o.older, Vec::<String>::new());
    }

    #[test]
    fn the_other_sessions_follow_most_urgent_first() {
        let now = Instant::now();
        let mut m = Model::new();
        at(&mut m, "calm", "", "SessionStart", json!({}), now);
        at(&mut m, "my-project", "codex", "PreToolUse", json!({ "tool_name": "Bash" }), now);
        at(&mut m, "my-project", "codex", "Stop", json!({}), now);
        at(&mut m, "nimbus", "", "PreToolUse", json!({ "tool_name": "Bash" }), now);
        let o = m.overview().unwrap();
        assert_eq!(o.project, "nimbus");
        assert_eq!(o.others, vec![
            (Orb::Finished, "Codex · my-project · fertig".to_string()),
            (Orb::Idle, "Claude Code · calm · ruhig".to_string()),
        ]);
    }

    fn song(playing: bool) -> Option<Song> {
        Some(Song { title: "Kids".into(), artist: "MGMT".into(), playing, timeline: None })
    }

    #[test]
    fn a_playing_song_stands_where_the_clock_is() {
        let mut m = Model::new();
        assert_eq!(m.folded(Instant::now()), Folded::Clock);
        m.set_song(song(true), Instant::now());
        assert_eq!(m.folded(Instant::now()), Folded::Song("Kids · MGMT".into()));
    }

    #[test]
    fn a_paused_song_leaves_the_clock() {
        let mut m = Model::new();
        m.set_song(song(false), Instant::now());
        assert_eq!(m.folded(Instant::now()), Folded::Clock);
        assert!(m.song().is_some(), "the open island's bar still has it");
    }

    #[test]
    fn the_session_comes_before_the_song() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_song(song(true), now);
        tool(&mut m, "a", "PreToolUse", "Edit", json!({ "file_path": "C:\\x\\state.rs" }), now);
        assert_eq!(m.folded(Instant::now()), Folded::Session(Orb::Working, "Edit · state.rs".into()));
        event(&mut m, "Interrupt", "a", now);
        assert_eq!(m.folded(Instant::now()), Folded::Song("Kids · MGMT".into()));
    }

    #[test]
    fn music_keeps_the_folded_island_on_screen() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_song(song(true), now);
        m.mouse_entered();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Compact, "it plays: Nimbus stays");
        let t = now + HIDE_AFTER * 2;
        m.set_song(song(false), t);
        m.tick(t + HIDE_AFTER - Duration::from_secs(1));
        assert_eq!(m.view(), View::Compact, "paused: its minute runs");
        m.tick(t + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
    }

    #[test]
    fn music_starting_brings_a_hidden_island_back() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_entered();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        m.set_song(song(false), now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden, "loaded, not playing");
        m.set_song(song(true), now + HIDE_AFTER);
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn an_appointment_brings_the_island_back_keeps_it_and_names_itself() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_entered();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        let t = now + HIDE_AFTER;
        m.set_song(song(true), t);
        m.set_appointment(Some("Daily · in 10 min".into()), t);
        assert_eq!(m.view(), View::Compact);
        assert_eq!(m.folded(t), Folded::Appointment("Daily · in 10 min".into()), "before the song");
        m.tick(t + HIDE_AFTER * 3);
        assert_eq!(m.view(), View::Compact, "kept while it comes up");
        m.set_song(None, t + HIDE_AFTER * 3);
        m.set_appointment(None, t + HIDE_AFTER * 3);
        m.tick(t + HIDE_AFTER * 4);
        assert_eq!(m.view(), View::Hidden, "its minute ran once it went");
    }

    #[test]
    fn under_do_not_disturb_music_neither_keeps_nor_brings_back_the_island() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_song(song(true), now);
        m.set_dnd(Dnd::Endless, now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        m.set_song(song(false), now + HIDE_AFTER);
        m.set_song(song(true), now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
    }

    #[test]
    fn music_neither_keeps_nor_brings_the_island_over_a_full_screen_app() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_song(song(true), now);
        m.set_full_screen(true, now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden, "its minute ran over the game");
        m.set_song(song(false), now + HIDE_AFTER);
        m.set_song(song(true), now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden, "music starting does not bring it over the game");
        m.set_full_screen(false, now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden, "the game ending does not bring it either");
    }

    #[test]
    fn the_island_widens_while_music_plays() {
        let now = Instant::now();
        let mut m = Model::new();
        assert!(!m.music_wide());
        m.set_song(song(true), now);
        assert!(m.music_wide());
        m.set_song(song(false), now);
        assert!(!m.music_wide(), "paused");
    }

    #[test]
    fn a_song_without_an_artist_shows_its_title_alone() {
        let mut m = Model::new();
        m.set_song(Some(Song { title: "Advertisement".into(), artist: String::new(), playing: true, timeline: None }), Instant::now());
        assert_eq!(m.folded(Instant::now()), Folded::Song("Advertisement".into()));
        m.set_song(None, Instant::now());
        assert_eq!(m.folded(Instant::now()), Folded::Clock);
        assert!(m.song().is_none());
    }

    #[test]
    fn do_not_disturb_counts_its_minutes_down_and_ends() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_dnd(Dnd::Until(now + Duration::from_secs(15 * 60)), now);
        assert_eq!(m.folded(now), Folded::Dnd(Some(15)));
        // One wake-up per minute, when the count drops.
        let first = m.next_deadline().unwrap();
        assert_eq!(first, now + Duration::from_secs(60));
        m.tick(first);
        assert_eq!(m.folded(first), Folded::Dnd(Some(14)));
        assert_eq!(m.next_deadline(), Some(first + Duration::from_secs(60)));
        let end = now + Duration::from_secs(15 * 60);
        m.tick(end);
        assert_eq!(m.dnd(), Dnd::Off);
        assert_eq!(m.folded(end), Folded::Clock);
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn a_count_rounds_up_to_the_minute() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_dnd(Dnd::Until(now + Duration::from_secs(23 * 60 + 30)), now);
        assert_eq!(m.folded(now), Folded::Dnd(Some(24)));
        assert_eq!(m.next_deadline(), Some(now + Duration::from_secs(30)));
    }

    #[test]
    fn do_not_disturb_stands_before_the_session_and_the_song() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_song(song(true), now);
        event(&mut m, "PreToolUse", "a", now);
        m.set_dnd(Dnd::Endless, now);
        assert_eq!(m.folded(now), Folded::Dnd(None));
        assert_eq!(m.orb(), Orb::Working, "the orb still follows the session");
        m.set_dnd(Dnd::Off, now);
        assert!(matches!(m.folded(now), Folded::Session(Orb::Working, _)));
    }

    #[test]
    fn do_not_disturb_sends_permission_requests_to_the_terminal() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_dnd(Dnd::Endless, now);
        assert_eq!(bash(&mut m, "r1", now), vec![Reply::Decline("r1".into())]);
        assert!(m.card().is_none());
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn turning_it_on_hands_the_waiting_card_back_and_folds() {
        let now = Instant::now();
        let mut m = Model::new();
        bash(&mut m, "r1", now);
        m.mouse_entered();
        assert_eq!(m.set_dnd(Dnd::Endless, now), vec![Reply::Decline("r1".into())]);
        assert!(m.card().is_none());
        assert_eq!(m.orb(), Orb::Working);
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn do_not_disturb_brings_no_hidden_island_back() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        m.set_dnd(Dnd::Endless, now + HIDE_AFTER);
        event(&mut m, "PreToolUse", "a", now + HIDE_AFTER);
        event(&mut m, "Stop", "a", now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
    }

    #[test]
    fn the_shortcut_turns_it_on_without_an_end_and_off_again() {
        let now = Instant::now();
        let mut m = Model::new();
        m.toggle_dnd(now);
        assert_eq!(m.dnd(), Dnd::Endless);
        m.toggle_dnd(now);
        assert_eq!(m.dnd(), Dnd::Off);
        m.set_dnd(Dnd::Until(now + Duration::from_secs(60)), now);
        m.toggle_dnd(now);
        assert_eq!(m.dnd(), Dnd::Off);
    }

    #[test]
    fn the_note_opens_the_island_and_holds_it_open() {
        let now = Instant::now();
        let mut m = Model::new();
        m.open_note();
        assert_eq!(m.view(), View::Open);
        m.mouse_entered();
        m.mouse_left(now);
        assert_eq!(m.view(), View::Open);
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn closing_the_note_folds_the_island_unless_the_pointer_is_on_it() {
        let now = Instant::now();
        let mut m = Model::new();
        event(&mut m, "SessionStart", "a", now);
        m.open_note();
        m.close_note(now);
        assert!(!m.note_open());
        assert_eq!(m.view(), View::Compact);
        assert_eq!(m.next_deadline(), Some(now + HIDE_AFTER));
        m.mouse_entered();
        m.open_note();
        m.close_note(now);
        assert_eq!(m.view(), View::Open);
    }

    #[test]
    fn a_card_waits_behind_the_open_note_and_comes_up_after() {
        let now = Instant::now();
        let mut m = Model::new();
        m.open_note();
        assert_eq!(bash(&mut m, "r1", now), vec![Reply::Ack("r1".into())], "acknowledged as usual");
        assert!(m.note_open());
        m.close_note(now);
        assert!(m.card().is_some());
        assert_eq!(m.view(), View::Open);
    }

    #[test]
    fn a_card_that_ends_behind_the_note_leaves_the_note_open() {
        let now = Instant::now();
        let mut m = Model::new();
        m.open_note();
        bash(&mut m, "r1", now);
        m.on_hook(&json!({ "hook_event_name": "Stop", "session_id": "a" }), now);
        assert!(m.card().is_none());
        assert!(m.note_open());
        assert_eq!(m.view(), View::Open);
    }

    #[test]
    fn do_not_disturb_closes_the_note() {
        let now = Instant::now();
        let mut m = Model::new();
        m.open_note();
        m.set_dnd(Dnd::Endless, now);
        assert!(!m.note_open());
        assert_eq!(m.view(), View::Compact);
    }

    fn notice(app_id: &str, title: &str) -> Notice {
        Notice { app_id: app_id.into(), app: "Mail".into(), title: title.into(), body: String::new(), action: None }
    }

    /// Notifications on, from the app "mail".
    fn listening() -> Model {
        let mut m = Model::new();
        m.set_notice_filter(true, ["mail".to_string()]);
        m
    }

    fn shown(m: &Model) -> Option<(&str, u32)> {
        m.notice().map(|n| (n.notice.title.as_str(), n.more))
    }

    #[test]
    fn a_notification_without_a_card_makes_nimbus_glance() {
        let now = Instant::now();
        let mut m = listening();
        m.on_notice(notice("chat", "Hallo"), now);
        assert_eq!(m.glances(), 1);
        m.on_notice(notice("mail", "Eins"), now);
        assert_eq!(m.glances(), 1, "its card shows instead");
        m.set_dnd(Dnd::Endless, now);
        m.on_notice(notice("chat", "Still"), now);
        assert_eq!(m.glances(), 1, "do not disturb");
        m.set_dnd(Dnd::Off, now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        m.on_notice(notice("chat", "Versteckt"), now + HIDE_AFTER);
        assert_eq!(m.glances(), 1, "nobody would see it");
    }

    #[test]
    fn away_after_five_quiet_minutes() {
        assert!(!is_away(AWAY_AFTER - Duration::from_secs(1), false, false, false));
        assert!(is_away(AWAY_AFTER, false, false, false));
        assert!(!is_away(AWAY_AFTER * 3, true, false, false), "in a call");
        assert!(!is_away(AWAY_AFTER * 3, false, true, false), "a full-screen video");
    }

    #[test]
    fn away_at_once_when_locked() {
        assert!(is_away(Duration::ZERO, false, false, true));
        assert!(is_away(Duration::ZERO, true, true, true), "nobody sees the island behind the lock screen");
    }

    #[test]
    fn back_it_tells_what_was_missed_for_a_few_seconds() {
        let now = Instant::now();
        let mut m = listening();
        m.set_away(true, now);
        assert!(m.away());
        event(&mut m, "UserPromptSubmit", "a", now);
        event(&mut m, "Stop", "a", now);
        event(&mut m, "UserPromptSubmit", "b", now);
        event(&mut m, "StopFailure", "b", now);
        m.on_notice(notice("mail", "Eins"), now);
        m.on_notice(notice("mail", "Zwei"), now);
        m.on_notice(notice("chat", "Nicht eingeschaltet"), now);
        m.on_download(download("bericht.pdf"), now);
        m.set_away(false, now);
        assert!(!m.away());
        // The folded middle holds about 180 px: of several kinds the first two.
        let back = "1 fertig · 1 Fehler";
        assert_eq!(m.folded(now), Folded::Back(back.into()));
        assert!(m.next_deadline().is_some_and(|at| at <= now + BACK_FOR), "a wake-up for its end");
        m.tick(now + BACK_FOR);
        assert_ne!(m.folded(now + BACK_FOR), Folded::Back(back.into()));
    }

    #[test]
    fn back_after_nothing_happened_it_only_wakes() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_entered();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        m.set_away(true, now + HIDE_AFTER);
        m.set_away(false, now + HIDE_AFTER);
        assert_eq!(m.folded(now + HIDE_AFTER), Folded::Clock);
        assert_eq!(m.view(), View::Hidden, "nothing to tell: it stays hidden");
    }

    #[test]
    fn what_was_missed_stands_after_the_power_line_and_before_the_session() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_away(true, now);
        event(&mut m, "UserPromptSubmit", "a", now);
        event(&mut m, "Stop", "a", now);
        event(&mut m, "UserPromptSubmit", "a", now);
        m.set_away(false, now);
        assert_eq!(m.folded(now), Folded::Back("Verpasst · 1 fertig".into()), "before the working line");
        m.on_power(Power::Charging(78), now);
        assert_eq!(m.folded(now), Folded::Power(Power::Charging(78)));
    }

    #[test]
    fn a_notification_opens_the_island_and_folds_after_its_time() {
        let now = Instant::now();
        let mut m = listening();
        m.on_notice(notice("mail", "Anna"), now);
        assert_eq!(m.view(), View::Open);
        assert_eq!(shown(&m), Some(("Anna", 0)));
        assert_eq!(m.next_deadline(), Some(now + NOTICE_FOR));
        assert_eq!(m.notice_left(now + NOTICE_FOR / 2), 0.5);
        m.tick(now + NOTICE_FOR - Duration::from_millis(1));
        assert_eq!(m.view(), View::Open);
        m.tick(now + NOTICE_FOR);
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);
        assert_eq!(m.next_deadline(), Some(now + NOTICE_FOR + HIDE_AFTER));
    }

    #[test]
    fn a_notification_over_a_hidden_island_opens_it() {
        let now = Instant::now();
        let mut m = listening();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        m.on_notice(notice("mail", "Anna"), now + HIDE_AFTER);
        assert_eq!(m.view(), View::Open);
    }

    #[test]
    fn only_apps_switched_on_and_only_with_the_switch_on() {
        let now = Instant::now();
        let mut m = listening();
        m.on_notice(notice("chat", "Ben"), now);
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);
        m.set_notice_filter(false, ["mail".to_string()]);
        m.on_notice(notice("mail", "Anna"), now);
        assert!(m.notice().is_none());
    }

    #[test]
    fn a_newer_one_takes_the_place_counts_the_ones_before_and_restarts_the_time() {
        let now = Instant::now();
        let later = now + Duration::from_secs(2);
        let mut m = listening();
        m.on_notice(notice("mail", "Anna"), now);
        m.on_notice(notice("mail", "Ben"), now + Duration::from_secs(1));
        m.on_notice(notice("mail", "Cleo"), later);
        assert_eq!(shown(&m), Some(("Cleo", 2)));
        assert_eq!(m.next_deadline(), Some(later + NOTICE_FOR));
        // Once the card has folded, the next one counts afresh.
        m.tick(later + NOTICE_FOR);
        m.on_notice(notice("mail", "Dana"), later + NOTICE_FOR);
        assert_eq!(shown(&m), Some(("Dana", 0)));
    }

    #[test]
    fn the_pointer_holds_the_card_and_leaving_gives_it_its_whole_time_again() {
        let now = Instant::now();
        let mut m = listening();
        m.on_notice(notice("mail", "Anna"), now);
        m.mouse_entered();
        assert_eq!(m.next_deadline(), None);
        assert_eq!(m.notice_left(now + NOTICE_FOR * 5), 1.0);
        m.tick(now + NOTICE_FOR * 5);
        assert!(m.notice().is_some());
        let left = now + NOTICE_FOR * 5;
        m.mouse_left(left);
        assert_eq!(m.view(), View::Open, "it does not fold at once");
        assert_eq!(m.next_deadline(), Some(left + NOTICE_FOR));
        m.tick(left + NOTICE_FOR);
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn under_the_pointer_a_new_card_waits_for_it_to_leave() {
        let now = Instant::now();
        let mut m = listening();
        m.mouse_entered();
        m.on_notice(notice("mail", "Anna"), now);
        assert_eq!(m.next_deadline(), None);
        m.mouse_left(now);
        assert_eq!(m.next_deadline(), Some(now + NOTICE_FOR));
    }

    #[test]
    fn behind_a_card_the_newest_waits_and_comes_up_when_it_goes() {
        let now = Instant::now();
        let mut m = listening();
        bash(&mut m, "r1", now);
        m.on_notice(notice("mail", "Anna"), now);
        m.on_notice(notice("mail", "Ben"), now + Duration::from_secs(1));
        assert!(m.notice().is_none());
        let answered = now + Duration::from_secs(2);
        m.decide(true, answered);
        assert_eq!(shown(&m), Some(("Ben", 0)));
        assert_eq!(m.view(), View::Open);
        assert_eq!(m.next_deadline(), Some(answered + NOTICE_FOR));
    }

    #[test]
    fn behind_a_card_it_is_dropped_once_older_than_its_time() {
        let now = Instant::now();
        let mut m = listening();
        bash(&mut m, "r1", now);
        m.on_notice(notice("mail", "Anna"), now);
        m.decide(true, now + NOTICE_FOR + Duration::from_millis(1));
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn a_card_folded_with_later_still_holds_it_back() {
        let now = Instant::now();
        let mut m = listening();
        bash(&mut m, "r1", now);
        m.later();
        m.on_notice(notice("mail", "Anna"), now);
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);
        m.approval_gone("r1", now + Duration::from_secs(1));
        assert_eq!(shown(&m), Some(("Anna", 0)));
    }

    #[test]
    fn claudes_card_takes_the_place_of_a_notification() {
        let now = Instant::now();
        let mut m = listening();
        m.on_notice(notice("mail", "Anna"), now);
        bash(&mut m, "r1", now);
        assert!(m.notice().is_none());
        m.decide(true, now + CLICK_GUARD);
        assert!(m.notice().is_none(), "it does not come back");
    }

    #[test]
    fn behind_the_note_it_waits_and_its_time_counts_from_when_the_note_goes() {
        let now = Instant::now();
        let mut m = listening();
        m.open_note();
        m.on_notice(notice("mail", "Anna"), now);
        assert!(m.notice().is_none());
        assert!(m.note_open());
        let closed = now + NOTICE_FOR * 20;
        m.close_note(closed);
        assert_eq!(shown(&m), Some(("Anna", 0)));
        assert_eq!(m.view(), View::Open);
        assert_eq!(m.next_deadline(), Some(closed + NOTICE_FOR));
    }

    #[test]
    fn behind_the_note_and_a_card_its_time_counts_from_the_note_then_the_card_decides() {
        let now = Instant::now();
        let mut m = listening();
        m.open_note();
        bash(&mut m, "r1", now);
        m.on_notice(notice("mail", "Anna"), now);
        let closed = now + NOTICE_FOR * 20;
        m.close_note(closed);
        assert!(m.notice().is_none(), "the card is up now");
        m.decide(true, closed + NOTICE_FOR);
        assert_eq!(shown(&m), Some(("Anna", 0)));
    }

    #[test]
    fn the_settings_hold_the_island_open_and_a_notification_back() {
        let now = Instant::now();
        let mut m = listening();
        m.open_settings();
        assert_eq!(m.view(), View::Open);
        m.mouse_entered();
        m.mouse_left(now);
        assert_eq!(m.view(), View::Open, "the pointer leaving does not fold them");
        m.on_notice(notice("mail", "Anna"), now);
        assert!(m.notice().is_none());
        m.close_note(now);
        assert!(m.settings_open(), "closing the note leaves the settings");
        m.close_settings(now);
        assert!(!m.settings_open());
        assert_eq!(shown(&m), Some(("Anna", 0)));
    }

    #[test]
    fn the_introduction_holds_the_island_open_and_a_notification_back() {
        let now = Instant::now();
        let mut m = listening();
        m.open_intro();
        assert!(m.intro_open());
        assert_eq!(m.view(), View::Open);
        m.mouse_entered();
        m.mouse_left(now);
        assert_eq!(m.view(), View::Open, "the pointer leaving does not end it");
        m.on_notice(notice("mail", "Anna"), now);
        assert!(m.notice().is_none());
        m.close_settings(now);
        assert!(m.intro_open(), "closing the settings leaves the introduction");
        m.close_intro(now);
        assert!(!m.intro_open());
        assert_eq!(shown(&m), Some(("Anna", 0)));
    }

    #[test]
    fn the_introduction_ends_folded_away_from_the_pointer() {
        let now = Instant::now();
        let mut m = Model::new();
        m.open_settings();
        m.open_intro();
        assert!(m.intro_open() && !m.settings_open(), "it takes the settings' place");
        m.close_intro(now);
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn the_note_and_the_settings_take_each_others_place() {
        let now = Instant::now();
        let mut m = Model::new();
        m.open_settings();
        m.open_note();
        assert!(m.note_open() && !m.settings_open());
        m.open_settings();
        assert!(m.settings_open() && !m.note_open());
        m.close_settings(now);
        assert_eq!(m.view(), View::Compact, "closed away from the pointer, the island folds");
    }

    #[test]
    fn the_note_takes_the_place_of_a_notification() {
        let now = Instant::now();
        let mut m = listening();
        m.on_notice(notice("mail", "Anna"), now);
        m.open_note();
        assert!(m.notice().is_none());
        m.close_note(now);
        assert!(m.notice().is_none());
    }

    #[test]
    fn do_not_disturb_drops_notifications() {
        let now = Instant::now();
        let mut m = listening();
        m.set_dnd(Dnd::Endless, now);
        m.on_notice(notice("mail", "Anna"), now);
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn turning_do_not_disturb_on_drops_the_one_on_screen_and_the_one_waiting() {
        let now = Instant::now();
        let mut m = listening();
        m.on_notice(notice("mail", "Anna"), now);
        m.set_dnd(Dnd::Endless, now);
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);

        let mut m = listening();
        bash(&mut m, "r1", now);
        m.on_notice(notice("mail", "Anna"), now);
        m.set_dnd(Dnd::Endless, now);
        m.set_dnd(Dnd::Off, now);
        assert!(m.notice().is_none());
    }

    fn download(name: &str) -> Notice {
        Notice {
            app_id: String::new(),
            app: "Downloads".into(),
            title: name.into(),
            body: "Download fertig".into(),
            action: Some(NoticeAction::Open(format!("C:\\Downloads\\{name}"))),
        }
    }

    #[test]
    fn a_download_stands_eight_seconds_and_hover_gives_it_them_again() {
        let now = Instant::now();
        let mut m = Model::new();
        m.on_download(download("a.zip"), now);
        assert_eq!(m.view(), View::Open);
        assert_eq!(m.next_deadline(), Some(now + DOWNLOAD_FOR));
        assert_eq!(m.notice_left(now + DOWNLOAD_FOR / 2), 0.5);
        m.mouse_entered();
        assert_eq!(m.notice_left(now + DOWNLOAD_FOR * 2), 1.0);
        let left = now + DOWNLOAD_FOR * 2;
        m.mouse_left(left);
        assert_eq!(m.next_deadline(), Some(left + DOWNLOAD_FOR));
        m.tick(left + DOWNLOAD_FOR);
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);
    }

    #[test]
    fn a_download_needs_no_notification_switch_but_keeps_to_do_not_disturb() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_dnd(Dnd::Endless, now);
        m.on_download(download("a.zip"), now);
        assert!(m.notice().is_none());
        m.set_dnd(Dnd::Off, now);
        m.on_download(download("a.zip"), now);
        assert!(m.notice().is_some());
    }

    #[test]
    fn opening_or_dropping_a_download_takes_no_click_in_its_first_moment() {
        let now = Instant::now();
        let mut m = Model::new();
        m.on_download(download("a.zip"), now);
        assert_eq!(m.end_action(true, now + CLICK_GUARD - Duration::from_millis(1)), None);
        assert!(m.notice().is_some());
        assert_eq!(m.end_action(true, now + CLICK_GUARD), Some(NoticeAction::Open("C:\\Downloads\\a.zip".into())));
        assert!(m.notice().is_none());
        assert_eq!(m.view(), View::Compact);
        m.on_download(download("b.zip"), now);
        assert_eq!(m.end_action(false, now + CLICK_GUARD), None, "Verwerfen opens nothing");
        assert!(m.notice().is_none());
        m.set_notice_filter(true, ["mail".to_string()]);
        m.on_notice(notice("mail", "Anna"), now);
        assert_eq!(m.end_action(true, now + CLICK_GUARD), None, "a notification has no buttons");
        assert!(m.notice().is_some());
    }

    #[test]
    fn a_download_waits_behind_the_note_with_its_own_time() {
        let now = Instant::now();
        let mut m = Model::new();
        m.open_note();
        m.on_download(download("a.zip"), now);
        assert!(m.notice().is_none());
        m.close_note(now + NOTICE_FOR * 2);
        assert_eq!(m.notice().map(|n| n.notice.title.as_str()), Some("a.zip"));
        m.open_note();
        m.on_download(download("b.zip"), now);
        m.close_note(now + DOWNLOAD_FOR + Duration::from_millis(1));
        assert_eq!(m.notice().map(|n| n.notice.title.as_str()), Some("b.zip"), "the note's time does not count");
    }

    fn mic(app: &str) -> Capture {
        Capture { mic: vec![app.into()], cam: Vec::new() }
    }

    #[test]
    fn the_microphone_starting_brings_a_hidden_island_back_once() {
        let now = Instant::now();
        let mut m = Model::new();
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        let t = now + HIDE_AFTER;
        m.set_capture(mic("Teams"), t);
        assert_eq!(m.view(), View::Compact);
        assert_eq!(m.capture(), &mic("Teams"));
        m.tick(t + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden, "the minute still runs during the call");
        let both = Capture { mic: vec!["Teams".into(), "Discord".into()], cam: Vec::new() };
        m.set_capture(both, t + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden, "a second app is no start");
        let cam = Capture { mic: vec!["Teams".into()], cam: vec!["Teams".into()] };
        m.set_capture(cam, t + HIDE_AFTER);
        assert_eq!(m.view(), View::Compact, "the camera starting is one");
    }

    #[test]
    fn the_microphone_under_do_not_disturb_leaves_the_island_hidden() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_dnd(Dnd::Endless, now);
        m.tick(now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        m.set_capture(mic("Teams"), now + HIDE_AFTER);
        assert_eq!(m.view(), View::Hidden);
        assert_eq!(m.capture(), &mic("Teams"), "the dot is still kept");
    }

    #[test]
    fn the_power_line_stands_its_seconds_over_the_song_and_the_session() {
        let now = Instant::now();
        let mut m = Model::new();
        m.set_song(Some(Song { title: "Kids".into(), artist: "MGMT".into(), playing: true, timeline: None }), now);
        m.mouse_left(now);
        m.tick(now + HIDE_AFTER);
        let t = now + HIDE_AFTER;
        m.on_power(Power::Charging(78), t);
        assert_eq!(m.view(), View::Compact);
        assert_eq!(m.folded(t), Folded::Power(Power::Charging(78)));
        assert_eq!(m.next_deadline(), Some(t + POWER_FOR));
        m.tick(t + POWER_FOR);
        assert_eq!(m.folded(t + POWER_FOR), Folded::Song("Kids · MGMT".into()));
        m.set_dnd(Dnd::Endless, t);
        m.on_power(Power::Saver(20), t);
        assert_eq!(m.folded(t), Folded::Dnd(None), "not under do not disturb");
        m.set_dnd(Dnd::Off, t);
        assert_eq!(m.folded(t), Folded::Song("Kids · MGMT".into()));
    }
}
