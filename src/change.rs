//! What a change does to duplication and dead code, from the code before it and after it.
//!
//! Function clones (`crate::clones`) and small repeated rules (`crate::repeats`), from the code
//! before the change and after it. The numbers, with `F` an edited function and `P` a function
//! that is a copy of it at the change's parent:
//!
//! - `clone_pairs_added`: the pairs in the result, with an end the change added or edited, that
//!   their parent versions did not make (compared directly, not by what the parent's search
//!   listed: one added function can make or break a pair between two others by the rare count).
//!   A function's parent versions are its own, or, if it is new, the functions it was cut out of
//!   (they held its tokens and no longer do); a pair is not new when an origin of one end and
//!   another origin of the other were copies already, so a moved, renamed or split function, or
//!   two copies split the same way, add nothing; deleting a copy adds nothing.
//!   `clones_added` counts the functions in those pairs: a new function through any of them, an
//!   edited one only through a pair with a function that was there before (one paste is one).
//! - `copies_missed` (how many; `copies_left_out` has the places):
//!   `F` is edited in the part it shares with `P` (the alignment of their
//!   tokens, not the diff's lines: an added check is an insertion, which has no old line), and
//!   `P` is not. A group is the edited functions linked by pairs among themselves; the places
//!   left out are the copies of its members that were not edited in the shared part. An edit
//!   elsewhere in `P`, or in a gap of the copy, doesn't count; neither does an edit that makes
//!   `F` more like `P` (each edit by itself), a deleted `P`, or `F` replaced by a call (too short
//!   to be compared). A changed literal counts only where `P` has the same literal at the
//!   parent; when `P`'s literals can't be read the case is counted apart
//!   (`literal_cases_unread`).
//! - `dead`: what no root reaches, before the change and after, by the sweep of `crate::dead`.
//! - `repeats_added`: places of a small repeated rule (`crate::repeats`) in the result that
//!   weren't in the same matched function at the parent: a copied rule adds its new place, a
//!   moved function or rule adds none, and a rule edited to another repeated rule adds its
//!   places. Literal text is blanked in the rule, so changing a number in one place of an
//!   unchanged rule adds none. `repeat_places_added` lists the places (at most [`LIST_MAX`]).
//! - `repeats_missed`: groups of a repeated rule at the parent that the change edited in some
//!   places and not in others (the places left out are listed in `repeat_places_left_out`, at
//!   most [`LIST_MAX`]). A place counts as edited when its rule expression is gone from the
//!   matched result function, or has another literal text there; a group with no unchanged
//!   place left is not missed, nor is a rule left out only by deleting its function.
//!
//! Limit: a function too large to align (about 16,000 tokens) gives no edits, so no missed
//! copies, without a word.
//!
//! Functions are matched between the two versions by their tokens (`matched`), not by line or
//! by name alone. All of it is on data: the result's measured files, and the changed files'
//! bytes before and after.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::Serialize;

use crate::clones::{self, Params, index, lcs};
use crate::dead::{self, Confidence, Kind, sweep::Packaging};
use crate::lang::Language;
use crate::measure::{self, FileMetrics};
use crate::testcode::TestRules;

pub mod exposures;
pub mod follow;

/// One changed file: its path as the measured files name it, and its bytes before and after
/// (`None`: not there then).
#[derive(Clone, Debug)]
pub struct Edit {
    pub path: String,
    /// The path the test rules read (relative to the project's root); `path` in tests.
    pub role: String,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

/// Gives the bytes of a file by its path.
pub type Reader<'a> = dyn Fn(&str) -> Option<Vec<u8>> + Sync + 'a;

/// What the measuring needs besides the files.
pub struct Setup<'a> {
    /// How files are measured (tests, typing); clone tokens must be on.
    pub tests: &'a TestRules,
    pub dead: &'a dead::sweep::Config,
    /// The metadata of the project at the result and at the parent.
    pub result_pack: &'a Packaging,
    pub parent_pack: &'a Packaging,
    pub params: Params,
    /// Keep uncapped reference-only details for the text review.
    pub study: bool,
    /// The bytes of an unchanged file of the result, by its path as the measured files name it:
    /// read for the copies of a function with an edited literal, to see whether the copy has
    /// the same literal there. `None`: cases that need them are counted apart.
    pub read: Option<&'a Reader<'a>>,
}

/// A copy a change left out.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Place {
    pub path: String,
    pub function: String,
    /// Its first line at the parent.
    pub line: usize,
}

/// A place of a repeated rule, in the result or at the parent as `Place` says.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct RepeatPlace {
    pub path: String,
    pub function: String,
    pub line: usize,
    pub end_line: usize,
    /// The rule's pattern hash, as `fp --json` prints it in a file's places.
    pub pattern: String,
    /// Shared group places in the same language; added groups include this place as well.
    #[serde(skip)]
    pub others: std::sync::Arc<[Site]>,
}

/// The most each list of names a change has holds (the counts beside them are the whole).
pub const LIST_MAX: usize = 20;

/// Where a function is, in the result.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Site {
    pub path: String,
    pub name: String,
    /// Its first line.
    pub line: usize,
}

/// A pair of copies a change added: the function it wrote or edited (`new`) and the one that
/// one resembles (`like`), with the numbers `fp --json` gives a copy of a function.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PairAdded {
    pub new: Site,
    pub like: Site,
    pub similarity: f64,
    /// The most tokens of an unbroken run the two share, and the tokens of the shorter one.
    pub run: u32,
    pub tokens: u32,
}

/// A definition a change made dead (or left to tests), in the result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeadDef {
    pub path: String,
    /// Its name, with its owners' (`Class::method`).
    pub name: String,
    pub line: usize,
    pub kind: Kind,
    /// How sure the sweep is it is dead; `None` (null) for a definition that only tests reach.
    pub confidence: Option<Confidence>,
}

/// What a change did to dead code. High and medium confidence are one number; low (a string
/// spells the name) is another.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DeadChange {
    /// Dead definitions the result has that are new: no definition at the parent matches.
    pub added: usize,
    pub added_low: usize,
    /// Definitions at the parent that nothing listed (at any confidence), dead in the result.
    pub orphaned: usize,
    pub orphaned_low: usize,
    /// Definitions reached at the parent that only tests reach now.
    pub became_test_only: usize,
    /// The definitions counted by `added` and `added_low` (dead and new), by confidence, then
    /// path and line; at most [`LIST_MAX`].
    pub added_defs: Vec<DeadDef>,
    /// Those counted by `orphaned` and `orphaned_low`; at most [`LIST_MAX`].
    pub orphaned_defs: Vec<DeadDef>,
    /// All orphaned definitions, for reference output.
    #[serde(skip)]
    pub studying_orphaned: Vec<DeadDef>,
    /// Those counted by `became_test_only` (no confidence: null);
    /// at most [`LIST_MAX`].
    pub became_test_only_defs: Vec<DeadDef>,
}

/// What a change did to duplication and dead code.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Change {
    pub clones_added: usize,
    pub clone_pairs_added: usize,
    /// The pairs counted by `clone_pairs_added`, the most alike first (`run` over `tokens`), then
    /// by path and line; at most [`LIST_MAX`].
    pub pairs_added: Vec<PairAdded>,
    /// Whether it edited any function that had a copy at the parent, wherever the edit is.
    pub edited_any_clone_group: bool,
    pub clone_groups_edited: usize,
    pub clone_groups_with_member_left_out: usize,
    /// How many copies were left out (`copies_left_out.len()`).
    pub copies_missed: usize,
    pub copies_left_out: Vec<Place>,
    /// Edits of a literal in the part a copy shares, whose copy's literals could not be read:
    /// neither counted as left out nor as not, (function, copy) cases.
    pub literal_cases_unread: usize,
    /// Places of a repeated rule in the result that weren't at the parent; its list.
    pub repeats_added: usize,
    pub repeat_places_added: Vec<RepeatPlace>,
    /// Groups of a repeated rule edited in some places and not others; the places left out.
    pub repeats_missed: usize,
    pub repeat_places_left_out: Vec<RepeatPlace>,
    /// `None` (null): not measured for this change (no Python or Rust file in it, or the roots
    /// moved because a crate or package turned from application into library or back).
    pub dead: Option<DeadChange>,
    /// Uncapped details for the reference-only review, not part of change-measures JSON.
    #[serde(skip)]
    pub studying_pairs: Vec<PairAdded>,
    #[serde(skip)]
    pub studying_missed: Vec<MissedCopy>,
    #[serde(skip)]
    pub studying_rules_added: Vec<RepeatPlace>,
    #[serde(skip)]
    pub studying_rules_missed: Vec<RepeatPlace>,
    #[serde(skip)]
    pub studying_orphaned: Vec<DeadDef>,
}

/// A left-out copy and the edited function it was compared with at the parent.
#[derive(Clone, Debug, PartialEq)]
pub struct MissedCopy {
    pub edited: Place,
    pub copy: Place,
    pub run: u32,
    pub tokens: u32,
}

/// The files of a change measured as `measure` wants them, for callers that have both trees'
/// bytes (tests, mostly): the result's files, and the edits between the two.
pub fn between(
    parent: &[(&str, &str)],
    result: &[(&str, &str)],
    kind: Option<&str>,
) -> Result<Change> {
    Ok(between_probed(parent, result, kind)?.0)
}

