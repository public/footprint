//! What the overview holds: findings, what was measured, and the totals.

use serde::Serialize;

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
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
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

/// A kind of finding's purpose and support, and the measurement behind the support.
pub fn basis(kind: &str) -> (Purpose, Support, &'static str) {
    match kind {
        "read_heavy" => (
            Purpose::Reading,
            Support::Observed,
            "what agents read in this repository",
        ),
        "wide_reach" => (
            Purpose::Reading,
            Support::Strong,
            "agents read within a change's dependencies and dependents, fp's reading list (44-92% of code reads per SWE-Gym repository, 95% on wicket); reach also predicts how far changes spread; on wicket a change cost more tokens the more dependencies and dependents its files had (+0.29, +0.26, beyond its size)",
        ),
        "unfocused_reads" => (
            Purpose::Reading,
            Support::Observed,
            "what agents read in this file when changing it, against the lines they changed",
        ),
        "module_co_change" => (
            Purpose::Spread,
            Support::Observed,
            "this repository's history; changes spanning more modules cost agents more turns and more reading after the first edit (wicket, beyond files and edits)",
        ),
        "over_selection" => (
            Purpose::Testing,
            Support::Moderate,
            "the repository's test selection as fp models it from its CI (it agreed with wicket's own selection on 150 of 150 files), against the tests a change can affect by fp's static graph: imports, #[path] modules, cfg gates, include_str! and the like, impl blocks through their module, crate roots through their crate's users, build scripts; it doesn't see files read at run time or other packages' binaries a test runs, so check before restructuring",
        ),
        "split_point" => (
            Purpose::Reading,
            Support::Observed,
            "this repository's history at function level: groups of functions never changed in the same commit",
        ),
        "two_way" => (
            Purpose::Reading,
            Support::Moderate,
            "agents read two-way neighbours of a changed file more often than its direct dependencies (9 of 11 SWE-Gym repositories, typically 2-4 times; wicket 3.7 times); on wicket a change cost more tokens the more two-way neighbours its files had (+0.28, beyond its size)",
        ),
        "large" => (
            Purpose::Reading,
            Support::Weak,
            "tasks changing larger files took more turns and tokens beyond the task's and repository's size (SWE-rebench Python tasks, not shown in other languages); agents read more of the file but not more in total (10 public repositories)",
        ),
        "inline_tests" => (
            Purpose::Reading,
            Support::NotShown,
            "inline test size didn't predict agents' cost; test code went with less rework",
        ),
        "imports_function" => (
            Purpose::Reading,
            Support::NotShown,
            "imported names didn't predict agents' cost",
        ),
        "co_change" => (
            Purpose::Spread,
            Support::Observed,
            "this repository's history; changes spanning more modules cost agents more turns (+0.26) and more reading after the first edit (+0.22) on wicket, beyond files and edits; more files in one module didn't",
        ),
        "ripple" => (
            Purpose::Spread,
            Support::Observed,
            "this repository's history",
        ),
        "hub" => (
            Purpose::Spread,
            Support::NotShown,
            "dependents didn't predict change spread or SWE-Gym agents' cost; on wicket alone a change cost more tokens the more dependents its files had (+0.26, beyond its size)",
        ),
        "cycle" => (
            Purpose::Spread,
            Support::NotShown,
            "cycle size didn't predict agents' cost consistently",
        ),
        "churn" => (
            Purpose::Rework,
            Support::Observed,
            "this repository's history",
        ),
        "untested" => (
            Purpose::Rework,
            Support::Weak,
            "files with more test code were fixed later less often (wicket)",
        ),
        "complex_function" => (
            Purpose::Reading,
            Support::Weak,
            "tasks changing functions with more branches for their length took more turns and tokens, beyond the functions' length and the task's and repository's size (SWE-rebench, 243 tasks; within noise in the Python ones); and on wicket such changes were more often fixed later by a bug fix (+0.21, beyond the change's size); cognitive complexity and exit points didn't predict cost once length was held; in Beads, the changed functions' cognitive complexity predicted later fixes (+0.14 beyond the change's size and date, note 20), in the craft workspaces barely",
        ),
        "paired_state" => (
            Purpose::Rework,
            Support::Moderate,
            "in five agent-built Rust workspaces, changes to files with more paired operations were fixed later more often (+0.12 beyond the change's code files, lines and date; 2,220 merged pull requests, research note 19) and closed unmerged more often (+0.06); on SWE-bench, guarded pairs went with agents failing (note 14); in Beads +0.04 and bun -0.04 (notes 20, 21): pooled, too mixed to decide fp plan's or fp review's verdicts (priors.toml)",
        ),
        "swallowed_errors" => (
            Purpose::Rework,
            Support::Moderate,
            "changes to files that discard errors were fixed later more often: Beads +0.16 beyond the change's size and date (835 merged pull requests, note 20), the craft workspaces +0.06 (note 19); in bun they drew more review-bot findings (+0.10, note 21)",
        ),
        "config_gates" => (
            Purpose::Rework,
            Support::Moderate,
            "changes to files with more configuration or feature gates were fixed later more often: Beads +0.18 beyond the change's size and date (note 20), the craft workspaces +0.05 (note 19); in bun they drew more review-bot findings (+0.07, note 21)",
        ),
        "external_io" => (
            Purpose::Rework,
            Support::Moderate,
            "changes to files with more calls to databases, processes, the network or files were fixed later more often in Beads (+0.14 beyond the change's size and date, note 20) but not in the craft workspaces or bun (+0.01 each, notes 19 and 21); pooled, too mixed to decide fp plan's or fp review's verdicts (priors.toml)",
        ),
        "wide_change" => (
            Purpose::Rework,
            Support::Strong,
            "a change touching more code files fails and is fixed more often: SWE-bench agents fail 42% of one-file fixes, 72% of two-file and 85% of three-or-more, also with lines held (note 18); later fixes and review findings follow code files in the craft workspaces, Beads and bun (notes 19-21) and AIDev's review rounds (note 18); the packages a change spans add nothing once its files are held; per line, larger changes cost less, so the advice is to know the files a change needs, not to split it",
        ),
        _ => (Purpose::Health, Support::Fact, "a fact about the code"),
    }
}

/// Every kind of finding, for `fp check --findings`.
pub const KINDS: &[&str] = &[
    "read_heavy",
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
}

#[derive(Clone, Debug, Serialize)]
pub struct Overview {
    pub repo: String,
    pub measured: Measured,
    pub overall: Overall,
    /// Every finding, files in order of attention (strongest evidence first).
    pub findings: Vec<Finding>,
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
            let (_, support, why) = basis(kind);
            // Only undeclared is a plain fact; every other kind has its own entry.
            assert_eq!(support == Support::Fact, *kind == "undeclared", "{kind}");
            assert!(!why.is_empty(), "{kind}");
        }
        assert_eq!(basis("wide_reach").0, Purpose::Reading);
        assert_eq!(basis("complex_function").1, Support::Weak);
    }
}
