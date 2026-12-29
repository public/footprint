//! What the overview holds: findings, what was measured, and the totals.

use serde::{Deserialize, Serialize};

use crate::lang::Language;

/// Where a finding's evidence comes from, weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Code,
    History,
    Agents,
}

/// What a finding is for: the question about agents' work it answers.
///
/// The names are footprint.toml's `[decide] purposes`: a purpose fp doesn't know is an error,
/// which lists the ones it does.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// How much code an agent reads to change it.
    Reading,
    /// How far a change to it spreads to other files.
    Spread,
    /// How likely a change to it is to need fixing later.
    Rework,
    /// How many tests a change to it makes CI run that it can't affect.
    Testing,
    /// Whether it is hard to work on, whatever agents do: not shown to affect agents' cost.
    Health,
}

/// Every purpose, in the order fp considers them when a non-deciding one advises.
pub const PURPOSES: &[Purpose] = &[
    Purpose::Reading,
    Purpose::Spread,
    Purpose::Rework,
    Purpose::Testing,
    Purpose::Health,
];

impl Purpose {
    pub fn name(self) -> &'static str {
        match self {
            Purpose::Reading => "reading",
            Purpose::Spread => "spread",
            Purpose::Rework => "rework",
            Purpose::Testing => "testing",
            Purpose::Health => "health",
        }
    }

    pub fn question(self) -> &'static str {
        match self {
            Purpose::Reading => {
                "how much an agent reads, and spends in turns and tokens, to change it"
            }
            Purpose::Spread => "how far a change to it spreads to other files",
            Purpose::Rework => "how likely a change to it is to need fixing later",
            Purpose::Testing => "how many tests a change to it makes CI run that it can't affect",
            Purpose::Health => "whether it is hard to work on; not shown to affect agents' cost",
        }
    }
}

/// How well a kind of finding is supported, from fp's measurements on agent sessions and
/// git histories (docs/research/).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// It reports what happened (agents' reads, a file's history), not a prediction.
    Observed,
    /// Held across repositories and agents.
    Strong,
    /// Held in one repository's history, or in some sources and not others.
    Moderate,
    /// Small effects, one repository.
    Weak,
    /// Measured, and not found to predict agents' cost or rework.
    NotShown,
    /// A plain fact about the code (`undeclared`): nothing to predict.
    Fact,
}

impl Support {
    pub fn name(self) -> &'static str {
        match self {
            Support::Observed => "observed",
            Support::Strong => "strong",
            Support::Moderate => "moderate",
            Support::Weak => "weak",
            Support::NotShown => "not shown",
            Support::Fact => "fact",
        }
    }
}