/// `between`, with the pairs the search found (see [`Probe`]).
pub fn between_probed(
    parent: &[(&str, &str)],
    result: &[(&str, &str)],
    kind: Option<&str>,
) -> Result<(Change, Probe)> {
    between_reading(parent, result, kind, true)
}

/// `between_probed`, with or without a way to read the unchanged files' bytes.
pub fn between_reading(
    parent: &[(&str, &str)],
    result: &[(&str, &str)],
    kind: Option<&str>,
    can_read: bool,
) -> Result<(Change, Probe)> {
    let tests = TestRules::default();
    let mut files = Vec::new();
    for (path, text) in result {
        if let Some((language, grammar)) = Language::of(Path::new(path)) {
            files.push(measure::measure_file(
                Path::new(path),
                Path::new(path),
                text.as_bytes(),
                &tests.inputs(language, grammar, Path::new(path), Path::new(path), true),
            )?);
        }
    }
    let was: BTreeMap<&str, &str> = parent.iter().copied().collect();
    let now: BTreeMap<&str, &str> = result.iter().copied().collect();
    let mut edits = Vec::new();
    for path in was.keys().chain(now.keys()).collect::<BTreeSet<_>>() {
        if was.get(*path) != now.get(*path) {
            edits.push(Edit {
                path: (*path).to_owned(),
                role: (*path).to_owned(),
                before: was.get(*path).map(|t| t.as_bytes().to_vec()),
                after: now.get(*path).map(|t| t.as_bytes().to_vec()),
            });
        }
    }
    let config = dead::sweep::Config {
        kind: kind.map(str::to_owned),
        ..Default::default()
    };
    let pack = Packaging::default();
    let mut probe = Probe::default();
    let refs: Vec<&FileMetrics> = files.iter().collect();
    let change = measure_core(
        &refs,
        &edits,
        &Setup {
            tests: &tests,
            dead: &config,
            result_pack: &pack,
            parent_pack: &pack,
            params: Params::default(),
            study: true,
            read: can_read.then_some(&|path: &str| {
                result
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, t)| t.as_bytes().to_vec())
            }),
        },
        Some(&mut probe),
        None,
        None,
    )?;
    Ok((change, probe))
}

/// The edits of one function between its two versions, in the old version's tokens: the tokens
/// removed or replaced, and the places a run of tokens was put in (`b`: between the tokens
/// `b - 1` and `b`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Diff {
    removed: Vec<u32>,
    inserted: Vec<u32>,
    /// Each edit as made: old tokens `x0..x1` become new tokens `y0..y1`.
    hunks: Vec<Hunk>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hunk {
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
}

impl Diff {
    fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.inserted.is_empty()
    }

    /// What of this diff one of its edits is.
    fn part(&self, h: &Hunk) -> Diff {
        Diff {
            removed: self
                .removed
                .iter()
                .copied()
                .filter(|t| (h.x0..h.x1).contains(t))
                .collect(),
            inserted: self
                .inserted
                .iter()
                .copied()
                .filter(|&b| h.x0 == h.x1 && b == h.x0)
                .collect(),
            hunks: vec![*h],
        }
    }
}

/// How `b` differs from `a`; `None` where the alignment is too big to make.
fn diff(a: &[u32], b: &[u32]) -> Option<Diff> {
    if a == b {
        return Some(Diff::default());
    }
    let runs = lcs::Masks::new(a).align(a, b)?;
    let mut out = Diff::default();
    // The end of the previous shared run in each: (next old token, next new token).
    let (mut x, mut y) = (0u32, 0u32);
    let mut gap = |x0: u32, y0: u32, x1: u32, y1: u32| {
        if x1 > x0 {
            out.removed.extend(x0..x1);
        } else if y1 > y0 {
            out.inserted.push(x0);
        }
        if x1 > x0 || y1 > y0 {
            out.hunks.push(Hunk { x0, x1, y0, y1 });
        }
    };
    for &(rx, ry, n) in &runs {
        gap(x, y, rx, ry);
        x = rx + n;
        y = ry + n;
    }
    gap(x, y, a.len() as u32, b.len() as u32);
    Some(out)
}

/// Whether `diff`'s edits lie in the part of the function shared with its copy: `pos[i]` is
/// where old token `i` is in the copy (which has `other` tokens), if it is shared. An insertion
/// is in the shared part when the tokens on both sides of it are shared and next to each other
/// in the copy too; the start and the end of a function count as shared on both.
fn in_shared(diff: &Diff, pos: &[Option<u32>], other: usize) -> bool {
    diff.removed
        .iter()
        .any(|&t| pos.get(t as usize).copied().flatten().is_some())
        || diff.inserted.iter().any(|&b| {
            let b = b as usize;
            let left = if b == 0 {
                Some(-1)
            } else {
                pos.get(b - 1).copied().flatten().map(i64::from)
            };
            let right = if b == pos.len() {
                Some(other as i64)
            } else {
                pos.get(b).copied().flatten().map(i64::from)
            };
            matches!((left, right), (Some(l), Some(r)) if r == l + 1)
        })
}

/// Where each token of one side of a pair is in the other: `from_first` for the pair's first
/// function.
fn positions(pair: &clones::Pair, len: usize, from_first: bool) -> Vec<Option<u32>> {
    let mut pos = vec![None; len];
    for &(x, y, n) in &pair.shared {
        let (from, to) = if from_first { (x, y) } else { (y, x) };
        for k in 0..n {
            if let Some(slot) = pos.get_mut((from + k) as usize) {
                *slot = Some(to + k);
            }
        }
    }
    pos
}

/// A changed file, with its two versions measured.
struct Changed<'a> {
    edit: &'a Edit,
    language: Language,
    /// Its index among the result's files, when it is there.
    result: Option<usize>,
    /// Its version at the parent, measured, when it was there.
    parent: Option<FileMetrics>,
}

/// Everything about the functions of both versions.
struct Env<'a> {
    files: Vec<&'a FileMetrics>,
    entries: Vec<clones::Entry<'a>>,
    grams: Vec<Vec<u64>>,
    params: &'a Params,
}

impl Env<'_> {
    fn name(&self, e: usize) -> &str {
        let at = self.entries[e].at;
        &self.files[at.file as usize].functions[at.function as usize].name
    }

    fn place(&self, e: usize) -> Place {
        let at = self.entries[e].at;
        Place {
            path: self.files[at.file as usize].path.clone(),
            function: self.name(e).to_owned(),
            line: self.entries[e].start,
        }
    }

    fn place_pair(&self, a: usize, b: usize) -> (Place, Place) {
        let (a, b) = (self.place(a), self.place(b));
        if a <= b { (a, b) } else { (b, a) }
    }

    /// The pairs `e` is in, found as the whole search finds them (`index` is the state of the
    /// project's functions the pair must be among).
    fn pairs(&self, index: &index::Index, e: usize) -> Vec<(usize, clones::Pair)> {
        let mut out = Vec::new();
        let p = self.params;
        for (j, shared, rare) in index.neighbours(e as u32, &self.grams[e], p.share, p.rare) {
            let j = j as usize;
            let smaller = self.grams[e].len().min(self.grams[j].len()).max(1);
            let (a, b) = if self.entries[e].at < self.entries[j].at {
                (e, j)
            } else {
                (j, e)
            };
            if let Some(pair) = clones::confirm(
                &self.entries[a],
                &self.entries[b],
                p,
                Some((smaller, shared, rare)),
                &mut None,
            ) {
                out.push((j, pair));
            }
        }
        out
    }
}

/// The pairs the search found with an end in a changed file, at each side, as
/// `((path, function, line), (path, function, line))`: what a test sets against the whole
/// search over the same files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    pub result: BTreeSet<(Place, Place)>,
    pub parent: BTreeSet<(Place, Place)>,
}

/// Function links and newly left-out pairs, for clone history (`clones::history`).
#[derive(Clone, Debug, Default)]
pub struct Links {
    pub links: Vec<crate::clones::history::Link>,
    pub seeds: Vec<(crate::clones::history::Key, crate::clones::history::Key)>,
}

/// What the change did, from the result's measured files (clone tokens and dead facts in) and
/// the changed files.
pub fn measure(result: &[FileMetrics], edits: &[Edit], setup: &Setup) -> Result<Change> {
    let files: Vec<&FileMetrics> = result.iter().collect();
    measure_core(&files, edits, setup, None, None, None)
}

/// `measure`, for files that are somebody else's (a project's, with the changed ones measured
/// again): nothing is copied.
pub fn measure_refs(result: &[&FileMetrics], edits: &[Edit], setup: &Setup) -> Result<Change> {
    measure_core(result, edits, setup, None, None, None)
}

/// `measure`, also recording in `probe` every pair the search finds with an end in a changed
/// file (at the parent, the search is made from all of them, not only the edited ones).
pub fn measure_probed(
    result: &[FileMetrics],
    edits: &[Edit],
    setup: &Setup,
    probe: Option<&mut Probe>,
) -> Result<Change> {
    let files: Vec<&FileMetrics> = result.iter().collect();
    measure_core(&files, edits, setup, probe, None, None)
}

