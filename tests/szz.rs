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
    let found = szz::mine(&dir, &commits, |_, _| {}).unwrap().inducing;
    assert_eq!(found.len(), 1, "{found:?}");
    let i = &found[0];
    assert_eq!(
        (i.fix.as_str(), i.inducing.as_str()),
        (fix.as_str(), inducing.as_str())
    );
    assert_eq!((i.path.as_str(), i.lines, i.most_recent), ("a.py", 1, true));
    assert_eq!(i.fix_time - i.inducing_time, 2 * 86_400);
}

/// `fp mine szz` on `repo`, run in `from`: its rows' files, its output, what it said on stderr.
fn cli(from: &Path, repo: &str) -> (Vec<String>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(from)
        .args(["mine", "szz", repo])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let paths = stdout
        .lines()
        .map(|l| serde_json::from_str::<szz::Inducing>(l).unwrap().path)
        .collect();
    (paths, stdout, stderr)
}

/// A repository with one commit adding `files` and one, a fix, changing each.
fn fixed(name: &str, files: &[&str], settings: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-szz-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    std::fs::write(dir.join("footprint.toml"), settings).unwrap();
    for f in files {
        std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        std::fs::write(dir.join(f), "def f():\n    return 1\n").unwrap();
    }
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "feat: f"]);
    for f in files {
        std::fs::write(dir.join(f), "def f():\n    return 2\n").unwrap();
    }
    git(&dir, &["commit", "-q", "-a", "-m", "fix: f returned 1"]);
    dir
}

#[test]
fn from_a_subdirectory_it_covers_the_repository_as_from_the_root() {
    // `checks/` is test code by the root's footprint.toml alone, so blames nothing.
    let dir = fixed(
        "sub",
        &["checks/b.py", "other/c.py", "sub/a.py"],
        "[tests]\ndirs = [\"checks\"]\n",
    );
    let (paths, root, _) = cli(&dir, ".");
    let (_, by_name, _) = cli(&dir, "sub");
    let (_, within, _) = cli(&dir.join("sub"), ".");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(paths, ["other/c.py", "sub/a.py"]);
    assert_eq!(by_name, root);
    assert_eq!(within, root);
}

#[test]
fn a_file_git_cannot_blame_is_counted_on_stderr() {
    let dir = fixed("fails", &["a.py", "b.py"], "");
    // `git blame` stops where this names a file that isn't there.
    git(&dir, &["config", "blame.ignoreRevsFile", "no-such-file"]);
    let (paths, _, stderr) = cli(&dir, ".");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(paths.is_empty(), "{paths:?}");
    assert!(
        stderr.contains("git failed on 2 changed file(s)"),
        "{stderr}"
    );
    assert!(stderr.contains("no-such-file"), "{stderr}");
}

#[test]
fn a_file_the_fix_deleted_is_no_failure() {
    let dir = fixed("deleted", &["a.py", "b.py"], "");
    std::fs::remove_file(dir.join("a.py")).unwrap();
    std::fs::write(dir.join("b.py"), "def f():\n    return 3\n").unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "fix: a is gone"]);
    let (paths, _, stderr) = cli(&dir, ".");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(paths.len(), 3, "{paths:?}");
    assert!(!stderr.contains("git failed"), "{stderr}");
}

