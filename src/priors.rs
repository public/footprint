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

use crate::overview::{PURPOSES, Purpose, outcomes};

const PRIORS: &str = include_str!("../priors.toml");

/// How far below the pooled strength the verdict looks: a finding decides when its strength
/// is above zero at this many standard errors (1.28: 90% one-sided).
pub(crate) const CONFIDENT: f64 = 1.28;

/// The outcomes priors.toml may record, as docs/explanation/decision-model.md names them.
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
    /// The language the study's code was in (`Language::name`), where recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The set of changes the study measured, where its source's name doesn't say it
    /// (`Evidence::study`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub study: Option<String>,
}

impl Evidence {
    /// The study this estimate belongs to: the changes it was measured on. Estimates for
    /// several outcomes of the same or overlapping changes (one sample) share a study and count as one (`one_each`). It is
    /// `study` when priors.toml gives one, else the source's name up to its first comma or
    /// parenthesis ("note 21: bun (Rust)" and "note 21: bun, bot findings" are note 21's bun).
    pub fn study(&self) -> &str {
        if let Some(s) = &self.study {
            return s;
        }
        let end = self.source.find([',', '(']).unwrap_or(self.source.len());
        self.source[..end].trim()
    }
}

/// `studies` with each study once: the estimates one study made of several outcomes of the same
/// or overlapping changes become one: their mean estimate weighted by n, as `pool` weights
/// studies, resting on the most changes any of them did.
/// The outcomes were measured on the same or overlapping changes (bun's later fixes, 379 merged
/// pull requests, and review findings, 1,273 reviewed ones, come from one sample), so the
/// evidence isn't doubled, and a finding can't decide a verdict by being measured against more
/// outcomes. The samples overlap, so n is the largest, not the sum. An unweighted mean would let
/// bun's 379-change estimate pull as hard as its 1,273-change one (0.091 weighted, 0.08 unweighted).
fn one_each(studies: Vec<Evidence>) -> Vec<Evidence> {
    let mut out: Vec<Vec<Evidence>> = Vec::new();
    for e in studies {
        match out.iter_mut().find(|g| g[0].study() == e.study()) {
            Some(g) => g.push(e),
            None => out.push(vec![e]),
        }
    }
    out.into_iter()
        .map(|g| {
            if g.len() == 1 {
                return g.into_iter().next().expect("one");
            }
            Evidence {
                source: g[0].study().to_owned(),
                estimate: g
                    .iter()
                    .map(|e| e.estimate * f64::from(e.n.max(1)))
                    .sum::<f64>()
                    / g.iter().map(|e| f64::from(e.n.max(1))).sum::<f64>(),
                n: g.iter().map(|e| e.n).max().unwrap_or(0),
                language: g[0].language.clone(),
                study: g[0].study.clone(),
            }
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct Entry {
    kind: String,
    metric: String,
    outcome: String,
    evidence: Vec<Evidence>,
}

/// What one outcome costs an agent, in turns (docs/research/27): the research's means, with the
/// range they were read from, until a repository's own records say better.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct OutcomeCost {
    /// One of `later_fixed`, `sent_back` and `ci_failed`.
    pub outcome: String,
    /// The extra agent turns the outcome costs, and the range they could be: judged, not a
    /// confidence interval (`sd` reads it as 95% by assumption).
    pub turns: f64,
    pub lo: f64,
    pub hi: f64,
    /// The share of changes the outcome happens to, and the changes that share rests on.
    pub base_rate: f64,
    pub base_n: u32,
    /// Where the turns and the base rate come from, and how: `measured` where a repository's own
    /// records gave the number, `proxy` where only a related number was available.
    pub source: String,
}

impl OutcomeCost {
    /// The turns' standard error, reading the range as a 95% interval (an assumption).
    pub fn sd(&self) -> f64 {
        (self.hi - self.lo) / (2.0 * 1.96)
    }
}

#[derive(Debug, Deserialize)]
struct File {
    finding: Vec<Entry>,
    #[serde(default)]
    cost: Vec<OutcomeCost>,
}

/// The research's cost of each outcome in agent turns (priors.toml's `[[cost]]`).
pub fn costs() -> &'static [OutcomeCost] {
    static COSTS: OnceLock<Vec<OutcomeCost>> = OnceLock::new();
    COSTS.get_or_init(|| {
        toml::from_str::<File>(PRIORS)
            .expect("priors.toml parses (a test checks)")
            .cost
    })
}

/// A finding's expected cost in turns: for each outcome with a strength and a cost, strength x
/// base rate x turns, summed; with the standard error that follows from the strengths' and the
/// costs' (independent, first order). `costs` are those of the repository's calibration, else
/// the research's; `strength` gives the finding's strength for an outcome as (mean, sd).
pub fn expected_cost(
    costs: &[OutcomeCost],
    strength: impl Fn(&str) -> Option<(f64, f64)>,
) -> Option<(f64, f64)> {
    let (mut sum, mut var, mut any) = (0.0, 0.0, false);
    for c in costs {
        let Some((m, sd)) = strength(&c.outcome) else {
            continue;
        };
        any = true;
        sum += m * c.base_rate * c.turns;
        var += (c.base_rate * c.turns * sd).powi(2) + (m * c.base_rate * c.sd()).powi(2);
    }
    any.then(|| (sum, var.sqrt()))
}

/// What a change's findings add up to in agent turns (docs/research/27): a ranking, since the
/// strengths are partial correlations in percentiles, not a forecast of turns saved.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExpectedTurns {
    pub turns: f64,
    /// The standard error, taking the findings' strengths as independent.
    pub se: f64,
    /// The outcome most of it comes from.
    pub main: String,
}

