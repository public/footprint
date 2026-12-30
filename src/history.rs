//! What a file's git history says about changing it: how often it changes, which files
//! change with it, and whether changing it makes the files that depend on it change too.
//!
//! The research notes (docs/research/01-agent-cost-of-code.md) name co-change as the
//! best-replicated signal that isn't size. Computed from `mine::git` records, keeping only
//! commits that stand for one change (no merges, no sweeping commits, no bots), with each
//! old path mapped to the file's current name through the renames that followed.

use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use serde::Serialize;

use crate::graph::Graph;
use crate::measure::FileMetrics;
use crate::mine::git::{CommitRecord, looks_like_bot};

/// Co-changes below this count are coincidence, not coupling.
pub const MIN_SUPPORT: u32 = 2;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FileHistory {
    /// Commits that changed it.
    pub changes: u32,
    /// Files that changed with it in at least `MIN_SUPPORT` commits.
    pub co_changed: u32,
    /// Of those, the ones in another module.
    pub co_changed_across_modules: u32,
    /// Code files it changed with (at least `MIN_SUPPORT` commits, both code) with no path
    /// between the two in the dependency graph, either way: coupling an agent can't find by
    /// following imports. Its strongest such partner, (file index, commits together).
    pub hidden_co_changed: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden_partner: Option<(usize, u32)>,
    /// Of the commits that changed it, the share that also changed a file depending on it.
    /// `None` when nothing depends on it or it never changed.
    pub ripple: Option<f64>,
    /// The code files (not tests) it changed with most often (at least `MIN_SUPPORT` commits),
    /// most first, at most 5: (file index, commits together, in another module).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub partners: Vec<(usize, u32, bool)>,
    /// Distinct authors of the commits that changed it: the commit author and every
    /// Co-authored-by trailer in the message's trailer block, by email case-insensitively;
    /// bots left out. Where agents commit under one person's name with no trailer, this is
    /// about 1 and says nothing.
    pub authors: u32,
    /// Days from its first change, and from its last, to the newest commit in the history.
    /// `None` when it never changed.
    pub age_days: Option<f64>,
    pub idle_days: Option<f64>,
    /// How scattered the files it changes with are: the entropy, in bits, of how its
    /// co-changes (at least `MIN_SUPPORT` commits each) spread over its partners. 0 for one
    /// partner, higher the more partners share them evenly; `None` without partners.
    pub co_change_entropy: Option<f64>,
}

