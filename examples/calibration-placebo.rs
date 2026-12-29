//! Research-only placebo runner; see scripts/calibration-placebo/plan.md.
use std::collections::BTreeMap;
use std::io::{self, Read};

use footprint::calibrate::{self, Calibration, Local};
use footprint::overview::Purpose;
use footprint::priors;
use serde::Deserialize;
use serde_json::{Value, json};

const REPLICATES: usize = 2_000;
const SEED: u64 = 20_261_229;
const KINDS: [&str; 6] = [
    "swallowed_errors",
    "complex_function",
    "config_gates",
    "paired_state",
    "external_io",
    "wide_change",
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

// SplitMix64, with rejection to avoid modulo bias in Fisher–Yates indices.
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
            let value = self.next();
            if value >= threshold {
                return (value % n) as usize;
            }
        }
    }
}
fn shuffle(y: &mut [f64], groups: &[Vec<usize>], rng: &mut Rng) {
    for group in groups {
        for i in (1..group.len()).rev() {
            y.swap(group[i], group[rng.below((i + 1) as u64)]);
        }
    }
}
fn wilson(k: usize, n: usize) -> [f64; 2] {
    let p = k as f64 / n as f64;
    let z = 1.959_963_984_540_054_f64;
    let den = 1.0 + z * z / n as f64;
    let center = (p + z * z / (2.0 * n as f64)) / den;
    let half = z * ((p * (1.0 - p) / n as f64 + z * z / (4.0 * (n as f64).powi(2))).sqrt()) / den;
    [(center - half).max(0.0), (center + half).min(1.0)]
}
fn rate(k: usize) -> Value {
    json!({"count":k,"replicates":REPLICATES,"rate":k as f64 / REPLICATES as f64,"wilson95":wilson(k, REPLICATES)})
}

