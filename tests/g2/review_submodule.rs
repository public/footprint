//! A submodule's pointer is no file: a change that adds, moves or removes one is reviewed like
//! any other, the pointer left out of what is measured (`fp review --json` once failed with
//! "git show BASE:sm: fatal: bad object" or "its changed version can't be read").

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

const BASE: &str = "def f(a):\n    return a\n";
const EDITED: &str =
    "def f(a):\n    return a\n\n\ndef g(a, b):\n    if a:\n        return b\n    return a\n";

/// The paths a pointer is tried at: a bare name, a code file's, and two with a glob character in
/// them (`git show REV:lib*.py` of a path that isn't there prints nothing and succeeds).
const NAMES: [&str; 4] = ["sm", "lib.py", "lib*.py", "sub[1].py"];

/// A name for a directory made from a path's letters.
fn slug(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>()
        + &format!("{:x}", name.bytes().map(u32::from).sum::<u32>())
}

/// A directory of its own with the repository `sub` (two commits of `x.py`) in it.
fn world(name: &str) -> (PathBuf, PathBuf) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("review-submodule-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    let sub = root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "main"]);
    std::fs::write(sub.join("x.py"), "def s(a):\n    return a\n").unwrap();
    git(&sub, &["add", "."]);
    git(&sub, &["commit", "-q", "-m", "s1"]);
    std::fs::write(sub.join("x.py"), "def s(a):\n    return a + 1\n").unwrap();
    git(&sub, &["commit", "-q", "-am", "s2"]);
    (root, sub)
}

/// Removes a test's scratch folder at the end, also when an assertion fails.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A repository `par` with `a.py` committed.
fn parent(root: &Path) -> PathBuf {
    let par = root.join("par");
    std::fs::create_dir_all(&par).unwrap();
    git(&par, &["init", "-q", "-b", "main"]);
    std::fs::write(par.join("a.py"), BASE).unwrap();
    git(&par, &["add", "."]);
    git(&par, &["commit", "-q", "-m", "base"]);
    par
}

/// (exit code, stdout, stderr) of `fp review ARGS`.
fn review(repo: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .env("FP_CACHE_DIR", "off")
        .current_dir(repo)
        .arg("review")
        .args(args)
        .arg("--no-agents")
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The change measures of the repository's change as `--staged` and as `--base HEAD` say it,
/// each with nothing on stderr; text and `--hint` say nothing on stderr either.
fn measures(repo: &Path, what: &str) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for args in [
        &["--staged", "--json"][..],
        &["--base", "HEAD", "--json"],
        &["--staged"],
        &["--staged", "--hint"],
        &["--base", "HEAD"],
    ] {
        let (code, stdout, stderr) = review(repo, args);
        assert_eq!(code, Some(0), "{what} {args:?}: {stderr}");
        assert_eq!(stderr, "", "{what} {args:?}");
        if args.contains(&"--json") {
            let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
            assert!(v["change_measures"].is_object(), "{what} {args:?}: {v}");
            out.push(v["change_measures"].clone());
        }
    }
    out
}

/// What the change measures say about editing `a.py` alone.
fn plain_edit() -> Vec<serde_json::Value> {
    let (root, _) = world("plain");
    let par = parent(&root);
    std::fs::write(par.join("a.py"), EDITED).unwrap();
    git(&par, &["add", "."]);
    measures(&par, "no submodule")
}

