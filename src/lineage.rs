//! Research only (research note 51): follows chosen functions of a parent snapshot along the
//! first-parent history, for `scripts/copy-exposures`. The schema is described there.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::change::follow::{Found, Place, Target, place};
use crate::change_rows::{Exposures, differing};
use crate::exposures::{git, line};
use crate::lang::Language;
use crate::measure;
use crate::testcode::TestRules;

pub mod history;

pub const SCHEMA: &str = "fp-copy-lineage/1";

/// One function to follow: a function of `fp-copy-exposures/1` at the snapshot `start` (the
/// change's parent), as it names it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    /// Full commit id.
    pub start: String,
    pub path: String,
    pub name: String,
    pub ordinal: usize,
    pub line: usize,
    pub end_line: usize,
    /// Commits of this Unix time or later are outside the follow-up.
    pub until: i64,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// The last commit read, a full id.
    pub end: String,
    /// The Unix time `end` was the head at: a follow-up past it is not complete.
    pub observed: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Followed,
    Removed,
    Ambiguous,
    Incomplete,
}

#[derive(Clone, Debug, Serialize)]
struct At {
    change: String,
    time: i64,
    merge: bool,
    in_window: bool,
}

/// A commit that edited the function, or moved or renamed it.
#[derive(Clone, Debug, Serialize)]
struct Event {
    #[serde(flatten)]
    at: At,
    /// `None`: a rename left it open.
    edited: Option<bool>,
    place: Place,
}

#[derive(Serialize)]
#[serde(tag = "record", rename_all = "snake_case")]
enum Record<'a> {
    Header {
        schema: &'a str,
        fp_version: &'a str,
        end: &'a str,
        observed: i64,
        shallow: bool,
    },
    Function {
        id: &'a str,
        start: &'a str,
        until: i64,
        selected: &'a Place,
        outcome: Outcome,
        /// Why it is not `followed`.
        reason: Option<&'a str>,
        /// First-parent commits after `start` it was followed through.
        commits: usize,
        /// Where it last was.
        last: Option<&'a Place>,
        /// The commit it could not be followed through.
        stopped: Option<&'a At>,
        events: &'a [Event],
    },
    End {
        functions: usize,
    },
}

struct Commit {
    id: String,
    time: i64,
    parent: Option<String>,
    merge: bool,
}

struct Track {
    selected: Place,
    /// The positions of the first and, exclusively, last commit to follow it through.
    from: usize,
    to: usize,
    now: Option<Place>,
    end: Option<(Outcome, &'static str)>,
    stopped: Option<At>,
    commits: usize,
    events: Vec<Event>,
}

/// The function `request` names, if its file at `start` has it at those lines.
fn selected(repo: &Path, request: &Request) -> Result<Option<Place>> {
    let path = Path::new(&request.path);
    let Some((language, grammar)) = Language::of(path) else {
        return Ok(None);
    };
    let listed = git(
        repo,
        &["ls-tree", "-z", &request.start, "--", &request.path],
    )?;
    let Some(blob) = listed
        .split('\0')
        .find_map(|l| l.split_once('\t').filter(|(_, p)| *p == request.path))
        .and_then(|(meta, _)| meta.split(' ').nth(2))
    else {
        return Ok(None);
    };
    let code = git(repo, &["cat-file", "blob", blob])?;
    let tests = TestRules::default();
    let Ok(file) = measure::measure_file(
        path,
        path,
        code.as_bytes(),
        &tests.inputs(language, grammar, path, path, true),
    ) else {
        return Ok(None);
    };
    let found = (0..file.functions.len())
        .filter(|&i| file.functions[i].name == request.name)
        .nth(request.ordinal);
    Ok(found
        .map(|i| place(Path::new(""), &file, i))
        .filter(|p| p.line == request.line && p.end_line == request.end_line))
}

fn history(repo: &Path, end: &str) -> Result<Vec<Commit>> {
    let resolved = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{end}^{{commit}}"),
        ],
    )?;
    ensure!(
        resolved.trim() == end,
        "the end must be a full commit id: {end:?}"
    );
    let log = git(
        repo,
        &[
            "rev-list",
            "--first-parent",
            "--reverse",
            "--no-commit-header",
            "--format=%H %ct %P",
            end,
        ],
    )?;
    log.lines()
        .map(|l| {
            let mut fields = l.split(' ').filter(|f| !f.is_empty());
            let id = fields.next().context("git rev-list: no commit")?.to_owned();
            let time = fields.next().context("git rev-list: no time")?.parse()?;
            let parent = fields.next().map(str::to_owned);
            let merge = fields.next().is_some();
            Ok(Commit {
                id,
                time,
                parent,
                merge,
            })
        })
        .collect()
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

/// Whether `path` is one of `not_files`, or lies in a directory that is one.
fn within(not_files: &HashSet<String>, path: &str) -> bool {
    not_files.contains(path)
        || path
            .match_indices('/')
            .any(|(at, _)| not_files.contains(&path[..at]))
}

