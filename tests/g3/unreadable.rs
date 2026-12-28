//! What fp may not read is not measured as empty: a path given on the command line is an error,
//! and one found inside a measured tree is said on standard error.
//!
//! Every test shuts a path with `chmod 000` and first makes sure that it is shut: for a user it
//! doesn't shut out (root) the tests fail, and never pass without having tried anything.
#![cfg(unix)]

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A path shut to this user, until dropped.
struct Shut(PathBuf, std::fs::Permissions);

impl Drop for Shut {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, self.1.clone());
    }
}

#[must_use]
fn shut(path: PathBuf) -> Shut {
    let was = std::fs::metadata(&path).unwrap().permissions();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let guard = Shut(path, was);
    let path = &guard.0;
    let refused = if path.is_dir() {
        std::fs::read_dir(path).is_err()
    } else {
        std::fs::File::open(path).is_err()
    };
    assert!(
        refused,
        "{}: still readable after chmod 000 (root?): these tests need a user it shuts out",
        path.display()
    );
    guard
}

fn put(repo: &Path, name: &str, text: &str) {
    let path = repo.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn git(repo: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// Twelve functions: past any small limit on a file's tokens.
fn big() -> String {
    (0..12)
        .map(|i| {
            format!("def big{i}(a, b):\n    if a > b:\n        return a + {i}\n    return b\n")
        })
        .collect()
}

/// A repository with `src/a.py`, `src/f.py` and `src/locked/b.py`, committed.
fn fixture(name: &str) -> PathBuf {
    let repo = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("unreadable-{name}"));
    // A run that was killed may have left something shut.
    let _ = Command::new("chmod")
        .args(["-R", "u+rwX"])
        .arg(&repo)
        .output();
    let _ = std::fs::remove_dir_all(&repo);
    put(&repo, "src/a.py", "def f(a):\n    return a + 1\n");
    put(&repo, "src/f.py", "def g(a):\n    return a\n");
    put(&repo, "src/locked/b.py", &big());
    git(&repo, &["init", "-q", "-b", "main"]);
    commit(&repo);
    repo
}

fn commit(repo: &Path) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "one"]);
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fp"));
    command
        .env("XDG_DATA_HOME", dir.with_extension("data"))
        .current_dir(dir)
        .args(args);
    command
}

/// The exit code, standard output and standard error of `fp args`.
fn fp(dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    said(command(dir, args).output().unwrap())
}

