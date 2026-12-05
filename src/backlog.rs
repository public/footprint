//! Refactoring issues from the overview: `fp backlog`.
//!
//! The files whose findings are best supported (observed in this repository's history or
//! agents' sessions, or strongly supported across repositories; never code-health notes)
//! become proposed issues, one per file, keyed by `fp:<path>` so a tracker can update the
//! issue rather than file it again, and close it once fp no longer flags the file.

use std::fmt::Write as _;

use serde::Serialize;

use crate::overview::{Finding, Overview, Purpose, Support};

/// One proposed issue.
#[derive(Clone, Debug, Serialize)]
pub struct Proposal {
    /// `fp:<path>`: stable across runs, for a tracker's external reference.
    pub key: String,
    pub path: String,
    pub title: String,
    /// Markdown: the findings with their support and actions, and when it is done.
    pub body: String,
    /// The finding kinds behind it.
    pub kinds: Vec<&'static str>,
}

/// A finding good enough to act on: observed or strongly supported, and about agents' work.
fn actionable(f: &Finding) -> bool {
    f.purpose != Purpose::Health && matches!(f.support, Support::Observed | Support::Strong)
}

/// Up to `max` proposals, files in the overview's order (strongest evidence first).
/// `relative` gives each path as the issue should name it (relative to the repository).
pub fn proposals(o: &Overview, max: usize, relative: &dyn Fn(&str) -> String) -> Vec<Proposal> {
    let mut paths: Vec<&str> = Vec::new();
    for f in o.findings.iter().filter(|f| actionable(f)) {
        if !paths.contains(&f.path.as_str()) {
            paths.push(&f.path);
        }
    }
    paths
        .into_iter()
        .take(max)
        .map(|path| {
            let all: Vec<&Finding> = o.findings.iter().filter(|f| f.path == path).collect();
            let act: Vec<&&Finding> = all.iter().filter(|f| actionable(f)).collect();
            let rel = relative(path);
            let mut body = String::new();
            let _ = writeln!(
                body,
                "fp flags `{rel}`: changing it costs agents more than it should. The findings, \
                 each with what it is about and how well that is supported \
                 (see footprint's README, \"What each finding is for\"):\n"
            );
            for f in &act {
                let _ = writeln!(
                    body,
                    "- **{}** ({}, {}): {}.\n  Suggested: {}.",
                    f.kind,
                    f.purpose.name(),
                    f.support.name(),
                    f.message,
                    f.action
                );
            }
            let notes: Vec<&&Finding> = all.iter().filter(|f| !actionable(f)).collect();
            if !notes.is_empty() {
                let _ = writeln!(body, "\nAlso noted, with weaker support:");
                for f in notes {
                    let _ = writeln!(body, "- {} ({}): {}.", f.kind, f.support.name(), f.message);
                }
            }
            let _ = writeln!(
                body,
                "\nDone when `fp show {rel}` no longer lists the findings above, or when they \
                 are judged not worth fixing (say why). The weekly backlog run updates this \
                 issue and closes it once fp stops flagging the file."
            );
            // The first action's lead, before any explanation after a colon.
            let first = act
                .first()
                .map_or("", |f| f.action.split(':').next().unwrap_or(&f.action));
            Proposal {
                key: format!("fp:{rel}"),
                path: rel.clone(),
                title: format!("Refactor {rel}: {first}"),
                body,
                kinds: act.iter().map(|f| f.kind).collect(),
            }
        })
        .collect()
}
