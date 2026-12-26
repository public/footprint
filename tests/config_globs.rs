//! The path settings of `footprint.toml` (`[tests] files`, `[couple] global`, `[dead] roots`)
//! are gitignore-style paths from the repository's root: one table of patterns for all three,
//! and the same answers wherever fp is started.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

/// The fixture's files, each with one function, `f<index>`.
const FILES: [&str; 7] = [
    "gen.py",
    "sub/gen.py",
    "src/a.py",
    "src/deep/b.py",
    "lib/src/a.py",
    "docs/c.py",
    "sub/docs/d.py",
];

/// A list of patterns, and the files of [`FILES`] it names.
const TABLE: &[(&[&str], &[&str])] = &[
    // Anchored, by a leading slash or one in the middle.
    (&["/gen.py"], &["gen.py"]),
    (&["src/*.py"], &["src/a.py"]),
    // Bare: at any depth.
    (&["gen.py"], &["gen.py", "sub/gen.py"]),
    // A directory, with and without the slash: the files under it, at any depth.
    (&["docs/"], &["docs/c.py", "sub/docs/d.py"]),
    (&["docs"], &["docs/c.py", "sub/docs/d.py"]),
    // `**`.
    (&["src/**/*.py"], &["src/a.py", "src/deep/b.py"]),
    (&["**/src/a.py"], &["src/a.py", "lib/src/a.py"]),
    // `!` takes back; alone it names nothing.
    (&["docs/", "!docs/c.py"], &["sub/docs/d.py"]),
    (&["!gen.py"], &[]),
];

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

/// An empty directory outside any repository.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-globs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn fixture(dir: &Path) {
    for (i, path) in FILES.iter().enumerate() {
        write(dir, path, &format!("def f{i}():\n    return {i}\n"));
    }
}

/// The fixture, committed on `main`.
fn repository(tag: &str) -> PathBuf {
    let dir = scratch(tag);
    fixture(&dir);
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "initial"]);
    dir
}

/// `footprint.toml` with `patterns` as the `[tests] files`, `[couple] global` and `[dead]
/// roots` lists.
fn configure(dir: &Path, patterns: &[&str]) {
    let list = serde_json::to_string(patterns).unwrap();
    write(
        dir,
        "footprint.toml",
        &format!(
            "[tests]\nfiles = {list}\n\n[couple]\nglobal = {list}\n\n\
             [dead]\nkind = \"application\"\nroots = {list}\n"
        ),
    );
}

fn fp(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(cwd)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(args)
        .output()
        .unwrap()
}

fn json(cwd: &Path, args: &[&str]) -> Value {
    let out = fp(cwd, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// What a measurement says of each file of `repo`, by its path from there: the files that are
/// tests, and the files with no dead definition.
struct Measured {
    seen: BTreeSet<String>,
    tests: BTreeSet<String>,
    rooted: BTreeSet<String>,
}

fn measure(repo: &Path, cwd: &Path, paths: &[&str]) -> Measured {
    let mut args = vec!["--json", "--no-history", "--no-agents"];
    args.extend(paths);
    let v = json(cwd, &args);
    let mut m = Measured {
        seen: BTreeSet::new(),
        tests: BTreeSet::new(),
        rooted: BTreeSet::new(),
    };
    for f in v["files"].as_array().unwrap() {
        let path = cwd.join(f["path"].as_str().unwrap());
        let path = std::fs::canonicalize(path).unwrap();
        let path = path.strip_prefix(repo).unwrap_or(&path);
        let path = path.to_str().unwrap().to_owned();
        if f["is_test"].as_bool().unwrap() {
            m.tests.insert(path.clone());
        }
        if f["dead"].as_array().is_none_or(Vec::is_empty) {
            m.rooted.insert(path.clone());
        }
        m.seen.insert(path);
    }
    m
}

fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|p| (*p).to_owned()).collect()
}

