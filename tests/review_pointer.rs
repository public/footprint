//! What is no blob at a path (a submodule's pointer, a directory) is no file there: `fp review`
//! doesn't count a pointer as a code file (`lib.py`) or measure its commit's text, though the
//! commit is among the parent's own objects (after a `git fetch` of the submodule's repository),
//! where `git show` prints it.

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

const APP: &str = "def f(a):\n    return a\n";
const EDITED: &str =
    "def f(a):\n    return a\n\n\ndef g(a, b):\n    if a:\n        return b\n    return a\n";
const FILE: &str = "def k():\n    return 1\n";
const NAME: &str = "lib.py";

/// A repository `sub` of two commits and a repository `par` (with `app.py` committed) that has
/// fetched them (`fetched`) or not; the two commits.
fn world(tag: &str, fetched: bool) -> (PathBuf, String, String) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("review-pointer-{tag}"));
    let _ = std::fs::remove_dir_all(&root);
    let sub = root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "main"]);
    std::fs::write(sub.join("x.py"), "def s(a):\n    return a\n").unwrap();
    git(&sub, &["add", "."]);
    git(&sub, &["commit", "-q", "-m", "s1"]);
    let s1 = git(&sub, &["rev-parse", "HEAD"]);
    std::fs::write(sub.join("x.py"), "def s(a):\n    return a + 1\n").unwrap();
    git(&sub, &["commit", "-q", "-am", "s2"]);
    let s2 = git(&sub, &["rev-parse", "HEAD"]);
    let par = root.join("par");
    std::fs::create_dir_all(&par).unwrap();
    git(&par, &["init", "-q", "-b", "main"]);
    std::fs::write(par.join("app.py"), APP).unwrap();
    git(&par, &["add", "."]);
    git(&par, &["commit", "-q", "-m", "base"]);
    if fetched {
        git(&par, &["fetch", "-q", "../sub"]);
        assert_eq!(git(&par, &["cat-file", "-t", &s1]), "commit");
    }
    (par, s1, s2)
}

fn pointer(par: &Path, commit: &str) {
    remove(par);
    std::fs::create_dir_all(par.join(NAME)).unwrap();
    let info = format!("160000,{commit},{NAME}");
    git(par, &["update-index", "--add", "--cacheinfo", &info]);
}

fn file(par: &Path) {
    remove(par);
    std::fs::write(par.join(NAME), FILE).unwrap();
    git(par, &["add", NAME]);
}

fn directory(par: &Path) {
    remove(par);
    std::fs::create_dir_all(par.join(NAME)).unwrap();
    std::fs::write(par.join(NAME).join("in.py"), FILE).unwrap();
    git(par, &["add", NAME]);
}

fn remove(par: &Path) {
    git(
        par,
        &["rm", "-q", "-f", "-r", "--cached", "--ignore-unmatch", NAME],
    );
    let _ = std::fs::remove_dir_all(par.join(NAME));
    let _ = std::fs::remove_file(par.join(NAME));
}

/// Commit what is staged, then edit `app.py`, run `step` and stage everything.
fn change(par: &Path, step: impl FnOnce()) {
    git(par, &["commit", "-q", "-m", "before", "--allow-empty"]);
    step();
    std::fs::write(par.join("app.py"), EDITED).unwrap();
    git(par, &["add", "-A"]);
}

