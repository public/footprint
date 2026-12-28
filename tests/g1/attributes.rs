//! `.gitattributes` is read as git reads it: every file from the repository's root down to a
//! file's directory, the deeper one and the later line winning.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use footprint::project::{self, Project};

/// Three levels of attributes files.
const ATTRIBUTES: [(&str, &str); 3] = [
    (
        ".gitattributes",
        // A byte order mark: git skips the one at the start of the file, and no other.
        "\u{feff}*.gen.py linguist-generated\n\
         \u{feff}mid.py linguist-generated\n\
         # generated code\n\
         /top.py linguist-vendored\n\
         slash/in.py linguist-generated\n\
         lib linguist-vendored\n\
         lib2/ linguist-vendored\n\
         all/** linguist-vendored\n\
         back.py linguist-generated\n\
         both.py linguist-generated linguist-vendored\n\
         off.py linguist-generated=false\n\
         last.py linguist-generated\n\
         last.py -linguist-generated\n\
         word.py linguist-generated=yes\n\
         deep.py linguist-generated\n\
         unsaid.py linguist-generated\n",
    ),
    (
        "a/.gitattributes",
        "\u{feff}b/under.py linguist-generated\n\
         /here.py linguist-generated=true\n\
         both.py -linguist-generated\n\
         deep.py -linguist-generated\n",
    ),
    (
        "a/b/.gitattributes",
        "back.py linguist-generated=false\n\
         deep.py linguist-generated\n\
         unsaid.py !linguist-generated\n",
    ),
];

const MARKED: [&str; 14] = [
    "top.py",
    "t.gen.py",
    "a/b/t.gen.py",
    "slash/in.py",
    "all/q.py",
    "all/n/q.py",
    "back.py",
    "a/back.py",
    "both.py",
    "a/both.py",
    "deep.py",
    "a/b/deep.py",
    "unsaid.py",
    "a/b/under.py",
];

const MARKED_HERE: &str = "a/here.py";

const KEPT: [&str; 13] = [
    "mid.py",
    "a/top.py",
    "a/slash/in.py",
    "lib/l.py",
    "lib2/l.py",
    "a/b/back.py",
    "off.py",
    "last.py",
    "word.py",
    "a/deep.py",
    "a/b/unsaid.py",
    "b/under.py",
    "a/b/here.py",
];

fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    out.stdout
}

fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// An empty directory outside any repository.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-attributes-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn all_files() -> Vec<&'static str> {
    let mut files = MARKED.to_vec();
    files.push(MARKED_HERE);
    files.extend(KEPT);
    files
}

fn fixture(dir: &Path) {
    for (path, text) in ATTRIBUTES {
        write(dir, path, text);
    }
    for path in all_files() {
        write(dir, path, "def f():\n    return 1\n");
    }
}

/// The files measured under `path`, from `root`.
fn measured(root: &Path, path: &Path) -> BTreeSet<String> {
    let options = project::Options {
        history: false,
        agents_db: None,
        ..project::Options::default()
    };
    let project = Project::load(&[path.to_path_buf()], &options).unwrap();
    project
        .files
        .iter()
        .map(|f| {
            let abs = std::path::absolute(&f.path).unwrap();
            let rel = abs.strip_prefix(root).unwrap();
            rel.to_string_lossy().into_owned()
        })
        .collect()
}

fn set<'a>(paths: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    paths.into_iter().map(str::to_owned).collect()
}

#[test]
fn every_attributes_file_down_to_a_file_counts_as_git_reads_them() {
    let dir = scratch("git");
    fixture(&dir);
    git(&dir, &["init", "-q"]);

    // Git's own answer: linguist takes an attribute that is set, or `true`, to mark a file.
    let mut args = vec![
        "check-attr",
        "-z",
        "linguist-generated",
        "linguist-vendored",
        "--",
    ];
    args.extend(all_files());
    let said = String::from_utf8(git(&dir, &args)).unwrap();
    let words: Vec<&str> = said.split_terminator('\0').collect();
    let marked: BTreeSet<String> = words
        .chunks(3)
        .filter(|w| w[2] == "set" || w[2] == "true")
        .map(|w| w[0].to_owned())
        .collect();
    assert_eq!(marked, set(MARKED.into_iter().chain([MARKED_HERE])));

    let kept = set(KEPT);
    for from in ["", "a", "a/b"] {
        let below: BTreeSet<String> = kept
            .iter()
            .filter(|f| Path::new(f).starts_with(from))
            .cloned()
            .collect();
        assert_eq!(measured(&dir, &dir.join(from)), below, "from {from:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn outside_a_repository_they_count_from_the_directory_measured_down() {
    let dir = scratch("none");
    fixture(&dir);
    assert_eq!(measured(&dir, &dir), set(KEPT));
    // The root's file is above what is measured, so it says nothing.
    let marked = ["a/b/under.py", "a/here.py", "a/b/deep.py"];
    let below = set(all_files()
        .into_iter()
        .filter(|f| f.starts_with("a/") && !marked.contains(f)));
    assert_eq!(measured(&dir, &dir.join("a")), below);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_linked_attributes_file_says_nothing_as_in_git() {
    let dir = scratch("link");
    write(&dir, "rules", "*.py linguist-vendored\n");
    write(&dir, "top.py", "def f():\n    return 1\n");
    write(&dir, "sub/x.py", "def f():\n    return 1\n");
    std::os::unix::fs::symlink("rules", dir.join(".gitattributes")).unwrap();
    std::os::unix::fs::symlink("../rules", dir.join("sub/.gitattributes")).unwrap();
    git(&dir, &["init", "-q"]);
    let args = [
        "check-attr",
        "linguist-vendored",
        "--",
        "top.py",
        "sub/x.py",
    ];
    let said = String::from_utf8(git(&dir, &args)).unwrap();
    assert_eq!(said.matches(": unspecified").count(), 2, "{said}");
    assert_eq!(measured(&dir, &dir), set(["top.py", "sub/x.py"]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_directory_attributes_leave_out_is_never_silently_empty() {
    let dir = scratch("said");
    write(&dir, ".gitattributes", "crates/b/** linguist-vendored\n");
    write(&dir, "crates/b/made.py", "def f():\n    return 1\n");
    git(&dir, &["init", "-q"]);
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&dir)
        .args(["--no-history", "--no-agents", "crates/b"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let said = "fp: crates/b: nothing to measure: code here is left out by .gitattributes\n";
    assert_eq!(err.matches(said).count(), 1, "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
