//! Research only (research note 51, `scripts/copy-exposures`): the functions and definitions a
//! change met at its parent, from the same search, matching and sweep as the change measures.
//! Nothing fp reports comes from here.
//!
//! What it adds to [`super::Change`]: every edited function that had a copy, with what happened
//! to each copy; the copies the change removed; the dead definitions the changed files already
//! held; and, when a copy was left out, the parent's functions a comparator can be drawn from.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use big_code_analysis::tree_sitter::Parser;
use rayon::prelude::*;
use serde::Serialize;

use super::{Changed, DeadDef, Diff, Edit, Env, Setup, Skipped, sweep_side};
use crate::clones::{self, index};
use crate::lang::Language;
use crate::measure::FileMetrics;

/// A function of the parent, by its place there.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Function {
    pub path: String,
    /// Qualified by what holds it.
    pub name: String,
    /// Which of the functions of that name in the file it is, from 0.
    pub ordinal: usize,
    pub line: usize,
    pub end_line: usize,
    pub language: String,
    pub test: bool,
    /// Tokens as the clone search reads them; `None`: it does not read this function.
    pub tokens: Option<usize>,
}

/// What happened to a copy of an edited function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartnerState {
    /// Left out, as `copies_left_out` names it.
    Omitted,
    /// Edited too, in the shared part.
    CoEdited,
    /// The edit asked nothing of it by the measure's rules.
    NotNeeded,
    /// Not found in the result (deleted, or rewritten into something else).
    Gone,
    /// An edited literal whose copy could not be read: unknown.
    Unread,
    /// The two are too long to align: unknown.
    Unaligned,
}

#[derive(Clone, Debug, Serialize)]
pub struct Partner {
    pub function: Function,
    pub state: PartnerState,
    /// Whether any of its tokens changed (anywhere in it).
    pub edited: bool,
    /// The longest unbroken run the two shared, and the shorter one's tokens, at the parent.
    pub run: u32,
    pub tokens: u32,
}

/// An edited function that had a copy at the parent.
#[derive(Clone, Debug, Serialize)]
pub struct Member {
    pub function: Function,
    pub partners: Vec<Partner>,
}

/// What became of a clone pair of the parent with an end in a changed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PairState {
    /// One or both members were deleted.
    MemberDeleted,
    /// No longer a pair, and both now call the same function (`callee`), or one calls the other.
    SharedCall,
    /// No longer a pair, both still there, no shared call seen: not a removal.
    Diverged,
    /// A member could not be followed: unknown.
    Ambiguous,
}

