//! `fp mine sessions --harness pi`, and the overview reading what it stored.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const SESSION: &str = include_str!("../fixtures/pi/session.jsonl");

fn git(dir: &Path) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-pi-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The fixture's session in `repo`, with the `src/convert.py` read made large enough that
/// the overview names the file read-heavy.
fn transcript(dir: &Path, repo: &Path) -> PathBuf {
    let mut lines: Vec<Value> = SESSION
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    for line in &mut lines {
        if line.pointer("/message/toolCallId").and_then(Value::as_str)
            == Some("call_37874c55cde1accfb7ecc675")
        {
            line["message"]["content"][0]["text"] = Value::String("x".repeat(40_000));
        }
    }
    let text: Vec<String> = lines.iter().map(Value::to_string).collect();
    let path = dir.join("session.jsonl");
    std::fs::write(&path, text.join("\n") + "\n").unwrap();
    // The cache and database are the test's, not the fixture's repository's.
    std::fs::write(repo.join(".gitignore"), ".fp-data/\n").unwrap();
    path
}

#[test]
fn mine_harness_pi_stores_sessions_the_plain_overview_reads() {
    let dir = temp("overview");
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo);
    std::fs::write(
        repo.join("src/convert.py"),
        "def to_kelvin(celsius):\n    return celsius + 273.15\n",
    )
    .unwrap();
    let transcript = transcript(&dir, &repo);
    for args in [&["add", "-A"][..], &["commit", "-q", "-m", "initial"][..]] {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }
    let xdg = dir.join("xdg");
    let fp = env!("CARGO_BIN_EXE_fp");
    let map = format!("/work/demo={}", repo.display());

    let mined = Command::new(fp)
        .env("XDG_DATA_HOME", &xdg)
        .current_dir(&repo)
        .args([
            "mine",
            "sessions",
            transcript.to_str().unwrap(),
            "--harness",
            "pi",
            "--map-path",
            &map,
            "--into-db",
        ])
        .output()
        .unwrap();
    assert!(
        mined.status.success(),
        "{}",
        String::from_utf8_lossy(&mined.stderr)
    );
    assert!(
        String::from_utf8_lossy(&mined.stderr).contains("stored 1 session"),
        "{}",
        String::from_utf8_lossy(&mined.stderr)
    );

    let overview = Command::new(fp)
        .env("XDG_DATA_HOME", &xdg)
        .current_dir(&repo)
        .args(["--json"])
        .output()
        .unwrap();
    assert!(
        overview.status.success(),
        "{}",
        String::from_utf8_lossy(&overview.stderr)
    );
    let v: Value = serde_json::from_slice(&overview.stdout).unwrap();
    assert_eq!(v["measured"]["agent_sessions"], 1);
    assert_eq!(v["measured"]["agent_tasks"], 1);
    let read = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "read_heavy" && f["path"] == "src/convert.py")
        .unwrap_or_else(|| panic!("no read_heavy finding: {}", v["findings"]));
    assert_eq!(read["source"], "agents");
    assert_eq!(read["evidence"]["reads"], 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mine_harness_pi_prints_provider_qualified_model_and_cost() {
    let dir = temp("cost");
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
    let fixture = dir.join("session.jsonl");
    let text = include_str!("../fixtures/pi/opencode-go-cost.jsonl")
        .replace("/work/repo", &repo.to_string_lossy());
    std::fs::write(&fixture, format!("{text}\n")).unwrap();
    let fp = env!("CARGO_BIN_EXE_fp");
    let mined = Command::new(fp)
        .current_dir(&repo)
        .args([
            "mine",
            "sessions",
            fixture.to_str().unwrap(),
            "--harness",
            "pi",
        ])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        mined.status.success(),
        "{}",
        String::from_utf8_lossy(&mined.stderr)
    );
    let events: Vec<Value> = String::from_utf8_lossy(&mined.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let session = events.iter().find(|e| e["kind"] == "session").unwrap();
    assert_eq!(session["harness"], "pi");
    assert_eq!(session["model"], "opencode-go/deepseek-v4.1-flash");
    let tokens: Vec<&Value> = events.iter().filter(|e| e["kind"] == "tokens").collect();
    assert_eq!(tokens.len(), 3);
    assert!(
        tokens
            .iter()
            .all(|t| t["model"] == "opencode-go/deepseek-v4.1-flash")
    );
    assert_eq!(tokens[0]["cost"], 0.0123);
    assert_eq!(tokens[0]["cost_from_provider"], true);
    assert_eq!(tokens[1]["cost"], 0.004);
    assert_eq!(tokens[1]["cost_from_provider"], false);
    assert!(tokens[2].get("cost").is_none());
    assert!(tokens[2].get("cost_from_provider").is_none());
    assert!(events.iter().any(|e| e["kind"] == "edit"));
}

#[test]
fn mine_harness_pi_stores_cost_in_the_db_and_exports_it() {
    let dir = temp("cost-db");
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
    let fixture = dir.join("session.jsonl");
    let text = include_str!("../fixtures/pi/opencode-go-cost.jsonl")
        .replace("/work/repo", &repo.to_string_lossy());
    std::fs::write(&fixture, format!("{text}\n")).unwrap();
    let db = dir.join("activity.db");
    let fp = env!("CARGO_BIN_EXE_fp");
    let mined = Command::new(fp)
        .current_dir(&repo)
        .args([
            "mine",
            "sessions",
            fixture.to_str().unwrap(),
            "--harness",
            "pi",
            "--into-db",
            "--db",
        ])
        .arg(&db)
        .output()
        .unwrap();
    assert!(
        mined.status.success(),
        "{}",
        String::from_utf8_lossy(&mined.stderr)
    );
    assert!(
        String::from_utf8_lossy(&mined.stderr).contains("stored 1 session"),
        "{}",
        String::from_utf8_lossy(&mined.stderr)
    );
    let exported = Command::new(fp)
        .args(["db", "export", "--source", "transcript", "--db"])
        .arg(&db)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let events: Vec<Value> = String::from_utf8_lossy(&exported.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let tokens: Vec<&Value> = events.iter().filter(|e| e["kind"] == "tokens").collect();
    assert_eq!(tokens.len(), 3);
    assert_eq!(tokens[0]["cost"], 0.0123);
    assert_eq!(tokens[0]["cost_from_provider"], true);
    assert_eq!(tokens[1]["cost"], 0.004);
    assert_eq!(tokens[1]["cost_from_provider"], false);
    assert!(tokens[2].get("cost").is_none());
    assert!(tokens[2].get("cost_from_provider").is_none());
}
