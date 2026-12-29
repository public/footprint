//! `fp validate`: the walk-forward check, on a synthetic history with dated commits.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use footprint::calibrate::{Measured, Options as CalOptions};
use footprint::validate::{self, Options, Period, Report};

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

fn head(root: &Path) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

struct WeekRepo {
    path: PathBuf,
    /// The change at Monday 2026-01-05 00:00, fixed on Sunday 2026-01-11 at 22:00.
    w0: String,
    /// The change on Sunday 2026-01-11 at 23:59.
    w1: String,
    /// The change at Monday 2026-01-12 00:00, fixed an hour later.
    w2: String,
}

/// A small history for weekly periods (`BASE` is Thursday 2026-01-01 00:00 UTC):
///
/// - 32 changes on 2025-12-26/27 in `m.py`, 22 of them fixed: by 11 at a delay of a day and by
///   11 at a delay of 7 days, so the window auto reads is 7 days;
/// - `w0` at Monday 2026-01-05 00:00, fixed on Sunday 2026-01-11 at 22:00;
/// - `w1` on Sunday 2026-01-11 at 23:59 and `w2` at Monday 2026-01-12 00:00 (fixed at 01:00);
/// - HEAD's docs commit on 2026-01-20 12:00.
fn week_fixture() -> &'static WeekRepo {
    static REPO: OnceLock<WeekRepo> = OnceLock::new();
    REPO.get_or_init(|| {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("validate-week-fixture");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"], at(-8, 0));
        std::fs::write(root.join("m.py"), "def base():\n    return 0\n").unwrap();
        std::fs::write(root.join("README.md"), "# week fixture\n").unwrap();
        git(&root, &["add", "."], at(-8, 0));
        git(
            &root,
            &["commit", "-q", "-m", "feat: base files"],
            at(-8, 0),
        );
        let mut ops: Vec<(i64, u8, usize, String, String, String)> = Vec::new();
        // (time, kind: 0 add / 1 replace, index, old, new, message)
        let append = |ops: &mut Vec<(i64, u8, usize, String, String, String)>,
                      time: i64,
                      old: String,
                      text: String,
                      message: String| {
            ops.push((time, 0, 0, old, text, message));
        };
        let replace = |ops: &mut Vec<(i64, u8, usize, String, String, String)>,
                       time: i64,
                       old: String,
                       new: String,
                       message: String| {
            ops.push((time, 1, 0, old, new, message));
        };
        let cal_start = at(-6, 0);
        for k in 0..32usize {
            let time = cal_start + (k as i64 + 1) * 3_600;
            let added = format!("def f{k}():\n    return {k}\n");
            append(
                &mut ops,
                time,
                String::new(),
                added.clone(),
                format!("feat: f{k}"),
            );
            if k < 22 {
                let delay = if k < 11 { DAY } else { 7 * DAY };
                replace(
                    &mut ops,
                    time + delay,
                    added,
                    format!("def f{k}():\n    return {k}1\n"),
                    format!("fix: f{k} returns the right number"),
                );
            }
        }
        let w = |name: &str, body: &str| format!("def {name}():\n    return {body}\n");
        append(
            &mut ops,
            at(4, 0),
            String::new(),
            w("w0", "0"),
            "feat: w0".to_owned(),
        );
        replace(
            &mut ops,
            at(10, 22),
            w("w0", "0"),
            w("w0", "1"),
            "fix: w0 returns the right number".to_owned(),
        );
        let sun_2359 = at(10, 23) + 59 * 60;
        append(
            &mut ops,
            sun_2359,
            String::new(),
            w("w1", "0"),
            "feat: w1".to_owned(),
        );
        append(
            &mut ops,
            at(11, 0),
            String::new(),
            w("w2", "0"),
            "feat: w2".to_owned(),
        );
        replace(
            &mut ops,
            at(11, 1),
            w("w2", "0"),
            w("w2", "1"),
            "fix: w2 returns the right number".to_owned(),
        );
        ops.sort_by_key(|op| op.0);
        let mut hashes = Vec::new();
        for (time, kind, _, old, new, message) in ops {
            let mut text = std::fs::read_to_string(root.join("m.py")).unwrap();
            if kind == 0 {
                text.push('\n');
                text.push_str(&new);
            } else {
                assert!(text.contains(&old), "m.py should contain {old:?}");
                text = text.replace(&old, &new);
            }
            std::fs::write(root.join("m.py"), text).unwrap();
            git(&root, &["add", "."], time);
            git(&root, &["commit", "-q", "-m", &message], time);
            hashes.push((message, head(&root)));
        }
        let hash_of = |prefix: &str| -> String {
            hashes
                .iter()
                .find(|(m, _)| m == prefix)
                .unwrap_or_else(|| panic!("no commit {prefix}"))
                .1
                .clone()
        };
        std::fs::write(root.join("README.md"), "# week fixture\n\nmore\n").unwrap();
        git(&root, &["add", "."], at(19, 12));
        git(&root, &["commit", "-q", "-m", "docs: a note"], at(19, 12));
        WeekRepo {
            path: root,
            w0: hash_of("feat: w0"),
            w1: hash_of("feat: w1"),
            w2: hash_of("feat: w2"),
        }
    })
}