#[derive(Clone, Debug, Serialize)]
pub struct GonePair {
    pub a: Function,
    pub b: Function,
    pub state: PairState,
    pub callee: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Removal {
    /// `true`: a pair was removed; `false`: none; `None`: none seen, but one is unknown.
    pub removes_copies: Option<bool>,
    /// Pairs of the parent that are not pairs in the result.
    pub pairs: Vec<GonePair>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeadStatus {
    Measured,
    /// fp has no dead-code sweep for the language.
    Unsupported,
    ParseError,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeadAtParent {
    #[serde(flatten)]
    pub definition: DeadDef,
    /// Kept on purpose by the project's configuration.
    pub allowed: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeadFile {
    pub path: String,
    pub status: DeadStatus,
    /// `None` unless measured.
    pub definitions: Option<Vec<DeadAtParent>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Dead {
    /// A file of the parent did not parse, so what reaches what may be incomplete.
    pub incomplete: bool,
    /// The changed files the parent had.
    pub files: Vec<DeadFile>,
}

/// Where a candidate comparator stands with the clone search at the parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloneStanding {
    /// In no pair.
    None,
    /// A copy, neither it nor any function it is a copy of edited by the change.
    UntouchedGroup,
    /// A copy of a function the change edited.
    EditedGroup,
}

#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    #[serde(flatten)]
    pub function: Function,
    pub clone: CloneStanding,
}

/// What a change met at its parent.
#[derive(Clone, Debug, Serialize)]
pub struct Exposure {
    pub members: Vec<Member>,
    pub omitted: Vec<Function>,
    pub co_edited: Vec<Function>,
    /// `true`: a copy was left out; `false`: none was; `None`: unknown (see `unknown`).
    pub missed: Option<bool>,
    pub removal: Removal,
    pub dead_at_parent: Dead,
    /// Functions the change did not edit that share language, test or not, and size (within a
    /// factor of √2) with an omitted one. `None` when nothing was omitted.
    pub candidates: Option<Vec<Candidate>>,
    /// Why a value above is unknown.
    pub unknown: Vec<String>,
}

/// Collects one change's [`Exposure`]; `root` is the tree the files were measured in.
pub(super) struct Collect<'a> {
    pub(super) root: &'a Path,
    /// The files, by their path, that the result holds but that are no longer read.
    pub(super) unread: &'a HashSet<String>,
    /// The files the change added or modified that are not read; they are measured only once a
    /// function is gone, and each function is looked for only once.
    pub(super) skipped: &'a [Edit],
    pub(super) measured: OnceCell<Vec<Skipped>>,
    pub(super) went_unread: RefCell<HashMap<usize, bool>>,
    pub(super) out: Option<Exposure>,
}

/// What `measure_core` knows once the index holds the parent's functions.
pub(super) struct View<'a, 'e> {
    pub(super) env: &'a Env<'e>,
    /// Holds the parent's functions.
    pub(super) index: &'a index::Index,
    pub(super) setup: &'a Setup<'a>,
    pub(super) result: &'a [&'a FileMetrics],
    pub(super) changed: &'a [Changed<'a>],
    pub(super) parent_changed: &'a [usize],
    pub(super) changed_result: &'a HashSet<usize>,
    pub(super) of_parent: &'a HashMap<usize, usize>,
    pub(super) edits_of: &'a HashMap<usize, Diff>,
    pub(super) partners: &'a HashMap<usize, Vec<(usize, clones::Pair)>>,
    /// `(edited, copy, left out)` for the copies that lacked an edit.
    pub(super) cases: Vec<(usize, usize, bool)>,
    pub(super) unread: &'a BTreeSet<(usize, usize)>,
    /// The parent's tokens and the result's, of a matched pair, comparable.
    pub(super) differs: &'a dyn Fn(usize, usize) -> bool,
}

impl View<'_, '_> {
    fn unchanged(&self, e: usize) -> bool {
        let file = self.env.entries[e].at.file as usize;
        file < self.result.len() && !self.changed_result.contains(&file)
    }

    /// The entry of the result a parent entry became.
    pub(super) fn image(&self, e: usize) -> Option<usize> {
        if self.unchanged(e) {
            Some(e)
        } else {
            self.of_parent.get(&e).copied()
        }
    }

    fn edited(&self, e: usize) -> bool {
        !self.unchanged(e) && self.of_parent.get(&e).is_none_or(|&r| (self.differs)(e, r))
    }
}

pub(super) fn relative(root: &Path, path: &str) -> String {
    Path::new(path)
        .strip_prefix(root)
        .map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned())
}

fn function(root: &Path, file: &FileMetrics, at: usize, tokens: Option<usize>) -> Function {
    let f = &file.functions[at];
    Function {
        path: relative(root, &file.path),
        name: f.name.clone(),
        ordinal: file.functions[..at]
            .iter()
            .filter(|g| g.name == f.name)
            .count(),
        line: f.start_line,
        end_line: f.end_line,
        language: file.language.name().to_owned(),
        test: f.is_test || file.is_test,
        tokens,
    }
}

/// A call: what is written before the name (`None` for a bare call) and the name.
type Call = (Option<String>, String);

/// A call with the project function it was tied to (its file and index there), if it could be.
type Tied = (Call, Option<(String, usize)>);

/// What a function calls, and what its file imports.
struct Body {
    calls: BTreeSet<Call>,
    imports: Vec<String>,
}