fn said(out: Output) -> (Option<i32>, String, String) {
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn one(path: &str) -> String {
    format!("1 path can't be read: {path} (--exclude leaves it out)\n")
}

const WIDE: [&str; 3] = ["check", "--max-file-tokens", "100000"];

#[test]
fn a_given_path_that_cant_be_read_is_an_error_that_names_it() {
    let repo = fixture("given");
    git(&repo, &["branch", "one"]);
    git(&repo, &["branch", "two"]);
    let _dir = shut(repo.join("src/locked"));
    let _file = shut(repo.join("src/f.py"));
    for path in [
        "src/locked",
        "src/locked/b.py",
        "src/locked/not-there.py",
        "src/f.py",
    ] {
        let refused = |args: &[&str]| {
            let (code, out, err) = fp(&repo, args);
            assert_eq!(code, Some(2), "fp {args:?}: {err}");
            let why = format!("fp: {path}: Permission denied (os error 13)\n");
            assert_eq!(err, why, "fp {args:?}");
            assert_eq!(out, "", "fp {args:?}");
        };
        refused(&[&WIDE[..], &[path]].concat());
        refused(&["check", "--findings", "all", path]);
        refused(&[path]);
        refused(&["plan", path]);
        refused(&["show", path]);
        refused(&["plan", "--root", path, "src/a.py"]);
        refused(&["show", "--root", path, "src/a.py"]);
        refused(&["couple", "one", "two", "--root", path]);
        refused(&["mine", "reads", path]);
        refused(&["mine", "git", path]);
        refused(&["repeat-patterns", path]);
        // Advice: exit 0, and the path is still named.
        let (code, out, err) = fp(&repo, &["review", "--root", path]);
        assert_eq!(code, Some(0));
        assert_eq!(
            err,
            format!("fp review: {path}: Permission denied (os error 13)\n")
        );
        assert_eq!(out, "");
        for hook in [["review", "--hint"], ["plan", "--pickup"]] {
            let quiet = fp(&repo, &[&hook[..], &["--root", path]].concat());
            assert_eq!(quiet, (Some(0), String::new(), String::new()), "{hook:?}");
        }
    }
}

#[test]
fn check_cant_tell_when_something_inside_cant_be_read() {
    for (name, path) in [("tell-dir", "src/locked"), ("tell-file", "src/f.py")] {
        let repo = fixture(name);
        let _shut = shut(repo.join(path));
        let why = format!("fp: can't tell whether this passes: {}", one(path));
        for paths in [&[][..], &["src"]] {
            let (code, out, err) = fp(&repo, &[&WIDE[..], paths].concat());
            assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
            assert_eq!(err, why);
        }
        let (code, out, err) = fp(&repo, &["check", "--findings", "cycle"]);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
        assert_eq!(err, why);
        let (code, out, err) = fp(&repo, &[&WIDE[..], &["--json"]].concat());
        assert_eq!(code, Some(2), "{err}");
        assert_eq!(
            out,
            format!("{{\"violations\":[],\"findings\":[],\"unreadable\":[\"{path}\"]}}\n")
        );
        assert_eq!(err, why);
        // --exclude is the way out.
        let way_out = fp(&repo, &[&WIDE[..], &["--exclude", path]].concat());
        assert_eq!(
            way_out,
            (Some(0), "within limits\n".into(), String::new()),
            "{path}"
        );
    }
}

#[test]
fn a_limit_exceeded_in_what_was_read_still_fails_as_it_did() {
    let repo = fixture("exceeded");
    put(&repo, "src/big.py", &big());
    let _shut = shut(repo.join("src/locked"));
    let (code, out, err) = fp(&repo, &["check", "--max-file-tokens", "100"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(
        out.starts_with("src/big.py: file-tokens ") && out.ends_with("\n1 past limits\n"),
        "{out}"
    );
    assert_eq!(err, format!("fp: not measured: {}", one("src/locked")));
    // Findings of no kind asked for are not said to be none.
    let both = ["check", "--max-file-tokens", "100", "--findings", "cycle"];
    let (code, out, _) = fp(&repo, &both);
    assert_eq!(code, Some(1));
    assert!(!out.contains("no findings"), "{out}");
}

#[test]
fn an_overview_says_what_it_left_out() {
    let repo = fixture("overview");
    let _shut = shut(repo.join("src/locked"));
    let (code, out, err) = fp(&repo, &[]);
    assert_eq!(code, Some(0));
    assert!(out.starts_with("unreadable-overview: 2 files"), "{out}");
    assert_eq!(err, format!("fp: not measured: {}", one("src/locked")));
}

#[test]
fn a_manifest_that_cant_be_read_is_not_a_project_without_one() {
    for manifest in [
        "Cargo.toml",
        "go.mod",
        "package.json",
        "tsconfig.base.json",
        "pyproject.toml",
        "setup.cfg",
    ] {
        let repo = fixture(&format!("manifest-{manifest}"));
        put(&repo, manifest, "\n");
        let _shut = shut(repo.join(manifest));
        let (code, out, err) = fp(&repo, &WIDE);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{manifest}: {err}");
        let why = format!("fp: can't tell whether this passes: {}", one(manifest));
        assert_eq!(err, why);
    }
}

#[test]
fn what_is_left_out_is_never_opened_or_named() {
    let repo = fixture("left-out");
    put(&repo, ".gitignore", "ignored/\n");
    // The "!" line makes the walk look into the directories the list names.
    put(
        &repo,
        "footprint.toml",
        "[paths]\nexclude = [\"listed/\", \"!keep.py\"]\n",
    );
    put(
        &repo,
        ".gitattributes",
        "theirs/** linguist-vendored\nmade/** linguist-generated\n",
    );
    let dirs = [
        "ignored",
        "listed",
        "flagged",
        ".hidden",
        "vendor",
        "theirs",
        "made/deep",
    ];
    for dir in dirs {
        put(&repo, &format!("{dir}/x.py"), "x = 1\n");
    }
    let _shut: Vec<Shut> = dirs.iter().map(|d| shut(repo.join(d))).collect();
    let got = fp(&repo, &[&WIDE[..], &["--exclude", "flagged/"]].concat());
    assert_eq!(got, (Some(0), "within limits\n".into(), String::new()));
}

/// A repository with `attributes` at its top and the directory `gv` shut.
fn marked(name: &str, attributes: &str) -> (PathBuf, Shut) {
    let repo = fixture(name);
    put(&repo, ".gitattributes", attributes);
    put(&repo, "gv/x.py", "x = 1\n");
    put(&repo, "gv/keep/y.py", "y = 1\n");
    commit(&repo);
    let guard = shut(repo.join("gv"));
    (repo, guard)
}

#[test]
fn a_directory_that_gitattributes_marks_as_a_whole_is_left_out_without_a_word() {
    for (name, attributes) in [
        ("all", "gv/** linguist-vendored\n"),
        ("anywhere", "**/gv/** linguist-generated\n"),
        // The later line wins over the one that takes the mark off.
        (
            "again",
            "gv/keep/** -linguist-vendored\ngv/** linguist-vendored\n",
        ),
        // Takes off a mark that isn't the one leaving the directory out, or is elsewhere.
        (
            "other",
            "gv/** linguist-vendored\n*.py -linguist-generated\n",
        ),
        (
            "elsewhere",
            "gv/** linguist-vendored\nlib/** -linguist-vendored\n",
        ),
        // Takes off nothing: as git reads it, a directory's pattern says nothing of files.
        (
            "off-slash",
            "gv/** linguist-vendored\ngv/keep/ -linguist-vendored\n",
        ),
    ] {
        let (repo, _shut) = marked(name, attributes);
        let got = fp(&repo, &WIDE);
        let within = (Some(0), "within limits\n".into(), String::new());
        assert_eq!(got, within, "{attributes}");
        // Unless vendored files are measured.
        let (code, _, err) = fp(&repo, &[&WIDE[..], &["--include-vendored"]].concat());
        assert_eq!((code, err.contains(&one("gv"))), (Some(2), true), "{err}");
        // Given on the command line it is an error, as any path is.
        let (code, out, err) = fp(&repo, &[&WIDE[..], &["gv"]].concat());
        assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
    }
}

#[test]
fn a_directory_that_gitattributes_doesnt_mark_as_a_whole_is_named() {
    for (name, attributes) in [
        // Marks the files in it and not those further down.
        ("direct", "gv/* linguist-vendored\n"),
        // As git reads it, marks none.
        ("slash", "gv/ linguist-vendored\n"),
        // Only some, by their names.
        ("some", "gv/*.py linguist-vendored\n"),
        ("by-name", "*.py linguist-generated\n"),
        // All, and then not all.
        (
            "taken-off",
            "gv/** linguist-vendored\ngv/keep/** -linguist-vendored\n",
        ),
        (
            "off-by-name",
            "gv/** linguist-generated\n*.py linguist-generated=false\n",
        ),
        (
            "off-deep",
            "gv/** linguist-vendored\n**/keep/y.py !linguist-vendored\n",
        ),
    ] {
        let (repo, _shut) = marked(name, attributes);
        let (code, _, err) = fp(&repo, &WIDE);
        assert_eq!(code, Some(2), "{attributes}: {err}");
        assert!(err.contains(&one("gv")), "{attributes}: {err}");
    }
}

#[test]
fn a_directory_every_file_of_which_is_listed_is_left_out_however_the_list_is_written() {
    let within = (Some(0), "within limits\n".into(), String::new());
    for (name, line, left_out) in [
        ("double", "gv/**", true),
        ("star", "gv/*", true),
        ("anywhere", "**/gv/**", true),
        // Leaves out some of its files only.
        ("some", "gv/*.py", false),
    ] {
        let (repo, _shut) = marked(&format!("listed-{name}"), "");
        for args in [&["--exclude", line][..], &[]] {
            if args.is_empty() {
                let list = format!("[paths]\nexclude = [{line:?}]\n");
                put(&repo, "footprint.toml", &list);
            }
            let got = fp(&repo, &[&WIDE[..], args].concat());
            if left_out {
                assert_eq!(got, within, "{line} {args:?}");
            } else {
                assert_eq!(got.0, Some(2), "{line} {args:?}: {}", got.2);
                assert!(got.2.contains(&one("gv")), "{line} {args:?}: {}", got.2);
            }
        }
    }
    // A "!" line makes the walk look into a listed directory, and meet one further down.
    let repo = fixture("listed-below");
    put(&repo, "deep/er/x.py", "x = 1\n");
    put(
        &repo,
        "footprint.toml",
        "[paths]\nexclude = [\"deep/\", \"!keep.py\"]\n",
    );
    let _shut = shut(repo.join("deep/er"));
    assert_eq!(fp(&repo, &WIDE), within);
}

#[test]
fn what_marks_a_shut_directory_counts_from_the_project_not_from_the_path_given() {
    let repo = fixture("below-root");
    put(&repo, ".gitattributes", "lib/gv/** linguist-vendored\n");
    put(&repo, "lib/.gitattributes", "own/** linguist-generated\n");
    put(&repo, "lib/gv/x.py", "x = 1\n");
    put(&repo, "lib/own/x.py", "x = 1\n");
    put(&repo, "lib/a.py", "a = 1\n");
    commit(&repo);
    let _shut = [shut(repo.join("lib/gv")), shut(repo.join("lib/own"))];
    let got = fp(&repo, &[&WIDE[..], &["lib"]].concat());
    assert_eq!(got, (Some(0), "within limits\n".into(), String::new()));
}

#[test]
fn the_first_path_named_is_the_same_however_many_threads_measure() {
    let repo = fixture("order");
    for dir in ["src/z", "src/m"] {
        put(&repo, &format!("{dir}/x.py"), "x = 1\n");
    }
    // The first by name is a file, found out when it is read, after the walk met the rest.
    let _shut = [
        shut(repo.join("src/a.py")),
        shut(repo.join("src/z")),
        shut(repo.join("src/m")),
        shut(repo.join("src/locked")),
    ];
    for threads in ["1", "8"] {
        let out = command(&repo, &WIDE)
            .env("RAYON_NUM_THREADS", threads)
            .output()
            .unwrap();
        let (code, _, err) = said(out);
        assert_eq!(code, Some(2));
        assert_eq!(
            err,
            "fp: can't tell whether this passes: 4 paths can't be read, the first src/a.py \
             (--exclude leaves them out)\n",
            "{threads} threads"
        );
    }
}

/// `src/locked/b.py`, the one user of `helper`, is changed and then shut: a review that took it
/// for deleted would say the change left `helper` without a use.
fn a_changed_user(name: &str) -> PathBuf {
    let repo = fixture(name);
    put(&repo, "src/__init__.py", "");
    put(&repo, "src/locked/__init__.py", "");
    put(
        &repo,
        "src/a.py",
        "def helper(a):\n    return a + 1\n\n\ndef f(a):\n    return a\n",
    );
    put(
        &repo,
        "src/locked/b.py",
        "from src.a import helper\n\nprint(helper(1))\n",
    );
    commit(&repo);
    put(
        &repo,
        "src/a.py",
        "def helper(a):\n    return a + 2\n\n\ndef f(a):\n    return a\n",
    );
    put(
        &repo,
        "src/locked/b.py",
        "from src.a import helper\n\nprint(helper(2))\n",
    );
    repo
}

#[test]
fn review_leaves_an_unreadable_changed_file_out_and_never_takes_it_for_deleted() {
    for (name, path) in [
        ("review-dir", "src/locked"),
        ("review-file", "src/locked/b.py"),
    ] {
        let repo = a_changed_user(name);
        let _shut = shut(repo.join(path));
        let why = format!("fp: not measured: {}", one(path));
        let (code, out, err) = fp(&repo, &["review", "--json"]);
        assert_eq!((code, err.as_str()), (Some(0), why.as_str()), "{out}");
        let json: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(json["files"], serde_json::json!(["src/a.py"]), "{path}");
        let dead = &json["change_measures"]["dead"];
        assert_eq!(dead["orphaned"], 0, "{path}: {dead}");
        let (code, out, err) = fp(&repo, &["review"]);
        assert_eq!((code, err.as_str()), (Some(0), why.as_str()));
        assert!(out.contains("COMMIT AS IS  (1 code file changed)"), "{out}");
        // The hook: the rest is reviewed, and not a word of this.
        let (code, out, err) = fp(&repo, &["review", "--hint"]);
        assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
        assert!(!out.contains("locked"), "{out}");
    }
}

/// Its entry point is all that uses `main`: a changed `pyproject.toml` that can't be read is not
/// one that lost it.
#[test]
fn review_does_not_take_unreadable_packaging_for_removed() {
    let repo = fixture("review-packaging");
    let packaging = "[project]\nname = \"x\"\n\n[project.scripts]\nx = \"src.a:main\"\n";
    put(&repo, "pyproject.toml", packaging);
    put(&repo, "src/a.py", "def main():\n    return 1\n");
    commit(&repo);
    put(&repo, "pyproject.toml", &format!("{packaging}# edited\n"));
    put(&repo, "src/a.py", "def main():\n    return 2\n");
    let _shut = shut(repo.join("pyproject.toml"));
    let (code, out, err) = fp(&repo, &["review", "--json"]);
    assert_eq!(code, Some(0), "{err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    let dead = &json["change_measures"]["dead"];
    assert_eq!(
        (&dead["orphaned"], &dead["added"]),
        (&0.into(), &0.into()),
        "{dead} {err}"
    );
}

#[test]
fn review_names_an_unreadable_changed_file_that_is_no_code() {
    let repo = fixture("review-notes");
    put(&repo, "notes.txt", "one\n");
    commit(&repo);
    put(&repo, "notes.txt", "two\n");
    put(&repo, "src/a.py", "def f(a):\n    return a + 2\n");
    let _shut = shut(repo.join("notes.txt"));
    let (code, out, err) = fp(&repo, &["review"]);
    assert_eq!(code, Some(0));
    assert_eq!(
        err,
        format!("fp review: left out of the change: {}", one("notes.txt"))
    );
    assert!(out.contains("COMMIT AS IS  (1 code file changed)"), "{out}");
    let (_, _, err) = fp(&repo, &["review", "--hint"]);
    assert_eq!(err, "");
    let (_, _, err) = fp(&repo, &["review", "--exclude", "notes.txt"]);
    assert_eq!(err, "");
}

#[test]
fn a_script_that_cant_be_read_is_named_where_dead_code_is_computed() {
    let repo = fixture("script");
    put(
        &repo,
        "tool",
        "#!/usr/bin/env python3\nfrom src.a import f\nf(1)\n",
    );
    let _shut = shut(repo.join("tool"));
    let why = format!("fp: not measured: {}", one("tool"));
    for args in [&[][..], &["review", "--json"]] {
        let (code, _, err) = fp(&repo, args);
        assert_eq!((code, err.as_str()), (Some(0), why.as_str()), "{args:?}");
    }
    // fp check computes no dead code, so it reads no script.
    let got = fp(&repo, &WIDE);
    assert_eq!(got, (Some(0), "within limits\n".into(), String::new()));
}

#[test]
fn a_settings_file_that_cant_be_read_is_an_error_not_the_defaults() {
    // Shut itself, and behind a link into a directory that is shut.
    let cases = [
        ("toml", "footprint.toml", false),
        ("toml-behind", "footprint.toml", true),
        ("calibration", "footprint.calibration.json", false),
        ("calibration-behind", "footprint.calibration.json", true),
    ];
    for (name, file, behind) in cases {
        let repo = fixture(&format!("settings-{name}"));
        let _shut = if behind {
            put(&repo, ".settings/held", "");
            symlink(".settings/held", repo.join(file)).unwrap();
            shut(repo.join(".settings"))
        } else {
            put(&repo, file, "");
            shut(repo.join(file))
        };
        let (code, out, err) = fp(&repo, &WIDE);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{name}: {err}");
        assert!(
            err.starts_with("fp: reading ")
                && err.ends_with(&format!("{file}: Permission denied (os error 13)\n")),
            "{name}: {err}"
        );
        let (code, _, err) = fp(&repo, &["review"]);
        assert_eq!(code, Some(0));
        assert!(
            err.starts_with("fp review: reading ") && err.contains(file),
            "{name}: {err}"
        );
        assert_eq!(fp(&repo, &["review", "--hint"]).2, "", "{name}");
    }
}