/// Weekly periods: a change on Sunday 23:59 and one on Monday 00:00 fall in different weeks,
/// each labelled by its Monday, and the Monday one is judged with a calibration that takes in
/// fixes up to Sunday 23:59 but nothing later.
#[test]
fn weeks_run_monday_to_monday_and_the_monday_is_judged_as_of_its_start() {
    let repo = week_fixture();
    let measured =
        Measured::load(&repo.path, 1000, 300, &mut |_: &str, _: usize, _: usize| {}).unwrap();
    let cal_options = CalOptions::default();
    let jan12 = Period::Week.start_of(at(11, 0));
    assert_eq!(jan12, at(11, 0), "2026-01-12 is a Monday");
    // The week containing Sunday 23:59 starts on Monday the 5th.
    let sun_2359 = at(10, 23) + 59 * 60;
    let monday = at(11, 0);
    assert_ne!(
        Period::Week.start_of(sun_2359),
        Period::Week.start_of(monday)
    );
    assert_eq!(
        Period::Week.label(Period::Week.start_of(sun_2359)),
        "2026-01-05"
    );
    assert_eq!(
        Period::Week.label(Period::Week.start_of(monday)),
        "2026-01-12"
    );

    // The Monday's calibration: 32 changes, 22 fixes of them and w0, and the 22 fixes' own
    // commits: 7 days of window, and w0 was fixed on Sunday at 22:00, within it.
    let as_of = measured.as_of(Some(jan12), &cal_options);
    // The Sunday change and w0's Sunday fix are before Jan 12 but too young for its window.
    assert_eq!(as_of.unobserved, 2);
    let cal = as_of.calibration.as_ref().expect("changes before Jan 12");
    assert_eq!(cal.window_days, Some(7.0));
    assert_eq!((cal.changes, cal.later_fixed), (55, 23));
    let w0_row = as_of
        .rows
        .iter()
        .find(|(c, _)| c.commit == repo.w0)
        .expect("w0 is a row before Jan 12");
    assert!(
        w0_row.1,
        "w0 was fixed on Sunday at 22:00, within the window"
    );
    // Truncating the history at Monday 00:00 gives the same calibration: w2's fix at 01:00 and
    // everything after never reaches it.
    let mut early = measured.clone();
    early.changes.retain(|c| c.time < jan12);
    early.pairs.retain(|p| p.fix_time < jan12);
    assert!(early.pairs.iter().any(|p| p.fix_time == at(10, 22)));
    assert!(!early.pairs.iter().any(|p| p.fix_time >= jan12));
    assert_eq!(
        &early.as_of(Some(jan12), &cal_options).calibration,
        &Some(cal.clone())
    );
    // Take out the Sunday fix and w0 is no longer fixed later in that calibration: a fix up to
    // Sunday 23:59 counts, and this is the one that does.
    let mut no_sunday = early.clone();
    no_sunday.pairs.retain(|p| p.fix_time != at(10, 22));
    let without = no_sunday
        .as_of(Some(jan12), &cal_options)
        .calibration
        .expect("changes before Jan 12");
    assert_eq!(without.later_fixed, 22);
    assert!(
        !no_sunday
            .as_of(Some(jan12), &cal_options)
            .rows
            .iter()
            .find(|(c, _)| c.commit == repo.w0)
            .unwrap()
            .1
    );
    assert!(
        measured.fixed_within(
            measured
                .changes
                .iter()
                .find(|c| c.commit == repo.w2)
                .unwrap(),
            cal.window_days
        )
    );

    let report: Report = validate::validate(
        &repo.path,
        &Options {
            period: Period::Week,
            from: Some("2026-01-05".into()),
            to: Some("2026-01-12".into()),
            max_changes: Some(1000),
            ..Options::default()
        },
        &mut |_: &str, _: usize, _: usize| {},
    )
    .unwrap();
    assert_eq!(report.period_kind, Period::Week);
    let labels: Vec<&str> = report.periods.iter().map(|p| p.period.as_str()).collect();
    assert_eq!(labels, ["2026-01-05", "2026-01-12"]);
    assert!(report.periods.iter().all(|p| p.flagged));
    assert_eq!(
        report.total.flagged_periods,
        vec!["2026-01-05".to_owned(), "2026-01-12".to_owned()]
    );
    assert_eq!(report.periods[0].calibration_changes, 43);
    assert_eq!(report.periods[0].calibration_fixed, 22);
    assert_eq!(report.periods[1].calibration_changes, 55);
    assert_eq!(report.periods[1].calibration_fixed, 23);
    assert_eq!(report.periods[1].window_days, Some(7.0));
    // The Sunday 23:59 change is judged in the week of Monday the 5th, the Monday 00:00 change
    // in the week of Monday the 12th, and the fix at Monday 01:00 is what labels w2.
    let row = |hash: &str| {
        report
            .changes
            .iter()
            .find(|c| c.change == hash)
            .unwrap_or_else(|| panic!("{hash} was validated"))
    };
    assert_eq!(row(&repo.w1).period, "2026-01-05");
    assert!(!row(&repo.w1).fixed_later);
    assert_eq!(row(&repo.w2).period, "2026-01-12");
    assert!(row(&repo.w2).fixed_later);
    assert_eq!(row(&repo.w0).period, "2026-01-05");
    assert!(row(&repo.w0).fixed_later);
    assert_eq!(report.changes.len(), 5, "w0, its fix, w1, w2 and its fix");
    assert_eq!(report.total.changes, 5);
    let said = validate::text(&report);
    let total_at = said.find("total ").expect("the total comes first");
    let first_period = said.find("2026-01-05").expect("then the periods");
    assert!(total_at < first_period, "{said}");
    assert!(said.contains("2 weeks validated"), "{said}");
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
            period: Period::Month,
            from: Some("2026-04".into()),
            to: Some("2026-04".into()),
            max_changes: Some(1000),
            ..Options::default()
        },
        &mut |_: &str, _: usize, _: usize| {},
    )
    .unwrap();
    assert_eq!(report.periods.len(), 1);
    let apr = &report.periods[0];
    assert_eq!(apr.period, "2026-04");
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
    assert!(report.total.flagged_periods.is_empty());
    assert!(report.total.stats.modes.combined.consider.rate > 0.99);
    assert!(report.total.stats.modes.combined.fine.rate < 0.1);

    // Leaving out every source of the later-fix priors: the research alone has nothing to
    // say, so it calls every change fine, while the repository's own calibration is untouched.
    let left = validate::validate(
        repo,
        &Options {
            period: Period::Month,
            from: Some("2026-04".into()),
            to: Some("2026-04".into()),
            max_changes: Some(1000),
            exclude_sources: ["note 19", "note 20", "note 21"].map(String::from).to_vec(),
            ..Options::default()
        },
        &mut |_: &str, _: usize, _: usize| {},
    )
    .unwrap();
    let modes = &left.periods[0].stats.modes;
    assert_eq!(modes.research.consider.changes, 0, "{:?}", modes.research);
    assert_eq!(modes.research.fine.changes, 26);
    assert_eq!(modes.calibration.consider.changes, 14);
    assert_eq!(left.excluded_sources.len(), 3);
    assert!(validate::text(&left).contains("prior sources left out: note 19"));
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
            "--period",
            "month",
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
    assert!(said.contains("span "), "{said}");
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(value["span"]["from"], "2025-12-29");
    assert_eq!(value["span"]["changes"], 88);
    let report: Report = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(report.periods.len(), 1);
    assert_eq!(report.span.changes, 88);
    assert_eq!(report.span.measured, 88);
    assert_eq!(report.total.changes, 26);
    assert!(report.total.stats.modes.combined.consider.rate > 0.99);
    let first = &report.changes[0];
    assert_eq!(first.period, "2026-04");
    assert!(first.findings.iter().any(|f| f.kind == "swallowed_errors"));
    assert!(first.strengths.combined.contains_key("swallowed_errors"));
    assert_eq!(serde_json::to_value(&report).unwrap(), value);
}