/// The calls written in lines `from..=to` of a file, by the parse tree, so comments and strings
/// call nothing.
fn calls(path: &str, code: &[u8], from: usize, to: usize) -> Option<Body> {
    let (_, grammar) = Language::of(Path::new(path))?;
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.tree_sitter_language().ok()?)
        .ok()?;
    let tree = parser.parse(code, None)?;
    let mut out = BTreeSet::new();
    let mut imports = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        stack.extend((0..node.child_count()).filter_map(|i| node.child(i as u32)));
        if matches!(
            node.kind(),
            "import_statement" | "import_from_statement" | "import_declaration" | "use_declaration"
        ) {
            let text = &code[node.start_byte()..node.end_byte()];
            imports.push(String::from_utf8_lossy(text).into_owned());
        }
        let row = node.start_position().row + 1;
        if !matches!(node.kind(), "call" | "call_expression") || row < from || row > to {
            continue;
        }
        let Some(mut callee) = node.child_by_field_name("function") else {
            continue;
        };
        while callee.kind() == "generic_function" {
            callee = callee.child_by_field_name("function")?;
        }
        let text = String::from_utf8_lossy(&code[callee.start_byte()..callee.end_byte()]);
        let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let (receiver, name) = match text.rfind(['.', ':']) {
            Some(i) => (
                Some(text[..i].trim_end_matches(['.', ':', '?']).to_owned()),
                &text[i + 1..],
            ),
            None => (None, text.as_str()),
        };
        if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            out.insert((receiver, name.to_owned()));
        }
    }
    Some(Body {
        calls: out,
        imports,
    })
}

/// Whether an import names every one of `words`.
fn imported(imports: &[String], words: &[&str]) -> bool {
    imports.iter().any(|text| {
        let found: HashSet<&str> = text
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .collect();
        words.iter().all(|w| found.contains(w))
    })
}

/// The class or module a function is in, as its qualified name has it; empty for a free one.
fn owner(name: &str) -> &str {
    name[..name.len() - simple(name).len()].trim_end_matches(['.', ':'])
}

fn simple(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// The lines a method, or a function kept in an object's field, starts on: what `owner` can't
/// tell from the name (a Go method, a method of an object literal).
fn method_lines(path: &str, code: &[u8]) -> Option<HashSet<usize>> {
    let (_, grammar) = Language::of(Path::new(path))?;
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.tree_sitter_language().ok()?)
        .ok()?;
    let tree = parser.parse(code, None)?;
    let mut out = HashSet::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        stack.extend((0..node.child_count()).filter_map(|i| node.child(i as u32)));
        if matches!(
            node.kind(),
            "method_declaration" | "method_definition" | "pair" | "public_field_definition"
        ) {
            out.insert(node.start_position().row + 1);
        }
    }
    Some(out)
}

/// Whether a result function is one a bare name can call.
type Free<'f> = dyn Fn(&FileMetrics, usize) -> bool + 'f;

/// What a module of this file is called: its name, or its directory's for a package's own file.
fn module(path: &str) -> &str {
    let path = Path::new(path);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if matches!(stem, "mod" | "__init__" | "index") {
        path.parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .unwrap_or_default()
    } else {
        stem
    }
}