/// What `fp review` says of the change, as (staged, against HEAD) each (text, hint, JSON).
fn reviewed(par: &Path) -> Vec<(String, String, serde_json::Value, String)> {
    let mut out = Vec::new();
    for mode in [&["--staged"][..], &["--base", "HEAD"]] {
        let run = |extra: &[&str]| {
            let o = Command::new(env!("CARGO_BIN_EXE_fp"))
                .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
                .env("FP_CACHE_DIR", "off")
                .current_dir(par)
                .arg("review")
                .args(mode)
                .args(extra)
                .arg("--no-agents")
                .output()
                .unwrap();
            assert_eq!(o.status.code(), Some(0));
            (
                String::from_utf8_lossy(&o.stdout).into_owned(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            )
        };
        let (text, e1) = run(&[]);
        let (hint, e2) = run(&["--hint"]);
        let (json, e3) = run(&["--json"]);
        let stderr = format!("{e1}{e2}{e3}");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        out.push((text, hint, value, stderr));
    }
    out
}

/// The parts of a review that say what was counted and found.
fn counted(r: &(String, String, serde_json::Value, String)) -> serde_json::Value {
    let (text, hint, json, stderr) = r;
    for said in [text, hint, &json.to_string(), stderr] {
        assert!(
            !said.contains("Author"),
            "a commit's text was measured: {said}"
        );
    }
    assert_eq!(stderr, "");
    serde_json::json!({
        "header": text.lines().next(),
        "hint": hint,
        "files": json["files"],
        "code_files": json["code_files"],
        "added": json["added"],
        "verdict": json["verdict"],
    })
}

/// What a path holds before or after a change.
#[derive(Clone, Copy, PartialEq)]
enum State {
    Nothing,
    /// A submodule's pointer to its first (`1`) or second (`2`) commit.
    Pointer(u8),
    File,
    /// A directory with a code file in it.
    Directory,
}

/// The review of a change that turns `NAME` from `before` to `after` and edits `app.py`.
fn scenario(
    tag: &str,
    fetched: bool,
    before: State,
    after: State,
) -> Vec<(String, String, serde_json::Value, String)> {
    let (par, s1, s2) = world(tag, fetched);
    let set = |state: State| match state {
        State::Nothing => remove(&par),
        State::Pointer(1) => pointer(&par, &s1),
        State::Pointer(_) => pointer(&par, &s2),
        State::File => file(&par),
        State::Directory => directory(&par),
    };
    set(before);
    change(&par, || set(after));
    reviewed(&par)
}

#[test]
fn a_pointer_is_no_code_file_though_its_commit_is_among_the_parents_objects() {
    use State::*;
    // Each change of a pointer is reviewed as the same change is with the pointer left out: the
    // pointer is no file, so it is not there, before or after.
    let cases = [
        ("add", (Nothing, Pointer(1)), (Nothing, Nothing)),
        ("move", (Pointer(1), Pointer(2)), (Nothing, Nothing)),
        ("remove", (Pointer(1), Nothing), (Nothing, Nothing)),
        ("file-to-pointer", (File, Pointer(1)), (File, Nothing)),
        ("pointer-to-file", (Pointer(1), File), (Nothing, File)),
        (
            "pointer-to-directory",
            (Pointer(1), Directory),
            (Nothing, Directory),
        ),
        (
            "directory-to-pointer",
            (Directory, Pointer(1)),
            (Directory, Nothing),
        ),
    ];
    let mut wrong = Vec::new();
    for (tag, (before, after), (ref_before, ref_after)) in cases {
        for fetched in [true, false] {
            let id = format!("{tag}-{fetched}");
            let got: Vec<_> = scenario(&id, fetched, before, after)
                .iter()
                .map(counted)
                .collect();
            let want: Vec<_> = scenario(&format!("ref-{id}"), fetched, ref_before, ref_after)
                .iter()
                .map(counted)
                .collect();
            if got != want {
                wrong.push(format!(
                    "{tag}, commit in the parent's objects: {fetched}: staged says {}, \
                     and for the same change without the pointer {}",
                    got[0]["header"], want[0]["header"]
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_file_that_replaces_a_directory_counts_as_added() {
    use State::*;
    // The directory's own file is gone, the file is new: the code files changed are app.py and
    // the file, whatever the directory had.
    let got = scenario("d2f", true, Directory, File);
    for review in &got {
        assert_eq!(review.2["code_files"], 2, "{}", review.2);
        let files = review.2["files"].to_string();
        assert!(
            files.contains("lib.py") && files.contains("app.py"),
            "{files}"
        );
    }
}