struct Metric {
    kind: &'static str,
    x: Vec<f64>,
    held: Vec<Vec<f64>>,
    estimable: bool,
}
fn metrics(rows: &[Row]) -> Vec<Metric> {
    let vals = |key: &str| rows.iter().map(|r| r.values[key]).collect::<Vec<_>>();
    KINDS
        .iter()
        .map(|&kind| {
            let x = match kind {
                "swallowed_errors" => vals("swallowed"),
                "complex_function" => vals("fn_cyclomatic_max"),
                "config_gates" => vals("config_gates"),
                "paired_state" => vals("paired_operations"),
                "external_io" => rows
                    .iter()
                    .map(|r| {
                        ["io_database", "io_process", "io_network", "io_files"]
                            .iter()
                            .map(|k| r.values[*k])
                            .sum()
                    })
                    .collect(),
                "wide_change" => vals("code_files_changed"),
                _ => unreachable!(),
            };
            let controls: &[&str] = if kind == "wide_change" {
                &["modules_spanned", "patch_lines"]
            } else {
                &["code_files_changed", "modules_spanned", "patch_lines"]
            };
            let estimable = x.iter().any(|v| *v != x[0]);
            Metric {
                kind,
                x,
                held: controls.iter().map(|s| vals(s)).collect(),
                estimable,
            }
        })
        .collect()
}
fn local(m: &Metric, y: &[f64]) -> Local {
    let (_, threshold) = calibrate::band_threshold(&m.x, y, &m.held);
    let prior = &priors::all()[&(m.kind.to_owned(), "later_fixed".to_owned())];
    Local {
        kind: m.kind.to_owned(),
        metric: prior.metric.clone(),
        estimate: calibrate::partial(&m.x, y, &m.held),
        se: 1.0 / (y.len() as f64).sqrt(),
        bands: Vec::new(),
        threshold: Some(threshold),
    }
}
fn run(data: &Dataset) -> Value {
    let n = data.rows.len();
    let mut out = json!({"total":data.total,"retained":n,"exclusions":data.exclusions,"missing":data.missing});
    if n < calibrate::MIN_CHANGES {
        out["unavailable"] = json!("fewer than 30 retained rows");
        return out;
    }
    let mut groups: BTreeMap<(&str, usize), Vec<usize>> = BTreeMap::new();
    let observed: Vec<f64> = data
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            groups.entry((&r.quarter, r.quartile)).or_default().push(i);
            f64::from(u8::from(r.fixed_later))
        })
        .collect();
    let groups: Vec<Vec<usize>> = groups.into_values().collect();
    let singleton = groups.iter().filter(|g| g.len() == 1).count();
    let fixed_rows: usize = groups
        .iter()
        .filter(|g| g.iter().all(|&i| observed[i] == observed[g[0]]))
        .map(Vec::len)
        .sum();
    out["strata"] = json!({"count":groups.len(),"singleton_rows":singleton,"homogeneous_outcome_rows":fixed_rows});
    let metrics = metrics(&data.rows);
    let mut counts = [[0usize; 3]; 6];
    let mut any = 0;
    let mut observed_results = Vec::new();
    for m in &metrics {
        if !m.estimable {
            observed_results.push(Value::Null);
            continue;
        }
        let local = local(m, &observed);
        let band = local.threshold.as_ref().is_some_and(|t| t.source == "band");
        let cal = Calibration {
            changes: n,
            later_fixed: observed.iter().filter(|v| **v > 0.0).count(),
            findings: vec![local],
            ..Calibration::default()
        };
        observed_results.push(json!({"local":priors::here_confident(m.kind, Some(&cal)),"combined":priors::decides_in(m.kind, &[Purpose::Rework], Some(&cal)),"band":band}));
    }
    let mut rng = Rng(SEED);
    for _ in 0..REPLICATES {
        let mut y = observed.clone();
        shuffle(&mut y, &groups, &mut rng);
        let mut one = false;
        for (i, m) in metrics.iter().enumerate() {
            if !m.estimable {
                continue;
            }
            let local = local(m, &y);
            counts[i][2] +=
                usize::from(local.threshold.as_ref().is_some_and(|t| t.source == "band"));
            let cal = Calibration {
                changes: n,
                later_fixed: observed.iter().filter(|v| **v > 0.0).count(),
                findings: vec![local],
                ..Calibration::default()
            };
            let here = priors::here_confident(m.kind, Some(&cal));
            counts[i][0] += usize::from(here);
            counts[i][1] += usize::from(priors::decides_in(m.kind, &[Purpose::Rework], Some(&cal)));
            one |= here;
        }
        any += usize::from(one);
    }
    let mut results = serde_json::Map::new();
    for (i, m) in metrics.iter().enumerate() {
        results.insert(m.kind.to_owned(), if m.estimable { json!({"observed":observed_results[i], "research_only":priors::decides_in(m.kind, &[Purpose::Rework], None),"local":rate(counts[i][0]),"combined":rate(counts[i][1]),"band":rate(counts[i][2])}) } else { json!({"unavailable":"constant metric"}) });
    }
    out["findings"] = json!(results);
    out["any_local"] = if metrics.iter().any(|m| m.estimable) {
        rate(any)
    } else {
        Value::Null
    };
    out
}
fn main() -> anyhow::Result<()> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let data: BTreeMap<String, Dataset> = serde_json::from_str(&input)?;
    let mut results = BTreeMap::new();
    for (name, dataset) in data {
        eprintln!("running {name}");
        results.insert(name, run(&dataset));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(
            &json!({"generator":"SplitMix64, rejection Fisher–Yates", "seed":SEED,"replicates":REPLICATES,"projects":results})
        )?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shuffle_preserves_each_stratum_and_repeats() {
        let a = vec![0.0, 1.0, 0.0, 1.0, 1.0];
        let groups = vec![vec![0, 1, 2], vec![3, 4]];
        let mut x = a.clone();
        let mut y = a.clone();
        shuffle(&mut x, &groups, &mut Rng(20261229));
        shuffle(&mut y, &groups, &mut Rng(20261229));
        assert_eq!(x, y);
        assert_eq!(x[..3].iter().sum::<f64>(), 1.0);
        assert_eq!(x[3..].iter().sum::<f64>(), 2.0);
    }
    #[test]
    fn intervals_bracket_rate() {
        let [low, high] = wilson(200, 2000);
        assert!(low < 0.1 && high > 0.1);
    }
}
