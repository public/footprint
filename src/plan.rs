//! `fp plan`: before changing files, whether to consider refactoring them first, what else the
//! change will likely need, and where to test it. Short by design: the agent drills down with
//! `--where` (the lines behind each reason), `--why` (every finding, with its evidence) or
//! `fp show`.
//!
//! The verdict comes from the findings whose strength for a deciding purpose (footprint.toml's
//! `[decide]`, rework by default) is confidently above zero: discarded errors, paired
//! operations, configuration gates and I/O calls in the part being changed, and a complex
//! function the change edits. A finding whose confident strength is for a purpose that only
//! advises costs one line (`cost`), never the verdict.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::hazards::Spot;
use crate::overview::{Finding, Purpose, Support};
use crate::project::Project;

/// The rework findings that decide a verdict, located in the file, with how many places a
/// narrowed part needs for one to decide it (the overview's floors for a whole file).
const LOCATED: &[(&str, usize)] = &[
    ("swallowed_errors", 3),
    ("external_io", 5),
    ("config_gates", 3),
];

/// A file the agent plans to change, and optionally the part of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub path: PathBuf,
    pub part: Part,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Whole,
    Lines(usize, usize),
    Function(String),
}

impl Target {
    /// `FILE`, `FILE:START-END` or `FILE#function`.
    pub fn parse(s: &str) -> Result<Target, String> {
        if let Some((file, name)) = s.rsplit_once('#') {
            return Ok(Target {
                path: file.into(),
                part: Part::Function(name.to_owned()),
            });
        }
        if let Some((file, range)) = s.rsplit_once(':')
            && let Some((a, b)) = range.split_once('-')
            && let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>())
        {
            if a == 0 || b < a {
                return Err(format!("{s}: lines run from 1, start before end"));
            }
            return Ok(Target {
                path: file.into(),
                part: Part::Lines(a, b),
            });
        }
        Ok(Target {
            path: s.into(),
            part: Part::Whole,
        })
    }
}