/// A kind of finding's purpose, and the measurement behind its support in words (the label
/// itself comes from the numbers: `support`).
pub fn basis(kind: &str) -> (Purpose, &'static str) {
    match kind {
        "read_heavy" => (Purpose::Reading, "what agents read in this repository"),
        "model_outcomes" => (
            Purpose::Rework,
            "this repository's merged beads by area and model (`fp report models`): first passes with no changes round or CI failure, called only where both models have the minimum count and their 95% intervals don't overlap; beads weren't assigned to models at random",
        ),
        "wide_reach" => (
            Purpose::Reading,
            "agents read within a change's dependencies and dependents, fp's reading list (44-92% of code reads per SWE-Gym repository, 95% on the Rust project wicket); reach also predicts how far changes spread; on the Rust project wicket a change cost more tokens the more dependencies its files had (+0.19, beyond its size)",
        ),
        "unfocused_reads" => (
            Purpose::Reading,
            "what agents read in this file when changing it, against the lines they changed",
        ),
        "module_co_change" => (
            Purpose::Spread,
            "this repository's history; changes spanning more modules cost agents more turns and more reading after the first edit (the Rust project wicket, beyond files and edits)",
        ),
        "over_selection" => (
            Purpose::Testing,
            "the repository's test selection as fp models it from its CI (it agreed with the Rust project wicket's own selection on 150 of 150 files), against the tests a change can affect by fp's static graph: imports, #[path] modules, cfg gates, include_str! and the like, impl blocks through their module, crate roots through their crate's users, build scripts; it doesn't see files read at run time or other packages' binaries a test runs, so check before restructuring",
        ),
        "split_point" => (
            Purpose::Reading,
            "this repository's history at function level: groups of functions never changed in the same commit",
        ),
        "two_way" => (
            Purpose::Reading,
            "agents read two-way neighbours of a changed file more often than its direct dependencies (9 of 11 SWE-Gym repositories, typically 2-4 times; the Rust project wicket 3.7 times); on the Rust project wicket a change cost more tokens the more two-way neighbours its files had (+0.28, beyond its size)",
        ),
        "large" => (
            Purpose::Reading,
            "tasks changing larger files took more turns and tokens beyond the task's and repository's size (SWE-rebench Python tasks, not shown in other languages); agents read more of the file but not more in total (10 public repositories)",
        ),
        "inline_tests" => (
            Purpose::Reading,
            "inline test size didn't predict agents' cost; test code went with less rework",
        ),
        "imports_function" => (
            Purpose::Reading,
            "imported names didn't predict agents' cost",
        ),
        "co_change" => (
            Purpose::Spread,
            "this repository's history; changes spanning more modules cost agents more turns (+0.26) and more reading after the first edit (+0.22) on the Rust project wicket, beyond files and edits; more files in one module didn't",
        ),
        "ripple" => (Purpose::Spread, "this repository's history"),
        "hub" => (
            Purpose::Spread,
            "dependents didn't predict change spread or SWE-Gym agents' cost; on the Rust project wicket alone a change cost more tokens the more dependents its files had (+0.26, beyond its size)",
        ),
        "cycle" => (
            Purpose::Spread,
            "cycle size didn't predict agents' cost consistently",
        ),
        "churn" => (Purpose::Rework, "this repository's history"),
        "untested" => (
            Purpose::Rework,
            "files with more test code were fixed later less often (the Rust project wicket)",
        ),
        "complex_function" => (
            Purpose::Reading,
            "tasks changing functions with more branches for their length took more turns and tokens, beyond the functions' length and the task's and repository's size (SWE-rebench, 243 tasks; within noise in the Python ones); and on the Rust project wicket such changes were more often fixed later by a bug fix (+0.21, beyond the change's size); cognitive complexity and exit points didn't predict cost once length was held; in Beads, the changed functions' cognitive complexity predicted later fixes (+0.14 beyond the change's size and date, note 20), in five agent-built Rust workspaces barely",
        ),
        "paired_state" => (
            Purpose::Rework,
            "in five agent-built Rust workspaces, changes to files with more paired operations were fixed later more often (+0.12 beyond the change's code files, lines and date; 2,220 merged pull requests, research note 19) and closed unmerged more often (+0.06); on SWE-bench, guarded pairs went with agents failing (note 14); in Beads +0.04 and bun -0.04 (notes 20, 21): pooled over those five studies, confidently above zero by a hair, so it decides fp plan's and fp review's verdicts, weakly (priors.toml)",
        ),
        "swallowed_errors" => (
            Purpose::Rework,
            "changes to files that discard errors were fixed later more often: Beads +0.16 beyond the change's size and date (835 merged pull requests, note 20), five agent-built Rust workspaces +0.06 (note 19); in bun they drew more review-bot findings (+0.10, note 21)",
        ),
        "config_gates" => (
            Purpose::Rework,
            "changes to files with more configuration or feature gates were fixed later more often: Beads +0.18 beyond the change's size and date (note 20), five agent-built Rust workspaces +0.05 (note 19); in bun they drew more review-bot findings (+0.07, note 21)",
        ),
        "external_io" => (
            Purpose::Rework,
            "changes to files with more calls to databases, processes, the network or files were fixed later more often in Beads (+0.14 beyond the change's size and date, note 20) but not in five agent-built Rust workspaces or bun (+0.01 each, notes 19 and 21); pooled, too mixed to decide fp plan's or fp review's verdicts (priors.toml)",
        ),
        "wide_change" => (
            Purpose::Rework,
            "a change touching more code files fails and is fixed more often: SWE-bench agents fail 42% of one-file fixes, 72% of two-file and 85% of three-or-more, also with lines held (note 18); later fixes and review findings follow code files in five agent-built Rust workspaces, Beads and bun (notes 19-21) and AIDev's review rounds (note 18); the packages a change spans add nothing once its files are held; per line, larger changes cost less, so the advice is to know the files a change needs, not to split it",
        ),
        _ => (Purpose::Health, "a fact about the code"),
    }
}

/// The outcomes that measure a purpose, as docs/explanation/decision-model.md's table has them: what a
/// change cost an agent (tokens, turns) for a reading finding, and how it went in review and
/// afterwards for a rework finding. No outcome fp's studies record measures how far a change
/// spreads (`spread`) or how many tests it makes CI run (`testing`), and a health finding
/// predicts nothing: those keep a written label.
pub fn outcomes(purpose: Purpose) -> &'static [&'static str] {
    match purpose {
        Purpose::Reading => &["tokens", "turns"],
        Purpose::Rework => &[
            "later_fixed",
            "sent_back",
            "changes_requested",
            "ci_failed",
            "review_findings",
            "failed",
        ],
        Purpose::Spread | Purpose::Testing | Purpose::Health => &[],
    }
}

