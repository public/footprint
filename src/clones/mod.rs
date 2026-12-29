//! Duplicated functions: NIL-style clone detection (Nakagawa, Higo and Kusumoto, ESEC/FSE
//! 2021, reimplemented here; research note 32).
//!
//! 1. Each function's body becomes a sequence of normalised tokens (`tokens`).
//! 2. An inverted index of token n-grams proposes pairs of functions that share enough of
//!    them (`index`).
//! 3. The longest common subsequence of the two sequences confirms a pair (`lcs`): it finds
//!    copies that were pasted and then edited (gapped, Type-3), which a search for unbroken
//!    shared runs doesn't.
//!
//! Similar pairs don't chain: if A resembles B and B resembles C, A and C may share nothing.
//! The pairs, and which tokens each shares, are what's kept; a group joins functions only
//! where most of its members resemble each other (`groups`).

pub mod advice;
pub mod groups;
pub mod history;
pub mod index;
pub mod lcs;
pub mod tokens;

use rayon::prelude::*;
use serde::Serialize;

use crate::measure::FileMetrics;
use tokens::{DATA, FnTokens};

/// Functions with fewer tokens than this are not compared: small functions of one shape look
/// alike without being copies of each other.
pub const MIN_TOKENS: usize = 50;

/// What decides a pair: the trial's settings (note 32), to be set from recall on injected copies
/// and from reading reported pairs.
#[derive(Clone, Debug)]
pub struct Params {
    /// Tokens per n-gram.
    pub gram: usize,
    /// Functions with fewer tokens are left out (at least [`MIN_TOKENS`]: the tokeniser drops
    /// the shorter ones, so a lower value changes nothing).
    pub min_tokens: usize,
    /// Functions with more tokens are left out (the cost of comparing grows with the product).
    pub max_tokens: usize,
    /// Candidates share this much of the n-grams of the one with fewer.
    pub share: f64,
    /// A pair is a copy at this much of the shorter function in the longest common subsequence.
    pub similarity: f64,
    /// An n-gram in this many functions or fewer is specific to them (what copies share and
    /// functions of one shape don't).
    pub rare: usize,
    /// Candidates share at least this much of the shorter one's n-grams in n-grams that are rare
    /// (pairs that `rare` 16 would add, read: 5% real in microforge, 45% in wicket).
    pub min_rare_share: f64,
    /// ... unless they share at least this much of the shorter one's n-grams, rare or not:
    /// code pasted into many places has no rare n-grams, every copy's are in all the others.
    ///
    /// Limit: copies each edited a little, in more than `rare` (8) places, are partly missed,
    /// more so the shorter they are (one changed token breaks up to 5 n-grams). Planted copies
    /// with edits of their own (tests/g2/clones.rs): a 130-token function, 12 or 20 copies with 1
    /// edit each, all found; with 2 edits each 85% of the pairs for 12 copies and 1% for 20; a
    /// 57-token function, 12 copies with 1 edit each, 76%. `rare` 16 finds all of them but adds
    /// pairs (footprint 93 to 108, microforge 229 to 352, wicket 2,203 to 2,529); 20 read of each
    /// added set: 5% real in microforge, 45% in wicket.
    pub strong_share: f64,
    /// The shorter function has at least this share of the longer one's tokens: a short
    /// function is a subsequence of a long one by chance.
    pub min_ratio: f64,
    /// Functions with more than this share of data tokens (blanked names, literals, separators)
    /// are tables, not logic.
    pub max_data: f64,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            gram: 5,
            min_tokens: MIN_TOKENS,
            max_tokens: 10_000,
            share: 0.1,
            similarity: 0.93,
            min_ratio: 0.25,
            rare: 8,
            min_rare_share: 0.02,
            strong_share: 0.9,
            max_data: 0.8,
        }
    }
}

/// A function: its file's index in the project's files, and its index among the file's
/// functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct FnRef {
    pub file: u32,
    pub function: u32,
}

/// Two functions that are copies of each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub a: FnRef,
    pub b: FnRef,
    /// Length of their longest common subsequence.
    pub lcs: u32,
    /// `lcs` over the tokens of the shorter.
    pub similarity: f64,
    /// Tokens of the shorter of the two, and of the longer.
    pub tokens: u32,
    pub longer: u32,
    /// The tokens they share, as runs `(first token in a, first in b, length)`; empty when the
    /// functions are too long to align.
    pub shared: Vec<(u32, u32, u32)>,
}

/// What the detector found in a project.
#[derive(Clone, Debug, Default)]
pub struct Clones {
    pub pairs: Vec<Pair>,
    pub groups: Vec<Vec<FnRef>>,
}

