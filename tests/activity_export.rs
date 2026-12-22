//! `fp activity export`: the summary holds counts and file names of the window, nothing else.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-activity-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn line(v: Value) -> String {
    format!("{v}\n")
}

/// One session in `cwd` whose prompt is at `day`: reads, a failed and a good edit, a search with
/// a pattern, and a test that fails.
fn session(id: &str, cwd: &str, day: &str) -> String {
    let at = |s: u32| format!("{day}T12:00:{s:02}.000Z");
    let mut out = line(json!({"type":"session","version":3,"id":id,"timestamp":at(0),"cwd":cwd}));
    out += &line(
        json!({"type":"message","id":"u","timestamp":at(1),"message":{"role":"user","content":[{"type":"text","text":"fix the bug in the parser"}]}}),
    );
    let calls = [
        (
            "read",
            json!({"path":"src/a.rs"}),
            false,
            "file contents SECRET-BODY",
        ),
        ("read", json!({"path":"src/gone.rs"}), false, "deleted file"),
        (
            "grep",
            json!({"pattern":"api_key_pattern","path":"src"}),
            false,
            "src/a.rs:1:x",
        ),
        (
            "edit",
            json!({"path":"src/a.rs","edits":[]}),
            true,
            "Could not find the text to replace SECRET-ERROR",
        ),
        ("edit", json!({"path":"src/a.rs","edits":[]}), false, "ok"),
        (
            "bash",
            json!({"command":"cargo test --token=SECRET-ARG"}),
            false,
            "test result: FAILED. 0 passed; 1 failed",
        ),
    ];
    for (i, (tool, args, is_error, text)) in calls.iter().enumerate() {
        let n = 2 + 2 * i as u32;
        out += &line(
            json!({"type":"message","id":format!("a{i}"),"timestamp":at(n),
            "message":{"role":"assistant","model":"m","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":4},
            "content":[{"type":"toolCall","id":format!("t{i}"),"name":tool,"arguments":args}]}}),
        );
        out += &line(
            json!({"type":"message","id":format!("r{i}"),"timestamp":at(n + 1),
            "message":{"role":"toolResult","toolCallId":format!("t{i}"),"toolName":tool,"isError":is_error,
            "content":[{"type":"text","text":text}]}}),
        );
    }
    out
}

fn fp(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_fp"))
        .args(args)
        .output()
        .unwrap()
}

/// A repository with `src/a.rs` committed, and a database holding two sessions in it: one on
/// 2026-12-09 (in the window ending 2026-12-21) and one on 2026-06-01 (out of it).
fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = temp(name);
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
    std::fs::write(repo.join("src/b.rs"), "fn b() {}\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "init"]);
    let sessions = dir.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let cwd = repo.to_string_lossy().into_owned();
    std::fs::write(sessions.join("in.jsonl"), session("in", &cwd, "2026-12-09")).unwrap();
    std::fs::write(
        sessions.join("old.jsonl"),
        session("old", &cwd, "2026-06-01"),
    )
    .unwrap();
    let db = dir.join("fp.db");
    let mined = fp(&[
        "mine",
        "sessions",
        "--harness",
        "pi",
        "--into-db",
        "--db",
        db.to_str().unwrap(),
        sessions.to_str().unwrap(),
    ]);
    assert!(
        mined.status.success(),
        "{}",
        String::from_utf8_lossy(&mined.stderr)
    );
    (dir, repo, db)
}

fn export(repo: &Path, db: &Path, out: &Path, days: &str) -> std::process::Output {
    fp(&[
        "activity",
        "export",
        "--repo",
        repo.to_str().unwrap(),
        "--name",
        "demo",
        "--db",
        db.to_str().unwrap(),
        "--days",
        days,
        "--today",
        "2026-12-22",
        "-o",
        out.to_str().unwrap(),
    ])
}

#[test]
fn the_summary_holds_the_windows_counts_and_file_names_only() {
    let (dir, repo, db) = setup("fields");
    let out = dir.join("out");
    let ran = export(&repo, &db, &out, "90");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let text = std::fs::read_to_string(out.join("activity.json")).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();

    // The period: 90 days ending the day before today.
    assert_eq!(
        (
            v["from"].as_str(),
            v["to"].as_str(),
            v["generated"].as_str()
        ),
        (Some("2026-09-23"), Some("2026-12-21"), Some("2026-12-22"))
    );
    assert_eq!(
        (v["format"].as_str(), v["version"].as_u64()),
        (Some("fp-activity"), Some(1))
    );
    assert_eq!(v["repo"], "demo");
    assert_eq!(
        (v["sessions"].as_u64(), v["tasks"].as_u64()),
        (Some(1), Some(1))
    );

    // Only the window's session, only files in the current tree, one each.
    let files = v["files"].as_array().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["src/a.rs"], "{text}");
    let a = &files[0];
    assert_eq!(
        (
            a["reads"].as_u64(),
            a["edits"].as_u64(),
            a["failed_edits"].as_u64()
        ),
        (Some(1), Some(1), Some(1))
    );
    assert_eq!(
        (
            a["edited_in"].as_u64(),
            a["failed_checks"].as_u64(),
            a["tasks"].as_u64()
        ),
        (Some(1), Some(1), Some(1))
    );
    assert!(a["read_bytes"].as_u64().unwrap() > 0);

    // The allowlist: these keys and no others.
    let keys = |o: &Value| -> Vec<String> { o.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(
        keys(&v),
        [
            "files",
            "format",
            "from",
            "generated",
            "head",
            "repo",
            "sessions",
            "tasks",
            "to",
            "truncated",
            "version"
        ]
    );
    assert_eq!(
        keys(a),
        [
            "edited_in",
            "edits",
            "failed_checks",
            "failed_edits",
            "path",
            "read_bytes",
            "reads",
            "tasks"
        ]
    );
    // And no content, argument, pattern, error or session id got in.
    for secret in [
        "SECRET",
        "api_key_pattern",
        "fix the bug",
        "Could not find",
        "cargo",
        "gone.rs",
        "\"in\"",
        "old",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    // The manifest says what the file is.
    let m: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("activity.manifest.json")).unwrap())
            .unwrap();
    assert_eq!(m["package"], "fp-activity-demo");
    assert_eq!(m["version"], "2026-12-22");
    assert_eq!(m["bytes"].as_u64(), Some(text.len() as u64));
}

#[test]
fn a_window_without_activity_writes_nothing() {
    let (dir, repo, db) = setup("empty");
    let out = dir.join("out");
    // The two sessions are on 2026-12-09 and 2026-06-01: neither is in the 3 days before 2026-12-22.
    let ran = export(&repo, &db, &out, "3");
    assert!(ran.status.success());
    assert!(String::from_utf8_lossy(&ran.stdout).contains("nothing written"));
    assert!(!out.join("activity.json").exists());
}

#[test]
fn a_wider_window_counts_both_sessions() {
    let (dir, repo, db) = setup("wide");
    let out = dir.join("out");
    assert!(export(&repo, &db, &out, "365").status.success());
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("activity.json")).unwrap()).unwrap();
    assert_eq!(v["tasks"].as_u64(), Some(2));
    assert_eq!(v["files"][0]["reads"].as_u64(), Some(2));
}
