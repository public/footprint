//! A path or repository on the command line that isn't there: exit 2, naming it as given, and
//! nothing on standard output. Measured as an empty one it passed any limit.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A repository with `src/a.py` and two branches.
fn fixture(name: &str) -> PathBuf {
    let repo = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("missing-path-{name}"));
    let _ = std::fs::remove_dir_all(&repo);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/a.py"), "def f(a):\n    return a + 1\n").unwrap();
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "one"],
        &["branch", "one"],
        &["branch", "two"],
    ] {
        let status = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
    repo
}

fn fp(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", dir.with_extension("data"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn code(dir: &Path, args: &[&str]) -> Option<i32> {
    fp(dir, args).status.code()
}

/// `fp args` exits 2, says only that `named` isn't there, and prints nothing.
fn refused(dir: &Path, args: &[&str], named: &str) {
    let out = fp(dir, args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "fp {args:?}: {stderr}");
    assert_eq!(
        stderr,
        format!("fp: no file or directory {named}\n"),
        "fp {args:?}"
    );
    assert!(out.stdout.is_empty(), "fp {args:?}");
}

#[test]
fn the_overview_refuses_a_missing_path() {
    let repo = fixture("overview");
    refused(&repo, &["src/nope"], "src/nope");
    refused(&repo, &["src", "nope"], "nope");
    refused(&repo, &["src/a.py/nope"], "src/a.py/nope");
    refused(&repo, &["src/a.py/"], "src/a.py/");
    // Outside a repository as inside one.
    let plain = repo.with_extension("plain");
    std::fs::create_dir_all(&plain).unwrap();
    refused(&plain, &["nope"], "nope");
}

#[test]
fn the_json_overview_refuses_a_missing_path() {
    let repo = fixture("json");
    refused(&repo, &["--json", "src/nope"], "src/nope");
}

const LIMIT: [&str; 3] = ["check", "--max-file-tokens", "1"];

#[test]
fn check_refuses_a_missing_path() {
    let repo = fixture("check");
    refused(&repo, &[&LIMIT[..], &["src/nope"]].concat(), "src/nope");
    refused(&repo, &["check", "--findings", "all", "./nope"], "./nope");
}

#[test]
fn check_refuses_a_missing_path_beside_one_that_is_there() {
    let repo = fixture("beside");
    refused(
        &repo,
        &[&LIMIT[..], &["src", "src/nope"]].concat(),
        "src/nope",
    );
}

#[test]
fn mine_reads_refuses_a_missing_repository() {
    let repo = fixture("reads");
    refused(&repo, &["mine", "reads", "src/nope"], "src/nope");
    refused(&repo, &["mine", "reads", ".", "nope"], "nope");
}

#[test]
fn every_command_that_takes_a_path_or_repository_refuses_a_missing_one() {
    let repo = fixture("commands");
    std::fs::write(repo.join("empty.jsonl"), "").unwrap();
    for command in ["git", "join", "szz", "waste", "outcomes"] {
        refused(&repo, &["mine", command, "nope"], "nope");
    }
    for command in ["loops", "agents"] {
        refused(&repo, &["mine", command, "src/nope"], "src/nope");
        refused(&repo, &["mine", command, ".", "nope"], "nope");
    }
    let context = ["mine", "context", "--gold", "empty.jsonl"];
    refused(&repo, &[&context[..], &[".", "nope"]].concat(), "nope");
    refused(
        &repo,
        &["mine", "report", "empty.jsonl", "--repo", "nope"],
        "nope",
    );
    refused(
        &repo,
        &["activity", "export", "--repo", "nope", "-o", "out"],
        "nope",
    );
    refused(&repo, &["repeat-patterns", "nope"], "nope");
    refused(&repo, &["plan", "--root", "nope", "src/a.py"], "nope");
    refused(&repo, &["show", "--root", "nope", "src/a.py"], "nope");
    refused(
        &repo,
        &["couple", "one", "two", "--root", "src/nope"],
        "src/nope",
    );
    refused(&repo, &["install-hooks", "--root", "nope"], "nope");
    refused(&repo, &["calibrate", "--root", "nope", "--dry-run"], "nope");
    refused(&repo, &["validate", "--root", "nope"], "nope");
}

/// `fp review` is advice and always exits 0; what git's hooks run says nothing at all.
#[test]
fn review_names_a_missing_root_and_still_exits_0() {
    let repo = fixture("review");
    let out = fp(&repo, &["review", "--root", "nope"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "fp review: no file or directory nope\n"
    );
    assert!(out.stdout.is_empty());
    let hint = fp(&repo, &["review", "--hint", "--root", "nope"]);
    assert_eq!(hint.status.code(), Some(0));
    assert!(hint.stderr.is_empty() && hint.stdout.is_empty());
    let pickup = fp(&repo, &["plan", "--pickup", "--root", "nope"]);
    assert_eq!(pickup.status.code(), Some(0));
    assert!(pickup.stderr.is_empty() && pickup.stdout.is_empty());
}

#[test]
fn what_is_there_is_still_measured() {
    let repo = fixture("there");
    std::fs::create_dir_all(repo.join("empty")).unwrap();
    let limit = ["check", "--max-file-tokens", "1000"];
    for path in ["empty", "src/a.py", "src/../empty", "."] {
        assert_eq!(
            code(&repo, &[&limit[..], &[path]].concat()),
            Some(0),
            "{path}"
        );
    }
    assert_eq!(code(&repo, &["empty"]), Some(0));
}

#[cfg(unix)]
#[test]
fn a_link_counts_as_what_it_leads_to() {
    use std::os::unix::fs::symlink;
    let repo = fixture("links");
    std::fs::create_dir_all(repo.join("src/sub")).unwrap();
    symlink("src/sub", repo.join("into")).unwrap();
    symlink("nowhere", repo.join("dangling")).unwrap();
    symlink("loop", repo.join("loop")).unwrap();
    refused(&repo, &["dangling"], "dangling");
    refused(&repo, &["mine", "loops", "dangling"], "dangling");
    // `into/..` is `src` to the kernel.
    for path in ["into", "into/.."] {
        assert_eq!(code(&repo, &[path]), Some(0), "{path}");
    }
    // A link to itself leads nowhere either; the reason is the system's.
    let out = fp(&repo, &["loop"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stderr.starts_with(b"fp: loop: "));
    assert!(out.stdout.is_empty());
}
