//! `fp report models`: the outcomes ledger (`fp mine outcomes`) grouped by area and model, with
//! counts and intervals, and no verdict where there are too few beads to give one.
//!
//! Agent cost is noisy (the same task varies about 2.5x between runs, research note 01), and
//! beads are not assigned to models at random, so the report compares models only within one
//! area, shows each rate with its 95% interval, calls a difference only when both groups have
//! the minimum count and their intervals don't overlap, and says how many of an area's beads were
//! assigned by the experiment's split rule rather than chosen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The label that marks a bead assigned by the experiment's split rule.
pub const SPLIT_LABEL: &str = "assigned:split";

/// The part of a ledger row (`fp mine outcomes`) the report reads.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Row {
    pub issue: Option<String>,
    pub branch: String,
    pub labels: Vec<String>,
    pub areas: Vec<String>,
    pub merged_at: String,
    pub ci_failed_runs: Option<usize>,
    pub sent_back: Option<usize>,
    pub first_pass: Option<bool>,
    pub escalated: Option<bool>,
    pub broke_main: Option<usize>,
    pub reverted: Option<bool>,
    pub spend: Option<Spend>,
    pub models: Vec<Share>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Spend {
    pub tokens: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Share {
    pub model: String,
    pub tokens: u64,
}

/// Rows from JSON lines, skipping blank lines.
pub fn parse_rows(text: &str) -> anyhow::Result<Vec<Row>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| Ok(serde_json::from_str(l)?))
        .collect()
}

/// A bead's model and where it came from: the model with most tokens in its row, else its
/// `model:*` label (`from_label`).
pub fn model_of(row: &Row) -> Option<(String, bool)> {
    let mut by_model: BTreeMap<&str, u64> = BTreeMap::new();
    for s in row.models.iter().filter(|s| s.model != "unknown") {
        *by_model.entry(&s.model).or_default() += s.tokens;
    }
    if let Some((m, _)) = by_model
        .into_iter()
        .max_by_key(|(m, t)| (*t, std::cmp::Reverse(*m)))
    {
        return Some((m.to_owned(), false));
    }
    row.labels
        .iter()
        .find_map(|l| l.strip_prefix("model:"))
        .map(|m| (m.to_owned(), true))
}

/// A share of beads, with its 95% Wilson interval.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Rate {
    pub n: usize,
    pub of: usize,
    pub rate: f64,
    pub low: f64,
    pub high: f64,
}

impl Rate {
    pub fn new(n: usize, of: usize) -> Rate {
        let (low, high) = wilson(n, of);
        Rate {
            n,
            of,
            rate: if of == 0 { 0.0 } else { n as f64 / of as f64 },
            low,
            high,
        }
    }
}

/// The 95% Wilson score interval for `k` of `n`; the whole range for no beads.
pub fn wilson(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (k, n) = (k as f64, n as f64);
    let z = 1.96_f64;
    let p = k / n;
    let denom = 1.0 + z * z / n;
    let centre = (p + z * z / (2.0 * n)) / denom;
    let half = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt() / denom;
    ((centre - half).max(0.0), (centre + half).min(1.0))
}

/// The median and quartiles of some numbers.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Spread {
    pub n: usize,
    pub median: f64,
    pub q1: f64,
    pub q3: f64,
}

fn spread(mut xs: Vec<f64>) -> Option<Spread> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    let at = |q: f64| {
        let pos = q * (xs.len() - 1) as f64;
        let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
        xs[lo] + (xs[hi] - xs[lo]) * (pos - lo as f64)
    };
    Some(Spread {
        n: xs.len(),
        median: at(0.5),
        q1: at(0.25),
        q3: at(0.75),
    })
}