/// As `measure`, also returning the function links and newly left-out pairs that
/// `clones::history` follows across changes.
pub fn measure_with_links(
    result: &[FileMetrics],
    edits: &[Edit],
    setup: &Setup,
) -> Result<(Change, Links)> {
    let files: Vec<&FileMetrics> = result.iter().collect();
    let mut links = Links::default();
    let change = measure_core(&files, edits, setup, None, Some(&mut links), None)?;
    Ok((change, links))
}

/// As `measure`, also collecting what the change met at its parent (research only,
/// [`exposures`]). `root` is the tree the files were measured in; its paths are given
/// relative to it.
pub fn measure_exposures(
    result: &[FileMetrics],
    edits: &[Edit],
    setup: &Setup,
    root: &Path,
    unread: &HashSet<String>,
    skipped: &[Edit],
) -> Result<(Change, exposures::Exposure)> {
    let files: Vec<&FileMetrics> = result.iter().collect();
    let mut collect = exposures::Collect {
        root,
        unread,
        skipped,
        measured: Default::default(),
        went_unread: Default::default(),
        out: None,
    };
    let change = measure_core(
        &files,
        edits,
        setup,
        None,
        None,
        Some(&mut |view| collect.collect(view)),
    )?;
    let exposure = collect.out.context("no exposure was collected")?;
    Ok((change, exposure))
}

/// The two versions of a file the change added or modified and the walk does not read.
struct Skipped {
    language: Language,
    before: Option<FileMetrics>,
    /// `None`: it can't be read whole, so what it took in can't be told.
    after: Option<FileMetrics>,
}

impl Skipped {
    fn of(setup: &Setup, edit: &Edit) -> Skipped {
        let (language, grammar) = Language::of(Path::new(&edit.path)).expect("a code file");
        let read = |code: &Option<Vec<u8>>| {
            let file = measured(setup, edit, language, grammar, code.as_deref()?).ok()?;
            file.parse_error.is_none().then_some(file)
        };
        Skipped {
            language,
            before: read(&edit.before),
            after: read(&edit.after),
        }
    }
}

/// Where each of `targets`, functions of changed files at the parent, is in the result
/// (research only, [`follow`]), in their order.
pub fn measure_followed(
    result: &[FileMetrics],
    edits: &[Edit],
    setup: &Setup,
    root: &Path,
    targets: &[follow::Target],
) -> Result<Vec<follow::Found>> {
    let files: Vec<&FileMetrics> = result.iter().collect();
    let mut found = Vec::new();
    measure_core(
        &files,
        edits,
        setup,
        None,
        None,
        Some(&mut |view| found = targets.iter().map(|t| view.follow(root, t)).collect()),
    )?;
    anyhow::ensure!(found.len() == targets.len(), "nothing was followed");
    Ok(found)
}

/// What a research hook reads of a measurement.
type Viewer<'a> = dyn for<'v, 'e> FnMut(&exposures::View<'v, 'e>) + 'a;

/// The tokens of a function of a file with the literals' text kept, by the file's slot.
type Kept = (u32, Vec<clones::tokens::FnTokens>);

/// One version of the file `edit` is about, measured.
fn measured(
    setup: &Setup,
    edit: &Edit,
    language: Language,
    grammar: big_code_analysis::LANG,
    code: &[u8],
) -> Result<FileMetrics> {
    let (role, path) = (Path::new(&edit.role), Path::new(&edit.path));
    measure::measure_file(
        path,
        role,
        code,
        &setup.tests.inputs(language, grammar, role, path, true),
    )
}

