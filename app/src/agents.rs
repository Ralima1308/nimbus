// Portions derived from Coucou (MIT, © 2026 Louis Raillé); see THIRD_PARTY.md.

// Putting nimbus-hook into an agent's hook config, and taking it out again
// (board "Nimbus · Einstellungen"). The settings window shows the exact change,
// a dated backup is taken, and nothing is written before the click
// (config_file.rs does the careful part). Only entries running nimbus-hook are
// ever touched; everybody else's hooks stay exactly as they are.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::config_file::{self, FileEdit};
use crate::log;

/// The relay's file name, which also marks Nimbus's entries in a config.
const MARKER: &str = "nimbus-hook";
const HOOK_EXE: &str = "nimbus-hook.exe";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    Antigravity,
}

pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Antigravity];

/// Every event the island reacts to, with the timeout written to Claude
/// Code's settings.json. PermissionRequest waits for a human: the relay's 110 s
/// and a margin. Subagents' starts and stops are not among them: the island
/// does nothing with them (issue #15).
const CLAUDE_EVENTS: &[(&str, u64)] = &[
    ("SessionStart", 10),
    ("SessionEnd", 10),
    ("UserPromptSubmit", 10),
    ("PreToolUse", 10),
    ("PostToolUse", 10),
    ("PostToolUseFailure", 10),
    ("PermissionRequest", 120),
    ("Notification", 10),
    ("Stop", 10),
    ("StopFailure", 10),
];

/// Codex: Claude-style groups without a matcher, timeouts in seconds, the event
/// name in the payload. Codex runs hook commands with `cmd /C`, and only once
/// they are trusted with /hooks.
const CODEX_EVENTS: &[(&str, u64)] = &[
    ("SessionStart", 10),
    ("UserPromptSubmit", 10),
    ("PreToolUse", 10),
    ("PermissionRequest", 120),
    ("PostToolUse", 10),
    ("Stop", 10),
    ("Interrupt", 3),
    ("SessionEnd", 3),
];
const CODEX_WAITING: &str = "Wartet auf deine Antwort in der Insel (Nimbus)";

/// Antigravity: named groups at the top level, Nimbus's is `nimbus`. Tool
/// events take matcher groups, lifecycle events take handlers directly.
const ANTIGRAVITY_TOOL_EVENTS: &[&str] = &["PreToolUse", "PostToolUse"];
const ANTIGRAVITY_LIFECYCLE_EVENTS: &[&str] = &["PreInvocation", "PostInvocation", "Stop"];
const ANTIGRAVITY_GROUP: &str = "nimbus";

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default()
}

/// Where the relay lives for the agents to run: %LOCALAPPDATA%\Nimbus\bin.
pub fn relay_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join("Nimbus").join("bin").join(HOOK_EXE)
}

/// Copies the relay that sits beside nimbus.exe to where the hooks run it,
/// when it is not the same file already. A hook running right now may hold
/// the old copy open; keeping it is fine, it is the same relay.
pub fn ensure_relay() -> bool {
    let dest = relay_path();
    let Some(src) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(HOOK_EXE))) else {
        return dest.exists();
    };
    if !src.exists() {
        if !dest.exists() {
            log::line(format!("{HOOK_EXE} not found beside nimbus.exe: the agents' hooks cannot work"));
        }
        return dest.exists();
    }
    let same = match (std::fs::metadata(&src), std::fs::metadata(&dest)) {
        (Ok(a), Ok(b)) => a.len() == b.len() && a.modified().ok() == b.modified().ok(),
        _ => false,
    };
    if !same {
        let copied = dest.parent().map(std::fs::create_dir_all).transpose().and_then(|_| std::fs::copy(&src, &dest));
        if let Err(err) = copied {
            log::line(format!("could not install {HOOK_EXE}: {err}"));
        }
    }
    dest.exists()
}

