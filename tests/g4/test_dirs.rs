//! Where a test directory (`[tests] dirs`, and a `tests` directory by convention) counts from:
//! the nearest directory with a manifest, at or above the directory measured, looking no higher
//! than the repository's root. So a test directory measured by itself is still test code, and a
//! project of its own kept under one is still a project.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use footprint::project;
use serde_json::Value;

const FILES: [&str; 7] = [
    "tests/helpers.py",
    "tests/data/more.py",
    "tests/project/app.py",
    "pkg/tests/h.py",
    "pkg/lib.py",
    "checks/c.py",
    "src/a.py",
];

fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-testdirs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn fixture(dir: &Path) {
    for (i, path) in FILES.iter().enumerate() {
        write(dir, path, &format!("def f{i}():\n    return {i}\n"));
    }
    for manifest in ["pkg/pyproject.toml", "tests/project/pyproject.toml"] {
        write(dir, manifest, "[project]\nname = \"p\"\n");
    }
    write(
        dir,
        "footprint.toml",
        "[tests]\ndirs = [\"tests\", \"checks\"]\n",
    );
}

fn repository(tag: &str) -> PathBuf {
    let dir = scratch(tag);
    fixture(&dir);
    commit(&dir);
    dir
}

/// Make `dir` a repository holding what is in it.
fn commit(dir: &Path) {
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "initial"],
    ] {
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
}

fn json(cwd: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(cwd)
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// Whether each file measured is a test, by its path from `repo`.
fn measured(repo: &Path, cwd: &Path, paths: &[&str]) -> BTreeMap<String, bool> {
    let mut args = vec!["--json", "--no-history", "--no-agents"];
    args.extend(paths);
    let v = json(cwd, &args);
    v["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let path = std::fs::canonicalize(cwd.join(f["path"].as_str().unwrap())).unwrap();
            let path = path
                .strip_prefix(repo)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            (path, f["is_test"].as_bool().unwrap())
        })
        .collect()
}

fn expect(files: &[&str], test: bool) -> BTreeMap<String, bool> {
    files.iter().map(|f| ((*f).to_owned(), test)).collect()
}

/// What `fp plan` says of one file, which it reads by its path from the repository's root.
fn planned(repo: &Path, file: &str) -> bool {
    let v = json(
        repo,
        &["plan", "--json", "--no-history", "--no-agents", file],
    );
    let f = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["file"] == file)
        .unwrap_or_else(|| panic!("{file} is not in the plan: {v}"));
    f["is_test"].as_bool().unwrap()
}