/// Writes one record per request, in their order. A git failure is an error: what was written
/// is then incomplete (it has no `end` record).
pub fn follow(
    repo: &Path,
    requests: &[Request],
    options: &Options,
    out: &mut impl Write,
) -> Result<()> {
    let log = history(repo, &options.end)?;
    let at: HashMap<&str, usize> = log
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), i))
        .collect();
    let mut tracks = Vec::with_capacity(requests.len());
    for request in requests {
        let asked = Place {
            path: request.path.clone(),
            name: request.name.clone(),
            ordinal: request.ordinal,
            line: request.line,
            end_line: request.end_line,
        };
        let mut track = Track {
            selected: asked,
            from: 0,
            to: 0,
            now: None,
            end: None,
            stopped: None,
            commits: 0,
            events: Vec::new(),
        };
        match at.get(request.start.as_str()) {
            None => track.end = Some((Outcome::Incomplete, "start_not_on_history")),
            Some(&start) => {
                track.from = start + 1;
                // Through the last commit inside the follow-up, whatever the order of times.
                track.to = log
                    .iter()
                    .rposition(|c| c.time < request.until)
                    .map_or(0, |i| i + 1);
                track.now = selected(repo, request)?;
                if track.now.is_none() {
                    track.end = Some((Outcome::Incomplete, "not_found"));
                }
            }
        }
        tracks.push(track);
    }

    let mut measure = Exposures::new(repo);
    for (i, commit) in log.iter().enumerate() {
        let active: Vec<usize> = (0..tracks.len())
            .filter(|&t| tracks[t].end.is_none() && tracks[t].from <= i && i < tracks[t].to)
            .collect();
        let Some(parent) = commit.parent.as_deref().filter(|_| !active.is_empty()) else {
            continue;
        };
        let here = |t: usize| At {
            change: commit.id.clone(),
            time: commit.time,
            merge: commit.merge,
            in_window: commit.time < requests[t].until,
        };
        let unread = not_files(repo, parent, &commit.id)?;
        // Where the function's path is no file, nothing says what became of it.
        let (lost, active): (Vec<usize>, Vec<usize>) = active.into_iter().partition(|&t| {
            tracks[t]
                .now
                .as_ref()
                .is_some_and(|now| within(&unread, &now.path))
        });
        for t in lost {
            tracks[t].end = Some((Outcome::Incomplete, "unread"));
            tracks[t].stopped = Some(here(t));
        }
        let paths: HashSet<String> = differing(repo, parent, &commit.id)?
            .into_iter()
            .map(|d| d.path)
            .collect();
        let touched: Vec<(usize, Target)> = active
            .iter()
            .filter_map(|&t| {
                let now = tracks[t].now.as_ref()?;
                paths.contains(&now.path).then(|| {
                    let target = Target {
                        path: now.path.clone(),
                        name: now.name.clone(),
                        ordinal: now.ordinal,
                    };
                    (t, target)
                })
            })
            .collect();
        // Those in no changed file are followed through; the others once matched.
        for &t in &active {
            if !touched.iter().any(|(other, _)| *other == t) {
                tracks[t].commits += 1;
            }
        }
        if touched.is_empty() {
            continue;
        }
        let targets: Vec<Target> = touched.iter().map(|(_, t)| t.clone()).collect();
        let found = match measure.follow(&commit.id, parent, &targets)? {
            Ok(found) => found,
            Err(e) => {
                eprintln!("{}: {e:#}", commit.id);
                vec![Found::Incomplete("failed"); targets.len()]
            }
        };
        for ((t, was), found) in touched.into_iter().zip(found) {
            let track = &mut tracks[t];
            let end = match found {
                Found::Is { place, edited } => {
                    track.commits += 1;
                    if edited != Some(false) || place.path != was.path || place.name != was.name {
                        track.events.push(Event {
                            at: here(t),
                            edited,
                            place: place.clone(),
                        });
                    }
                    track.now = Some(place);
                    continue;
                }
                // It may have gone where there is no code to read.
                Found::Removed("deleted") if !unread.is_empty() => (Outcome::Incomplete, "unread"),
                Found::Removed(why) => (Outcome::Removed, why),
                Found::Ambiguous(why) => (Outcome::Ambiguous, why),
                Found::Incomplete(why) => (Outcome::Incomplete, why),
            };
            track.end = Some(end);
            track.stopped = Some(here(t));
        }
    }

    let shallow = git(repo, &["rev-parse", "--is-shallow-repository"])?.trim() == "true";
    line(
        out,
        &Record::Header {
            schema: SCHEMA,
            fp_version: env!("CARGO_PKG_VERSION"),
            end: &options.end,
            observed: options.observed,
            shallow,
        },
    )?;
    for (request, track) in requests.iter().zip(&tracks) {
        let (outcome, reason) = match track.end {
            Some((outcome, reason)) => (outcome, Some(reason)),
            None if options.observed < request.until => {
                (Outcome::Incomplete, Some("window_not_observed"))
            }
            None => (Outcome::Followed, None),
        };
        line(
            out,
            &Record::Function {
                id: &request.id,
                start: &request.start,
                until: request.until,
                selected: &track.selected,
                outcome,
                reason,
                commits: track.commits,
                last: track.now.as_ref(),
                stopped: track.stopped.as_ref(),
                events: &track.events,
            },
        )?;
    }
    line(
        out,
        &Record::End {
            functions: requests.len(),
        },
    )
}
