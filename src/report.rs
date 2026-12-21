//! `fp --json`: the overview and everything measured, as one JSON document.

use serde::Serialize;

use crate::graph::Graph;
use crate::measure::FileMetrics;
use crate::walk::Skipped;

/// Version of the JSON output's shape. Bump it when a field changes meaning or goes away.
pub const SCHEMA_VERSION: u32 = 4;

#[derive(Serialize)]
pub struct Report<'a> {
    pub schema_version: u32,
    /// The overview: what was measured, the findings in order of attention, the totals.
    #[serde(flatten)]
    pub overview: &'a crate::overview::Overview,
    pub files: &'a [FileMetrics],
    /// The dependency graph; `graph.files[i]` belongs to `files[i]`.
    pub graph: &'a Graph,
    /// Git history per file, same order, when the files are in a git repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<&'a [crate::history::FileHistory]>,
    pub skipped: &'a [Skipped],
    /// Whether the project runs strict type checking, per language it has code in.
    pub strict_typing: &'a crate::typing::Strictness,
    /// What the repository's test selection runs for a change to each file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<&'a crate::selection::Selection>,
}