fn measure_core(
    result: &[&FileMetrics],
    edits: &[Edit],
    setup: &Setup,
    mut probe: Option<&mut Probe>,
    links_out: Option<&mut Links>,
    viewer: Option<&mut Viewer>,
) -> Result<Change> {
    // The files each edit is about, in order; each one's parent version is measured on its own
    // thread (the first failure, in order, is the error).
    let by_path: HashMap<&str, usize> = result
        .iter()
        .enumerate()
        .rev()
        .map(|(i, f)| (f.path.as_str(), i))
        .collect();
    let mut wanted: Vec<(&Edit, Language, Option<usize>)> = Vec::new();
    for edit in edits {
        let Some((language, _)) = Language::of(Path::new(&edit.path)) else {
            continue;
        };
        let res = edit
            .after
            .as_ref()
            .and_then(|_| by_path.get(edit.path.as_str()).copied());
        if edit.after.is_some() && res.is_none() {
            continue;
        }
        wanted.push((edit, language, res));
    }
    let parents: Vec<Result<Option<FileMetrics>>> = wanted
        .par_iter()
        .map(|(edit, language, _)| {
            let (_, grammar) = Language::of(Path::new(&edit.path)).expect("checked above");
            edit.before
                .as_ref()
                .map(|b| {
                    measured(setup, edit, *language, grammar, b).with_context(|| {
                        format!("{}: its version at the parent can't be measured", edit.path)
                    })
                })
                .transpose()
        })
        .collect();
    let mut changed: Vec<Changed> = Vec::new();
    for ((edit, language, res), parent) in wanted.into_iter().zip(parents) {
        changed.push(Changed {
            edit,
            language,
            result: res,
            parent: parent?,
        });
    }
    if !setup.tests.clone_tokens {
        anyhow::bail!("measured without clone tokens (the change measures need them on)");
    }
    let n = result.len();
    let mut files: Vec<&FileMetrics> = result.to_vec();
    let mut parent_slot: Vec<Option<usize>> = Vec::new();
    for c in &changed {
        match &c.parent {
            Some(p) => {
                parent_slot.push(Some(files.len()));
                files.push(p);
            }
            None => parent_slot.push(None),
        }
    }
    let entries = clones::entries_of(files.iter().copied().enumerate(), &setup.params);
    let grams: Vec<Vec<u64>> = entries
        .par_iter()
        .map(|e| index::grams(&e.tokens.ids, setup.params.gram))
        .collect();
    let env = Env {
        files,
        entries,
        grams,
        params: &setup.params,
    };
    let changed_result: HashSet<usize> = changed.iter().filter_map(|c| c.result).collect();
    // The entries of each side's changed files.
    let mut result_changed: Vec<usize> = Vec::new();
    let mut parent_changed: Vec<usize> = Vec::new();
    for (i, e) in env.entries.iter().enumerate() {
        let f = e.at.file as usize;
        if f < n {
            if changed_result.contains(&f) {
                result_changed.push(i);
            }
        } else {
            parent_changed.push(i);
        }
    }
    // Tokens with the literals' text kept, for what counts as an edit; one entry per function
    // of each side's changed file, as `clone_tokens` has them.
    let mut kept: HashMap<u32, Vec<clones::tokens::FnTokens>> = HashMap::new();
    let both: Vec<[Option<Kept>; 2]> = changed
        .par_iter()
        .enumerate()
        .map(|(k, c)| {
            let Some((_, grammar)) = Language::of(Path::new(&c.edit.path)) else {
                return [None, None];
            };
            let now = match (c.result, &c.edit.after) {
                (Some(r), Some(code)) => {
                    measure::clone_tokens_keeping_literals(result[r], c.language, grammar, code)
                        .ok()
                        .map(|t| (r as u32, t))
                }
                _ => None,
            };
            let was = match (parent_slot[k], &c.parent, &c.edit.before) {
                (Some(s), Some(p), Some(code)) => {
                    measure::clone_tokens_keeping_literals(p, c.language, grammar, code)
                        .ok()
                        .map(|t| (s as u32, t))
                }
                _ => None,
            };
            [now, was]
        })
        .collect();
    for (at, t) in both.into_iter().flatten().flatten() {
        kept.insert(at, t);
    }
    // The kept tokens of a function, when its length is what the search saw.
    let kept_of = |e: usize| -> Option<&[u32]> {
        let at = env.entries[e].at;
        let t = kept
            .get(&at.file)?
            .iter()
            .find(|t| t.function == at.function as usize)?;
        (t.ids.len() == env.entries[e].tokens.ids.len()).then_some(&t.ids[..])
    };
    // The literals' text kept, of a function of a file that did not change: read when asked.
    let unchanged_kept: std::cell::RefCell<HashMap<u32, Option<Vec<clones::tokens::FnTokens>>>> =
        std::cell::RefCell::new(HashMap::new());
    let kept_ids_of = |e: usize| -> Option<Vec<u32>> {
        if let Some(ids) = kept_of(e) {
            return Some(ids.to_vec());
        }
        let at = env.entries[e].at;
        let file = at.file as usize;
        // A changed file's version that could not be read again has none.
        if file >= n || changed_result.contains(&file) {
            return None;
        }
        let mut cache = unchanged_kept.borrow_mut();
        let tokens = cache.entry(at.file).or_insert_with(|| {
            let f = &result[file];
            let (_, grammar) = Language::of(Path::new(&f.path))?;
            let code = setup.read?(&f.path)?;
            measure::clone_tokens_keeping_literals(f, f.language, grammar, &code).ok()
        });
        let t = tokens
            .as_ref()?
            .iter()
            .find(|t| t.function == at.function as usize)?;
        (t.ids.len() == env.entries[e].tokens.ids.len()).then(|| t.ids.clone())
    };
    // The two versions of a function as tokens, with the literals' text when both have it:
    // never one side's kept and the other's blanked, or every literal would look edited.
    let ids_of = |p: usize, r: usize| -> (&[u32], &[u32]) {
        match (kept_of(p), kept_of(r)) {
            (Some(a), Some(b)) => (a, b),
            _ => (&env.entries[p].tokens.ids, &env.entries[r].tokens.ids),
        }
    };

    let matched = match_functions(
        &env,
        &changed,
        &parent_slot,
        &result_changed,
        &parent_changed,
    );
    let of_parent: HashMap<usize, usize> = matched.iter().map(|&(p, r)| (p, r)).collect();
    let of_result: HashMap<usize, usize> = matched.iter().map(|&(p, r)| (r, p)).collect();
    let repeats = repeat_change(result, &changed, &env, &parent_slot, &matched, setup.study);

    let mut idx = index::Index::new();
    for (i, e) in env.entries.iter().enumerate() {
        if (e.at.file as usize) < n {
            idx.insert(i as u32, &env.grams[i]);
        }
    }

    // The origins of a function of the result: its own version at the parent; if it is new, the
    // parent functions that held its tokens and no longer do (a piece cut out of them); a
    // function of a file that did not change is its own. A pair is not new when some origin of
    // one end and another origin of the other were already copies at the parent: a copy that
    // only became two functions, or two copies both split the same way, duplicated nothing. A
    // piece pasted while the original keeps its code has no origin.
    let holds = |a: usize, x: usize| -> bool {
        let ids = &env.entries[x].tokens.ids;
        !ids.is_empty()
            && env.entries[a].tokens.ids.len() as f64 >= env.params.similarity * ids.len() as f64
            && lcs::Masks::new(&env.entries[a].tokens.ids).lcs(ids) as f64
                >= env.params.similarity * ids.len() as f64
    };
    let cut_from: std::cell::RefCell<HashMap<usize, Vec<usize>>> =
        std::cell::RefCell::new(HashMap::new());
    let origins = |e: usize| -> Vec<usize> {
        if !changed_result.contains(&(env.entries[e].at.file as usize)) {
            return vec![e];
        }
        if let Some(&p) = of_result.get(&e) {
            return vec![p];
        }
        cut_from
            .borrow_mut()
            .entry(e)
            .or_insert_with(|| {
                parent_changed
                    .iter()
                    .copied()
                    .filter(|&q| holds(q, e) && of_parent.get(&q).is_none_or(|&r| !holds(r, e)))
                    .collect()
            })
            .clone()
    };
    // Clones added: at the result, from the functions the change added or edited.
    let mut new_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut listed: Vec<(usize, usize, clones::Pair)> = Vec::new();
    let mut study_list: Vec<(usize, usize, clones::Pair)> = Vec::new();
    let mut with_new: BTreeSet<usize> = BTreeSet::new();
    for &x in &result_changed {
        if let Some(p) = probe.as_deref_mut() {
            for (y, _) in env.pairs(&idx, x) {
                p.result.insert(env.place_pair(x, y));
            }
        }
        let was = of_result.get(&x).copied();
        let edited = was.is_none_or(|p| env.entries[p].tokens.ids != env.entries[x].tokens.ids);
        if !edited {
            continue;
        }
        for (y, pair) in env.pairs(&idx, x) {
            let (ox, oy) = (origins(x), origins(y));
            let existed = ox.iter().any(|&a| {
                oy.iter().any(|&b| {
                    a != b
                        && clones::confirm(
                            &env.entries[a],
                            &env.entries[b],
                            env.params,
                            None,
                            &mut None,
                        )
                        .is_some()
                })
            });
            if existed {
                continue;
            }
            // A review's new-copy question compares a newly added function with an older one.
            let y_was_there = !changed_result.contains(&(env.entries[y].at.file as usize))
                || of_result.contains_key(&y);
            // A pre-existing short function may have no clone tokens at the parent. Do not
            // present it as a new function merely because token matching could not see it.
            let named_parent = setup.study
                && was.is_none()
                && changed.iter().any(|c| {
                    c.result == Some(env.entries[x].at.file as usize)
                        && c.parent
                            .as_ref()
                            .is_some_and(|p| p.functions.iter().any(|f| f.name == env.name(x)))
                });
            if setup.study && was.is_none() && !named_parent && y_was_there {
                study_list.push((x, y, pair.clone()));
            }
            if new_pairs.insert((x.min(y), x.max(y))) {
                // `x` is the function the change wrote or edited, whatever the pair's order.
                listed.push((x, y, pair));
            }
            // A new function counts through any new pair; an edited one only through a pair
            // with a function that was there before (the new one counts itself).
            let y_was_there = !changed_result.contains(&(env.entries[y].at.file as usize))
                || of_result.contains_key(&y);
            if was.is_none() || y_was_there {
                with_new.insert(x);
            }
        }
    }

    // The parent's functions: out with the result's changed files, in with their old versions.
    for &i in &result_changed {
        idx.remove(i as u32, &env.grams[i]);
    }
    for &i in &parent_changed {
        idx.insert(i as u32, &env.grams[i]);
    }
    if let Some(p) = &mut probe {
        for &x in &parent_changed {
            for (y, _) in env.pairs(&idx, x) {
                p.parent.insert(env.place_pair(x, y));
            }
        }
    }
    let mut edits_of: HashMap<usize, Diff> = HashMap::new();
    let mut partners: HashMap<usize, Vec<(usize, clones::Pair)>> = HashMap::new();
    for &(p, r) in &matched {
        let (a, b) = ids_of(p, r);
        let d = diff(a, b).unwrap_or_default();
        if d.is_empty() {
            continue;
        }
        partners.insert(p, env.pairs(&idx, p));
        edits_of.insert(p, d);
    }
    // An edit is the innermost function's that has a pair: out of the outer one's.
    let line_of = |e: usize, token: u32| -> usize {
        let entry = &env.entries[e];
        let row = entry.tokens.rows.get(token as usize).copied().unwrap_or(0);
        entry.start + usize::from(row)
    };
    let inner: Vec<usize> = edits_of
        .keys()
        .copied()
        .filter(|g| partners.get(g).is_some_and(|v| !v.is_empty()))
        .collect();
    for (&f, d) in &mut edits_of {
        let fe = &env.entries[f];
        let inside = |line: usize| {
            inner.iter().any(|&g| {
                let ge = &env.entries[g];
                g != f
                    && ge.at.file == fe.at.file
                    && ge.start >= fe.start
                    && ge.end <= fe.end
                    && (ge.start, ge.end) != (fe.start, fe.end)
                    && ge.start <= line
                    && line <= ge.end
            })
        };
        d.removed.retain(|&t| !inside(line_of(f, t)));
        // An insertion is in a nested function only when the tokens on both sides of it are.
        let len = fe.tokens.ids.len() as u32;
        d.inserted
            .retain(|&b| !(b > 0 && b < len && inside(line_of(f, b - 1)) && inside(line_of(f, b))));
    }
    edits_of.retain(|_, d| !d.is_empty());

    let edited_any = edits_of
        .keys()
        .any(|p| partners.get(p).is_some_and(|v| !v.is_empty()));
    // Per edited function and copy: edited in the shared part, and the copy not.
    struct Case {
        function: usize,
        copy: usize,
        left_out: bool,
        linked: bool,
        run: u32,
        tokens: u32,
    }
    let mut cases: Vec<Case> = Vec::new();
    let mut unread_cases: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (&f, d) in &edits_of {
        let Some(ps) = partners.get(&f) else { continue };
        let r = of_parent[&f];
        for (p, pair) in ps {
            // A copy deleted with the change isn't left out.
            if env.entries[*p].at.file as usize >= n && !of_parent.contains_key(p) {
                continue;
            }
            if pair.shared.is_empty() {
                continue;
            }
            let first = pair.a == env.entries[f].at;
            let len = env.entries[f].tokens.ids.len();
            let pos = positions(pair, len, first);
            let plen = env.entries[*p].tokens.ids.len();
            // The edits in the part the two share, each by itself. An edit of a literal only
            // is in it when the copy has that same literal there; one that makes the function
            // more like the copy (its tokens, put in, share more with the copy) is the copy's
            // own code brought in, not an edit the copy lacks.
            let (old, new) = (&env.entries[f].tokens.ids, &env.entries[r].tokens.ids);
            let masks = lcs::Masks::new(&env.entries[*p].tokens.ids);
            let (old_kept, _) = ids_of(f, r);
            let mut lacking = false;
            let mut unread = false;
            for h in &d.hunks {
                let literal_only = h.x1 > h.x0
                    && h.x1 - h.x0 == h.y1 - h.y0
                    && old[h.x0 as usize..h.x1 as usize] == new[h.y0 as usize..h.y1 as usize];
                if literal_only {
                    // Only the tokens still the edit of this function, not of a nested one.
                    let at: Vec<(u32, u32)> = d
                        .part(h)
                        .removed
                        .iter()
                        .filter_map(|&t| Some((t, pos.get(t as usize).copied().flatten()?)))
                        .collect();
                    if at.is_empty() {
                        continue;
                    }
                    match kept_ids_of(*p) {
                        None => unread = true,
                        Some(theirs) => {
                            lacking |= at
                                .iter()
                                .any(|&(t, q)| theirs.get(q as usize) == old_kept.get(t as usize));
                        }
                    }
                    continue;
                }
                if !in_shared(&d.part(h), &pos, plen) {
                    continue;
                }
                let mut alone = old[..h.x0 as usize].to_vec();
                alone.extend_from_slice(&new[h.y0 as usize..h.y1 as usize]);
                alone.extend_from_slice(&old[h.x1 as usize..]);
                lacking |= masks.lcs(&alone) <= pair.lcs as usize;
            }
            if unread && !lacking {
                unread_cases.insert((f, *p));
            }
            if !lacking {
                continue;
            }
            let theirs = edits_of.get(p).is_some_and(|dp| {
                let pos = positions(pair, env.entries[*p].tokens.ids.len(), !first);
                in_shared(dp, &pos, len)
            });
            cases.push(Case {
                function: f,
                copy: *p,
                left_out: !theirs,
                linked: theirs,
                run: pair.shared.iter().map(|r| r.2).max().unwrap_or(0),
                tokens: pair.tokens,
            });
        }
    }
    // Groups: the edited functions linked by pairs among themselves.
    let nodes: BTreeSet<usize> = cases
        .iter()
        .flat_map(|c| [Some(c.function), c.linked.then_some(c.copy)])
        .flatten()
        .collect();
    let mut parent_of: HashMap<usize, usize> = nodes.iter().map(|&x| (x, x)).collect();
    fn root(m: &mut HashMap<usize, usize>, x: usize) -> usize {
        let p = m[&x];
        if p == x {
            return x;
        }
        let r = root(m, p);
        m.insert(x, r);
        r
    }
    for c in cases.iter().filter(|c| c.linked) {
        let (a, b) = (
            root(&mut parent_of, c.function),
            root(&mut parent_of, c.copy),
        );
        parent_of.insert(a, b);
    }
    let mut groups: BTreeSet<usize> = BTreeSet::new();
    let mut groups_left: BTreeSet<usize> = BTreeSet::new();
    let mut places: BTreeSet<Place> = BTreeSet::new();
    for &x in &nodes {
        groups.insert(root(&mut parent_of, x));
    }
    for c in cases.iter().filter(|c| c.left_out) {
        groups_left.insert(root(&mut parent_of, c.function));
        let e = &env.entries[c.copy];
        places.insert(Place {
            path: env.files[e.at.file as usize].path.clone(),
            function: env.name(c.copy).to_owned(),
            line: e.start,
        });
    }

    let site = |e: usize| {
        let p = env.place(e);
        Site {
            path: p.path,
            name: p.function,
            line: p.line,
        }
    };
    let ratio = |p: &PairAdded| f64::from(p.run) / f64::from(p.tokens.max(1));
    let mut pairs_added: Vec<PairAdded> = listed
        .iter()
        .map(|(x, y, pair)| PairAdded {
            new: site(*x),
            like: site(*y),
            similarity: (pair.similarity * 1000.0).round() / 1000.0,
            run: pair.shared.iter().map(|r| r.2).max().unwrap_or(0),
            tokens: pair.tokens,
        })
        .collect();
    pairs_added.sort_by(|a, b| {
        ratio(b)
            .total_cmp(&ratio(a))
            .then_with(|| (&a.new, &a.like).cmp(&(&b.new, &b.like)))
    });
    let studying_pairs = study_list
        .iter()
        .map(|(x, y, pair)| PairAdded {
            new: site(*x),
            like: site(*y),
            similarity: (pair.similarity * 1000.0).round() / 1000.0,
            run: pair.shared.iter().map(|r| r.2).max().unwrap_or(0),
            tokens: pair.tokens,
        })
        .collect();
    pairs_added.truncate(LIST_MAX);
    let studying_missed = cases
        .iter()
        .filter(|c| setup.study && c.left_out)
        .map(|c| MissedCopy {
            edited: env.place(of_parent.get(&c.function).copied().unwrap_or(c.function)),
            copy: env.place(of_parent.get(&c.copy).copied().unwrap_or(c.copy)),
            run: c.run,
            tokens: c.tokens,
        })
        .collect();
    if let Some(out) = links_out {
        let key_of = |e: usize| -> crate::clones::history::Key {
            let at = env.entries[e].at;
            crate::clones::history::Key {
                path: env.files[at.file as usize].path.clone(),
                function: at.function as usize,
            }
        };
        let mut seeds = BTreeSet::new();
        for c in cases.iter().filter(|c| c.left_out) {
            let Some(&rf) = of_parent.get(&c.function) else {
                continue;
            };
            let rp = if (env.entries[c.copy].at.file as usize) < n {
                Some(c.copy)
            } else {
                of_parent.get(&c.copy).copied()
            };
            let Some(rp) = rp else { continue };
            seeds.insert((key_of(rf), key_of(rp)));
        }
        out.seeds = seeds.into_iter().collect();
        for &p in &parent_changed {
            let from = key_of(p);
            let pf = env.entries[p].at.file as usize;
            let pfunc = env.entries[p].at.function as usize;
            let to = of_parent.get(&p).copied();
            let (edited, moved, renamed) = match to {
                Some(r) => {
                    let (a, b) = ids_of(p, r);
                    let rf = env.entries[r].at.file as usize;
                    let rfunc = env.entries[r].at.function as usize;
                    (
                        a != b,
                        env.files[pf].path != env.files[rf].path,
                        env.files[pf].functions[pfunc].name != env.files[rf].functions[rfunc].name,
                    )
                }
                None => (false, false, false),
            };
            let unfollowed = to.is_none()
                && env.files[..n].iter().any(|f| {
                    f.path == env.files[pf].path
                        && f.functions
                            .iter()
                            .any(|g| g.name == env.files[pf].functions[pfunc].name)
                });
            out.links.push(crate::clones::history::Link {
                from,
                to: to.map(key_of),
                edited,
                moved,
                renamed,
                unfollowed,
            });
        }
    }
    if let Some(viewer) = viewer {
        viewer(&exposures::View {
            env: &env,
            index: &idx,
            setup,
            result,
            changed: &changed,
            parent_changed: &parent_changed,
            changed_result: &changed_result,
            of_parent: &of_parent,
            edits_of: &edits_of,
            partners: &partners,
            cases: cases
                .iter()
                .map(|c| (c.function, c.copy, c.left_out))
                .collect(),
            unread: &unread_cases,
            differs: &|p, r| {
                let (a, b) = ids_of(p, r);
                a != b
            },
        });
    }
    let dead = dead_change(result, &changed, setup)?;
    let incomplete = result.iter().any(|f| f.parse_error.is_some())
        || changed
            .iter()
            .filter_map(|c| c.parent.as_ref())
            .any(|f| f.parse_error.is_some());
    let studying_orphaned = if incomplete {
        Vec::new()
    } else {
        dead.as_ref()
            .map(|d| d.studying_orphaned.clone())
            .unwrap_or_default()
    };
    Ok(Change {
        clones_added: with_new.len(),
        clone_pairs_added: new_pairs.len(),
        pairs_added,
        edited_any_clone_group: edited_any,
        clone_groups_edited: groups.len(),
        clone_groups_with_member_left_out: groups_left.len(),
        copies_missed: places.len(),
        copies_left_out: places.into_iter().collect(),
        literal_cases_unread: unread_cases.len(),
        repeats_added: repeats.added_count,
        repeat_places_added: repeats.added,
        repeats_missed: repeats.missed,
        studying_rules_added: repeats.all_added,
        studying_rules_missed: repeats.all_left_out,
        repeat_places_left_out: repeats.left_out,
        dead,
        studying_pairs,
        studying_missed,
        studying_orphaned,
    })
}