#[test]
fn a_submodule_pointer_added_moved_or_removed_is_left_out_like_a_link() {
    let want = plain_edit();
    // The pointer's path as a bare name (a script's), with a code file's extension, and with a
    // glob character in it.
    for name in NAMES {
        for checked_out in [true, false] {
            let (root, sub) = world(&format!("{}-{checked_out}", slug(name)));
            let par = parent(&root);
            let s1 = git(&sub, &["rev-parse", "HEAD~1"]);
            let s2 = git(&sub, &["rev-parse", "HEAD"]);
            let tag = |what: &str| format!("{name} (checked out: {checked_out}): {what}");
            let edit = || {
                std::fs::write(par.join("a.py"), EDITED).unwrap();
            };
            let uncheck = || {
                if !checked_out {
                    git(&par, &["submodule", "deinit", "-f", name]);
                }
            };
            // Added.
            git(&par, &["submodule", "add", "-q", "../sub", name]);
            git(&par.join(name), &["checkout", "-q", &s1]);
            git(&par, &["add", "."]);
            edit();
            git(&par, &["add", "."]);
            uncheck();
            assert_eq!(measures(&par, &tag("added")), want, "{}", tag("added"));
            git(&par, &["commit", "-q", "-m", "add"]);
            // Moved.
            if checked_out {
                git(&par.join(name), &["checkout", "-q", &s2]);
                git(&par, &["add", name]);
                assert_eq!(
                    measures(&par, &tag("moved")),
                    plain_edit_none(),
                    "{}",
                    tag("moved")
                );
                git(&par, &["commit", "-q", "-m", "move"]);
            }
            // Removed.
            git(&par, &["rm", "-q", "-f", name]);
            assert_eq!(
                measures(&par, &tag("removed")),
                plain_edit_none(),
                "{}",
                tag("removed")
            );
        }
    }
}

/// What the change measures say when no code file changed.
fn plain_edit_none() -> Vec<serde_json::Value> {
    let (root, _) = world("none");
    let par = parent(&root);
    std::fs::write(par.join("note.txt"), "x\n").unwrap();
    git(&par, &["add", "."]);
    measures(&par, "no change")
}

/// What the change measures say about the file `name` (`def k`) removed, or made.
fn file_change(name: &str, removed: bool) -> Vec<serde_json::Value> {
    let (root, _) = world(&format!("ref-{}-{removed}", slug(name)));
    let par = parent(&root);
    std::fs::write(par.join(name), "def k():\n    return 1\n").unwrap();
    git(&par, &["add", "."]);
    if removed {
        git(&par, &["commit", "-q", "-m", "a file"]);
        git(&par, &["rm", "-q", "-f", name]);
    }
    measures(&par, &format!("{name} removed: {removed}"))
}

#[test]
fn a_file_that_became_a_submodule_and_the_reverse_count_as_removed_and_added() {
    for name in NAMES {
        let (root, sub) = world(&format!("swap-{}", slug(name)));
        let par = parent(&root);
        let s1 = git(&sub, &["rev-parse", "HEAD~1"]);
        std::fs::write(par.join(name), "def k():\n    return 1\n").unwrap();
        git(&par, &["add", "."]);
        git(&par, &["commit", "-q", "-m", "a file"]);
        // The file becomes a submodule: its side is removed.
        git(&par, &["rm", "-q", "-f", name]);
        git(&par, &["submodule", "add", "-q", "../sub", name]);
        git(&par.join(name), &["checkout", "-q", &s1]);
        git(&par, &["add", "."]);
        let to_submodule = measures(&par, &format!("{name}: file to submodule"));
        assert_eq!(to_submodule, file_change(name, true), "{name}: removed");
        git(&par, &["commit", "-q", "-m", "submodule"]);
        // And back: its side is added.
        git(&par, &["rm", "-q", "-f", name]);
        let _ = std::fs::remove_dir_all(par.join(".git/modules"));
        std::fs::write(par.join(name), "def k():\n    return 1\n").unwrap();
        git(&par, &["add", "."]);
        let to_file = measures(&par, &format!("{name}: submodule to file"));
        assert_eq!(to_file, file_change(name, false), "{name}: added");
    }
}

/// A function long enough for a copy of it to count as a clone.
fn long_body(tag: &str) -> String {
    format!(
        "def {tag}(items, limit):
    total = 0
    for item in items:
        if item.kind == limit and item.size > limit:
            total += item.size
        else:
            total -= helper(item, limit)
    if total > limit:
        raise ValueError(total)
    for extra in items:
        if extra.flag:
            total = scale(total, extra)
    return total
"
    )
}

