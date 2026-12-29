//! Where a file's functions change separately: split points from history at function level.
//!
//! For a file that is large and often changed, each commit's changed lines are mapped to the
//! functions holding them, in the file as that commit left it (parsed again, so line numbers
//! are right for each commit). Functions changed in the same commit are joined; what stays
//! apart are groups of functions that have never changed together in the history read. Two
//! or more such groups, each changed several times, mark where the file could be split
//! without a change needing both sides. Commits touching more than half of the file's
//! functions (a rename, a reformat) say nothing about which parts belong together and are
//! left out.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;

use serde::Serialize;

use crate::lang::Language;
use crate::measure::FileMetrics;

/// A file's groups of functions that change apart, largest first.
#[derive(Clone, Debug, Serialize)]
pub struct Split {
    pub commits: usize,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Group {
    /// The functions, by name, most changed first.
    pub functions: Vec<String>,
    /// Commits that changed one of them.
    pub commits: usize,
}

/// The most commits read per file.
const MAX_COMMITS: usize = 100;

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let out = crate::diff_text::command(repo).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The new-side lines in a `-U0` hunk whose header is `rest`, after `@@ -`.
fn lines_in_hunk(rest: &str) -> Vec<usize> {
    // `@@ -a,b +c,d @@`: new side c, count d.
    let new = rest.split_whitespace().nth(1).unwrap_or("");
    let new = new.trim_start_matches('+');
    let (start, count) = new.split_once(',').unwrap_or((new, "1"));
    let (Ok(start), Ok(count)) = (start.parse::<usize>(), count.parse::<usize>()) else {
        return Vec::new();
    };
    if count == 0 {
        vec![start.max(1)]
    } else {
        let end = start.saturating_add(count - 1);
        (start..=end).collect()
    }
}

/// Each commit (newest first) that changed `rel` in the history `log_args` select, with the
/// new-side lines it changed (a pure deletion: the line after it).
pub(crate) fn commits_changing(
    repo: &Path,
    rel: &str,
    log_args: &[String],
) -> Vec<(String, Vec<usize>)> {
    let mut args: Vec<String> = ["log", "--no-merges", "-U0", "--format=%x1e%H"]
        .map(str::to_owned)
        .to_vec();
    args.extend(crate::diff_text::AS_GIT_MAKES_IT.map(str::to_owned));
    args.push(format!("-n{MAX_COMMITS}"));
    args.extend(log_args.iter().cloned());
    args.push("--".into());
    args.push(rel.into());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(text) = git(repo, &refs) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for chunk in text.split('\x1e').filter(|c| !c.trim().is_empty()) {
        let mut lines = chunk.lines();
        let Some(sha) = lines.next().map(str::trim) else {
            continue;
        };
        let mut changed = Vec::new();
        for l in lines {
            if let Some(rest) = l.strip_prefix("@@ -") {
                changed.extend(lines_in_hunk(rest));
            }
        }
        if !changed.is_empty() {
            out.push((sha.to_owned(), changed));
        }
    }
    out
}

/// The code functions (not tests) of `rel` as `commit` left it: (start, end, name), closures
/// folded into the function around them. Cached under `~/.cache/footprint/spans/` by the
/// file's blob id, since a version's functions never change: only new versions are parsed.
fn spans_at(repo: &Path, commit: &str, rel: &str) -> Option<Vec<(usize, usize, String)>> {
    let path = Path::new(rel);
    let (language, grammar) = Language::of(path)?;
    let blob = git(repo, &["rev-parse", &format!("{commit}:{rel}")])?;
    let blob = blob.trim();
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .map(|c| {
            c.join("footprint/spans")
                .join(format!("{blob}.{}", language.name()))
        });
    if let Some(text) = cache.as_ref().and_then(|c| std::fs::read_to_string(c).ok()) {
        return Some(
            text.lines()
                .filter_map(|l| {
                    let mut p = l.splitn(3, ' ');
                    Some((
                        p.next()?.parse().ok()?,
                        p.next()?.parse().ok()?,
                        p.next()?.to_owned(),
                    ))
                })
                .collect(),
        );
    }
    let code = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "blob", blob])
        .output()
        .ok()?;
    if !code.status.success() {
        return None;
    }
    let m = crate::measure::measure_source(path, language, grammar, &code.stdout).ok()?;
    let spans: Vec<(usize, usize, String)> = m
        .functions
        .iter()
        .filter(|f| !f.is_test)
        .map(|f| (f.start_line, f.end_line, f.name.clone()))
        .collect();
    if let Some(c) = &cache
        && let Some(dir) = c.parent()
        && std::fs::create_dir_all(dir).is_ok()
    {
        let text: String = spans
            .iter()
            .map(|(a, b, n)| format!("{a} {b} {n}\n"))
            .collect();
        let tmp = c.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, c);
        }
    }
    Some(spans)
}

