//! Research-only follow-up to examples/calibration-placebo.rs; see the preregistered plan.
use footprint::calibrate;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{self, Read};

const OUTER: usize = 2000;
const REFERENCE: usize = 9999;
const KINDS: [&str; 7] = [
    "swallowed_errors",
    "complex_function",
    "config_gates",
    "paired_state",
    "external_io",
    "wide_change",
    "wide_change_local",
];
#[derive(Deserialize)]
struct Row {
    fixed_later: bool,
    quarter: String,
    quartile: usize,
    values: BTreeMap<String, f64>,
}
#[derive(Deserialize)]
struct Dataset {
    total: usize,
    exclusions: Value,
    missing: Value,
    rows: Vec<Row>,
}

// SplitMix64 and rejection Fisher–Yates, as in calibration-placebo.rs.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> usize {
        let threshold = n.wrapping_neg() % n;
        loop {
            let v = self.next();
            if v >= threshold {
                return (v % n) as usize;
            }
        }
    }
}
fn shuffle(y: &mut [f64], groups: &[Vec<usize>], rng: &mut Rng) {
    for g in groups {
        for i in (1..g.len()).rev() {
            y.swap(g[i], g[rng.below((i + 1) as u64)]);
        }
    }
}
// Unique ordinal ranks break ties in fixed row order; callers supply a fixed permutation.
fn priorities(n: usize, seed: u64) -> Vec<usize> {
    let mut p: Vec<usize> = (0..n).collect();
    let mut rng = Rng(seed);
    for i in (1..n).rev() {
        let j = rng.below((i + 1) as u64);
        p.swap(i, j);
    }
    p
}
fn ordinal(values: &[f64], priority: &[usize]) -> Vec<f64> {
    let mut indices: Vec<usize> = (0..values.len()).collect();
    indices.sort_by(|&a, &b| {
        values[a]
            .total_cmp(&values[b])
            .then(priority[a].cmp(&priority[b]))
    });
    let mut out = vec![0.; values.len()];
    for (i, &j) in indices.iter().enumerate() {
        out[j] = i as f64;
    }
    out
}
fn plant(y: &mut [f64], x: &[f64], groups: &[Vec<usize>], priority: &[usize]) -> (usize, usize) {
    let mut swaps = 0;
    let mut tied = 0;
    for group in groups {
        let mut yes: Vec<_> = group.iter().copied().filter(|&i| y[i] == 1.).collect();
        let mut no: Vec<_> = group.iter().copied().filter(|&i| y[i] == 0.).collect();
        let cmp = |a: &usize, b: &usize| {
            x[*a]
                .total_cmp(&x[*b])
                .then(priority[*a].cmp(&priority[*b]))
        };
        yes.sort_by(cmp);
        no.sort_by(cmp);
        let smaller = yes.len().min(no.len());
        let count = if smaller == 0 {
            0
        } else {
            (smaller / 5).max(1)
        };
        for (&a, &b) in yes.iter().take(count).zip(no.iter().rev().take(count)) {
            if x[a] < x[b] {
                y[a] = 0.;
                y[b] = 1.;
                swaps += 1;
            } else if x[a] == x[b] {
                tied += 1;
            }
        }
    }
    (swaps, tied)
}
fn interval(k: usize, n: usize) -> Value {
    if n == 0 {
        return Value::Null;
    }
    let p = k as f64 / n as f64;
    let z = 1.959_963_984_540_054_f64;
    let den = 1. + z * z / n as f64;
    let center = (p + z * z / (2. * n as f64)) / den;
    let half = z * ((p * (1. - p) / n as f64 + z * z / (4. * (n as f64).powi(2))).sqrt()) / den;
    json!({"count":k,"n":n,"rate":p,"wilson95":[(center-half).max(0.),(center+half).min(1.)]})
}
fn metric(rows: &[Row], name: &str) -> Vec<f64> {
    rows.iter()
        .map(|r| match name {
            "swallowed_errors" => r.values["swallowed"],
            "complex_function" => r.values["fn_cyclomatic_max"],
            "config_gates" => r.values["config_gates"],
            "paired_state" => r.values["paired_operations"],
            "external_io" => ["io_database", "io_process", "io_network", "io_files"]
                .iter()
                .map(|k| r.values[*k])
                .sum(),
            "wide_change" | "wide_change_local" => r.values["code_files_changed"],
            _ => unreachable!(),
        })
        .collect()
}
fn controls(rows: &[Row], name: &str) -> Vec<Vec<f64>> {
    let keys: &[&str] = if name == "wide_change" || name == "wide_change_local" {
        &["modules_spanned", "patch_lines"]
    } else {
        &["code_files_changed", "modules_spanned", "patch_lines"]
    };
    keys.iter()
        .map(|k| rows.iter().map(|r| r.values[*k]).collect())
        .collect()
}
// Check rank-control design before calling partial: it otherwise silently drops singular columns.
fn full_rank(held: &[Vec<f64>]) -> bool {
    let n = held.first().map_or(0, Vec::len);
    if n == 0 {
        return false;
    }
    let mut cols = vec![vec![1.; n]];
    for v in held {
        let mut idx: Vec<_> = (0..n).collect();
        idx.sort_by(|&a, &b| v[a].total_cmp(&v[b]));
        let mut ranks = vec![0.; n];
        let mut i = 0;
        while i < n {
            let mut j = i + 1;
            while j < n && v[idx[j]] == v[idx[i]] {
                j += 1;
            }
            let r = (i + j - 1) as f64 / 2.;
            for &k in &idx[i..j] {
                ranks[k] = r / n as f64;
            }
            i = j;
        }
        cols.push(ranks);
    }
    let k = cols.len();
    let mut a = vec![vec![0.; k]; k];
    for i in 0..k {
        for j in 0..k {
            a[i][j] = cols[i].iter().zip(&cols[j]).map(|(x, y)| x * y).sum();
        }
    }
    for c in 0..k {
        let p = (c..k)
            .max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))
            .unwrap();
        a.swap(c, p);
        if a[c][c].abs() < 1e-10 {
            return false;
        }
        let pivot = a[c].clone();
        for row in a.iter_mut().skip(c + 1) {
            let f = row[c] / pivot[c];
            for (value, p) in row.iter_mut().zip(&pivot).skip(c) {
                *value -= f * p;
            }
        }
    }
    true
}
fn wide_stat(x: &[f64], y: &[f64], held: &[Vec<f64>]) -> Option<f64> {
    let (bands, _) = calibrate::band_threshold(x, y, held);
    bands
        .iter()
        .filter(|b| b.enough)
        .map(|b| b.estimate / b.se)
        .max_by(f64::total_cmp)
}
fn statistic(x: &[f64], y: &[f64], held: &[Vec<f64>], wide: bool) -> Option<f64> {
    if wide {
        wide_stat(x, y, held)
    } else {
        Some(calibrate::partial(x, y, held) * (y.len() as f64).sqrt())
    }
}
fn above_reference(stat: f64, sorted: &[f64], alpha: f64) -> bool {
    let below = sorted.partition_point(|v| *v < stat);
    (1 + sorted.len() - below) as f64 / (1 + sorted.len()) as f64 <= alpha
}
fn run(name: &str, data: &Dataset) -> Value {
    let rows = &data.rows;
    let n = rows.len();
    if n < 30 {
        return json!({"unavailable":"fewer than 30 rows"});
    }
    let mut by_group: BTreeMap<(&str, usize), Vec<usize>> = BTreeMap::new();
    let mut quarters: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let y: Vec<f64> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            by_group
                .entry((&r.quarter, r.quartile))
                .or_default()
                .push(i);
            quarters.entry(&r.quarter).or_default().push(i);
            u8::from(r.fixed_later) as f64
        })
        .collect();
    let stratum_counts: Vec<Value> = by_group.iter().map(|((quarter, quartile), group)| json!({"quarter":quarter,"quartile":quartile,"rows":group.len(),"fixed":group.iter().filter(|&&i| y[i] == 1.).count()})).collect();
    let groups: Vec<_> = by_group.into_values().collect();
    let fixes = y.iter().filter(|v| **v == 1.).count();
    let ordering = priorities(n, 2026123001);
    let outcome_priorities = priorities(n, 2026123004);
    let planted_priorities = priorities(n, 2026123005);
    let mut period = Vec::new();
    let mut period_labels: Vec<String> = quarters
        .keys()
        .skip(1)
        .map(|q| format!("quarter:{q}"))
        .collect();
    period_labels.push("within-quarter patch-size rank".into());
    for group in quarters.values().skip(1) {
        let mut col = vec![0.; n];
        for &i in group {
            col[i] = 1.;
        }
        period.push(col);
    }
    let mut within = vec![0.; n];
    for group in quarters.values() {
        let values: Vec<f64> = group
            .iter()
            .map(|&i| rows[i].values["patch_lines"])
            .collect();
        let pr: Vec<usize> = group.iter().map(|&i| ordering[i]).collect();
        let rank = ordinal(&values, &pr);
        for (j, &i) in group.iter().enumerate() {
            within[i] = rank[j] / group.len() as f64;
        }
    }
    period.push(within);
    let mut output = serde_json::Map::new();
    for kind in KINDS {
        let x = metric(rows, kind);
        let held = controls(rows, kind);
        let wide = kind == "wide_change";
        if x.iter().all(|v| *v == x[0]) {
            output.insert(kind.into(), json!({"unavailable":"constant metric"}));
            continue;
        }
        let baseline_design_full_rank = {
            let mut design = held.clone();
            design.push(x.clone());
            full_rank(&design)
        };
        let mut extra = held.clone();
        extra.extend(period.clone());
        let mut period_design = extra.clone();
        period_design.push(x.clone());
        let period_estimable = full_rank(&period_design);
        let ord_x = ordinal(&x, &ordering);
        let ord_held: Vec<_> = held
            .iter()
            .enumerate()
            .map(|(i, h)| ordinal(h, &priorities(n, 2026123010 + i as u64)))
            .collect();
        let mut references = Vec::with_capacity(REFERENCE);
        let mut reference_rng = Rng(2026123002);
        for _ in 0..REFERENCE {
            let mut shuffled = y.clone();
            shuffle(&mut shuffled, &groups, &mut reference_rng);
            if let Some(s) = statistic(&x, &shuffled, &held, wide) {
                references.push(s);
            }
        }
        references.sort_by(f64::total_cmp);
        if references.len() != REFERENCE {
            output.insert(kind.into(), json!({"unavailable":"no eligible band"}));
            continue;
        }
        let mut counts = [[0usize; 2]; 5];
        let mut means = [0.; 2];
        let mut squares = [0.; 2];
        let mut swaps_total = 0usize;
        let mut tied_candidates = 0usize;
        let mut planted_eligible = 0usize;
        let (diagnostic_bands, _) = calibrate::band_threshold(&x, &y, &held);
        let mut band_rate_sum = vec![0.; diagnostic_bands.len()];
        let mut band_rate_sq = vec![0.; diagnostic_bands.len()];
        let mut outer_rng = Rng(2026123003);
        for _ in 0..OUTER {
            let mut null = y.clone();
            shuffle(&mut null, &groups, &mut outer_rng);
            for (i, band) in diagnostic_bands.iter().enumerate() {
                if band.changes > 0 {
                    let rate = x
                        .iter()
                        .zip(&null)
                        .filter(|(value, outcome)| **value >= band.cutoff && **outcome == 1.)
                        .count() as f64
                        / band.changes as f64;
                    band_rate_sum[i] += rate;
                    band_rate_sq[i] += rate * rate;
                }
            }
            let mut planted = null.clone();
            let (swaps, tied) = plant(&mut planted, &x, &groups, &planted_priorities);
            swaps_total += swaps;
            tied_candidates += tied;
            planted_eligible += usize::from(swaps > 0);
            for (j, outcome) in [&null, &planted].iter().enumerate() {
                if j == 1 && swaps == 0 {
                    continue;
                }
                let s = statistic(&x, outcome, &held, wide).unwrap();
                let (bands, baseline) = if wide {
                    let (bands, threshold) = calibrate::band_threshold(&x, outcome, &held);
                    (bands, threshold.source == "band")
                } else {
                    (Vec::new(), s > 1.28)
                };
                let permutation = above_reference(s, &references, if wide { 0.05 } else { 0.10 });
                let min_fixed = if fixes >= 30 { Some(baseline) } else { None };
                let ord_y = ordinal(outcome, &outcome_priorities);
                let tie = if wide {
                    bands.iter().filter(|b| b.enough).any(|b| {
                        let indicator: Vec<f64> =
                            x.iter().map(|v| u8::from(*v >= b.cutoff) as f64).collect();
                        calibrate::partial(&ordinal(&indicator, &ordering), &ord_y, &ord_held)
                            * (n as f64).sqrt()
                            > 2.24
                    })
                } else {
                    calibrate::partial(&ord_x, &ord_y, &ord_held) * (n as f64).sqrt() > 1.28
                };
                let period_stat = if period_estimable {
                    statistic(&x, outcome, &extra, wide)
                } else {
                    None
                };
                let period_decision = period_stat.map(|v| {
                    if wide {
                        calibrate::band_threshold(&x, outcome, &extra).1.source == "band"
                    } else {
                        v > 1.28
                    }
                });
                counts[0][j] += usize::from(baseline);
                counts[1][j] += usize::from(permutation);
                if let Some(v) = min_fixed {
                    counts[2][j] += usize::from(v);
                }
                counts[3][j] += usize::from(tie);
                if let Some(v) = period_decision {
                    counts[4][j] += usize::from(v);
                }
                if j == 0 {
                    means[0] += s;
                    squares[0] += s * s;
                    if let Some(v) = period_stat {
                        means[1] += v;
                        squares[1] += v * v;
                    }
                }
            }
        }
        let mut variants = serde_json::Map::new();
        for (i, label) in [
            "baseline",
            "permutation",
            "min_30_fixed",
            "ordinal_ties",
            "period_size",
        ]
        .iter()
        .enumerate()
        {
            if i == 2 && fixes < 30 {
                variants.insert((*label).into(),json!({"unavailable":"fewer than 30 fixed changes","unavailable_replicates":OUTER}));
            } else if i == 4 && !period_estimable {
                variants.insert((*label).into(),json!({"unavailable":"singular ranked control design","unavailable_replicates":OUTER}));
            } else {
                variants.insert((*label).into(),json!({"shuffled":interval(counts[i][0],OUTER),"planted":interval(counts[i][1],planted_eligible),"unavailable_replicates":0,"planted_unavailable_replicates":OUTER-planted_eligible}));
            }
        }
        let m: Vec<f64> = means.iter().map(|x| x / OUTER as f64).collect();
        let sd: Vec<f64> = squares
            .iter()
            .enumerate()
            .map(|(i, x)| (x / OUTER as f64 - m[i] * m[i]).max(0.).sqrt())
            .collect();
        let associations: Vec<Value> = period.iter().map(|v| json!({"finding":calibrate::partial(&x,v,&held), "outcome":calibrate::partial(&y,v,&held)})).collect();
        let band_counts: Vec<Value> = diagnostic_bands.iter().enumerate().map(|(i,b)| {
            let fixed = x.iter().zip(&y).filter(|(value, outcome)| **value >= b.cutoff && **outcome == 1.).count();
            let mean = band_rate_sum[i] / OUTER as f64;
            let sd = (band_rate_sq[i] / OUTER as f64 - mean * mean).max(0.).sqrt();
            json!({"from":b.from,"cutoff":b.cutoff,"changes":b.changes,"fixed":fixed,"observed_rate":if b.changes > 0 {Some(fixed as f64/b.changes as f64)} else {None},"ties_at_cutoff":x.iter().filter(|v| **v==b.cutoff).count(),"shuffled_rate_mean":if b.changes > 0 {Some(mean)} else {None},"shuffled_rate_sd":if b.changes > 0 {Some(sd)} else {None},"enough":b.enough})
        }).collect();
        output.insert(kind.into(),json!({"variants":variants,"null_mean": [json!(m[0]), if period_estimable { json!(m[1]) } else { Value::Null }],"null_sd":[json!(sd[0]), if period_estimable { json!(sd[1]) } else { Value::Null }],"period_estimable":period_estimable,"baseline_design_full_rank":baseline_design_full_rank,"period_size_associations":associations,"bands":band_counts,"mean_swaps":swaps_total as f64/OUTER as f64,"mean_tied_candidates":tied_candidates as f64/OUTER as f64,"distinct_metric_values":x.iter().map(|v| v.to_bits()).collect::<std::collections::BTreeSet<_>>().len(),"fixes":fixes}));
        eprintln!("{name} {kind} done");
    }
    json!({"total":data.total,"exclusions":data.exclusions,"missing":data.missing,"rows":n,"fixed":fixes,"strata":stratum_counts,"period_size_association_labels":period_labels,"findings":output})
}
fn main() -> anyhow::Result<()> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let data: BTreeMap<String, Dataset> = serde_json::from_str(&input)?;
    let mut result = BTreeMap::new();
    for (name, ds) in data {
        if !ds.rows.is_empty() {
            result.insert(name.clone(), run(&name, &ds));
        }
    }
    let output = serde_json::to_string_pretty(
        &json!({"outer":OUTER,"reference":REFERENCE,"seeds":[2026123001u64,2026123002u64,2026123003u64,2026123004u64,2026123005u64,2026123010u64],"projects":result}),
    )?;
    if let Some(path) = std::env::var_os("CALIBRATION_FOLLOWUP_OUTPUT") {
        std::fs::write(path, output)?;
    } else {
        println!("{output}");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn planted_swaps_preserve_counts_and_order() {
        let mut y = vec![1., 1., 1., 1., 1., 0., 0., 0., 0., 0.];
        let x: Vec<_> = (0..10).map(|i| i as f64).collect();
        let g = vec![(0..10).collect()];
        let p: Vec<_> = (0..10).collect();
        assert_eq!(plant(&mut y, &x, &g, &p), (1, 0));
        assert_eq!(y.iter().sum::<f64>(), 5.);
        assert_eq!(y[0], 0.);
        assert_eq!(y[9], 1.);
    }
    #[test]
    fn sparse_mixed_stratum_can_be_planted() {
        let mut y = vec![1., 0., 0.];
        let x = vec![0., 1., 2.];
        let groups = vec![vec![0, 1, 2]];
        assert_eq!(plant(&mut y, &x, &groups, &[0, 1, 2]), (1, 0));
        assert_eq!(y, vec![0., 0., 1.]);
    }
    #[test]
    fn ties_and_permutation_are_conservative() {
        let p = vec![2, 0, 1];
        assert_eq!(ordinal(&[1., 1., 2.], &p), vec![1., 0., 2.]);
        assert!(!above_reference(2., &[1., 2., 2.], 0.5));
    }
    #[test]
    fn singular_controls_are_not_estimable() {
        assert!(!full_rank(&[vec![1., 1., 1.]]));
        assert!(!full_rank(&[vec![1., 2., 3.], vec![2., 4., 6.]]));
        assert!(full_rank(&[vec![1., 2., 3.]]));
    }
    #[test]
    fn planted_tie_swaps_are_reported() {
        let mut y = vec![1., 1., 1., 1., 1., 0., 0., 0., 0., 0.];
        let x = vec![1.; 10];
        let g = vec![(0..10).collect()];
        let p: Vec<_> = (0..10).collect();
        assert_eq!(plant(&mut y, &x, &g, &p), (0, 1));
        assert_eq!(y.iter().sum::<f64>(), 5.);
    }
}