/// The relay with `args`. Claude Code runs hook commands through Git Bash:
/// forward slashes, quoted. Codex and Antigravity start it through `cmd /C`
/// or directly: a plain path unquoted, any other quoted.
fn command(relay: &Path, sh: bool, args: &str) -> String {
    let exe = relay.to_string_lossy();
    let exe = if sh {
        format!("\"{}\"", exe.replace('\\', "/"))
    } else if exe.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '\\' | ':' | '.' | '_' | '-')) {
        exe.to_string()
    } else {
        format!("\"{exe}\"")
    };
    format!("{exe} {args}")
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Antigravity => "Antigravity",
        }
    }

    /// The agent's own folder: without it, the agent is not on this machine.
    fn folder(self, home: &Path) -> PathBuf {
        match self {
            Agent::Claude => home.join(".claude"),
            Agent::Codex => home.join(".codex"),
            Agent::Antigravity => home.join(".gemini"),
        }
    }

    fn file(self, home: &Path) -> PathBuf {
        match self {
            Agent::Claude => home.join(".claude").join("settings.json"),
            Agent::Codex => home.join(".codex").join("hooks.json"),
            Agent::Antigravity => home.join(".gemini").join("config").join("hooks.json"),
        }
    }

    /// What one needs to know after the write, when there is something.
    pub fn after_write(self) -> &'static str {
        match self {
            Agent::Codex => "Codex führt neue Hooks erst aus, wenn du ihnen einmal mit /hooks vertraust.",
            _ => "",
        }
    }

    fn edit(self, home: &Path, relay: &Path, install: bool) -> FileEdit<'static> {
        let label = self.file(home).file_name().unwrap_or_default().to_string_lossy().to_string();
        let relay = relay.to_path_buf();
        let change: Box<dyn Fn(&Value) -> Result<Value, String>> = match (self, install) {
            (Agent::Claude, true) => Box::new(move |v| claude_install(v, &relay)),
            (Agent::Claude, false) => Box::new(|v| groups_uninstall(v, None)),
            (Agent::Codex, true) => Box::new(move |v| codex_install(v, &command(&relay, false, "--agent codex"))),
            (Agent::Codex, false) => Box::new(|v| groups_uninstall(v, Some("codex"))),
            (Agent::Antigravity, true) => Box::new(move |v| antigravity_install(v, &antigravity_block(&relay))),
            (Agent::Antigravity, false) => Box::new(|v| Ok(antigravity_uninstall(v))),
        };
        FileEdit { path: self.file(home), edit: config_file::json_edit(label, change) }
    }

    fn installed_in(self, home: &Path) -> bool {
        let Ok(Some(bytes)) = config_file::read(&self.file(home)) else { return false };
        let Ok(root) = config_file::parse_json(Some(&bytes), "") else { return false };
        match self {
            Agent::Claude => groups_have_ours(&root, None),
            Agent::Codex => groups_have_ours(&root, Some("codex")),
            Agent::Antigravity => root.get(ANTIGRAVITY_GROUP).is_some_and(antigravity_is_ours),
        }
    }

    pub fn found(self) -> bool {
        self.folder(&home()).is_dir()
    }

    pub fn installed(self) -> bool {
        self.installed_in(&home())
    }

    /// The change installing (or removing) would make, for the window to show.
    pub fn preview(self, install: bool) -> Result<config_file::Plan, String> {
        if install && !ensure_relay() {
            return Err(format!("{HOOK_EXE} fehlt neben nimbus.exe."));
        }
        config_file::preview(&self.edit(&home(), &relay_path(), install))
    }

    /// Writes the change the user looked at. Returns the backup taken, if any.
    pub fn write(self, install: bool, fingerprint: &str) -> Result<Option<PathBuf>, String> {
        config_file::apply(&self.edit(&home(), &relay_path(), install), fingerprint)
    }
}

// ── Shared JSON helpers ───────────────────────────────────────────────────────

fn unexpected(what: &str) -> String {
    format!("{what} hat einen unerwarteten Typ. Nimbus hat nichts geändert.")
}

/// `root[key]` as an object to edit: absent is empty, anything else is refused.
fn object_at(root: &Map<String, Value>, key: &str) -> Result<Map<String, Value>, String> {
    match root.get(key) {
        None => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m.clone()),
        Some(_) => Err(unexpected(&format!("\"{key}\""))),
    }
}

