//! Failed Read and Edit tool calls give the miner and the hook the same activity counts.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use footprint::events::{Event, parse};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn activity(events: &[Event]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for e in events {
        let key = match e {
            Event::Read { path, via, .. } => format!("read {path} {via}"),
            Event::Edit {
                path,
                via,
                failed,
                error,
                ..
            } => format!("edit {path} {via} failed={failed} error={error:?}"),
            Event::Search { path, via, .. } => {
                format!("search {} {via}", path.as_deref().unwrap_or(""))
            }
            Event::Run { program, .. } => format!("run {program}"),
            Event::Check {
                check,
                program,
                passed,
                ..
            } => format!("check {check} {program} passed={passed}"),
            _ => continue,
        };
        *counts.entry(key).or_default() += 1;
    }
    counts
}

/// Mine a fixture transcript and hook the equivalent calls; return both activity counts.
fn compare(name: &str, transcript: &str, harness: Option<&str>) {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "failed-tools-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("src/a.rs"), "f();\n").unwrap();
    std::fs::write(repo.join("src/b.rs"), "missing\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);

    let events = base.join("events");
    let fp = env!("CARGO_BIN_EXE_fp");
    for line in include_str!("../fixtures/hook/failed-tools.jsonl").lines() {
        let payload = line.replace("/work/repo", &repo.to_string_lossy());
        let mut child = Command::new(fp)
            .args(["hook", "--dir", events.to_str().unwrap()])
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
    let conn = footprint::db::open(
        &events.join("footprint.db"),
        std::time::Duration::from_secs(5),
    )
    .unwrap();
    let hooked = footprint::db::export(&conn, Some("s1"), Some("hook")).unwrap();

    let path = base.join(format!("{name}.jsonl"));
    std::fs::write(
        &path,
        transcript.replace("/work/repo", &repo.to_string_lossy()),
    )
    .unwrap();
    let mut cmd = Command::new(fp);
    cmd.args(["mine", "sessions"]);
    if let Some(h) = harness {
        cmd.args(["--harness", h]);
    }
    let out = cmd
        .arg(&path)
        .env("XDG_DATA_HOME", base.join("xdg"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mined = parse(&String::from_utf8_lossy(&out.stdout)).unwrap();
    let _ = std::fs::remove_dir_all(&base);

    let want = BTreeMap::from([
        ("edit src/a.rs Edit failed=false error=None".to_owned(), 1),
        (
            "edit src/b.rs Edit failed=true error=Some(\"old_string not found\")".to_owned(),
            1,
        ),
        ("read src/a.rs Read".to_owned(), 1),
    ]);
    assert_eq!(activity(&hooked), want, "{name} hook");
    assert_eq!(activity(&mined), want, "{name} miner");
}

#[test]
fn claude_failed_reads_and_edits_match_the_hook() {
    compare(
        "claude",
        include_str!("../fixtures/claude/failed-tools.jsonl"),
        None,
    );
}

#[test]
fn pi_failed_reads_and_edits_match_the_hook() {
    compare(
        "pi",
        include_str!("../fixtures/pi/failed-tools.jsonl"),
        Some("pi"),
    );
}
