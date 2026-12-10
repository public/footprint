//! `fp hook --pi`: the same records as `fp hook`, from a pi extension's events.
//!
//! pi has no Claude Code hooks; its extensions subscribe to lifecycle events. The extension in
//! `extensions/footprint` forwards the few events that matter here, with the fields it needs,
//! to `fp hook --pi` on standard input. This module turns each into the hook call `hook::handle`
//! already takes, so both agents run the same mapping, sizes and git-state code. pi's tool
//! names and arguments are translated by the pi transcript reader's `canonical`.
//!
//! The events, one JSON object per call:
//!
//! - `session_start`: `session_id`, `cwd`, `model` (the selected model's id), `reason`.
//! - `before_agent_start`: `message_type`. Only a `user` message is a prompt, so only it starts
//!   a task; a run the extension or a tool started doesn't.
//! - `tool_result`: `tool_name`, `tool_input`, `tool_result` (the result's content) and
//!   `is_error`. A failed call is reported as `PostToolUseFailure`, so only a failed check is
//!   kept, as for Claude Code.
//! - `turn_end`: `model` and `usage` (one model call, counted once).
//! - `agent_settled`: the prompt is answered.
//! - `session_shutdown`: the session ended.

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::{Value, json};

use super::claude;
use super::hook;
use super::pi::canonical;

/// Handle one event from the pi extension: `input` is its JSON.
pub fn handle(input: &str, dir: &Path) -> Result<()> {
    let event: Value = serde_json::from_str(input).context("pi extension event")?;
    let s = |k: &str| event.get(k).and_then(Value::as_str);
    let Some(session) = s("session_id") else {
        return Ok(());
    };
    let mut hook = json!({
        "session_id": session,
        "cwd": s("cwd").unwrap_or("."),
        "harness": "pi",
    });
    if let Some(model) = s("model") {
        hook["model"] = Value::String(model.to_owned());
    }
    match s("event").unwrap_or("") {
        "session_start" => hook["hook_event_name"] = Value::String("SessionStart".into()),
        "before_agent_start" if s("message_type") == Some("user") => {
            hook["hook_event_name"] = Value::String("UserPromptSubmit".into());
        }
        "before_agent_start" => return Ok(()),
        "tool_result" => {
            let name = s("tool_name").unwrap_or("");
            let input = event.get("tool_input").cloned().unwrap_or(Value::Null);
            let (name, input) = canonical(name, &input);
            let failed = event.get("is_error").and_then(Value::as_bool) == Some(true);
            hook["tool_name"] = Value::String(name.clone());
            hook["tool_input"] = input;
            if failed {
                hook["hook_event_name"] = Value::String("PostToolUseFailure".into());
            } else {
                hook["hook_event_name"] = Value::String("PostToolUse".into());
                // A pi result's content is its text blocks. Claude Code's hook shape puts a
                // shell's output in `stdout`, whose text the shell reader also inspects, and
                // every other result in `content`; the size is the same either way.
                let content = event.get("tool_result");
                let text = claude::result_text(content).unwrap_or_default();
                hook["tool_response"] = if name == "Bash" {
                    json!({"stdout": text, "stderr": ""})
                } else {
                    json!({"content": text})
                };
            }
        }
        "turn_end" => {
            let Some(usage) = event.get("usage").filter(|u| u.is_object()) else {
                return Ok(());
            };
            hook["hook_event_name"] = Value::String("Tokens".into());
            hook["usage"] = usage.clone();
        }
        "agent_settled" => hook["hook_event_name"] = Value::String("Stop".into()),
        "session_shutdown" => hook["hook_event_name"] = Value::String("SessionEnd".into()),
        _ => return Ok(()),
    }
    hook::handle(&hook.to_string(), dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_without_a_session_is_ignored() {
        let dir = std::env::temp_dir().join(format!("fp-pi-hook-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        handle(r#"{"event":"turn_end"}"#, &dir).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn an_unknown_event_is_ignored_without_touching_the_store() {
        let dir = std::env::temp_dir().join(format!("fp-pi-hook-unknown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        handle(
            r#"{"event":"something_else","session_id":"s","cwd":"/tmp"}"#,
            &dir,
        )
        .unwrap();
        assert!(!dir.exists());
    }
}