/// History for each of `files` (same order), from `commits` (newest first, as `git log`
/// gives them) of the repository at `repo`. A `..` through a link is read as the kernel reads
/// it.
pub fn analyse(
    files: &[FileMetrics],
    graph: &Graph,
    repo: &Path,
    commits: &[CommitRecord],
) -> Vec<FileHistory> {
    let repo = resolved(repo);
    let repo = std::path::absolute(&repo).unwrap_or(repo);
    let repo = crate::resolve::normalise(&repo);
    let id_of: HashMap<String, usize> = files
        .iter()
        .enumerate()
        .filter_map(|(id, f)| {
            let abs = resolved(Path::new(&f.path));
            let abs = crate::resolve::normalise(&std::path::absolute(abs).ok()?);
            let rel = abs.strip_prefix(&repo).ok()?.to_string_lossy().into_owned();
            Some((rel, id))
        })
        .collect();

    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); files.len()];
    for (from, g) in graph.files.iter().enumerate() {
        for &to in &g.dependencies {
            dependents[to].push(from);
        }
    }
    let mut out = vec![FileHistory::default(); files.len()];
    let mut pairs: HashMap<(usize, usize), u32> = HashMap::new();
    let mut module_of: HashMap<usize, String> = HashMap::new();
    let mut rippled = vec![0u32; files.len()];
    let mut authors: Vec<std::collections::HashSet<String>> =
        vec![std::collections::HashSet::new(); files.len()];
    let mut first: Vec<Option<i64>> = vec![None; files.len()];
    let mut last: Vec<Option<i64>> = vec![None; files.len()];
    let newest = commits.iter().map(|c| c.time).max().unwrap_or(0);
    // An old path's current name, learned from renames as history is read backwards.
    let mut renamed: HashMap<String, String> = HashMap::new();
    let current = |renamed: &HashMap<String, String>, path: &str| -> String {
        let mut p = path.to_owned();
        for _ in 0..64 {
            match renamed.get(&p) {
                Some(next) if *next != p => p = next.clone(),
                _ => break,
            }
        }
        p
    };

    for commit in commits {
        let counts = commit.skipped.is_none() && !commit.bot;
        let mut ids: Vec<usize> = Vec::new();
        for change in &commit.files {
            let now = current(&renamed, &change.path);
            if let Some(&id) = id_of.get(&now) {
                ids.push(id);
                module_of.entry(id).or_insert_with(|| change.module.clone());
            }
            if let Some(old) = &change.renamed_from {
                renamed.insert(old.clone(), now);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        for &id in &ids {
            first[id] = Some(first[id].map_or(commit.time, |t| t.min(commit.time)));
            last[id] = Some(last[id].map_or(commit.time, |t| t.max(commit.time)));
        }
        if !counts {
            continue;
        }
        for &id in &ids {
            authors[id].insert(commit.author.to_lowercase());
            for coauthor in &commit.co_authors {
                if !looks_like_bot(coauthor) {
                    authors[id].insert(coauthor.to_lowercase());
                }
            }
        }
        for (i, &a) in ids.iter().enumerate() {
            out[a].changes += 1;
            for &b in &ids[i + 1..] {
                *pairs.entry((a, b)).or_default() += 1;
            }
            if dependents[a].iter().any(|d| ids.binary_search(d).is_ok()) {
                rippled[a] += 1;
            }
        }
    }

    let mut spread: Vec<Vec<u32>> = vec![Vec::new(); files.len()];
    // Each file's reach over the dependency graph at any distance, computed when needed.
    let mut reach: HashMap<usize, std::collections::HashSet<usize>> = HashMap::new();
    let mut reaches = |from: usize, to: usize| -> bool {
        reach
            .entry(from)
            .or_insert_with(|| {
                let mut seen = std::collections::HashSet::new();
                let mut stack = vec![from];
                while let Some(f) = stack.pop() {
                    for &d in &graph.files[f].dependencies {
                        if seen.insert(d) {
                            stack.push(d);
                        }
                    }
                }
                seen
            })
            .contains(&to)
    };
    for (&(a, b), &n) in &pairs {
        if n < MIN_SUPPORT {
            continue;
        }
        spread[a].push(n);
        spread[b].push(n);
        if !files[a].is_test && !files[b].is_test && !reaches(a, b) && !reaches(b, a) {
            for (id, other) in [(a, b), (b, a)] {
                out[id].hidden_co_changed += 1;
                if out[id]
                    .hidden_partner
                    .is_none_or(|(p, m)| n > m || (n == m && other < p))
                {
                    out[id].hidden_partner = Some((other, n));
                }
            }
        }
        let across = module_of.get(&a) != module_of.get(&b);
        for (id, other) in [(a, b), (b, a)] {
            out[id].co_changed += 1;
            out[id].co_changed_across_modules += u32::from(across);
            // Partners are code: changing with its tests is how a file should change.
            if !files[other].is_test {
                out[id].partners.push((other, n, across));
            }
        }
    }
    for h in &mut out {
        h.partners.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
        h.partners.truncate(5);
    }
    let day = 86_400.0;
    for (id, h) in out.iter_mut().enumerate() {
        h.authors = authors[id].len() as u32;
        h.age_days = first[id].map(|t| (newest - t) as f64 / day);
        h.idle_days = last[id].map(|t| (newest - t) as f64 / day);
        h.co_change_entropy = entropy(&spread[id]);
        let has_dependents = graph.files[id].afferent > 0;
        h.ripple = (has_dependents && h.changes > 0)
            .then(|| f64::from(rippled[id]) / f64::from(h.changes));
    }
    out
}

/// The Shannon entropy, in bits, of counts as a distribution; `None` for no counts.
fn entropy(counts: &[u32]) -> Option<f64> {
    let total: u32 = counts.iter().sum();
    if total == 0 {
        return None;
    }
    // Sort before summing: the terms are a multiset, but their sum in floating point
    // depends on the order, and `counts` is built by walking a `HashMap`.
    let mut sorted: Vec<u32> = counts.iter().copied().filter(|&n| n > 0).collect();
    sorted.sort_unstable();
    Some(
        sorted
            .iter()
            .map(|&n| {
                let p = f64::from(n) / f64::from(total);
                -p * p.log2()
            })
            .sum::<f64>(),
    )
}

/// Whether HEAD is an unborn branch, using an existing `git rev-parse --verify -q HEAD` answer.
/// A symbolic HEAD with a missing target is unborn; a malformed or unreadable ref is an error.
pub fn unborn_head(repo: &Path, head: &std::process::Output) -> anyhow::Result<bool> {
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
    };
    if head.status.success() {
        return Ok(false);
    }
    if head.status.code() == Some(1) {
        let symbolic = run(&["symbolic-ref", "-q", "HEAD"])?;
        if symbolic.status.success() {
            let name = String::from_utf8(symbolic.stdout)?;
            let target = run(&["show-ref", "--verify", "--quiet", name.trim()])?;
            if target.status.code() == Some(1) {
                return Ok(true);
            }
        }
    }
    let error = String::from_utf8_lossy(&head.stderr);
    let error = error.trim();
    anyhow::bail!(
        "git rev-parse HEAD failed: {}",
        if error.is_empty() {
            "the branch reference is invalid or unreadable"
        } else {
            error
        }
    )
}

