//! Research only (research note 51): the 180 days before a change of each parent function its
//! exposure names, traced back along the first-parent history, as `fp-copy-history/1` for the
//! matcher of `scripts/copy-exposures`. Nothing after the parent is read. What can't be shown
//! is written as unknown, with why.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::{Commit, Request, history, selected};
use crate::change::follow::{Found, Target};
use crate::change_rows::{Exposures, differing};
use crate::exposures::{git, line};
use crate::lang::Language;
use crate::measure;
use crate::testcode::TestRules;

pub const SCHEMA: &str = "fp-copy-history/1";
/// How far before a change its history counts (note 51).
const WINDOW: i64 = 180 * 86_400;
/// A shorter line (`else:`, `return x`) says nothing about where code came from.
const TELLING: usize = 12;
/// A submodule or a link: no code to read.
const NO_FILE: &str = "incomplete:unread";
/// A file that did not parse, or a path that is not UTF-8.
const UNPARSED: &str = "incomplete:parse_error";

/// The fields read of an `fp-copy-exposures/1` record.
#[derive(Deserialize)]
struct Line {
    record: String,
    head: Option<String>,
    change: Option<String>,
    parent: Option<String>,
    time: Option<i64>,
    exposure: Option<Exposed>,
}

#[derive(Deserialize)]
struct Exposed {
    omitted: Vec<Asked>,
    candidates: Option<Vec<Asked>>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, Hash)]
struct Asked {
    path: String,
    name: String,
    ordinal: usize,
    line: usize,
    end_line: usize,
}

#[derive(Clone, Serialize)]
struct Edit {
    change: String,
    fix: bool,
}

#[derive(Serialize)]
#[serde(tag = "record", rename_all = "snake_case")]
enum Record<'a> {
    Header {
        schema: &'a str,
    },
    Function {
        parent: &'a str,
        function: &'a Asked,
        #[serde(flatten)]
        past: &'a Past,
    },
    End {
        functions: usize,
    },
}

#[derive(Serialize)]
#[serde(untagged)]
enum Past {
    Known {
        from: String,
        born: bool,
        edits: Vec<Edit>,
    },
    Unknown {
        unknown: String,
    },
}

/// What one commit took away.
#[derive(Default)]
struct Took {
    /// Why nothing is known of what left some path, if so.
    unread: Option<&'static str>,
    /// Names that fewer functions of a file have after it.
    names: HashSet<String>,
    /// Lines that a file, or the functions of a name, lost.
    lines: HashSet<String>,
}

/// The blob of `path` at `at`: none if nothing or a directory is there.
fn blob_at(repo: &Path, at: &str, path: &str) -> Result<Option<String>> {
    let listed = git(repo, &["ls-tree", "-z", at, "--", path])?;
    Ok(listed.split('\0').find_map(|entry| {
        let (meta, name) = entry.split_once('\t')?;
        let mut fields = meta.split(' ').skip(1);
        (name == path && fields.next() == Some("blob")).then(|| fields.next().map(str::to_owned))?
    }))
}

/// The text of the blob `sha`, empty for none.
fn text(repo: &Path, sha: Option<&str>) -> Result<String> {
    sha.map_or_else(
        || Ok(String::new()),
        |sha| git(repo, &["cat-file", "blob", sha]),
    )
}

/// The lines of each function name of `code`, one version of the file `path`; `None` if it
/// can't be parsed.
fn functions(path: &str, code: &str) -> Option<BTreeMap<String, Vec<Vec<String>>>> {
    let file_path = Path::new(path);
    let Some((language, grammar)) = Language::of(file_path) else {
        return Some(BTreeMap::new());
    };
    if code.is_empty() {
        return Some(BTreeMap::new());
    }
    let tests = TestRules::default();
    let file = measure::measure_file(
        file_path,
        file_path,
        code.as_bytes(),
        &tests.inputs(language, grammar, file_path, file_path, true),
    )
    .ok()
    .filter(|file| file.parse_error.is_none())?;
    let lines: Vec<&str> = code.lines().collect();
    let mut out: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for f in &file.functions {
        let body = lines
            .iter()
            .take(f.end_line)
            .skip(f.start_line.saturating_sub(1))
            .map(|l| l.trim().to_owned())
            .collect();
        out.entry(f.name.clone()).or_default().push(body);
    }
    Some(out)
}