/// The function `name` means: the one called exactly that, else the one whose last name
/// component is it. Several matches are an error that lists them, never a guess.
fn find_function<'a>(
    functions: &'a [crate::measure::FunctionMetrics],
    name: &str,
) -> Result<&'a crate::measure::FunctionMetrics, String> {
    let exact: Vec<_> = functions.iter().filter(|g| g.name == name).collect();
    let found = if exact.is_empty() {
        functions
            .iter()
            .filter(|g| g.name.rsplit('.').next() == Some(name))
            .collect()
    } else {
        exact
    };
    match found.as_slice() {
        [] => Err(format!("no function {name}")),
        [one] => Ok(one),
        many => {
            let list: Vec<String> = many
                .iter()
                .map(|g| format!("{} (line {})", g.name, g.start_line))
                .collect();
            Err(format!(
                "{name} is ambiguous: {}; name one in full",
                list.join(", ")
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    ConsiderRefactoring,
    FineToChange,
}

/// A finding whose confident strength only advises: what the code costs, in one line, and
/// never the verdict (footprint.toml's `[decide]` says which purposes decide).
#[derive(Clone, Debug, Serialize)]
pub struct Cost {
    pub kind: &'static str,
    pub purpose: Purpose,
    /// Its pooled strength here: the research, with this repository's own later fixes folded
    /// in where the purpose includes them and it is calibrated.
    pub mean: f64,
}

/// One reason for the verdict, in a few words.
#[derive(Clone, Debug, Serialize)]
pub struct Reason {
    pub kind: &'static str,
    pub text: String,
    /// Whether it decides the verdict: in a narrowed part, a few places don't, and a finding
    /// whose research is mixed never does (`priors`).
    pub decides: bool,
    /// Why it doesn't decide, when it doesn't: `few` places, or `mixed` research.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_back: Option<&'static str>,
    /// The lines behind it, for `--where`.
    pub spots: Vec<Spot>,
}

/// A planned file: its id, the lines judged, and whether the target named the part.
#[derive(Clone, Copy)]
struct PlannedPart {
    id: usize,
    range: Option<(usize, usize)>,
    named: bool,
    function: Option<usize>,
}

/// Whether function `n` of a file is function `outer`, or is nested in it. Nesting is read from
/// the qualified names as well as the lines: siblings can share a line.
fn is_or_is_in(functions: &[crate::measure::FunctionMetrics], n: usize, outer: usize) -> bool {
    let (inner, around) = (&functions[n], &functions[outer]);
    n == outer
        || (around.start_line <= inner.start_line
            && inner.end_line <= around.end_line
            && inner
                .name
                .strip_prefix(around.name.as_str())
                .is_some_and(|rest| rest.starts_with('.')))
}

/// Whether a definition is function `named`, or something defined in it.
fn defined_in(
    functions: &[crate::measure::FunctionMetrics],
    named: usize,
    d: &crate::dead::Dead,
) -> bool {
    let (start, end) = (d.line as usize, d.end_line as usize);
    let around = &functions[named];
    // Strictly inside its lines, so no sibling; or one of its functions, by name and place.
    (around.start_line < start && end < around.end_line)
        || functions.iter().enumerate().any(|(n, f)| {
            is_or_is_in(functions, n, named)
                && (start..=end).contains(&f.start_line)
                && f.name.rsplit(['.', ':']).next() == Some(d.name.as_str())
        })
}

/// A function of the planned part and its advised copies (note 37).
#[derive(Clone, Debug, Serialize)]
pub struct CopiedFunction {
    pub function: String,
    pub line: usize,
    pub copies: Vec<CopyPlace>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CopyPlace {
    #[serde(skip)]
    pub language: crate::lang::Language,
    pub path: String,
    pub line: usize,
    pub function: String,
    pub run: u32,
    pub tokens: u32,
}

impl CopiedFunction {
    /// The share of the shorter function the best copy shares in one run.
    fn best(&self) -> f64 {
        self.copies
            .iter()
            .map(|c| f64::from(c.run) / f64::from(c.tokens.max(1)))
            .fold(0.0, f64::max)
    }
}

/// One thing a measure that is still being studied says.
#[derive(Clone, Debug, Serialize)]
pub struct Studied {
    pub kind: crate::studying::Kind,
    /// Always `being_studied`.
    pub level: &'static str,
    /// The function (or for unused code the definition) it is about, and its first line.
    pub function: String,
    pub line: usize,
    /// For a repeated rule, the line of the expression.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression_line: Option<usize>,
    /// The other places: copies, or where else the expression is written.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<Place>,
    /// How often this kind was right when checked; `null` when it has not been.
    pub rate: Option<&'static crate::studying::Reading>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Place {
    pub path: String,
    pub line: usize,
    pub function: String,
}

/// What `fp plan` says about one file.
#[derive(Clone, Debug, Serialize)]
pub struct Planned {
    pub file: String,
    /// The lines judged, when narrowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<(usize, usize)>,
    pub verdict: Verdict,
    pub reasons: Vec<Reason>,
    /// What the findings whose strength only advises cost here, strongest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cost: Vec<Cost>,
    /// What its findings add up to in agent turns, for reference (never the verdict).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_turns: Option<crate::priors::ExpectedTurns>,
    /// The functions of the planned part that have near copies, best first (`Advice`: only
    /// with `[copies] advice = true`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub copies: Vec<CopiedFunction>,
    /// What measures still being studied say about the functions of the planned part, for
    /// reference only (`crate::studying`): nothing else here depends on it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub studying: Vec<Studied>,
    /// The files that changed with it most often, with the share of its changes.
    pub partners: Vec<(String, f64)>,
    /// Its other partners, below `PARTNER_MIN_SHARE`: named only with `--all`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub weak_partners: Vec<(String, f64)>,
    /// The first line fp's parser couldn't make sense of: past it, findings may be missing, so
    /// a clean result isn't one fp can vouch for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<usize>,
    /// Findings that would decide here, that it doesn't have, and that no later-fix study
    /// measured in its language, with no calibration for them here (`priors::unstudied_in`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unstudied: Vec<&'static str>,
    /// Inline tests, and the smallest test file that tests it.
    pub inline_tests: bool,
    pub test_file: Option<String>,
    /// The file is itself a test.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_test: bool,
    /// Every finding about the file, for `--why`.
    #[serde(skip)]
    pub findings: Vec<Finding>,
    /// Each of its findings' strength for the purpose that decided or advised it here, for
    /// `--why`.
    #[serde(skip)]
    pub strengths: BTreeMap<String, crate::priors::Shown>,
}

/// What `fp plan` says about a change to `targets`.
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub files: Vec<Planned>,
    /// Targets that exist but that fp doesn't measure (a README, docs, scripts, ignored paths),
    /// named once instead of failing the whole plan.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_measured: Vec<String>,
    /// Code files the change names, and with their likely partners.
    pub code_files: usize,
    pub with_partners: usize,
    /// Why the repository's committed calibration may no longer describe it, if so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_calibration: Option<String>,
    /// Where the agent findings come from, when from a published summary and not a database.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agents: Option<crate::activity_fetch::SummaryInfo>,
    /// Project guidance blocks fired by the files this plan names, in configuration order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<crate::guidance::Fired>,
}

/// Plan a change to `targets` in `project`, showing paths through `show`.
pub fn plan(
    project: &Project,
    targets: &[Target],
    show: &dyn Fn(&str) -> String,
    // Whether all of the project was measured: without that, what looks unused may be used.
    whole: bool,
) -> Result<Plan, String> {
    let overview = project.overview();
    let cal = project.repo.as_deref().and_then(crate::calibrate::load);
    let purposes = &project.config.decide.purposes;
    let mut files = Vec::new();
    let mut named = std::collections::BTreeSet::new();
    let mut partners_all = std::collections::BTreeSet::new();
    let mut match_paths = Vec::new();
    let mut not_measured = Vec::new();
    // For each planned file: its id, the part, and whether the target named the part.
    let mut planned_parts: Vec<PlannedPart> = Vec::new();
    for t in targets {
        let Some(id) = project.find(&t.path) else {
            let name = show(&t.path.to_string_lossy());
            if !not_measured.contains(&name) {
                not_measured.push(name);
            }
            continue;
        };
        let f = &project.files[id];
        match_paths.push(crate::guidance::relative_path(
            &project.base,
            Path::new(&f.path),
        ));
        let (lines, selected_function) = match &t.part {
            Part::Whole => (None, None),
            Part::Lines(a, b) => (Some((*a, *b)), None),
            Part::Function(name) => {
                let g = find_function(&f.functions, name)
                    .map_err(|e| format!("{}: {e}", t.path.display()))?;
                let index = f
                    .functions
                    .iter()
                    .position(|item| std::ptr::eq(item, g))
                    .expect("the selected function is in the file");
                (Some((g.start_line, g.end_line)), Some(index))
            }
        };
        let within = |line: usize| lines.is_none_or(|(a, b)| (a..=b).contains(&line));
        let findings: Vec<Finding> = project
            .findings_for(&overview, id)
            .into_iter()
            .cloned()
            .collect();
        let has = |kind: &str| findings.iter().any(|x| x.kind == kind);
        let spots = spots_of(&project.files[id].path).unwrap_or_default();
        let mut reasons = Vec::new();
        for &(kind, floor) in LOCATED {
            if !has(kind) {
                continue;
            }
            let here: Vec<Spot> = spots
                .iter()
                .filter(|s| s.kind == kind && within(s.line))
                .cloned()
                .collect();
            if here.is_empty() {
                continue;
            }
            let places = if kind == "config_gates" {
                here.iter()
                    .map(|s| &s.what)
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
            } else {
                here.len()
            };
            reasons.push(Reason {
                kind,
                text: reason_text(kind, &here),
                decides: lines.is_none() || places >= floor,
                held_back: None,
                spots: here,
            });
        }
        if has("paired_state") {
            let names = f.functions.iter().map(|g| g.name.as_str());
            let mut here = Vec::new();
            for (a, b) in crate::measure::operation_pairs(names) {
                let at = |n: &str| f.functions.iter().find(|g| g.name == n);
                let touched = [at(&a), at(&b)]
                    .into_iter()
                    .flatten()
                    .any(|g| lines.is_none_or(|(x, y)| g.start_line <= y && x <= g.end_line));
                if touched && let Some(g) = at(&a) {
                    here.push(Spot {
                        line: g.start_line,
                        kind: "paired_state",
                        what: format!("{a} / {b}"),
                        code: String::new(),
                    });
                }
            }
            if !here.is_empty() {
                let text = format!(
                    "{} that must be undone in step ({})",
                    count(here.len(), "paired operation"),
                    here.iter()
                        .take(2)
                        .map(|s| s.what.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                reasons.push(Reason {
                    kind: "paired_state",
                    text,
                    decides: true,
                    held_back: None,
                    spots: here,
                });
            }
        }
        // A complex function counts when the change is narrowed to it.
        if lines.is_some() {
            for x in findings.iter().filter(|x| x.kind == "complex_function") {
                if let Some(line) = x.line
                    && let Some(g) = f.functions.iter().find(|g| g.start_line == line)
                    && lines.is_some_and(|(a, b)| g.start_line <= b && a <= g.end_line)
                {
                    reasons.push(Reason {
                        kind: "complex_function",
                        decides: true,
                        held_back: None,
                        text: format!(
                            "{} has {} branches in {} lines",
                            g.name, g.cyclomatic, g.sloc
                        ),
                        spots: vec![Spot {
                            line,
                            kind: "complex_function",
                            what: g.name.clone(),
                            code: String::new(),
                        }],
                    });
                }
            }
        }
        // The research decides which findings may call for a refactor.
        for r in &mut reasons {
            if !r.decides {
                r.held_back = Some("few");
            } else if !crate::priors::decides_in(r.kind, purposes, cal.as_ref()) {
                r.decides = false;
                r.held_back = Some("mixed");
            }
        }
        // A finding whose purpose only advises says what the code costs, and never the verdict.
        let mut cost: Vec<Cost> = Vec::new();
        for x in &findings {
            if cost.iter().any(|c| c.kind == x.kind) {
                continue;
            }
            if let Some((purpose, strength)) =
                crate::priors::advises_in(x.kind, purposes, cal.as_ref())
            {
                cost.push(Cost {
                    kind: x.kind,
                    purpose,
                    mean: strength.mean,
                });
            }
        }
        cost.sort_by(|a, b| b.mean.total_cmp(&a.mean));
        // A clean result fp can't vouch for: the findings that would decide here, absent from
        // the file, that no study measured in its language. A complex function decides only in
        // a narrowed part.
        let checks: Vec<&'static str> = LOCATED
            .iter()
            .map(|&(k, _)| k)
            .chain(["paired_state"])
            .chain(lines.map(|_| "complex_function"))
            .collect();
        let unstudied: Vec<&'static str> =
            crate::priors::unstudied_in(f.language, &checks, purposes, cal.as_ref())
                .into_iter()
                .filter(|k| !reasons.iter().any(|r| r.kind == *k))
                .collect();
        let verdict = if !reasons.iter().any(|r| r.decides) {
            Verdict::FineToChange
        } else {
            Verdict::ConsiderRefactoring
        };
        let (strong, weak): (Vec<_>, Vec<_>) = project
            .history
            .as_ref()
            .map(|h| partners_of(&h[id]).take(3).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .partition(|&(_, share)| share >= PARTNER_MIN_SHARE);
        let partners: Vec<(String, f64)> = strong
            .into_iter()
            .map(|(p, share)| {
                partners_all.insert(p);
                (show(&project.files[p].path), share)
            })
            .collect();
        let weak_partners: Vec<(String, f64)> = weak
            .into_iter()
            .map(|(p, share)| (show(&project.files[p].path), share))
            .collect();
        named.insert(id);
        planned_parts.push(PlannedPart {
            id,
            range: lines,
            named: t.part != Part::Whole,
            function: selected_function,
        });
        let g = &project.graph.files[id];
        let test_file = g
            .tested_by
            .iter()
            .min_by_key(|&&t| project.files[t].code_tokens + project.files[t].test_tokens)
            .map(|&t| show(&project.files[t].path));
        files.push(Planned {
            file: show(&f.path),
            lines,
            verdict,
            reasons,
            cost,
            expected_turns: crate::priors::expected_turns(
                findings.iter().map(|x| x.kind),
                cal.as_ref(),
            ),
            copies: Vec::new(),
            studying: Vec::new(),
            partners,
            weak_partners,
            parse_error: f.parse_error,
            unstudied,
            inline_tests: g.inline_tests,
            test_file,
            is_test: f.is_test,
            strengths: findings
                .iter()
                .filter_map(|x| {
                    Some((
                        x.kind.to_owned(),
                        crate::priors::shown(x.kind, purposes, cal.as_ref())?,
                    ))
                })
                .collect(),
            findings,
        });
    }
    let advice = crate::clones::advice::Advice::new(&project.config.copies);
    if let Ok(advice) = &advice
        && advice.is_on()
    {
        for (planned, copies) in files.iter_mut().zip(copied_functions(
            project,
            &planned_parts,
            show,
            &advice.pairs(&project.files, &project.clones, &project.base),
        )) {
            planned.copies = copies;
        }
    }
    if project.config.studying.show {
        for (planned, studied) in
            files
                .iter_mut()
                .zip(studied(project, &planned_parts, show, whole))
        {
            planned.studying = studied;
        }
    }
    let code = |i: &usize| !project.files[*i].is_test;
    let code_files = named.iter().filter(|i| code(i)).count();
    let with_partners = named.union(&partners_all).filter(|i| code(i)).count();
    let stale_calibration = if project.history_unborn {
        None
    } else {
        project
            .repo
            .as_deref()
            .zip(cal.as_ref())
            .and_then(|(r, c)| crate::calibrate::stale(r, c))
    };
    Ok(Plan {
        files,
        not_measured,
        code_files,
        with_partners,
        stale_calibration,
        agents: project.agents.as_ref().and_then(|a| a.summary.clone()),
        guidance: project.guidance.fired_paths(&match_paths),
    })
}

/// The advised copies of the functions in each planned part, one list per planned file.
///
/// A copy inside a part the target names (`FILE#function`, `FILE:START-END`) is left out: the
/// agent has it in hand. A file listed whole does not say that two of its functions are copies
/// of each other, so those pairs are shown, once per run, from the function that comes first.
fn copied_functions(
    project: &Project,
    parts: &[PlannedPart],
    show: &dyn Fn(&str) -> String,
    pairs: &[crate::clones::advice::AdvisedPair],
) -> Vec<Vec<CopiedFunction>> {
    use crate::clones::FnRef;
    let overlaps = |g: &crate::measure::FunctionMetrics, range: Option<(usize, usize)>| {
        range.is_none_or(|(a, b)| g.start_line <= b && a <= g.end_line)
    };
    // A named function takes with it what is nested in it and what it is nested in.
    let related = |file: usize, named: usize, n: usize| {
        let fs = &project.files[file].functions;
        n < fs.len() && (is_or_is_in(fs, n, named) || is_or_is_in(fs, named, n))
    };
    // Whether a function lies in a planned part (or a named one).
    let in_part = |r: FnRef, named_only: bool| {
        parts.iter().any(
            |&PlannedPart {
                 id,
                 range,
                 named,
                 function,
             }| {
                (named || !named_only)
                    && id == r.file as usize
                    && function.is_none_or(|n| related(id, n, r.function as usize))
                    && project.files[id]
                        .functions
                        .get(r.function as usize)
                        .is_some_and(|g| overlaps(g, range))
            },
        )
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for &PlannedPart {
        id,
        range,
        function,
        ..
    } in parts
    {
        let f = &project.files[id];
        let mut list = Vec::new();
        for (gi, g) in f.functions.iter().enumerate() {
            let me = FnRef {
                file: id as u32,
                function: gi as u32,
            };
            if function.is_some_and(|n| !related(id, n, gi))
                || !overlaps(g, range)
                || !seen.insert(me)
            {
                continue;
            }
            let mut places: Vec<CopyPlace> = pairs
                .iter()
                .filter_map(|p| {
                    let other = if p.a == me {
                        p.b
                    } else if p.b == me {
                        p.a
                    } else {
                        return None;
                    };
                    // A pair is shown once: from the end that comes first when both are in
                    // whole files; from a named function always, because its copy in a whole
                    // file leaves the pair out on that side.
                    if other == me
                        || in_part(other, true)
                        || (in_part(other, false) && other < me && !in_part(me, true))
                    {
                        return None;
                    }
                    let of = &project.files[other.file as usize];
                    let theirs = of.functions.get(other.function as usize)?;
                    Some(CopyPlace {
                        language: of.language,
                        path: show(&of.path),
                        line: theirs.start_line,
                        function: theirs.name.clone(),
                        run: p.run,
                        tokens: p.tokens,
                    })
                })
                .collect();
            if places.is_empty() {
                continue;
            }
            let share = |c: &CopyPlace| f64::from(c.run) / f64::from(c.tokens.max(1));
            places.sort_by(|a, b| {
                share(b)
                    .total_cmp(&share(a))
                    .then_with(|| a.path.cmp(&b.path))
                    .then(a.line.cmp(&b.line))
                    .then_with(|| a.function.cmp(&b.function))
            });
            list.push(CopiedFunction {
                function: g.name.clone(),
                line: g.start_line,
                copies: places,
            });
        }
        list.sort_by(|a, b| b.best().total_cmp(&a.best()).then(a.line.cmp(&b.line)));
        out.push(list);
    }
    out
}

/// What the measures being studied say about each planned part, one list per planned file:
/// near copies, then definitions that look unused, then repeated rules.
fn studied(
    project: &Project,
    parts: &[PlannedPart],
    show: &dyn Fn(&str) -> String,
    whole: bool,
) -> Vec<Vec<Studied>> {
    use crate::clones::FnRef;
    use crate::clones::advice::Advice;
    use crate::dead::Confidence;
    use crate::studying::{self, Kind, LEVEL};
    let Ok(advice) = Advice::studied(&project.config.copies) else {
        return vec![Vec::new(); parts.len()];
    };
    // The searches compare shapes, which code of two languages can share by chance: only
    // places in the planned file's own language are named.
    let same_language = |a: usize, b: usize| {
        project.files[a].language.family() == project.files[b].language.family()
    };
    let mut pairs = advice.pairs(&project.files, &project.clones, &project.base);
    pairs.retain(|p| same_language(p.a.file as usize, p.b.file as usize));
    // With the advice on copies on, it names every one of these already.
    let copies = if project.config.copies.is_on() {
        vec![Vec::new(); parts.len()]
    } else {
        copied_functions(project, parts, show, &pairs)
    };
    // Line ranges do not prove nesting: siblings can share a boundary line.
    let within = |p: FnRef, q: FnRef| p == q;
    // Whether a repeated expression in `other` would name a copy of `me` a second time.
    // Nested functions carry their owner's name in the advice.
    let a_copy = |me: FnRef, other: FnRef| {
        let same = |p: FnRef, q: FnRef| {
            let fs = &project.files[p.file as usize].functions;
            let (p_at, q_at) = (p.function as usize, q.function as usize);
            p.file == q.file && (is_or_is_in(fs, p_at, q_at) || is_or_is_in(fs, q_at, p_at))
        };
        pairs
            .iter()
            .any(|p| (same(p.a, me) && same(p.b, other)) || (same(p.a, other) && same(p.b, me)))
    };
    let function = |r: FnRef| {
        project.files[r.file as usize]
            .functions
            .get(r.function as usize)
    };
    let in_part = |r: FnRef, named_only: bool| {
        parts.iter().any(
            |&PlannedPart {
                 id,
                 range,
                 named,
                 function: selected,
             }| {
                (named || !named_only)
                    && id == r.file as usize
                    && function(r).is_some_and(|_| {
                        let fs = &project.files[id].functions;
                        selected.is_none_or(|n| is_or_is_in(fs, r.function as usize, n))
                    })
                    && function(r).is_some_and(|g| {
                        range.is_none_or(|(a, b)| g.start_line <= b && a <= g.end_line)
                    })
            },
        )
    };
    let mut seen_unused = std::collections::BTreeSet::new();
    let mut seen_rules = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for (
        &PlannedPart {
            id,
            range,
            function: selected,
            ..
        },
        copies,
    ) in parts.iter().zip(copies)
    {
        let f = &project.files[id];
        let mut rule_patterns: Vec<(usize, u64, FnRef)> = Vec::new();
        let mut list: Vec<Studied> = copies
            .into_iter()
            .map(|c| {
                // A shared parser can compare two languages; neither language's own
                // reading describes such a mixed pair.
                let rate = c
                    .copies
                    .iter()
                    .all(|p| p.language == f.language)
                    .then(|| studying::reading(Kind::NearCopy, f.language, None))
                    .flatten();
                Studied {
                    kind: Kind::NearCopy,
                    level: LEVEL,
                    function: c.function,
                    line: c.line,
                    expression_line: None,
                    places: c
                        .copies
                        .into_iter()
                        .map(|p| Place {
                            path: p.path,
                            line: p.line,
                            function: p.function,
                        })
                        .collect(),
                    rate,
                }
            })
            .collect();
        for d in f.dead.iter().filter(|_| whole) {
            let (start, end) = (d.line as usize, d.end_line as usize);
            if d.confidence == Confidence::Low
                || selected.is_some_and(|n| !defined_in(&f.functions, n, d))
                || d.allowed
                || !range.is_none_or(|(a, b)| start <= b && a <= end)
                || !seen_unused.insert((id, start, d.name.clone()))
            {
                continue;
            }
            list.push(Studied {
                kind: Kind::Unused,
                level: LEVEL,
                function: d.name.clone(),
                line: start,
                expression_line: None,
                places: Vec::new(),
                rate: studying::reading(Kind::Unused, f.language, Some(d.confidence)),
            });
        }
        // The groups come ordered: the project's own rules first, then the more widely written.
        for (rule, group) in project.repeats.groups.iter().enumerate() {
            let at = |o: &crate::repeats::Occurrence| FnRef {
                file: o.file,
                function: o.function,
            };
            // Shown once, from the first planned place of it.
            let Some(here) = group.occurrences.iter().find(|o| {
                o.file as usize == id
                    && function(at(o)).is_some_and(|_| {
                        selected.is_none_or(|n| is_or_is_in(&f.functions, o.function as usize, n))
                    })
                    && function(at(o)).is_some_and(|g| {
                        range.is_none_or(|(a, b)| g.start_line <= b && a <= g.end_line)
                    })
            }) else {
                continue;
            };
            let me = at(here);
            let places: Vec<Place> = group
                .occurrences
                .iter()
                .filter(|o| {
                    let other = at(o);
                    project.files[id].language == project.files[other.file as usize].language
                        && !within(me, other)
                        && !in_part(other, true)
                        && !a_copy(me, other)
                })
                .filter_map(|o| {
                    Some(Place {
                        path: show(&project.files[o.file as usize].path),
                        line: o.line as usize,
                        function: function(at(o))?.name.clone(),
                    })
                })
                .collect();
            let Some(g) = function(me) else { continue };
            if places.is_empty() || !seen_rules.insert((rule, f.language)) {
                continue;
            }
            // Only join genuinely nested candidates, not unrelated expressions on one line.
            let at_line = Some(here.line as usize);
            let subs = f
                .clone_tokens
                .iter()
                .find(|t| t.function == me.function as usize)
                .map(|t| t.subs.as_slice())
                .unwrap_or(&[]);
            let contains = |child: u64, ancestor: u64| {
                let mut current = child;
                for _ in 0..subs.len() {
                    let mut matching = subs
                        .iter()
                        .filter(|s| s.hash == current && s.line == here.line);
                    let Some(sub) = matching.next() else { break };
                    // Hashes and lines alone do not distinguish two instances on one line.
                    if matching.next().is_some() || sub.parent == 0 {
                        break;
                    }
                    let parent = sub.parent;
                    if parent == ancestor {
                        return true;
                    }
                    if parent == current {
                        break;
                    }
                    current = parent;
                }
                false
            };
            let same = rule_patterns.iter().find_map(|&(index, pattern, anchor)| {
                let s = &list[index];
                (anchor == me
                    && s.line == g.start_line
                    && s.expression_line == at_line
                    && (contains(group.pattern, pattern) || contains(pattern, group.pattern)))
                .then_some(index)
            });
            if let Some(index) = same {
                let s = &mut list[index];
                for p in places {
                    if !s
                        .places
                        .iter()
                        .any(|q| q.path == p.path && q.line == p.line)
                    {
                        s.places.push(p);
                    }
                }
                continue;
            }
            rule_patterns.push((list.len(), group.pattern, me));
            list.push(Studied {
                kind: Kind::RepeatedRule,
                level: LEVEL,
                function: g.name.clone(),
                line: g.start_line,
                expression_line: at_line,
                places,
                rate: studying::reading(Kind::RepeatedRule, f.language, None),
            });
        }
        out.push(list);
    }
    out
}

/// The lines of the level "being studied": `studying::LINES` of them in the whole answer,
/// unless `all`; `left` counts those still to print, `more` those that are not.
fn studying_text(out: &mut String, list: &[Studied], all: bool, left: &mut usize, more: usize) {
    use std::fmt::Write;
    for s in list {
        if *left == 0 {
            return;
        }
        *left -= 1;
        let shown = if all { s.places.len() } else { 1 };
        let mut places: Vec<String> = s
            .places
            .iter()
            .take(shown)
            .map(|p| format!("{}, {}:{}", p.function, p.path, p.line))
            .collect();
        if s.places.len() > places.len() {
            let rest = s.places.len() - places.len();
            places.push(format!("{rest} more"));
        }
        let places = places.join(" and ");
        let what = match s.kind {
            crate::studying::Kind::NearCopy => format!("looks like {places}"),
            crate::studying::Kind::Unused => "looks unused".to_owned(),
            crate::studying::Kind::RepeatedRule => format!(
                "has an expression at line {} like one in {places}",
                s.expression_line.unwrap_or(s.line)
            ),
            _ => unreachable!("change measures are not plan measures"),
        };
        let rest = if *left == 0 && more > 0 {
            format!(" ({more} more; rerun with --all)")
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "  studying  {} (line {}) {what}; {}{rest}",
            s.function,
            s.line,
            crate::studying::rate_text(s.rate)
        );
    }
}

/// The lines of text for a file's copied functions: at most three functions and three places
/// each, unless `all`.
fn copies_text(out: &mut String, list: &[CopiedFunction], all: bool, command: &str) {
    use std::fmt::Write;
    const LINES: usize = 3;
    const PLACES: usize = 3;
    let shown = if all {
        list.len()
    } else {
        LINES.min(list.len())
    };
    for c in &list[..shown] {
        let cut = if all {
            c.copies.len()
        } else {
            PLACES.min(c.copies.len())
        };
        let mut places: Vec<String> = c.copies[..cut]
            .iter()
            .map(|p| format!("{}:{}", p.path, p.line))
            .collect();
        let rest = c.copies.len() - cut;
        let mut last = places.pop().unwrap_or_default();
        if rest > 0 {
            last.push_str(&format!(" and {rest} more"));
        }
        places.push(last);
        let _ = writeln!(
            out,
            "  copies    {} (line {}) has {}: {}; check whether the change belongs there too",
            c.function,
            c.line,
            if c.copies.len() == 1 {
                "1 near copy".to_owned()
            } else {
                format!("{} near copies", c.copies.len())
            },
            places.join(", ")
        );
    }
    if shown < list.len() {
        let more = list.len() - shown;
        let _ = writeln!(
            out,
            "  copies    and {more} more {} with near copies ({command})",
            if more == 1 { "function" } else { "functions" }
        );
    }
}

/// A file's partners with enough history to name: the files that changed with it, and their
/// share of its changes, when it has changed at least `PARTNER_MIN_CHANGES` times and they
/// together at least `PARTNER_MIN_TOGETHER`. A file changed three times, each with the command
/// that registers it, has no partners worth naming yet.
pub fn partners_of(h: &crate::history::FileHistory) -> impl Iterator<Item = (usize, f64)> + '_ {
    let enough = h.changes >= PARTNER_MIN_CHANGES;
    let changes = f64::from(h.changes.max(1));
    h.partners
        .iter()
        .filter(move |&&(_, together, _)| enough && together >= PARTNER_MIN_TOGETHER)
        .map(move |&(p, together, _)| (p, f64::from(together) / changes))
}

/// How much history a file needs before fp names its partners (`partners_of`).
pub const PARTNER_MIN_CHANGES: u32 = 8;
pub const PARTNER_MIN_TOGETHER: u32 = 4;
/// The share of a file's changes a partner must have been in before `fp plan` names it: the
/// first band where, out of sample, the partner was changed with the file more often than not
/// (docs/reference/commands.md, "Partners").
pub const PARTNER_MIN_SHARE: f64 = 0.70;

/// Parse `path` again and find its hazards' lines (outside its inline tests).
fn spots_of(path: &str) -> Option<Vec<Spot>> {
    spots_in(Path::new(path), &std::fs::read(path).ok()?)
}

/// The hazards' lines in `code`, a version of the file at `path` (outside its inline tests).
pub(crate) fn spots_in(path: &Path, code: &[u8]) -> Option<Vec<Spot>> {
    use big_code_analysis::{Ast, Source};
    let (language, grammar) = crate::lang::Language::of(path)?;
    let code = code.to_vec();
    let ast = Ast::parse(Source::new(grammar, &code)).ok()?;
    let tree = ast.as_tree_sitter();
    let inline = crate::testcode::inline_tests(language, tree, &code);
    Some(crate::hazards::spots(
        language,
        tree,
        &code,
        &inline.regions,
    ))
}

fn reason_text(kind: &str, spots: &[Spot]) -> String {
    match kind {
        "swallowed_errors" => format!("discards {}", count(spots.len(), "error")),
        "external_io" => {
            let mut what: Vec<&str> = spots.iter().map(|s| s.what.as_str()).collect();
            what.sort_unstable();
            what.dedup();
            format!("{} ({})", count(spots.len(), "I/O call"), what.join(", "))
        }
        "config_gates" => {
            let mut what: Vec<&str> = spots.iter().map(|s| s.what.as_str()).collect();
            what.sort_unstable();
            what.dedup();
            format!(
                "{}: a change must hold under each",
                count(what.len(), "configuration gate")
            )
        }
        _ => String::new(),
    }
}

fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// How the text reads, short by default.
#[derive(Clone, Copy, Debug)]
pub struct Detail<'a> {
    /// The lines behind each reason.
    pub locations: bool,
    /// Every finding about each file, with its evidence.
    pub why: bool,
    /// The reference tier in full, not as counts.
    pub all: bool,
    /// The command that lists the notes in full, as given.
    pub command: &'a str,
}

impl Default for Detail<'_> {
    fn default() -> Self {
        Detail {
            locations: false,
            why: false,
            all: false,
            command: "fp plan FILE... --all",
        }
    }
}

/// The plan as text for an agent.
pub fn text(p: &Plan, detail: Detail) -> String {
    text_with_repo(p, detail, None)
}

/// The plan as text for an agent, with the repository it was loaded from (so unstudied text can
/// say when this clone's history is plainly too short to calibrate).
pub fn text_with_repo(p: &Plan, detail: Detail, repo: Option<&Path>) -> String {
    text_with_unborn(p, detail, repo, false)
}

/// The plan text, with the branch's missing history distinguished from a short history.
pub fn text_with_unborn(p: &Plan, detail: Detail, repo: Option<&Path>, unborn: bool) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let too_few = if !unborn && p.files.iter().any(|f| !f.unstudied.is_empty()) {
        too_few_changes(repo)
    } else {
        None
    };
    let studied: usize = p.files.iter().map(|f| f.studying.len()).sum();
    let mut left = if detail.all {
        studied
    } else {
        studied.min(crate::studying::LINES)
    };
    let more = studied - left;
    for f in &p.files {
        let part = f
            .lines
            .map(|(a, b)| format!(":{a}-{b}"))
            .unwrap_or_default();
        let verdict = match f.verdict {
            Verdict::ConsiderRefactoring => "CONSIDER REFACTORING FIRST",
            Verdict::FineToChange => "FINE TO CHANGE",
        };
        let _ = writeln!(out, "{}{part}  {verdict}", f.file);
        // Two tiers (research note 25): what decides, and what the research is confident it
        // costs, to act on; the rest for reference, as a count unless `all`.
        let decided: Vec<&str> = f
            .reasons
            .iter()
            .filter(|r| r.held_back.is_none())
            .map(|r| r.text.as_str())
            .collect();
        if !decided.is_empty() {
            let _ = writeln!(out, "  act on    {}", decided.join("; "));
        }
        for purpose in crate::overview::PURPOSES {
            let these: Vec<String> = f
                .cost
                .iter()
                .filter(|c| c.purpose == *purpose)
                .map(|c| format!("{} {:+.2}", c.kind, c.mean))
                .collect();
            if let Some(what) = cost_text(*purpose)
                && !these.is_empty()
            {
                let _ = writeln!(out, "  cost      {what} ({}, research)", these.join(", "));
            }
        }
        reference_text(&mut out, f, detail.all, detail.command);
        studying_text(&mut out, &f.studying, detail.all, &mut left, more);
        unvouched_text(&mut out, f, too_few, unborn);
        if detail.locations {
            for r in &f.reasons {
                where_text(&mut out, r);
            }
        }
        let partners_shown: Vec<&(String, f64)> = f
            .partners
            .iter()
            .chain(f.weak_partners.iter().filter(|_| detail.all))
            .collect();
        if !partners_shown.is_empty() {
            let partners: Vec<String> = partners_shown
                .into_iter()
                .map(|(p, share)| format!("{p} {:.0}%", share * 100.0))
                .collect();
            let _ = writeln!(
                out,
                "  partners  {}  (share of its changes)",
                partners.join(", ")
            );
        }
        copies_text(&mut out, &f.copies, detail.all, detail.command);
        // Inline tests are the narrowest a file has; otherwise its smallest test file.
        // A test file is its own test: no line for it.
        if !f.is_test {
            let tests = match (&f.test_file, f.inline_tests) {
                (_, true) => "its inline tests".into(),
                (Some(t), false) => t.clone(),
                (None, false) => "none found: add one with the change".into(),
            };
            let _ = writeln!(out, "  test      {tests}");
        }
        if detail.why {
            let mut fs: Vec<&Finding> = f.findings.iter().collect();
            fs.sort_by_key(|x| x.support);
            for x in fs {
                let at = x.line.map(|l| format!(" (line {l})")).unwrap_or_default();
                let prior = f
                    .strengths
                    .get(x.kind)
                    .map(|shown| format!("; {}", strength_text(shown)))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "    {} [{}{prior}]{at}: {}",
                    x.kind,
                    support_name(x.support),
                    x.message
                );
                let _ = writeln!(out, "      → {}", x.action);
            }
        }
        out.push('\n');
    }
    out.push_str(&crate::guidance::text(&p.guidance));
    if !p.not_measured.is_empty() {
        let _ = writeln!(
            out,
            "not measured  {}  (fp reads Python, TypeScript, Rust or Go code, not ignored)",
            p.not_measured.join(", ")
        );
    }
    if p.files.is_empty() {
        return out;
    }
    // One file with no usual partner has no list to settle: say nothing.
    if p.code_files > 1 || p.with_partners > p.code_files {
        // Only test files named: their usual partners are the code files in play.
        let spans = if p.code_files == 0 {
            format!(
                "{} that the tests usually change with",
                count(p.with_partners, "code file")
            )
        } else if p.with_partners > p.code_files {
            format!(
                "{}, {} with their usual partners",
                count(p.code_files, "code file"),
                p.with_partners
            )
        } else {
            count(p.code_files, "code file")
        };
        let _ = writeln!(
            out,
            "change    {spans}. Agents fail and are fixed later more as a change spans more code files\n          (SWE-bench: 42% at one, 72% at two): settle the list before starting."
        );
    }
    if let Some(info) = &p.agents {
        let _ = writeln!(out, "agents    {}", info.text());
    }
    if let Some(why) = &p.stale_calibration {
        let _ = writeln!(out, "calibration  {why}");
    }
    if !detail.locations && !detail.why {
        let _ = writeln!(
            out,
            "more      fp plan FILE --where (the lines behind each reason), --all (the notes in full, weaker partners), --why\n          (every finding and its evidence); fp show FILE (dependencies, dependents, functions)"
        );
    }
    out
}

/// The reasons that don't decide, for reference: in full with `all`, else as one count.
fn reference_text(out: &mut String, f: &Planned, all: bool, command: &str) {
    use std::fmt::Write;
    if let Some(t) = &f.expected_turns {
        let _ = writeln!(out, "  turns     {}", t.text());
    }
    let held: Vec<&Reason> = f.reasons.iter().filter(|r| r.held_back.is_some()).collect();
    if held.is_empty() {
        return;
    }
    if !all {
        let kinds: Vec<&str> = held.iter().map(|r| r.kind).collect();
        let _ = writeln!(
            out,
            "  reference {}: {}  ({command} lists them)",
            count(held.len(), "note"),
            kinds.join(", ")
        );
        return;
    }
    for (held_back, why) in [
        ("few", "too few here to call for a refactor"),
        ("mixed", "research mixed on whether this leads to fixes"),
    ] {
        let these: Vec<&str> = held
            .iter()
            .filter(|r| r.held_back == Some(held_back))
            .map(|r| r.text.as_str())
            .collect();
        if !these.is_empty() {
            let _ = writeln!(out, "  note      {} ({why})", these.join("; "));
        }
    }
}

/// Why fp can't vouch for a clean result in the file, if it can't.
fn unvouched_text(out: &mut String, f: &Planned, too_few: Option<usize>, unborn: bool) {
    use std::fmt::Write;
    if let Some(line) = f.parse_error {
        let _ = writeln!(
            out,
            "  unvouched fp's parser couldn't make sense of the code at line {line}: findings past it may be missing"
        );
    }
    if !f.unstudied.is_empty() {
        let language = crate::lang::Language::of(Path::new(&f.file))
            .map_or("its language", |(l, _)| l.family().name());
        let _ = writeln!(
            out,
            "  unvouched {}",
            unstudied_text(language, &f.unstudied, too_few, unborn)
        );
    }
}

/// The number of first-parent changes this clone's history has, when that is certainly fewer
/// than `MIN_CHANGES` (so `fp calibrate` must refuse); `None` when there may be enough or git
/// can't answer. Calibrate reads HEAD's first-parent commits that have a parent: with fewer
/// than `MIN_CHANGES` of those it cannot calibrate. One `git rev-list` is asked only when the
/// text is about to print; the repo's history count leaves out merges, so it is not a safe
/// upper bound. Some of the changes counted may touch no code, so the number is an upper bound.
pub(crate) fn too_few_changes(repo: Option<&Path>) -> Option<usize> {
    let repo = repo?;
    let cap = crate::calibrate::MIN_CHANGES + 1;
    let cap_arg = format!("--max-count={cap}");
    let out = crate::diff_text::command(repo)
        .args(["rev-list", "--first-parent", &cap_arg, "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let commits = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();
    if commits >= cap {
        return None;
    }
    // The last commit `rev-list` lists is this clone's root (or a shallow clone's boundary);
    // calibrate skips it because it has no parent.
    Some(commits.saturating_sub(1))
}

/// What a clean result for `kinds` in `language` rests on, when no later-fix study measured
/// them in it and the repository isn't calibrated for them (`priors::unstudied_in`).
pub(crate) fn unstudied_text(
    language: &str,
    kinds: &[&str],
    too_few: Option<usize>,
    unborn: bool,
) -> String {
    let listed = match kinds {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let them = if kinds.len() == 1 { "it" } else { "them" };
    if unborn {
        return format!(
            "fp's research on {listed} measured no {language} code, and this branch has no commits yet to calibrate from: don't take a clean result here as an all-clear"
        );
    }
    if let Some(changes) = too_few {
        let has = match changes {
            0 => "this clone's history has none".to_owned(),
            n => format!("this clone's history has at most {n}"),
        };
        return format!(
            "fp's research on {listed} measured no {language} code, and this repository can't be calibrated for {them} yet (fp calibrate needs at least {} changes with code, {has}): don't take a clean result here as an all-clear",
            crate::calibrate::MIN_CHANGES,
        );
    }
    format!(
        "fp's research on {listed} measured no {language} code, and this repository isn't calibrated for {them}: run fp calibrate before trusting a clean result here",
    )
}

/// The lines behind one reason: I/O grouped by kind as line numbers, the rest with their code.
fn where_text(out: &mut String, r: &Reason) {
    use std::fmt::Write;
    const MAX: usize = 10;
    if r.kind == "external_io" {
        let mut by: std::collections::BTreeMap<&str, Vec<usize>> = Default::default();
        for s in &r.spots {
            by.entry(s.what.as_str()).or_default().push(s.line);
        }
        for (what, mut lines) in by {
            lines.dedup();
            let shown: Vec<String> = lines.iter().take(MAX * 2).map(usize::to_string).collect();
            let more = lines.len().saturating_sub(MAX * 2);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "    {:<16} {what} at lines {}{more}",
                r.kind,
                shown.join(", ")
            );
        }
        return;
    }
    for s in r.spots.iter().take(MAX) {
        let what = if s.what.is_empty() || r.kind == "swallowed_errors" {
            String::new()
        } else {
            format!("{}  ", s.what)
        };
        let _ = writeln!(
            out,
            "    {:<16} line {:<5} {what}{}",
            r.kind, s.line, s.code
        );
    }
    if r.spots.len() > MAX {
        let _ = writeln!(out, "    {:<16} and {} more", r.kind, r.spots.len() - MAX);
    }
}

fn support_name(s: Support) -> &'static str {
    s.name()
}

/// The strength `--why` shows beside a finding: the purpose that decided or advised it, its
/// pooled strength, how many studies and outcomes it pools, and the later fixes' research and
/// here parts where the repository's calibration entered them.
fn strength_text(shown: &crate::priors::Shown) -> String {
    let strength = &shown.strength;
    let mut text = format!(
        "{} {:+.2} ±{:.2}, {} of {}",
        shown.purpose.name(),
        strength.mean,
        strength.sd,
        plural(strength.sources.len(), "study", "studies"),
        plural(strength.outcomes.len(), "outcome", "outcomes"),
    );
    if let Some(later) = &shown.later_fixes {
        text.push_str(&format!(
            "; later fixes: research {:+.2} ±{:.2}, here {:+.2} ±{:.2}",
            later.research_mean, later.research_sd, later.here_mean, later.here_se
        ));
        if later.here_changes < crate::calibrate::MIN_LOCAL_CHANGES {
            text.push_str(&format!(
                " (only {} changes: the research weighs more)",
                later.here_changes
            ));
        }
    }
    text
}

/// What a purpose's confident strength says a finding costs.
pub(crate) fn cost_text(p: Purpose) -> Option<&'static str> {
    match p {
        Purpose::Reading => Some("changes here took more turns and tokens"),
        Purpose::Rework => Some("changes here were redone more often"),
        Purpose::Spread | Purpose::Testing | Purpose::Health => None,
    }
}

/// What a hook says when an agent starts a branch for an issue: `None` unless the current
/// branch was just created (its reflog has one entry), its name says which issue it is for
/// (`[beads] branch` in footprint.toml), and it hasn't been hinted before (the git directory's
/// `fp-pickup-hinted` lists those that have). The hint names `fp plan` and the code files earlier
/// commits for the same issue family (the id before its first `.`) touched most.
pub fn pickup(repo: &Path) -> anyhow::Result<Option<String>> {
    use std::collections::BTreeMap;
    let git = |args: &[&str]| -> Option<String> {
        let o = crate::diff_text::command(repo).args(args).output().ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let Some(branch) = git(&["symbolic-ref", "--short", "HEAD"]) else {
        return Ok(None);
    };
    let branch = branch.trim();
    let top = git(&["rev-parse", "--show-toplevel"]).unwrap_or_default();
    let top = Path::new(top.trim());
    let config = crate::config::Config::load(top, None)?;
    let guidance = crate::guidance::Rules::load(&config.guidance, top)?;
    let Some(issue) = config.beads.issue_of(branch) else {
        return Ok(None);
    };
    let entries = git(&[
        "reflog",
        "show",
        "--format=%gs",
        &format!("refs/heads/{branch}"),
    ])
    .unwrap_or_default();
    if entries.lines().count() != 1 {
        return Ok(None);
    }
    // Once per branch: checking it out again adds nothing to its own reflog.
    let seen = git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "fp-pickup-hinted",
    ])
    .map(|p| std::path::PathBuf::from(p.trim()));
    if let Some(seen) = &seen {
        let before = std::fs::read_to_string(seen).unwrap_or_default();
        if before.lines().any(|l| l == branch) {
            return Ok(None);
        }
        let _ = std::fs::write(seen, format!("{before}{branch}\n"));
    }
    let family = issue.split('.').next().unwrap_or(issue);
    let tests = crate::testcode::TestRules::new(&config.tests)?
        .with_typing(&config.typing)?
        .with_clone_tokens(false);
    let log = git(&[
        "log",
        "-F",
        &format!("--grep={family}"),
        "--max-count=300",
        "--name-only",
        "-z",
        "--format=",
    ])
    .unwrap_or_default();
    let mut touched: BTreeMap<String, usize> = BTreeMap::new();
    let mut family_paths: std::collections::BTreeSet<String> = Default::default();
    for path in crate::gitpath::nul_text(&log) {
        family_paths.insert(path.clone());
        let Some((language, _)) = crate::lang::Language::of(Path::new(&path)) else {
            continue;
        };
        if tests.is_test_file(language, Path::new(&path)) || !top.join(&path).exists() {
            continue;
        }
        *touched.entry(path).or_default() += 1;
    }
    let mut top_files: Vec<(String, usize)> = touched.into_iter().collect();
    top_files.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut out = format!(
        "fp: starting {issue}. Before editing, run `fp plan FILE...` on the files you expect to change\n    (FILE:START-END or FILE#function for the part): it says whether to refactor first, what else\n    will likely change, and where to test.\n"
    );
    if !top_files.is_empty() {
        let shown: Vec<String> = top_files
            .iter()
            .take(5)
            .map(|(p, n)| format!("{p} ({n})"))
            .collect();
        out.push_str(&format!(
            "    Earlier commits for {family} changed most: {}\n",
            shown.join(", ")
        ));
    }
    let paths: Vec<String> = family_paths.into_iter().collect();
    let fired = guidance.fired_paths(&paths);
    if !fired.is_empty() {
        out.push_str(&crate::guidance::text(&fired));
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partners_need_history_behind_them() {
        let h = |changes: u32, partners: Vec<(usize, u32, bool)>| crate::history::FileHistory {
            changes,
            partners,
            ..Default::default()
        };
        // Changed 3 times, each with main.rs: too little to name it.
        assert_eq!(partners_of(&h(3, vec![(1, 3, false)])).count(), 0);
        // Changed 10 times, 6 with run.rs and twice with a file once in a while.
        let named: Vec<(usize, f64)> =
            partners_of(&h(10, vec![(1, 6, false), (2, 2, false)])).collect();
        assert_eq!(named, vec![(1, 0.6)]);
    }

    fn planned_with(f: impl FnOnce(&mut Planned)) -> String {
        let mut p = Planned {
            file: "a.py".into(),
            lines: None,
            verdict: Verdict::FineToChange,
            reasons: Vec::new(),
            cost: Vec::new(),
            expected_turns: None,
            copies: Vec::new(),
            studying: Vec::new(),
            partners: Vec::new(),
            weak_partners: Vec::new(),
            parse_error: None,
            unstudied: Vec::new(),
            inline_tests: false,
            test_file: Some("tests/test_a.py".into()),
            is_test: false,
            findings: Vec::new(),
            strengths: BTreeMap::new(),
        };
        f(&mut p);
        text(
            &Plan {
                not_measured: Vec::new(),
                files: vec![p],
                code_files: 1,
                with_partners: 1,
                stale_calibration: None,
                agents: None,
                guidance: Vec::new(),
            },
            Detail::default(),
        )
    }

    #[test]
    fn the_list_is_settled_only_for_a_change_that_may_span_files() {
        let said = |code_files: usize, with_partners: usize| {
            let p = Plan {
                not_measured: Vec::new(),
                files: vec![Planned {
                    file: "a.py".into(),
                    lines: None,
                    verdict: Verdict::FineToChange,
                    reasons: Vec::new(),
                    cost: Vec::new(),
                    expected_turns: None,
                    copies: Vec::new(),
                    studying: Vec::new(),
                    partners: Vec::new(),
                    weak_partners: Vec::new(),
                    parse_error: None,
                    unstudied: Vec::new(),
                    inline_tests: false,
                    test_file: None,
                    is_test: false,
                    findings: Vec::new(),
                    strengths: BTreeMap::new(),
                }],
                code_files,
                with_partners,
                stale_calibration: None,
                agents: None,
                guidance: Vec::new(),
            };
            text(&p, Detail::default())
        };
        // One file, no partner at the cut-off: nothing to settle.
        assert!(!said(1, 1).contains("settle the list"));
        // One file with a partner: the change may span two.
        let wider = said(1, 2);
        assert!(
            wider.contains("1 code file, 2 with their usual partners"),
            "{wider}"
        );
        assert!(wider.contains("settle the list"));
        // Several files.
        let several = said(2, 2);
        assert!(
            several.contains("2 code files") && several.contains("settle the list"),
            "{several}"
        );
        // Only test files named, with a usual partner: not "0 code files".
        let tests_only = said(0, 1);
        assert!(
            tests_only.contains("change    1 code file that the tests usually change with."),
            "{tests_only}"
        );
        assert!(!tests_only.contains("0 code files"), "{tests_only}");
    }

    #[test]
    fn a_test_file_gets_no_test_line() {
        assert!(planned_with(|_| {}).contains("  test      tests/test_a.py"));
        let said = planned_with(|p| {
            p.is_test = true;
            p.test_file = None;
        });
        assert!(!said.contains("  test "), "{said}");
    }

    #[test]
    fn partners_below_the_share_cut_off_wait_for_all() {
        let said = planned_with(|p| {
            p.partners = vec![("b.py".into(), 0.8)];
            p.weak_partners = vec![("c.py".into(), 0.5)];
        });
        assert!(
            said.contains("b.py 80%") && !said.contains("c.py"),
            "{said}"
        );
        let all = {
            let mut p = Plan {
                not_measured: Vec::new(),
                files: Vec::new(),
                code_files: 1,
                with_partners: 1,
                stale_calibration: None,
                agents: None,
                guidance: Vec::new(),
            };
            p.files.push(Planned {
                file: "a.py".into(),
                lines: None,
                verdict: Verdict::FineToChange,
                reasons: Vec::new(),
                cost: Vec::new(),
                expected_turns: None,
                copies: Vec::new(),
                studying: Vec::new(),
                partners: vec![("b.py".into(), 0.8)],
                weak_partners: vec![("c.py".into(), 0.5)],
                parse_error: None,
                unstudied: Vec::new(),
                inline_tests: false,
                test_file: None,
                is_test: false,
                findings: Vec::new(),
                strengths: BTreeMap::new(),
            });
            text(
                &p,
                Detail {
                    all: true,
                    ..Detail::default()
                },
            )
        };
        assert!(all.contains("b.py 80%, c.py 50%"), "{all}");
    }

    #[test]
    fn a_purpose_that_only_advises_costs_one_line_and_never_decides() {
        let p = Plan {
            not_measured: Vec::new(),
            files: vec![Planned {
                file: "a.rs".into(),
                lines: None,
                verdict: Verdict::FineToChange,
                reasons: Vec::new(),
                expected_turns: None,
                cost: vec![
                    Cost {
                        kind: "large",
                        purpose: Purpose::Reading,
                        mean: 0.241,
                    },
                    Cost {
                        kind: "two_way",
                        purpose: Purpose::Reading,
                        mean: 0.110,
                    },
                ],
                copies: Vec::new(),
                studying: Vec::new(),
                partners: Vec::new(),
                parse_error: None,
                unstudied: Vec::new(),
                inline_tests: false,
                test_file: None,
                is_test: false,
                weak_partners: Vec::new(),
                findings: Vec::new(),
                strengths: BTreeMap::new(),
            }],
            code_files: 1,
            with_partners: 1,
            stale_calibration: None,
            agents: None,
            guidance: Vec::new(),
        };
        let said = text(&p, Detail::default());
        assert!(
            said.contains(
                "  cost      changes here took more turns and tokens (large +0.24, two_way +0.11, research)"
            ),
            "{said}"
        );
        assert!(said.contains("FINE TO CHANGE"), "{said}");
    }

    /// The expected-turns line is for reference: printed, never in `act on`, and the verdict
    /// stays what the findings decided.
    #[test]
    fn expected_turns_line_is_for_reference_and_leaves_the_verdict() {
        let mut f = Planned {
            file: "a.py".into(),
            lines: None,
            verdict: Verdict::FineToChange,
            reasons: Vec::new(),
            cost: Vec::new(),
            expected_turns: None,
            copies: Vec::new(),
            studying: Vec::new(),
            partners: Vec::new(),
            parse_error: None,
            unstudied: Vec::new(),
            inline_tests: false,
            test_file: None,
            is_test: false,
            weak_partners: Vec::new(),
            findings: Vec::new(),
            strengths: BTreeMap::new(),
        };
        let plain = {
            let p = Plan {
                not_measured: Vec::new(),
                files: vec![f.clone()],
                code_files: 1,
                with_partners: 1,
                stale_calibration: None,
                agents: None,
                guidance: Vec::new(),
            };
            text(&p, Detail::default())
        };
        assert!(!plain.contains("turns"), "{plain}");
        f.expected_turns = crate::priors::expected_turns(["swallowed_errors"], None);
        assert!(f.expected_turns.is_some());
        let p = Plan {
            not_measured: Vec::new(),
            files: vec![f],
            code_files: 1,
            with_partners: 1,
            stale_calibration: None,
            agents: None,
            guidance: Vec::new(),
        };
        let said = text(&p, Detail::default());
        assert!(
            said.contains("  turns     changes like this cost about +"),
            "{said}"
        );
        assert!(said.contains("FINE TO CHANGE"), "{said}");
        assert!(!said.contains("act on"), "{said}");
    }

    /// What decides is to act on; what doesn't is a count for reference, listed with `all`; and
    /// a file fp couldn't parse, or one in a language its research never measured, says so.
    #[test]
    fn plan_text_has_two_tiers_and_labels_what_it_cannot_vouch_for() {
        let reason = |kind, text: &str, held_back: Option<&'static str>| Reason {
            kind,
            text: text.into(),
            decides: held_back.is_none(),
            held_back,
            spots: Vec::new(),
        };
        let p = Plan {
            not_measured: Vec::new(),
            files: vec![Planned {
                file: "a.py".into(),
                lines: None,
                verdict: Verdict::ConsiderRefactoring,
                reasons: vec![
                    reason("swallowed_errors", "discards 4 errors", None),
                    reason("external_io", "6 I/O calls (files)", Some("mixed")),
                    reason("config_gates", "1 configuration gate", Some("few")),
                ],
                cost: Vec::new(),
                expected_turns: None,
                copies: Vec::new(),
                studying: Vec::new(),
                partners: Vec::new(),
                parse_error: Some(12),
                unstudied: vec!["config_gates", "paired_state"],
                inline_tests: false,
                test_file: None,
                is_test: false,
                weak_partners: Vec::new(),
                findings: Vec::new(),
                strengths: BTreeMap::new(),
            }],
            code_files: 1,
            with_partners: 1,
            stale_calibration: None,
            agents: None,
            guidance: Vec::new(),
        };
        let said = text(
            &p,
            Detail {
                command: "fp plan a.py --all",
                ..Detail::default()
            },
        );
        assert!(said.contains("  act on    discards 4 errors\n"), "{said}");
        assert!(
            said.contains(
                "  reference 2 notes: external_io, config_gates  (fp plan a.py --all lists them)"
            ),
            "{said}"
        );
        assert!(!said.contains("6 I/O calls"), "{said}");
        assert!(
            said.contains(
                "  unvouched fp's parser couldn't make sense of the code at line 12: findings past it may be missing"
            ),
            "{said}"
        );
        assert!(
            said.contains(
                "  unvouched fp's research on config_gates and paired_state measured no python code"
            ),
            "{said}"
        );
        let all = text(
            &p,
            Detail {
                all: true,
                ..Detail::default()
            },
        );
        assert!(
            all.contains("  note      6 I/O calls (files) (research mixed"),
            "{all}"
        );
        assert!(
            all.contains("  note      1 configuration gate (too few here"),
            "{all}"
        );
        assert!(!all.contains("reference "), "{all}");
    }

    /// `config_gates` decides in footprint on its rework strength, though its later fixes here
    /// are against it: `--why` shows the number that decided, and the later-fix split.
    #[test]
    fn why_shows_the_purpose_that_decided_and_its_later_fixes_split() {
        let cal = crate::calibrate::Calibration {
            changes: 110,
            later_fixed: 20,
            findings: vec![crate::calibrate::Local {
                kind: "config_gates".into(),
                metric: "config_gates".into(),
                estimate: -0.022,
                se: 0.095,
                bands: Vec::new(),
                threshold: None,
            }],
            ..crate::calibrate::Calibration::default()
        };
        let shown = crate::priors::shown("config_gates", &[Purpose::Rework], Some(&cal)).unwrap();
        assert_eq!(shown.purpose, Purpose::Rework);
        assert!(shown.strength.confident(), "{shown:?}");
        let said = strength_text(&shown);
        assert!(
            said.starts_with("rework +0.07 ±0.04, 3 studies of 2 outcomes"),
            "{said}"
        );
        assert!(
            said.ends_with("; later fixes: research +0.08 ±0.05, here -0.02 ±0.10"),
            "{said}"
        );
        // Fewer than 100 changes here and --why says the research weighs more.
        let few = crate::calibrate::Calibration { changes: 45, ..cal };
        let shown = crate::priors::shown("config_gates", &[Purpose::Rework], Some(&few)).unwrap();
        let said = strength_text(&shown);
        assert!(
            said.ends_with("here -0.02 ±0.10 (only 45 changes: the research weighs more)"),
            "{said}"
        );
    }

    #[test]
    fn a_function_name_is_exact_or_unambiguous() {
        let f = |name: &str, line: usize| crate::measure::FunctionMetrics {
            name: name.to_owned(),
            start_line: line,
            end_line: line + 1,
            ..Default::default()
        };
        let fns = [f("A.run", 1), f("B.run", 5), f("run", 9), f("C.go", 13)];
        assert_eq!(find_function(&fns, "run").unwrap().start_line, 9);
        assert_eq!(find_function(&fns, "go").unwrap().name, "C.go");
        assert_eq!(find_function(&fns, "A.run").unwrap().start_line, 1);
        assert!(find_function(&fns, "nope").is_err());
        let err = find_function(&fns[..2], "run").unwrap_err();
        assert!(err.contains("ambiguous") && err.contains("A.run") && err.contains("B.run"));
    }

    #[test]
    fn targets_name_a_file_a_range_or_a_function() {
        assert_eq!(Target::parse("a/b.rs").unwrap().part, Part::Whole);
        assert_eq!(
            Target::parse("a/b.rs:10-20").unwrap().part,
            Part::Lines(10, 20)
        );
        assert_eq!(
            Target::parse("a/b.rs#wake").unwrap(),
            Target {
                path: "a/b.rs".into(),
                part: Part::Function("wake".into())
            }
        );
        assert!(Target::parse("a/b.rs:20-10").is_err());
        // A colon that isn't a range is part of the path.
        assert_eq!(Target::parse("c:/x.rs").unwrap().part, Part::Whole);
    }
}