/// Check HEAD for a branch with no commits; other git failures remain errors.
pub fn probe_unborn_head(repo: &Path) -> anyhow::Result<bool> {
    let head = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--verify", "-q", "HEAD"])
        .output()?;
    unborn_head(repo, &head)
}

/// The repository a path is in: the nearest directory at or above it with a `.git`.
///
/// The path is taken as the kernel takes it (see [`spelled`]): `a/../b` is `b` of the directory
/// above `a`, not a way up from `a/..`.
pub fn repo_of(path: &Path) -> Option<std::path::PathBuf> {
    let abs = spelled(path);
    abs.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The bare repository git finds for `path`, if that is what it finds. Such a repository has no
/// work tree, and no `.git` for `repo_of` to see: climbing from it reaches any repository around.
///
/// git may give no answer: under `safe.bareRepository=explicit` it finds no bare repository by
/// itself. Then each directory from the real path of `path` upwards is named to it as the git
/// directory, up to the first it accepts. One with a `.git` entry ends the climb too: what is
/// there belongs to that repository, which git refused for another reason (another owner, say),
/// and none further out may answer for it.
pub fn bare_repo(path: &Path) -> Option<std::path::PathBuf> {
    if let Some(answer) = bare_answer("-C", path) {
        return answer;
    }
    for dir in path.canonicalize().ok()?.ancestors() {
        if let Some(answer) = bare_answer("--git-dir", dir) {
            return answer;
        }
        if dir.join(".git").symlink_metadata().is_ok() {
            break;
        }
    }
    None
}

/// What git says of `path`, named to it by `how`: `None` when it says nothing, else the git
/// directory if the repository is bare.
fn bare_answer(how: &str, path: &Path) -> Option<Option<std::path::PathBuf>> {
    let out = std::process::Command::new("git")
        .arg(how)
        .arg(path)
        .args(["rev-parse", "--is-bare-repository", "--absolute-git-dir"])
        // With any of these it would answer for another repository than the path's.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(out.stdout.strip_prefix(b"true\n").map(|dir| {
        let dir = dir.strip_suffix(b"\n").unwrap_or(dir);
        std::path::PathBuf::from(std::ffi::OsStr::from_bytes(dir))
    }))
}

/// `path` made absolute, with each `..` resolved the way the kernel does: after the link it
/// follows, not by cutting a name off the text. Without a `..` the path stays as it is spelled.
/// With one, the text without it (`/a/b/../c` as `/a/c`) if that names the same directory, else
/// the real path. A path that doesn't exist is cut as text.
pub fn spelled(path: &Path) -> std::path::PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if !abs
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return abs;
    }
    let text = crate::resolve::normalise(&abs);
    match abs.canonicalize() {
        Ok(real) if text.canonicalize().ok().as_ref() != Some(&real) => real,
        _ => text,
    }
}

/// A root as the run should hold it: the path as given, unless it has a `..` that the kernel
/// reads differently from the text (a link in the way; see [`spelled`]), then the real path. The
/// walk, the settings and the searches cut `..` out of the text, so a root like `link/..` would
/// be measured at one place and its settings read from another.
pub fn resolved(path: &Path) -> std::path::PathBuf {
    let has_dotdot = path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir));
    if !has_dotdot {
        return path.to_path_buf();
    }
    let text = std::path::absolute(path)
        .map(|p| crate::resolve::normalise(&p))
        .unwrap_or_else(|_| path.to_path_buf());
    let kernel = spelled(path);
    if kernel == text {
        path.to_path_buf()
    } else {
        kernel
    }
}