/// What the repeated-rule part of a change measured.
struct RepeatChange {
    added_count: usize,
    added: Vec<RepeatPlace>,
    missed: usize,
    left_out: Vec<RepeatPlace>,
    all_added: Vec<RepeatPlace>,
    all_left_out: Vec<RepeatPlace>,
}

/// One repeated-rule candidate under a function: the rule's pattern, its exact hash (literals
/// kept), and its lines.
#[derive(Clone, Copy)]
struct RepeatSub {
    pattern: u64,
    exact: u64,
    line: u32,
    end_line: u32,
}

/// A function's identity in the environment's file list: the file's index there and the
/// function's index in the file.
type FnKey = (usize, usize);

/// All repeated-rule candidates by function, filtered as `repeats::detect` filters them (no
/// tests), with a candidate's lines deduplicated as `detect` deduplicates its places.
fn repeat_subs(files: &[&FileMetrics], env_file: &[usize]) -> HashMap<FnKey, Vec<RepeatSub>> {
    let mut out: HashMap<FnKey, Vec<RepeatSub>> = HashMap::new();
    for (i, file) in files.iter().enumerate() {
        if file.is_test {
            continue;
        }
        let fi = env_file.get(i).copied().unwrap_or(i);
        for t in &file.clone_tokens {
            let Some(f) = file.functions.get(t.function) else {
                continue;
            };
            if f.is_test {
                continue;
            }
            let entry = out.entry((fi, t.function)).or_default();
            for s in &t.subs {
                if entry
                    .iter()
                    .any(|x| x.pattern == s.hash && x.line == s.line && x.end_line == s.end_line)
                {
                    continue;
                }
                entry.push(RepeatSub {
                    pattern: s.hash,
                    exact: s.exact,
                    line: s.line,
                    end_line: s.end_line,
                });
            }
        }
    }
    out
}

