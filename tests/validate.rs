//! `fp validate`: the walk-forward check, on a synthetic history with dated commits.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use footprint::calibrate::{Measured, Options as CalOptions};
use footprint::validate::{self, Options, Report};

/// 2026-01-01 00:00 UTC; months: Jan days 0..30, Feb 31..58, Mar 59..89, Apr 90..119, May
/// 120..150, Jun 151..180.
const BASE: i64 = 1_767_225_600;
const DAY: i64 = 86_400;

fn at(day: i64, hour: i64) -> i64 {
    BASE + (day * 24 + hour) * 3_600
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

fn swallowed(name: &str, call: &str) -> String {
    format!("def {name}():\n    try:\n        {call}\n    except Exception:\n        pass\n")
}

fn fixed(name: &str, call: &str) -> String {
    format!("def {name}():\n    {call}\n")
}

fn plain(name: &str, body: &str) -> String {
    format!("def {name}():\n    return {body}\n")
}

/// A repository of dated commits, made in date order.
///
/// `fp calibrate` measures a change in the state of its files at its parent, so the
/// calibration's 30 changes (days 1..30) are:
///
/// - 16 in files that already hold a swallowed error (`c0.py`..`c15.py`), each adding a plain
///   function and fixed 50 days later (days 51..66): 16 fix pairs, so the window auto reads
///   falls back to 60 days, and at day 90 those fixes are too young to be rows themselves;
/// - 14 in plain files (`p0.py`..`p13.py`), not fixed.
///
/// April (days 91..104): 26 changes in files of their own, 14 that swallow an error (each
/// fixed 30 days later, in May) and 12 plain (one fixed 30 days later); and a young change on
/// day 106 that swallows an error. HEAD's docs commit is on day 165, so with the 60-day
/// window April's changes have had their time and the young one (59 days old) has not.
fn fixture() -> &'static Path {
    enum Op {
        Add(String, String, String),
        Append(String, String, String),
        Edit(String, String, String, String),
    }
    fn write(root: &Path, file: &str, text: &str, message: &str, time: i64) {
        std::fs::write(root.join(file), text).unwrap();
        git(root, &["add", "."], time);
        git(root, &["commit", "-q", "-m", message], time);
    }
    static REPO: OnceLock<PathBuf> = OnceLock::new();
    REPO.get_or_init(|| {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("validate-fixture");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"], at(0, 0));
        std::fs::write(root.join("base.py"), "def base():\n    return 0\n").unwrap();
        std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
        for i in 0..16 {
            std::fs::write(
                root.join(format!("c{i}.py")),
                swallowed(&format!("old{i}"), "base()"),
            )
            .unwrap();
        }
        for i in 0..14 {
            std::fs::write(
                root.join(format!("p{i}.py")),
                plain(&format!("old{i}"), &i.to_string()),
            )
            .unwrap();
        }
        git(&root, &["add", "."], at(0, 0));
        git(&root, &["commit", "-q", "-m", "feat: base files"], at(0, 0));

        let mut ops: Vec<(i64, Op)> = Vec::new();
        // The 30 calibration changes (days 1..30), and the fixes 50 days after the 16 hazard
        // ones.
        for i in 0..30usize {
            let time = at(1 + i as i64, 0);
            let name = format!("f{i}");
            if i < 16 {
                // Add a plain function at the end of the file, and fix it 50 days later.
                ops.push((
                    time,
                    Op::Append(
                        format!("c{i}.py"),
                        plain(&name, "0"),
                        format!("feat: {name}"),
                    ),
                ));
                ops.push((
                    time + 50 * DAY,
                    Op::Edit(
                        format!("c{i}.py"),
                        "    return 0\n".to_owned(),
                        "    return 1\n".to_owned(),
                        format!("fix: {name} returns the right number"),
                    ),
                ));
            } else {
                ops.push((
                    time,
                    Op::Append(
                        format!("p{}.py", i - 16),
                        plain(&name, "0"),
                        format!("feat: {name}"),
                    ),
                ));
            }
        }
        // April's 26 changes (days 91..104, two a day), and the fixes a month later (in May).
        for i in 0..26usize {
            let time = at(91 + i as i64 / 2, if i % 2 == 0 { 2 } else { 14 });
            let name = format!("g{i}");
            let file = format!("{name}.py");
            if i < 14 {
                ops.push((
                    time,
                    Op::Add(
                        file.clone(),
                        swallowed(&name, "base()"),
                        format!("feat: {name}"),
                    ),
                ));
                ops.push((
                    time + 30 * DAY,
                    Op::Edit(
                        file,
                        swallowed(&name, "base()"),
                        fixed(&name, "base()"),
                        format!("fix: {name} lets errors through"),
                    ),
                ));
            } else {
                ops.push((
                    time,
                    Op::Add(
                        file.clone(),
                        plain(&name, &i.to_string()),
                        format!("feat: {name}"),
                    ),
                ));
                if i == 14 {
                    ops.push((
                        time + 30 * DAY,
                        Op::Edit(
                            file,
                            "    return 14\n".to_owned(),
                            "    return 1414\n".to_owned(),
                            "fix: g14 returns the right number".to_owned(),
                        ),
                    ));
                }
            }
        }
        ops.push((
            at(106, 3),
            Op::Add(
                "young.py".to_owned(),
                swallowed("young", "base()"),
                "feat: young".to_owned(),
            ),
        ));
        ops.sort_by_key(|(time, _)| *time);
        for (time, op) in ops {
            match op {
                Op::Add(file, text, message) => write(&root, &file, &text, &message, time),
                Op::Append(file, text, message) => {
                    let old = std::fs::read_to_string(root.join(&file)).unwrap();
                    write(&root, &file, &format!("{old}\n{text}"), &message, time);
                }
                Op::Edit(file, old, new, message) => {
                    let text = std::fs::read_to_string(root.join(&file))
                        .unwrap()
                        .replace(&old, &new);
                    assert!(!text.contains(&old), "{file} should lose {old:?}");
                    write(&root, &file, &text, &message, time);
                }
            }
        }
        // HEAD, after everything: a docs commit, so every change has had its month.
        std::fs::write(root.join("README.md"), "# fixture\n\nmore\n").unwrap();
        git(&root, &["add", "."], at(165, 12));
        git(&root, &["commit", "-q", "-m", "docs: a note"], at(165, 12));
        root
    })
}