/// `hooks[event]` as a list to edit: absent is empty, anything else is refused.
fn list_at(hooks: &Map<String, Value>, event: &str) -> Result<Vec<Value>, String> {
    match hooks.get(event) {
        None => Ok(Vec::new()),
        Some(Value::Array(list)) => Ok(list.clone()),
        Some(_) => Err(unexpected(&format!("\"hooks\".\"{event}\""))),
    }
}

/// A command line written by Nimbus, for `agent` (None: Claude Code's, with
/// no `--agent`).
fn is_our_command(command: Option<&Value>, agent: Option<&str>) -> bool {
    command.and_then(Value::as_str).is_some_and(|c| {
        c.contains(MARKER)
            && match agent {
                Some(agent) => c.contains(&format!("--agent {agent}")),
                None => !c.contains("--agent"),
            }
    })
}

/// Claude-style groups (`{"matcher"?, "hooks": [{"command"}]}`) without
/// Nimbus's entries; a group left empty goes, everything else stays.
fn without_ours_in_groups(groups: &[Value], agent: Option<&str>) -> Vec<Value> {
    groups
        .iter()
        .filter_map(|group| {
            if is_our_command(group.get("command"), agent) {
                return None;
            }
            let Some(inner) = group.get("hooks").and_then(Value::as_array) else {
                return Some(group.clone());
            };
            let kept: Vec<Value> = inner.iter().filter(|h| !is_our_command(h.get("command"), agent)).cloned().collect();
            if kept.len() == inner.len() {
                return Some(group.clone());
            }
            if kept.is_empty() {
                return None;
            }
            let mut group = group.clone();
            group["hooks"] = Value::Array(kept);
            Some(group)
        })
        .collect()
}

/// `root` with one Nimbus group per event; earlier Nimbus entries are
/// replaced, also under events Nimbus no longer uses; nobody else's are
/// touched.
fn groups_install(root: &Value, agent: Option<&str>, events: impl IntoIterator<Item = (String, Value)>) -> Result<Value, String> {
    let mut root = root.as_object().cloned().unwrap_or_default();
    let mut hooks = object_at(&root, "hooks")?;
    // Ours out of every event, in place, so the keys keep their order; an
    // event only Nimbus had goes unless it is written again below.
    let mut emptied = Vec::new();
    for (event, value) in hooks.iter_mut() {
        if let Some(list) = value.as_array() {
            let kept = without_ours_in_groups(list, agent);
            if kept.len() != list.len() {
                if kept.is_empty() {
                    emptied.push(event.clone());
                }
                *value = Value::Array(kept);
            }
        }
    }
    for (event, group) in events {
        let mut list = list_at(&hooks, &event)?;
        list.push(group);
        emptied.retain(|e| *e != event);
        hooks.insert(event, Value::Array(list));
    }
    hooks.retain(|event, _| !emptied.contains(event));
    root.insert("hooks".into(), Value::Object(hooks));
    Ok(Value::Object(root))
}

/// `root` without Nimbus's groups; an event left empty goes, and so does
/// `hooks` when nothing is left in it.
fn groups_uninstall(root: &Value, agent: Option<&str>) -> Result<Value, String> {
    let mut root = root.as_object().cloned().unwrap_or_default();
    if !root.contains_key("hooks") {
        return Ok(Value::Object(root));
    }
    let mut out = Map::new();
    for (event, value) in object_at(&root, "hooks")? {
        match value.as_array() {
            Some(list) => {
                let kept = without_ours_in_groups(list, agent);
                if !kept.is_empty() {
                    out.insert(event, Value::Array(kept));
                }
            }
            None => {
                out.insert(event, value);
            }
        }
    }
    if out.is_empty() {
        root.remove("hooks");
    } else {
        root.insert("hooks".into(), Value::Object(out));
    }
    Ok(Value::Object(root))
}

fn groups_have_ours(root: &Value, agent: Option<&str>) -> bool {
    let ours = |group: &Value| {
        is_our_command(group.get("command"), agent)
            || group
                .get("hooks")
                .and_then(Value::as_array)
                .is_some_and(|inner| inner.iter().any(|h| is_our_command(h.get("command"), agent)))
    };
    root.get("hooks").and_then(Value::as_object).is_some_and(|hooks| hooks.values().filter_map(Value::as_array).flatten().any(ours))
}

