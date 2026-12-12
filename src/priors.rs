//! What fp's research found each finding to predict (priors.toml), pooled into one strength
//! per finding and outcome. A repository's own history tunes these (fp calibrate); until then
//! they decide which findings make fp plan's and fp review's verdicts.
//!
//! Each source's estimate is a partial correlation over `n` changes, with standard error
//! about 1/sqrt(n). Sources are pooled by random effects (DerSimonian and Laird): when they
//! disagree more than their samples explain, the spread between them is added to each one's
//! uncertainty, so a finding that held in one project and not in others ends up uncertain.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

const PRIORS: &str = include_str!("../priors.toml");

/// How far below the pooled strength the verdict looks: a finding decides when its strength
/// is above zero at this many standard errors (1.28: 90% one-sided).
const CONFIDENT: f64 = 1.28;

/// The outcomes priors.toml may record, as docs/decision-model.md names them.
pub const OUTCOMES: &[&str] = &[
    "tokens",
    "turns",
    "failed",
    "later_fixed",
    "sent_back",
    "changes_requested",
    "review_findings",
    "ci_failed",
];

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Evidence {
    pub source: String,
    pub estimate: f64,
    pub n: u32,
}

#[derive(Debug, Deserialize)]
struct Entry {
    kind: String,
    metric: String,
    outcome: String,
    evidence: Vec<Evidence>,
}

#[derive(Debug, Deserialize)]
struct File {
    finding: Vec<Entry>,
}

/// One finding's pooled strength for one outcome.
#[derive(Clone, Debug, Serialize)]
pub struct Strength {
    pub kind: String,
    pub metric: String,
    pub outcome: String,
    pub mean: f64,
    /// The pooled estimate's standard error, the spread between sources included.
    pub sd: f64,
    pub evidence: Vec<Evidence>,
}

impl Strength {
    /// Whether it is above zero with confidence: what lets a finding decide a verdict.
    pub fn confident(&self) -> bool {
        self.mean - CONFIDENT * self.sd > 0.0
    }
}

/// Pool estimates `(estimate, n)` by random effects: (mean, standard error).
pub fn pool(evidence: &[(f64, u32)]) -> (f64, f64) {
    let w: Vec<f64> = evidence.iter().map(|&(_, n)| f64::from(n.max(1))).collect();
    let y: Vec<f64> = evidence.iter().map(|&(e, _)| e).collect();
    let sum_w: f64 = w.iter().sum();
    let fixed = w.iter().zip(&y).map(|(w, y)| w * y).sum::<f64>() / sum_w;
    let q: f64 = w.iter().zip(&y).map(|(w, y)| w * (y - fixed).powi(2)).sum();
    let c = sum_w - w.iter().map(|w| w * w).sum::<f64>() / sum_w;
    let df = (evidence.len() as f64 - 1.0).max(0.0);
    let tau2 = if c > 0.0 {
        ((q - df) / c).max(0.0)
    } else {
        0.0
    };
    let ws: Vec<f64> = w.iter().map(|w| 1.0 / (1.0 / w + tau2)).collect();
    let sum_ws: f64 = ws.iter().sum();
    let mean = ws.iter().zip(&y).map(|(w, y)| w * y).sum::<f64>() / sum_ws;
    (mean, (1.0 / sum_ws).sqrt())
}

/// Pool a finding's evidence, leaving out entries with n = 0: those mark a README finding
/// whose note reports no number, not a study with a measured estimate.
fn pooled(evidence: &[Evidence]) -> (f64, f64) {
    let pairs: Vec<(f64, u32)> = evidence
        .iter()
        .filter(|e| e.n > 0)
        .map(|e| (e.estimate, e.n))
        .collect();
    if pairs.is_empty() {
        (0.0, 1.0)
    } else {
        pool(&pairs)
    }
}

/// Every finding's pooled strength, by (kind, outcome).
pub fn all() -> &'static BTreeMap<(String, String), Strength> {
    static ALL: OnceLock<BTreeMap<(String, String), Strength>> = OnceLock::new();
    ALL.get_or_init(|| {
        let file: File = toml::from_str(PRIORS).expect("priors.toml parses (a test checks)");
        file.finding
            .into_iter()
            .map(|e| {
                let (mean, sd) = pooled(&e.evidence);
                (
                    (e.kind.clone(), e.outcome.clone()),
                    Strength {
                        kind: e.kind,
                        metric: e.metric,
                        outcome: e.outcome,
                        mean,
                        sd,
                        evidence: e.evidence,
                    },
                )
            })
            .collect()
    })
}

