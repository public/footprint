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
    /// The working tree (and untracked files) against a commit.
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
    pub code_files: usize,
    pub verdict: &'static str,
    pub added: Vec<Added>,
    /// What the findings the change brings whose strength only advises cost here, strongest
    /// first (`fp plan`'s cost line, for the same reason).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cost: Vec<crate::plan::Cost>,
    /// Files that changed with a changed file in at least half its changes, left out here.
    pub missing_partners: Vec<(String, String, f64)>,
    /// Why the repository's committed calibration may no longer describe it, if so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_calibration: Option<String>,
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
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
    let (base, mut names) = match against {
        Against::Staged => (
            "HEAD".to_owned(),
            git(
                repo,
                &["diff", "--cached", "--name-only", "--no-renames", "HEAD"],
            )?,
        ),
        Against::WorkingTree(base) => {
            let mut n = git(repo, &["diff", "--name-only", "--no-renames", base])?;
            n.extend(git(repo, &["ls-files", "--others", "--exclude-standard"])?);
            (base.clone(), n)
        }
    };
    names.retain(|&b| b != b'\r');
    let names: BTreeSet<String> = String::from_utf8_lossy(&names)
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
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
    let mut v: Vec<u64> = project
        .files
        .iter()
        .filter(|f| !f.is_test)
        .flat_map(|f| &f.functions)
        .filter(|g| !g.is_test)
        .map(|g| g.cyclomatic)
        .collect();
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

/// Lines the change adds and removes, in every file (git's numstat; binary files count 0).
fn changed_lines(repo: &Path, against: &Against) -> usize {
    let out = match against {
        Against::Staged => git(repo, &["diff", "--cached", "--numstat", "HEAD"]),
        Against::WorkingTree(base) => git(repo, &["diff", "--numstat", base]),
    };
    String::from_utf8_lossy(&out.unwrap_or_default())
        .lines()
        .map(|l| {
            let mut f = l.split('\t');
            let a: usize = f.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            let d: usize = f.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            a + d
        })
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

/// Partners that change with a changed code file in at least half its changes, left out.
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

/// Review the change in `repo` (`project` is its working tree, for thresholds and history).
pub fn review(
    project: &Project,
    repo: &Path,
    against: &Against,
    show: &dyn Fn(&str) -> String,
) -> Result<Review> {
    let config = crate::config::Config::load(repo, None)?;
    let tests = crate::testcode::TestRules::new(&config.tests)?;
    let complex = complex_threshold(project);
    let mut names = NewNames::default();
    let (mut added, mut files, mut code_ids, mut code_files) =
        (Vec::new(), Vec::new(), BTreeSet::new(), 0);
    for (name, before, after) in changes(repo, against)? {
        let Some(after) = after else { continue }; // deleted
        let shown = show(&repo.join(&name).to_string_lossy());
        files.push(shown.clone());
        let Some(now) = measured(repo, &name, &after, &tests).filter(|m| !m.is_test) else {
            continue;
        };
        code_files += 1;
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
    let verdict = if added.iter().any(|a| a.decides) {
        "consider_refactoring"
    } else {
        "commit_as_is"
    };
    Ok(Review {
        files,
        code_files,
        verdict,
        added,
        cost,
        missing_partners: missing_partners(project, &code_ids, show),
        stale_calibration: cal.as_ref().and_then(|c| crate::calibrate::stale(repo, c)),
    })
}

/// The review as text for an agent. `hint` is for a hook: nothing at all when there is nothing
/// to say.
pub fn text(r: &Review, hint: bool) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    // A hook speaks up for two-file commits only when something else is to be said.
    let wide = if hint { 3 } else { 2 };
    let notes = !r.added.is_empty() || !r.missing_partners.is_empty() || r.code_files >= wide;
    if hint && r.verdict == "commit_as_is" && !notes {
        return out;
    }
    if r.code_files == 0 {
        if !hint {
            out.push_str("fp review: no code files fp reads changed\n");
        }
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
    for (label, decides, max) in [("added", true, 8), ("note", false, 5)] {
        let these: Vec<&Added> = r.added.iter().filter(|a| a.decides == decides).collect();
        for a in these.iter().take(max) {
            let at = a.line.map(|l| format!(":{l}")).unwrap_or_default();
            let _ = writeln!(out, "  {label:<8} {}{at}  {}", a.file, a.text);
        }
        if these.len() > max {
            let _ = writeln!(
                out,
                "  {label:<8} and {} more (fp review --json lists them)",
                these.len() - max
            );
        }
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
            let _ = writeln!(out, "  cost     {what} ({}, research)", these.join(", "));
        }
    }
    for (p, of, share) in r.missing_partners.iter().take(3) {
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
    // Said once, and only beside other advice: a hint isn't the place to start with it.
    if let Some(why) = &r.stale_calibration
        && !out.is_empty()
    {
        let _ = writeln!(out, "  calibration  {why}");
    }
    out
}

fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}