/// Adds the telling lines `was` has more often than `is`.
fn lost<'a>(
    took: &mut HashSet<String>,
    was: impl Iterator<Item = &'a str>,
    is: impl Iterator<Item = &'a str>,
) {
    let mut kept: HashMap<&str, usize> = HashMap::new();
    for l in is {
        *kept.entry(l).or_default() += 1;
    }
    for l in was {
        match kept.get_mut(l) {
            Some(n) if *n > 0 => *n -= 1,
            _ if l.len() >= TELLING => {
                took.insert(l.to_owned());
            }
            _ => {}
        }
    }
}

/// The paths of which a side of the commit is a submodule or a link: what is there is not
/// code to compare, and `differing` leaves submodules out. `.gitmodules` or the config can
/// hide a submodule from git's diff (`ignore = all`), even one that was removed: not here.
fn not_files(repo: &Path, parent: &str, commit: &str) -> Result<HashSet<String>> {
    let raw = git(
        repo,
        &[
            "diff-tree",
            "-r",
            "--no-renames",
            "--ignore-submodules=none",
            "--raw",
            "-z",
            parent,
            commit,
        ],
    )?;
    let mut fields = raw.split('\0');
    let mut found = HashSet::new();
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        if meta
            .split(' ')
            .take(2)
            .any(|mode| mode.ends_with("160000") || mode.ends_with("120000"))
        {
            found.insert(path.to_owned());
        }
    }
    Ok(found)
}

fn took(repo: &Path, parent: &str, commit: &str) -> Result<Took> {
    let mut took = Took {
        unread: (!not_files(repo, parent, commit)?.is_empty()).then_some(NO_FILE),
        ..Took::default()
    };
    for file in differing(repo, parent, commit)? {
        // A path that is not UTF-8 can't be asked for again.
        if file.path.contains(char::REPLACEMENT_CHARACTER) {
            took.unread.get_or_insert(UNPARSED);
            continue;
        }
        // What left the file, whether fp can parse it or not: it may be in a new function.
        let old = text(repo, file.old.as_deref())?;
        let new = text(repo, file.new.as_deref())?;
        lost(
            &mut took.lines,
            old.lines().map(str::trim),
            new.lines().map(str::trim),
        );
        let (Some(was), Some(is)) = (functions(&file.path, &old), functions(&file.path, &new))
        else {
            took.unread.get_or_insert(UNPARSED);
            continue;
        };
        for (name, bodies) in was {
            let now = is.get(&name);
            if bodies.len() > now.map_or(0, Vec::len) {
                took.names.insert(name);
            }
            // Also what left a function and stayed in the file.
            lost(
                &mut took.lines,
                bodies.iter().flatten().map(String::as_str),
                now.into_iter().flatten().flatten().map(String::as_str),
            );
        }
    }
    Ok(took)
}

struct Walk<'r> {
    repo: &'r Path,
    log: Vec<Commit>,
    measure: Exposures,
    /// The functions of commit `i` looked for in its parent, and the way back.
    found: HashMap<(usize, Target), Step>,
    took: HashMap<usize, Took>,
    fixes: HashMap<usize, bool>,
}

/// What one commit did to a function it left.
#[derive(Clone)]
enum Step {
    /// It was `before`; the commit edited it or not.
    Was {
        before: Target,
        edited: bool,
    },
    /// Nothing before it can be it.
    New,
    Unknown(String),
}

fn target(place: &crate::change::follow::Place) -> Target {
    Target {
        path: place.path.clone(),
        name: place.name.clone(),
        ordinal: place.ordinal,
    }
}

