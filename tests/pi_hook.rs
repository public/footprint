//! `fp hook --pi`, the command footprint's pi extension runs: a pi session's events become the
//! same activity records as `fp hook` makes for an equivalent Claude Code session.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "fp-pi-hook-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

/// A repository with one committed file, as both sessions find it.
fn repo(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    repo
}

/// One hook call through the real binary: nothing on standard output or error, always success.
fn hook(events: &Path, repo: &Path, payload: &Value, pi: bool) {
    let mut args = vec!["hook", "--dir", events.to_str().unwrap()];
    if pi {
        args.push("--pi");
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_fp"))
        .args(args)
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "fp hook failed: {out:?}");
    assert!(out.stdout.is_empty(), "stdout: {:?}", out.stdout);
    assert!(out.stderr.is_empty(), "stderr: {:?}", out.stderr);
}

fn events(dir: &Path) -> Vec<footprint::events::Event> {
    let conn =
        footprint::db::open(&dir.join("footprint.db"), std::time::Duration::from_secs(5)).unwrap();
    footprint::db::export(&conn, Some("s1"), Some("hook")).unwrap()
}

/// Activity: everything but the session record (whose harness and model differ) and the model
/// calls (which a Claude Code hook cannot see). A record's wall-clock time differs too.
fn activity(events: &[footprint::events::Event]) -> Vec<footprint::events::Event> {
    use footprint::events::Event;
    events
        .iter()
        .filter(|e| !matches!(e, Event::Session { .. } | Event::Tokens { .. }))
        .cloned()
        .map(|mut e| {
            if let Event::Task { at, .. } = &mut e {
                *at = None;
            }
            e
        })
        .collect()
}