/// One model's beads in one area.
#[derive(Clone, Debug, Serialize)]
pub struct ModelGroup {
    pub model: String,
    pub beads: usize,
    /// Beads whose model came from a `model:*` label because no agent records tied the model.
    pub model_from_label: usize,
    pub first_pass: Option<Rate>,
    pub mean_changes_rounds: Option<f64>,
    pub mean_ci_failures: Option<f64>,
    pub escalated: Option<Rate>,
    pub main_broken: Option<Rate>,
    pub reverted: Option<Rate>,
    /// Tokens spent, over the beads that have agent records (the ledger has no quota figure).
    pub tokens: Option<Spread>,
    /// At least the minimum count of beads: the group may be compared.
    pub enough: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Area {
    pub area: String,
    pub beads: usize,
    /// "ok", or "not enough beads": fewer than two models have the minimum count here.
    pub status: &'static str,
    pub assigned_by_split: usize,
    pub assigned_by_choice: usize,
    pub models: Vec<ModelGroup>,
    /// What can be said of the models' first-pass rates, a line per pair compared.
    pub comparisons: Vec<String>,
    /// The pairs where a difference is called: the higher first-pass rate's model, the lower's.
    pub called: Vec<Call>,
}

/// A difference in first-pass rates the report calls: the intervals don't overlap.
#[derive(Clone, Debug, Serialize)]
pub struct Call {
    pub higher: String,
    pub lower: String,
    pub higher_first_pass: Rate,
    pub lower_first_pass: Rate,
}

/// The fewest beads a model needs in an area to be compared there, unless told otherwise.
pub const DEFAULT_MIN_BEADS: usize = 5;

#[derive(Clone, Debug, Serialize)]
pub struct ModelReport {
    pub lane: Option<String>,
    pub min_beads: usize,
    pub beads: usize,
    /// Beads with neither agent records nor a `model:*` label: left out.
    pub without_model: usize,
    pub areas: Vec<Area>,
}

/// An area's beads by model, each with whether its model came from a label.
type ByModel<'a> = BTreeMap<String, Vec<(&'a Row, bool)>>;

/// Group `rows` (those with `lane:<lane>`, when given) by area and model. A bead touching
/// several areas counts in each.
pub fn report(rows: &[Row], lane: Option<&str>, min_beads: usize) -> ModelReport {
    let wanted = lane.map(|l| format!("lane:{l}"));
    let rows: Vec<&Row> = rows
        .iter()
        .filter(|r| wanted.as_ref().is_none_or(|w| r.labels.contains(w)))
        .collect();
    let mut without_model = 0;
    let mut cells: BTreeMap<String, ByModel> = BTreeMap::new();
    for r in &rows {
        let Some((model, from_label)) = model_of(r) else {
            without_model += 1;
            continue;
        };
        let areas: Vec<&str> = if r.areas.is_empty() {
            vec!["."]
        } else {
            r.areas.iter().map(String::as_str).collect()
        };
        for a in areas {
            cells
                .entry(a.to_owned())
                .or_default()
                .entry(model.clone())
                .or_default()
                .push((r, from_label));
        }
    }
    let areas = cells
        .into_iter()
        .map(|(area, models)| area_of(area, models, min_beads))
        .collect();
    ModelReport {
        lane: lane.map(str::to_owned),
        min_beads,
        beads: rows.len(),
        without_model,
        areas,
    }
}

fn area_of(area: String, models: ByModel, min_beads: usize) -> Area {
    let mut seen: BTreeMap<&str, bool> = BTreeMap::new();
    for (r, _) in models.values().flatten() {
        let key = r.issue.as_deref().unwrap_or(&r.branch);
        seen.insert(key, r.labels.iter().any(|l| l == SPLIT_LABEL));
    }
    let split = seen.values().filter(|s| **s).count();
    let mut groups: Vec<ModelGroup> = models
        .into_iter()
        .map(|(model, rs)| group(model, &rs, min_beads))
        .collect();
    groups.sort_by(|a, b| b.beads.cmp(&a.beads).then(a.model.cmp(&b.model)));
    let enough: Vec<&ModelGroup> = groups.iter().filter(|g| g.enough).collect();
    let mut comparisons = Vec::new();
    let mut called = Vec::new();
    for (i, a) in enough.iter().enumerate() {
        for b in &enough[i + 1..] {
            if let (Some(ar), Some(br)) = (&a.first_pass, &b.first_pass) {
                comparisons.push(compare(a, b, ar, br));
                if let Some(c) = call(a, b, ar, br) {
                    called.push(c);
                }
            } else {
                comparisons.push(format!(
                    "{} and {}: first pass unknown, not compared",
                    a.model, b.model
                ));
            }
        }
    }
    Area {
        beads: seen.len(),
        status: if enough.len() >= 2 {
            "ok"
        } else {
            "not enough beads"
        },
        assigned_by_split: split,
        assigned_by_choice: seen.len() - split,
        area,
        models: groups,
        comparisons,
        called,
    }
}

