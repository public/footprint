//! `fp review`: before committing, whether the change wants refactoring first. It measures
//! each changed file before and after and reports what the change added: discarded errors,
//! functions pushed among the repository's most branching, paired operations (these decide the
//! verdict), and new I/O and configuration gates, how many code files it spans and the usual
//! partners it leaves out (notes). A finding whose confident strength is for a purpose
//! `[decide]` doesn't list costs one line, as in `fp plan`, and never the verdict. Advice
//! only: it never fails.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::hazards::Spot;
use crate::measure::{FileMetrics, operation_pairs};
use crate::project::Project;
use crate::testcode::TestRules;

/// What to compare.
#[derive(Clone, Debug)]
pub enum Against {
    /// The working tree (and untracked files) against the commit it shares with this base
    /// (`git merge-base <base> HEAD`).
    WorkingTree(String),
    /// The index against HEAD: what `git commit` would record.
    Staged,
}

/// One thing the change added.
#[derive(Clone, Debug, Serialize)]
pub struct Added {
    pub kind: &'static str,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub text: String,
    /// Whether it decides the verdict (otherwise a note).
    pub decides: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Review {
    pub files: Vec<String>,
    /// Changed paths fp doesn't measure (docs, scripts, data), named once rather than dropped.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_measured: Vec<String>,
    pub code_files: usize,
    pub verdict: &'static str,
    pub added: Vec<Added>,
    /// What the findings the change brings whose strength only advises cost here, strongest
    /// first (`fp plan`'s cost line, for the same reason).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cost: Vec<crate::plan::Cost>,
    /// What the findings the change brings add up to in agent turns, for reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_turns: Option<crate::priors::ExpectedTurns>,
    /// Files that changed with a changed file in at least half its changes, left out here. In the
    /// data always; the text names them only with `all`.
    pub missing_partners: Vec<(String, String, f64)>,
    /// Why the repository's committed calibration may no longer describe it, if so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_calibration: Option<String>,
    /// Project guidance blocks fired by the change's paths or added lines, in configuration
    /// order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<crate::guidance::Fired>,
    /// Changed code files whose clean result fp can't vouch for, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unvouched: Vec<Unvouched>,
    /// What the change did to duplication and dead code (`crate::change`): in the JSON only, and
    /// only when it could be measured (the reason is said on stderr otherwise).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_measures: Option<crate::change::Change>,
}

/// A changed code file whose clean result fp can't vouch for: fp couldn't read all of it, or a
/// finding that decides here was never measured in its language (and the repository isn't
/// calibrated for it), so finding nothing says less than it seems to.
#[derive(Clone, Debug, Serialize)]
pub struct Unvouched {
    pub file: String,
    pub language: &'static str,
    /// fp couldn't measure it at all.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unmeasured: bool,
    /// The first line its parser found a syntax error at: past it, checks may miss things.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<usize>,
    /// Findings fp review's checks decide on here that no later-fix study measured in its
    /// language, with no calibration for them here (`priors::unstudied_in`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unstudied: Vec<&'static str>,
}

/// The findings fp review's checks may decide on: what a clean result in a file says it hasn't.
const DECIDING_CHECKS: &[&str] = &["swallowed_errors", "complex_function", "paired_state"];

pub(crate) fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.quotePath=false"])
        .args(args)
        .output()
        .context("running git")?;
    if !out.status.success() {
        anyhow::bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

/// A changed path (relative to the repository), and its contents before and after (`None`:
/// it didn't exist then).
type Change = (String, Option<Vec<u8>>, Option<Vec<u8>>);

/// The changed paths and their contents before and after.
fn changes(repo: &Path, against: &Against) -> Result<Vec<Change>> {
    let (base, names) = match against {
        Against::Staged => (
            "HEAD".to_owned(),
            crate::gitpath::nul_paths(&git(
                repo,
                &[
                    "diff",
                    "--cached",
                    "--name-only",
                    "-z",
                    "--no-renames",
                    "HEAD",
                ],
            )?),
        ),
        Against::WorkingTree(base) => {
            let mut n = crate::gitpath::nul_paths(&git(
                repo,
                &["diff", "--name-only", "-z", "--no-renames", base],
            )?);
            n.extend(crate::gitpath::nul_paths(&git(
                repo,
                &["ls-files", "-z", "--others", "--exclude-standard"],
            )?));
            (base.clone(), n)
        }
    };
    let names: BTreeSet<String> = names.into_iter().filter(|l| !l.is_empty()).collect();
    let mut out = Vec::new();
    for name in names {
        if crate::lang::Language::of(Path::new(&name)).is_none() {
            continue;
        }
        let before = git(repo, &["show", &format!("{base}:{name}")]).ok();
        let after = match against {
            Against::Staged => git(repo, &["show", &format!(":{name}")]).ok(),
            Against::WorkingTree(_) => std::fs::read(repo.join(&name)).ok(),
        };
        out.push((name, before, after));
    }
    Ok(out)
}

/// Every changed path for guidance matching: all files, not only the languages fp reads, and
/// untracked files when reviewing the working tree.
fn changed_names(repo: &Path, against: &Against) -> Result<Vec<String>> {
    let raw = match against {
        Against::Staged => crate::gitpath::nul_paths(&git(
            repo,
            &[
                "diff",
                "--cached",
                "--name-only",
                "-z",
                "--no-renames",
                "HEAD",
            ],
        )?),
        Against::WorkingTree(base) => {
            let mut n = crate::gitpath::nul_paths(&git(
                repo,
                &["diff", "--name-only", "-z", "--no-renames", base],
            )?);
            n.extend(crate::gitpath::nul_paths(&git(
                repo,
                &["ls-files", "-z", "--others", "--exclude-standard"],
            )?));
            n
        }
    };
    let names: BTreeSet<String> = raw.into_iter().filter(|l| !l.is_empty()).collect();
    Ok(names.into_iter().collect())
}

/// The lines a change adds, for guidance diff triggers: git diff -U0 (staged against HEAD or
/// the working tree against the base), plus every line of untracked files in the working tree.
fn added_lines_for_guidance(repo: &Path, against: &Against) -> Result<Vec<String>> {
    let out = match against {
        Against::Staged => git(repo, &["diff", "--cached", "-U0", "--no-renames", "HEAD"])?,
        Against::WorkingTree(base) => git(repo, &["diff", "-U0", "--no-renames", base])?,
    };
    let mut lines = Vec::new();
    let mut in_hunk = false;
    for line in String::from_utf8_lossy(&out).lines() {
        if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk && let Some(added) = line.strip_prefix('+') {
            lines.push(added.to_owned());
        }
    }
    if let Against::WorkingTree(_) = against {
        let untracked = crate::gitpath::nul_paths(&git(
            repo,
            &["ls-files", "-z", "--others", "--exclude-standard"],
        )?);
        for name in untracked.iter().filter(|l| !l.is_empty()) {
            if let Ok(bytes) = std::fs::read(repo.join(name)) {
                let text = String::from_utf8_lossy(&bytes);
                lines.extend(text.lines().map(str::to_owned));
            }
        }
    }
    Ok(lines)
}

fn measured(
    repo: &Path,
    name: &str,
    code: &[u8],
    tests: &crate::testcode::TestRules,
) -> Option<FileMetrics> {
    let path = PathBuf::from(name);
    let (language, grammar) = crate::lang::Language::of(&path)?;
    crate::measure::measure_file(&repo.join(name), &path, language, grammar, code, tests).ok()
}

/// The branches past which a function stands out: the repository's top 1% (at least 10), as
/// the overview's complex_function has it.
pub fn complex_threshold(project: &Project) -> u64 {
    let v: Vec<u64> = project
        .files
        .iter()
        .filter(|f| !f.is_test)
        .flat_map(|f| &f.functions)
        .filter(|g| !g.is_test)
        .map(|g| g.cyclomatic)
        .collect();
    complex_threshold_of(v)
}

/// The branches past which a function stands out, from the branches of every function.
pub fn complex_threshold_of(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    let i = ((v.len() as f64) * 0.99).floor() as usize;
    v.get(i.min(v.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0)
        .max(10)
}

/// One changed file, before and after.
struct Changed {
    shown: String,
    now: FileMetrics,
    was: Option<FileMetrics>,
    spots_now: Vec<Spot>,
    spots_was: Vec<Spot>,
}

/// Hazards in the new version whose code wasn't there before: discarded errors (they decide)
/// and I/O calls, by kind (notes).
fn new_hazards(c: &Changed, out: &mut Vec<Added>) {
    let mut had: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for s in &c.spots_was {
        *had.entry((s.kind, s.code.as_str())).or_default() += 1;
    }
    let mut io_new: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for s in &c.spots_now {
        let left = had.entry((s.kind, s.code.as_str())).or_default();
        if *left > 0 {
            *left -= 1;
        } else if s.kind == "swallowed_errors" {
            out.push(Added {
                kind: "swallowed_errors",
                file: c.shown.clone(),
                line: Some(s.line),
                text: format!("discards an error: {}", s.code),
                decides: true,
            });
        } else if s.kind == "external_io" {
            io_new.entry(s.what.as_str()).or_default().push(s.line);
        }
    }
    for (what, lines) in io_new {
        let what = if what == "files" { "file" } else { what };
        out.push(Added {
            kind: "external_io",
            file: c.shown.clone(),
            line: lines.first().copied(),
            text: count(lines.len(), &format!("{what} I/O call")),
            decides: false,
        });
    }
}

/// Configuration gates the new version has and the old didn't (notes).
fn new_gates(c: &Changed, out: &mut Vec<Added>) {
    let gates = |s: &[Spot]| -> BTreeSet<String> {
        s.iter()
            .filter(|s| s.kind == "config_gates")
            .map(|s| s.what.clone())
            .collect()
    };
    for g in gates(&c.spots_now).difference(&gates(&c.spots_was)) {
        let line = c
            .spots_now
            .iter()
            .find(|s| s.kind == "config_gates" && &s.what == g);
        out.push(Added {
            kind: "config_gates",
            file: c.shown.clone(),
            line: line.map(|s| s.line),
            text: format!("a new configuration gate, {g}: the change must hold under it"),
            decides: false,
        });
    }
}

/// Paired operations (open/close and the like) the new version has and the old didn't.
fn new_pairs(c: &Changed, out: &mut Vec<Added>) {
    let pairs = |f: &FileMetrics| -> BTreeSet<(String, String)> {
        operation_pairs(f.functions.iter().map(|g| g.name.as_str()))
            .into_iter()
            .collect()
    };
    let was = c.was.as_ref().map(pairs).unwrap_or_default();
    for (a, b) in pairs(&c.now).difference(&was) {
        out.push(Added {
            kind: "paired_state",
            file: c.shown.clone(),
            line: c
                .now
                .functions
                .iter()
                .find(|g| &g.name == a)
                .map(|g| g.start_line),
            text: format!(
                "a new paired operation, {a} / {b}: keep the pair in one place or behind a guard"
            ),
            decides: true,
        });
    }
}

/// Functions the change pushed past the repository's most branching.
fn grown_functions(c: &Changed, complex: u64, out: &mut Vec<Added>) {
    let before: BTreeMap<&str, u64> = c
        .was
        .as_ref()
        .map(|w| {
            w.functions
                .iter()
                .map(|g| (g.name.as_str(), g.cyclomatic))
                .collect()
        })
        .unwrap_or_default();
    for g in c
        .now
        .functions
        .iter()
        .filter(|g| !g.is_test && g.cyclomatic >= complex)
    {
        let old = before.get(g.name.as_str()).copied();
        // Already past the line, a branch or two more says little: it counts when the change
        // takes it past the line, or adds 5 or more.
        if old.is_some_and(|o| o >= complex && g.cyclomatic < o + 5) {
            continue;
        }
        let what = match old {
            Some(o) => format!("{} grew from {o} to {} branches", g.name, g.cyclomatic),
            None => format!("new function {} has {} branches", g.name, g.cyclomatic),
        };
        out.push(Added {
            kind: "complex_function",
            file: c.shown.clone(),
            line: Some(g.start_line),
            text: format!("{what} (the repository's top 1% starts at {complex})"),
            decides: true,
        });
    }
}

/// What the findings of one changed code file add: its hazards, gates, pairs and grown
/// functions.
fn added_for(c: &Changed, complex: u64, out: &mut Vec<Added>) {
    new_hazards(c, out);
    new_gates(c, out);
    new_pairs(c, out);
    grown_functions(c, complex, out);
}

/// One changed file: its name, its contents before and after the change (`None` where the file
/// isn't there).
pub type ChangedFile = (String, Option<Vec<u8>>, Option<Vec<u8>>);

/// What a change adds, from its changed files' contents before and after (`None`: the file
/// didn't exist then), as `fp review --base` would report them before the research decides
/// which may call for a refactor: `decides` is what the rules allow (true for the discarded
/// errors, paired operations and grown functions). `base` is the root the names are under (for
/// the display path and test conventions); `complex` the repository's top-1% branches
/// (`complex_threshold`). Files fp doesn't read, test files and deletions are skipped.
pub fn added_of(
    base: &Path,
    tests: &TestRules,
    complex: u64,
    changed: &[ChangedFile],
) -> Vec<Added> {
    let mut added = Vec::new();
    for (name, before, after) in changed {
        let Some(after) = after else { continue };
        let Some(now) = measured(base, name, after, tests).filter(|m| !m.is_test) else {
            continue;
        };
        let spots = |code: &[u8]| crate::plan::spots_in(Path::new(name), code).unwrap_or_default();
        let c = Changed {
            shown: name.clone(),
            was: before
                .as_deref()
                .and_then(|b| measured(base, name, b, tests)),
            spots_was: before.as_deref().map(spots).unwrap_or_default(),
            spots_now: spots(after),
            now,
        };
        added_for(&c, complex, &mut added);
    }
    added
}

/// The commit at which `repo` forked from `base`: `git merge-base base HEAD`.
fn merge_base(repo: &Path, base: &str) -> Result<String> {
    let out = git(repo, &["merge-base", base, "HEAD"])?;
    let sha = String::from_utf8_lossy(&out).trim().to_owned();
    anyhow::ensure!(
        !sha.is_empty(),
        "git merge-base {base} HEAD: no common ancestor"
    );
    Ok(sha)
}

/// Lines the change adds and removes, in every file (git's numstat; binary files count 0).
fn changed_lines(repo: &Path, against: &Against) -> usize {
    let out = match against {
        Against::Staged => git(repo, &["diff", "--cached", "--numstat", "-z", "HEAD"]),
        Against::WorkingTree(base) => git(repo, &["diff", "--numstat", "-z", base]),
    };
    let text = String::from_utf8_lossy(&out.unwrap_or_default()).into_owned();
    crate::gitpath::numstat_z(&text)
        .iter()
        .map(|e| (e.added.unwrap_or(0) + e.deleted.unwrap_or(0)) as usize)
        .sum()
}

/// The names a change brings into its files (identifiers each file didn't use before), and
/// how many lines it changed, for a note when it brings in more than this repository's changes
/// usually do for their size (research note 22: such changes go wrong more often).
#[derive(Default)]
struct NewNames {
    names: BTreeMap<String, String>,
    changed_lines: usize,
}

/// New names per changed line past which a change is noted, when the repository has no
/// calibration: wicket's 75th percentile (791 changes, note 22).
const NEW_NAMES_PER_LINE: f64 = 0.13;

impl NewNames {
    fn add(&mut self, c: &Changed, before: &[u8], after: &[u8]) {
        // Names its version before the change didn't use; changed lines are counted for the
        // whole change, after (`changed_lines`).
        let (before, after) = (
            String::from_utf8_lossy(before),
            String::from_utf8_lossy(after),
        );
        let language = c.now.language;
        let known: BTreeSet<String> = crate::symbols::identifiers(language, &before)
            .into_iter()
            .collect();
        for w in crate::symbols::identifiers(language, &after) {
            if !known.contains(&w) {
                self.names.entry(w).or_insert_with(|| c.shown.clone());
            }
        }
    }

    fn note(&self, p75: Option<f64>, out: &mut Vec<Added>) {
        let bar = p75.unwrap_or(NEW_NAMES_PER_LINE);
        let n = self.names.len();
        if n < 5 || self.changed_lines == 0 || (n as f64 / self.changed_lines as f64) <= bar {
            return;
        }
        let shown: Vec<&str> = self.names.keys().take(5).map(String::as_str).collect();
        let more = if n > 5 { ", …" } else { "" };
        let whose = if p75.is_some() {
            "this repository's"
        } else {
            "wicket's"
        };
        out.push(Added {
            kind: "new_symbols",
            file: self.names.values().next().cloned().unwrap_or_default(),
            line: None,
            text: format!(
                "brings in {n} names its files didn't use ({}{more}): {:.2} per changed line, past {whose} usual {bar:.2}; changes bringing in many new names go wrong more often (note 22)",
                shown.join(", "),
                n as f64 / self.changed_lines as f64
            ),
            decides: false,
        });
    }
}

/// Partners that change with a changed code file in at least half its changes, left out. The
/// 0.5 stays: no share measured better (note 31), so the text keeps them behind `--all`.
fn missing_partners(
    project: &Project,
    code_ids: &BTreeSet<usize>,
    show: &dyn Fn(&str) -> String,
) -> Vec<(String, String, f64)> {
    let Some(h) = &project.history else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &id in code_ids {
        for (p, share) in crate::plan::partners_of(&h[id]) {
            if share >= 0.5 && !code_ids.contains(&p) && !project.files[p].is_test && seen.insert(p)
            {
                out.push((
                    show(&project.files[p].path),
                    show(&project.files[id].path),
                    share,
                ));
            }
        }
    }
    out
}

/// Account for a changed file fp couldn't measure: unless its path says it is a test, it counts
/// as a changed code file and is labelled, so a clean result isn't read as one fp vouches for.
fn unmeasured_code_file(
    name: &str,
    shown: String,
    tests: &TestRules,
    code_files: &mut usize,
    unvouched: &mut Vec<Unvouched>,
) {
    let Some((language, _)) = crate::lang::Language::of(Path::new(name)) else {
        return;
    };
    if tests.is_test_file(language, Path::new(name)) {
        return;
    }
    *code_files += 1;
    unvouched.push(Unvouched {
        file: shown,
        language: language.family().name(),
        unmeasured: true,
        parse_error: None,
        unstudied: Vec::new(),
    });
}

/// Review the change in `repo` (`project` is its working tree, for thresholds and history).
pub fn review(
    project: &Project,
    repo: &Path,
    against: &Against,
    show: &dyn Fn(&str) -> String,
) -> Result<Review> {
    // A branch is reviewed from where it forked, not from the base branch's moving tip.
    let resolved;
    let against = match against {
        Against::WorkingTree(base) => {
            resolved = Against::WorkingTree(merge_base(repo, base)?);
            &resolved
        }
        Against::Staged => against,
    };
    let config = &project.config;
    let tests = crate::testcode::TestRules::new(&config.tests)?
        .with_typing(&config.typing)?
        .with_clone_tokens(false);
    let guidance_paths = changed_names(repo, against)?;
    let guidance_lines = added_lines_for_guidance(repo, against)?;
    let guidance = project.guidance.fired(&guidance_paths, &guidance_lines);
    let not_measured: Vec<String> = guidance_paths
        .iter()
        .filter(|n| crate::lang::Language::of(Path::new(n)).is_none())
        .map(|n| show(&repo.join(n).to_string_lossy()))
        .collect();
    let complex = complex_threshold(project);
    let mut names = NewNames::default();
    let (mut added, mut files, mut code_ids, mut code_files) =
        (Vec::new(), Vec::new(), BTreeSet::new(), 0);
    // Each code file read, with its language and first syntax error; and those fp couldn't.
    let (mut checked, mut unvouched) = (Vec::new(), Vec::new());
    for (name, before, after) in changes(repo, against)? {
        let Some(after) = after else { continue }; // deleted
        let shown = show(&repo.join(&name).to_string_lossy());
        files.push(shown.clone());
        let Some(now) = measured(repo, &name, &after, &tests) else {
            unmeasured_code_file(&name, shown, &tests, &mut code_files, &mut unvouched);
            continue;
        };
        if now.is_test {
            continue;
        }
        code_files += 1;
        checked.push((shown.clone(), now.language, now.parse_error));
        code_ids.extend(project.find(&repo.join(&name)));
        let spots = |code: &[u8]| crate::plan::spots_in(Path::new(&name), code).unwrap_or_default();
        let c = Changed {
            shown,
            was: before
                .as_deref()
                .and_then(|b| measured(repo, &name, b, &tests)),
            spots_was: before.as_deref().map(spots).unwrap_or_default(),
            spots_now: spots(&after),
            now,
        };
        added_for(&c, complex, &mut added);
        if let Some(before) = before.as_deref() {
            names.add(&c, before, &after);
        }
    }
    // Per changed line of the whole change, every file included, as the research measured it.
    names.changed_lines = changed_lines(repo, against);
    names.note(
        crate::calibrate::load(repo).and_then(|c| c.new_names_per_line_p75),
        &mut added,
    );
    // The research decides which additions may call for a refactor (priors.toml, and
    // footprint.toml's `[decide]` says for which purposes).
    let cal = crate::calibrate::load(repo);
    let purposes = &config.decide.purposes;
    for a in &mut added {
        if a.decides && !crate::priors::decides_in(a.kind, purposes, cal.as_ref()) {
            a.decides = false;
        }
    }
    // What the notes cost, where the research is confident about a purpose that doesn't decide.
    let mut cost: Vec<crate::plan::Cost> = Vec::new();
    for a in &added {
        if cost.iter().any(|c| c.kind == a.kind) {
            continue;
        }
        if let Some((purpose, strength)) = crate::priors::advises_in(a.kind, purposes, cal.as_ref())
        {
            cost.push(crate::plan::Cost {
                kind: a.kind,
                purpose,
                mean: strength.mean,
            });
        }
    }
    cost.sort_by(|a, b| b.mean.total_cmp(&a.mean));
    // A clean result fp can't vouch for: a file it couldn't read all of, or one in a language
    // the research behind a deciding check never measured.
    for (file, language, parse_error) in checked {
        let mut unstudied =
            crate::priors::unstudied_in(language, DECIDING_CHECKS, purposes, cal.as_ref());
        // A finding the change added is present, not one whose absence needs vouching for.
        unstudied.retain(|kind| {
            !added
                .iter()
                .any(|a| a.file.as_str() == file.as_str() && a.kind == *kind)
        });
        if parse_error.is_some() || !unstudied.is_empty() {
            unvouched.push(Unvouched {
                file,
                language: language.family().name(),
                unmeasured: false,
                parse_error,
                unstudied,
            });
        }
    }
    let verdict = if added.iter().any(|a| a.decides) {
        "consider_refactoring"
    } else {
        "commit_as_is"
    };
    let expected_turns = crate::priors::expected_turns(added.iter().map(|a| a.kind), cal.as_ref());
    Ok(Review {
        files,
        not_measured,
        code_files,
        verdict,
        added,
        cost,
        expected_turns,
        missing_partners: missing_partners(project, &code_ids, show),
        stale_calibration: cal.as_ref().and_then(|c| crate::calibrate::stale(repo, c)),
        guidance,
        unvouched,
        change_measures: None,
    })
}

/// What the change did to duplication and dead code, for `fp review --json`. The result is the
/// working tree read again with clone tokens and dead facts (a changed file as `against` has it:
/// the index's for `--staged`); the parent is the same files with each changed file's bytes at
/// the base. Metadata and scripts are read from the working tree, as the base had them where
/// they changed.
///
/// `project` is that tree measured once, with its clone tokens (`Options::clone_tokens`): the
/// review and the change measures read the same files, nothing is measured twice.
pub fn change_measures(
    repo: &Path,
    against: &Against,
    project: &crate::project::Project,
) -> Result<crate::change::Change> {
    use crate::change::{self, Edit, Setup};
    let against = match against {
        Against::WorkingTree(base) => Against::WorkingTree(merge_base(repo, base)?),
        Against::Staged => Against::Staged,
    };
    anyhow::ensure!(
        project.clone_tokens,
        "the project was measured without clone tokens (the change measures need them)"
    );
    let rules = crate::testcode::TestRules::new(&project.config.tests)?
        .with_typing(&project.config.typing)?
        .with_clone_tokens(true);
    let visible = crate::walk::Visible::new(repo, &project.exclude, project.left_out.clone())?;
    // The files the change touched that the project did not measure as they are in the result,
    // measured from their bytes at the result.
    let project_paths: std::collections::HashSet<&str> =
        project.files.iter().map(|f| f.path.as_str()).collect();
    let mut fresh: Vec<crate::measure::FileMetrics> = Vec::new();
    let mut touched: std::collections::HashSet<String> = std::collections::HashSet::new();
    let base = match &against {
        Against::Staged => "HEAD".to_owned(),
        Against::WorkingTree(base) => base.clone(),
    };
    // A side that has the file but whose bytes can't be had is an error, not "not there".
    let at_base = |name: &str| -> Result<Option<Vec<u8>>> {
        match git(repo, &["show", &format!("{base}:{name}")]) {
            Ok(b) => Ok(Some(b)),
            Err(_) if !exists(repo, &format!("{base}:{name}"))? => Ok(None),
            Err(e) => Err(e.context(format!("{name} at {base}"))),
        }
    };
    let mut edits = Vec::new();
    for (name, before, after) in changes(repo, &against)? {
        // The walk skips symlinks: a link is no file here, on either side (its "bytes" would be
        // its target's, or its target path).
        let link_now = match &against {
            Against::Staged => is_link(repo, &["ls-files", "-s", "--", &name])?,
            Against::WorkingTree(_) => std::fs::symlink_metadata(repo.join(&name))
                .is_ok_and(|m| m.file_type().is_symlink()),
        };
        let link_was = is_link(repo, &["ls-tree", &base, "--", &name])?;
        let (before, after) = (before.filter(|_| !link_was), after.filter(|_| !link_now));
        let gone = link_now
            || match &against {
                Against::Staged => !exists(repo, &format!(":{name}"))?,
                Against::WorkingTree(_) => !repo.join(&name).exists(),
            };
        anyhow::ensure!(
            after.is_some() || gone,
            "{name}: its changed version can't be read"
        );
        anyhow::ensure!(
            before.is_some() || link_was || at_base(&name)?.is_none(),
            "{name}: its version at {base} can't be read"
        );
        let rel = Path::new(&name);
        let before = visible.keep(rel, before);
        let after = visible.keep(rel, after);
        let path = crate::walk::tidy(&repo.join(&name))
            .to_string_lossy()
            .into_owned();
        // The project measured these very bytes when the file is in the working tree as `after`
        // has it (always, but for a staged change the working tree has changed again).
        let measured = after.is_some()
            && project_paths.contains(path.as_str())
            && match &against {
                Against::WorkingTree(_) => true,
                Against::Staged => std::fs::read(repo.join(&name)).ok() == after,
            };
        if !measured {
            touched.insert(path.clone());
            if let (Some(bytes), Some((language, grammar))) =
                (&after, crate::lang::Language::of(rel))
            {
                fresh.push(crate::measure::measure_file(
                    Path::new(&path),
                    rel,
                    language,
                    grammar,
                    bytes,
                    &rules,
                )?);
            }
        }
        if before.is_some() || after.is_some() {
            edits.push(Edit {
                path,
                role: name,
                before,
                after,
            });
        }
    }
    // Packaging files and scripts that changed, with their bytes at the base.
    let mut packaging: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    for name in packaging_changes(repo, &against, &base)? {
        let metadata = matches!(name.as_str(), "pyproject.toml" | "setup.py" | "setup.cfg");
        let bare = Path::new(&name).extension().is_none();
        if !metadata && !bare {
            continue;
        }
        let before = at_base(&name)?;
        packaging.push((
            name.clone(),
            if metadata {
                before
            } else {
                visible.keep(Path::new(&name), before)
            },
        ));
    }
    let mut result_pack = crate::dead::sweep::Packaging::read(repo);
    result_pack.scripts = crate::dead::scripts::read(&project.bare);
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let scratch = std::env::temp_dir().join(format!(
        "fp-review-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&scratch)?;
    let parent_pack =
        change::parent_packaging(repo, &project.bare, &result_pack, &packaging, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let parent_pack = parent_pack?;
    let read = |path: &str| std::fs::read(path).ok();
    let files: Vec<&crate::measure::FileMetrics> = project
        .files
        .iter()
        .filter(|f| !touched.contains(&f.path))
        .chain(&fresh)
        .collect();
    change::measure_refs(
        &files,
        &edits,
        &Setup {
            tests: &rules,
            dead: &project.config.dead,
            result_pack: &result_pack,
            parent_pack: &parent_pack,
            params: crate::clones::Params::default(),
            read: Some(&read),
        },
    )
}

/// Whether the listing a git command gives (`ls-files -s`, `ls-tree`) says its path is a
/// symbolic link (mode 120000).
fn is_link(repo: &Path, args: &[&str]) -> Result<bool> {
    let out = git(repo, args)?;
    Ok(String::from_utf8_lossy(&out).starts_with("120000"))
}

/// Whether git has a path by this name (`rev:path`, `:path` for the index), whether or not its
/// blob can be read: `rev-parse --verify` is 0 for a path that is there, 1 for none, and
/// anything else is an error.
fn exists(repo: &Path, spec: &str) -> Result<bool> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "-q", "--verify", spec])
        .output()
        .context("running git rev-parse")?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => anyhow::bail!(
            "git rev-parse {spec}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

/// The changed paths: from them the packaging files at the root (`setup.py` among the code
/// files) and the files without an extension are read.
fn packaging_changes(repo: &Path, against: &Against, base: &str) -> Result<Vec<String>> {
    let mut names = match against {
        Against::Staged => crate::gitpath::nul_paths(&git(
            repo,
            &[
                "diff",
                "--cached",
                "--name-only",
                "-z",
                "--no-renames",
                "HEAD",
            ],
        )?),
        Against::WorkingTree(_) => {
            let mut n = crate::gitpath::nul_paths(&git(
                repo,
                &["diff", "--name-only", "-z", "--no-renames", base],
            )?);
            n.extend(crate::gitpath::nul_paths(&git(
                repo,
                &["ls-files", "-z", "--others", "--exclude-standard"],
            )?));
            n
        }
    };
    names.sort();
    names.dedup();
    Ok(names)
}

/// How the review reads as text.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shown<'a> {
    /// For a hook: nothing at all when there is nothing to say.
    pub hint: bool,
    /// List the reference tier in full, not as counts.
    pub all: bool,
    /// The command that reviewed it (`fp review --staged`, say), for the one that lists the
    /// rest.
    pub command: &'a str,
}

/// The review as text for an agent, in two tiers (research note 25): *act on this*, what the
/// change added that decides the verdict or whose cost the research is confident of; and *for
/// reference*, the rest, as counts per file with the command that lists them (`all` lists
/// them here). Then the files whose clean result fp can't vouch for. Advice either way.
pub fn text(r: &Review, how: Shown) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    // Partners left out are named only with `all`: no share predicted that a left-out partner
    // gets changed soon after, beyond how often the file changes anyway (docs/commands.md, "Partners
    // left out"), so they neither show nor keep a clean change from reading as clean.
    let hidden;
    let r = if how.all || r.missing_partners.is_empty() {
        r
    } else {
        hidden = Review {
            missing_partners: Vec::new(),
            ..r.clone()
        };
        &hidden
    };
    // A hook speaks up for two-file commits only when something else is to be said.
    let wide = if how.hint { 3 } else { 2 };
    let guidance = guidance_text(r, how);
    let notes = !r.added.is_empty()
        || !r.missing_partners.is_empty()
        || r.code_files >= wide
        || !r.unvouched.is_empty()
        || !guidance.is_empty();
    if how.hint && r.verdict == "commit_as_is" && !notes {
        return out;
    }
    if r.code_files == 0 && r.unvouched.is_empty() {
        if !how.hint {
            out.push_str("fp review: no code files fp reads changed\n");
            out.push_str(&not_measured_text(r, how.hint));
        }
        out.push_str(&guidance);
        return out;
    }
    // A clean change has nothing to act on or for reference: one line, not the tiers.
    if !how.hint && is_clean(r) {
        let _ = writeln!(
            out,
            "fp review: COMMIT AS IS  ({} changed)",
            count(r.code_files, "code file")
        );
        return out;
    }
    let verdict = if r.verdict == "consider_refactoring" {
        "CONSIDER REFACTORING FIRST"
    } else {
        "COMMIT AS IS"
    };
    let _ = writeln!(
        out,
        "fp review: {verdict}  ({} changed)",
        count(r.code_files, "code file")
    );
    out.push_str(&not_measured_text(r, how.hint));
    out.push_str(&guidance);
    let act = act_text(r, how.command);
    if !act.is_empty() {
        out.push_str("act on this\n");
        out.push_str(&act);
    }
    let reference = if how.all {
        reference_all(r, wide)
    } else {
        reference_counts(r, wide)
    };
    if !reference.is_empty() {
        if how.all {
            out.push_str("for reference\n");
        } else {
            let _ = writeln!(out, "for reference  ({} --all lists them)", how.command);
        }
        out.push_str(&reference);
    }
    unvouched_text(&r.unvouched, &mut out);
    // Said once, and only beside other advice: a hint isn't the place to start with it.
    if let Some(why) = &r.stale_calibration
        && !out.is_empty()
    {
        let _ = writeln!(out, "  calibration  {why}");
    }
    out
}

/// Nothing to act on or for reference: no added finding or note, cost, missing partner,
/// unvouched file, guidance, unmeasured path or stale calibration.
fn is_clean(r: &Review) -> bool {
    r.verdict == "commit_as_is"
        && r.added.is_empty()
        && r.cost.is_empty()
        && r.expected_turns.is_none()
        && r.missing_partners.is_empty()
        && r.unvouched.is_empty()
        && r.guidance.is_empty()
        && r.not_measured.is_empty()
        && r.stale_calibration.is_none()
}

/// The files fp doesn't measure, named once on one line instead of failing or vanishing.
fn not_measured_text(r: &Review, hint: bool) -> String {
    if hint || r.not_measured.is_empty() {
        return String::new();
    }
    format!(
        "not measured  {}  (fp reads Python, TypeScript, Rust or Go code, not ignored)\n",
        r.not_measured.join(", ")
    )
}

/// The guidance section for this review: titles only in a hook hint (change-triggered blocks
/// only), otherwise every fired block in full.
fn guidance_text(r: &Review, how: Shown) -> String {
    if how.hint {
        crate::guidance::hint_text(&r.guidance, how.command)
    } else {
        crate::guidance::text(&r.guidance)
    }
}

/// The tier to act on: what the change added that decides the verdict, and what the research
/// is confident its findings cost.
fn act_text(r: &Review, command: &str) -> String {
    use std::fmt::Write;
    let mut act = String::new();
    let decided: Vec<&Added> = r.added.iter().filter(|a| a.decides).collect();
    for a in decided.iter().take(8) {
        let at = a.line.map(|l| format!(":{l}")).unwrap_or_default();
        let _ = writeln!(act, "  {}{at}  {}", a.file, a.text);
    }
    if decided.len() > 8 {
        let _ = writeln!(
            act,
            "  and {} more ({command} --json lists them)",
            decided.len() - 8,
        );
    }
    for purpose in crate::overview::PURPOSES {
        let these: Vec<String> = r
            .cost
            .iter()
            .filter(|c| c.purpose == *purpose)
            .map(|c| format!("{} {:+.2}", c.kind, c.mean))
            .collect();
        if let Some(what) = crate::plan::cost_text(*purpose)
            && !these.is_empty()
        {
            let _ = writeln!(act, "  cost     {what} ({}, research)", these.join(", "));
        }
    }
    act
}

/// The change-level expected-turns line, for reference.
fn turns_text(r: &Review, out: &mut String) {
    use std::fmt::Write;
    if let Some(t) = &r.expected_turns {
        let _ = writeln!(out, "  turns    {}", t.text());
    }
}

/// The reference tier in full: every note, the partners left out, the files spanned.
fn reference_all(r: &Review, wide: usize) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    turns_text(r, &mut out);
    for a in r.added.iter().filter(|a| !a.decides) {
        let at = a.line.map(|l| format!(":{l}")).unwrap_or_default();
        let _ = writeln!(out, "  note     {}{at}  {}", a.file, a.text);
    }
    for (p, of, share) in &r.missing_partners {
        let _ = writeln!(
            out,
            "  partner  {p} changed in {:.0}% of {of}'s changes, and isn't in this one",
            share * 100.0
        );
    }
    if r.code_files >= wide {
        let _ = writeln!(
            out,
            "  change   {}: agents fail and are fixed later more as a change spans more code files; check each is needed",
            count(r.code_files, "code file")
        );
    }
    out
}

/// The reference tier as counts: notes per file, by kind, then the change's partners left out
/// and the files it spans in one line.
fn reference_counts(r: &Review, wide: usize) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    turns_text(r, &mut out);
    let mut by_file: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for a in r.added.iter().filter(|a| !a.decides) {
        by_file.entry(a.file.as_str()).or_default().push(a.kind);
    }
    for (file, kinds) in by_file {
        let mut seen = BTreeSet::new();
        let unique: Vec<&str> = kinds.iter().copied().filter(|k| seen.insert(*k)).collect();
        let _ = writeln!(
            out,
            "  {file}  {}: {}",
            count(kinds.len(), "note"),
            unique.join(", ")
        );
    }
    let mut change = Vec::new();
    if r.code_files >= wide {
        change.push(count(r.code_files, "code file"));
    }
    match r.missing_partners.len() {
        0 => {}
        1 => change.push("1 usual partner isn't in it".into()),
        n => change.push(format!("{n} usual partners aren't in it")),
    }
    if !change.is_empty() {
        let _ = writeln!(out, "  change   {}", change.join("; "));
    }
    out
}

/// The files whose clean result fp can't vouch for: those it couldn't read all of, one line
/// each, then those in a language the research never measured, one line per language.
fn unvouched_text(unvouched: &[Unvouched], out: &mut String) {
    use std::fmt::Write;
    if unvouched.is_empty() {
        return;
    }
    out.push_str("not vouched for\n");
    for u in unvouched {
        if u.unmeasured {
            let _ = writeln!(
                out,
                "  {}  fp couldn't measure it: nothing found there means nothing",
                u.file
            );
        } else if let Some(line) = u.parse_error {
            let _ = writeln!(
                out,
                "  {}  a syntax error at line {line}: fp's checks may miss what the change adds past it",
                u.file
            );
        }
    }
    let mut by: BTreeMap<(&str, &[&str]), Vec<&str>> = BTreeMap::new();
    for u in unvouched.iter().filter(|u| !u.unstudied.is_empty()) {
        by.entry((u.language, u.unstudied.as_slice()))
            .or_default()
            .push(u.file.as_str());
    }
    for ((language, kinds), files) in by {
        let shown: Vec<&str> = files.iter().take(3).copied().collect();
        let more = if files.len() > 3 { ", …" } else { "" };
        let _ = writeln!(
            out,
            "  {}{more}  {}",
            shown.join(", "),
            crate::plan::unstudied_text(language, kinds)
        );
    }
}

fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exists_tells_a_lost_blob_from_a_missing_path() {
        let root = std::env::temp_dir().join(format!("review-exists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let o = Command::new("git")
                .current_dir(&root)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
            String::from_utf8(o.stdout).unwrap()
        };
        git(&["init", "-q"]);
        std::fs::write(root.join("a.py"), "x = 1\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "m"]);
        let sha = git(&["rev-parse", "HEAD:a.py"]);
        let sha = sha.trim();
        std::fs::remove_file(root.join(".git/objects").join(&sha[..2]).join(&sha[2..])).unwrap();
        assert!(exists(&root, "HEAD:a.py").unwrap());
        assert!(!exists(&root, "HEAD:b.py").unwrap());
        assert!(exists(&root.join("nowhere"), "HEAD:a.py").is_err());
    }

    #[test]
    fn an_unmeasured_file_is_labelled_unless_it_is_a_test_and_still_counts_as_changed() {
        let tests = TestRules::default();
        let mut code_files = 0;
        let mut unvouched = Vec::new();
        // A test file fp couldn't measure is passed over, not labelled.
        unmeasured_code_file(
            "tests/test_a.py",
            "tests/test_a.py".into(),
            &tests,
            &mut code_files,
            &mut unvouched,
        );
        assert_eq!(code_files, 0);
        assert!(unvouched.is_empty());
        // A code file fp couldn't measure counts as changed and is labelled, so the header
        // doesn't read "0 code files changed".
        unmeasured_code_file(
            "src/a.py",
            "src/a.py".into(),
            &tests,
            &mut code_files,
            &mut unvouched,
        );
        assert_eq!(code_files, 1);
        assert_eq!(unvouched.len(), 1);
        assert!(unvouched[0].unmeasured);
        assert_eq!(unvouched[0].language, "python");
        let r = Review {
            files: vec!["src/a.py".into()],
            not_measured: Vec::new(),
            code_files,
            verdict: "commit_as_is",
            added: Vec::new(),
            cost: Vec::new(),
            expected_turns: None,
            missing_partners: Vec::new(),
            stale_calibration: None,
            guidance: Vec::new(),
            unvouched,
            change_measures: None,
        };
        let said = text(&r, Shown::default());
        assert!(
            said.contains("fp review: COMMIT AS IS  (1 code file changed)\n"),
            "{said}"
        );
        assert!(
            said.contains(
                "not vouched for\n  src/a.py  fp couldn't measure it: nothing found there means nothing\n"
            ),
            "{said}"
        );
        assert!(!said.contains("0 code files changed"), "{said}");
        assert!(
            !text(
                &r,
                Shown {
                    hint: true,
                    ..Shown::default()
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn partners_left_out_are_named_only_with_all_and_never_spoil_a_clean_change() {
        let r = Review {
            files: vec!["src/a.py".into()],
            not_measured: Vec::new(),
            code_files: 1,
            verdict: "commit_as_is",
            added: Vec::new(),
            cost: Vec::new(),
            expected_turns: None,
            missing_partners: vec![("src/b.py".into(), "src/a.py".into(), 0.8)],
            stale_calibration: None,
            guidance: Vec::new(),
            unvouched: Vec::new(),
            change_measures: None,
        };
        let said = text(&r, Shown::default());
        assert_eq!(said, "fp review: COMMIT AS IS  (1 code file changed)\n");
        let hint = text(
            &r,
            Shown {
                hint: true,
                ..Shown::default()
            },
        );
        assert!(hint.is_empty(), "{hint}");
        let all = text(
            &r,
            Shown {
                all: true,
                ..Shown::default()
            },
        );
        assert!(
            all.contains("src/b.py changed in 80% of src/a.py's changes, and isn't in this one"),
            "{all}"
        );
    }
}