/// The files `fp couple` calls global: one branch changes each, and one none of them.
fn global(cwd: &Path) -> BTreeSet<String> {
    let mut args = vec!["couple", "--json", "--queue", "--no-agents", "other"];
    let branches: Vec<String> = (0..FILES.len()).map(|i| format!("b{i}")).collect();
    args.extend(branches.iter().map(String::as_str));
    let v = json(cwd, &args);
    let mut found = BTreeSet::new();
    for pair in v["pairs"].as_array().unwrap() {
        if pair["a"] != "other" {
            continue;
        }
        let i = branches.iter().position(|b| pair["b"] == b.as_str());
        let is_global = pair["signals"].as_array().unwrap().iter().any(|s| {
            s["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r.as_str().unwrap().contains("which every build reads"))
        });
        if is_global {
            found.insert(FILES[i.unwrap()].to_owned());
        }
    }
    found
}

fn branches(repo: &Path) {
    for (i, path) in FILES.iter().enumerate() {
        git(repo, &["checkout", "-q", "-b", &format!("b{i}"), "main"]);
        write(
            repo,
            path,
            &format!("def f{i}():\n    return {}\n", i + 100),
        );
        git(repo, &["commit", "-q", "-a", "-m", "change"]);
        git(repo, &["checkout", "-q", "main"]);
    }
    git(repo, &["checkout", "-q", "-b", "other", "main"]);
    write(repo, "unrelated.txt", "x\n");
    git(repo, &["add", "unrelated.txt"]);
    git(repo, &["commit", "-q", "-m", "other"]);
    git(repo, &["checkout", "-q", "main"]);
}

#[test]
fn tests_files_reads_the_table_as_gitignore_does() {
    let repo = repository("tests-table");
    for (patterns, named) in TABLE {
        configure(&repo, patterns);
        let m = measure(&repo, &repo, &[]);
        assert_eq!(m.seen.len(), FILES.len());
        assert_eq!(m.tests, set(named), "[tests] files = {patterns:?}");
    }
}

#[test]
fn dead_roots_reads_the_table_as_gitignore_does() {
    let repo = repository("dead-table");
    for (patterns, named) in TABLE {
        configure(&repo, patterns);
        let m = measure(&repo, &repo, &[]);
        assert_eq!(m.rooted, set(named), "[dead] roots = {patterns:?}");
    }
}

#[test]
fn couple_global_reads_the_table_as_gitignore_does() {
    let repo = repository("couple-table");
    branches(&repo);
    for (patterns, named) in TABLE {
        configure(&repo, patterns);
        assert_eq!(global(&repo), set(named), "[couple] global = {patterns:?}");
    }
}

/// The patterns of the tests that move about: anchored ones, which a path counted from
/// anywhere but the root gets wrong.
const ANCHORED: &[&str] = &["src/*.py", "/gen.py", "sub/docs/"];
const NAMED: &[&str] = &["gen.py", "src/a.py", "sub/docs/d.py"];

/// Each way of starting fp at `repo`: the directory, and the paths named.
const STARTS: &[(&str, &[&str])] = &[
    ("", &[]),
    ("", &["src"]),
    ("", &["src/a.py"]),
    ("", &["gen.py", "sub"]),
    ("src", &[]),
    ("src", &[".."]),
    ("src", &["a.py"]),
    ("src/deep", &["../a.py"]),
    ("sub", &["docs/d.py"]),
    ("sub", &["gen.py"]),
];

fn same_from_everywhere(repo: &Path) {
    for (dir, paths) in STARTS {
        let m = measure(repo, &repo.join(dir), paths);
        assert!(!m.seen.is_empty(), "{dir} {paths:?}");
        let expected: BTreeSet<String> = set(NAMED).intersection(&m.seen).cloned().collect();
        assert_eq!(m.tests, expected, "[tests] files from {dir:?} of {paths:?}");
        assert_eq!(m.rooted, expected, "[dead] roots from {dir:?} of {paths:?}");
    }
}

#[test]
fn a_subdirectory_or_a_single_file_answers_as_the_root_does() {
    let repo = repository("starts");
    branches(&repo);
    configure(&repo, ANCHORED);
    same_from_everywhere(&repo);
    for dir in ["", "src", "sub/docs"] {
        assert_eq!(global(&repo.join(dir)), set(NAMED), "from {dir:?}");
    }
}

#[test]
fn a_worktree_answers_as_its_repository_does() {
    let repo = repository("worktree");
    branches(&repo);
    configure(&repo, ANCHORED);
    git(&repo, &["add", "footprint.toml"]);
    git(&repo, &["commit", "-q", "-m", "settings"]);
    // Inside the repository, where a path counted from the outer root would be wrong.
    git(&repo, &["worktree", "add", "-q", "--detach", "wt", "main"]);
    let tree = repo.join("wt");
    same_from_everywhere(&tree);
    assert_eq!(global(&tree.join("src")), set(NAMED));
}

#[test]
fn a_path_outside_the_repository_is_named_by_no_setting() {
    let repo = repository("outside-repo");
    let outside = scratch("outside-other");
    fixture(&outside);
    configure(&repo, &["gen.py"]);
    let m = measure(&repo, &repo, &[".", outside.join("sub").to_str().unwrap()]);
    let other = outside.join("sub/gen.py").to_str().unwrap().to_owned();
    assert!(m.seen.contains(&other));
    assert_eq!(m.tests, set(&["gen.py", "sub/gen.py"]));
    assert_eq!(m.rooted, set(&["gen.py", "sub/gen.py"]));
}

#[test]
fn outside_a_repository_paths_count_from_the_directory_measured() {
    let dir = scratch("no-repo");
    fixture(&dir);
    configure(&dir, ANCHORED);
    let above = dir.parent().unwrap();
    let name = dir.file_name().unwrap().to_str().unwrap();
    for (cwd, path) in [(dir.as_path(), "."), (above, name)] {
        let m = measure(&dir, cwd, &[path]);
        assert_eq!(m.tests, set(NAMED), "from {cwd:?}");
        assert_eq!(m.rooted, set(NAMED), "from {cwd:?}");
    }
    // A file named by itself counts from its own directory.
    configure(&dir, &["/a.py"]);
    let config = dir.join("footprint.toml");
    let m = measure(
        &dir,
        &dir,
        &["src/a.py", "--config", config.to_str().unwrap()],
    );
    assert_eq!(m.tests, set(&["src/a.py"]));
    assert_eq!(m.rooted, set(&["src/a.py"]));
}

#[test]
fn of_the_dead_roots_for_a_definition_the_last_that_matches_wins() {
    let repo = scratch("names");
    git(&repo, &["init", "-q"]);
    write(
        &repo,
        "src/a.py",
        "def f():\n    return 1\n\n\ndef g():\n    return 2\n",
    );
    let dead = |roots: &[&str]| -> Vec<String> {
        configure(&repo, &[]);
        let list = serde_json::to_string(roots).unwrap();
        write(
            &repo,
            "footprint.toml",
            &format!("[dead]\nkind = \"application\"\nroots = {list}\n"),
        );
        let v = json(&repo, &["--json", "--no-history", "--no-agents"]);
        v["files"][0]["dead"]
            .as_array()
            .map(|d| {
                d.iter()
                    .map(|d| d["name"].as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let none: [&str; 0] = [];
    assert_eq!(dead(&["src/a.py", "!src/a.py::g"]), ["g"]);
    assert_eq!(dead(&["!src/a.py::g", "src/a.py"]), none);
    assert_eq!(dead(&["src/a.py::g", "!src/a.py"]), ["f", "g"]);
    assert_eq!(dead(&["!src/a.py", "src/a.py::g"]), ["f"]);
    assert_eq!(dead(&["src/", "!a.py", "src/a.py::f"]), ["g"]);
    // The name is no pattern.
    assert_eq!(dead(&["src/a.py::*"]), ["f", "g"]);
}

#[test]
fn a_bad_pattern_names_its_setting() {
    let repo = repository("bad");
    branches(&repo);
    for (toml, setting, args) in [
        (
            "[tests]\nfiles = [\"[\"]\n",
            "[tests] files",
            &["--no-history", "--no-agents"][..],
        ),
        (
            "[dead]\nroots = [\"[::f\"]\n",
            "[dead] roots",
            &["--no-history", "--no-agents"][..],
        ),
        (
            "[couple]\nglobal = [\"[\"]\n",
            "[couple] global",
            &["couple", "--no-agents", "b0", "b1"][..],
        ),
    ] {
        write(&repo, "footprint.toml", toml);
        let out = fp(&repo, args);
        assert!(!out.status.success(), "{setting}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains(setting) && err.contains("bad pattern \"[\""),
            "{setting}: {err}"
        );
    }
}

/// A second name for `dir`.
#[cfg(unix)]
fn link(tag: &str, dir: &Path) -> PathBuf {
    let link = scratch(tag).join("link");
    std::os::unix::fs::symlink(dir, &link).unwrap();
    link
}

#[cfg(unix)]
#[test]
fn a_symlinked_repository_answers_as_the_repository_does() {
    let repo = repository("linked");
    configure(&repo, ANCHORED);
    let link = link("linked-to", &repo);
    // By name: a directory fp is started in is already the one the link leads to.
    let above = link.parent().unwrap();
    for path in [link.clone(), link.join("src")] {
        let m = measure(&repo, above, &[path.to_str().unwrap()]);
        assert!(!m.seen.is_empty());
        let named = |all: &BTreeSet<String>| {
            all.iter()
                .filter(|f| NAMED.contains(&f.as_str()))
                .cloned()
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(m.tests, named(&m.seen), "{path:?}");
        assert_eq!(m.rooted, named(&m.seen), "{path:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_second_route_to_a_file_in_one_call_is_named_too() {
    let repo = repository("routes");
    configure(&repo, &["src/a.py"]);
    let link = link("routes-to", &repo);
    // The repository is found by the first path, the second goes to it another way.
    let m = measure(&repo, &repo, &["docs", link.join("src").to_str().unwrap()]);
    assert!(m.seen.contains("src/a.py"), "{:?}", m.seen);
    assert_eq!(m.tests, set(&["src/a.py"]));
    assert_eq!(m.rooted, set(&["src/a.py"]));
}

#[test]
fn of_two_repositories_in_one_call_the_first_ones_settings_name_no_file_of_the_other() {
    let repo = repository("first-of-two");
    let other = repository("second-of-two");
    configure(&repo, &["gen.py"]);
    configure(&other, &["src/a.py"]);
    let m = measure(&repo, &repo, &[".", other.to_str().unwrap()]);
    assert!(m.seen.contains(other.join("src/a.py").to_str().unwrap()));
    assert_eq!(m.tests, set(&["gen.py", "sub/gen.py"]));
    assert_eq!(m.rooted, set(&["gen.py", "sub/gen.py"]));
}

#[test]
fn outside_a_repository_each_directory_measured_is_one_paths_count_from() {
    let first = scratch("two-first");
    let second = scratch("two-second");
    fixture(&first);
    fixture(&second);
    // Roots alone: a file `[tests] files` named would have no dead definition either way.
    write(
        &first,
        "footprint.toml",
        "[dead]\nkind = \"application\"\nroots = [\"/gen.py\"]\n",
    );
    let m = measure(&first, &first, &[".", second.to_str().unwrap()]);
    let other = second.join("gen.py").to_str().unwrap().to_owned();
    assert_eq!(m.rooted, set(&["gen.py", &other]));
}
