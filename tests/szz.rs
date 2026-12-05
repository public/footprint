//! SZZ on a small history with a known fix-inducing change.

use std::path::Path;
use std::process::Command;

use footprint::mine::git::{Options, mine};
use footprint::mine::szz;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn commit(dir: &Path, path: &str, text: &str, message: &str, date: &str) {
    std::fs::write(dir.join(path), text).unwrap();
    git(dir, &["add", "-A"]);
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(["commit", "-q", "-m", message])
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

fn head(dir: &Path) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn a_fix_blames_the_change_that_wrote_its_lines() {
    let dir = std::env::temp_dir().join(format!("fp-szz-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    commit(
        &dir,
        "a.py",
        "def f():\n    return 1\n",
        "feat: f",
        "2026-01-01T00:00:00Z",
    );
    commit(
        &dir,
        "a.py",
        "def f():\n    return 1\n\n\ndef g():\n    return f() + 1\n",
        "feat: g",
        "2026-01-02T00:00:00Z",
    );
    let inducing = head(&dir);
    // A comment-only change and a docs change blame nothing.
    commit(
        &dir,
        "a.py",
        "def f():\n    return 1\n\n\ndef g():\n    # adds one\n    return f() + 1\n",
        "docs: explain g",
        "2026-01-03T00:00:00Z",
    );
    commit(
        &dir,
        "a.py",
        "def f():\n    return 1\n\n\ndef g():\n    # adds one\n    return f() + 2\n",
        "fix: g adds two",
        "2026-01-04T00:00:00Z",
    );
    let fix = head(&dir);
    commit(&dir, "b.py", "X = 1\n", "feat: b", "2026-01-20T00:00:00Z");

    let commits = mine(
        &dir,
        &Options {
            max_files: 50,
            exclude: Vec::new(),
            log_args: Vec::new(),
        },
    )
    .unwrap();
    let found = szz::mine(&dir, &commits, |_, _| {}).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let i = &found[0];
    assert_eq!(
        (i.fix.as_str(), i.inducing.as_str()),
        (fix.as_str(), inducing.as_str())
    );
    assert_eq!((i.path.as_str(), i.lines, i.most_recent), ("a.py", 1, true));
    assert_eq!(i.fix_time - i.inducing_time, 2 * 86_400);
}