/// How well a kind of finding is supported, by docs/explanation/decision-model.md's rules: where the
/// research measured the kind's purpose, from the pooled strength of every study of that
/// purpose's outcomes (`priors::purpose_strength`):
///
/// | Support | Rule |
/// |---|---|
/// | strong | confidently above zero, from two or more studies, each positive |
/// | moderate | confidently above zero |
/// | weak | not confident, pooled mean +0.05 or more |
/// | not shown | not confident, pooled mean below +0.05 |
///
/// The rest keep a written label (`written_support`).
pub fn support(kind: &str) -> Support {
    if let Some(written) = written_support(kind) {
        return written;
    }
    crate::priors::purpose_strength(kind, outcomes(basis(kind).0))
        .map_or(Support::Fact, |strength| label(&strength))
}

/// The label a pooled strength earns.
fn label(strength: &crate::priors::PurposeStrength) -> Support {
    if !strength.confident() {
        return if strength.mean >= 0.05 {
            Support::Weak
        } else {
            Support::NotShown
        };
    }
    if strength.sources.len() >= 2 && strength.sources.iter().all(|e| e.estimate > 0.0) {
        Support::Strong
    } else {
        Support::Moderate
    }
}

/// The kinds whose label isn't a pooled strength, and the one their evidence text gives: a test
/// names them, so the list can't grow unseen.
fn written_support(kind: &str) -> Option<Support> {
    Some(match kind {
        // It reports what happened in this repository: agents' reads, its own history.
        "read_heavy" | "unfocused_reads" | "split_point" | "co_change" | "module_co_change"
        | "ripple" | "churn" | "model_outcomes" => Support::Observed,
        "undeclared" => Support::Fact,
        // No outcome fp's studies record measures these purposes' claims.
        "hub" | "cycle" => Support::NotShown,
        "over_selection" => Support::Moderate,
        // Measured, but no study reports a number for the outcomes its purpose pools.
        "inline_tests" | "imports_function" => Support::NotShown,
        "untested" => Support::Weak,
        _ => return None,
    })
}

/// Every kind of finding, for `fp check --findings`.
pub const KINDS: &[&str] = &[
    "read_heavy",
    "model_outcomes",
    "unfocused_reads",
    "wide_reach",
    "two_way",
    "over_selection",
    "module_co_change",
    "split_point",
    "co_change",
    "churn",
    "ripple",
    "large",
    "inline_tests",
    "hub",
    "untested",
    "undeclared",
    "cycle",
    "complex_function",
    "imports_function",
    "paired_state",
    "swallowed_errors",
    "config_gates",
    "external_io",
    "wide_change",
];

/// One notable fact about a file or one of its functions.
#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// What kind of finding, stable for programs (`large`, `complex_function`, …).
    pub kind: &'static str,
    /// What it is for, and how well that is supported (see `basis`).
    pub purpose: Purpose,
    pub support: Support,
    pub source: Source,
    /// The numbers behind it.
    pub evidence: serde_json::Value,
    pub message: String,
    pub action: String,
}

/// What the overview had to work with.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Measured {
    pub files: usize,
    pub languages: Vec<(Language, usize)>,
    /// Commits of history read, if the path is in a git repository.
    pub commits: Option<usize>,
    /// Agent sessions and tasks recorded for this repository, if any.
    pub agent_sessions: Option<u64>,
    pub agent_tasks: Option<u64>,
    /// Set when they come from a published summary rather than the database: which, and its age.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_summary: Option<crate::activity_fetch::SummaryInfo>,
}