#[test]
fn a_file_named_with_a_glob_character_is_measured_as_the_file_it_is() {
    // `a*.py` is new, and `a!.py` (which the pattern `a*.py` would match, and which sorts
    // first) is a symlink: `a*.py` is a file all the same, a copy of what `a.py` has.
    let measure = |name: &str| -> serde_json::Value {
        let (root, _) = world(&format!("glob-file-{}", slug(name)));
        let par = parent(&root);
        std::fs::write(par.join("a.py"), long_body("f")).unwrap();
        git(&par, &["add", "."]);
        git(&par, &["commit", "-q", "-m", "long"]);
        std::os::unix::fs::symlink("a.py", par.join("a!.py")).unwrap();
        std::fs::write(par.join(name), long_body("g")).unwrap();
        git(&par, &["add", "."]);
        let m = measures(&par, name);
        assert_eq!(m[0], m[1], "{name}: staged and against HEAD");
        m[0].clone()
    };
    let (glob, plain) = (measure("a*.py"), measure("ab.py"));
    assert!(glob["clone_pairs_added"].as_u64() > Some(0), "{glob}");
    assert_eq!(glob["clone_pairs_added"], plain["clone_pairs_added"]);
    assert_eq!(glob["clones_added"], plain["clones_added"]);
}

#[test]
fn a_file_the_base_has_that_git_cannot_read_is_still_an_error() {
    let (root, _) = world("lost");
    let par = parent(&root);
    git(&par, &["submodule", "add", "-q", "../sub", "sm"]);
    git(&par, &["commit", "-q", "-m", "sm"]);
    let sha = git(&par, &["rev-parse", "HEAD:a.py"]);
    std::fs::remove_file(par.join(".git/objects").join(&sha[..2]).join(&sha[2..])).unwrap();
    std::fs::write(par.join("a.py"), EDITED).unwrap();
    let (code, _, stderr) = review(&par, &["--base", "HEAD", "--json", "--no-history"]);
    assert_eq!(code, Some(0));
    // (The error is git diff's, which reads the blob first and names the blob.)
    assert!(
        !stderr.is_empty(),
        "an unreadable file is not \"not there\""
    );
}

/// A base object git has lost is an error in the change measures for a code file and for both
/// kinds of packaging file (metadata and a bare script), not a new file or "not there". The
/// `.gitattributes` `-diff` lets the guidance diff succeed, so the error is the base-object
/// one.
#[test]
fn a_lost_base_object_is_an_error_for_a_code_file_and_packaging_files() {
    for (name, base, edited) in [
        ("a.py", BASE, EDITED),
        ("setup.cfg", "proxy = 1\n", "proxy = 2\n"),
        ("script", "#!/bin/sh\necho hi\n", "#!/bin/sh\necho bye\n"),
    ] {
        let (root, _) = world(&format!("lost-change-{}", slug(name)));
        let par = root.join("par");
        std::fs::create_dir_all(&par).unwrap();
        git(&par, &["init", "-q", "-b", "main"]);
        std::fs::write(par.join(name), base).unwrap();
        std::fs::write(par.join(".gitattributes"), format!("{name} -diff\n")).unwrap();
        git(&par, &["add", "."]);
        git(&par, &["commit", "-q", "-m", "base"]);
        let sha = git(&par, &["rev-parse", &format!("HEAD:{name}")]);
        std::fs::remove_file(par.join(".git/objects").join(&sha[..2]).join(&sha[2..])).unwrap();
        std::fs::write(par.join(name), edited).unwrap();
        git(&par, &["add", name]);
        let (code, stdout, stderr) = review(&par, &["--staged", "--json", "--no-history"]);
        assert_eq!(code, Some(0), "{name}: {stderr}");
        assert_eq!(
            stderr,
            format!(
                "fp review: change measures: {name} at HEAD: git cat-file blob HEAD:{name}: fatal: git cat-file HEAD:{name}: bad file\n"
            ),
            "{name}"
        );
        let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert!(v.get("change_measures").is_none(), "{name}: {v}");
    }
}