/// The result's functions by their own name.
type Defined<'a> = HashMap<&'a str, Vec<(&'a FileMetrics, usize)>>;

/// The one project function a call can be tied to. A bare call ties to a free function, never a
/// method: the only one of its name in the caller's file, or else the only one the file imports
/// (in Go, the only one of its package). A qualified call ties to a method by its owner, or to a
/// free function by its module, which (but in Rust, where a path needs none) the file imports.
/// `None`: it can't be told.
fn target<'a>(
    call: &Call,
    imports: &[String],
    from: &FileMetrics,
    defined: &[(&'a FileMetrics, usize)],
    is_free: &Free,
) -> Option<(&'a FileMetrics, usize)> {
    let only = |found: Vec<&(&'a FileMetrics, usize)>| match found.as_slice() {
        [one] => Some(**one),
        _ => None,
    };
    let name = call.1.as_str();
    let language = from.language.family();
    match &call.0 {
        None => {
            let free = defined.iter().filter(|(f, i)| is_free(f, *i));
            let local: Vec<_> = free.clone().filter(|(f, _)| f.path == from.path).collect();
            if !local.is_empty() {
                return only(local);
            }
            only(
                free.filter(|(f, _)| {
                    if language == Language::Go {
                        Path::new(&f.path).parent() == Path::new(&from.path).parent()
                    } else {
                        imported(imports, &[name, module(&f.path)])
                    }
                })
                .collect(),
            )
        }
        Some(receiver) => {
            let external = language == Language::Rust
                && ["std", "core", "alloc"].iter().any(|root| {
                    receiver.starts_with(&format!("{root}::"))
                        || imported(imports, &[root, simple(receiver)])
                });
            if external {
                return None;
            }
            let receiver = simple(receiver);
            only(
                defined
                    .iter()
                    .filter(|(f, i)| {
                        let owner = owner(&f.functions[*i].name);
                        if owner.is_empty() {
                            is_free(f, *i)
                                && module(&f.path) == receiver
                                && (language == Language::Rust || imported(imports, &[receiver]))
                        } else {
                            simple(owner) == receiver
                        }
                    })
                    .collect(),
            )
        }
    }
}

/// A parent function in the result: its file there and its index in it.
pub(super) enum Image<'a> {
    Is(&'a FileMetrics, usize),
    Deleted,
    Unknown,
}

impl<'e> View<'_, 'e> {
    pub(super) fn file_of(&self, e: usize) -> (&'e FileMetrics, usize) {
        let at = self.env.entries[e].at;
        (self.env.files[at.file as usize], at.function as usize)
    }

    /// Where a parent function is in the result, including one now too short for the clone
    /// search to read (found by its name in the same file).
    pub(super) fn image_function(&self, e: usize) -> Image<'e> {
        let (file, at) = self.file_of(e);
        self.image_of(file, at, Some(e))
    }

    /// `image_function`, also for a parent function the clone search does not read (no `entry`).
    pub(super) fn image_of(
        &self,
        file: &'e FileMetrics,
        at: usize,
        entry: Option<usize>,
    ) -> Image<'e> {
        if let Some(r) = entry.and_then(|e| self.image(e)) {
            let (file, at) = self.file_of(r);
            return Image::Is(file, at);
        }
        let name = &file.functions[at].name;
        let results: Vec<&'e FileMetrics> = self
            .changed
            .iter()
            .filter_map(|c| c.result)
            .map(|r| self.env.files[r])
            .collect();
        let same_file = results.iter().find(|f| f.path == file.path);
        if let Some(now) = same_file {
            if now.parse_error.is_some() {
                return Image::Unknown;
            }
            // A function that another parent function became is not this one.
            let taken: HashSet<usize> = self
                .of_parent
                .values()
                .map(|&r| self.file_of(r))
                .filter(|(f, _)| f.path == now.path)
                .map(|(_, i)| i)
                .collect();
            let found: Vec<usize> = (0..now.functions.len())
                .filter(|&i| &now.functions[i].name == name && !taken.contains(&i))
                .collect();
            match found.as_slice() {
                // Unnamed functions share a name, so a name says little about which is which.
                [one] if !name.ends_with("<anonymous>") => return Image::Is(now, *one),
                [] => {}
                _ => return Image::Unknown,
            }
        }
        // A function of that name that appeared in another changed file may be this one.
        let appeared = results.iter().any(|f| {
            f.path != file.path
                && f.functions.iter().any(|g| &g.name == name)
                && !self.changed.iter().any(|c| {
                    c.edit.path == f.path
                        && c.parent
                            .as_ref()
                            .is_some_and(|p| p.functions.iter().any(|g| &g.name == name))
                })
        });
        if appeared {
            Image::Unknown
        } else {
            Image::Deleted
        }
    }

    pub(super) fn code(&self, file: &FileMetrics, after: bool) -> Option<Vec<u8>> {
        for c in self.changed {
            if c.edit.path == file.path {
                return if after {
                    c.edit.after.clone()
                } else {
                    c.edit.before.clone()
                };
            }
        }
        self.setup.read?(&file.path)
    }

    fn calls_of(&self, file: &FileMetrics, at: usize, after: bool) -> Option<Body> {
        let code = self.code(file, after)?;
        let f = &file.functions[at];
        calls(&file.path, &code, f.start_line, f.end_line)
    }

    /// What became of the parent pair `(p, q)`; `None`: still a pair.
    fn pair_state(
        &self,
        p: usize,
        q: usize,
        defined: &Defined<'e>,
        is_free: &Free,
    ) -> Option<(PairState, Option<String>)> {
        if let (Some(a), Some(b)) = (self.image(p), self.image(q)) {
            let (a, b) = if self.env.entries[a].at < self.env.entries[b].at {
                (a, b)
            } else {
                (b, a)
            };
            if clones::confirm(
                &self.env.entries[a],
                &self.env.entries[b],
                self.env.params,
                None,
                &mut None,
            )
            .is_some()
            {
                return None;
            }
        }
        let (now_p, now_q) = (self.image_function(p), self.image_function(q));
        let ((fp, ip), (fq, iq)) = match (now_p, now_q) {
            (Image::Unknown, _) | (_, Image::Unknown) => {
                return Some((PairState::Ambiguous, None));
            }
            (Image::Deleted, _) | (_, Image::Deleted) => {
                return Some((PairState::MemberDeleted, None));
            }
            (Image::Is(a, i), Image::Is(b, j)) => ((a, i), (b, j)),
        };
        if fp.parse_error.is_some() || fq.parse_error.is_some() {
            return Some((PairState::Ambiguous, None));
        }
        let (was_p, at_p) = self.file_of(p);
        let (was_q, at_q) = self.file_of(q);
        let (Some(new_p), Some(new_q), Some(old_p), Some(old_q)) = (
            self.calls_of(fp, ip, true),
            self.calls_of(fq, iq, true),
            self.calls_of(was_p, at_p, false),
            self.calls_of(was_q, at_q, false),
        ) else {
            return Some((PairState::Ambiguous, None));
        };
        // The calls that may be of a project function, with which when it can be told: a bare
        // one can only be where a free function has its name. A call of itself is left out.
        let tied = |file: &FileMetrics, at: usize, body: &Body| {
            let mut out: BTreeSet<Tied> = BTreeSet::new();
            for call in &body.calls {
                let Some(found) = defined.get(call.1.as_str()) else {
                    continue;
                };
                let free = found.iter().any(|(f, i)| is_free(f, *i));
                if call.0.is_none() && !free {
                    continue;
                }
                let to = target(call, &body.imports, file, found, is_free)
                    .map(|(f, i)| (f.path.clone(), i));
                if to
                    .as_ref()
                    .is_none_or(|(path, i)| path != &file.path || *i != at)
                {
                    out.insert((call.clone(), to));
                }
            }
            out
        };
        let (tied_p, tied_q) = (tied(fp, ip, &new_p), tied(fq, iq, &new_q));
        // Old calls are tied to the result's functions too, so "itself" is its place there.
        let (old_p, old_q) = (tied(fp, ip, &old_p), tied(fq, iq, &old_q));
        // Whether it already made this call: written the same, or tied to the same function.
        let had = |old: &BTreeSet<Tied>, call: &Call, to: &Option<(String, usize)>| {
            old.iter()
                .any(|(c, t)| c == call || (c.1 == call.1 && to.is_some() && t == to))
        };
        let mut unsure = false;
        // One now calls the other.
        for (calls, old, other, at) in [(&tied_p, &old_p, fq, iq), (&tied_q, &old_q, fp, ip)] {
            let name = simple(&other.functions[at].name);
            for (call, to) in calls {
                if call.1 == name && !had(old, call, to) {
                    match to {
                        Some((path, i)) if path == &other.path && *i == at => {
                            return Some((PairState::SharedCall, Some(name.to_owned())));
                        }
                        Some(_) => {}
                        None => unsure = true,
                    }
                }
            }
        }
        // Both now call one function.
        for (call, to) in &tied_p {
            for (other, there) in &tied_q {
                if other.1 != call.1 || (had(&old_p, call, to) && had(&old_q, other, there)) {
                    continue;
                }
                match (to, there) {
                    (Some(a), Some(b)) if a == b => {
                        return Some((PairState::SharedCall, Some(call.1.clone())));
                    }
                    (Some(_), Some(_)) => {}
                    _ => unsure = true,
                }
            }
        }
        Some(if unsure {
            (PairState::Ambiguous, None)
        } else {
            (PairState::Diverged, None)
        })
    }
}