#[test]
fn a_pi_session_records_the_same_activity_as_the_equivalent_claude_code_hooks() {
    let root = temp("same");
    let repo = repo(&root);
    let cwd = repo.to_string_lossy().into_owned();
    let a = repo.join("src/a.rs");
    let b = repo.join("src/b.rs");
    let claude_dir = root.join("claude-events");
    let pi_dir = root.join("pi-events");
    let session = |event: &str| json!({"session_id":"s1","cwd":cwd,"hook_event_name":event});

    // Claude Code: one hook call per tool use, with the result on the same call.
    let claude = [
        session("SessionStart"),
        json!({"session_id":"s1","cwd":cwd,"hook_event_name":"UserPromptSubmit","prompt":"x"}),
        json!({"session_id":"s1","cwd":cwd,"hook_event_name":"PostToolUse","tool_name":"Read",
            "tool_input":{"file_path":a},"tool_response":{"content":"fn a() {}\n"}}),
        json!({"session_id":"s1","cwd":cwd,"hook_event_name":"PostToolUse","tool_name":"Bash",
            "tool_input":{"command":"grep -n fn src"},"tool_response":{"stdout":"src/a.rs:1:fn a() {}\n","stderr":""}}),
        json!({"session_id":"s1","cwd":cwd,"hook_event_name":"PostToolUse","tool_name":"Write",
            "tool_input":{"file_path":b},"tool_response":{"content":"ok"}}),
    ];
    for payload in &claude {
        hook(&claude_dir, &repo, payload, false);
    }
    std::fs::write(&b, "fn b() {}\n").unwrap();
    std::fs::write(&a, "fn a() { 1; }\n").unwrap();
    for payload in [
        json!({"session_id":"s1","cwd":cwd,"hook_event_name":"PostToolUse","tool_name":"Edit",
            "tool_input":{"file_path":a},"tool_response":{"content":"ok"}}),
        json!({"session_id":"s1","cwd":cwd,"hook_event_name":"PostToolUseFailure","tool_name":"Bash",
            "tool_input":{"command":"cargo test -q"}}),
        session("Stop"),
        session("SessionEnd"),
    ] {
        hook(&claude_dir, &repo, &payload, false);
    }
    let claude_events = events(&claude_dir);

    // Put the checkout back as the session found it, for the pi session's own git state.
    git(&repo, &["reset", "--hard", "-q"]);
    git(&repo, &["clean", "-fdq"]);

    // pi, through the extension's payloads: raw pi tool names and arguments, the result's
    // content array, and usage on turn_end.
    let pi = [
        json!({"event":"session_start","session_id":"s1","cwd":cwd,"model":"deepseek-v4.1-flash"}),
        json!({"event":"before_agent_start","session_id":"s1","cwd":cwd,"message_type":"user"}),
        json!({"event":"tool_result","session_id":"s1","cwd":cwd,"tool_name":"read",
            "tool_input":{"path":a,"offset":null,"limit":null},
            "tool_result":[{"type":"text","text":"fn a() {}\n"}],"is_error":false}),
        json!({"event":"tool_result","session_id":"s1","cwd":cwd,"tool_name":"bash",
            "tool_input":{"command":"grep -n fn src"},
            "tool_result":[{"type":"text","text":"src/a.rs:1:fn a() {}\n"}],"is_error":false}),
        json!({"event":"tool_result","session_id":"s1","cwd":cwd,"tool_name":"write",
            "tool_input":{"path":b,"content":"fn b() {}\n"},
            "tool_result":[{"type":"text","text":"Successfully wrote to src/b.rs"}],"is_error":false}),
    ];
    for payload in &pi {
        hook(&pi_dir, &repo, payload, true);
    }
    std::fs::write(&b, "fn b() {}\n").unwrap();
    std::fs::write(&a, "fn a() { 1; }\n").unwrap();
    for payload in [
        json!({"event":"tool_result","session_id":"s1","cwd":cwd,"tool_name":"edit",
            "tool_input":{"path":a,"edits":[]},
            "tool_result":[{"type":"text","text":"Successfully edited src/a.rs"}],"is_error":false}),
        json!({"event":"tool_result","session_id":"s1","cwd":cwd,"tool_name":"bash",
            "tool_input":{"command":"cargo test -q"},
            "tool_result":[{"type":"text","text":"test result: FAILED. 0 passed; 1 failed"}],"is_error":true}),
        json!({"event":"turn_end","session_id":"s1","cwd":cwd,"model":"deepseek-v4.1-flash",
            "usage":{"input":10,"cacheRead":20,"cacheWrite":3,"output":4,"reasoning":1}}),
        json!({"event":"agent_settled","session_id":"s1","cwd":cwd}),
        json!({"event":"session_shutdown","session_id":"s1","cwd":cwd}),
    ] {
        hook(&pi_dir, &repo, &payload, true);
    }
    let pi_events = events(&pi_dir);
    let _ = std::fs::remove_dir_all(&root);

    let pi_activity = activity(&pi_events);
    assert_eq!(pi_activity, activity(&claude_events));
    // The activity is the session's whole: a read, a search with the file it showed, two
    // edits, a failed check and the files the task changed.
    use footprint::events::Event;
    assert!(
        pi_activity
            .iter()
            .any(|e| matches!(e, Event::Read { path, bytes: Some(10), .. } if path == "src/a.rs")),
        "{pi_activity:?}"
    );
    assert!(
        pi_activity.iter().any(
            |e| matches!(e, Event::Search { via, path: Some(path), .. } if via == "grep" && path == "src")
        ),
        "{pi_activity:?}"
    );
    assert!(
        pi_activity.iter().any(
            |e| matches!(e, Event::Edit { path, via, .. } if path == "src/b.rs" && via == "Write")
        ),
        "{pi_activity:?}"
    );
    assert!(
        pi_activity.iter().any(
            |e| matches!(e, Event::Check { check, program, passed: false, .. } if check == "test" && program == "cargo")
        ),
        "{pi_activity:?}"
    );
    assert!(
        pi_activity.iter().any(|e| matches!(e,
            Event::TaskEnd { task: 0, changed, .. }
                if changed == &["src/a.rs".to_owned(), "src/b.rs".to_owned()])),
        "{pi_activity:?}"
    );

    let pi_session = pi_events
        .iter()
        .find_map(|e| match e {
            footprint::events::Event::Session { harness, model, .. } => {
                Some((harness.as_str(), model.as_deref()))
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(pi_session, ("pi", Some("deepseek-v4.1-flash")));
    let tokens: Vec<_> = pi_events
        .iter()
        .filter_map(|e| match e {
            footprint::events::Event::Tokens {
                task,
                model,
                input,
                cache_read,
                cache_write,
                output,
                ..
            } => Some((
                *task,
                model.as_deref(),
                [*input, *cache_read, *cache_write, *output],
            )),
            _ => None,
        })
        .collect();
    assert_eq!(tokens, [(0, Some("deepseek-v4.1-flash"), [10, 20, 3, 4])]);
}

#[test]
fn a_bad_pi_event_prints_nothing_and_exits_zero() {
    let root = temp("bad");
    let repo = repo(&root);
    let events = root.join("events");
    for payload in [
        "not json".to_owned(),
        json!("not an event").to_string(),
        json!({"event":"tool_result"}).to_string(),
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fp"))
            .args(["hook", "--pi", "--dir", events.to_str().unwrap()])
            .current_dir(&repo)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
