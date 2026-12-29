//! What leaves a file out, and what the paths count from: `--exclude` is gitignore syntax in
//! history as in the walk, and `[paths] exclude` counts from the repository's root, wherever fp
//! is started.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use footprint::mine::git::{Options, mine};
use footprint::mine::join;
use footprint::project::{self, Project};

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

fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// A new repository, outside any other.
fn repository(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-exclude-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::canonicalize(dir).unwrap()
}

/// Commit a version of each of `files`, each with one function.
fn commit(dir: &Path, files: &[&str], version: u32) {
    for path in files {
        write(dir, path, &format!("def f():\n    return {version}\n"));
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "change"]);
}

fn owned(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|s| (*s).to_owned()).collect()
}

/// The files measured under `path`, from `root`.
fn measured(root: &Path, path: &Path, exclude: &[&str]) -> BTreeSet<String> {
    let options = project::Options {
        exclude: owned(exclude),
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

/// A link to a directory is measured as the directory is: what the project leaves out there
/// stays out.
#[cfg(unix)]
#[test]
fn a_link_to_an_excluded_directory_is_left_out_too() {
    let dir = repository("link-root");
    write(&dir, "footprint.toml", "[paths]\nexclude = [\"gen/\"]\n");
    write(&dir, ".gitattributes", "made/** linguist-generated\n");
    commit(
        &dir,
        &["top.py", "gen/g.py", "gen/sub/h.py", "made/m.py"],
        1,
    );
    std::fs::create_dir(dir.join("links")).unwrap();
    for (target, link) in [("../gen", "g"), ("../gen/sub", "s"), ("../made", "m")] {
        std::os::unix::fs::symlink(target, dir.join("links").join(link)).unwrap();
    }
    // A second route to the whole repository, from outside it.
    for path in ["links/g", "links/s", "links/m", "links/g/sub"] {
        let path = dir.join(path);
        assert!(measured(&dir, &path, &[]).is_empty(), "{path:?}");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .current_dir(&dir)
        .args(["--no-history", "--no-agents", "links/g"])
        .output()
        .unwrap();
    let said = "fp: links/g: nothing to measure: code here is left out by [paths] exclude\n";
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(err.matches(said).count(), 1, "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The files of the history of `repo`.
fn in_history(repo: &Path, exclude: &[&str]) -> BTreeSet<String> {
    let options = Options {
        max_files: 50,
        exclude: owned(exclude),
        log_args: Vec::new(),
    };
    let commits = mine(repo, &options).unwrap();
    commits
        .iter()
        .flat_map(|c| c.files.iter().map(|f| f.path.clone()))
        .collect()
}

#[test]
fn name_share_is_in_show_and_join_rows() {
    let dir = repository("name-share");
    write(
        &dir,
        "sample.py",
        "def calculate(ab):\n    return ab + ab\n",
    );
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    write(
        &dir,
        "sample.py",
        "def calculate(ab):\n    return ab + ab + 1\n",
    );
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "second"]);
    let project = Project::load(
        std::slice::from_ref(&dir),
        &project::Options {
            history: false,
            agents_db: None,
            ..Default::default()
        },
    )
    .unwrap();
    let id = project
        .files
        .iter()
        .position(|f| f.path.ends_with("sample.py"))
        .unwrap();
    let text = footprint::show::text(&footprint::show::shown(&project.files, &project.graph, id));
    assert!(text.contains("scope-weighted identifier uses"), "{text}");
    let commits = mine(
        &dir,
        &Options {
            max_files: 50,
            exclude: vec![],
            log_args: vec![],
        },
    )
    .unwrap();
    let rows = join::join(
        &dir,
        &commits,
        &join::Options {
            sample: 1,
            exclude: vec![],
            hops: 2,
            include_bots: false,
        },
        |_, _| {},
    )
    .unwrap();
    let row = rows.iter().find(|r| r.path == "sample.py").unwrap();
    let json = serde_json::to_value(row).unwrap();
    assert!(
        json["metrics"]["opaque_name_share"].as_f64().is_some(),
        "{json}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn history_and_the_walk_leave_out_the_same_files() {
    const FILES: [&str; 7] = [
        "gen.py",
        "sub/gen.py",
        "src/a.py",
        "src/deep/b.py",
        "x/experiments/e.py",
        "made/drop.py",
        "made/keep.py",
    ];
    let cases: [(&[&str], &[&str]); 4] = [
        // Bare: at any depth.
        (&["gen.py"], &["gen.py", "sub/gen.py"]),
        // `*` stops at a slash.
        (&["src/*.py"], &["src/a.py"]),
        (&["experiments/"], &["x/experiments/e.py"]),
        // `!` takes back.
        (&["made/", "!made/keep.py"], &["made/drop.py"]),
    ];
    let dir = repository("same");
    commit(&dir, &FILES, 1);
    for (exclude, out) in cases {
        let kept: BTreeSet<String> = set(&FILES).difference(&set(out)).cloned().collect();
        assert_eq!(in_history(&dir, exclude), kept, "history, {exclude:?}");
        assert_eq!(measured(&dir, &dir, exclude), kept, "walk, {exclude:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_the_project_says_counts_from_its_root() {
    let dir = repository("root");
    write(
        &dir,
        "footprint.toml",
        "[paths]\nexclude = [\"crates/a/gen/\", \"docs/\", \"!docs/keep.py\"]\n",
    );
    commit(
        &dir,
        &[
            "top.py",
            "crates/a/x.py",
            "crates/a/gen/g.py",
            "docs/drop.py",
            "docs/keep.py",
        ],
        1,
    );
    assert_eq!(
        measured(&dir, &dir, &[]),
        set(&["top.py", "crates/a/x.py", "docs/keep.py"])
    );
    let a = dir.join("crates/a");
    assert_eq!(measured(&dir, &a, &[]), set(&["crates/a/x.py"]));
    // Inside an excluded directory there is nothing to measure, but a file named is read.
    assert_eq!(measured(&dir, &a.join("gen"), &[]), set(&[]));
    assert_eq!(
        measured(&dir, &a.join("gen/g.py"), &[]),
        set(&["crates/a/gen/g.py"])
    );
    // `--exclude` still counts from the directory measured.
    assert_eq!(measured(&dir, &a, &["/x.py"]), set(&[]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn join_from_a_subdirectory_reads_the_whole_repository() {
    const FILES: [&str; 3] = ["crates/a/x.py", "crates/a/gen.py", "crates/b/y.py"];
    let dir = repository("join");
    write(&dir, "crates/a/pyproject.toml", "");
    write(&dir, "crates/b/pyproject.toml", "");
    commit(&dir, &FILES, 1);
    commit(&dir, &FILES, 2);

    // Each row's file, with how many files and modules its commit changed.
    let rows = |from: &Path, exclude: &[&str]| -> Vec<(String, usize, usize)> {
        let options = Options {
            max_files: 50,
            exclude: owned(exclude),
            log_args: Vec::new(),
        };
        let commits = mine(from, &options).unwrap();
        let options = join::Options {
            sample: 10,
            exclude: owned(exclude),
            hops: 2,
            include_bots: false,
        };
        let mut rows: Vec<_> = join::join(from, &commits, &options, |_, _| {})
            .unwrap()
            .into_iter()
            .map(|r| (r.path, r.files_changed, r.modules_changed))
            .collect();
        rows.sort();
        rows
    };
    let expected = |files: &[&str], modules| -> Vec<(String, usize, usize)> {
        files
            .iter()
            .map(|f| ((*f).to_owned(), files.len(), modules))
            .collect()
    };
    let sub = dir.join("crates/a");
    for from in [&dir, &sub] {
        assert_eq!(
            rows(from, &["gen.py"]),
            expected(&["crates/a/x.py", "crates/b/y.py"], 2),
            "{from:?}"
        );
        // From the repository's root, also when started below it.
        assert_eq!(
            rows(from, &["crates/b/"]),
            expected(&["crates/a/gen.py", "crates/a/x.py"], 1),
            "{from:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_directory_paths_exclude_leaves_out_is_never_silently_empty() {
    let dir = repository("said");
    write(
        &dir,
        "footprint.toml",
        "[paths]\nexclude = [\"crates/a/gen/\"]\n",
    );
    commit(&dir, &["top.py", "crates/a/gen/g.py"], 1);
    std::fs::create_dir(dir.join("empty")).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .current_dir(&dir)
            .args(["--no-history", "--no-agents"])
            .args(args)
            .output()
            .unwrap()
    };
    let fp = |path: &str| run(&[path]);
    let empty = fp("empty");
    let out = fp("crates/a/gen");
    let said = "fp: crates/a/gen: nothing to measure: code here is left out by [paths] exclude\n";
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(err.matches(said).count(), 1, "{err}");
    assert_eq!(out.status.code(), empty.status.code());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&empty.stdout)
    );
    // The walk doesn't enter a directory left out whole, and still says what left the code out.
    write(&dir, "crates/a/README.md", "");
    let out = fp("crates/a");
    let said = "fp: crates/a: nothing to measure: code here is left out by [paths] exclude\n";
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(err.matches(said).count(), 1, "{err}");
    // The line holds too where `--exclude` leaves out the rest of the code.
    write(&dir, "crates/a/other.py", "x = 1\n");
    let out = run(&["--exclude", "other.py", "crates/a"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(err.matches(said).count(), 1, "{err}");
    std::fs::remove_file(dir.join("crates/a/other.py")).unwrap();
    // Where the directory left out held no code, there is nothing to say.
    std::fs::remove_file(dir.join("crates/a/gen/g.py")).unwrap();
    write(&dir, "crates/a/gen/notes.txt", "");
    let err = String::from_utf8_lossy(&fp("crates/a").stderr).into_owned();
    assert!(!err.contains("nothing to measure"), "{err}");
    write(&dir, "crates/a/gen/g.py", "x = 1\n");
    // Nothing to say where code is left.
    let whole = fp(".");
    assert!(!String::from_utf8_lossy(&whole.stderr).contains("nothing to measure"));
    let _ = std::fs::remove_dir_all(&dir);
}