/// What a change did to the small repeated rules: new places and groups edited in only some
/// places. Functions are matched as clones are (`matched`, then the same file and name for the
/// functions the clone search does not carry), and the parent side is the result's unchanged
/// files with the changed files' measured parents.
fn repeat_change(
    result: &[&FileMetrics],
    changed: &[Changed],
    env: &Env,
    parent_slot: &[Option<usize>],
    matched: &[(usize, usize)],
    study: bool,
) -> RepeatChange {
    let n = result.len();
    let changed_result: HashSet<usize> = changed.iter().filter_map(|c| c.result).collect();
    // The parent side's files, each with its index in `env.files`.
    let mut parent_files: Vec<&FileMetrics> = Vec::new();
    let mut parent_env_file: Vec<usize> = Vec::new();
    for fi in 0..n {
        if !changed_result.contains(&fi) {
            parent_env_file.push(fi);
            parent_files.push(env.files[fi]);
        }
    }
    for pfi in parent_slot.iter().take(changed.len()).flatten() {
        parent_env_file.push(*pfi);
        parent_files.push(env.files[*pfi]);
    }
    let result_subs = repeat_subs(&env.files[..n], &(0..n).collect::<Vec<_>>());
    let parent_subs = repeat_subs(&parent_files, &parent_env_file);
    let result_repeats =
        crate::repeats::detect_refs(&env.files[..n], &crate::repeats::Params::default());
    let parent_repeats =
        crate::repeats::detect_refs(&parent_files, &crate::repeats::Params::default());
    // Matched functions: the clone entries' matches, then unchanged files' same function, then
    // the same changed file and name for the functions the clone search leaves out.
    let mut parent_to_result: HashMap<FnKey, FnKey> = HashMap::new();
    let mut result_to_parent: HashMap<FnKey, FnKey> = HashMap::new();
    for &(p, r) in matched {
        let pk = (
            env.entries[p].at.file as usize,
            env.entries[p].at.function as usize,
        );
        let rk = (
            env.entries[r].at.file as usize,
            env.entries[r].at.function as usize,
        );
        parent_to_result.insert(pk, rk);
        result_to_parent.insert(rk, pk);
    }
    for fi in 0..n {
        if changed_result.contains(&fi) {
            continue;
        }
        for (func, _) in env.files[fi].functions.iter().enumerate() {
            let key = (fi, func);
            parent_to_result.insert(key, key);
            result_to_parent.insert(key, key);
        }
    }
    for (k, c) in changed.iter().enumerate() {
        let (Some(rfi), Some(pfi)) = (c.result, parent_slot[k]) else {
            continue;
        };
        let r_funcs = &env.files[rfi].functions;
        let p_funcs = &env.files[pfi].functions;
        for (rfunc, r_func) in r_funcs.iter().enumerate() {
            let rk = (rfi, rfunc);
            if result_to_parent.contains_key(&rk) {
                continue;
            }
            if let Some((pfunc, _)) = p_funcs.iter().enumerate().find(|(pf, p_func)| {
                let pk = (pfi, *pf);
                !parent_to_result.contains_key(&pk) && p_func.name == r_func.name
            }) {
                let pk = (pfi, pfunc);
                parent_to_result.insert(pk, rk);
                result_to_parent.insert(rk, pk);
            }
        }
    }
    let exact_of = |subs: &HashMap<FnKey, Vec<RepeatSub>>,
                    key: FnKey,
                    pattern: u64,
                    line: u32,
                    end_line: u32|
     -> Option<u64> {
        subs.get(&key)?
            .iter()
            .find(|s| s.pattern == pattern && s.line == line && s.end_line == end_line)
            .map(|s| s.exact)
    };
    // Added places: result repeated-rule places whose matched parent function had no occurrence
    // of that rule (counted as a multiset, by function and pattern).
    let mut parent_patterns: HashMap<(FnKey, u64), usize> = HashMap::new();
    for (&key, subs) in &parent_subs {
        for s in subs {
            *parent_patterns.entry((key, s.pattern)).or_default() += 1;
        }
    }
    let mut parent_used: HashMap<(FnKey, u64), usize> = HashMap::new();
    let mut added: BTreeSet<RepeatPlace> = BTreeSet::new();
    for group in &result_repeats.groups {
        // Every place of the group, and whether the parent already had it.
        let mut places: Vec<(bool, Site, u32)> = Vec::new();
        let mut new: Vec<(usize, u32)> = Vec::new();
        for occ in &group.occurrences {
            let rkey = (occ.file as usize, occ.function as usize);
            let mut existed = false;
            if let Some(&pkey) = result_to_parent.get(&rkey) {
                let avail = parent_patterns
                    .get(&(pkey, group.pattern))
                    .copied()
                    .unwrap_or(0);
                let used = parent_used.entry((pkey, group.pattern)).or_insert(0);
                if *used < avail {
                    *used += 1;
                    existed = true;
                }
            }
            let file = &env.files[rkey.0];
            let Some(func) = file.functions.get(rkey.1) else {
                continue;
            };
            if !existed {
                new.push((places.len(), occ.end_line));
            }
            let site = Site {
                path: file.path.clone(),
                name: func.name.clone(),
                line: occ.line as usize,
            };
            places.push((!existed, site, occ.end_line));
        }
        // Share one ordered list per language, rather than cloning a list for every place.
        let mut groups: std::collections::BTreeMap<_, Vec<(bool, Site)>> =
            std::collections::BTreeMap::new();
        if study {
            for (is_new, site, _) in &places {
                let language = Language::of(Path::new(&site.path)).map(|l| l.0);
                groups
                    .entry(language)
                    .or_default()
                    .push((*is_new, site.clone()));
            }
        }
        let groups: std::collections::BTreeMap<_, std::sync::Arc<[Site]>> = groups
            .into_iter()
            .map(|(language, mut places)| {
                places.sort();
                (language, places.into_iter().map(|p| p.1).collect())
            })
            .collect();
        for (at, end_line) in new {
            let site = &places[at].1;
            let language = Language::of(Path::new(&site.path)).map(|l| l.0);
            added.insert(RepeatPlace {
                path: site.path.clone(),
                function: site.name.clone(),
                line: site.line,
                end_line: end_line as usize,
                pattern: format!("{:016x}", group.pattern),
                others: groups.get(&language).cloned().unwrap_or_default(),
            });
        }
    }
    // Missed groups: each parent repeated-rule group whose places in matched functions were
    // edited (the parent exact text is no longer in the result function) while some place kept
    // its exact text.
    let mut pools: HashMap<(FnKey, u64, u64), Vec<(u32, u32)>> = HashMap::new();
    for (&key, subs) in &result_subs {
        for s in subs {
            pools
                .entry((key, s.pattern, s.exact))
                .or_default()
                .push((s.line, s.end_line));
        }
    }
    for pool in pools.values_mut() {
        pool.sort_by(|a, b| b.cmp(a));
    }
    let mut missed = 0usize;
    let mut left_out: BTreeSet<RepeatPlace> = BTreeSet::new();
    for group in &parent_repeats.groups {
        let mut edited: BTreeSet<Site> = BTreeSet::new();
        let mut group_left: Vec<RepeatPlace> = Vec::new();
        for occ in &group.occurrences {
            let pkey = (parent_env_file[occ.file as usize], occ.function as usize);
            let Some(&rkey) = parent_to_result.get(&pkey) else {
                continue;
            };
            let Some(exact) = exact_of(&parent_subs, pkey, group.pattern, occ.line, occ.end_line)
            else {
                continue;
            };
            match pools
                .get_mut(&(rkey, group.pattern, exact))
                .and_then(|pool| pool.pop())
            {
                None => {
                    let file = &env.files[rkey.0];
                    if let Some(func) = file.functions.get(rkey.1) {
                        edited.insert(Site {
                            path: file.path.clone(),
                            name: func.name.clone(),
                            line: func.start_line,
                        });
                    }
                }
                Some((line, end_line)) => {
                    let file = &env.files[rkey.0];
                    let Some(func) = file.functions.get(rkey.1) else {
                        continue;
                    };
                    group_left.push(RepeatPlace {
                        path: file.path.clone(),
                        function: func.name.clone(),
                        line: line as usize,
                        end_line: end_line as usize,
                        pattern: format!("{:016x}", group.pattern),
                        others: Default::default(),
                    });
                }
            }
        }
        if !edited.is_empty() && !group_left.is_empty() {
            missed += 1;
            let mut groups: std::collections::BTreeMap<_, Vec<Site>> =
                std::collections::BTreeMap::new();
            if study {
                for site in edited {
                    groups
                        .entry(Language::of(Path::new(&site.path)).map(|l| l.0))
                        .or_default()
                        .push(site);
                }
            }
            let groups: std::collections::BTreeMap<_, std::sync::Arc<[Site]>> = groups
                .into_iter()
                .map(|(language, sites)| (language, sites.into()))
                .collect();
            left_out.extend(group_left.into_iter().map(|p| {
                let language = Language::of(Path::new(&p.path)).map(|l| l.0);
                RepeatPlace {
                    others: groups.get(&language).cloned().unwrap_or_default(),
                    ..p
                }
            }));
        }
    }
    let mut added: Vec<RepeatPlace> = added.into_iter().collect();
    let added_count = added.len();
    let all_added = added
        .iter()
        .filter(|p| p.others.len() > 1)
        .cloned()
        .collect();
    added.truncate(LIST_MAX);
    let mut left_out: Vec<RepeatPlace> = left_out.into_iter().collect();
    let all_left_out = left_out
        .iter()
        .filter(|p| !p.others.is_empty())
        .cloned()
        .collect();
    left_out.truncate(LIST_MAX);
    RepeatChange {
        added_count,
        added,
        missed,
        left_out,
        all_added,
        all_left_out,
    }
}