/// `fp calibrate --dump` keeps the changes still inside the window, for studies of other
/// outcomes such as reviews: their `fixed_later` is null and `observed` false, while
/// `fixed_ever` says whether any fix so far touched them.
#[test]
fn the_dump_keeps_changes_inside_the_window_unjudged() {
    let root = fixture();
    let dir = std::env::temp_dir().join(format!("fp-dump-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dump.jsonl");
    let options = CalOptions {
        dump: Some(path.clone()),
        window: footprint::calibrate::Window::Days(60.0),
        ..CalOptions::default()
    };
    let cal = footprint::calibrate::calibrate(root, &options, |_, _, _| {}).unwrap();
    assert_eq!(cal.window_days, Some(60.0));
    let rows: Vec<serde_json::Value> = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    std::fs::remove_dir_all(&dir).ok();
    let day = |r: &serde_json::Value| (r["time"].as_i64().unwrap() - BASE) / DAY;
    // May's fixes (days 121..134) are under 60 days before HEAD (day 165): kept, not judged.
    let may: Vec<_> = rows.iter().filter(|r| day(r) >= 121).collect();
    assert!(!may.is_empty());
    for r in &may {
        assert_eq!(r["observed"], false, "{r}");
        assert!(r["fixed_later"].is_null(), "{r}");
        assert!(r["values"]["code_files_changed"].as_f64().unwrap() > 0.0);
    }
    // The calibration's first 16 changes (days 1..16) were fixed 50 days later: judged, fixed.
    for r in rows.iter().filter(|r| (1..=16).contains(&day(r))) {
        assert_eq!(r["observed"], true, "{r}");
        assert_eq!(r["fixed_later"], true, "{r}");
        assert_eq!(r["fixed_ever"], true, "{r}");
    }
    assert!(
        rows.iter()
            .all(|r| r["observed"] == r["fixed_later"].is_boolean())
    );
}

/// 400 changes over 40 weeks (2026-01-05, a Monday, to 2026-10-12), ten a week in `m.py`,
/// with no fixes so `auto` falls back to its 60-day window. HEAD is Wednesday 2026-10-14.
fn span_fixture() -> &'static PathBuf {
    static REPO: OnceLock<PathBuf> = OnceLock::new();
    REPO.get_or_init(|| {
        use std::io::Write;
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("validate-span-fixture");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let start = BASE + 4 * DAY; // 2026-01-05 00:00 UTC, a Monday
        git(&root, &["init", "-q", "-b", "main"], start - DAY);
        let mut stream = String::new();
        let mut commit = |time: i64, message: &str, files: &[(&str, &str)]| {
            stream.push_str("commit refs/heads/main\n");
            stream.push_str(&format!("author t <t@t> {time} +0000\n"));
            stream.push_str(&format!("committer t <t@t> {time} +0000\n"));
            stream.push_str(&format!("data {}\n{message}", message.len()));
            for (name, text) in files {
                stream.push_str(&format!("M 100644 inline {name}\n"));
                stream.push_str(&format!("data {}\n{text}", text.len()));
            }
        };
        commit(
            start - DAY,
            "feat: base files\n",
            &[
                ("m.py", "def f():\n    return 0\n"),
                ("README.md", "# span fixture\n"),
            ],
        );
        // A tiny file whose one function's return changes each time: 400 changes, ten a week.
        for week in 0..40i64 {
            for j in 0..10i64 {
                let time = start + week * 7 * DAY + (j / 2) * DAY + (j % 2) * 12 * 3_600;
                let m = format!("def f():\n    return {}\n", week * 10 + j + 1);
                commit(time, &format!("feat: f{week}_{j}\n"), &[("m.py", &m)]);
            }
        }
        // HEAD: Wednesday of week 40, two days after the last week's Monday.
        let head_time = start + 40 * 7 * DAY + 2 * DAY;
        commit(
            head_time,
            "docs: a note\n",
            &[("README.md", "# span fixture\n\nmore\n")],
        );
        let mut child = Command::new("git")
            .current_dir(&root)
            .args(["fast-import", "--quiet"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(stream.as_bytes())
            .unwrap();
        let status = child.wait().unwrap();
        assert!(status.success(), "fast-import failed");
        git(&root, &["checkout", "-q", "-f", "main"], head_time);
        root
    })
}

/// A long, busy history is sampled at most once per week's cap over the span, instead of
/// measuring the newest 50 changes (five weeks, less than the 60-day window) and skipping every
/// period. Two runs sample the same changes.
#[test]
fn a_span_is_sampled_per_week_and_validates_where_newest_changes_would_skip() {
    let repo = span_fixture();
    let options = Options {
        period: Period::Week,
        per_week: 5,
        ..Options::default()
    };
    let report = validate::validate(repo, &options, |_: &str, _: usize, _: usize| {}).unwrap();
    assert_eq!(report.span.from, "2026-01-05");
    assert_eq!(report.span.to, "2026-10-14");
    assert_eq!(report.span.changes, 400);
    assert_eq!(report.span.measured, 200, "5 a week over 40 weeks");
    assert!(!report.periods.is_empty(), "{:?}", report.skipped);
    assert!(report.total.changes > 0);
    // The earliest validated week is the first with a 30-change calibration old enough:
    // 15 weeks in, 5 changes a week from week 15 to week 31 are observed at HEAD.
    assert_eq!(report.total.changes, 85);
    assert!(
        report
            .skipped
            .iter()
            .any(|s| s.why.contains("use a larger --per-week"))
    );
    let said = validate::text(&report);
    assert!(
        said.contains("span 2026-01-05 to 2026-10-14: 400 changes, 200 measured"),
        "{said}"
    );

    // The same sampling on a second run.
    let again = validate::validate(repo, &options, |_: &str, _: usize, _: usize| {}).unwrap();
    assert_eq!(report, again);

    // The old bound: the newest 50 changes cover five weeks, less than the 60-day window, so
    // every period is skipped, and the report says which flag would help.
    let old = validate::validate(
        repo,
        &Options {
            max_changes: Some(50),
            ..Options::default()
        },
        |_: &str, _: usize, _: usize| {},
    )
    .unwrap();
    assert!(old.periods.is_empty());
    assert!(!old.skipped.is_empty());
    assert_eq!(old.span.changes, 50);
    assert_eq!(old.span.measured, 50);
    assert!(
        old.skipped.iter().all(|s| s.why.contains("use --since")),
        "{:?}",
        old.skipped
    );
    assert!(
        old.skipped.iter().any(|s| s.why.contains("history covers")),
        "{:?}",
        old.skipped
    );
}

/// `fp calibrate --dump --since ... --per-week N` samples the span from the date to HEAD, at
/// most N changes per calendar week chosen evenly by commit order, and the dump keeps changes
/// still inside the window unjudged. A dump with zero judged changes fails with a clear message.
#[test]
fn calibrate_dump_samples_since_and_per_week_and_fails_on_zero_judged() {
    let repo = span_fixture();
    let dir = std::env::temp_dir().join(format!("fp-cal-dump-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dump.jsonl");
    let run = |path: &Path, since: &str| {
        Command::new(env!("CARGO_BIN_EXE_fp"))
            .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
            .args([
                "calibrate",
                "--root",
                repo.to_str().unwrap(),
                "--dry-run",
                "--dump",
                path.to_str().unwrap(),
                "--since",
                since,
                "--per-week",
                "3",
            ])
            .output()
            .unwrap()
    };

    let out = run(&path, "2026-03-02");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rows: Vec<serde_json::Value> = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // The fixture starts Monday 2026-01-05 with ten changes a week for 40 weeks; from
    // 2026-03-02 (week 8) at 3 a week gives 32 weeks' worth, 96 rows.
    let start = BASE + 4 * DAY;
    let since = start + 8 * 7 * DAY;
    assert_eq!(rows.len(), 96);
    let mut weeks: std::collections::BTreeMap<i64, Vec<i64>> = std::collections::BTreeMap::new();
    for r in &rows {
        let time = r["time"].as_i64().unwrap();
        assert!(time >= since, "change before --since: {r}");
        let week = (time - start).div_euclid(7 * DAY);
        weeks
            .entry(week)
            .or_default()
            .push(time - (start + week * 7 * DAY));
    }
    assert_eq!(
        weeks.keys().copied().collect::<Vec<_>>(),
        (8..40).collect::<Vec<_>>()
    );
    for offsets in weeks.values() {
        // Indices 1, 5 and 8 of each week's ten changes, chosen evenly by commit order.
        let mut offsets = offsets.clone();
        offsets.sort();
        assert_eq!(offsets, vec![12 * 3_600, 2 * DAY + 12 * 3_600, 4 * DAY]);
    }
    // No fix pairs, so auto's 60-day window leaves the last weeks unjudged, not dropped.
    let head = start + 40 * 7 * DAY + 2 * DAY;
    let mut judged = 0;
    for r in &rows {
        let old = (head - r["time"].as_i64().unwrap()) as f64 / DAY as f64 >= 60.0;
        assert_eq!(r["observed"], old, "{r}");
        assert_eq!(r["fixed_later"].is_boolean(), old, "{r}");
        judged += usize::from(old);
    }
    assert!(
        judged >= 30,
        "calibration needs enough judged changes: {judged}"
    );
    assert!(judged < rows.len());

    // Every measured change still inside a long window: zero judged changes fails loudly.
    let zero = dir.join("zero.jsonl");
    let week = week_fixture();
    let out = Command::new(env!("CARGO_BIN_EXE_fp"))
        .env("XDG_DATA_HOME", env!("CARGO_TARGET_TMPDIR"))
        .args([
            "calibrate",
            "--root",
            week.path.to_str().unwrap(),
            "--dry-run",
            "--window",
            "1000",
            "--dump",
            zero.to_str().unwrap(),
            "--since",
            "2026-01-01",
            "--per-week",
            "3",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success(), "zero judged changes must fail");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("zero judged changes"), "{err}");
    assert!(err.contains("--window"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A command that exited or was killed at its deadline, with what it wrote.
struct Run {
    succeeded: bool,
    stderr: Vec<u8>,
    timed_out: bool,
}

/// Run a command, killing it at `limit`; a hang fails the test instead of stalling CI.
fn run_with_timeout(mut cmd: Command, limit: Duration) -> Run {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let out_thread = std::thread::spawn(move || {
        let mut sink = Vec::new();
        out.read_to_end(&mut sink).unwrap();
    });
    let err_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        err.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait().unwrap() {
            Some(status) => break Some(status),
            None if start.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                timed_out = true;
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    out_thread.join().unwrap();
    let stderr = err_thread.join().unwrap();
    Run {
        succeeded: status.is_some_and(|s| s.success()),
        stderr,
        timed_out,
    }
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The real git, before a wrapper directory is put ahead of it in PATH.
fn real_git() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("git"))
        .find(|path| path.is_file())
        .expect("git in PATH")
}

fn wrapper(dir: &Path, body: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join("git");
    std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn wrapped_path(dir: &Path) -> String {
    format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

fn history(root: &Path, docs: usize) {
    git(root, &["init", "-q", "-b", "main"], at(0, 0));
    std::fs::write(root.join("base.py"), "def base():\n    return 0\n").unwrap();
    std::fs::write(root.join("notes.md"), "start\n").unwrap();
    git(root, &["add", "."], at(0, 0));
    git(root, &["commit", "-q", "-m", "base"], at(0, 0));
    for i in 0..docs {
        let mut text = std::fs::read_to_string(root.join("notes.md")).unwrap();
        text.push_str(&format!("note {i}\n"));
        std::fs::write(root.join("notes.md"), text).unwrap();
        git(
            root,
            &["commit", "-q", "-a", "-m", &format!("note {i}")],
            at(i as i64 + 1, 0),
        );
    }
}

/// `fp calibrate` starts one git for a names stream and one for patches whatever the number of
/// changes; a per-change command would grow with it.
#[test]
fn git_processes_do_not_grow_with_the_number_of_changes() {
    let dir = scratch_dir("git-count");
    let real = real_git();
    let wrap = dir.join("bin");
    wrapper(
        &wrap,
        "printf '%s\\n' \"$*\" >> \"$FP_GIT_LOG\"\nexec \"$FP_REAL_GIT\" \"$@\"\n",
    );
    let mut counts = Vec::new();
    let mut logs = Vec::new();
    for docs in [2usize, 8] {
        let root = dir.join(format!("repo{docs}"));
        std::fs::create_dir_all(&root).unwrap();
        history(&root, docs);
        let log = dir.join(format!("log{docs}.txt"));
        let run = run_with_timeout(
            {
                let mut cmd = Command::new(env!("CARGO_BIN_EXE_fp"));
                cmd.env("XDG_DATA_HOME", dir.join("xdg"))
                    .env("PATH", wrapped_path(&wrap))
                    .env("FP_REAL_GIT", &real)
                    .env("FP_GIT_LOG", &log)
                    .args([
                        "calibrate",
                        "--root",
                        root.to_str().unwrap(),
                        "--dry-run",
                        "--max-changes",
                        "100",
                    ]);
                cmd
            },
            Duration::from_secs(30),
        );
        assert!(
            !run.timed_out,
            "fp hung: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let text = std::fs::read_to_string(&log).unwrap();
        counts.push(text.lines().count());
        logs.push(text);
    }
    assert_eq!(
        counts[0], counts[1],
        "git processes grew with the number of changes: {counts:?}"
    );
    for text in &logs {
        assert!(text.contains("diff-tree --stdin"), "{text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `fp calibrate --dump` reads blobs through one lazy `git cat-file --batch` whatever the
/// number of changed code files; a per-file `git cat-file blob` would grow with it.
#[test]
fn dump_asks_git_for_blobs_once_whatever_the_number_of_changed_code_files() {
    let dir = scratch_dir("dump-blob-count");
    let real = real_git();
    let wrap = dir.join("bin");
    wrapper(
        &wrap,
        "printf '%s\\n' \"$*\" >> \"$FP_GIT_LOG\"\nexec \"$FP_REAL_GIT\" \"$@\"\n",
    );
    let mut counts = Vec::new();
    for files in [1usize, 4] {
        let root = dir.join(format!("repo{files}"));
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"], at(0, 0));
        for i in 0..4 {
            std::fs::write(
                root.join(format!("f{i}.py")),
                format!("def f{i}():\n    return 0\n"),
            )
            .unwrap();
        }
        git(&root, &["add", "."], at(0, 0));
        git(&root, &["commit", "-q", "-m", "base"], at(0, 0));
        for step in 1..=2 {
            for i in 0..files {
                std::fs::write(
                    root.join(format!("f{i}.py")),
                    format!("def f{i}():\n    return {step}\n"),
                )
                .unwrap();
            }
            git(&root, &["add", "."], at(step, 0));
            git(
                &root,
                &["commit", "-q", "-m", &format!("feat: change {step}")],
                at(step, 0),
            );
        }
        let dump = dir.join(format!("dump{files}.jsonl"));
        let log = dir.join(format!("log{files}.txt"));
        let run = run_with_timeout(
            {
                let mut cmd = Command::new(env!("CARGO_BIN_EXE_fp"));
                cmd.env("XDG_DATA_HOME", dir.join("xdg"))
                    .env("FP_CACHE_DIR", "off")
                    .env("PATH", wrapped_path(&wrap))
                    .env("FP_REAL_GIT", &real)
                    .env("FP_GIT_LOG", &log)
                    .args([
                        "calibrate",
                        "--root",
                        root.to_str().unwrap(),
                        "--dry-run",
                        "--dump",
                        dump.to_str().unwrap(),
                        "--max-changes",
                        "100",
                    ]);
                cmd
            },
            Duration::from_secs(120),
        );
        assert!(
            !run.timed_out,
            "fp hung with {files} changed files: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let rows: Vec<serde_json::Value> = std::fs::read_to_string(&dump)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(rows.len(), 2, "two code changes in the dump");
        assert!(
            rows.iter().any(|r| r["change_measures"].is_object()),
            "change measures were not measured: {rows:?}"
        );
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains(" cat-file --batch"), "{text}");
        counts.push(text.lines().count());
    }
    assert_eq!(
        counts[0], counts[1],
        "git starts grew with the number of changed code files: {counts:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `fp validate` reads a validated change's sides through one lazy `git cat-file --batch`
/// whatever the number of changed code files; per-file `git show` would grow with it.
#[test]
fn validate_asks_git_for_blobs_once_whatever_the_number_of_changed_code_files() {
    let dir = scratch_dir("validate-blob-count");
    let real = real_git();
    let wrap = dir.join("bin");
    wrapper(
        &wrap,
        "printf '%s\\n' \"$*\" >> \"$FP_GIT_LOG\"\nexec \"$FP_REAL_GIT\" \"$@\"\n",
    );
    let mut counts = Vec::new();
    for files in [1usize, 4] {
        let root = dir.join(format!("repo{files}"));
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"], at(-101, 0));
        for i in 0..4 {
            std::fs::write(
                root.join(format!("f{i}.py")),
                format!("def f{i}():\n    return 0\n"),
            )
            .unwrap();
        }
        std::fs::write(root.join("README.md"), "# count fixture\n").unwrap();
        git(&root, &["add", "."], at(-101, 0));
        git(&root, &["commit", "-q", "-m", "base"], at(-101, 0));
        for step in 0..32 {
            std::fs::write(
                root.join("f0.py"),
                format!("def f0():\n    return 0\n\ndef c{step}():\n    return {step}\n"),
            )
            .unwrap();
            git(&root, &["add", "."], at(-100 + step, 0));
            git(
                &root,
                &["commit", "-q", "-m", &format!("feat: c{step}")],
                at(-100 + step, 0),
            );
        }
        for i in 0..files {
            std::fs::write(
                root.join(format!("f{i}.py")),
                format!("def f{i}():\n    return 1\n\ndef focused():\n    return 1\n"),
            )
            .unwrap();
        }
        git(&root, &["add", "."], at(4, 0));
        git(&root, &["commit", "-q", "-m", "feat: focused"], at(4, 0));
        std::fs::write(root.join("README.md"), "# count fixture\n\nmore\n").unwrap();
        git(&root, &["add", "."], at(73, 12));
        git(&root, &["commit", "-q", "-m", "docs: a note"], at(73, 12));
        let report = dir.join(format!("report{files}.json"));
        let log = dir.join(format!("log{files}.txt"));
        let run = run_with_timeout(
            {
                let mut cmd = Command::new(env!("CARGO_BIN_EXE_fp"));
                cmd.env("XDG_DATA_HOME", dir.join("xdg"))
                    .env("FP_CACHE_DIR", "off")
                    .env("PATH", wrapped_path(&wrap))
                    .env("FP_REAL_GIT", &real)
                    .env("FP_GIT_LOG", &log)
                    .args([
                        "validate",
                        "--root",
                        root.to_str().unwrap(),
                        "--period",
                        "week",
                        "--from",
                        "2026-01-05",
                        "--to",
                        "2026-01-05",
                        "--max-changes",
                        "1000",
                        "--json",
                        report.to_str().unwrap(),
                    ]);
                cmd
            },
            Duration::from_secs(120),
        );
        assert!(
            !run.timed_out,
            "fp hung with {files} changed files: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(
            run.succeeded,
            "validate failed with {files} files: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
        assert_eq!(
            value["changes"].as_array().unwrap().len(),
            1,
            "one validated change: {value}"
        );
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains(" cat-file --batch"), "{text}");
        counts.push(text.lines().count());
    }
    assert_eq!(
        counts[0], counts[1],
        "git starts grew with the number of changed code files: {counts:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A patch larger than the pipe buffer (80 KB of added lines) must be read while git writes it.
#[test]
fn a_patch_larger_than_the_pipe_buffer_does_not_block() {
    let root = scratch_dir("git-huge-patch");
    git(&root, &["init", "-q", "-b", "main"], at(0, 0));
    std::fs::write(root.join("base.py"), "def base():\n    return 0\n").unwrap();
    git(&root, &["add", "."], at(0, 0));
    git(&root, &["commit", "-q", "-m", "base"], at(0, 0));
    let big = "value = 1\n".repeat(8_000);
    assert!(big.len() > 64 * 1024, "{}", big.len());
    std::fs::write(root.join("big.py"), big).unwrap();
    git(&root, &["add", "."], at(1, 0));
    git(&root, &["commit", "-q", "-m", "big"], at(1, 0));
    let run = run_with_timeout(
        {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_fp"));
            cmd.env("XDG_DATA_HOME", root.join("xdg")).args([
                "calibrate",
                "--root",
                root.to_str().unwrap(),
                "--dry-run",
                "--max-changes",
                "1",
            ]);
            cmd
        },
        Duration::from_secs(30),
    );
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.timed_out,
        "a patch over the pipe buffer blocked the reader: {err}"
    );
    assert!(err.contains("measuring"), "did not reach measuring: {err}");
    let _ = std::fs::remove_dir_all(&root);
}

/// A git that dies after writing part of a response is an error carrying git's own text, not a
/// shorter list of changes.
#[test]
fn git_dying_mid_response_is_an_error_with_its_text() {
    let dir = scratch_dir("git-dies");
    let root = dir.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    history(&root, 1);
    let wrap = dir.join("bin");
    wrapper(
        &wrap,
        "case \" $* \" in\n  *\" diff-tree \"*) printf 'partial'; printf 'fatal: fake diff-tree death\\n' >&2; exit 7 ;;\nesac\nexec \"$FP_REAL_GIT\" \"$@\"\n",
    );
    let run = run_with_timeout(
        {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_fp"));
            cmd.env("XDG_DATA_HOME", dir.join("xdg"))
                .env("PATH", wrapped_path(&wrap))
                .env("FP_REAL_GIT", real_git())
                .args([
                    "calibrate",
                    "--root",
                    root.to_str().unwrap(),
                    "--dry-run",
                    "--max-changes",
                    "10",
                ]);
            cmd
        },
        Duration::from_secs(30),
    );
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(!run.timed_out, "fp hung on a dying git: {err}");
    assert!(!run.succeeded, "a dying git was not an error: {err}");
    assert!(
        err.contains("fatal: fake diff-tree death"),
        "git's text is missing: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Files the walk leaves out are not part of a change's findings, and a commit touching only
/// such files is not sampled by validate or calibrate.
#[test]
fn validate_leaves_out_vendored_excluded_and_marked_files() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("validate-visible-fixture");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"], at(0, 0));
    std::fs::write(root.join("base.py"), "def base():\n    return 0\n").unwrap();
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
    git(&root, &["add", "."], at(0, 0));
    git(&root, &["commit", "-q", "-m", "base"], at(0, 0));
    // 30 calibration changes, old enough for April's 60-day window.
    for i in 0..30usize {
        std::fs::write(
            root.join(format!("c{i}.py")),
            plain(&format!("c{i}"), &i.to_string()),
        )
        .unwrap();
        git(&root, &["add", "."], at(1 + i as i64, 0));
        git(
            &root,
            &["commit", "-q", "-m", &format!("c{i}")],
            at(1 + i as i64, 0),
        );
    }
    // A mixed change: its own plain file, plus a vendored swallowed error.
    std::fs::write(root.join("own.py"), plain("own", "1")).unwrap();
    let vendor = root.join("vendor/v.py");
    std::fs::create_dir_all(vendor.parent().unwrap()).unwrap();
    std::fs::write(&vendor, swallowed("vend", "base()")).unwrap();
    git(&root, &["add", "."], at(91, 0));
    git(&root, &["commit", "-q", "-m", "mixed"], at(91, 0));
    let mixed = head(&root);
    // A commit touching only a generated-header file.
    std::fs::write(
        root.join("header.py"),
        format!(
            "# Code generated by a tool. DO NOT EDIT.\n{}",
            swallowed("head", "base()")
        ),
    )
    .unwrap();
    git(&root, &["add", "."], at(92, 0));
    git(&root, &["commit", "-q", "-m", "header only"], at(92, 0));
    let header_only = head(&root);
    // HEAD's docs commit at day 165, so April's changes have had the 60-day window.
    std::fs::write(root.join("README.md"), "# fixture\n").unwrap();
    git(&root, &["add", "."], at(165, 0));
    git(&root, &["commit", "-q", "-m", "docs"], at(165, 0));

    let report: Report = validate::validate(
        &root,
        &Options {
            period: Period::Month,
            from: Some("2026-04".into()),
            to: Some("2026-04".into()),
            max_changes: Some(1000),
            ..Options::default()
        },
        &mut |_: &str, _: usize, _: usize| {},
    )
    .unwrap();
    assert_eq!(report.changes.len(), 1, "{:?}", report.changes);
    assert_eq!(report.changes[0].change, mixed);
    assert!(
        !report.changes[0]
            .findings
            .iter()
            .any(|f| f.kind == "swallowed_errors"),
        "{:?}",
        report.changes[0]
    );
    assert!(!report.changes.iter().any(|c| c.change == header_only));
    let _ = std::fs::remove_dir_all(&root);
}
