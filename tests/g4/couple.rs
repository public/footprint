//! `fp couple` on a small repository built in a temporary directory: each signal alone, then
//! all of them, and the JSON a merge queue reads.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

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

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

fn commit(dir: &Path, files: &[(&str, &str)], message: &str) {
    write(dir, files);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

/// A branch off main with one commit.
fn branch(dir: &Path, name: &str, files: &[(&str, &str)]) {
    git(dir, &["checkout", "-q", "-b", name, "main"]);
    commit(dir, files, name);
    git(dir, &["checkout", "-q", "main"]);
}

const ALPHA: &str = "def alpha():\n    return 1\n";

/// main: core/a.py and far/z.py changed together ten times (so each is the other's partner),
/// core/b.py imports core/a.py, lib/rules.py defines `parse_rule`, and more files to change.
fn repository() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-couple-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    let lines: String = (1..=30).map(|i| format!("v{i} = {i}\n")).collect();
    commit(
        &dir,
        &[
            ("core/a.py", ALPHA),
            ("far/z.py", "def zed():\n    return 0\n"),
            (
                "core/b.py",
                "from core.a import alpha\n\n\ndef beta():\n    return alpha()\n",
            ),
            ("core/c.py", &lines),
            ("lib/rules.py", "def parse_rule(text):\n    return text\n"),
            ("app/use.py", "def run():\n    return 1\n"),
            ("dir1/p.py", "P = 1\n"),
            ("dir1/q.py", "Q = 1\n"),
            ("mod/m.py", "M = 1\n"),
            ("tests/test_m.py", "def test_m():\n    assert True\n"),
            ("deep/er/and/deeper/one.py", "ONE = 1\n"),
            ("other/place/entirely/over/there/two.py", "TWO = 1\n"),
            ("requirements.txt", "requests\n"),
            ("setup.py", "from setuptools import setup\nsetup()\n"),
        ],
        "initial",
    );
    for i in 0..10 {
        commit(
            &dir,
            &[
                ("core/a.py", &format!("{ALPHA}A{i} = {i}\n")),
                ("far/z.py", &format!("def zed():\n    return {i}\n")),
            ],
            &format!("together {i}"),
        );
    }
    dir
}

fn couple(dir: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(dir)
        .args(["couple", "--json", "--no-agents"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The pair's score and, by kind, its signals' strengths and reasons.
fn pair(v: &Value, i: usize) -> (f64, Vec<(String, f64, Vec<String>)>) {
    let p = &v["pairs"][i];
    let signals = p["signals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["kind"].as_str().unwrap().to_owned(),
                s["strength"].as_f64().unwrap(),
                s["reasons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r.as_str().unwrap().to_owned())
                    .collect(),
            )
        })
        .collect();
    (p["score"].as_f64().unwrap(), signals)
}

fn kinds(signals: &[(String, f64, Vec<String>)]) -> Vec<&str> {
    let mut k: Vec<&str> = signals.iter().map(|s| s.0.as_str()).collect();
    k.sort();
    k
}

fn reasons<'a>(signals: &'a [(String, f64, Vec<String>)], kind: &str) -> &'a [String] {
    &signals.iter().find(|s| s.0 == kind).unwrap().2
}