/// Which function of the parent each function of the result's changed files is: tokens, not
/// names alone. In order, one to one, each step among what is left: the same file and name and
/// at least the clone similarity; anywhere in the changed files at that similarity (the most
/// similar first, the same name first among equals); the same file and name at any similarity.
/// Returns `(parent entry, result entry)`.
fn match_functions(
    env: &Env,
    changed: &[Changed],
    parent_slot: &[Option<usize>],
    result_changed: &[usize],
    parent_changed: &[usize],
) -> Vec<(usize, usize)> {
    // Which changed file (by position in `changed`) an entry is of, on each side.
    let mut file_of: HashMap<u32, usize> = HashMap::new();
    for (k, c) in changed.iter().enumerate() {
        if let Some(r) = c.result {
            file_of.insert(r as u32, k);
        }
        if let Some(s) = parent_slot[k] {
            file_of.insert(s as u32, k);
        }
    }
    let same_file = |p: usize, r: usize| {
        file_of.get(&env.entries[p].at.file) == file_of.get(&env.entries[r].at.file)
    };
    let mut taken_p: HashSet<usize> = HashSet::new();
    let mut taken_r: HashSet<usize> = HashSet::new();
    let mut out: Vec<(usize, usize)> = Vec::new();
    let similar = |p: usize, r: usize| {
        clones::confirm(
            &env.entries[p],
            &env.entries[r],
            env.params,
            None,
            &mut None,
        )
        .map(|pair| (pair.lcs as f64) / f64::from(pair.longer))
    };
    // Step 1: the same file and name, similar to the longer of the two (a function that kept
    // its name but shrank to a wrapper isn't the old one).
    let mut cand: Vec<(f64, usize, usize)> = Vec::new();
    for &p in parent_changed {
        for &r in result_changed {
            if same_file(p, r)
                && env.name(p) == env.name(r)
                && let Some(s) = similar(p, r)
                && s >= env.params.similarity
            {
                cand.push((s, p, r));
            }
        }
    }
    take(&mut cand, &mut taken_p, &mut taken_r, &mut out);
    // Step 2: anywhere in the changed files, similar, found through the shared n-grams.
    let mut by_gram: HashMap<u64, Vec<usize>> = HashMap::new();
    for &r in result_changed {
        if !taken_r.contains(&r) {
            for g in &env.grams[r] {
                by_gram.entry(*g).or_default().push(r);
            }
        }
    }
    let mut cand: Vec<(f64, usize, usize)> = Vec::new();
    for &p in parent_changed {
        if taken_p.contains(&p) {
            continue;
        }
        let mut hits: HashMap<usize, usize> = HashMap::new();
        for g in &env.grams[p] {
            for &r in by_gram.get(g).into_iter().flatten() {
                *hits.entry(r).or_default() += 1;
            }
        }
        for (r, h) in hits {
            let smaller = env.grams[p].len().min(env.grams[r].len()).max(1);
            if (h as f64) < 0.5 * smaller as f64 {
                continue;
            }
            if let Some(s) = similar(p, r) {
                // The same name breaks a tie.
                let bonus = if env.name(p) == env.name(r) {
                    1e-9
                } else {
                    0.0
                };
                cand.push((s + bonus, p, r));
            }
        }
    }
    take(&mut cand, &mut taken_p, &mut taken_r, &mut out);
    // Step 3: the same file and name, whatever the similarity.
    for &p in parent_changed {
        if taken_p.contains(&p) {
            continue;
        }
        let found = result_changed
            .iter()
            .copied()
            .find(|&r| !taken_r.contains(&r) && same_file(p, r) && env.name(p) == env.name(r));
        if let Some(r) = found {
            taken_p.insert(p);
            taken_r.insert(r);
            out.push((p, r));
        }
    }
    out.sort_unstable();
    out
}

/// Takes the pairs best first, each function once.
fn take(
    cand: &mut [(f64, usize, usize)],
    taken_p: &mut HashSet<usize>,
    taken_r: &mut HashSet<usize>,
    out: &mut Vec<(usize, usize)>,
) {
    cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    for &(_, p, r) in cand.iter() {
        if !taken_p.contains(&p) && !taken_r.contains(&r) {
            taken_p.insert(p);
            taken_r.insert(r);
            out.push((p, r));
        }
    }
}

/// A definition, as one project's files name it: the file, the kind, the name qualified by
/// what holds it, and which of that name it is in the file.
type DefKey = (String, Kind, String, usize);

/// What the sweep found at one side.
#[derive(Default)]
struct Side {
    dead: HashMap<DefKey, Confidence>,
    allowed: HashSet<DefKey>,
    test_only: HashSet<DefKey>,
    /// Per definition: reached by the roots (tests' help included), and reached without it.
    /// The lists leave out a dead type's methods and a test-only type's, so a definition is
    /// "not dead before" by this, not by not being listed.
    reach: HashMap<DefKey, (bool, bool)>,
}

/// The definitions of a file with their keys, in order.
fn def_keys(path: &str, defs: &[dead::Def]) -> Vec<DefKey> {
    let mut seen: HashMap<(Kind, String), usize> = HashMap::new();
    let mut out = Vec::new();
    for d in defs {
        let mut q = d.name.clone();
        let mut o = d.owner;
        while let Some(i) = o {
            let Some(owner) = defs.get(i as usize) else {
                break;
            };
            q = format!("{}::{q}", owner.name);
            o = owner.owner;
        }
        let n = seen.entry((d.kind, q.clone())).or_default();
        out.push((path.to_owned(), d.kind, q, *n));
        *n += 1;
    }
    out
}

/// What of a definition the comparison needs: its own name and where it is.
#[derive(Clone, Debug)]
struct DefInfo {
    name: String,
    start: u32,
    end: u32,
}

/// Each file's definitions with their keys.
type Defs = BTreeMap<String, Vec<(DefKey, DefInfo)>>;

/// Sweeps `files` (only read), and says what is dead and what only tests reach, by key; and each
/// file's keys with the line range of each definition.
fn sweep_side(
    files: &[&FileMetrics],
    config: &dead::sweep::Config,
    pack: &Packaging,
) -> (Side, Defs, dead::sweep::Kinds) {
    let kinds = dead::sweep::kinds(files, config, pack);
    let mut defs: Defs = BTreeMap::new();
    for f in files {
        if let Some(d) = &f.dead_facts {
            let keys = def_keys(&f.path, &d.defs);
            defs.insert(
                f.path.clone(),
                keys.into_iter()
                    .zip(d.defs.iter())
                    .map(|(k, d)| {
                        (
                            k,
                            DefInfo {
                                name: d.name.clone(),
                                start: d.start,
                                end: d.end,
                            },
                        )
                    })
                    .collect(),
            );
        }
    }
    let (reach, swept) = dead::sweep::sweep(files, config, pack);
    let mut side = Side::default();
    for (f, r) in files.iter().zip(&reach) {
        if let Some(list) = defs.get(&f.path) {
            for ((k, _), live) in list.iter().zip(r) {
                side.reach.insert(k.clone(), *live);
            }
        }
    }
    for (f, swept) in files.iter().zip(&swept) {
        let (Some(list), Some(swept)) = (defs.get(&f.path), swept) else {
            continue;
        };
        let key_of = |name: &str, line: u32, kind: Kind| {
            list.iter()
                .find(|(k, d)| d.name == name && d.start == line && k.1 == kind)
                .or_else(|| list.iter().find(|(k, d)| d.name == name && k.1 == kind))
                .map(|(k, _)| k.clone())
        };
        for d in &swept.dead {
            if let Some(k) = key_of(&d.name, d.line, d.kind) {
                if d.allowed {
                    side.allowed.insert(k.clone());
                }
                side.dead.insert(k, d.confidence);
            }
        }
        for t in &swept.test_only {
            if let Some(k) = key_of(&t.name, t.line, t.kind) {
                side.test_only.insert(k);
            }
        }
    }
    (side, defs, kinds)
}

