//! Which files on fp's reading list agents actually read, and how to order the list so the
//! first few are the ones they will.
//!
//! Each file on a task's reading list that the task didn't change is a candidate, described
//! by how it relates to the changed files and what it is; whether the task read it is the
//! label. Orderings are compared by precision and recall at the top of the list. The learned
//! ordering (naive Bayes over the features) is scored on each task with the others as its
//! training data, so it is never tested on what it learned from.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;

use crate::project::Project;

/// One file on a task's reading list, not changed by it.
#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    /// Which task (index in the report's tasks).
    pub task: usize,
    pub path: String,
    /// 1: a changed file depends on it directly; 2: within two edges; 0: neither.
    pub hop: u8,
    /// It depends on a changed file directly.
    pub dependent: bool,
    /// How many changed files it is a direct dependency or dependent of.
    pub links: usize,
    pub same_dir: bool,
    pub same_package: bool,
    pub tokens: u64,
    pub afferent: usize,
    pub is_test: bool,
    /// `lib.rs`, `mod.rs`, `main.rs`, `__init__.py`, `index.ts`: a module's root.
    pub module_root: bool,
    pub read: bool,
}

/// The package directory a path is in: what comes before `/src/`, `/tests/` or `/benches/`,
/// else its directory.
fn package(path: &str) -> &str {
    for marker in ["/src/", "/tests/", "/benches/", "/examples/"] {
        if let Some(i) = path.find(marker) {
            return &path[..i];
        }
    }
    Path::new(path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("")
}

fn dir(path: &str) -> &str {
    Path::new(path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("")
}

/// The candidates of one task: `edited` and `read` are file indexes in `p`.
pub fn candidates(
    p: &Project,
    rel: &[String],
    task: usize,
    edited: &BTreeSet<usize>,
    read: &BTreeSet<usize>,
    hops: usize,
) -> Vec<Candidate> {
    let mut hop1 = BTreeSet::new();
    let mut within = BTreeSet::new();
    let mut dependents = BTreeSet::new();
    let mut links: HashMap<usize, usize> = HashMap::new();
    for &e in edited {
        let direct: BTreeSet<usize> = p.graph.files[e].dependencies.iter().copied().collect();
        let deps_of: BTreeSet<usize> = p.graph.dependents(e).into_iter().collect();
        for &c in direct.union(&deps_of) {
            *links.entry(c).or_default() += 1;
        }
        hop1.extend(direct);
        within.extend(p.graph.reach(e, hops));
        dependents.extend(deps_of);
    }
    let dirs: BTreeSet<&str> = edited.iter().map(|&e| dir(&rel[e])).collect();
    let packages: BTreeSet<&str> = edited.iter().map(|&e| package(&rel[e])).collect();
    within
        .union(&dependents)
        .filter(|c| !edited.contains(c))
        .map(|&c| {
            let path = &rel[c];
            let name = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            Candidate {
                task,
                path: path.clone(),
                hop: if hop1.contains(&c) {
                    1
                } else if within.contains(&c) {
                    2
                } else {
                    0
                },
                dependent: dependents.contains(&c),
                links: links.get(&c).copied().unwrap_or(0),
                same_dir: dirs.contains(dir(path)),
                same_package: packages.contains(package(path)),
                tokens: p.files[c].code_tokens,
                afferent: p.graph.files[c].afferent,
                is_test: p.files[c].is_test,
                module_root: matches!(
                    name,
                    "lib.rs" | "mod.rs" | "main.rs" | "__init__.py" | "index.ts" | "index.tsx"
                ),
                read: read.contains(&c),
            }
        })
        .collect()
}

/// The categorical features naive Bayes learns from, as (name, value) pairs.
fn features(c: &Candidate) -> [(&'static str, String); 8] {
    let tokens = match c.tokens {
        0..1000 => "<1k",
        1000..5000 => "1-5k",
        5000..20000 => "5-20k",
        _ => ">20k",
    };
    let afferent = match c.afferent {
        0 => "0",
        1..=3 => "1-3",
        4..=10 => "4-10",
        _ => ">10",
    };
    let relation = match (c.hop, c.dependent) {
        (1, true) => "dependency+dependent",
        (1, false) => "direct dependency",
        (2, true) => "2-hop+dependent",
        (2, false) => "2-hop dependency",
        _ => "dependent",
    };
    [
        ("relation", relation.into()),
        ("links", if c.links > 1 { ">1" } else { "<=1" }.into()),
        ("same_dir", c.same_dir.to_string()),
        ("same_package", c.same_package.to_string()),
        ("tokens", tokens.into()),
        ("afferent", afferent.into()),
        ("is_test", c.is_test.to_string()),
        ("module_root", c.module_root.to_string()),
    ]
}

/// Read and total counts per (feature, value).
type Counts = HashMap<(&'static str, String), (f64, f64)>;

fn counts<'a>(cands: impl Iterator<Item = &'a Candidate>) -> (Counts, f64, f64) {
    let mut out: Counts = HashMap::new();
    let (mut read, mut all) = (0.0, 0.0);
    for c in cands {
        all += 1.0;
        read += f64::from(u8::from(c.read));
        for f in features(c) {
            let e = out.entry(f).or_default();
            e.0 += f64::from(u8::from(c.read));
            e.1 += 1.0;
        }
    }
    (out, read, all)
}

/// A naive Bayes model of which candidates are read.
pub(crate) type Model = (Counts, f64, f64);

/// The model learned from `cands`.
pub(crate) fn model<'a>(cands: impl Iterator<Item = &'a Candidate>) -> Model {
    counts(cands)
}

/// The model's chance that `c` is read.
pub(crate) fn probability(c: &Candidate, model: &Model) -> f64 {
    1.0 / (1.0 + (-score(c, model)).exp())
}

/// Naive Bayes log-odds of being read, from `counts` (Laplace-smoothed).
fn score(c: &Candidate, model: &(Counts, f64, f64)) -> f64 {
    let (counts, read, all) = model;
    let unread = all - read;
    let mut s = ((read + 1.0) / (unread + 1.0)).ln();
    for f in features(c) {
        let (r, n) = counts.get(&f).copied().unwrap_or((0.0, 0.0));
        let p_read = (r + 1.0) / (read + 2.0);
        let p_unread = (n - r + 1.0) / (unread + 2.0);
        s += (p_read / p_unread).ln();
    }
    s
}

/// A fixed score for a candidate, from what wicket's agents read (read rates per feature):
/// files linked to several changed files, files that are both a dependency and a dependent,
/// files in the same package or directory and large files first; files only two edges away
/// last.
pub fn rule(c: &Candidate) -> f64 {
    let mut s = 0.0;
    if c.links > 1 {
        s += 1.5;
    }
    if c.hop == 1 && c.dependent {
        s += 1.5;
    }
    if c.same_package {
        s += 1.0;
    }
    if c.same_dir {
        s += 0.5;
    }
    if c.tokens >= 5000 {
        s += 1.0;
    }
    if c.hop == 2 && !c.dependent {
        s -= 1.5;
    }
    s
}

#[derive(Clone, Debug, Serialize)]
pub struct OrderResult {
    pub order: &'static str,
    pub precision_at_5: f64,
    pub precision_at_10: f64,
    pub recall_at_10: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Ranking {
    pub candidates: usize,
    pub read: usize,
    /// Read rate per feature value: (feature, value, read, total).
    pub rates: Vec<(&'static str, String, usize, usize)>,
    pub orders: Vec<OrderResult>,
}

pub fn analyse(cands: &[Candidate]) -> Ranking {
    let (all_counts, read, total) = counts(cands.iter());
    let mut rates: Vec<(&'static str, String, usize, usize)> = all_counts
        .iter()
        .map(|((f, v), (r, n))| (*f, v.clone(), *r as usize, *n as usize))
        .collect();
    rates.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));

    let mut by_task: HashMap<usize, Vec<&Candidate>> = HashMap::new();
    for c in cands {
        by_task.entry(c.task).or_default().push(c);
    }
    let tasks: Vec<usize> = {
        let mut t: Vec<usize> = by_task
            .iter()
            .filter(|(_, cs)| cs.iter().any(|c| c.read))
            .map(|(t, _)| *t)
            .collect();
        t.sort_unstable();
        t
    };
    type Order = Box<dyn Fn(usize, &Candidate) -> f64>;
    let held_out: HashMap<usize, (Counts, f64, f64)> = tasks
        .iter()
        .map(|&t| (t, counts(cands.iter().filter(|c| c.task != t))))
        .collect();
    let orders: Vec<(&'static str, Order)> = vec![
        (
            "fp show today (direct dependencies, dependents, then 2-hop)",
            Box::new(|_, c: &Candidate| match (c.hop, c.dependent) {
                (1, _) => 3.0,
                (_, true) => 2.0,
                _ => 1.0,
            }),
        ),
        (
            "same package first, then direct",
            Box::new(|_, c: &Candidate| {
                f64::from(u8::from(c.same_package)) * 2.0 + f64::from(u8::from(c.hop == 1))
            }),
        ),
        (
            "most links to changed files",
            Box::new(|_, c: &Candidate| c.links as f64),
        ),
        (
            "fixed rule (links, both ways, same package, size; 2-hop last)",
            Box::new(|_, c: &Candidate| rule(c)),
        ),
        (
            "learned (naive Bayes, scored on held-out tasks)",
            Box::new(move |t, c: &Candidate| score(c, &held_out[&t])),
        ),
    ];
    let results = orders
        .iter()
        .map(|(name, key)| {
            let (mut p5, mut p10, mut r10) = (0.0, 0.0, 0.0);
            for &t in &tasks {
                let mut cs = by_task[&t].clone();
                // Ties broken by path, so no order wins by luck of input order.
                cs.sort_by(|a, b| {
                    key(t, b)
                        .total_cmp(&key(t, a))
                        .then_with(|| a.path.cmp(&b.path))
                });
                let reads = cs.iter().filter(|c| c.read).count() as f64;
                let top = |k: usize| cs.iter().take(k).filter(|c| c.read).count() as f64;
                p5 += top(5) / 5.0_f64.min(cs.len() as f64);
                p10 += top(10) / 10.0_f64.min(cs.len() as f64);
                r10 += top(10) / reads;
            }
            let n = tasks.len().max(1) as f64;
            OrderResult {
                order: name,
                precision_at_5: p5 / n,
                precision_at_10: p10 / n,
                recall_at_10: r10 / n,
            }
        })
        .collect();
    Ranking {
        candidates: total as usize,
        read: read as usize,
        rates,
        orders: results,
    }
}

pub fn text(r: &Ranking, out: &mut String) {
    let _ = writeln!(
        out,
        "  reading list ranking: {} candidates (listed, not changed), {} read ({:.0}%)",
        r.candidates,
        r.read,
        100.0 * r.read as f64 / r.candidates.max(1) as f64
    );
    let mut feature = "";
    for (f, v, read, n) in &r.rates {
        if *f != feature {
            let _ = write!(out, "\n    {f:<13}");
            feature = f;
        }
        let _ = write!(
            out,
            " {v} {:.0}% of {n};",
            100.0 * *read as f64 / (*n).max(1) as f64
        );
    }
    let _ = writeln!(
        out,
        "\n    order                                                      p@5   p@10  r@10"
    );
    for o in &r.orders {
        let _ = writeln!(
            out,
            "    {:<58} {:>4.0}% {:>4.0}% {:>4.0}%",
            o.order,
            o.precision_at_5 * 100.0,
            o.precision_at_10 * 100.0,
            o.recall_at_10 * 100.0
        );
    }
}