fn unknown(found: &Found) -> String {
    match found {
        Found::Removed(why) | Found::Ambiguous(why) => format!("ambiguous:{why}"),
        Found::Incomplete(why) => format!("incomplete:{why}"),
        Found::Is { .. } => "edit_unknown".to_owned(),
    }
}

impl Walk<'_> {
    /// `targets` of commit `i` in its parent. A match counts only if following it forward leads
    /// back, with the same answer about the edit.
    fn back(&mut self, i: usize, targets: &[Target]) -> Result<()> {
        let missing: Vec<Target> = targets
            .iter()
            .filter(|t| !self.found.contains_key(&(i, (*t).clone())))
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let (commit, parent) = (self.log[i].id.clone(), self.log[i - 1].id.clone());
        let reverse = match self.measure.follow(&parent, &commit, &missing)? {
            Ok(found) => found,
            Err(e) => {
                eprintln!("{commit}: {e:#}");
                vec![Found::Incomplete("failed"); missing.len()]
            }
        };
        let befores: Vec<Target> = reverse
            .iter()
            .filter_map(|f| match f {
                Found::Is { place, .. } => Some(target(place)),
                _ => None,
            })
            .collect();
        let forward = if befores.is_empty() {
            Vec::new()
        } else {
            match self.measure.follow(&commit, &parent, &befores)? {
                Ok(found) => found,
                Err(e) => {
                    eprintln!("{commit}: {e:#}");
                    vec![Found::Incomplete("failed"); befores.len()]
                }
            }
        };
        let mut forward = forward.into_iter();
        for (after, found) in missing.into_iter().zip(reverse) {
            let step = match found {
                Found::Is { place, edited } => {
                    let back = forward.next().context("a function was not followed back")?;
                    match (edited, back) {
                        (
                            Some(edited),
                            Found::Is {
                                place: again,
                                edited: there,
                            },
                        ) if target(&again) == after && there == Some(edited) => Step::Was {
                            before: target(&place),
                            edited,
                        },
                        (None, _) => Step::Unknown("edit_unknown".to_owned()),
                        _ => Step::Unknown("ambiguous:one_way".to_owned()),
                    }
                }
                Found::Removed("deleted") => Step::New,
                other => Step::Unknown(unknown(&other)),
            };
            self.found.insert((i, after), step);
        }
        Ok(())
    }

    fn took(&mut self, i: usize) -> Result<&Took> {
        if !self.took.contains_key(&i) {
            let found = took(self.repo, &self.log[i - 1].id, &self.log[i].id)?;
            self.took.insert(i, found);
        }
        Ok(&self.took[&i])
    }

    fn fix(&mut self, i: usize) -> Result<bool> {
        if let Some(&fix) = self.fixes.get(&i) {
            return Ok(fix);
        }
        let text = git(
            self.repo,
            &[
                "log",
                "-1",
                "--no-show-signature",
                "--format=%s%x00%b",
                &self.log[i].id,
            ],
        )?;
        let (subject, body) = text.split_once('\0').context("git log: no message")?;
        let fix = crate::mine::git::message(subject, body).fix.is_some();
        self.fixes.insert(i, fix);
        Ok(fix)
    }

    /// The lines of the function of commit `i`, new by the matching, if it is new: no name left
    /// a file and no function lost a line it holds, so it was not renamed, moved or split off.
    /// Else why that is not shown.
    fn created(
        &mut self,
        i: usize,
        at: &Target,
    ) -> Result<std::result::Result<Vec<String>, &'static str>> {
        let repo = self.repo;
        let read = |commit: &str| -> Result<_> {
            let code = text(repo, blob_at(repo, commit, &at.path)?.as_deref())?;
            Ok(functions(&at.path, &code))
        };
        let Some(now) = read(&self.log[i].id)? else {
            return Ok(Err("incomplete:parse_error"));
        };
        let Some(body) = now.get(&at.name).and_then(|b| b.get(at.ordinal)) else {
            return Ok(Err("incomplete:not_found"));
        };
        let body = body.clone();
        // A name that was there may be the function that was given another.
        let before = read(&self.log[i - 1].id)?;
        let Some(before) = before else {
            return Ok(Err("incomplete:parse_error"));
        };
        if before.contains_key(&at.name) {
            return Ok(Err("ambiguous:name_was_there"));
        }
        let took = self.took(i)?;
        Ok(if let Some(why) = took.unread {
            Err(why)
        } else if !took.names.is_empty() {
            Err("ambiguous:another_name_left")
        } else if body.iter().any(|l| took.lines.contains(l)) {
            Err("ambiguous:lines_moved")
        } else {
            Ok(body)
        })
    }

    /// The history of each of `asked`, functions of commit `at`, for a change at `time`.
    fn trace(&mut self, at: usize, time: i64, asked: &[Asked], shallow: bool) -> Result<Vec<Past>> {
        let since = time - WINDOW;
        // The newest commit that is, with all before it, older than the window.
        let mut newest = i64::MIN;
        let old = self.log[..=at]
            .iter()
            .enumerate()
            .take_while(|(_, c)| {
                newest = newest.max(c.time);
                newest < since
            })
            .last()
            .map(|(i, _)| i);
        struct Track {
            now: Option<Target>,
            /// Where it was created, with the name and lines it had there.
            born: Option<(usize, String, Vec<String>)>,
            edits: Vec<usize>,
            end: Option<String>,
        }
        let mut tracks = Vec::with_capacity(asked.len());
        for f in asked {
            let request = Request {
                id: String::new(),
                start: self.log[at].id.clone(),
                path: f.path.clone(),
                name: f.name.clone(),
                ordinal: f.ordinal,
                line: f.line,
                end_line: f.end_line,
                until: 0,
            };
            let now = selected(self.repo, &request)?.map(|p| target(&p));
            let end = now.is_none().then(|| "incomplete:not_found".to_owned());
            tracks.push(Track {
                now,
                born: None,
                edits: Vec::new(),
                end,
            });
        }
        let mut i = at;
        while Some(i) != old && i > 0 && tracks.iter().any(|t| t.end.is_none()) {
            let changed: HashSet<String> =
                differing(self.repo, &self.log[i - 1].id, &self.log[i].id)?
                    .into_iter()
                    .map(|d| d.path)
                    .collect();
            // Where the function's path was no file, nothing says what was there.
            let unread = not_files(self.repo, &self.log[i - 1].id, &self.log[i].id)?;
            for t in tracks
                .iter_mut()
                .filter(|t| t.end.is_none() && t.born.is_none())
            {
                if t.now.as_ref().is_some_and(|n| unread.contains(&n.path)) {
                    t.end = Some(NO_FILE.to_owned());
                }
            }
            // A function new above may be one that was removed before and brought back.
            if tracks.iter().any(|t| t.end.is_none() && t.born.is_some()) {
                let took = self.took(i)?;
                for t in tracks.iter_mut().filter(|t| t.end.is_none()) {
                    if let Some((_, name, body)) = &t.born {
                        if let Some(why) = took.unread {
                            t.end = Some(why.to_owned());
                        } else if took.names.contains(name)
                            || body.iter().any(|l| took.lines.contains(l))
                        {
                            t.end = Some("ambiguous:removed_before".to_owned());
                        }
                    }
                }
            }
            let targets: Vec<Target> = tracks
                .iter()
                .filter(|t| t.end.is_none() && t.born.is_none())
                .filter_map(|t| t.now.clone())
                .filter(|t| changed.contains(&t.path))
                .collect();
            self.back(i, &targets)?;
            for t in &mut tracks {
                if t.end.is_some() || t.born.is_some() {
                    continue;
                }
                let Some(now) = t.now.clone().filter(|n| changed.contains(&n.path)) else {
                    continue;
                };
                match self.found[&(i, now.clone())].clone() {
                    Step::Was { before, edited } => {
                        if edited {
                            t.edits.push(i);
                        }
                        t.now = Some(before);
                    }
                    Step::New => match self.created(i, &now)? {
                        Ok(body) => t.born = Some((i, now.name, body)),
                        Err(why) => t.end = Some(why.to_owned()),
                    },
                    Step::Unknown(why) => t.end = Some(why),
                }
            }
            i -= 1;
        }
        let mut out = Vec::with_capacity(tracks.len());
        for t in tracks {
            // Short of the window, a shallow clone hides what would tell a creation from a move.
            let start = t
                .born
                .as_ref()
                .map(|(i, ..)| *i)
                .filter(|_| !shallow || old.is_some())
                .or(old);
            out.push(match (t.end, start) {
                (Some(unknown), _) => Past::Unknown { unknown },
                (None, None) => Past::Unknown {
                    unknown: if shallow { "shallow" } else { "history_start" }.to_owned(),
                },
                (None, Some(from)) => {
                    let mut edits = Vec::with_capacity(t.edits.len());
                    for &i in t.edits.iter().rev() {
                        edits.push(Edit {
                            change: self.log[i].id.clone(),
                            fix: self.fix(i)?,
                        });
                    }
                    Past::Known {
                        from: self.log[from].id.clone(),
                        born: t.born.is_some(),
                        edits,
                    }
                }
            });
        }
        Ok(out)
    }
}