/// A finding's strength for later fixes, if the research measured it.
pub fn later_fixed(kind: &str) -> Option<&'static Strength> {
    all().get(&(kind.to_owned(), "later_fixed".to_owned()))
}

/// Whether a finding decides fp plan's and fp review's verdicts: its strength for later fixes
/// is confidently above zero.
pub fn decides(kind: &str) -> bool {
    later_fixed(kind).is_some_and(Strength::confident)
}

/// One finding's pooled strength for a purpose: every study of every outcome that measures it
/// (`overview::model::outcomes`), pooled as one by random effects, so a purpose with several
/// outcomes is judged by its evidence as a whole.
#[derive(Clone, Debug)]
pub struct PurposeStrength {
    pub mean: f64,
    /// The pooled estimate's standard error, the spread between studies included.
    pub sd: f64,
    /// The studies pooled: one entry per source and outcome.
    pub sources: Vec<Evidence>,
}

impl PurposeStrength {
    /// Whether it is above zero with confidence (90% one-sided).
    pub fn confident(&self) -> bool {
        self.mean - CONFIDENT * self.sd > 0.0
    }
}

/// A finding's pooled strength for a purpose over `outcomes`, if a study measured one of them.
pub fn purpose_strength(kind: &str, outcomes: &[&str]) -> Option<PurposeStrength> {
    let mut sources = Vec::new();
    for outcome in outcomes {
        if let Some(strength) = all().get(&(kind.to_owned(), (*outcome).to_owned())) {
            sources.extend(strength.evidence.iter().filter(|e| e.n > 0).cloned());
        }
    }
    if sources.is_empty() {
        return None;
    }
    let pairs: Vec<(f64, u32)> = sources.iter().map(|e| (e.estimate, e.n)).collect();
    let (mean, sd) = pool(&pairs);
    Some(PurposeStrength { mean, sd, sources })
}

/// A finding's strength in one repository: the research, its own history, and the two
/// combined by precision (each weighted by one over its variance), so a repository with little
/// history follows the research and one with much follows itself.
#[derive(Clone, Debug, Serialize)]
pub struct Combined {
    pub research: Strength,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub here: Option<crate::calibrate::Local>,
    pub mean: f64,
    pub sd: f64,
}

impl Combined {
    pub fn confident(&self) -> bool {
        self.mean - CONFIDENT * self.sd > 0.0
    }
}

/// A finding's strength for later fixes in a repository with calibration `cal`, if the
/// research measured it.
pub fn combined(kind: &str, cal: Option<&crate::calibrate::Calibration>) -> Option<Combined> {
    let research = later_fixed(kind)?.clone();
    let here = cal.and_then(|c| c.get(kind)).cloned();
    let (mean, sd) = match &here {
        Some(l) if l.se > 0.0 && research.sd > 0.0 => {
            let (wp, wl) = (1.0 / research.sd.powi(2), 1.0 / l.se.powi(2));
            (
                (research.mean * wp + l.estimate * wl) / (wp + wl),
                (1.0 / (wp + wl)).sqrt(),
            )
        }
        _ => (research.mean, research.sd),
    };
    Some(Combined {
        research,
        here,
        mean,
        sd,
    })
}

