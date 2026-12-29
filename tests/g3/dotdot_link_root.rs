//! A root given as `link/..`, where the link leads into another repository, is that repository
//! (the kernel's reading): its settings apply to the files, and the paths printed exist.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .status()
        .unwrap();
    assert!(ok.success());
}

const GUARD: &str = "\n\nif __name__ == \"__main__\":\n    pass\n";

/// `base/B` and `base/A` hold the same files: `keep.py`, `ex.py`, `gen.py`, `tst.py`, `rt.py`
/// (each one unused function plus a main guard). B is a repository whose `footprint.toml`
/// leaves `ex.py` out, makes `tst.py` a test file and `rt.py` a dead-code root, and whose
/// `.gitattributes` marks `gen.py` generated. A is a plain directory with no settings and a link
/// `lnk` -> `../B/sub`. The kernel reads `A/lnk/..` as B; the text as A.
fn fixture(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("fp-lk-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for d in ["A", "B"] {
        for n in ["keep", "ex", "gen", "tst", "rt"] {
            let p = base.join(d).join(format!("{n}.py"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, format!("def {n}():\n    return 1{GUARD}")).unwrap();
        }
    }
    std::fs::create_dir_all(base.join("B/sub")).unwrap();
    std::fs::write(
        base.join("B/footprint.toml"),
        "[paths]\nexclude = [\"ex.py\"]\n[tests]\nfiles = [\"tst.py\"]\n[dead]\nroots = [\"rt.py\"]\n",
    )
    .unwrap();
    std::fs::write(base.join("B/.gitattributes"), "gen.py linguist-generated\n").unwrap();
    std::os::unix::fs::symlink("../B/sub", base.join("A/lnk")).unwrap();
    git(&base.join("B"), &["init", "-q"]);
    git(&base.join("B"), &["add", "-A"]);
    git(&base.join("B"), &["commit", "-qm", "x"]);
    base
}

/// A repository `R` holding a Cargo workspace package `B` with `B/sub/x.py`, and a separate
/// repository `A` with a link `lnk` -> `../R/B/sub`. `R`'s settings make `x.py` a test file and
/// `R`'s workspace gives it a test selection. The kernel reads `A/lnk/../sub/x.py` as
/// `R/B/sub/x.py`; the text as `A/sub/x.py`.
fn show_fixture(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("fp-lk-show-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let r = base.join("R");
    let write = |path: PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        r.join("footprint.toml"),
        "[tests]\nfiles = [\"B/sub/x.py\"]\n",
    );
    write(
        r.join("Cargo.toml"),
        "[workspace]\nmembers = [\"B\"]\nresolver = \"2\"\n",
    );
    write(
        r.join("B/Cargo.toml"),
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(
        r.join("B/src/lib.rs"),
        "pub fn f() -> u8 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn f() {\n        assert_eq!(super::f(), 1);\n    }\n}\n",
    );
    write(r.join("B/sub/x.py"), "def x():\n    return 1\n");
    git(&r, &["init", "-q"]);
    git(&r, &["add", "-A"]);
    git(&r, &["commit", "-qm", "x"]);
    let a = base.join("A");
    write(
        a.join("footprint.toml"),
        "[paths]\nexclude = [\"B/sub/x.py\"]\n",
    );
    std::os::unix::fs::symlink("../R/B/sub", a.join("lnk")).unwrap();
    git(&a, &["init", "-q"]);
    git(&a, &["add", "-A"]);
    git(&a, &["commit", "-qm", "x"]);
    base
}

/// `fp --json ARGS` from `base/cwd`: the JSON output.
fn run_json(base: &Path, cwd: &str, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(base.join(cwd))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fp {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// `fp --json ARGS` from `base/cwd`: the files of the output.
fn files(base: &Path, cwd: &str, args: &[&str]) -> Vec<Value> {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(base.join(cwd))
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    v["files"].as_array().unwrap().clone()
}

/// The file names (not the directories) of `files`, sorted.
fn names(files: &[Value]) -> Vec<String> {
    let mut n: Vec<String> = files
        .iter()
        .map(|f| {
            f["path"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    n.sort();
    n
}

#[test]
fn a_link_root_applies_paths_exclude_of_the_repository_the_kernel_reaches() {
    let base = fixture("excl");
    let n = names(&files(&base, "A", &["lnk/.."]));
    assert!(!n.contains(&"ex.py".to_owned()), "{n:?}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_link_root_applies_gitattributes_of_the_repository_the_kernel_reaches() {
    let base = fixture("attr");
    let n = names(&files(&base, "A", &["lnk/.."]));
    assert!(!n.contains(&"gen.py".to_owned()), "{n:?}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_link_root_applies_tests_files_of_the_repository_the_kernel_reaches() {
    let base = fixture("tests");
    let f = files(&base, "A", &["lnk/.."]);
    let t = |name: &str| {
        f.iter()
            .find(|x| x["path"].as_str().unwrap().ends_with(name))
            .map(|x| x["is_test"].as_bool().unwrap())
    };
    assert_eq!(t("tst.py"), Some(true));
    assert_eq!(t("keep.py"), Some(false));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_link_root_applies_dead_roots_of_the_repository_the_kernel_reaches() {
    let base = fixture("roots");
    let f = files(&base, "A", &["lnk/.."]);
    let dead = |name: &str| {
        f.iter()
            .find(|x| x["path"].as_str().unwrap().ends_with(name))
            .map(|x| x["dead"].as_array().map_or(0, Vec::len))
    };
    // `rt.py` is a root of B's settings: its function isn't dead; `keep.py`'s is.
    assert_eq!(dead("rt.py"), Some(0));
    assert_eq!(dead("keep.py"), Some(1));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_link_root_prints_the_paths_of_files_that_exist() {
    let base = fixture("exist");
    let f = files(&base, "A", &["lnk/.."]);
    assert!(!f.is_empty());
    for x in &f {
        let p = x["path"].as_str().unwrap();
        assert!(base.join("A").join(p).exists(), "{p}");
        assert!(p.contains("/B/") || p.starts_with("../B/"), "{p}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn the_same_place_given_twice_is_counted_once() {
    let base = fixture("twice");
    let once = names(&files(&base, "A", &["lnk/.."]));
    let twice = names(&files(&base, "A", &["lnk/..", "../B"]));
    assert_eq!(once, twice);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn the_build_script_of_the_repository_the_kernel_reaches_is_the_one_read() {
    let base = std::env::temp_dir().join(format!("fp-lk-bs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let script = "fn main() {\n    let stem = \"a\";\n    \
        let _ = format!(\"    Migration {{ step: m{stem}::STEP }},\\n\");\n}\n";
    let steps = "const STEP: u32 = 1;\nconst OTHER: u32 = 2;\n";
    // B's crate has the default `build.rs`; A's names another script, which says nothing of STEP.
    for (p, t, build) in [("B", script, ""), ("A", script, "build = \"other.rs\"\n")] {
        for (name, text) in [
            (
                "crate/Cargo.toml",
                format!("[package]\nname = \"x\"\nversion = \"0.1.0\"\n{build}"),
            ),
            ("crate/src/main.rs", "fn main() {}\n".to_owned()),
            ("crate/src/migrations/0001_a.rs", steps.to_owned()),
            ("crate/build.rs", script.to_owned()),
            ("crate/other.rs", "fn main() {}\n".to_owned()),
        ] {
            let f = base.join(p).join(name);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
        let _ = t;
    }
    std::os::unix::fs::symlink("../B/crate", base.join("A/lnk")).unwrap();
    for r in ["A", "B"] {
        git(&base.join(r), &["init", "-q"]);
        git(&base.join(r), &["add", "-A"]);
        git(&base.join(r), &["commit", "-qm", "x"]);
    }
    let dead = |cwd: &str, arg: &str| -> Vec<String> {
        let out = Command::new(env!("CARGO_BIN_EXE_fp"))
            .current_dir(base.join(cwd))
            .args(["--json", arg])
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut d: Vec<String> = v["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["path"].as_str().unwrap().ends_with("0001_a.rs"))
            .flat_map(|f| f["dead"].as_array().cloned().unwrap_or_default())
            .map(|d| d["name"].as_str().unwrap().to_owned())
            .collect();
        d.sort();
        d
    };
    // In B itself STEP is used by B's script. Through `lnk/..` (the kernel reads B) the same.
    let alone = dead("B", ".");
    assert_eq!(alone, ["OTHER"]);
    assert_eq!(dead("A", "lnk/.."), alone);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn show_reads_a_file_through_a_link_dotdot_in_the_repository_the_kernel_reaches() {
    let base = show_fixture("show");
    let real = base.join("R/B/sub/x.py");
    let real = real.to_str().unwrap();
    let shown_link = run_json(&base, "A", &["show", "--json", "lnk/../sub/x.py"]);
    let shown_real = run_json(&base, "A", &["show", "--json", real]);
    assert_eq!(shown_link, shown_real);
    assert_eq!(shown_link["file"]["is_test"], Value::Bool(true));
    assert_eq!(shown_link["file"]["path"], Value::String(real.to_owned()));
    let selected = shown_link["selected"].as_array().expect("selection");
    assert_eq!(selected[0], Value::String("cargo-test".to_owned()));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn plan_reads_a_file_through_a_link_dotdot_in_the_repository_the_kernel_reaches() {
    let base = show_fixture("plan");
    let real = base.join("R/B/sub/x.py");
    let real = real.to_str().unwrap();
    let planned_link = run_json(&base, "A", &["plan", "--json", "lnk/../sub/x.py"]);
    let planned_real = run_json(&base, "A", &["plan", "--json", real]);
    assert_eq!(planned_link, planned_real);
    let files = planned_link["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["file"], Value::String(real.to_owned()));
    assert!(planned_link.get("not_measured").is_none());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn show_and_plan_with_a_root_through_a_link_dotdot_answer_as_from_the_real_root() {
    let base = show_fixture("root");
    let real = base.join("R/B/sub/x.py");
    let real = real.to_str().unwrap();
    let real_root = base.join("R/B");
    let real_root = real_root.to_str().unwrap();
    for cmd in ["show", "plan"] {
        let through_link = run_json(&base, "A", &[cmd, "--json", "--root", "lnk/..", real]);
        let through_real = run_json(&base, "A", &[cmd, "--json", "--root", real_root, real]);
        assert_eq!(through_link, through_real, "{cmd}");
    }
    let _ = std::fs::remove_dir_all(&base);
}