impl Collect<'_> {
    pub(super) fn collect(&mut self, v: &View) {
        let root = self.root;
        let env = v.env;
        let entry_function = |e: usize| {
            let (file, at) = v.file_of(e);
            function(root, file, at, Some(env.entries[e].tokens.ids.len()))
        };
        let mut unknown: BTreeSet<String> = BTreeSet::new();
        for c in v.changed {
            let now = c.result.map(|r| v.result[r]);
            if now.is_some_and(|f| f.parse_error.is_some())
                || c.parent.as_ref().is_some_and(|f| f.parse_error.is_some())
            {
                unknown.insert(format!("parse_error:{}", relative(root, &c.edit.path)));
            }
        }

        let case: HashMap<(usize, usize), bool> =
            v.cases.iter().map(|&(f, p, left)| ((f, p), left)).collect();
        // Whether a parent function that is in no file read may be in one that is not: its own
        // file, or one the change put it in.
        let hidden = |e: usize| {
            self.unread.contains(&v.file_of(e).0.path)
                || v.image(e).is_none()
                    && *self.went_unread.borrow_mut().entry(e).or_insert_with(|| {
                        let skipped = self.measured.get_or_init(|| {
                            self.skipped
                                .iter()
                                .map(|s| Skipped::of(v.setup, s))
                                .collect()
                        });
                        went_unread(v, skipped, e)
                    })
        };
        let mut members = Vec::new();
        for &f in v.edits_of.keys() {
            let Some(found) = v.partners.get(&f).filter(|l| !l.is_empty()) else {
                continue;
            };
            let mut partners: Vec<Partner> = found
                .iter()
                .map(|(p, pair)| {
                    let state = match case.get(&(f, *p)) {
                        Some(true) => PartnerState::Omitted,
                        Some(false) => PartnerState::CoEdited,
                        None if v.image(*p).is_none() && hidden(*p) => PartnerState::Unread,
                        None if v.image(*p).is_none() => PartnerState::Gone,
                        None if pair.shared.is_empty() => PartnerState::Unaligned,
                        None if v.unread.contains(&(f, *p)) => PartnerState::Unread,
                        None => PartnerState::NotNeeded,
                    };
                    if matches!(state, PartnerState::Unaligned | PartnerState::Unread) {
                        unknown.insert(format!("{state:?}").to_lowercase());
                    }
                    Partner {
                        function: entry_function(*p),
                        state,
                        edited: v.edited(*p),
                        run: pair.shared.iter().map(|r| r.2).max().unwrap_or(0),
                        tokens: pair.tokens,
                    }
                })
                .collect();
            partners.sort_by(|a, b| a.function.cmp(&b.function));
            members.push(Member {
                function: entry_function(f),
                partners,
            });
        }
        members.sort_by(|a, b| a.function.cmp(&b.function));
        let in_state = |state: PartnerState| -> Vec<Function> {
            members
                .iter()
                .flat_map(|m| &m.partners)
                .filter(|p| p.state == state)
                .map(|p| p.function.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        let omitted = in_state(PartnerState::Omitted);
        let co_edited = in_state(PartnerState::CoEdited);
        // The clone pairs of the parent with an end in a changed file.
        let mut defined = Defined::new();
        for &f in v.result {
            for (i, g) in f.functions.iter().enumerate() {
                defined.entry(simple(&g.name)).or_default().push((f, i));
            }
        }
        let methods: RefCell<HashMap<String, HashSet<usize>>> = RefCell::default();
        let is_free = |f: &FileMetrics, i: usize| {
            let function = &f.functions[i];
            owner(&function.name).is_empty()
                && !methods
                    .borrow_mut()
                    .entry(f.path.clone())
                    .or_insert_with(|| {
                        v.code(f, true)
                            .and_then(|code| method_lines(&f.path, &code))
                            .unwrap_or_default()
                    })
                    .contains(&function.start_line)
        };
        // Gone from a file that was read, not only from sight.
        let gone = |e: usize| !hidden(e) && matches!(v.image_function(e), Image::Deleted);
        let mut seen = BTreeSet::new();
        let mut pairs = Vec::new();
        for &p in v.parent_changed {
            for (q, _) in env.pairs(v.index, p) {
                if !seen.insert((p.min(q), p.max(q))) {
                    continue;
                }
                let Some((mut state, callee)) = v.pair_state(p, q, &defined, &is_free) else {
                    continue;
                };
                if state == PairState::MemberDeleted && !gone(p) && !gone(q) {
                    state = PairState::Ambiguous;
                    unknown.insert("unread".to_owned());
                }
                let (mut a, mut b) = (entry_function(p), entry_function(q));
                if b < a {
                    std::mem::swap(&mut a, &mut b);
                }
                pairs.push(GonePair {
                    a,
                    b,
                    state,
                    callee,
                });
            }
        }
        pairs.sort_by(|x, y| (&x.a, &x.b).cmp(&(&y.a, &y.b)));
        let removes = pairs
            .iter()
            .any(|p| matches!(p.state, PairState::MemberDeleted | PairState::SharedCall));
        let unsure = pairs.iter().any(|p| p.state == PairState::Ambiguous)
            || unknown.iter().any(|u| u.starts_with("parse_error:"));
        // After the pairs: one that went unread leaves what was missed unknown too.
        let missed = if !omitted.is_empty() {
            Some(true)
        } else {
            unknown.is_empty().then_some(false)
        };
        if !removes && unsure {
            unknown.insert("removal".to_owned());
        }
        let removal = Removal {
            removes_copies: if removes {
                Some(true)
            } else {
                (!unsure).then_some(false)
            },
            pairs,
        };

        let candidates = (!omitted.is_empty()).then(|| candidates(root, v, &omitted));
        self.out = Some(Exposure {
            members,
            omitted,
            co_edited,
            missed,
            removal,
            dead_at_parent: dead_at_parent(root, v),
            candidates,
            unknown: unknown.into_iter().collect(),
        });
    }
}

/// Whether the change may have put the parent function `e` into a file that is not read: one it
/// added or modified has, newly, a function of its name or a copy of it. That is no proof it is
/// the same function, only a reason not to say it is gone. So is a file that can't be read
/// whole, of its language.
fn went_unread(v: &View, skipped: &[Skipped], e: usize) -> bool {
    let (file, at) = v.file_of(e);
    let name = &file.functions[at].name;
    let entry = &v.env.entries[e];
    skipped
        .iter()
        .filter(|s| s.language.family() == file.language.family())
        .any(|s| {
            let Some(after) = &s.after else { return true };
            let named = |f: &FileMetrics| f.functions.iter().filter(|g| &g.name == name).count();
            let before = s.before.as_ref();
            if !name.ends_with("<anonymous>") && named(after) > before.map_or(0, named) {
                return true;
            }
            // The copies of it a file holds, by their tokens. One more of any of them than it
            // held is new there, whatever copies it had. Numbered past every file of the
            // index, so that neither holds the other.
            let copies = |f: &FileMetrics| {
                let mut found: HashMap<Vec<u32>, usize> = HashMap::new();
                for other in
                    clones::entries_of(std::iter::once((v.env.files.len(), f)), v.env.params)
                {
                    if clones::confirm(entry, &other, v.env.params, None, &mut None).is_some() {
                        *found.entry(other.tokens.ids.clone()).or_default() += 1;
                    }
                }
                found
            };
            let held = before.map(copies).unwrap_or_default();
            copies(after)
                .iter()
                .any(|(ids, n)| held.get(ids).is_none_or(|had| had < n))
        })
}

fn candidates(root: &Path, v: &View, omitted: &[Function]) -> Vec<Candidate> {
    let env = v.env;
    let ratio = std::f64::consts::SQRT_2;
    let parent: Vec<usize> = (0..env.entries.len())
        .filter(|&e| v.unchanged(e))
        .chain(v.parent_changed.iter().copied())
        .collect();
    let edited: HashSet<usize> = parent.iter().copied().filter(|&e| v.edited(e)).collect();
    let (env_index, files) = (v.index, &env.files);
    let mut out: Vec<Candidate> = parent
        .par_iter()
        .filter_map(|&e| {
            if edited.contains(&e) {
                return None;
            }
            let at = env.entries[e].at;
            let (file, at) = (files[at.file as usize], at.function as usize);
            let n = env.entries[e].tokens.ids.len();
            let language = file.language.name();
            let alike = omitted.iter().any(|m| {
                let t = m.tokens.unwrap_or(0) as f64;
                m.language == language
                    && m.test == (file.functions[at].is_test || file.is_test)
                    && n as f64 >= t / ratio
                    && n as f64 <= t * ratio
            });
            if !alike {
                return None;
            }
            let pairs = env.pairs(env_index, e);
            let clone = if pairs.is_empty() {
                CloneStanding::None
            } else if pairs.iter().any(|(q, _)| edited.contains(q)) {
                CloneStanding::EditedGroup
            } else {
                CloneStanding::UntouchedGroup
            };
            Some(Candidate {
                function: function(root, file, at, Some(n)),
                clone,
            })
        })
        .collect();
    out.sort_by(|a, b| a.function.cmp(&b.function));
    out
}

fn dead_at_parent(root: &Path, v: &View) -> Dead {
    let reads = |l: Language| {
        matches!(
            l.family(),
            Language::Python | Language::Rust | Language::TypeScript | Language::Go
        )
    };
    let paths: HashSet<&str> = v.changed.iter().map(|c| c.edit.path.as_str()).collect();
    let mut was: Vec<&FileMetrics> = v
        .result
        .iter()
        .copied()
        .filter(|f| !paths.contains(f.path.as_str()))
        .collect();
    was.extend(v.changed.iter().filter_map(|c| c.parent.as_ref()));
    let incomplete = was.iter().any(|f| f.parse_error.is_some());
    let swept = v
        .changed
        .iter()
        .any(|c| c.parent.is_some() && reads(c.language))
        .then(|| sweep_side(&was, v.setup.dead, v.setup.parent_pack));
    let mut files: BTreeMap<PathBuf, DeadFile> = BTreeMap::new();
    for c in v.changed {
        let Some(parent) = &c.parent else { continue };
        let path = relative(root, &c.edit.path);
        let status = if !reads(c.language) {
            DeadStatus::Unsupported
        } else if parent.parse_error.is_some() || parent.dead_facts.is_none() {
            DeadStatus::ParseError
        } else {
            DeadStatus::Measured
        };
        let definitions = swept
            .as_ref()
            .filter(|_| status == DeadStatus::Measured)
            .map(|(side, defs, _)| {
                let mut out: Vec<DeadAtParent> = defs
                    .get(&c.edit.path)
                    .into_iter()
                    .flatten()
                    .filter_map(|(k, d)| {
                        let confidence = side.dead.get(k)?;
                        Some(DeadAtParent {
                            definition: DeadDef {
                                path: path.clone(),
                                name: k.2.clone(),
                                line: d.start as usize,
                                kind: k.1,
                                confidence: Some(*confidence),
                            },
                            allowed: side.allowed.contains(k),
                        })
                    })
                    .collect();
                out.sort_by(|a, b| {
                    (a.definition.line, &a.definition.name)
                        .cmp(&(b.definition.line, &b.definition.name))
                });
                out
            });
        files.insert(
            PathBuf::from(&path),
            DeadFile {
                path,
                status,
                definitions,
            },
        );
    }
    Dead {
        incomplete,
        files: files.into_values().collect(),
    }
}