// ── The three agents ─────────────────────────────────────────────────────────

fn claude_install(root: &Value, relay: &Path) -> Result<Value, String> {
    let events = CLAUDE_EVENTS.iter().map(|(event, timeout)| {
        let hook = json!({ "type": "command", "command": command(relay, true, event), "timeout": timeout });
        (event.to_string(), json!({ "hooks": [hook] }))
    });
    groups_install(root, None, events)
}

fn codex_install(root: &Value, command: &str) -> Result<Value, String> {
    let events = CODEX_EVENTS.iter().map(|(event, timeout)| {
        let mut hook = json!({ "type": "command", "command": command, "timeout": timeout });
        if *event == "PermissionRequest" {
            hook["statusMessage"] = json!(CODEX_WAITING);
        }
        (event.to_string(), json!({ "hooks": [hook] }))
    });
    groups_install(root, Some("codex"), events)
}

fn antigravity_block(relay: &Path) -> Value {
    let handler = |event: &str| {
        json!({ "type": "command", "command": command(relay, false, &format!("--agent antigravity {event}")), "timeout": 10 })
    };
    let mut block = Map::new();
    for event in ANTIGRAVITY_TOOL_EVENTS {
        block.insert((*event).into(), json!([{ "matcher": "*", "hooks": [handler(event)] }]));
    }
    for event in ANTIGRAVITY_LIFECYCLE_EVENTS {
        block.insert((*event).into(), json!([handler(event)]));
    }
    Value::Object(block)
}

/// A `nimbus` group Nimbus wrote (it runs the relay as `--agent antigravity`).
fn antigravity_is_ours(group: &Value) -> bool {
    let text = group.to_string();
    text.contains(MARKER) && text.contains("--agent antigravity")
}

fn antigravity_install(root: &Value, block: &Value) -> Result<Value, String> {
    let mut root = root.as_object().cloned().unwrap_or_default();
    if root.get(ANTIGRAVITY_GROUP).is_some_and(|g| !antigravity_is_ours(g)) {
        return Err("Eine Hook-Gruppe „nimbus“, die nicht von Nimbus stammt, ist schon da. Nimbus hat nichts geändert.".into());
    }
    root.insert(ANTIGRAVITY_GROUP.into(), block.clone());
    Ok(Value::Object(root))
}