/// One copy of a function, as `fp --json` lists it.
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Copy {
    pub path: String,
    pub function: String,
    pub line: usize,
    pub similarity: f64,
    /// Lines of this function that the pair shares tokens on.
    pub shared_lines: u64,
    /// The most tokens of an unbroken run the two share, and the tokens of the shorter one.
    pub run: u32,
    pub tokens: u32,
}

pub(crate) struct Entry<'a> {
    pub(crate) at: FnRef,
    pub(crate) tokens: &'a FnTokens,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) fn entries<'a>(files: &'a [FileMetrics], p: &Params) -> Vec<Entry<'a>> {
    entries_of(files.iter().enumerate(), p)
}

/// The entries of files given with the index each is known by (`FnRef::file`).
pub(crate) fn entries_of<'a>(
    files: impl Iterator<Item = (usize, &'a FileMetrics)>,
    p: &Params,
) -> Vec<Entry<'a>> {
    let mut out = Vec::new();
    for (fi, file) in files {
        for t in &file.clone_tokens {
            let Some(f) = file.functions.get(t.function) else {
                continue;
            };
            let n = t.ids.len();
            let data = t.ids.iter().filter(|&&i| i & DATA != 0).count();
            if f.is_test
                || file.is_test
                || n < p.min_tokens
                || n > p.max_tokens
                || data as f64 > p.max_data * n as f64
            {
                continue;
            }
            out.push(Entry {
                at: FnRef {
                    file: fi as u32,
                    function: t.function as u32,
                },
                tokens: t,
                start: f.start_line,
                end: f.end_line,
            });
        }
    }
    out
}

/// Whether one function is in the other (a nested function is part of its outer one).
pub(crate) fn nested(a: &Entry<'_>, b: &Entry<'_>) -> bool {
    a.at.file == b.at.file && a.start <= b.end && b.start <= a.end
}

/// The copies among the project's functions.
pub fn detect(files: &[FileMetrics], p: &Params) -> Clones {
    let entries = entries(files, p);
    let grams: Vec<Vec<u64>> = entries
        .par_iter()
        .map(|e| index::grams(&e.tokens.ids, p.gram))
        .collect();
    let mut idx = index::Index::new();
    for (i, g) in grams.iter().enumerate() {
        idx.insert(i as u32, g);
    }
    let mut pairs: Vec<Pair> = (0..entries.len())
        .into_par_iter()
        .flat_map_iter(|i| {
            let candidates = idx.candidates(i as u32, &grams[i], p.share, p.rare);
            let mut masks: Option<lcs::Masks> = None;
            let mut out = Vec::new();
            for (j, shared_grams, rare_grams) in candidates {
                let smaller_grams = grams[i].len().min(grams[j as usize].len()).max(1);
                if let Some(pair) = confirm(
                    &entries[i],
                    &entries[j as usize],
                    p,
                    Some((smaller_grams, shared_grams, rare_grams)),
                    &mut masks,
                ) {
                    out.push(pair);
                }
            }
            out
        })
        .collect();
    pairs.sort_by_key(|p| (p.a, p.b));
    let groups = groups::groups(&pairs);
    Clones { pairs, groups }
}

/// Whether `a` and `b` are copies, and how they share their tokens. With `index` (the smaller
/// of their n-gram counts, the n-grams they share and those of them that are rare) the search's
/// own filters apply; without, the two are compared directly (the length ratio and the longest
/// common subsequence alone). `masks` holds `a`'s, built when first needed.
pub(crate) fn confirm(
    a: &Entry<'_>,
    b: &Entry<'_>,
    p: &Params,
    index: Option<(usize, u32, u32)>,
    masks: &mut Option<lcs::Masks>,
) -> Option<Pair> {
    if nested(a, b) {
        return None;
    }
    let (la, lb) = (a.tokens.ids.len(), b.tokens.ids.len());
    if (la.min(lb) as f64) < p.min_ratio * la.max(lb) as f64 {
        return None;
    }
    if let Some((smaller_grams, shared_grams, rare_grams)) = index
        && f64::from(rare_grams) < p.min_rare_share * smaller_grams as f64
        && f64::from(shared_grams) < p.strong_share * smaller_grams as f64
    {
        return None;
    }
    let masks = masks.get_or_insert_with(|| lcs::Masks::new(&a.tokens.ids));
    let len = masks.lcs(&b.tokens.ids);
    let shorter = la.min(lb);
    let similarity = len as f64 / shorter as f64;
    if similarity < p.similarity {
        return None;
    }
    let shared = masks.align(&a.tokens.ids, &b.tokens.ids);
    Some(Pair {
        a: a.at,
        b: b.at,
        lcs: len as u32,
        similarity,
        tokens: shorter as u32,
        longer: la.max(lb) as u32,
        shared: shared.unwrap_or_default(),
    })
}