fn group(model: String, rs: &[(&Row, bool)], min_beads: usize) -> ModelGroup {
    let n = rs.len();
    let rate = |f: &dyn Fn(&Row) -> Option<bool>| -> Option<Rate> {
        let values: Option<Vec<bool>> = rs.iter().map(|(r, _)| f(r)).collect();
        values.map(|v| Rate::new(v.iter().filter(|b| **b).count(), v.len()))
    };
    let mean = |f: &dyn Fn(&Row) -> Option<usize>| -> Option<f64> {
        let values: Option<Vec<usize>> = rs.iter().map(|(r, _)| f(r)).collect();
        values.map(|v| v.iter().sum::<usize>() as f64 / v.len() as f64)
    };
    ModelGroup {
        model,
        beads: n,
        model_from_label: rs.iter().filter(|(_, l)| *l).count(),
        first_pass: rate(&|r| r.first_pass),
        mean_changes_rounds: mean(&|r| r.sent_back),
        mean_ci_failures: mean(&|r| r.ci_failed_runs),
        escalated: rate(&|r| r.escalated),
        main_broken: rate(&|r| r.broke_main.map(|n| n > 0)),
        reverted: rate(&|r| r.reverted),
        tokens: spread(
            rs.iter()
                .filter_map(|(r, _)| r.spend.as_ref().map(|s| s.tokens as f64))
                .collect(),
        ),
        enough: n >= min_beads,
    }
}

/// The call on two groups' first-pass rates, when their intervals don't overlap.
fn call(a: &ModelGroup, b: &ModelGroup, ar: &Rate, br: &Rate) -> Option<Call> {
    let (hi, lo) = if ar.rate >= br.rate { (a, b) } else { (b, a) };
    let (hi_rate, lo_rate) = if ar.rate >= br.rate {
        (ar, br)
    } else {
        (br, ar)
    };
    (hi_rate.low > lo_rate.high).then(|| Call {
        higher: hi.model.clone(),
        lower: lo.model.clone(),
        higher_first_pass: hi_rate.clone(),
        lower_first_pass: lo_rate.clone(),
    })
}

/// What two groups' first-pass rates say: a difference only when the intervals don't overlap.
fn compare(a: &ModelGroup, b: &ModelGroup, x: &Rate, y: &Rate) -> String {
    let pct = |r: &Rate| {
        format!(
            "{:.0}% [{:.0}-{:.0}%]",
            r.rate * 100.0,
            r.low * 100.0,
            r.high * 100.0
        )
    };
    let (hi, lo, hi_rate, lo_rate) = if x.rate >= y.rate {
        (a, b, x, y)
    } else {
        (b, a, y, x)
    };
    if hi_rate.low > lo_rate.high {
        format!(
            "first pass: {} higher than {} ({} vs {})",
            hi.model,
            lo.model,
            pct(hi_rate),
            pct(lo_rate)
        )
    } else {
        format!(
            "first pass: no difference called between {} and {} ({} vs {}; intervals overlap)",
            a.model,
            b.model,
            pct(x),
            pct(y)
        )
    }
}

/// The report from the `outcomes` table of the database at `db`, for the repository at `repo`
/// (`fp mine outcomes REPO --into-db` keys its rows by that clone's canonical path): all lanes,
/// the default minimum count. `None` when there is no database, no table or no rows.
pub fn load(db: &std::path::Path, repo: &std::path::Path) -> Option<ModelReport> {
    if !db.is_file() {
        return None;
    }
    let conn = crate::db::open_read(db, std::time::Duration::from_secs(2)).ok()?;
    let repo = std::fs::canonicalize(repo).ok()?;
    let mut stmt = conn
        .prepare("SELECT row FROM outcomes WHERE repo = ?1 ORDER BY merged_at")
        .ok()?;
    let texts = stmt
        .query_map([repo.to_string_lossy()], |r| r.get::<_, String>(0))
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let rows = parse_rows(&texts.join("\n")).ok()?;
    (!rows.is_empty()).then(|| report(&rows, None, DEFAULT_MIN_BEADS))
}

