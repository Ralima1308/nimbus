// Taken from coucou-windows (MIT, © 2026 Louis Raillé): hook/src/normalize.rs, trimmed to Claude Code, Codex and Gemini.

//! Gemini CLI's hook payload, mapped onto the events and fields the island
//! knows (Claude Code's). Claude Code and Codex already send these, and so
//! does Gemini CLI apart from its event names.

use serde_json::{Map, Value};

/// The canonical name of an agent's event. Unknown names pass through.
pub fn event(name: &str) -> &str {
    match name {
        // Gemini CLI
        "BeforeTool" | "BeforeToolSelection" => "PreToolUse",
        "AfterTool" | "AfterModel" => "PostToolUse",
        "BeforeAgent" => "UserPromptSubmit",
        "AfterAgent" => "Stop",
        other => other,
    }
}

/// Fills `session_id` from Gemini CLI's environment when the payload has none.
/// A session the payload already names is never overwritten. `env` reads an
/// environment variable (a parameter so tests stay pure).
pub fn fields(map: &mut Map<String, Value>, env: &dyn Fn(&str) -> Option<String>) {
    let has_session = map.get("session_id").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
    if !has_session {
        if let Some(sid) = env("GEMINI_SESSION_ID").filter(|s| !s.is_empty()) {
            map.insert("session_id".into(), Value::String(sid));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn gemini_event_names_map_onto_claude_codes() {
        for (raw, canonical) in [
            ("BeforeTool", "PreToolUse"),
            ("BeforeToolSelection", "PreToolUse"),
            ("AfterTool", "PostToolUse"),
            ("AfterModel", "PostToolUse"),
            ("BeforeAgent", "UserPromptSubmit"),
            ("AfterAgent", "Stop"),
        ] {
            assert_eq!(event(raw), canonical, "{raw}");
        }
        // Claude Code's own names (Codex's too), and anything unknown, pass through.
        for same in ["PreToolUse", "PermissionRequest", "Stop", "SessionStart", "Interrupt", "somethingNew"] {
            assert_eq!(event(same), same);
        }
    }

    #[test]
    fn what_the_payload_already_says_is_never_overwritten() {
        let mut m = obj(json!({ "session_id": "keep" }));
        fields(&mut m, &|_| Some("env".into()));
        assert_eq!(m["session_id"], "keep");
    }

    #[test]
    fn gemini_session_comes_from_the_environment_last() {
        let gemini = |k: &str| (k == "GEMINI_SESSION_ID").then(|| "g-7".to_string());
        for payload in [json!({}), json!({ "session_id": "" })] {
            let mut m = obj(payload);
            fields(&mut m, &gemini);
            assert_eq!(m["session_id"], "g-7");
        }
        let mut m = obj(json!({}));
        fields(&mut m, &|_| None);
        assert!(!m.contains_key("session_id"));
    }
}
