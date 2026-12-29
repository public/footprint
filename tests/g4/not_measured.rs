//! Changes `fp calibrate` or `fp validate` could not measure are counted and reported, and
//! their reasons are readable next to the progress line.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

const BASE: i64 = 1_767_225_600; // 2026-01-01 00:00 UTC
const DAY: i64 = 86_400;
const BAD_CONFIG: &str = "[tests]\nmax_step = 2\n";

fn at(day: i64, hour: i64) -> i64 {
    BASE + day * DAY + hour * 3_600
}

fn git(root: &Path, args: &[&str], time: i64) {
    let date = format!("@{time}");
    let out = Command::new("git")
        .current_dir(root)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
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
}

fn head(root: &Path) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn init(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"], at(0, 0));
    std::fs::write(root.join("code.py"), "def base():\n    return 0\n").unwrap();
    std::fs::write(
        root.join("test_code.py"),
        "def test_base():\n    assert True\n",
    )
    .unwrap();
    git(&root, &["add", "-A"], at(0, 0));
    git(&root, &["commit", "-q", "-m", "start"], at(0, 0));
    root
}

fn append_code(root: &Path, name: &str) {
    let path = root.join("code.py");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!("def {name}():\n    return 0\n"));
    std::fs::write(&path, text).unwrap();
}

fn commit(root: &Path, time: i64, message: &str) -> String {
    git(root, &["add", "-A"], time);
    git(root, &["commit", "-q", "-m", message], time);
    head(root)
}

fn fp(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args(args)
        .output()
        .unwrap()
}

struct Fixture {
    root: PathBuf,
    bad: Vec<String>,
}

fn assert_clean_reason(stderr: &str, bad: &str) {
    let needle = format!("fp: this {bad}: ");
    let idx = stderr
        .find(&needle)
        .unwrap_or_else(|| panic!("no reason for {bad} in {stderr:?}"));
    assert!(
        idx == 0 || stderr.as_bytes()[idx - 1] == b'\n',
        "reason glued to progress: {:?}",
        &stderr[idx.saturating_sub(120)..(idx + needle.len()).min(stderr.len())]
    );
    assert!(
        stderr[idx..].contains("unknown field `max_step`"),
        "reason misses the TOML error: {}",
        &stderr[idx..]
    );
}

/// 31 old code changes (used), one change touching only a test file (without code), three
/// commits with a bad `footprint.toml` (not measured) each followed by a good cleanup change
/// (used), one young code change (too young), and a docs HEAD.
fn skip_fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let root = init("not-measured-skip-fixture");
        for day in 1..=32 {
            append_code(&root, &format!("old{day}"));
            commit(&root, at(day, 0), &format!("old {day}"));
        }
        let mut text = std::fs::read_to_string(root.join("test_code.py")).unwrap();
        text.push_str("def test_extra():\n    assert True\n");
        std::fs::write(root.join("test_code.py"), text).unwrap();
        commit(&root, at(40, 0), "test only");

        let mut bad = Vec::new();
        for (i, day) in [50, 60, 70].into_iter().enumerate() {
            append_code(&root, &format!("bad{i}"));
            std::fs::write(root.join("footprint.toml"), BAD_CONFIG).unwrap();
            bad.push(commit(&root, at(day, 0), &format!("bad config {i}")));
            append_code(&root, &format!("cleanup{i}"));
            std::fs::remove_file(root.join("footprint.toml")).unwrap();
            commit(&root, at(day + 1, 0), &format!("cleanup {i}"));
        }
        append_code(&root, "young");
        let young = commit(&root, at(120, 0), "young change");
        // A fixed HEAD date after the bad-config cleanups and the young change.
        std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
        commit(&root, at(140, 0), "docs");
        assert_ne!(young, bad[0]);
        Fixture { root, bad }
    })
}

