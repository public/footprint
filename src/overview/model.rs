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

/// Every kind of finding, for `fp check --findings`.
pub const KINDS: &[&str] = &[
    "read_heavy",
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
    "complex_test",
    "imports_function",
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
}