/// Totals for the whole project.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Overall {
    pub code_tokens: u64,
    pub test_tokens: u64,
    pub inline_test_tokens: u64,
    pub code_files: usize,
    pub untested_code_files: usize,
    pub cycles: usize,
    pub largest_cycle: usize,
    /// Lines of code files' functions that share tokens with a copy, and their share of the
    /// code files' lines (`crate::clones`).
    pub duplicated_lines: u64,
    pub duplicated_share: f64,
    /// Groups of functions that resemble each other (`crate::clones::groups`).
    pub clone_groups: usize,
    /// Small repeated rules (`crate::repeats`): expressions found in two or more functions, and
    /// the lines of code files they cover. Absent when the detector did not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_groups: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_lines: Option<u64>,
    /// Definitions nothing reaches from the roots, by confidence, and the ones only tests
    /// reach (`crate::dead`). Absent when the sweep did not run, which is not 0. High and medium
    /// only: `dead_low` is its own number and is not in this count or in `dead_density`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dead_definitions: Option<u64>,
    /// The lines of dead code over the lines of code of the files measured (tests left out).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dead_density: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dead_high: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dead_medium: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dead_low: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_only_definitions: Option<u64>,
    /// Public API items of Rust and Python libraries that nothing in the project uses; absent
    /// when no measured file has the measure (TypeScript and Go have none, never 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unused_api: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Overview {
    pub repo: String,
    pub measured: Measured,
    pub overall: Overall,
    /// Every finding, files in order of attention (strongest evidence first).
    pub findings: Vec<Finding>,
    /// Where `fp report models` calls a difference between models: one finding per area (its
    /// path is the area). About routing beads, not about code needing attention, so they
    /// aren't among the findings and never move a file in the ranking.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub area_findings: Vec<Finding>,
    /// The same, for each code file in those areas, for `fp show`.
    #[serde(skip)]
    pub model_by_file: Vec<Finding>,
    /// Groups of advised copies, most changed first (`[copies] advice`); not in the JSON.
    #[serde(skip)]
    pub copy_groups: Vec<super::copies::CopyGroup>,
    /// What the history says as a whole; `None` without history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_summary: Option<super::history::History>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_says_what_it_is_for() {
        for kind in KINDS {
            let (_, why) = basis(kind);
            // Only undeclared is a plain fact; every other kind has its own entry.
            assert_eq!(
                support(kind) == Support::Fact,
                *kind == "undeclared",
                "{kind}"
            );
            assert!(!why.is_empty(), "{kind}");
        }
        assert_eq!(basis("wide_reach").0, Purpose::Reading);
    }

    /// The kinds whose label is written down rather than pooled. They stay listed here so the
    /// list can't grow unseen, and so a kind that gains a measured number for its purpose is
    /// moved to the derivation deliberately.
    #[test]
    fn the_kinds_that_keep_a_written_label_are_named() {
        let mut written: Vec<&str> = KINDS
            .iter()
            .copied()
            .filter(|kind| written_support(kind).is_some())
            .collect();
        written.sort_unstable();
        let mut expected = vec![
            // Observed: what agents read here, and this repository's history.
            "read_heavy",
            "model_outcomes",
            "unfocused_reads",
            "module_co_change",
            "split_point",
            "co_change",
            "churn",
            "ripple",
            // A fact about the code.
            "undeclared",
            // Spread and testing: no outcome fp's studies record measures their claim.
            "hub",
            "cycle",
            "over_selection",
            // Measured, with no number for the outcomes the kind's purpose pools.
            "inline_tests",
            "untested",
            "imports_function",
        ];
        expected.sort_unstable();
        assert_eq!(written, expected);
    }

    /// Every kind gets a label: a pooled strength where the research measured its purpose, a
    /// written one otherwise, never a silent default.
    #[test]
    fn every_kind_has_a_pooled_or_a_written_label() {
        for kind in KINDS {
            assert!(
                written_support(kind).is_some()
                    || crate::priors::purpose_strength(kind, outcomes(basis(kind).0)).is_some(),
                "{kind}: no measured evidence for its purpose and no written label"
            );
        }
    }

    #[test]
    fn a_label_follows_the_pooled_strength() {
        // Confidently above zero from three positive studies: strong.
        assert_eq!(support("swallowed_errors"), Support::Strong);
        // Confidently above zero, but one study is against it: moderate.
        assert_eq!(support("paired_state"), Support::Moderate);
        // Not confident, with a pooled mean above +0.05: weak.
        assert_eq!(support("external_io"), Support::Weak);
        // Not confident, pooled near zero: not shown.
        assert_eq!(support("hub"), Support::NotShown);
    }

    /// Every kind `fp plan` and `fp review` can print is named in `docs/reference/findings.md`.
    #[test]
    fn every_name_plan_and_review_can_print_is_in_the_reference() {
        let doc = include_str!("../../docs/reference/findings.md");
        let mut printed: Vec<&str> = KINDS.to_vec();
        for (name, source) in [
            ("src/plan.rs", include_str!("../plan.rs")),
            ("src/review.rs", include_str!("../review.rs")),
            ("src/hazards.rs", include_str!("../hazards.rs")),
        ] {
            let mut found = 0;
            for piece in source.split("kind: \"").skip(1) {
                if let Some(end) = piece.find('"') {
                    found += 1;
                    let kind = &piece[..end];
                    if !printed.contains(&kind) {
                        printed.push(kind);
                    }
                }
            }
            assert!(found > 0, "{name} has no `kind: \"…\"` literal");
        }
        let missing: Vec<&str> = printed
            .into_iter()
            .filter(|kind| !doc.contains(&format!("`{kind}`")))
            .collect();
        assert!(
            missing.is_empty(),
            "docs/reference/findings.md does not name: {missing:?}"
        );
    }
}