/// The function names (not tests) holding `lines` in `rel` as `commit` left it, and how many
/// named functions it has.
fn functions_at(
    repo: &Path,
    commit: &str,
    rel: &str,
    lines: &[usize],
) -> Option<(Vec<String>, usize)> {
    let spans = spans_at(repo, commit, rel)?;
    let mut names: Vec<String> = Vec::new();
    for &l in lines {
        // The innermost function holding the line; a closure belongs to the function around it.
        if let Some((_, _, name)) = spans
            .iter()
            .filter(|(a, b, _)| l >= *a && l <= *b)
            .min_by_key(|(a, b, _)| b - a)
        {
            let name = name.split(".<anonymous>").next().unwrap_or(name).to_owned();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    let total = spans
        .iter()
        .filter(|(_, _, n)| !n.contains(".<anonymous>"))
        .count();
    Some((names, total))
}

/// The split of `file` (`rel`, its path in `repo`), when its history shows two or more groups
/// of functions that never changed together, each changed in at least `min_commits` commits.
///
/// Only functions in `live` (the file's code functions now) are named: history holds functions
/// since deleted or renamed, which a change to the file today can't touch.
pub fn split(
    repo: &Path,
    rel: &str,
    log_args: &[String],
    min_commits: usize,
    live: &std::collections::HashSet<String>,
) -> Option<Split> {
    let mut parent: HashMap<String, String> = HashMap::new();
    fn find(parent: &mut HashMap<String, String>, x: &str) -> String {
        let mut root = x.to_owned();
        while let Some(p) = parent.get(&root) {
            if *p == root {
                break;
            }
            root = p.clone();
        }
        parent.insert(x.to_owned(), root.clone());
        root
    }
    let mut changes: BTreeMap<String, usize> = BTreeMap::new();
    let mut per_commit: Vec<Vec<String>> = Vec::new();
    for (sha, lines) in commits_changing(repo, rel, log_args) {
        let Some((names, total)) = functions_at(repo, &sha, rel, &lines) else {
            continue;
        };
        // A sweeping commit says nothing about which parts belong together.
        if names.is_empty() || (total > 2 && names.len() * 2 > total) {
            continue;
        }
        let names: Vec<String> = names.into_iter().filter(|n| live.contains(n)).collect();
        if names.is_empty() {
            continue;
        }
        for n in &names {
            *changes.entry(n.clone()).or_default() += 1;
            parent.entry(n.clone()).or_insert_with(|| n.clone());
        }
        for w in names.windows(2) {
            let (a, b) = (find(&mut parent, &w[0]), find(&mut parent, &w[1]));
            if a != b {
                parent.insert(a, b);
            }
        }
        per_commit.push(names);
    }
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in changes.keys() {
        let root = find(&mut parent, n);
        groups.entry(root).or_default().push(n.clone());
    }
    let mut out: Vec<Group> = groups
        .into_values()
        .map(|mut functions| {
            functions.sort_by(|a, b| changes[b].cmp(&changes[a]).then(a.cmp(b)));
            let commits = per_commit
                .iter()
                .filter(|c| c.iter().any(|n| functions.contains(n)))
                .count();
            Group { functions, commits }
        })
        .filter(|g| g.commits >= min_commits)
        .collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.commits));
    let commits = per_commit.len();
    (out.len() >= 2).then_some(Split {
        commits,
        groups: out,
    })
}

/// The names of `file`'s code functions as it is now, closures folded into their function.
fn live_functions(file: &FileMetrics) -> std::collections::HashSet<String> {
    file.functions
        .iter()
        .filter(|f| !f.is_test)
        .map(|f| {
            f.name
                .split(".<anonymous>")
                .next()
                .unwrap_or(&f.name)
                .to_owned()
        })
        .collect()
}

/// Splits for the files worth reading at function level: code files of at least
/// `min_tokens` code tokens changed in at least `min_changes` commits, the `limit` most
/// changed. `rel` gives each file's path in `repo`.
#[allow(clippy::too_many_arguments)]
pub fn splits(
    repo: &Path,
    files: &[FileMetrics],
    changes: &[u32],
    rel: &(dyn Fn(&str) -> Option<String> + Sync),
    log_args: &[String],
    min_tokens: u64,
    min_changes: u32,
    limit: usize,
) -> Vec<Option<Split>> {
    let mut candidates: Vec<usize> = (0..files.len())
        .filter(|&i| {
            !files[i].is_test && files[i].code_tokens >= min_tokens && changes[i] >= min_changes
        })
        .collect();
    candidates.sort_by(|&a, &b| changes[b].cmp(&changes[a]));
    candidates.truncate(limit);
    let mut out = vec![None; files.len()];
    let found: Vec<(usize, Option<Split>)> = {
        use rayon::prelude::*;
        candidates
            .par_iter()
            .map(|&i| {
                let live = live_functions(&files[i]);
                let s = rel(&files[i].path).and_then(|r| split(repo, &r, log_args, 3, &live));
                (i, s)
            })
            .collect()
    };
    for (i, s) in found {
        out[i] = s;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_settings_do_not_move_the_lines_a_commit_changed() {
        let repo = crate::diff_text::scratch::Repo::new("splits");
        repo.unusual_settings();
        let got = commits_changing(repo.path(), "a.py", &["HEAD".to_owned()]);
        assert_eq!(got[0].1, [2, 8, 9]);
    }

    #[test]
    fn hunk_lines_near_the_top_of_the_number_range_do_not_overflow() {
        let big = usize::MAX;
        assert_eq!(lines_in_hunk(&format!("1,1 +{big},1 @@")), [big]);
    }
}