/// The lines of a function (1-based) that `runs` covers, given which side of the pair it is.
fn shared_lines(
    t: &FnTokens,
    start_line: usize,
    runs: &[(u32, u32, u32)],
    first: bool,
) -> Vec<u32> {
    let mut lines: Vec<u32> = Vec::new();
    for &(x, y, n) in runs {
        let from = if first { x } else { y } as usize;
        for k in from..from + n as usize {
            if let Some(r) = t.rows.get(k) {
                let line = (start_line + usize::from(*r)) as u32;
                if lines.last() != Some(&line) {
                    lines.push(line);
                }
            }
        }
    }
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// The most copies `fp --json` lists for one function, most similar first.
pub const MAX_COPIES: usize = 20;

/// Writes what `clones` found into the files: each function's copies and duplicated lines,
/// each file's duplicated lines and share.
pub fn annotate(files: &mut [FileMetrics], clones: &Clones) {
    for f in files.iter_mut() {
        f.clones_run = true;
    }
    // Where each function's tokens are among its file's.
    let slots: Vec<std::collections::HashMap<usize, usize>> = files
        .iter()
        .map(|f| {
            f.clone_tokens
                .iter()
                .enumerate()
                .map(|(i, t)| (t.function, i))
                .collect()
        })
        .collect();
    let mut per_file: Vec<Vec<u32>> = vec![Vec::new(); files.len()];
    let mut per_fn: std::collections::HashMap<FnRef, Vec<u32>> = Default::default();
    type Seen = (f64, FnRef, u64, u32, u32);
    let mut copies: std::collections::HashMap<FnRef, Vec<Seen>> = Default::default();
    for pair in &clones.pairs {
        for (me, other, first) in [(pair.a, pair.b, true), (pair.b, pair.a, false)] {
            let mf = &files[me.file as usize];
            let (Some(mine), Some(slot)) = (
                mf.functions.get(me.function as usize),
                slots[me.file as usize].get(&(me.function as usize)),
            ) else {
                continue;
            };
            let lines = shared_lines(
                &mf.clone_tokens[*slot],
                mine.start_line,
                &pair.shared,
                first,
            );
            copies.entry(me).or_default().push((
                pair.similarity,
                other,
                lines.len() as u64,
                pair.shared.iter().map(|r| r.2).max().unwrap_or(0),
                pair.tokens,
            ));
            per_file[me.file as usize].extend_from_slice(&lines);
            per_fn.entry(me).or_default().extend(lines);
        }
    }
    for (at, mut list) in copies {
        list.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let total = list.len();
        let shown: Vec<Copy> = list
            .into_iter()
            .take(MAX_COPIES)
            .filter_map(|(similarity, other, shared, run, tokens)| {
                let of = &files[other.file as usize];
                let theirs = of.functions.get(other.function as usize)?;
                Some(Copy {
                    path: of.path.clone(),
                    function: theirs.name.clone(),
                    line: theirs.start_line,
                    similarity: (similarity * 1000.0).round() / 1000.0,
                    shared_lines: shared,
                    run,
                    tokens,
                })
            })
            .collect();
        let f = &mut files[at.file as usize].functions[at.function as usize];
        f.copy_count = total;
        f.copies = shown;
    }
    for (fi, file) in files.iter_mut().enumerate() {
        per_file[fi].sort_unstable();
        per_file[fi].dedup();
        file.duplicated_lines = per_file[fi].len() as u64;
        file.duplicated_share = if file.sloc == 0 {
            0.0
        } else {
            file.duplicated_lines as f64 / file.sloc as f64
        };
        for (i, f) in file.functions.iter_mut().enumerate() {
            f.duplicated_lines = per_fn
                .get_mut(&FnRef {
                    file: fi as u32,
                    function: i as u32,
                })
                .map_or(0, |l| {
                    l.sort_unstable();
                    l.dedup();
                    l.len() as u64
                });
        }
    }
}

/// Finds the copies in `files` and writes them into the files.
pub fn find(files: &mut [FileMetrics], p: &Params) -> Clones {
    let compared: Vec<(FnRef, usize)> = entries(files, p)
        .iter()
        .map(|e| (e.at, e.tokens.ids.len()))
        .collect();
    for (at, n) in compared {
        files[at.file as usize].functions[at.function as usize].compared_tokens = n;
    }
    let clones = detect(files, p);
    annotate(files, &clones);
    clones
}