/// A bare repository has no `.git`, and a link into a repository says nothing of it by its
/// spelling: neither is taken for a repository around the path given.
#[test]
fn a_bare_repository_or_a_link_into_another_is_not_the_repository_around_it() {
    let other = fixed("other", &["sub/a.py"], "");
    let dir = std::env::temp_dir().join(format!("fp-szz-around-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let around = dir.join("around");
    std::fs::create_dir_all(&around).unwrap();
    git(&around, &["init", "-q"]);
    // Read by mistake, these settings make `sub/` test code, which blames nothing.
    commit(
        &around,
        "footprint.toml",
        "[tests]\ndirs = [\"sub\"]\n",
        "feat: settings",
        "2026-01-01T00:00:00Z",
    );
    let from = other.to_str().unwrap();
    git(&dir, &["clone", "-q", "--bare", from, "beside.git"]);
    git(&around, &["clone", "-q", "--bare", from, "inside.git"]);
    let symlink = std::os::unix::fs::symlink::<std::path::PathBuf, std::path::PathBuf>;
    symlink(other.join("sub"), around.join("link")).unwrap();
    symlink(other.join("sub"), dir.join("outlink")).unwrap();
    for (from, repo) in [
        (&around, "../beside.git"),
        (&around, "inside.git"),
        (&around, "link"),
        (&dir, "outlink"),
    ] {
        let (paths, _, stderr) = cli(from, repo);
        assert_eq!(paths, ["sub/a.py"], "{repo}: {stderr}");
        assert!(!stderr.contains("git failed"), "{repo}: {stderr}");
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

#[test]
fn a_file_the_fix_made_a_directory_is_no_failure() {
    let dir = fixed("made-dir", &["a.py", "b.py"], "");
    std::fs::remove_file(dir.join("a.py")).unwrap();
    std::fs::create_dir(dir.join("a.py")).unwrap();
    std::fs::write(dir.join("a.py/c.py"), "X = [2, 3]\n").unwrap();
    std::fs::write(dir.join("b.py"), "def f():\n    return 3\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "fix: a is a package"]);
    let (paths, _, stderr) = cli(&dir, ".");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(paths.len(), 3, "{paths:?}");
    assert!(!stderr.contains("git failed"), "{stderr}");
}

#[test]
fn a_removed_line_beginning_with_dashes_is_a_line_like_the_others() {
    let dir = std::env::temp_dir().join(format!("fp-szz-dashes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    let steps = [
        ("def f(a):\n    return (a\n--a\n", "feat: f"),
        (
            "def f(a):\n    return (a\n--a\n    + 1)\n",
            "feat: one more",
        ),
        ("def f(a):\n    return a\n", "fix: f returns a"),
    ];
    let mut commits = Vec::new();
    for (day, (text, message)) in steps.iter().enumerate() {
        let date = format!("2026-01-0{}T00:00:00Z", day + 1);
        commit(&dir, "a.py", text, message, &date);
        commits.push(head(&dir));
    }
    let (_, stdout, stderr) = cli(&dir, ".");
    let _ = std::fs::remove_dir_all(&dir);
    let mut rows: Vec<(String, usize)> = stdout
        .lines()
        .map(|l| serde_json::from_str::<szz::Inducing>(l).unwrap())
        .map(|i| (i.inducing, i.lines))
        .collect();
    let mut expected = vec![(commits[0].clone(), 2), (commits[1].clone(), 1)];
    rows.sort();
    expected.sort();
    assert_eq!(rows, expected, "{stderr}");
}

#[test]
fn of_what_git_said_only_the_first_line_is_shown() {
    let dir = fixed("first-line", &["a.py"], "");
    // A textconv command that isn't there makes `git diff` fail with two lines.
    std::fs::write(dir.join(".git/info/attributes"), "*.py diff=broken\n").unwrap();
    git(&dir, &["config", "diff.broken.textconv", "no-such-command"]);
    let (_, _, stderr) = cli(&dir, ".");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(stderr.contains("no-such-command"), "{stderr}");
    assert!(!stderr.contains("unable to read files"), "{stderr}");
}

/// Either would put unchanged lines into a `-U0` diff, between two changes near each other.
#[test]
fn a_users_wish_for_context_in_diffs_moves_no_blame() {
    let dir = std::env::temp_dir().join(format!("fp-szz-context-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    let steps = [
        ("a = 1\nb = 1\nc = 1\nd = 1\n", "feat: one"),
        ("a = 1\nb = 1\nc = 1\nd = 2\n", "feat: two"),
        ("a = 9\nb = 1\nc = 1\nd = 9\n", "fix: a and d"),
    ];
    let mut commits = Vec::new();
    for (day, (text, message)) in steps.iter().enumerate() {
        let date = format!("2026-01-0{}T00:00:00Z", day + 1);
        commit(&dir, "a.py", text, message, &date);
        commits.push(head(&dir));
    }
    let mut expected = vec![(commits[0].clone(), 1), (commits[1].clone(), 1)];
    expected.sort();
    let rows = |env: &[(&str, &str)]| {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .envs(env.iter().copied())
            .current_dir(&dir)
            .args(["mine", "szz", "."])
            .output()
            .unwrap();
        let mut rows: Vec<(String, usize)> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| serde_json::from_str::<szz::Inducing>(l).unwrap())
            .map(|i| (i.inducing, i.lines))
            .collect();
        rows.sort();
        rows
    };
    let by_environment = rows(&[("GIT_DIFF_OPTS", "--unified=3")]);
    git(&dir, &["config", "diff.interHunkContext", "3"]);
    let by_setting = rows(&[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(by_environment, expected, "GIT_DIFF_OPTS");
    assert_eq!(by_setting, expected, "diff.interHunkContext");
}