/// A changed name that isn't UTF-8 is not read as a code file (as before: git knows its
/// object but there is no UTF-8 path fp can ask the file system for).
#[cfg(unix)]
#[test]
fn a_changed_name_that_is_not_utf8_is_left_out() {
    use std::os::unix::ffi::OsStrExt;
    let (root, _) = world("non-utf8");
    let _scratch = Scratch(root.clone());
    let par = parent(&root);
    let odd = std::ffi::OsStr::from_bytes(b"bad\xff.py");
    std::fs::write(par.join(odd), "x = 1\n").unwrap();
    git(&par, &["add", "-A"]);
    git(&par, &["commit", "-q", "-m", "odd"]);
    std::fs::write(par.join("a.py"), EDITED).unwrap();
    std::fs::write(par.join(odd), "x = 2\n").unwrap();
    git(&par, &["add", "-A"]);
    let (code, stdout, stderr) = review(&par, &["--staged", "--json", "--no-history"]);
    assert_eq!(code, Some(0));
    assert_eq!(stderr, "");
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["files"], serde_json::json!(["a.py"]));
    assert_eq!(v["code_files"], 1);
}

/// A valid UTF-8 path and an invalid-byte path whose lossy spelling is the same do not
/// collapse into one file: the valid one stays a changed code file (both sides read by its
/// real UTF-8 name, as before).
#[cfg(unix)]
fn check_lossy_files(par: &Path, args: &[&str]) {
    let (code, stdout, stderr) = review(par, args);
    assert_eq!(code, Some(0), "{args:?}: {stderr}");
    assert_eq!(stderr, "", "{args:?}");
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["files"], serde_json::json!(["a.py", "bad\u{fffd}.py"]));
    assert_eq!(v["code_files"], 2);
}

#[cfg(unix)]
fn lossy_base(
    name: &str,
) -> (
    PathBuf,
    &'static std::ffi::OsStr,
    &'static std::ffi::OsStr,
    Scratch,
) {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let valid = OsStr::from_bytes(b"bad\xef\xbf\xbd.py");
    let invalid = OsStr::from_bytes(b"bad\xff.py");
    let (root, _) = world(name);
    let scratch = Scratch(root.clone());
    let par = parent(&root);
    std::fs::write(par.join(valid), "x = 1\n").unwrap();
    std::fs::write(par.join(invalid), "x = 1\n").unwrap();
    git(&par, &["add", "-A"]);
    git(&par, &["commit", "-q", "-m", "names"]);
    std::fs::write(par.join("a.py"), EDITED).unwrap();
    std::fs::write(par.join(valid), "x = 2\n").unwrap();
    std::fs::write(par.join(invalid), "x = 2\n").unwrap();
    (par, valid, invalid, scratch)
}

#[cfg(unix)]
#[test]
fn a_valid_utf8_name_wins_over_an_invalid_one_when_staged() {
    let (par, _, _, _scratch) = lossy_base("lossy-staged");
    git(&par, &["add", "-A"]);
    check_lossy_files(&par, &["--staged", "--json", "--no-history"]);
}

#[cfg(unix)]
#[test]
fn a_valid_utf8_name_wins_over_an_invalid_one_in_the_working_tree() {
    let (par, _, _, _scratch) = lossy_base("lossy-working");
    check_lossy_files(&par, &["--base", "HEAD", "--json", "--no-history"]);
}