#[test]
fn calibrate_counts_and_reports_changes_it_could_not_measure() {
    let fx = skip_fixture();
    let dump = Path::new(env!("CARGO_TARGET_TMPDIR")).join("not-measured-dump.jsonl");
    let _ = std::fs::remove_file(&dump);
    let out = fp(&[
        "calibrate",
        "--root",
        fx.root.to_str().unwrap(),
        "--dump",
        dump.to_str().unwrap(),
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");

    let first = stdout.lines().next().unwrap();
    assert!(
        first.starts_with("37 changes measured, 35 used, from "),
        "{first}"
    );
    assert!(first.ends_with("; 0 of them fixed later"), "{first}");
    let added = "left out: 3 more changes fp couldn't measure (the reasons are printed above)";
    assert_eq!(
        stdout.lines().filter(|l| *l == added).count(),
        1,
        "{stdout}"
    );

    let measured_total: usize = first.split_whitespace().next().unwrap().parse().unwrap();
    let used: usize = first
        .split_whitespace()
        .nth(3)
        .unwrap()
        .trim_end_matches(',')
        .parse()
        .unwrap();
    let without: usize = stdout
        .lines()
        .find(|l| l.contains("with no code file left to measure"))
        .and_then(|l| l.split_whitespace().nth(2))
        .and_then(|n| n.parse().ok())
        .expect("left out without code line");
    let young: usize = stdout
        .lines()
        .find(|l| l.contains("younger than the window"))
        .and_then(|l| l.split_whitespace().nth(2))
        .and_then(|n| n.parse().ok())
        .expect("left out young line");
    let not_measured: usize = stdout
        .lines()
        .find(|l| *l == added)
        .and_then(|l| l.strip_prefix("left out: "))
        .and_then(|r| r.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap();
    assert_eq!((used, without, young, not_measured), (35, 1, 1, 3));
    assert_eq!(measured_total, used + without + young);
    assert_eq!(measured_total + not_measured, 40, "attempted changes");

    for bad in &fx.bad {
        assert_clean_reason(&stderr, bad);
    }
    let dump_text = std::fs::read_to_string(&dump).unwrap_or_default();
    for bad in &fx.bad {
        assert!(
            !dump_text.contains(bad.as_str()),
            "skipped change in dump: {bad}"
        );
    }
    let calibration = std::fs::read_to_string(fx.root.join("footprint.calibration.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&calibration).unwrap();
    let object = value.as_object().unwrap();
    assert!(
        !object.contains_key("not_measured") && !object.keys().any(|k| k.contains("not_measured")),
        "calibration JSON gained a field: {calibration}"
    );
    assert!(!object.contains_key("skipped"), "{calibration}");
    let _ = std::fs::remove_file(&dump);
    let _ = std::fs::remove_file(fx.root.join("footprint.calibration.json"));
}

struct RoundTwoFixture {
    root: PathBuf,
    parent: String,
    deletion: String,
}

/// 31 old code changes, then P adding code and a bad `footprint.toml`, then D deleting every
/// code file and that `footprint.toml`, then a docs HEAD. P is skipped measuring its own tree;
/// D leaves no code file to measure and falls back to P's tree, so both skips name P.
fn round_two_fixture() -> &'static RoundTwoFixture {
    static F: OnceLock<RoundTwoFixture> = OnceLock::new();
    F.get_or_init(|| {
        let root = init("not-measured-round-two-fixture");
        for day in 1..=31 {
            append_code(&root, &format!("old{day}"));
            commit(&root, at(day, 0), &format!("old {day}"));
        }
        append_code(&root, "parent");
        std::fs::write(root.join("footprint.toml"), BAD_CONFIG).unwrap();
        let parent = commit(&root, at(40, 0), "bad parent");
        std::fs::remove_file(root.join("code.py")).unwrap();
        std::fs::remove_file(root.join("test_code.py")).unwrap();
        std::fs::remove_file(root.join("footprint.toml")).unwrap();
        let deletion = commit(&root, at(41, 0), "delete code and config");
        std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
        commit(&root, at(120, 0), "docs");
        RoundTwoFixture {
            root,
            parent,
            deletion,
        }
    })
}

#[test]
fn calibrate_counts_second_round_skip_and_names_the_snapshot_commit() {
    let fx = round_two_fixture();
    let out = fp(&[
        "calibrate",
        "--root",
        fx.root.to_str().unwrap(),
        "--dry-run",
        "--window",
        "none",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");

    let first = stdout.lines().next().unwrap();
    assert_eq!(
        first, "31 changes from 2026-01-02 to 2026-02-01, 0 fixed later",
        "{stdout}"
    );
    let added = "left out: 2 more changes fp couldn't measure (the reasons are printed above)";
    assert_eq!(
        stdout.lines().filter(|l| *l == added).count(),
        1,
        "{stdout}"
    );
    assert!(!stdout.contains("with no code file left"), "{stdout}");
    assert!(!stdout.contains("younger than"), "{stdout}");

    let reason = format!("fp: this {}: ", fx.parent);
    assert_eq!(stderr.matches(&reason).count(), 2, "{stderr:?}");
    assert_clean_reason(&stderr, &fx.parent);
    assert!(!stderr.contains(&fx.deletion), "{stderr:?}");
    assert!(!stdout.contains(&fx.deletion), "{stdout}");
}

/// 36 old code changes (used), then April's 20 normal code changes plus a bad-config commit
/// (not measured) and its cleanup (used), and a documentation HEAD far enough after April that
/// April is old enough to judge.
fn validate_fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let root = init("not-measured-validate-fixture");
        for i in 0..36 {
            append_code(&root, &format!("old{i}"));
            commit(
                &root,
                at(1 + i / 2, if i % 2 == 0 { 0 } else { 12 }),
                &format!("old {i}"),
            );
        }
        for i in 0..20 {
            append_code(&root, &format!("g{i}"));
            commit(
                &root,
                at(91 + i / 2, if i % 2 == 0 { 2 } else { 14 }),
                &format!("april {i}"),
            );
        }
        append_code(&root, "bad");
        std::fs::write(root.join("footprint.toml"), BAD_CONFIG).unwrap();
        let bad = commit(&root, at(101, 2), "april bad config");
        append_code(&root, "cleanup");
        std::fs::remove_file(root.join("footprint.toml")).unwrap();
        commit(&root, at(101, 14), "april cleanup");
        std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
        commit(&root, at(170, 0), "docs");
        Fixture {
            root,
            bad: vec![bad],
        }
    })
}

#[test]
fn validate_reports_changes_it_could_not_measure_without_clashing_skipped_periods() {
    let fx = validate_fixture();
    let output = Path::new(env!("CARGO_TARGET_TMPDIR")).join("not-measured-validate.json");
    let _ = std::fs::remove_file(&output);
    let out = fp(&[
        "validate",
        "--root",
        fx.root.to_str().unwrap(),
        "--period",
        "month",
        "--from",
        "2026-04",
        "--to",
        "2026-04",
        "--json",
        output.to_str().unwrap(),
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");

    let added = "left out: 1 more change fp couldn't measure (the reasons are printed above)";
    let lines: Vec<&str> = stdout.lines().collect();
    let span = lines
        .iter()
        .position(|l| l.starts_with("span "))
        .unwrap_or_else(|| panic!("no span line: {stdout}"));
    assert_eq!(lines.get(span + 1).copied(), Some(added), "{stdout}");
    assert!(!stdout.contains("1 more changes"), "{stdout}");
    assert_clean_reason(&stderr, &fx.bad[0]);

    let text = std::fs::read_to_string(&output).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["changes_not_measured"], 1, "{value}");
    assert!(value["skipped"].is_array(), "{}", value["skipped"]);
    let periods = value["periods"].as_array().unwrap();
    assert_eq!(periods.len(), 1, "{value}");
    let changes = value["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 21, "{value}");
    assert!(
        changes
            .iter()
            .all(|row| row["change"].as_str() != Some(fx.bad[0].as_str())),
        "the unmeasured change appears in the validated rows"
    );

    let report: footprint::validate::Report = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(&report).unwrap(), value);

    let mut old = value.clone();
    old.as_object_mut().unwrap().remove("changes_not_measured");
    let old_report: footprint::validate::Report = serde_json::from_value(old).unwrap();
    assert_eq!(
        serde_json::to_value(&old_report).unwrap()["changes_not_measured"],
        0
    );
    let _ = std::fs::remove_file(&output);
}

/// A clean history of 31 old code changes and a docs HEAD, with no unmeasured changes.
fn clean_fixture() -> &'static Path {
    static F: OnceLock<PathBuf> = OnceLock::new();
    F.get_or_init(|| {
        let root = init("not-measured-clean-fixture");
        for day in 1..=31 {
            append_code(&root, &format!("old{day}"));
            commit(&root, at(day, 0), &format!("old {day}"));
        }
        std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
        commit(&root, at(120, 0), "docs");
        root
    })
}

#[test]
fn history_without_unmeasured_changes_keeps_its_output_and_reports_zero() {
    let root = clean_fixture();
    let out = fp(&["calibrate", "--root", root.to_str().unwrap(), "--dry-run"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    let first = stdout.lines().next().unwrap();
    assert!(first.starts_with("31 changes from "), "{first}");
    assert!(first.ends_with(", 0 fixed later"), "{first}");
    assert!(!stdout.contains("couldn't measure"), "{stdout}");
    assert!(!stdout.contains("more change"), "{stdout}");
    assert!(!stdout.contains("left out:"), "{stdout}");
    assert_eq!(stderr.matches('\n').count(), 1, "{stderr:?}");
    assert!(stderr.ends_with('\n'), "{stderr:?}");
    assert!(stderr.starts_with('\r'), "{stderr:?}");

    let json = Path::new(env!("CARGO_TARGET_TMPDIR")).join("not-measured-clean.json");
    let _ = std::fs::remove_file(&json);
    let out = fp(&[
        "validate",
        "--root",
        root.to_str().unwrap(),
        "--period",
        "month",
        "--from",
        "2026-01",
        "--to",
        "2026-01",
        "--max-changes",
        "40",
        "--json",
        json.to_str().unwrap(),
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    assert!(!stdout.contains("couldn't measure"), "{stdout}");
    assert!(!stdout.contains("more change"), "{stdout}");
    assert_eq!(stderr.matches('\n').count(), 1, "{stderr:?}");
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();
    assert_eq!(value["changes_not_measured"], 0, "{value}");
    let mut old = value.clone();
    old.as_object_mut().unwrap().remove("changes_not_measured");
    let report: footprint::validate::Report = serde_json::from_value(old).unwrap();
    assert_eq!(
        serde_json::to_value(&report).unwrap()["changes_not_measured"],
        0
    );
    let _ = std::fs::remove_file(&json);
}

/// Every code commit has a bad `footprint.toml` at HEAD, so all are skipped and none are left.
fn all_skipped_fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let root = init("not-measured-all-skipped-fixture");
        append_code(&root, "one");
        std::fs::write(root.join("footprint.toml"), BAD_CONFIG).unwrap();
        let one = commit(&root, at(1, 0), "bad one");
        append_code(&root, "two");
        let two = commit(&root, at(2, 0), "bad two");
        // The HEAD tree is valid and touches no code, so every code change is one of the
        // bad-config snapshots and all of them are skipped.
        std::fs::remove_file(root.join("footprint.toml")).unwrap();
        std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
        commit(&root, at(150, 0), "docs");
        Fixture {
            root,
            bad: vec![one, two],
        }
    })
}

#[test]
fn calibrate_too_few_counts_skipped_changes_even_when_all_were_skipped() {
    let fx = all_skipped_fixture();
    let out = fp(&[
        "calibrate",
        "--root",
        fx.root.to_str().unwrap(),
        "--dry-run",
    ]);
    assert!(!out.status.success());
    assert_eq!(out.status.code(), Some(2));
    assert!(
        out.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    let error = "fp: only 0 changes with code to calibrate from: too few; left out: 2 more changes fp couldn't measure (the reasons are printed above)";
    assert!(
        stderr.contains(&format!("\n{error}\n")),
        "error line glued or wrong: {stderr:?}"
    );
    for bad in &fx.bad {
        assert_clean_reason(&stderr, bad);
    }
}

/// One skipped change plus one measured old change: still too few, naming both counts.
fn few_fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let root = init("not-measured-few-fixture");
        append_code(&root, "bad");
        std::fs::write(root.join("footprint.toml"), BAD_CONFIG).unwrap();
        let bad = commit(&root, at(1, 0), "bad config");
        append_code(&root, "cleanup");
        std::fs::remove_file(root.join("footprint.toml")).unwrap();
        commit(&root, at(2, 0), "cleanup");
        std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
        commit(&root, at(120, 0), "docs");
        Fixture {
            root,
            bad: vec![bad],
        }
    })
}

#[test]
fn calibrate_too_few_names_the_measured_and_unmeasured_changes() {
    let fx = few_fixture();
    let out = fp(&[
        "calibrate",
        "--root",
        fx.root.to_str().unwrap(),
        "--dry-run",
    ]);
    assert!(!out.status.success());
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&out.stderr);
    let error = "fp: only 1 changes with code to calibrate from: too few; left out: 1 more change fp couldn't measure (the reasons are printed above)";
    assert!(
        stderr.contains(&format!("\n{error}\n")),
        "error line glued or wrong: {stderr:?}"
    );
    assert_clean_reason(&stderr, &fx.bad[0]);

    // The dump-zero error also names the unmeasured changes when there are any.
    let dump = Path::new(env!("CARGO_TARGET_TMPDIR")).join("not-measured-zero-dump.jsonl");
    let _ = std::fs::remove_file(&dump);
    let out = fp(&[
        "calibrate",
        "--root",
        fx.root.to_str().unwrap(),
        "--dry-run",
        "--window",
        "1000",
        "--dump",
        dump.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("has zero judged changes"), "{stderr}");
    assert!(
        stderr.contains(
            "; left out: 1 more change fp couldn't measure (the reasons are printed above)"
        ),
        "{stderr}"
    );
    assert_clean_reason(&stderr, &fx.bad[0]);
    let _ = std::fs::remove_file(&dump);
}

#[test]
fn errors_before_measuring_starts_have_no_extra_empty_line() {
    let root = clean_fixture();
    let out = fp(&[
        "calibrate",
        "--root",
        root.to_str().unwrap(),
        "--window",
        "not-a-window",
        "--dry-run",
    ]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("fp: "), "{stderr:?}");
    assert!(!stderr.starts_with('\n'), "{stderr:?}");
    assert_eq!(stderr.matches('\n').count(), 1, "{stderr:?}");
    assert!(!stderr.contains("\n\n"), "{stderr:?}");

    let out = fp(&[
        "validate",
        "--root",
        root.to_str().unwrap(),
        "--per-week",
        "0",
    ]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("fp: "), "{stderr:?}");
    assert!(!stderr.starts_with('\n'), "{stderr:?}");
    assert_eq!(stderr.matches('\n').count(), 1, "{stderr:?}");
    assert!(!stderr.contains("\n\n"), "{stderr:?}");
}

/// `fp review` treats changed files the walk leaves out as if they were not in the change:
/// vendored directories, `[paths] exclude`, `.gitattributes` marks, generated headers and
/// `--exclude` directories. `--include-vendored` brings the first three back; explicit
/// exclusions still leave their directories out.
#[test]
fn review_leaves_out_changes_the_walk_would_not_measure() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-visible-fixture");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"], at(0, 0));
    std::fs::write(root.join("own.py"), "def own():\n    return 0\n").unwrap();
    std::fs::write(
        root.join("footprint.toml"),
        "[paths]\nexclude = [\"skip/\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".gitattributes"),
        "marked/** linguist-generated\n",
    )
    .unwrap();
    git(&root, &["add", "-A"], at(0, 0));
    git(&root, &["commit", "-q", "-m", "base"], at(0, 0));

    let swallowed = |name: &str| {
        format!("def {name}():\n    try:\n        own()\n    except Exception:\n        pass\n")
    };
    for (path, text) in [
        ("vendor/v.py", swallowed("v")),
        ("skip/s.py", swallowed("s")),
        ("explicit/e.py", swallowed("e")),
        ("marked/m.py", swallowed("m")),
        (
            "header.py",
            format!(
                "# Code generated by a tool. DO NOT EDIT.\n{}",
                swallowed("h")
            ),
        ),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let review = |args: &[&str]| -> serde_json::Value {
        let out = fp(&[
            &[
                "review",
                "--root",
                root.to_str().unwrap(),
                "--json",
                "--no-history",
                "--no-agents",
            ],
            args,
        ]
        .concat());
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let default = review(&["--exclude", "explicit/"]);
    assert!(default["added"].as_array().unwrap().is_empty(), "{default}");
    assert_eq!(default["verdict"], "commit_as_is");
    assert_eq!(default["code_files"], 0, "{default}");

    let included = review(&["--include-vendored", "--exclude", "explicit/"]);
    let files: Vec<&str> = included["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["file"].as_str().unwrap())
        .collect();
    assert!(
        files.iter().any(|f| f.ends_with("vendor/v.py")),
        "{included}"
    );
    assert!(
        files.iter().any(|f| f.ends_with("marked/m.py")),
        "{included}"
    );
    assert!(files.iter().any(|f| f.ends_with("header.py")), "{included}");
    assert!(
        !files.iter().any(|f| f.ends_with("skip/s.py")),
        "{included}"
    );
    assert!(
        !files.iter().any(|f| f.ends_with("explicit/e.py")),
        "{included}"
    );
    assert_eq!(included["verdict"], "consider_refactoring");
}

/// Non-code files are judged by the side that exists: the staged index side for
/// `--staged`, the working tree side otherwise, and the base side for a deletion. A
/// generated or oversized non-code file stays out in either review; a normal file that
/// stopped being generated stays in, and a normal deletion stays in.
#[test]
fn review_judges_non_code_files_by_the_side_that_is_there() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("review-visible-sides");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"], at(0, 0));
    std::fs::write(root.join("own.py"), "def own():\n    return 0\n").unwrap();
    std::fs::write(
        root.join("footprint.toml"),
        r#"[[guidance.block]]
title = "Pkg"
text = "Package note."
paths = ["pyproject.toml"]

[[guidance.block]]
title = "Docs"
text = "Docs note."
paths = ["docs/**"]
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("pyproject.toml"),
        "# @generated\n[project]\nname = \"p\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/gen.md"), "<!-- @generated -->\n# Gen\n").unwrap();
    std::fs::write(root.join("docs/long.md"), format!("{}\n", "x".repeat(400))).unwrap();
    std::fs::write(root.join("docs/text.md"), "# Text\n").unwrap();
    std::fs::write(root.join("docs/becomesgen.md"), "# Normal\n").unwrap();
    git(&root, &["add", "-A"], at(0, 0));
    git(&root, &["commit", "-q", "-m", "base"], at(0, 0));

    // Stage: pyproject loses its generated header; one doc becomes generated; new docs are
    // generated, oversized and normal; three docs are deleted (generated, oversized, normal).
    std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"p\"\n").unwrap();
    std::fs::write(
        root.join("docs/becomesgen.md"),
        "<!-- @generated -->\n# Became\n",
    )
    .unwrap();
    std::fs::write(
        root.join("docs/stagedgen.md"),
        "<!-- @generated -->\n# Staged gen\n",
    )
    .unwrap();
    std::fs::write(
        root.join("docs/stagedlong.md"),
        format!("{}\n", "x".repeat(400)),
    )
    .unwrap();
    std::fs::write(root.join("docs/stagednormal.md"), "# Staged normal\n").unwrap();
    for name in ["docs/gen.md", "docs/long.md", "docs/text.md"] {
        std::fs::remove_file(root.join(name)).unwrap();
    }
    git(&root, &["add", "-A"], at(1, 0));

    let check = |v: &serde_json::Value| {
        let titles: Vec<&str> = v
            .get("guidance")
            .and_then(|g| g.as_array())
            .into_iter()
            .flatten()
            .filter_map(|b| b["title"].as_str())
            .collect();
        assert!(titles.contains(&"Pkg"), "{v}");
        assert!(titles.contains(&"Docs"), "{v}");
        let names: Vec<&str> = v
            .get("not_measured")
            .and_then(|n| n.as_array())
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str())
            .collect();
        for shown in ["pyproject.toml", "docs/stagednormal.md", "docs/text.md"] {
            assert!(
                names.iter().any(|n| n.ends_with(shown)),
                "{shown} missing from {names:?}: {v}"
            );
        }
        for hidden in [
            "docs/becomesgen.md",
            "docs/gen.md",
            "docs/long.md",
            "docs/stagedgen.md",
            "docs/stagedlong.md",
        ] {
            assert!(
                !names.iter().any(|n| n.ends_with(hidden)),
                "{hidden} should be left out: {names:?}: {v}"
            );
        }
    };
    let review = |args: &[&str]| -> Output {
        fp(&[
            &[
                "review",
                "--root",
                root.to_str().unwrap(),
                "--json",
                "--no-history",
                "--no-agents",
            ],
            args,
        ]
        .concat())
    };
    let out = review(&["--staged"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let staged: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    check(&staged);
    let text = fp(&[
        "review",
        "--root",
        root.to_str().unwrap(),
        "--staged",
        "--no-history",
        "--no-agents",
    ]);
    let shown = String::from_utf8_lossy(&text.stdout);
    assert!(shown.contains("Pkg"), "{shown}");
    assert!(shown.contains("pyproject.toml"), "{shown}");

    git(&root, &["reset", "-q", "HEAD"], at(1, 0));
    let out = review(&[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let working: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    check(&working);
    let _ = std::fs::remove_dir_all(&root);
}
