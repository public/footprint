//! Small repeated rules: expression subtrees that occur in two or more functions (research
//! note 33).
//!
//! Detector 2 of 2 beside the function clones (`crate::clones`): NIL is weak on very short code
//! (Baxter et al., ICSM 1998), and the rules that cost most to copy are often a single
//! expression. Each function's expression subtrees are hashed bottom-up after normalising
//! (`subtrees`); a hash found in two or more functions is a group, and a group that is only part
//! of a larger group is left out. A group is within one language, since code in two can't share
//! the rule; TypeScript and JavaScript are one (`Language::family`: one grammar family, resolver
//! and idiom table). Idioms (`idioms`) rank the groups: a pattern found in many
//! unrelated projects is how the language is written, not a rule of this one.

pub mod idioms;
pub mod subtrees;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use crate::lang::Language;
use crate::measure::FileMetrics;
pub use subtrees::{HASH_VERSION, Paths};

/// How paths of names are hashed, and so how many groups there are (set on the clean/messy
/// pairs). `FP_REPEATS_PATHS=field|path` overrides it for trials.
pub fn paths() -> Paths {
    match std::env::var("FP_REPEATS_PATHS").as_deref() {
        Ok("field") => Paths::Field,
        Ok("path") => Paths::Whole,
        _ => Paths::Field,
    }
}

/// What decides a group.
#[derive(Clone, Debug)]
pub struct Params {
    /// A rule is repeated when it occurs in this many functions.
    pub min_functions: usize,
}

impl Default for Params {
    fn default() -> Self {
        Params { min_functions: 2 }
    }
}

/// Where a rule occurs: a function and its lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Occurrence {
    /// Index in the project's files, and in the file's functions.
    pub file: u32,
    pub function: u32,
    pub line: u32,
    pub end_line: u32,
}

/// One rule found in two or more functions of one language.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// The normalised expression's hash (stable while `HASH_VERSION` is).
    pub pattern: u64,
    /// Nodes of the expression (`subtrees`).
    pub nodes: u32,
    /// How many functions it is in.
    pub functions: usize,
    /// In how many of the projects the idiom table was built from the pattern occurs (0 when it
    /// is in none); `None` when the language has no table: not weighted, which is not 0.
    pub projects: Option<u32>,
    pub occurrences: Vec<Occurrence>,
}

/// What the detector found in a project, most specific groups first.
#[derive(Clone, Debug, Default)]
pub struct Repeats {
    pub groups: Vec<Group>,
}

/// One place of a rule, as `fp --json` lists it for a file.
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Place {
    /// The group, as an index in `Repeats::groups` (the same rule has the same number in every
    /// file of the report).
    pub rule: usize,
    /// The group's pattern, as hex.
    pub pattern: String,
    pub function: String,
    pub line: u32,
    pub end_line: u32,
    /// Functions the rule is in, over the project.
    pub functions: usize,
    /// Projects of the idiom table it is in; absent when the language has no table.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projects: Option<u32>,
}

/// The repeated rules among the project's functions.
pub fn detect(files: &[FileMetrics], p: &Params) -> Repeats {
    let refs: Vec<&FileMetrics> = files.iter().collect();
    detect_refs(&refs, p)
}

/// `detect` on files borrowed from elsewhere (the change measures' two sides).
pub fn detect_refs(files: &[&FileMetrics], p: &Params) -> Repeats {
    type At = (u32, u32, u32, u32, u64);
    // A rule is a pattern within one language: the hash alone doesn't tell them apart.
    let mut by_hash: HashMap<(Language, u64), Vec<At>> = HashMap::new();
    let mut nodes: HashMap<(Language, u64), u32> = HashMap::new();
    for (fi, file) in files.iter().enumerate() {
        if file.is_test {
            continue;
        }
        for t in &file.clone_tokens {
            let Some(f) = file.functions.get(t.function) else {
                continue;
            };
            if f.is_test {
                continue;
            }
            for s in &t.subs {
                let key = (file.language.family(), s.hash);
                by_hash.entry(key).or_default().push((
                    fi as u32,
                    t.function as u32,
                    s.line,
                    s.end_line,
                    s.parent,
                ));
                // The smallest count of the hash: the same hash can carry different raw counts
                // (a local is 1 node, a collapsed private path 3), and the file order must not decide.
                nodes
                    .entry(key)
                    .and_modify(|n| *n = (*n).min(s.nodes))
                    .or_insert(s.nodes);
            }
        }
    }
    let functions =
        |at: &[At]| -> usize { at.iter().map(|a| (a.0, a.1)).collect::<BTreeSet<_>>().len() };
    let repeated: BTreeSet<(Language, u64)> = by_hash
        .iter()
        .filter(|(_, at)| functions(at) >= p.min_functions)
        .map(|(k, _)| *k)
        .collect();
    let mut groups = Vec::new();
    for key in &repeated {
        let (language, h) = *key;
        let at = &by_hash[key];
        // Part of one larger rule that repeats, everywhere it occurs: reported as the larger.
        // Inside two different larger rules it is a rule of its own that they share.
        let parent = at[0].4;
        if parent != 0 && at.iter().all(|a| a.4 == parent) && repeated.contains(&(language, parent))
        {
            continue;
        }
        let mut occurrences: Vec<Occurrence> = at
            .iter()
            .map(|a| Occurrence {
                file: a.0,
                function: a.1,
                line: a.2,
                end_line: a.3,
            })
            .collect();
        occurrences.sort_unstable();
        occurrences.dedup();
        groups.push(Group {
            pattern: h,
            nodes: nodes[key],
            functions: functions(at),
            projects: idioms::projects(language, h),
            occurrences,
        });
    }
    // Rules that are the project's own first, then the larger and more widely repeated.
    groups.sort_by(|a, b| {
        a.projects
            .unwrap_or(0)
            .cmp(&b.projects.unwrap_or(0))
            .then(b.functions.cmp(&a.functions))
            .then(b.nodes.cmp(&a.nodes))
            .then(a.pattern.cmp(&b.pattern))
    });
    Repeats { groups }
}

/// Writes what `repeats` found into the files: each file's places of rules, and the lines they
/// cover.
pub fn annotate(files: &mut [FileMetrics], repeats: &Repeats) {
    let mut per_file: BTreeMap<u32, Vec<Place>> = BTreeMap::new();
    for (rule, g) in repeats.groups.iter().enumerate() {
        for o in &g.occurrences {
            let Some(f) = files[o.file as usize].functions.get(o.function as usize) else {
                continue;
            };
            per_file.entry(o.file).or_default().push(Place {
                rule,
                pattern: format!("{:016x}", g.pattern),
                function: f.name.clone(),
                line: o.line,
                end_line: o.end_line,
                functions: g.functions,
                projects: g.projects,
            });
        }
    }
    for (fi, file) in files.iter_mut().enumerate() {
        file.repeats_run = true;
        let mut places = per_file.remove(&(fi as u32)).unwrap_or_default();
        places.sort_by_key(|p| (p.line, p.rule));
        let mut lines: Vec<u32> = places.iter().flat_map(|p| p.line..=p.end_line).collect();
        lines.sort_unstable();
        lines.dedup();
        file.repeated_rules =
            Some(places.iter().map(|p| p.rule).collect::<BTreeSet<_>>().len() as u64);
        file.rule_lines = Some(lines.len() as u64);
        file.repeats = places;
    }
}

/// Finds the repeated rules in `files` and writes them into the files.
pub fn find(files: &mut [FileMetrics], p: &Params) -> Repeats {
    let repeats = detect(files, p);
    annotate(files, &repeats);
    repeats
}