/// The root of the work tree git itself uses for `path`, for reading what has paths from the
/// root. `path` as given at that root, in a bare repository (which has no work tree) and outside
/// any repository. From below the root it is spelled as `path` spells it where that leads there
/// (the activity database holds paths as they were used, links and all), else as git does: a
/// link into another repository's subdirectory names no spelling of its root.
pub fn whole_repo(path: &Path) -> std::path::PathBuf {
    let given = path.to_path_buf();
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--show-toplevel"])
        .output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else {
        return given;
    };
    let top = out.stdout.strip_suffix(b"\n").unwrap_or(&out.stdout);
    let top = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(top));
    let Ok(real) = top.canonicalize() else {
        return given;
    };
    let is_root = |p: &Path| p.canonicalize().is_ok_and(|c| c == real);
    if is_root(path) {
        return given;
    }
    std::path::absolute(path)
        .ok()
        .map(|p| crate::resolve::normalise(&p))
        .and_then(|p| p.ancestors().find(|a| is_root(a)).map(Path::to_path_buf))
        .unwrap_or(top)
}

/// Two modules (manifest directories) that change together.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModulePair {
    pub a: String,
    pub b: String,
    /// Commits changing code in both.
    pub together: u32,
    /// Commits changing code in each.
    pub a_changes: u32,
    pub b_changes: u32,
}

/// Pairs of modules whose code changed together in at least `min_together` commits, covering
/// at least half of the less changed one's commits; most overlapping first, at most `limit`.
/// Merges, sweeping commits and bots' commits are left out, as for files.
pub fn module_pairs(commits: &[CommitRecord], min_together: u32, limit: usize) -> Vec<ModulePair> {
    let mut changes: HashMap<String, u32> = HashMap::new();
    let mut pairs: HashMap<(String, String), u32> = HashMap::new();
    for c in commits.iter().filter(|c| c.skipped.is_none() && !c.bot) {
        let mut mods: Vec<&str> = c
            .files
            .iter()
            .filter(|f| f.language.is_some() && f.module != ".")
            .map(|f| f.module.as_str())
            .collect();
        mods.sort_unstable();
        mods.dedup();
        for (i, a) in mods.iter().enumerate() {
            *changes.entry((*a).to_owned()).or_default() += 1;
            for b in &mods[i + 1..] {
                *pairs.entry(((*a).to_owned(), (*b).to_owned())).or_default() += 1;
            }
        }
    }
    let mut out: Vec<ModulePair> = pairs
        .into_iter()
        .filter(|(_, n)| *n >= min_together)
        .map(|((a, b), together)| ModulePair {
            a_changes: changes[&a],
            b_changes: changes[&b],
            a,
            b,
            together,
        })
        .filter(|p| p.together * 2 >= p.a_changes.min(p.b_changes))
        .collect();
    let share = |p: &ModulePair| f64::from(p.together) / f64::from(p.a_changes.min(p.b_changes));
    out.sort_by(|x, y| {
        share(y)
            .total_cmp(&share(x))
            .then(y.together.cmp(&x.together))
            .then(x.a.cmp(&y.a))
    });
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_dotdot_after_a_link_goes_up_from_where_the_link_leads() {
        let base = std::env::temp_dir().join(format!("fp-spelled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for d in ["a/.git", "b/.git", "b/sub", "c/plain"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        // `a/link` leads into `b/sub`: `a/link/..` is `b`, not `a`.
        std::os::unix::fs::symlink(base.join("b/sub"), base.join("a/link")).unwrap();
        let base = base.canonicalize().unwrap();
        assert_eq!(repo_of(&base.join("a/link/..")), Some(base.join("b")));
        // Without a link in the way the text is cut, and stays as spelled.
        assert_eq!(spelled(&base.join("a/x/../y")), base.join("a/y"));
        assert_eq!(repo_of(&base.join("c/plain/../plain")), None);
        assert_eq!(repo_of(&base.join("b/sub/../sub")), Some(base.join("b")));
        let _ = std::fs::remove_dir_all(&base);
    }

    use super::{entropy, repo_of, spelled};

    #[test]
    fn entropy_does_not_depend_on_order() {
        // The naive sum over these counts differs in the last bit when reversed.
        let counts = [7, 20, 23];
        let forward = entropy(&counts).unwrap();
        let mut reversed = counts;
        reversed.reverse();
        assert_eq!(forward.to_bits(), entropy(&reversed).unwrap().to_bits());
        assert_eq!(forward.to_bits(), entropy(&[23, 7, 20]).unwrap().to_bits());
        assert_eq!(entropy(&[]), None);
        assert_eq!(entropy(&[0, 0]), None);
    }
}