/// A month is judged with only what was known before it started: a fix made after the month
/// began never changes its calibration, though it is what labels the change it blames. And the
/// month's verdicts do separate changes that were fixed later: 14 of 14 CONSIDER changes, 1 of
/// 12 FINE ones. A change younger than the window is left out.
#[test]
fn a_month_is_judged_with_only_what_was_known_before_it() {
    let repo = fixture();
    let measured = Measured::load(repo, 1000, 300, &mut |_: &str, _: usize, _: usize| {}).unwrap();
    let cal_options = CalOptions::default();

    // The 16 fixes of the calibration changes and the 15 of April's.
    assert_eq!(measured.pairs.len(), 31);
    // May 1st, the start of a month with April's fixes already made.
    let cut = validate::month_start("2026-05");
    assert_eq!(
        measured
            .pairs
            .iter()
            .filter(|p| p.fix_time >= cut && p.inducing_time < cut)
            .count(),
        15,
        "fixes after May 1 that blame changes before it"
    );
    let may = measured
        .as_of(Some(cut), &cal_options)
        .calibration
        .expect("changes before May");
    assert_eq!(may.window_days, Some(60.0), "16 pairs: the fallback window");
    // The 30 calibration changes and the 10 fixes of them old enough to be judged.
    assert_eq!((may.changes, may.later_fixed), (40, 16));
    // Cut the history at May 1 and calibrate again: the same numbers, so nothing after the
    // cutoff reached it.
    let mut early = measured.clone();
    early.changes.retain(|c| c.time < cut);
    early.pairs.retain(|p| p.fix_time < cut);
    let again = early
        .as_of(Some(cut), &cal_options)
        .calibration
        .expect("changes before May");
    assert_eq!(may, again);

    // The label, though, is judged with the whole history: April's fixes count for April, and
    // the calibration as of April 1st couldn't see them.
    let april_cal = measured
        .as_of(Some(validate::month_start("2026-04")), &cal_options)
        .calibration
        .expect("30 changes before April");
    assert_eq!((april_cal.changes, april_cal.later_fixed), (30, 16));
    let window = may.window_days;
    let fixed_later: Vec<&str> = measured
        .changes
        .iter()
        .filter(|c| c.time >= validate::month_start("2026-04") && c.time < cut)
        .filter(|c| measured.fixed_within(c, window))
        .map(|c| c.commit.as_str())
        .collect();
    assert_eq!(fixed_later.len(), 15, "14 swallowing an error, 1 plain");

    let report: Report = validate::validate(
        repo,
        &Options {
            from: Some("2026-04".into()),
            to: Some("2026-04".into()),
            max_changes: 1000,
        },
        &mut |_: &str, _: usize, _: usize| {},
    )
    .unwrap();
    assert_eq!(report.months.len(), 1);
    let apr = &report.months[0];
    assert_eq!(apr.month, "2026-04");
    assert_eq!(apr.window_days, Some(60.0));
    assert_eq!((apr.calibration_changes, apr.calibration_fixed), (30, 16));
    assert!(!apr.flagged, "26 changes is enough");
    for mode in [
        &apr.stats.modes.combined,
        &apr.stats.modes.research,
        &apr.stats.modes.calibration,
    ] {
        assert_eq!(
            (mode.consider.changes, mode.consider.fixed),
            (14, 14),
            "{mode:?}"
        );
        assert_eq!((mode.fine.changes, mode.fine.fixed), (12, 1), "{mode:?}");
        assert!(mode.consider.rate > mode.fine.rate);
        assert!(mode.consider.ci[0] > 0.5 && mode.fine.ci[1] < 0.5);
    }
    let combined = &apr.stats.modes.combined;
    assert!((combined.ratio.unwrap() - 12.0).abs() < 1e-9);
    let swallowed = &combined.findings["swallowed_errors"];
    assert_eq!((swallowed.with.changes, swallowed.with.fixed), (14, 14));
    assert_eq!(
        (swallowed.without.changes, swallowed.without.fixed),
        (12, 1)
    );
    assert!(swallowed.auc.unwrap() > 0.85, "{swallowed:?}");
    let said = validate::text(&report);
    assert!(said.contains("2026-04"), "{said}");
    assert!(said.contains("14/14"), "{said}");
    assert!(said.contains("1/12"), "{said}");
    assert!(said.contains("swallowed_errors"), "{said}");

    // The young change (April 16, 59 days before HEAD, inside the 60-day window) is left out
    // rather than counted as unfixed.
    let young = measured
        .changes
        .iter()
        .find(|c| c.time == at(106, 3))
        .expect("the young change was measured")
        .commit
        .clone();
    assert!(!report.changes.iter().any(|c| c.change == young));
    assert_eq!(report.changes.len(), 26);
    assert_eq!(report.total.changes, 26);
    assert!(report.total.flagged_months.is_empty());
    assert!(report.total.stats.modes.combined.consider.rate > 0.99);
    assert!(report.total.stats.modes.combined.fine.rate < 0.1);
}

/// `fp validate --json` writes the whole report, and it reads back as the report it was.
#[test]
fn fp_validate_writes_a_json_report_that_round_trips() {
    let repo = fixture();
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("validate-report.json");
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args([
            "validate",
            "--root",
            repo.to_str().unwrap(),
            "--from",
            "2026-04",
            "--to",
            "2026-04",
            "--json",
            file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("2026-04"), "{said}");
    assert!(said.contains("consider"), "{said}");
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let report: Report = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(report.months.len(), 1);
    assert_eq!(report.total.changes, 26);
    assert!(report.total.stats.modes.combined.consider.rate > 0.99);
    let first = &report.changes[0];
    assert_eq!(first.month, "2026-04");
    assert!(first.findings.iter().any(|f| f.kind == "swallowed_errors"));
    assert!(first.strengths.combined.contains_key("swallowed_errors"));
    assert_eq!(serde_json::to_value(&report).unwrap(), value);
}