/// The report as text.
pub fn text(r: &ModelReport) -> String {
    let mut s = format!(
        "models by area{}: {} beads, minimum {} per model to compare",
        r.lane
            .as_ref()
            .map(|l| format!(", lane {l}"))
            .unwrap_or_default(),
        r.beads,
        r.min_beads
    );
    if r.without_model > 0 {
        s += &format!(
            "\n{} bead(s) have no agent records and no model:* label: left out",
            r.without_model
        );
    }
    s += "\nRates show the share with its 95% interval. Models are compared within an area only;\nbeads touching several areas count in each; token figures are medians (quartiles), quota isn't in the ledger.\n";
    for a in &r.areas {
        s += &format!(
            "\n{}  {} beads, {}; assigned by split rule {} ({:.0}%), by choice {}\n",
            a.area,
            a.beads,
            a.status,
            a.assigned_by_split,
            100.0 * a.assigned_by_split as f64 / a.beads.max(1) as f64,
            a.assigned_by_choice,
        );
        for g in &a.models {
            let p = |x: &Option<Rate>| match x {
                Some(x) => format!(
                    "{:.0}% [{:.0}-{:.0}]",
                    x.rate * 100.0,
                    x.low * 100.0,
                    x.high * 100.0
                ),
                None => "unknown".to_owned(),
            };
            let m = |x: Option<f64>| x.map_or_else(|| "unknown".to_owned(), |v| format!("{v:.2}"));
            s += &format!(
                "  {:<24} {:>3} beads{}  first pass {}  rounds {}  ci fails {}  escalated {}  main broken {}  reverted {}  tokens {}{}\n",
                g.model,
                g.beads,
                if g.enough { "" } else { " (under minimum)" },
                p(&g.first_pass),
                m(g.mean_changes_rounds),
                m(g.mean_ci_failures),
                p(&g.escalated),
                p(&g.main_broken),
                p(&g.reverted),
                g.tokens
                    .as_ref()
                    .map(|t| format!("{:.0} ({:.0}-{:.0}, n={})", t.median, t.q1, t.q3, t.n))
                    .unwrap_or_else(|| "none recorded".into()),
                if g.model_from_label > 0 {
                    format!("  [model from label for {} bead(s)]", g.model_from_label)
                } else {
                    String::new()
                },
            );
        }
        for c in &a.comparisons {
            s += &format!("  {c}\n");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(areas: &[&str], model: &str, first_pass: bool, labels: &[&str]) -> Row {
        Row {
            issue: Some(format!(
                "{model}-{}-{first_pass}-{}",
                areas.join(","),
                labels.len()
            )),
            branch: "b".into(),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            areas: areas.iter().map(|a| a.to_string()).collect(),
            ci_failed_runs: Some(0),
            sent_back: Some(0),
            first_pass: Some(first_pass),
            escalated: Some(false),
            broke_main: Some(0),
            reverted: Some(false),
            models: vec![Share {
                model: model.into(),
                tokens: 100,
            }],
            spend: Some(Spend { tokens: 100 }),
            ..Row::default()
        }
    }

    #[test]
    fn wilson_interval_narrows_with_more_beads() {
        let (l1, h1) = wilson(5, 10);
        let (l2, h2) = wilson(50, 100);
        assert!(l1 < l2 && h2 < h1);
        assert_eq!(wilson(0, 0), (0.0, 1.0));
        assert!((wilson(10, 10).1 - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_beads_model_is_its_largest_share_else_its_label() {
        let mut r = row(&["a"], "opus", true, &["model:sonnet"]);
        r.models = vec![
            Share {
                model: "opus".into(),
                tokens: 10,
            },
            Share {
                model: "sonnet".into(),
                tokens: 30,
            },
            Share {
                model: "unknown".into(),
                tokens: 99,
            },
        ];
        assert_eq!(model_of(&r), Some(("sonnet".into(), false)));
        r.models.clear();
        assert_eq!(model_of(&r), Some(("sonnet".into(), true)));
        r.labels.clear();
        assert_eq!(model_of(&r), None);
    }

    #[test]
    fn areas_under_the_minimum_are_marked_and_not_compared() {
        let mut rows = Vec::new();
        // crates/a: 6 opus beads all first pass, 6 sonnet beads none; crates/b: 2 and 2.
        for i in 0..6 {
            let mut o = row(&["crates/a"], "opus", true, &["lane:x", "assigned:split"]);
            o.issue = Some(format!("o{i}"));
            let mut s = row(&["crates/a"], "sonnet", false, &["lane:x"]);
            s.issue = Some(format!("s{i}"));
            rows.extend([o, s]);
        }
        for i in 0..2 {
            for m in ["opus", "sonnet"] {
                let mut r = row(&["crates/b"], m, true, &["lane:x"]);
                r.issue = Some(format!("{m}b{i}"));
                rows.push(r);
            }
        }
        rows.push(row(&["crates/a"], "opus", true, &["lane:other"]));
        let r = report(&rows, Some("x"), 5);
        assert_eq!(r.beads, 16);
        let (a, b) = (&r.areas[0], &r.areas[1]);
        assert_eq!((a.area.as_str(), a.status, a.beads), ("crates/a", "ok", 12));
        assert_eq!((a.assigned_by_split, a.assigned_by_choice), (6, 6));
        assert!(
            a.comparisons[0].contains("opus higher than sonnet"),
            "{:?}",
            a.comparisons
        );
        assert_eq!((b.status, b.comparisons.len()), ("not enough beads", 0));
        assert_eq!((a.called.len(), a.called[0].higher.as_str()), (1, "opus"));
        assert!(b.called.is_empty());
        assert!(text(&r).contains("not enough beads"));
        // Everything, when no lane is given.
        assert_eq!(report(&rows, None, 5).beads, 17);
    }

    #[test]
    fn a_row_written_before_the_ci_time_change_still_reads_with_its_old_values() {
        let old = r#"{"issue":"wk-1","issue_type":"bug","priority":1,"labels":["lane:x"],"branch":"agent/wk-1","merged":"aaa","merged_at":"2026-12-10T10:00:00Z","files":1,"lines":10,"areas":["crates/a"],"ci_failed_runs":2,"ci_failed_minutes":17.5,"ci_error_runs":1,"sent_back":1,"threads":0,"threads_dismissed":0,"fixed_later":0,"reverted":false,"queue_drops":0,"queue_drop_kinds":[],"broke_main":0,"claimed_at":null,"claimed_from":null,"claim_to_merge_minutes":null,"concurrent":0,"first_pass":false,"spend":null,"models":[{"model":"opus","subagent":false,"tokens":10,"calls":1}],"escalated":false}"#;
        let rows = parse_rows(old).unwrap();
        let r = &rows[0];
        assert_eq!(r.ci_failed_runs, Some(2));
        assert_eq!(r.first_pass, Some(false));
        let report = report(&rows, None, 1);
        let g = &report.areas[0].models[0];
        assert_eq!(g.mean_ci_failures, Some(2.0));
        assert_eq!(g.first_pass.as_ref().map(|r| r.of), Some(1));
    }

    #[test]
    fn a_missing_ci_count_is_unknown_not_zero() {
        let raw = r#"{"branch":"agent/x","areas":["a"],"merged_at":"2026-12-10T10:00:00Z","first_pass":false,"models":[{"model":"opus","tokens":10}]}"#;
        let rows = parse_rows(raw).unwrap();
        assert_eq!(rows[0].ci_failed_runs, None);
        let r = report(&rows, None, 1);
        let g = &r.areas[0].models[0];
        assert_eq!(g.mean_ci_failures, None);
        let v = serde_json::to_value(&r).unwrap();
        assert!(v["areas"][0]["models"][0]["mean_ci_failures"].is_null());
        assert!(text(&r).contains("ci fails unknown"));
        assert!(!text(&r).contains("ci fails 0.00"));
    }

    #[test]
    fn overlapping_intervals_are_not_called() {
        let mut rows = Vec::new();
        for i in 0..5 {
            for (m, fp) in [("opus", i < 4), ("sonnet", i < 2)] {
                let mut r = row(&["a"], m, fp, &[]);
                r.issue = Some(format!("{m}{i}"));
                rows.push(r);
            }
        }
        let r = report(&rows, None, 5);
        assert!(r.areas[0].comparisons[0].contains("no difference called"));
        assert!(r.areas[0].called.is_empty());
    }
}
