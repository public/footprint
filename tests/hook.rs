//! `fp hook` through the binary: Claude Code records only. pi's sessions are mined from their
//! transcripts, so a hook has no pi mode and no use for pi-only fields.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "fp-hook-cli-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn repo(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok);
    };
    git(&["init", "-q"]);
    std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "one"]);
    repo
}

fn hook(dir: &Path, repo: &Path, extra: &[&str], payload: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fp"))
        .args(["hook", "--dir", dir.to_str().unwrap()])
        .args(extra)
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
        .write_all(payload.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn a_hook_is_claude_code_even_with_pi_fields_and_a_model_call() {
    let root = temp("plain");
    let repo = repo(&root);
    let dir = root.join("events");
    let cwd = repo.to_string_lossy();
    // What the removed pi extension used to send: a harness and a model on the session, and
    // each model call's usage as a Tokens event.
    let payloads = [
        format!(
            r#"{{"session_id":"s1","cwd":"{cwd}","hook_event_name":"SessionStart","harness":"pi","model":"m"}}"#
        ),
        format!(
            r#"{{"session_id":"s1","cwd":"{cwd}","hook_event_name":"UserPromptSubmit","prompt":"x"}}"#
        ),
        format!(
            r#"{{"session_id":"s1","cwd":"{cwd}","hook_event_name":"Tokens","model":"m","usage":{{"input":1,"cacheRead":2,"cacheWrite":3,"output":4}}}}"#
        ),
        format!(r#"{{"session_id":"s1","cwd":"{cwd}","hook_event_name":"Stop"}}"#),
    ];
    for payload in &payloads {
        let out = hook(&dir, &repo, &[], payload);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
    }

    let conn =
        footprint::db::open(&dir.join("footprint.db"), std::time::Duration::from_secs(5)).unwrap();
    let events = footprint::db::export(&conn, Some("s1"), Some("hook")).unwrap();
    let _ = std::fs::remove_dir_all(&root);

    use footprint::events::Event;
    let (harness, model) = events
        .iter()
        .find_map(|e| match e {
            Event::Session { harness, model, .. } => Some((harness.as_str(), model.as_deref())),
            _ => None,
        })
        .unwrap();
    assert_eq!((harness, model), ("claude-code", None));
    assert!(
        !events.iter().any(|e| matches!(e, Event::Tokens { .. })),
        "{events:?}"
    );
}

#[test]
fn hook_has_no_pi_mode() {
    let root = temp("pi-mode");
    let repo = repo(&root);
    let out = hook(
        &root.join("events"),
        &repo,
        &["--pi"],
        r#"{"session_id":"s1","cwd":".","hook_event_name":"SessionStart"}"#,
    );
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--pi"),
        "{out:?}"
    );
}

#[test]
fn a_hooks_records_hold_no_value_of_a_wrappers_option() {
    let root = temp("wrappers");
    let repo = repo(&root);
    let dir = root.join("events");
    let cwd = repo.to_string_lossy();
    let root_text = root.to_string_lossy().into_owned();
    let commands = [
        "sudo -u bobby cargo test",
        "timeout -s KILL 10 pytest",
        "env -u HUNTER2 npm test",
        "sudo -nu bobby -p 'hunter2 please' make",
        "env -C /home/bobby/work nice -n 7 make",
        "xargs -a /home/bobby/list rm",
        "TOKEN=$(cat /home/bobby/hunter2) make",
        "sudo --frobnicate bobby make",
        "sudo -p 'a`b' make 'x`y' hunter2",
        "sudo -p 'a$(b' make 'x)y' hunter2",
        "sudo -p '$(' make ')' hunter2",
        "A='x`y' make 'p`q' hunter2",
        "sudo -p a\\`b make x\\`y hunter2",
        "A=\"\\$(\" make \")\" hunter2",
        "sudo -p \"$(echo \"a b) hunter2 c\")\" make",
        "sudo -p \"$(echo \"x | hunter2 y\")\" make",
    ];
    for (i, command) in commands.iter().enumerate() {
        let payload = serde_json::json!({
            "session_id": "s1", "cwd": cwd, "hook_event_name": "PostToolUse",
            "tool_name": "Bash", "tool_use_id": format!("t{i}"),
            "tool_input": {"command": command}, "tool_response": {"stdout": ""},
        });
        let out = hook(&dir, &repo, &[], &payload.to_string());
        assert!(out.status.success(), "{out:?}");
    }

    let conn =
        footprint::db::open(&dir.join("footprint.db"), std::time::Duration::from_secs(5)).unwrap();
    let events = footprint::db::export(&conn, Some("s1"), Some("hook")).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let programs: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            footprint::events::Event::Run { program, .. }
            | footprint::events::Event::Check { program, .. } => Some(program.as_str()),
            _ => None,
        })
        .collect();
    // A test run is recorded as a run and as a check, so its program comes twice.
    assert_eq!(
        programs,
        [
            "cargo", "cargo", "pytest", "pytest", "npm", "npm", "make", "make", "rm", "make",
            "unknown", "make", "make", "make", "make", "make", "make", "make", "unknown",
            "unknown"
        ]
    );
    // The records name the repository, which lies in the temp directory: a TMPDIR below /home
    // must not read as a leaked /home path (any other /home in a record still fails).
    let written = serde_json::to_string(&events)
        .unwrap()
        .replace(root_text.as_str(), "ROOT");
    for value in ["bobby", "hunter2", "HUNTER2", "KILL", "/home"] {
        assert!(!written.contains(value), "{value}: {written}");
    }
}
