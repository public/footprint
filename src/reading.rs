//! What to read before changing files: fp's reading list, ordered by what agents actually
//! read when they made such changes.
//!
//! The list is what the changed files depend on and what depends on them. Measured on agent
//! sessions (`fp mine reads`), agents read about one listed file in ten; they read files
//! linked to several changed files, files that are both a dependency and a dependent, files
//! in the same package or directory and large files far more often, and files only two
//! edges away rarely. `rule` orders the list by that.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde::Serialize;

use crate::project::Project;

/// One file on a task's reading list, not changed by it.
#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    /// The file, as an index in the project's files.
    pub id: usize,
    /// Which task (index in a report's tasks), when mining.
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
    /// Whether the task read it, when mining.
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

/// Every file on the reading list for changing `edited` (file indexes in `p`; `rel` are the
/// files' paths relative to the repository root): what they depend on within `hops` edges,
/// and what depends on them directly, the changed files themselves left out.
pub fn candidates(
    p: &Project,
    rel: &[String],
    edited: &BTreeSet<usize>,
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
                id: c,
                task: 0,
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
                read: false,
            }
        })
        .collect()
}

/// A fixed score for a candidate, from the read rates `fp mine reads` measures per feature:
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

/// One file to read before a change, and why it is on the list.
#[derive(Clone, Debug, Serialize)]
pub struct ReadFirst {
    pub path: String,
    pub code_tokens: u64,
    pub why: String,
}

/// The files to read first before changing `edited`, best first, at most `limit`: the reading
/// list ordered by `rule`, without files only two edges away (agents seldom read them).
pub fn read_first(
    p: &Project,
    rel: &[String],
    edited: &BTreeSet<usize>,
    hops: usize,
    limit: usize,
) -> Vec<ReadFirst> {
    let mut list: Vec<Candidate> = candidates(p, rel, edited, hops)
        .into_iter()
        .filter(|c| !(c.hop == 2 && !c.dependent))
        .collect();
    list.sort_by(|a, b| {
        rule(b)
            .total_cmp(&rule(a))
            .then_with(|| a.path.cmp(&b.path))
    });
    list.into_iter()
        .take(limit)
        .map(|c| ReadFirst {
            path: p.files[c.id].path.clone(),
            code_tokens: c.tokens,
            why: why(&c, edited.len()),
        })
        .collect()
}

fn why(c: &Candidate, changed: usize) -> String {
    let mut parts = Vec::new();
    let what = if changed == 1 { "it" } else { "a changed file" };
    parts.push(match (c.hop, c.dependent) {
        (1, true) => format!("uses {what} and is used by {what}"),
        (1, false) => format!("used by {what}"),
        (_, true) => format!("uses {what}"),
        _ => format!("used by {what}, at two removes"),
    });
    if c.links > 1 {
        parts.push(format!("linked to {} changed files", c.links));
    }
    if c.same_dir {
        parts.push("same directory".into());
    } else if c.same_package {
        parts.push("same package".into());
    }
    if c.is_test {
        parts.push("a test".into());
    }
    parts.join("; ")
}