#[test]
fn a_test_directory_measured_by_itself_is_still_test_code() {
    let repo = repository("alone");
    let all = [
        "tests/helpers.py",
        "tests/data/more.py",
        "tests/project/app.py",
    ];
    for (dir, paths, files) in [
        ("", &["tests"][..], &all[..]),
        ("tests", &[], &all),
        ("", &["tests/helpers.py"], &all[..1]),
        ("tests/data", &["more.py"], &all[1..2]),
        // Under a project of its own, from that project.
        ("", &["pkg/tests"], &["pkg/tests/h.py"]),
        ("pkg/tests", &[], &["pkg/tests/h.py"]),
        // A configured directory, as a conventional one.
        ("", &["checks"], &["checks/c.py"]),
    ] {
        assert_eq!(
            measured(&repo, &repo.join(dir), paths),
            expect(files, true),
            "{paths:?} from {dir:?}"
        );
    }
    // The other commands say the same.
    for file in ["tests/helpers.py", "pkg/tests/h.py", "checks/c.py"] {
        assert!(planned(&repo, file), "{file}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_a_test_directory_is_test_code_as_the_directory_is() {
    let repo = repository("link");
    std::fs::create_dir(repo.join("links")).unwrap();
    std::os::unix::fs::symlink("../tests/data", repo.join("links/data")).unwrap();
    assert_eq!(
        measured(&repo, &repo, &["links/data"]),
        expect(&["tests/data/more.py"], true)
    );
}

#[test]
fn a_project_of_its_own_measured_by_itself_is_no_test_for_standing_under_tests() {
    let repo = repository("own");
    for (dir, paths) in [
        ("", &["tests/project"][..]),
        ("tests/project", &[]),
        ("", &["tests/project/app.py"]),
    ] {
        assert_eq!(
            measured(&repo, &repo.join(dir), paths),
            expect(&["tests/project/app.py"], false),
            "{paths:?} from {dir:?}"
        );
    }
    // Measured with the repository, it is under tests.
    assert!(measured(&repo, &repo, &[])["tests/project/app.py"]);
}

/// What a link leads out to is outside the repository: its test directories count from the
/// directory measured, by the link as by the path there.
#[cfg(unix)]
#[test]
fn a_link_that_leads_out_of_the_repository_is_a_path_outside_it() {
    let outside = scratch("led-to");
    write(&outside, "tests/t.py", "def t():\n    return 1\n");
    write(&outside, "lib/l.py", "def l():\n    return 2\n");
    let repo = repository("leads-out");
    std::os::unix::fs::symlink(&outside, repo.join("out")).unwrap();
    let same = |cwd: &Path, path: &Path, tests: &[bool]| {
        let found = measured_tests(cwd, &[path.to_str().unwrap()]);
        assert_eq!(found, tests, "{path:?} from {cwd:?}");
    };
    // By the link, by the path there, and from inside.
    same(&repo, Path::new("out/tests"), &[false]);
    same(&repo, Path::new("out/tests/t.py"), &[false]);
    same(&repo, &outside.join("tests"), &[false]);
    same(&repo.join("out/tests"), Path::new("."), &[false]);
    // Measured from above, `tests/` is under the directory measured.
    same(&repo, Path::new("out"), &[false, true]);
    same(&repo, &outside, &[false, true]);
    same(&repo.join("out"), Path::new("."), &[false, true]);
}

#[test]
fn every_manifest_makes_a_project_of_its_directory() {
    let repo = scratch("manifests");
    let manifests = [
        (
            "Cargo.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("package.json", "{}\n"),
        ("go.mod", "module p\n"),
        ("pyproject.toml", "[project]\nname = \"p\"\n"),
        ("setup.py", ""),
        ("setup.cfg", ""),
    ];
    for (name, text) in manifests {
        write(&repo, &format!("tests/{name}-project/{name}"), text);
        write(&repo, &format!("tests/{name}-project/a.py"), "a = 1\n");
    }
    write(&repo, "tests/plain/a.py", "a = 1\n");
    commit(&repo);
    for (name, _) in manifests {
        let found = measured_tests(&repo, &[&format!("tests/{name}-project")]);
        assert!(
            !found.is_empty() && !found.contains(&true),
            "{name}: {found:?}"
        );
    }
    assert_eq!(measured_tests(&repo, &["tests/plain"]), [true]);
}

#[test]
fn a_directory_named_as_a_manifest_and_a_manifest_above_the_repository_make_none() {
    // `above/package.json`, then `above/tests/repo`: looking past the repository's root would
    // count its every file from `above`, under `tests`.
    let above = scratch("above");
    write(&above, "package.json", "{}\n");
    let repo = above.join("tests/repo");
    write(&repo, "lib/a.py", "a = 1\n");
    write(&repo, "tests/odd/Cargo.toml/notes.txt", "not a manifest\n");
    write(&repo, "tests/odd/a.py", "a = 1\n");
    commit(&repo);
    assert_eq!(measured_tests(&repo, &["lib"]), [false]);
    assert_eq!(measured_tests(&repo, &["tests/odd"]), [true]);
}

#[test]
fn a_subtree_measured_by_the_library_counts_from_the_same_place() {
    let repo = repository("library");
    for (dir, test) in [
        ("tests/data", true),
        ("tests/project", false),
        ("src", false),
    ] {
        let tree =
            project::measure_tree(&repo.join(dir), None, &Default::default(), &repo).unwrap();
        assert!(!tree.files.is_empty());
        for f in tree.files {
            assert_eq!(f.is_test, test, "{}", f.path);
        }
    }
}

#[test]
fn outside_a_repository_test_directories_count_from_the_directory_measured() {
    let dir = scratch("no-repo");
    fixture(&dir);
    assert_eq!(
        measured(&dir, &dir, &["tests/data"]),
        expect(&["tests/data/more.py"], false)
    );
    assert!(measured(&dir, &dir, &[])["tests/data/more.py"]);
    // As does a directory outside the repository measured.
    let repo = repository("with-outside");
    let out = dir.join("tests/data");
    let found = measured_tests(&repo, &["src", out.to_str().unwrap()]);
    assert_eq!(found, [false, false]);
}

/// The `is_test` of every file measured, wherever it is.
fn measured_tests(cwd: &Path, paths: &[&str]) -> Vec<bool> {
    let mut args = vec!["--json", "--no-history", "--no-agents"];
    args.extend(paths);
    json(cwd, &args)["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["is_test"].as_bool().unwrap())
        .collect()
}

#[test]
fn every_test_file_is_in_a_group_and_named_in_its_main() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let groups = ["g1", "g2", "g3", "g4"];
    for entry in std::fs::read_dir(&tests).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            panic!(
                "{} is a top-level test program; move it into tests/g1..tests/g4 and add `mod {};` to that group's main.rs",
                path.display(),
                path.file_stem().unwrap().to_string_lossy()
            );
        }
        let is_group = groups.contains(&path.file_name().unwrap().to_str().unwrap_or(""));
        if !is_group && path.is_dir() && path.join("main.rs").is_file() {
            panic!(
                "tests/{}/main.rs is a test program; move it into tests/g1..tests/g4 and add its `#[test]` functions to a module there",
                path.file_name().unwrap().to_string_lossy()
            );
        }
    }
    for group in groups {
        let dir = tests.join(group);
        let main = std::fs::read_to_string(dir.join("main.rs")).unwrap();
        let declared: Vec<&str> = main
            .lines()
            .filter_map(|l| l.strip_prefix("mod "))
            .filter_map(|l| l.strip_suffix(';'))
            .collect();
        let mut files = Vec::new();
        let mut stack = vec![dir.clone()];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                    files.push(path);
                }
            }
        }
        files.sort();
        for path in files {
            if path == dir.join("main.rs") {
                continue;
            }
            let rel = path.strip_prefix(&dir).unwrap();
            if rel.components().count() != 1 {
                panic!(
                    "tests/{group}/{} is in a sub-directory; move it directly into tests/{group} and add `mod {};` to tests/{group}/main.rs",
                    rel.display(),
                    path.file_stem().unwrap().to_string_lossy()
                );
            }
            let name = path.file_stem().unwrap().to_str().unwrap();
            assert!(
                declared.contains(&name),
                "tests/{group}/{name}.rs is not compiled because tests/{group}/main.rs has no `mod {name};`; add `mod {name};` to tests/{group}/main.rs"
            );
        }
    }
}
