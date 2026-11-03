// Taken from coucou-windows (MIT, © 2026 Louis Raillé): hook/src/normalize.rs, trimmed to Antigravity CLI.

//! Antigravity CLI's hook payload, mapped onto the events and fields the
//! island knows (Claude Code's). Claude Code and Codex already send these.
//! Antigravity names its tool events as Claude Code does, but puts the tool,
//! the session and the folder elsewhere.

use serde_json::{Map, Value};

/// The canonical name of an agent's event. Unknown names pass through.
pub fn event(name: &str) -> &str {
    match name {
        // Antigravity CLI
        "PreInvocation" => "UserPromptSubmit",
        "PostInvocation" => "PostToolUse",
        other => other,
    }
}

/// Keys of Antigravity's `toolCall.args` the island reads under another name.
const ARG_ALIASES: &[(&str, &str)] = &[
    ("CommandLine", "command"),
    ("FilePath", "file_path"),
    ("Path", "path"),
    ("Url", "url"),
    ("Query", "query"),
    ("Pattern", "pattern"),
];

fn non_empty_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Fills `tool_name`, `tool_input`, `session_id` and `cwd` from where
/// Antigravity puts them (`toolCall`, `conversationId`, `workspacePaths`). A
/// field the payload already has is never overwritten.
pub fn fields(map: &mut Map<String, Value>) {
    let tool_call = map.get("toolCall").and_then(Value::as_object).cloned();

    if !map.contains_key("tool_name") {
        if let Some(name) = tool_call.as_ref().and_then(|t| non_empty_str(t, "name")).map(str::to_string) {
            map.insert("tool_name".into(), Value::String(name));
        }
    }

    if !map.contains_key("tool_input") {
        let input = tool_call.as_ref().and_then(|t| t.get("args")?.as_object().cloned()).map(|mut flat| {
            for (from, to) in ARG_ALIASES {
                if let Some(v) = flat.get(*from).cloned() {
                    flat.insert((*to).to_string(), v);
                }
            }
            flat
        });
        if let Some(input) = input {
            map.insert("tool_input".into(), Value::Object(input));
        }
    }

    if non_empty_str(map, "session_id").is_none() {
        let sid = ["conversationId", "conversation_id", "sessionId"]
            .iter()
            .find_map(|k| non_empty_str(map, k))
            .map(str::to_string);
        if let Some(sid) = sid {
            map.insert("session_id".into(), Value::String(sid));
        }
    }

    if non_empty_str(map, "cwd").is_none() {
        let cwd = map
            .get("workspacePaths")
            .and_then(Value::as_array)
            .and_then(|paths| paths.first()?.as_str().filter(|s| !s.is_empty()).map(str::to_string));
        if let Some(cwd) = cwd {
            map.insert("cwd".into(), Value::String(cwd));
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
    fn antigravity_event_names_map_onto_claude_codes() {
        assert_eq!(event("PreInvocation"), "UserPromptSubmit");
        assert_eq!(event("PostInvocation"), "PostToolUse");
        // Claude Code's own names (Codex's and Antigravity's tool events too),
        // and anything unknown, pass through.
        for same in ["PreToolUse", "PostToolUse", "PermissionRequest", "Stop", "SessionStart", "Interrupt", "somethingNew"] {
            assert_eq!(event(same), same);
        }
    }

    #[test]
    fn antigravity_tool_calls_become_tool_name_and_input() {
        let mut m = obj(json!({
            "conversationId": "c-1",
            "workspacePaths": ["C:\\Projects\\test"],
            "toolCall": { "name": "run_command", "args": { "CommandLine": "cargo check" } }
        }));
        fields(&mut m);
        assert_eq!(m["tool_name"], "run_command");
        assert_eq!(m["tool_input"]["command"], "cargo check");
        assert_eq!(m["tool_input"]["CommandLine"], "cargo check");
        assert_eq!(m["session_id"], "c-1");
        assert_eq!(m["cwd"], "C:\\Projects\\test");
    }

    #[test]
    fn what_the_payload_already_says_is_never_overwritten() {
        let mut m = obj(json!({
            "tool_name": "Bash", "tool_input": { "command": "ls" }, "session_id": "keep", "cwd": "/p",
            "conversationId": "other", "workspacePaths": ["/q"],
            "toolCall": { "name": "run_command", "args": { "CommandLine": "rm" } }
        }));
        fields(&mut m);
        assert_eq!(m["tool_name"], "Bash");
        assert_eq!(m["tool_input"], json!({ "command": "ls" }));
        assert_eq!(m["session_id"], "keep");
        assert_eq!(m["cwd"], "/p");
    }

    #[test]
    fn odd_shapes_are_left_alone() {
        let mut m = obj(json!({ "toolCall": "nope", "workspacePaths": "x", "conversationId": "" }));
        fields(&mut m);
        assert!(!m.contains_key("tool_name"));
        assert!(!m.contains_key("tool_input"));
        assert!(!m.contains_key("session_id"));
        assert!(!m.contains_key("cwd"));
    }
}