impl ExpectedTurns {
    /// The one line `fp plan` and `fp review` print for reference.
    pub fn text(&self) -> String {
        let what = match self.main.as_str() {
            "later_fixed" => "later fixes",
            "sent_back" => "being sent back",
            "ci_failed" => "failed CI",
            other => other,
        };
        format!(
            "changes like this cost about {:+.1} turns (\u{b1}{:.1}), most of it {what}; a ranking, not a forecast",
            self.turns, self.se
        )
    }
}

/// The expected turns of a change's distinct finding `kinds`: each outcome's cost from the
/// repository's calibration if it has one, else the research's, times the pooled strength.
/// None when no outcome has a strength for any of them.
pub fn expected_turns<'a>(
    kinds: impl IntoIterator<Item = &'a str>,
    cal: Option<&crate::calibrate::Calibration>,
) -> Option<ExpectedTurns> {
    let costs = cal.map_or(costs(), |c| {
        if c.costs.is_empty() {
            costs()
        } else {
            &c.costs
        }
    });
    let mut seen = std::collections::BTreeSet::new();
    let (mut sum, mut var) = (0.0, 0.0);
    let mut by: BTreeMap<&str, f64> = BTreeMap::new();
    let mut any = false;
    for kind in kinds.into_iter().filter(|k| seen.insert(*k)) {
        for c in costs {
            let one = std::slice::from_ref(c);
            let got = expected_cost(one, |o| {
                all()
                    .get(&(kind.to_owned(), o.to_owned()))
                    .map(|s| (s.mean, s.sd))
            });
            if let Some((m, sd)) = got {
                any = true;
                sum += m;
                var += sd * sd;
                *by.entry(c.outcome.as_str()).or_default() += m;
            }
        }
    }
    let main = by
        .iter()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .map(|(o, _)| (*o).to_owned())?;
    any.then(|| ExpectedTurns {
        turns: sum,
        se: var.sqrt(),
        main,
    })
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

/// Pool a finding's evidence, leaving out entries with n = 0: those mark a finding of docs/reference/findings.md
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

/// Whether a study's source is one of `exclude`: its text contains the name, ignoring case
/// (`--exclude-source "note 19"`, `Beads`).
pub fn is_excluded(source: &str, exclude: &[String]) -> bool {
    let source = source.to_lowercase();
    exclude
        .iter()
        .any(|name| source.contains(&name.trim().to_lowercase()))
}

/// The names in `exclude` that match no study's source in priors.toml (a typo would otherwise
/// leave the study in without a word).
pub fn unknown_sources(exclude: &[String]) -> Vec<&str> {
    exclude
        .iter()
        .filter(|name| {
            let one = std::slice::from_ref(*name);
            !all()
                .values()
                .flat_map(|s| &s.evidence)
                .any(|e| is_excluded(&e.source, one))
        })
        .map(String::as_str)
        .collect()
}

/// `strength` pooled again without the studies from `exclude`.
fn without(strength: &Strength, exclude: &[String]) -> Strength {
    if exclude.is_empty() {
        return strength.clone();
    }
    let evidence: Vec<Evidence> = strength
        .evidence
        .iter()
        .filter(|e| !is_excluded(&e.source, exclude))
        .cloned()
        .collect();
    let (mean, sd) = pooled(&evidence);
    Strength {
        mean,
        sd,
        evidence,
        ..strength.clone()
    }
}

/// Of `kinds`, those that decide verdicts here (`decides_in`) but that fp can't vouch for in a
/// file of `language`: no study of their later fixes measured code in that language, and this
/// repository's calibration doesn't cover them. A finding whose studies record no language is
/// left out, since nothing says the language is missing. A clean result for such a finding in
/// such a file rests on other languages' research.
pub fn unstudied_in(
    language: crate::lang::Language,
    kinds: &[&'static str],
    deciding: &[Purpose],
    cal: Option<&crate::calibrate::Calibration>,
) -> Vec<&'static str> {
    let name = language.family().name();
    kinds
        .iter()
        .copied()
        .filter(|kind| {
            let Some(later) = later_fixed(kind) else {
                return false;
            };
            let langs: Vec<&str> = later
                .evidence
                .iter()
                .filter(|e| e.n > 0)
                .filter_map(|e| e.language.as_deref())
                .collect();
            !langs.is_empty()
                && !langs.contains(&name)
                && cal.and_then(|c| c.get(kind)).is_none()
                && decides_in(kind, deciding, cal)
        })
        .collect()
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
    /// The outcomes that had measured evidence, and so were pooled.
    pub outcomes: Vec<&'static str>,
}

impl PurposeStrength {
    /// Whether it is above zero with confidence (90% one-sided).
    pub fn confident(&self) -> bool {
        self.mean - CONFIDENT * self.sd > 0.0
    }
}

/// A finding's pooled strength for a purpose over `outcomes`, if a study measured one of them.
pub fn purpose_strength(kind: &str, outcomes: &[&'static str]) -> Option<PurposeStrength> {
    purpose_strength_without(kind, outcomes, &[])
}

/// `purpose_strength` without the studies from `exclude` (`is_excluded`).
pub fn purpose_strength_without(
    kind: &str,
    outcomes: &[&'static str],
    exclude: &[String],
) -> Option<PurposeStrength> {
    purpose_strength_skipping(kind, outcomes, exclude, &[])
}

/// `purpose_strength_without`, and without the studies named `skip` (`Evidence::study`), which
/// another part of the same pooling already counts. Several outcomes of one study's changes are
/// one study (`one_each`).
fn purpose_strength_skipping(
    kind: &str,
    outcomes: &[&'static str],
    exclude: &[String],
    skip: &[String],
) -> Option<PurposeStrength> {
    let mut sources = Vec::new();
    let mut measured = Vec::new();
    for outcome in outcomes {
        if let Some(strength) = all().get(&(kind.to_owned(), (*outcome).to_owned())) {
            let studies: Vec<Evidence> = strength
                .evidence
                .iter()
                .filter(|e| {
                    e.n > 0
                        && !is_excluded(&e.source, exclude)
                        && !skip.iter().any(|k| k == e.study())
                })
                .cloned()
                .collect();
            if !studies.is_empty() {
                measured.push(*outcome);
                sources.extend(studies);
            }
        }
    }
    if sources.is_empty() {
        return None;
    }
    let sources = one_each(sources);
    let pairs: Vec<(f64, u32)> = sources.iter().map(|e| (e.estimate, e.n)).collect();
    let (mean, sd) = pool(&pairs);
    Some(PurposeStrength {
        mean,
        sd,
        sources,
        outcomes: measured,
    })
}

/// Pool summary estimates `(mean, sd)` by inverse variance: (mean, sd), or `None` for none.
fn pool_summaries(parts: &[(f64, f64)]) -> Option<(f64, f64)> {
    let parts: Vec<&(f64, f64)> = parts.iter().filter(|(_, sd)| *sd > 0.0).collect();
    if parts.is_empty() {
        return None;
    }
    let w = |sd: f64| 1.0 / (sd * sd);
    let sum_w: f64 = parts.iter().map(|(_, sd)| w(*sd)).sum();
    let mean = parts.iter().map(|(m, sd)| w(*sd) * m).sum::<f64>() / sum_w;
    Some((mean, (1.0 / sum_w).sqrt()))
}

/// A finding's strength for a purpose here: its research for the purpose's outcomes, and, where
/// the purpose includes later fixes and this repository is calibrated, its own later fixes
/// combined into that part by precision (`combined`). Later fixes are the only outcome fp
/// calibrates (fp-7ow.3), so the rest is the research alone.
pub fn purpose_in(
    kind: &str,
    purpose: Purpose,
    cal: Option<&crate::calibrate::Calibration>,
) -> Option<PurposeStrength> {
    purpose_in_without(kind, purpose, cal, &[])
}

/// `purpose_in` without the studies from `exclude` (`is_excluded`).
pub fn purpose_in_without(
    kind: &str,
    purpose: Purpose,
    cal: Option<&crate::calibrate::Calibration>,
    exclude: &[String],
) -> Option<PurposeStrength> {
    let outcomes = outcomes(purpose);
    let calibrated = cal.is_some_and(|c| c.get(kind).is_some());
    if !calibrated || !outcomes.contains(&"later_fixed") {
        return purpose_strength_without(kind, outcomes, exclude);
    }
    let mut parts: Vec<(f64, f64)> = Vec::new();
    let mut sources = Vec::new();
    let mut measured = Vec::new();
    let rest: Vec<&'static str> = outcomes
        .iter()
        .copied()
        .filter(|o| *o != "later_fixed")
        .collect();
    if let Some(c) = combined_without(kind, cal, exclude) {
        // The other outcomes of a later-fix study's changes join it, one study (`one_each`),
        // before this repository's own later fixes are combined with it.
        let mut later: Vec<Evidence> = c
            .research
            .evidence
            .iter()
            .filter(|e| e.n > 0)
            .cloned()
            .collect();
        let studies: Vec<String> = later.iter().map(|e| e.study().to_owned()).collect();
        let mut joined: Vec<&'static str> = Vec::new();
        for outcome in &rest {
            let Some(strength) = all().get(&(kind.to_owned(), (*outcome).to_owned())) else {
                continue;
            };
            for e in &strength.evidence {
                if e.n > 0
                    && !is_excluded(&e.source, exclude)
                    && studies.iter().any(|k| k == e.study())
                {
                    later.push(e.clone());
                    if !joined.contains(outcome) {
                        joined.push(outcome);
                    }
                }
            }
        }
        let later = one_each(later);
        let (mean, sd) = pooled(&later);
        parts.push(match &c.here {
            Some(l) if l.se > 0.0 && sd > 0.0 => {
                let (wp, wl) = (1.0 / sd.powi(2), 1.0 / l.se.powi(2));
                (
                    (mean * wp + l.estimate * wl) / (wp + wl),
                    (1.0 / (wp + wl)).sqrt(),
                )
            }
            _ => (mean, sd),
        });
        if !later.is_empty() {
            measured.push("later_fixed");
            measured.extend(joined);
            sources.extend(later);
        }
    }
    // A study of later fixes is already in the first part, with its other outcomes.
    let counted: Vec<String> = sources.iter().map(|e| e.study().to_owned()).collect();
    if let Some(s) = purpose_strength_skipping(kind, &rest, exclude, &counted) {
        parts.push((s.mean, s.sd));
        measured.extend(s.outcomes);
        sources.extend(s.sources);
    }
    let (mean, sd) = pool_summaries(&parts)?;
    measured.sort_unstable();
    measured.dedup();
    Some(PurposeStrength {
        mean,
        sd,
        sources,
        outcomes: measured,
    })
}

/// Whether a finding decides `fp plan`'s and `fp review`'s verdicts: its strength here for one
/// of `deciding` (configuration: rework by default) is confidently above zero.
pub fn decides_in(
    kind: &str,
    deciding: &[Purpose],
    cal: Option<&crate::calibrate::Calibration>,
) -> bool {
    decides_in_without(kind, deciding, cal, &[])
}

/// `decides_in` without the studies from `exclude` (`is_excluded`).
pub fn decides_in_without(
    kind: &str,
    deciding: &[Purpose],
    cal: Option<&crate::calibrate::Calibration>,
    exclude: &[String],
) -> bool {
    deciding.iter().any(|&purpose| {
        purpose_in_without(kind, purpose, cal, exclude).is_some_and(|s| s.confident())
    })
}

/// Whether a finding's own history alone (the calibration's estimate for it, with no research)
/// is confidently above zero: what `fp validate`'s calibration-only mode asks.
pub fn here_confident(kind: &str, cal: Option<&crate::calibrate::Calibration>) -> bool {
    cal.and_then(|c| c.get(kind))
        .is_some_and(|l| l.estimate - CONFIDENT * l.se > 0.0)
}

/// A finding's confident strength for its own purpose (`overview::basis`), where that purpose
/// advises rather than decides. `fp plan` and `fp review` say what it costs as one line; it
/// never changes the verdict.
pub fn advises_in(
    kind: &str,
    deciding: &[Purpose],
    cal: Option<&crate::calibrate::Calibration>,
) -> Option<(Purpose, PurposeStrength)> {
    let purpose = crate::overview::basis(kind).0;
    if deciding.contains(&purpose) {
        return None;
    }
    purpose_in(kind, purpose, cal)
        .filter(PurposeStrength::confident)
        .map(|strength| (purpose, strength))
}

/// The later-fix part of a purpose's strength as `--why` shows it when this repository's own
/// history entered it: the research's part, and here.
#[derive(Clone, Copy, Debug)]
pub struct LaterFixes {
    pub research_mean: f64,
    pub research_sd: f64,
    pub here_mean: f64,
    pub here_se: f64,
    /// Changes this repository's calibration measured; fewer than
    /// `calibrate::MIN_LOCAL_CHANGES` and `--why` says the research weighs more.
    pub here_changes: usize,
}

/// What `--why` shows for one finding: the strength of the purpose that decided it, or of the
/// purpose that advised it, with the later-fix part's research and here split where the
/// repository's calibration entered it.
#[derive(Clone, Debug)]
pub struct Shown {
    pub purpose: Purpose,
    pub strength: PurposeStrength,
    #[allow(clippy::struct_field_names)]
    pub later_fixes: Option<LaterFixes>,
}

/// The strength `--why` shows for a finding: for the purpose that decided it here (one of
/// `deciding` whose strength is confident), else for the purpose that advised it, else for its
/// own purpose, else for the first purpose the research measured for it.
pub fn shown(
    kind: &str,
    deciding: &[Purpose],
    cal: Option<&crate::calibrate::Calibration>,
) -> Option<Shown> {
    let confident = |purpose: Purpose| {
        purpose_in(kind, purpose, cal).is_some_and(|strength| strength.confident())
    };
    let own = crate::overview::basis(kind).0;
    let purpose = PURPOSES
        .iter()
        .copied()
        .find(|&purpose| deciding.contains(&purpose) && confident(purpose))
        .or_else(|| advises_in(kind, deciding, cal).map(|(purpose, _)| purpose))
        .or_else(|| purpose_in(kind, own, cal).map(|_| own))
        .or_else(|| {
            PURPOSES
                .iter()
                .copied()
                .find(|&purpose| purpose_in(kind, purpose, cal).is_some())
        })?;
    let strength = purpose_in(kind, purpose, cal)?;
    let later_fixes = (outcomes(purpose).contains(&"later_fixed")
        && cal.is_some_and(|c| c.get(kind).is_some()))
    .then(|| combined(kind, cal))
    .flatten()
    .and_then(|c| {
        let changes = cal.map_or(0, |cal| cal.changes);
        c.here.map(|here| LaterFixes {
            research_mean: c.research.mean,
            research_sd: c.research.sd,
            here_mean: here.estimate,
            here_se: here.se,
            here_changes: changes,
        })
    });
    Some(Shown {
        purpose,
        strength,
        later_fixes,
    })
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
    combined_without(kind, cal, &[])
}

/// `combined` without the studies from `exclude` (`is_excluded`).
pub fn combined_without(
    kind: &str,
    cal: Option<&crate::calibrate::Calibration>,
    exclude: &[String],
) -> Option<Combined> {
    let research = without(later_fixed(kind)?, exclude);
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

#[cfg(test)]
mod tests {
    #[test]
    fn every_outcome_has_a_cost_in_turns_inside_its_interval() {
        let c = costs();
        let names: Vec<&str> = c.iter().map(|c| c.outcome.as_str()).collect();
        assert_eq!(names, ["later_fixed", "sent_back", "ci_failed"]);
        for c in c {
            assert!(c.lo <= c.turns && c.turns <= c.hi, "{}", c.outcome);
            assert!((0.0..=1.0).contains(&c.base_rate) && c.base_n > 0);
            assert!(c.source.starts_with("proxy") || c.source.starts_with("measured"));
        }
    }

    #[test]
    fn expected_turns_sum_distinct_kinds_and_name_the_main_outcome() {
        let one = expected_turns(["swallowed_errors"], None);
        let twice = expected_turns(["swallowed_errors", "swallowed_errors"], None);
        assert_eq!(one, twice);
        let t = one.unwrap();
        assert!(t.se > 0.0);
        assert!(["later_fixed", "sent_back", "ci_failed"].contains(&t.main.as_str()));
        assert!(t.text().contains("a ranking, not a forecast"));
        assert!(expected_turns(["no_such_kind"], None).is_none());
    }

    #[test]
    fn expected_cost_sums_strength_times_rate_times_turns() {
        let c = |outcome: &str, turns, base_rate| OutcomeCost {
            outcome: outcome.into(),
            turns,
            lo: turns - 10.0,
            hi: turns + 10.0,
            base_rate,
            base_n: 100,
            source: "proxy".into(),
        };
        let costs = [c("later_fixed", 80.0, 0.2), c("ci_failed", 20.0, 0.1)];
        let (m, sd) = expected_cost(&costs, |o| match o {
            "later_fixed" => Some((0.1, 0.02)),
            _ => None,
        })
        .unwrap();
        assert!((m - 1.6).abs() < 1e-9, "{m}");
        // 0.2 x 80 x 0.02 = 0.32 from the strength; 0.1 x 0.2 x (20 / 3.92) from the cost.
        let want = (0.32f64.powi(2) + (0.1 * 0.2 * 20.0 / 3.92f64).powi(2)).sqrt();
        assert!((sd - want).abs() < 1e-9, "{sd}");
        assert!(expected_cost(&costs, |_| None).is_none());
    }

    use super::*;

    #[test]
    fn leaving_a_source_out_pools_the_rest_and_a_missing_name_is_unknown() {
        let all_of = purpose_strength("swallowed_errors", &["later_fixed"]).unwrap();
        let none: Vec<String> = Vec::new();
        let same = purpose_strength_without("swallowed_errors", &["later_fixed"], &none).unwrap();
        assert_eq!(all_of.sources.len(), same.sources.len());
        let left = vec!["note 19".to_owned()];
        let less = purpose_strength_without("swallowed_errors", &["later_fixed"], &left).unwrap();
        assert_eq!(less.sources.len(), all_of.sources.len() - 1);
        assert!(
            less.sources
                .iter()
                .all(|e| !e.source.starts_with("note 19"))
        );
        let strength = without(later_fixed("swallowed_errors").unwrap(), &left);
        assert_eq!(strength.evidence.len(), less.sources.len());
        // Every study excluded: nothing to decide a verdict.
        let every: Vec<String> = ["note 19", "note 20", "note 21"].map(String::from).to_vec();
        assert!(!decides_in_without(
            "swallowed_errors",
            &[Purpose::Rework],
            None,
            &every
        ));
        assert!(unknown_sources(&left).is_empty());
        assert_eq!(unknown_sources(&["nope".to_owned()]), ["nope"]);
        assert!(is_excluded("Note 19: Beads (Go)", &["beads".to_owned()]));
    }

    #[test]
    fn priors_parse_and_every_kind_is_a_finding() {
        assert!(!all().is_empty());
        for (kind, _) in all().keys() {
            assert!(crate::overview::KINDS.contains(&kind.as_str()), "{kind}");
        }
    }

    /// The findings table in docs/reference/findings.md, each row's backticked kinds (a row may name two) and
    /// the support it gives them.
    fn readme_findings() -> Vec<(&'static str, &'static str)> {
        let readme = include_str!("../docs/reference/findings.md");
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

    /// The findings table's support column is the label the research's numbers give, not a second opinion.
    #[test]
    fn findings_doc_support_matches_the_label_the_numbers_give() {
        let wrong: Vec<String> = readme_findings()
            .into_iter()
            .filter(|(kind, support)| crate::overview::support(kind).name() != *support)
            .map(|(kind, support)| {
                format!(
                    "{kind}: docs/reference/findings.md says {support}, its numbers say {}",
                    crate::overview::support(kind).name()
                )
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn every_readme_finding_has_a_prior_for_a_known_outcome() {
        let findings = readme_findings();
        assert_eq!(findings.len(), 24, "{findings:?}");
        for (kind, _) in findings {
            assert!(
                all().keys().any(|(k, _)| k == kind),
                "no prior for finding {kind} of docs/reference/findings.md"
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

    /// An n = 0 entry is a finding of docs/reference/findings.md whose note reports no number, and says so in words.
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
    fn a_deciding_finding_is_unstudied_in_a_language_its_later_fixes_never_measured() {
        use crate::lang::Language;
        let rework = [Purpose::Rework];
        // The later-fix studies of discarded errors are in Rust and Go.
        let kinds = ["swallowed_errors"];
        assert!(unstudied_in(Language::Rust, &kinds, &rework, None).is_empty());
        assert!(unstudied_in(Language::Go, &kinds, &rework, None).is_empty());
        assert_eq!(
            unstudied_in(Language::Python, &kinds, &rework, None),
            ["swallowed_errors"]
        );
        // JavaScript goes with TypeScript.
        assert_eq!(
            unstudied_in(Language::JavaScript, &kinds, &rework, None),
            ["swallowed_errors"]
        );
        // A finding that doesn't decide here isn't one a clean result vouches for.
        assert!(unstudied_in(Language::Python, &kinds, &[], None).is_empty());
        // Every later_fixed study of a finding fp review checks records its language.
        for kind in [
            "swallowed_errors",
            "complex_function",
            "config_gates",
            "paired_state",
            "external_io",
        ] {
            for e in &later_fixed(kind).unwrap().evidence {
                assert!(e.language.is_some(), "{kind}: {}", e.source);
            }
        }
    }

    #[test]
    fn a_placeholder_with_no_measured_evidence_does_not_pool() {
        let placeholder = |estimate, n| Evidence {
            study: None,
            source: "no number reported in note NN".into(),
            estimate,
            n,
            language: None,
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
            changes: changes as usize,
            findings: vec![crate::calibrate::Local {
                kind: kind.into(),
                metric: String::new(),
                estimate,
                se: 1.0 / changes.sqrt(),
                bands: Vec::new(),
                threshold: None,
            }],
            ..crate::calibrate::Calibration::default()
        };
        // Mixed in the research: no verdict, unless this repository's history says so.
        assert!(!decides_in("external_io", REWORK, None));
        assert!(decides_in(
            "external_io",
            REWORK,
            Some(&cal("external_io", 0.15, 2000.0))
        ));
        // A little history moves it only a little.
        let few = combined("external_io", Some(&cal("external_io", 0.3, 20.0))).unwrap();
        assert!(few.mean < 0.15, "{}", few.mean);
        // A repository where later fixes follow nothing pulls the later-fix part down; bun's
        // review findings, one study with its later fixes, still count in that part, so it decides,
        // more weakly.
        assert!(decides_in("swallowed_errors", REWORK, None));
        let down = cal("swallowed_errors", 0.0, 4000.0);
        let research = purpose_in("swallowed_errors", Purpose::Rework, None).unwrap();
        let here = purpose_in("swallowed_errors", Purpose::Rework, Some(&down)).unwrap();
        assert!(
            here.mean < research.mean,
            "{} vs {}",
            here.mean,
            research.mean
        );
        assert!(here.confident(), "{here:?}");
    }

    /// `[decide] purposes`' default: rework, the outcomes of docs/explanation/decision-model.md.
    const REWORK: &[Purpose] = &[Purpose::Rework];

    #[test]
    fn a_deciding_purpose_decides_and_another_advises() {
        // wide_change's rework strength is confidently above zero: it decides, and says nothing
        // about cost.
        assert!(decides_in("wide_change", REWORK, None));
        assert!(advises_in("wide_change", REWORK, None).is_none());
        // wide_reach's confidence is for reading as well as rework; large's likewise. A finding
        // only reading is confident about advises instead: cycle's rework is the studies of
        // later fixes and CI, and its reading is its tokens and turns.
        let reading = ["cycle", "large", "wide_reach"].into_iter().find(|k| {
            !decides_in(k, &[Purpose::Rework], None) && decides_in(k, &[Purpose::Reading], None)
        });
        if let Some(k) = reading {
            let (purpose, strength) = advises_in(k, REWORK, None).unwrap();
            assert_eq!(purpose, Purpose::Reading);
            assert!(strength.confident(), "{strength:?}");
            let both = &[Purpose::Rework, Purpose::Reading];
            assert!(decides_in(k, both, None));
            assert!(advises_in(k, both, None).is_none());
        }
        // two_way's reading evidence was two datasets counted four times (tokens and turns of
        // each): as two studies it isn't confident, and it neither decides nor advises.
        assert!(!decides_in("two_way", REWORK, None));
        assert!(advises_in("two_way", REWORK, None).is_none());
        // A finding whose own purpose decides never advises, confident elsewhere or not.
        assert!(advises_in("swallowed_errors", REWORK, None).is_none());
        // With rework out of the deciding set, a rework finding advises instead of deciding.
        let reading = &[Purpose::Reading];
        assert!(!decides_in("swallowed_errors", reading, None));
        let (purpose, _) = advises_in("swallowed_errors", reading, None).unwrap();
        assert_eq!(purpose, Purpose::Rework);
        // Every rework outcome counts, not only later fixes: wide_reach's later fixes, send-backs
        // and CI failures are all near zero, but note 20's changes requested (+0.08 over 1,129)
        // makes its rework strength confident, so under the default purposes it decides.
        assert!(
            purpose_in("wide_reach", Purpose::Rework, None)
                .unwrap()
                .confident()
        );
    }

    #[test]
    fn a_purpose_pools_every_outcome_that_measures_it() {
        // wide_change's rework evidence is nine estimates of five outcomes, all pooled: later
        // fixes, send-backs, changes requested, CI failures and review findings.
        let rework = purpose_in("wide_change", Purpose::Rework, None).unwrap();
        // Several are other outcomes of changes a study measured already (note 19, Beads, bun),
        // so they join it: five studies.
        assert_eq!(rework.sources.len(), 5, "{:?}", rework.sources);
        assert!(rework.confident(), "{rework:?}");
        // A purpose no outcome measures has no strength at all.
        assert!(purpose_in("hub", Purpose::Spread, None).is_none());
        assert!(purpose_in("wide_change", Purpose::Testing, None).is_none());
    }

    fn study(source: &str, estimate: f64, n: u32) -> Evidence {
        Evidence {
            source: source.into(),
            estimate,
            n,
            language: None,
            study: None,
        }
    }

    #[test]
    fn two_outcomes_of_the_same_changes_are_one_study() {
        // One dataset measured against two outcomes: the same 500 changes, not 1,000.
        let both = one_each(vec![
            study(
                "note 15: SWE-bench Verified, guarded state pairs",
                0.11,
                500,
            ),
            study(
                "note 15: SWE-bench Verified, guarded state pairs",
                0.16,
                500,
            ),
            study("note 20: Beads (Go)", 0.04, 835),
            Evidence {
                study: Some("note 20: Beads".into()),
                ..study("note 20: Beads changes requested", 0.10, 835)
            },
        ]);
        // The last has no comma or parenthesis to cut at: priors.toml names its study.
        assert_eq!(both.len(), 2, "{both:?}");
        assert!((both[0].estimate - 0.135).abs() < 1e-9 && both[0].n == 500);
        // Counted twice, the pair's evidence is tighter than the one study it is.
        let (_, doubled) = pool(&[(0.135, 500), (0.135, 500)]);
        let (_, once) = pool(&[(0.135, 500)]);
        assert!(doubled < once);
    }

    #[test]
    fn paired_state_decides_as_the_docs_say_and_each_study_counts_once() {
        // Five studies, each of different changes: pooled +0.046 ±0.035, above zero at 90% by
        // 0.001. docs/reference/commands.md says so (it decides, only just): code and docs agree.
        let s = purpose_strength("paired_state", outcomes(Purpose::Rework)).unwrap();
        assert!(s.confident(), "{s:?}");
        assert!(s.mean - CONFIDENT * s.sd < 0.01, "{s:?}");
        assert!(decides_in("paired_state", &[Purpose::Rework], None));
        let commands = include_str!("../docs/reference/commands.md");
        assert!(!commands.contains("`paired_state`, mixed across studies"));
        assert!(commands.contains("`paired_state` decide here"));
        // The findings table lives in docs/reference/findings.md only; the short README has none.
        assert!(!include_str!("../README.md").contains("| Finding |"));
        // Each dataset counts once however many outcomes it measured.
        let mut studies: Vec<&str> = s.sources.iter().map(Evidence::study).collect();
        let n = studies.len();
        studies.sort_unstable();
        studies.dedup();
        assert_eq!(studies.len(), n, "{studies:?}");
    }

    #[test]
    fn a_calibrated_repository_counts_each_study_once_and_keeps_deciding() {
        // footprint's own calibration of config_gates: -0.051 ±0.091.
        let cal = crate::calibrate::Calibration {
            changes: 120,
            findings: vec![crate::calibrate::Local {
                kind: "config_gates".into(),
                metric: String::new(),
                estimate: -0.051,
                se: 0.091,
                bands: Vec::new(),
                threshold: None,
            }],
            ..crate::calibrate::Calibration::default()
        };
        let here = purpose_in("config_gates", Purpose::Rework, Some(&cal)).unwrap();
        let mut studies: Vec<&str> = here.sources.iter().map(Evidence::study).collect();
        let n = studies.len();
        studies.sort_unstable();
        studies.dedup();
        assert_eq!(studies.len(), n, "{studies:?}");
        // bun's review findings joined its later fixes, weighted by n, before this repository's
        // later fixes were combined in: the finding still decides.
        let bun = here
            .sources
            .iter()
            .find(|e| e.study().contains("bun"))
            .unwrap();
        // (-0.01 over 379 later-fixed changes, +0.07 over 1,273 reviewed ones.)
        assert!(
            bun.estimate > 0.04 && bun.estimate < 0.07 && bun.n == 1273,
            "{bun:?}"
        );
        assert!(here.confident(), "{here:?}");
        assert!(decides_in("config_gates", REWORK, Some(&cal)));
    }

    #[test]
    fn wicket_changes_measured_in_several_notes_are_one_study() {
        // Notes 10, 13 and 18 each measured wicket's merged changes (note 13's 175 and 80 with
        // cost are note 10's 157 and 80 a day on, from the same sessions): hub's reading
        // evidence, tokens (note 13) and turns (note 10) of those 80, is one study.
        let reading = purpose_in("hub", Purpose::Reading, None).unwrap();
        let wicket = reading
            .sources
            .iter()
            .filter(|e| e.study() == "wicket, merged changes")
            .count();
        assert_eq!(wicket, 1, "{:?}", reading.sources);
        // And in every purpose of every finding, whichever note the rows came from.
        for ((kind, _), strength) in all() {
            for purpose in crate::overview::PURPOSES {
                let Some(s) = purpose_in(kind, *purpose, None) else {
                    continue;
                };
                let n = s
                    .sources
                    .iter()
                    .filter(|e| e.study() == "wicket, merged changes")
                    .count();
                assert!(
                    n <= 1,
                    "{kind} {purpose:?}: {:?} ({})",
                    s.sources,
                    strength.kind
                );
            }
        }
    }

    #[test]
    fn microforge_and_the_token_study_count_once_per_finding() {
        const ONCE: &[&str] = &[
            "wicket, merged changes",
            "microforge, merged changes",
            "token study, 243 tasks",
        ];
        // over_selection's rework: microforge's later fixes (note 13) and CI failures (note 10)
        // are two outcomes of its one merged-change history.
        let rework = purpose_in("over_selection", Purpose::Rework, None).unwrap();
        let microforge = rework
            .sources
            .iter()
            .filter(|e| e.study() == "microforge, merged changes")
            .count();
        assert_eq!(microforge, 1, "{:?}", rework.sources);
        // The token study's 243 tasks include note 08's 44 mini-swe-agent tasks: no estimate
        // rests on those 44 alone, and the all-tasks estimate is the one study.
        let reach = purpose_in("wide_reach", Purpose::Reading, None).unwrap();
        assert!(
            reach.sources.iter().all(|e| e.n != 44),
            "{:?}",
            reach.sources
        );
        assert!(
            reach
                .sources
                .iter()
                .any(|e| e.study() == "token study, 243 tasks" && e.n == 243),
            "{:?}",
            reach.sources
        );
        // Every finding and purpose counts each of them at most once, whichever note a row
        // came from.
        for (kind, _) in all().keys() {
            for purpose in crate::overview::PURPOSES {
                let Some(s) = purpose_in(kind, *purpose, None) else {
                    continue;
                };
                for study in ONCE {
                    let n = s.sources.iter().filter(|e| e.study() == *study).count();
                    assert!(n <= 1, "{kind} {purpose:?} {study}: {:?}", s.sources);
                }
            }
        }
    }
}