/// An invalid tracked path changed in the working tree, and a valid untracked file with its
/// lossy name: the untracked file is the one the working tree has and is kept.
#[cfg(unix)]
#[test]
fn a_valid_untracked_name_wins_over_an_invalid_tracked_one() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let valid = OsStr::from_bytes(b"bad\xef\xbf\xbd.py");
    let invalid = OsStr::from_bytes(b"bad\xff.py");
    let (root, _) = world("lossy-untracked");
    let _scratch = Scratch(root.clone());
    let par = parent(&root);
    std::fs::write(par.join(invalid), "x = 1\n").unwrap();
    git(&par, &["add", "-A"]);
    git(&par, &["commit", "-q", "-m", "tracked odd"]);
    std::fs::write(par.join("a.py"), EDITED).unwrap();
    std::fs::write(par.join(invalid), "x = 2\n").unwrap();
    std::fs::write(par.join(valid), "def z():\n    return 2\n").unwrap();
    check_lossy_files(&par, &["--base", "HEAD", "--json", "--no-history"]);
}

/// An unchanged valid tracked path and an untracked invalid-byte path with its lossy name:
/// the untracked path is not UTF-8, so it is not read as the unchanged tracked file.
#[cfg(unix)]
#[test]
fn an_invalid_untracked_name_does_not_make_an_unchanged_file_changed() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let valid = OsStr::from_bytes(b"bad\xef\xbf\xbd.py");
    let invalid = OsStr::from_bytes(b"bad\xff.py");
    let (root, _) = world("lossy-untracked-invalid");
    let _scratch = Scratch(root.clone());
    let par = parent(&root);
    std::fs::write(par.join(valid), "x = 1\n").unwrap();
    git(&par, &["add", "-A"]);
    git(&par, &["commit", "-q", "-m", "valid odd"]);
    std::fs::write(par.join(invalid), "def z():\n    return 2\n").unwrap();
    let (code, stdout, stderr) = review(&par, &["--base", "HEAD", "--json", "--no-history"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stderr, "");
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["files"], serde_json::json!([]), "{v}");
    assert_eq!(v["code_files"], 0, "{v}");
}

/// One git start per question, not per changed file: staging and reviewing a change with one
/// code file and with four starts the same number of git processes, and `--json` reuses the
/// review's answers instead of asking again.
#[test]
fn review_asks_git_each_question_once_not_once_per_changed_file() {
    use crate::runnable_helper;

    let (root, _) = world("count-starts");
    let par = parent(&root);
    let real_git = String::from_utf8_lossy(
        &Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_owned();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = root.join("git.log");
    let wrapper = bin.join("git");
    runnable_helper::executable(
        &wrapper,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$FP_GIT_LOG\"\nexec \"{real_git}\" \"$@\"\n"
        ),
    );
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let count = |args: &[&str]| -> usize {
        let _ = std::fs::remove_file(&log);
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .env("FP_CACHE_DIR", "off")
            .env("PATH", &path)
            .env("FP_GIT_LOG", &log)
            .current_dir(&par)
            .args(["review", "--no-agents", "--no-history"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let lines = std::fs::read_to_string(&log).unwrap_or_default();
        lines.lines().count()
    };
    // One changed code file staged (a.py edited), then three more new code files changed.
    std::fs::write(par.join("a.py"), EDITED).unwrap();
    git(&par, &["add", "a.py"]);
    let staged_one = count(&["--staged", "--json"]);
    let base_one = count(&["--base", "HEAD", "--json"]);
    for name in ["b.py", "c.py", "d.py"] {
        std::fs::write(par.join(name), "def f(x):\n    return x\n").unwrap();
    }
    git(&par, &["add", "."]);
    let staged_four = count(&["--staged", "--json"]);
    let base_four = count(&["--base", "HEAD", "--json"]);
    assert_eq!(staged_one, staged_four, "staged starts grew with the files");
    assert_eq!(base_one, base_four, "base starts grew with the files");
    assert!(staged_four <= 6, "staged asked git {staged_four} times");
    assert!(base_four <= 8, "base asked git {base_four} times");
    assert!(count(&["--staged"]) <= staged_four + 1);
}