/// Whether a finding decides verdicts in a repository with calibration `cal`.
pub fn decides_in(kind: &str, cal: Option<&crate::calibrate::Calibration>) -> bool {
    combined(kind, cal).is_some_and(|c| c.confident())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priors_parse_and_every_kind_is_a_finding() {
        assert!(!all().is_empty());
        for (kind, _) in all().keys() {
            assert!(crate::overview::KINDS.contains(&kind.as_str()), "{kind}");
        }
    }

    /// The findings table in README.md, each row's backticked kinds (a row may name two) and
    /// the support it gives them.
    fn readme_findings() -> Vec<(&'static str, &'static str)> {
        let readme = include_str!("../README.md");
        let mut kinds = Vec::new();
        let mut in_table = false;
        for line in readme.lines() {
            if line.starts_with("| Finding | Purpose | Support | Why |") {
                in_table = true;
                continue;
            }
            if !in_table {
                continue;
            }
            if line.starts_with("|---") {
                continue;
            }
            if !line.starts_with("| `") {
                break;
            }
            let mut cells = line.split('|').skip(1);
            let first = cells.next().unwrap_or_default();
            let support = cells.nth(1).unwrap_or_default().trim();
            kinds.extend(
                first
                    .split('`')
                    .skip(1)
                    .step_by(2)
                    .map(|kind| (kind, support)),
            );
        }
        kinds
    }

    /// README's support column is the label the research's numbers give, not a second opinion.
    #[test]
    fn readme_support_matches_the_label_the_numbers_give() {
        let wrong: Vec<String> = readme_findings()
            .into_iter()
            .filter(|(kind, support)| crate::overview::support(kind).name() != *support)
            .map(|(kind, support)| {
                format!(
                    "{kind}: README says {support}, its numbers say {}",
                    crate::overview::support(kind).name()
                )
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn every_readme_finding_has_a_prior_for_a_known_outcome() {
        let findings = readme_findings();
        assert_eq!(findings.len(), 23, "{findings:?}");
        for (kind, _) in findings {
            assert!(
                all().keys().any(|(k, _)| k == kind),
                "no prior for README finding {kind}"
            );
        }
        for ((kind, outcome), strength) in all() {
            assert!(
                OUTCOMES.contains(&outcome.as_str()),
                "{kind}: unknown outcome {outcome}"
            );
            assert!(!strength.evidence.is_empty(), "{kind}/{outcome}");
            for e in &strength.evidence {
                assert!(!e.source.trim().is_empty(), "{kind}/{outcome}");
            }
        }
    }

    /// An n = 0 entry is a README finding whose note reports no number, and says so in words.
    #[test]
    fn a_placeholder_says_no_number_was_reported() {
        for ((kind, outcome), strength) in all() {
            for e in strength.evidence.iter().filter(|e| e.n == 0) {
                assert!(
                    e.source.starts_with("no number reported in"),
                    "{kind}/{outcome} reads as measured: {}",
                    e.source
                );
            }
        }
    }

    #[test]
    fn a_placeholder_with_no_measured_evidence_does_not_pool() {
        let placeholder = |estimate, n| Evidence {
            source: "no number reported in note NN".into(),
            estimate,
            n,
        };
        let (mean, sd) = pooled(&[placeholder(0.7, 0)]);
        assert_eq!((mean, sd), (0.0, 1.0));
        let measured = [(0.1, 1000)];
        let with_placeholder = pooled(&[placeholder(0.1, 1000), placeholder(-0.9, 0)]);
        let without = pool(&measured);
        assert_eq!(with_placeholder, without);
    }

    #[test]
    fn agreeing_sources_pool_tight_and_disagreeing_ones_wide() {
        let (m, sd) = pool(&[(0.1, 1000), (0.1, 1000)]);
        assert!((m - 0.1).abs() < 1e-9);
        assert!((sd - (1.0f64 / 2000.0).sqrt()).abs() < 1e-9);
        let (m2, sd2) = pool(&[(0.2, 1000), (0.0, 1000)]);
        assert!((m2 - 0.1).abs() < 1e-9);
        assert!(sd2 > 2.0 * sd, "{sd2} vs {sd}");
    }

    #[test]
    fn what_decides_follows_the_evidence() {
        // Held across the mined projects.
        assert!(decides("swallowed_errors"));
        assert!(decides("complex_function"));
        // Held in one project only: too uncertain to decide.
        assert!(!decides("external_io"));
        assert!(!decides("paired_state"));
        // Measured in one repository (note 10): its later-fix strength is confidently above
        // zero, though `large` is a reading finding and never decides a plan or review verdict.
        assert!(decides("large"));
    }

    #[test]
    fn a_repository_with_much_history_follows_itself() {
        let cal = |kind: &str, estimate: f64, changes: f64| crate::calibrate::Calibration {
            fp: String::new(),
            head: String::new(),
            from: String::new(),
            to: String::new(),
            changes: changes as usize,
            later_fixed: 0,
            new_names_per_line_p75: None,
            findings: vec![crate::calibrate::Local {
                kind: kind.into(),
                metric: String::new(),
                estimate,
                se: 1.0 / changes.sqrt(),
            }],
        };
        // Mixed in the research: no verdict, unless this repository's history says so.
        assert!(!decides_in("external_io", None));
        assert!(decides_in(
            "external_io",
            Some(&cal("external_io", 0.15, 2000.0))
        ));
        // A little history moves it only a little.
        let few = combined("external_io", Some(&cal("external_io", 0.3, 20.0))).unwrap();
        assert!(few.mean < 0.15, "{}", few.mean);
        // And a repository where it predicts nothing takes it down.
        assert!(decides_in("swallowed_errors", None));
        assert!(!decides_in(
            "swallowed_errors",
            Some(&cal("swallowed_errors", 0.0, 4000.0))
        ));
    }
}