/// Removes Nimbus's group, and only if it is Nimbus's.
fn antigravity_uninstall(root: &Value) -> Value {
    let mut root = root.as_object().cloned().unwrap_or_default();
    if root.get(ANTIGRAVITY_GROUP).is_some_and(antigravity_is_ours) {
        root.remove(ANTIGRAVITY_GROUP);
    }
    Value::Object(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_file::tests::scratch;

    const RELAY: &str = r"C:\Users\me\AppData\Local\Nimbus\bin\nimbus-hook.exe";

    fn round_trip(test: &str, agent: Agent, existing: Option<&str>) -> (PathBuf, Value, Option<Value>) {
        let home = scratch(&format!("agent-{test}"));
        let file = agent.file(&home);
        if let Some(text) = existing {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, text).unwrap();
        }
        let relay = PathBuf::from(RELAY);
        let read = |f: &Path| serde_json::from_str::<Value>(&std::fs::read_to_string(f).unwrap()).unwrap();
        let edit = agent.edit(&home, &relay, true);
        config_file::apply(&edit, &config_file::preview(&edit).unwrap().fingerprint).unwrap();
        let installed = read(&file);
        assert!(agent.installed_in(&home), "{agent:?} reads as installed");
        let edit = agent.edit(&home, &relay, false);
        config_file::apply(&edit, &config_file::preview(&edit).unwrap().fingerprint).unwrap();
        assert!(!agent.installed_in(&home), "{agent:?} reads as removed");
        let removed = file.exists().then(|| read(&file));
        (home, installed, removed)
    }

    #[test]
    fn claude_code_gets_every_event_and_keeps_its_other_hooks() {
        let theirs = r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"my-own-thing"}]}]}}"#;
        let (home, installed, removed) = round_trip("claude", Agent::Claude, Some(theirs));
        for (event, _) in CLAUDE_EVENTS {
            assert!(installed["hooks"][event].to_string().contains("nimbus-hook.exe"), "{event}");
        }
        let cmd = installed["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap();
        assert_eq!(cmd, "\"C:/Users/me/AppData/Local/Nimbus/bin/nimbus-hook.exe\" PreToolUse");
        assert_eq!(installed["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(removed.unwrap(), serde_json::from_str::<Value>(theirs).unwrap());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn the_users_keys_keep_their_order() {
        let theirs = r#"{"env":{"B":"1","A":"2"},"model":"opus","hooks":{"Stop":[]},"enabledPlugins":{}}"#;
        let (home, installed, removed) = round_trip("order", Agent::Claude, Some(theirs));
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&installed), ["env", "model", "hooks", "enabledPlugins"]);
        assert_eq!(keys(&installed["env"]), ["B", "A"]);
        assert_eq!(serde_json::to_string(&removed.unwrap()).unwrap(), r#"{"env":{"B":"1","A":"2"},"model":"opus","enabledPlugins":{}}"#);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn installing_twice_leaves_one_entry_per_event() {
        let once = claude_install(&json!({}), Path::new(RELAY)).unwrap();
        let twice = claude_install(&once, Path::new(RELAY)).unwrap();
        assert_eq!(twice["hooks"]["Stop"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn installing_again_takes_ours_out_of_events_no_longer_used() {
        let old = json!({ "hooks": {
            "SubagentStop": [{ "hooks": [{ "command": "\"C:/x/nimbus-hook.exe\" SubagentStop" }] }],
            "SubagentStart": [
                { "hooks": [{ "command": "\"C:/x/nimbus-hook.exe\" SubagentStart" }] },
                { "hooks": [{ "command": "my-own-thing" }] }
            ]
        } });
        let new = claude_install(&old, Path::new(RELAY)).unwrap();
        assert!(new["hooks"].get("SubagentStop").is_none());
        assert_eq!(new["hooks"]["SubagentStart"], json!([{ "hooks": [{ "command": "my-own-thing" }] }]));
        assert!(new["hooks"]["Stop"].to_string().contains("nimbus-hook.exe"));
    }

    #[test]
    fn another_apps_hooks_are_not_nimbuss() {
        let other = json!({ "hooks": { "Stop": [{ "hooks": [{ "command": "\"C:/x/other-hook.exe\" Stop" }] }] } });
        assert!(!groups_have_ours(&other, None));
        assert_eq!(groups_uninstall(&other, None).unwrap(), other);
    }

    #[test]
    fn codex_waits_with_a_status_line_and_runs_the_relay_directly() {
        let (home, installed, removed) = round_trip("codex", Agent::Codex, None);
        let hook = &installed["hooks"]["PermissionRequest"][0]["hooks"][0];
        assert_eq!(hook["command"], format!("{RELAY} --agent codex"));
        assert_eq!(hook["statusMessage"], CODEX_WAITING);
        assert_eq!(removed.unwrap(), json!({}));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn antigravity_gets_its_own_group_and_leaves_a_foreign_one_alone() {
        let (home, installed, removed) = round_trip("antigravity", Agent::Antigravity, Some(r#"{"mine":{"Stop":[]}}"#));
        assert!(installed["nimbus"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap().ends_with("--agent antigravity PreToolUse"));
        assert_eq!(removed.unwrap(), json!({ "mine": { "Stop": [] } }));
        let foreign = json!({ "nimbus": { "Stop": [{ "command": "someone-else" }] } });
        assert!(antigravity_install(&foreign, &json!({})).is_err());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_hooks_value_of_the_wrong_type_is_refused() {
        assert!(claude_install(&json!({ "hooks": [] }), Path::new(RELAY)).is_err());
        assert!(claude_install(&json!({ "hooks": { "Stop": {} } }), Path::new(RELAY)).is_err());
    }
}