#[test]
fn each_signal_alone_then_a_queue() {
    let dir = repository();
    let mut c_lines: Vec<String> = (1..=30).map(|i| format!("v{i} = {i}\n")).collect();
    let edit = |line: usize, to: &str| {
        let mut l = c_lines.clone();
        l[line - 1] = format!("{to}\n");
        l.concat()
    };
    // 1. Shared files: the same file, different lines, then the same line.
    branch(&dir, "s-top", &[("core/c.py", &edit(2, "v2 = 20"))]);
    branch(&dir, "s-bottom", &[("core/c.py", &edit(28, "v28 = 280"))]);
    branch(&dir, "s-clash", &[("core/c.py", &edit(2, "v2 = 99"))]);
    // 2. Tree: the same directory; a test and the code it tests; a global file.
    branch(&dir, "t-p", &[("dir1/p.py", "P = 2\n")]);
    branch(&dir, "t-q", &[("dir1/q.py", "Q = 2\n")]);
    branch(
        &dir,
        "t-test",
        &[("tests/test_m.py", "def test_m():\n    assert 1\n")],
    );
    branch(&dir, "t-code", &[("mod/m.py", "M = 2\n")]);
    branch(&dir, "g-req", &[("requirements.txt", "requests\nrich\n")]);
    branch(&dir, "g-both", &[("requirements.txt", "requests\nclick\n")]);
    // 3. Co-change: files that changed together ten times, in directories two steps apart.
    branch(&dir, "c-a", &[("core/a.py", &format!("{ALPHA}A = 1\n"))]);
    branch(&dir, "c-z", &[("far/z.py", "def zed():\n    return 99\n")]);
    // 4. Imports: core/b.py imports core/a.py.
    branch(
        &dir,
        "i-b",
        &[(
            "core/b.py",
            "from core.a import alpha\n\n\ndef beta():\n    return alpha() + 1\n",
        )],
    );
    // 5. Symbols: one renames what the other starts to call.
    branch(
        &dir,
        "y-rename",
        &[("lib/rules.py", "def parse_rules(text):\n    return text\n")],
    );
    branch(
        &dir,
        "y-use",
        &[(
            "app/use.py",
            "from lib.rules import parse_rule\n\n\ndef run():\n    return parse_rule('x')\n",
        )],
    );
    // Nothing in common.
    branch(&dir, "n-one", &[("deep/er/and/deeper/one.py", "ONE = 2\n")]);
    branch(
        &dir,
        "n-two",
        &[("other/place/entirely/over/there/two.py", "TWO = 2\n")],
    );
    c_lines.clear();

    let run = |a: &str, b: &str| {
        let v = couple(&dir, &[a, b]);
        assert_eq!(v["schema_version"], 1);
        assert_eq!(v["base"], "main");
        pair(&v, 0)
    };

    let (score, s) = run("s-top", "s-bottom");
    assert_eq!(kinds(&s), ["shared_files", "tree"]);
    assert!(reasons(&s, "shared_files")[0].contains("both change core/c.py (different lines)"));
    assert!(score > 0.5 && score < 0.9, "{score}");

    let (clash, s) = run("s-top", "s-clash");
    assert!(reasons(&s, "shared_files")[0].contains("both change line 2 of core/c.py"));
    assert!(clash > 0.9, "{clash}");
    assert!(clash > score);

    let (_, s) = run("t-p", "t-q");
    assert_eq!(kinds(&s), ["tree"]);
    assert!(reasons(&s, "tree")[0].contains("same directory"));

    let (_, s) = run("t-test", "t-code");
    assert!(
        reasons(&s, "tree")
            .iter()
            .any(|r| r.contains("tests/test_m.py, which tests mod/m.py"))
    );

    let (_, s) = run("g-req", "n-one");
    assert!(
        reasons(&s, "tree")[0].contains("g-req changes requirements.txt, which every build reads")
    );
    let (global_both, s) = run("g-req", "g-both");
    assert!(reasons(&s, "tree")[0].contains("both change requirements.txt"));
    // A global file both change is a global file, not a shared one.
    assert!(!kinds(&s).contains(&"shared_files"));
    assert!(global_both >= 0.5);

    let (_, s) = run("c-a", "c-z");
    assert!(reasons(&s, "co_change")[0].contains("changed together with"));
    assert!(reasons(&s, "co_change")[0].contains("100% of its changes"));

    let (_, s) = run("i-b", "c-a");
    assert!(
        reasons(&s, "imports")[0]
            .contains("core/b.py, changed by i-b, imports core/a.py, changed by c-a")
    );

    let (rename, s) = run("y-rename", "y-use");
    assert!(kinds(&s).contains(&"symbols") && !kinds(&s).contains(&"shared_files"));
    assert!(
        reasons(&s, "symbols")[0].contains(
            "app/use.py uses parse_rule, which y-rename removes or renames in lib/rules.py"
        )
    );
    assert!(rename > 0.5);

    // No signal: score 0, and the text never claims safety.
    let (zero, s) = run("n-one", "n-two");
    assert_eq!((zero, s.len()), (0.0, 0));
    let text = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .args(["couple", "--no-agents", "n-one", "n-two"])
        .output()
        .unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("no signal fired"), "{text}");
    assert!(text.contains("not a claim of safety"), "{text}");

    // A queue scores every pair, in the order given, and the text lists the likeliest first.
    let v = couple(&dir, &["--queue", "s-top", "s-clash", "n-one", "n-two"]);
    let pairs: Vec<(&str, &str)> = v["pairs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["a"].as_str().unwrap(), p["b"].as_str().unwrap()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("s-top", "s-clash"),
            ("s-top", "n-one"),
            ("s-top", "n-two"),
            ("s-clash", "n-one"),
            ("s-clash", "n-two"),
            ("n-one", "n-two"),
        ]
    );
    assert_eq!(v["branches"][0]["name"], "s-top");
    assert_eq!(v["branches"][0]["files"][0], "core/c.py");
    assert!(v["pairs"][0]["score"].as_f64().unwrap() > 0.9);
    assert_eq!(v["pairs"][5]["score"].as_f64().unwrap(), 0.0);

    // A branch that isn't there is an error, and so is one branch without --queue.
    let bad = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .args(["couple", "--no-agents", "s-top", "nope"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let one = Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .args(["couple", "--no-agents", "s-top"])
        .output()
        .unwrap();
    assert!(!one.status.success());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The tree signal in a flat layout and a deep one: two files in the same directory say
/// something only when that directory is a small part of the project.
#[test]
fn nearness_in_a_flat_directory_is_no_signal_and_in_a_deep_one_is() {
    let dir = std::env::temp_dir().join(format!("fp-couple-layout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    // Eight files in src/, which holds most of the project; two in crates/x/lib, which holds
    // a small part of it; others elsewhere.
    let mut files: Vec<(String, String)> = (1..=8)
        .map(|i| (format!("src/f{i}.py"), format!("F{i} = {i}\n")))
        .collect();
    for path in [
        "crates/x/lib/a.py",
        "crates/x/lib/b.py",
        "crates/y/lib/c.py",
        "tools/t.py",
    ] {
        files.push((path.to_owned(), "X = 1\n".to_owned()));
    }
    let initial: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    commit(&dir, &initial, "initial");
    branch(&dir, "flat-1", &[("src/f1.py", "F1 = 10\n")]);
    branch(&dir, "flat-2", &[("src/f2.py", "F2 = 20\n")]);
    branch(&dir, "deep-1", &[("crates/x/lib/a.py", "X = 10\n")]);
    branch(&dir, "deep-2", &[("crates/x/lib/b.py", "X = 20\n")]);
    branch(&dir, "far", &[("tools/t.py", "X = 30\n")]);

    let signals = |a: &str, b: &str| pair(&couple(&dir, &[a, b]), 0).1;
    // src/ holds 8 of 12 files: the same directory, and nothing to say about it.
    assert!(signals("flat-1", "flat-2").is_empty());
    // crates/x/lib holds 2 of 12: the same directory, a sixth of the project.
    let deep = signals("deep-1", "deep-2");
    assert_eq!(kinds(&deep), ["tree"]);
    assert!(
        reasons(&deep, "tree")[0]
            .contains("same directory, in crates/x/lib, 17% of the project's files")
    );
    assert!((deep[0].1 - 0.25).abs() < 0.01, "{}", deep[0].1);
    // Different top-level directories share only the root.
    assert!(signals("deep-1", "far").is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Binary files, mode-only changes and empty new files have no line hunks, but they are still
/// changes: couple names them and sees two branches changing the same one.
#[test]
fn binary_mode_only_and_empty_new_files_are_changed_files() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("fp-couple-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    commit(
        &dir,
        &[
            ("bin.dat", "\0\x01"),
            ("tool.sh", "echo hi\n"),
            ("link.txt", ""),
            ("seed.py", "S = 1\n"),
        ],
        "initial",
    );

    branch(&dir, "bin-1", &[("bin.dat", "\0\x02")]);
    branch(&dir, "bin-2", &[("bin.dat", "\0\x03")]);
    for name in ["del-1", "del-2"] {
        git(&dir, &["checkout", "-q", "-b", name, "main"]);
        git(&dir, &["rm", "-q", "bin.dat"]);
        git(&dir, &["commit", "-q", "-m", name]);
        git(&dir, &["checkout", "-q", "main"]);
    }

    for name in ["mode-1", "mode-2"] {
        git(&dir, &["checkout", "-q", "-b", name, "main"]);
        let path = dir.join("tool.sh");
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", name]);
        git(&dir, &["checkout", "-q", "main"]);
    }

    branch(&dir, "empty-1", &[("blank.txt", "")]);
    branch(&dir, "empty-2", &[("blank.txt", "")]);

    for name in ["link-1", "link-2"] {
        git(&dir, &["checkout", "-q", "-b", name, "main"]);
        std::fs::remove_file(dir.join("link.txt")).unwrap();
        std::os::unix::fs::symlink("target", dir.join("link.txt")).unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", name]);
        git(&dir, &["checkout", "-q", "main"]);
    }

    for (a, b, path, reason) in [
        (
            "bin-1",
            "bin-2",
            "bin.dat",
            "both change the binary file bin.dat",
        ),
        (
            "mode-1",
            "mode-2",
            "tool.sh",
            "both change the mode of tool.sh",
        ),
        ("empty-1", "empty-2", "blank.txt", "both add blank.txt"),
        ("link-1", "link-2", "link.txt", "both replace link.txt"),
        ("del-1", "del-2", "bin.dat", "both delete bin.dat"),
    ] {
        let v = couple(&dir, &[a, b]);
        for branch in v["branches"].as_array().unwrap() {
            let files: Vec<&str> = branch["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f.as_str().unwrap())
                .collect();
            assert!(
                files.contains(&path),
                "{} missing from {}: {files:?}",
                path,
                branch["name"]
            );
        }
        let (_, signals) = pair(&v, 0);
        assert!(
            kinds(&signals).contains(&"shared_files"),
            "{path} has no shared_files signal: {signals:?}"
        );
        assert_eq!(reasons(&signals, "shared_files"), [reason]);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A repository where old forks at main's first commit and edits line 5, main inserts ten
/// lines, new forks there and edits the same logical line (line 15), and main inserts five more
/// lines, so the same logical line is line 20 at main's head.
fn different_merge_bases_repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fp-couple-bases-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    let lines = |start: usize, count: usize| -> Vec<String> {
        (start..start + count)
            .map(|i| format!("line {i}\n"))
            .collect()
    };
    commit(&dir, &[("core/f.txt", &lines(1, 30).concat())], "initial");

    // old forks at main's first commit and edits line 5.
    git(&dir, &["checkout", "-q", "-b", "old", "main"]);
    let mut old = lines(1, 30);
    old[4] = "old line 5\n".into();
    commit(&dir, &[("core/f.txt", &old.concat())], "old edits line 5");
    git(&dir, &["checkout", "-q", "main"]);

    // main inserts ten lines above it, so that line is now 15.
    let mut at_m2 = lines(40, 10);
    at_m2.extend(lines(1, 30));
    commit(
        &dir,
        &[("core/f.txt", &at_m2.concat())],
        "main adds ten lines",
    );

    // new forks at that second main commit and edits the same logical line, now line 15.
    git(&dir, &["checkout", "-q", "-b", "new", "main"]);
    let mut new = at_m2.clone();
    new[14] = "new line 15\n".into();
    commit(&dir, &[("core/f.txt", &new.concat())], "new edits line 15");
    git(&dir, &["checkout", "-q", "main"]);

    // main inserts five more lines, so the same logical line is line 20 at main's head.
    let mut at_m3 = lines(50, 5);
    at_m3.extend(at_m2);
    commit(
        &dir,
        &[("core/f.txt", &at_m3.concat())],
        "main adds five lines",
    );
    dir
}

/// Two branches forked at different main commits, whose edits to the same logical line look
/// disjoint in their own merge bases; couple maps both onto main's current commit first.
#[test]
fn line_ranges_from_different_merge_bases_are_compared_on_one_base() {
    let dir = different_merge_bases_repo("one-base");
    let (score, signals) = pair(&couple(&dir, &["old", "new"]), 0);
    assert_eq!(
        reasons(&signals, "shared_files"),
        ["both change line 20 of core/f.txt"]
    );
    assert!(score >= 0.95, "{score}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// User git diff settings must not disable the mapping from each branch's merge base onto the
/// base's current commit: no-prefix headers or an external diff command would drop every hunk.
#[test]
fn git_diff_settings_do_not_disable_mapping_across_merge_bases() {
    let dir = different_merge_bases_repo("settings");
    for (name, value) in [("diff.noprefix", "true"), ("diff.external", "true")] {
        git(&dir, &["config", name, value]);
        let (score, signals) = pair(&couple(&dir, &["old", "new"]), 0);
        assert_eq!(
            reasons(&signals, "shared_files"),
            ["both change line 20 of core/f.txt"],
            "{name}={value}"
        );
        assert!(score >= 0.95, "{name}={value}: {score}");
        git(&dir, &["config", "--unset", name]);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Two branches that edit different lines of a file the base deleted still report different
/// lines, not a clash on the deleted file's first line.
#[test]
fn different_lines_in_a_file_the_base_deleted_stay_different() {
    let dir = std::env::temp_dir().join(format!("fp-couple-deleted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    let lines: String = (1..=30).map(|i| format!("line {i}\n")).collect();
    commit(&dir, &[("core/f.txt", &lines), ("k.txt", "k\n")], "initial");

    git(&dir, &["checkout", "-q", "-b", "old", "main"]);
    let old = lines.replace("line 5\n", "old line 5\n");
    commit(&dir, &[("core/f.txt", &old)], "old edits line 5");
    git(&dir, &["checkout", "-q", "main"]);

    commit(&dir, &[("k.txt", "k 2\n")], "main touches k");
    git(&dir, &["checkout", "-q", "-b", "new", "main"]);
    let new = lines.replace("line 20\n", "new line 20\n");
    commit(&dir, &[("core/f.txt", &new)], "new edits line 20");
    git(&dir, &["checkout", "-q", "main"]);

    git(&dir, &["rm", "-q", "core/f.txt"]);
    git(&dir, &["commit", "-q", "-m", "main deletes f"]);

    let (score, signals) = pair(&couple(&dir, &["old", "new"]), 0);
    assert_eq!(
        reasons(&signals, "shared_files"),
        ["both change core/f.txt (different lines)"]
    );
    assert!((score - 0.60).abs() < 0.01, "{score}");
    std::fs::remove_dir_all(&dir).unwrap();
}