/// A definition's text with its own name and the whitespace left out: what a moved or renamed
/// definition keeps.
fn bare_text(code: &[u8], d: &DefInfo) -> String {
    let text = String::from_utf8_lossy(code);
    let lines: Vec<&str> = text
        .lines()
        .skip((d.start as usize).saturating_sub(1))
        .take((d.end.saturating_sub(d.start) + 1) as usize)
        .collect();
    lines
        .join("\n")
        .replace(&d.name, "")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn dead_change(
    result: &[&FileMetrics],
    changed: &[Changed],
    setup: &Setup,
) -> Result<Option<DeadChange>> {
    let reads = |l: Language| {
        matches!(
            l.family(),
            Language::Python | Language::Rust | Language::TypeScript | Language::Go
        )
    };
    if !changed.iter().any(|c| reads(c.language)) {
        return Ok(None);
    }
    if let Some(f) = result
        .iter()
        .find(|f| reads(f.language) && f.dead_facts.is_none())
    {
        anyhow::bail!(
            "{}: measured without dead-code facts (or the sweep already took them)",
            f.path
        );
    }
    let paths: HashSet<&str> = changed.iter().map(|c| c.edit.path.as_str()).collect();
    let now_files: Vec<&FileMetrics> = result.to_vec();
    let mut was_files: Vec<&FileMetrics> = result
        .iter()
        .copied()
        .filter(|f| !paths.contains(f.path.as_str()))
        .collect();
    for c in changed {
        if let Some(p) = &c.parent {
            was_files.push(p);
        }
    }
    let (now, now_defs, now_kinds) = sweep_side(&now_files, setup.dead, setup.result_pack);
    let (was, was_defs, was_kinds) = sweep_side(&was_files, setup.dead, setup.parent_pack);
    let any = |l: Language| changed.iter().any(|c| c.language == l);
    let rust_moved = now_kinds
        .1
        .iter()
        .any(|(p, lib)| was_kinds.1.get(p).is_some_and(|w| w != lib));
    let ts_moved = setup.dead.kind.is_none()
        && setup.result_pack.ts_package != setup.parent_pack.ts_package
        && changed
            .iter()
            .any(|c| c.language.family() == Language::TypeScript);
    if (was_kinds.0 != now_kinds.0 && any(Language::Python)) || rust_moved || ts_moved {
        return Ok(None);
    }
    // Which definition at the parent each definition of the changed files is: the same kind and
    // name in the same file, then the same text without its name, anywhere in the changed files.
    let mut to_parent: HashMap<DefKey, DefKey> = HashMap::new();
    let mut left_was: Vec<(DefKey, String)> = Vec::new();
    let mut left_now: Vec<(DefKey, String)> = Vec::new();
    for c in changed {
        let path = c.edit.path.as_str();
        let old = was_defs.get(path).map(Vec::as_slice).unwrap_or_default();
        let new = now_defs.get(path).map(Vec::as_slice).unwrap_or_default();
        let by_key: HashMap<&DefKey, &DefKey> = old.iter().map(|(k, _)| (k, k)).collect();
        let mut used: HashSet<&DefKey> = HashSet::new();
        for (k, d) in new {
            if let Some(&o) = by_key.get(k) {
                to_parent.insert(k.clone(), o.clone());
                used.insert(o);
            } else if let Some(code) = &c.edit.after {
                left_now.push((k.clone(), bare_text(code, d)));
            }
        }
        for (k, d) in old {
            if !used.contains(k)
                && let Some(code) = &c.edit.before
            {
                left_was.push((k.clone(), bare_text(code, d)));
            }
        }
    }
    for (k, text) in left_now {
        if let Some(i) = left_was.iter().position(|(_, t)| *t == text) {
            to_parent.insert(k, left_was.remove(i).0);
        }
    }
    let parent_key = |k: &DefKey| -> Option<DefKey> {
        if paths.contains(k.0.as_str()) {
            to_parent.get(k).cloned()
        } else {
            Some(k.clone())
        }
    };
    let mut out = DeadChange::default();
    let def_of = |k: &DefKey, confidence: Option<Confidence>| -> DeadDef {
        let line = now_defs
            .get(&k.0)
            .and_then(|l| l.iter().find(|(x, _)| x == k))
            .map_or(0, |(_, d)| d.start as usize);
        DeadDef {
            path: k.0.clone(),
            name: k.2.clone(),
            line,
            kind: k.1,
            confidence,
        }
    };
    for (k, conf) in &now.dead {
        let low = *conf == Confidence::Low;
        match parent_key(k) {
            None => {
                out.added_defs.push(def_of(k, Some(*conf)));
                if low {
                    out.added_low += 1;
                } else {
                    out.added += 1;
                }
            }
            Some(pk) if was.reach.get(&pk).is_some_and(|r| r.0) => {
                let definition = def_of(k, Some(*conf));
                if setup.study && !now.allowed.contains(k) {
                    out.studying_orphaned.push(definition.clone());
                }
                out.orphaned_defs.push(definition);
                if low {
                    out.orphaned_low += 1;
                } else {
                    out.orphaned += 1;
                }
            }
            Some(_) => {}
        }
    }
    for k in &now.test_only {
        if let Some(pk) = parent_key(k)
            && was.reach.get(&pk).is_some_and(|r| r.1)
        {
            out.became_test_only += 1;
            out.became_test_only_defs.push(def_of(k, None));
        }
    }
    for list in [
        &mut out.added_defs,
        &mut out.orphaned_defs,
        &mut out.became_test_only_defs,
    ] {
        list.sort_by(|a, b| {
            (a.confidence, &a.path, a.line, &a.name).cmp(&(b.confidence, &b.path, b.line, &b.name))
        });
        list.truncate(LIST_MAX);
    }
    Ok(Some(out))
}

/// The packaging at the parent, from the result's: the same, unless the change touched a
/// metadata file (`pyproject.toml`, `setup.py`, `setup.cfg`, `package.json`) or a file without
/// an extension (maybe a script), which `changed` lists with their bytes at the parent (`None`:
/// not there).
/// Those are read again from a scratch directory holding the parent's versions. A project that
/// is itself a Python package keeps the result's packaging.
pub fn parent_packaging(
    root: &Path,
    bare: &[PathBuf],
    result_pack: &Packaging,
    changed: &[(String, Option<Vec<u8>>)],
    scratch: &Path,
) -> Result<Packaging> {
    let meta = ["pyproject.toml", "setup.py", "setup.cfg", "package.json"];
    let named = |rel: &str, n: &str| rel == n;
    let touches_meta = changed
        .iter()
        .any(|(r, _)| meta.iter().any(|m| named(r, m)));
    let touches_bare = changed
        .iter()
        .any(|(r, _)| Path::new(r).extension().is_none() && !r.contains(".git/"));
    if (!touches_meta && !touches_bare) || root.join("__init__.py").exists() {
        return Ok(result_pack.clone());
    }
    // The parent's Cargo.toml files (for the build scripts, note 34) are read from the result's
    // tree, as they are there: the part of the packaging made here is only what a change to a
    // Python metadata file or a script without an extension changes.
    let dir = crate::mine::join::scratch_tree(scratch);
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("making {} for the parent's packaging", dir.display()))?;
    let mut pack = Packaging::default();
    if touches_meta {
        for m in meta {
            let bytes = match changed.iter().find(|(r, _)| r == m) {
                Some((_, b)) => b.clone(),
                None => std::fs::read(root.join(m)).ok(),
            };
            if let Some(b) = bytes {
                std::fs::write(dir.join(m), b)
                    .with_context(|| format!("writing the parent's {m}"))?;
            }
        }
        pack = Packaging::read_with(&dir, Some((&result_pack.base, root)));
    } else {
        pack.python_distribution = result_pack.python_distribution;
        pack.python_scripts = result_pack.python_scripts;
        pack.python_entries = result_pack.python_entries.clone();
        pack.ts_package = result_pack.ts_package;
        pack.ts_entries = result_pack.ts_entries.clone();
    }
    let mut scripts: Vec<PathBuf> = Vec::new();
    if touches_bare {
        let scripts_dir = dir.join("bare");
        std::fs::create_dir_all(&scripts_dir)
            .with_context(|| format!("making {}", scripts_dir.display()))?;
        for b in bare {
            let rel = b.strip_prefix(root).ok().and_then(|r| r.to_str());
            if rel.is_some_and(|r| changed.iter().any(|(c, _)| c == r)) {
                continue;
            }
            scripts.push(b.clone());
        }
        for (i, (rel, before)) in changed.iter().enumerate() {
            if Path::new(rel).extension().is_some() {
                continue;
            }
            if let Some(b) = before {
                let f = scripts_dir.join(format!("b{i}"));
                std::fs::write(&f, b).with_context(|| format!("writing the parent's {rel}"))?;
                scripts.push(f);
            }
        }
        pack.scripts = dead::scripts::read(&scripts);
    } else {
        pack.scripts = result_pack.scripts.clone();
    }
    let _ = std::fs::remove_dir_all(&dir);
    // `Packaging::read` took the scratch tree as its root, which is gone now.
    pack.root = result_pack.root.clone();
    pack.other_roots = result_pack.other_roots.clone();
    Ok(pack)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An insertion is in the part a function shares with its copy only when the tokens on both
    /// sides of it are next to each other in the copy too (the copy has no block of its own
    /// there), and at the start and the end of the function.
    #[test]
    fn an_insertion_is_shared_only_between_tokens_that_are_next_to_each_other_in_the_copy() {
        let insert_at = |b: u32| Diff {
            removed: Vec::new(),
            inserted: vec![b],
            hunks: Vec::new(),
        };
        // Four tokens; the copy has them at 0, 1, then a block of its own, then 5, 6 (7 tokens).
        let pos = [Some(0), Some(1), Some(5), Some(6)];
        assert!(in_shared(&insert_at(1), &pos, 7), "between 0 and 1");
        assert!(
            !in_shared(&insert_at(2), &pos, 7),
            "between 1 and 5: the copy's block"
        );
        assert!(in_shared(&insert_at(3), &pos, 7), "between 5 and 6");
        // The start and the end count as shared on both sides.
        let ends = [Some(0), Some(1)];
        assert!(in_shared(&insert_at(0), &ends, 2), "at the start");
        assert!(in_shared(&insert_at(2), &ends, 2), "at the end");
        // A token that is not shared on one side.
        assert!(!in_shared(&insert_at(1), &[Some(0), None], 2));
    }
}