/// Writes the history of every omitted copy and candidate of `exposures`, the text of an
/// `fp-copy-exposures/1` file of `repo`, and returns how many are unknown for each reason.
pub fn trace(
    repo: &Path,
    exposures: &str,
    out: &mut impl Write,
) -> Result<BTreeMap<String, usize>> {
    let lines: Vec<Line> = exposures
        .lines()
        .map(|l| serde_json::from_str(l).context("an exposure record"))
        .collect::<Result<_>>()?;
    let head = lines
        .first()
        .and_then(|l| l.head.clone())
        .context("no header")?;
    ensure!(
        lines.last().is_some_and(|l| l.record == "end"),
        "the exposure file is cut short"
    );
    let log = history(repo, &head)?;
    let at: HashMap<String, usize> = log
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.clone(), i))
        .collect();
    let shallow = git(repo, &["rev-parse", "--is-shallow-repository"])?.trim() == "true";
    let mut walk = Walk {
        repo,
        log,
        measure: Exposures::new(repo),
        found: HashMap::new(),
        took: HashMap::new(),
        fixes: HashMap::new(),
    };
    line(out, &Record::Header { schema: SCHEMA })?;
    let mut written = 0;
    let mut unknowns = BTreeMap::new();
    for record in lines {
        let Some(exposed) = record.exposure.filter(|e| !e.omitted.is_empty()) else {
            continue;
        };
        let (change, parent, time) = (record.change, record.parent, record.time);
        let (Some(change), Some(parent), Some(time)) = (change, parent, time) else {
            anyhow::bail!("an exposed change lacks its id, parent or time");
        };
        let start = *at.get(&parent).context("a parent is not on the history")?;
        ensure!(
            at.get(&change) == Some(&(start + 1)),
            "{change}: not the commit after its parent"
        );
        let mut seen = HashSet::new();
        let asked: Vec<Asked> = exposed
            .omitted
            .into_iter()
            .chain(exposed.candidates.into_iter().flatten())
            .filter(|f| seen.insert(f.clone()))
            .collect();
        let pasts = walk.trace(start, time, &asked, shallow)?;
        for (function, past) in asked.iter().zip(&pasts) {
            if let Past::Unknown { unknown } = past {
                *unknowns.entry(unknown.clone()).or_default() += 1;
            }
            line(
                out,
                &Record::Function {
                    parent: &parent,
                    function,
                    past,
                },
            )?;
            written += 1;
        }
    }
    line(out, &Record::End { functions: written })?;
    Ok(unknowns)
}
