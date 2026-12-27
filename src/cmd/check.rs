//! `fp check`: fail (exit 1) when code goes past limits, or has findings of given kinds.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::Args;
use footprint::check::{self, Limits};
use footprint::overview::{self, Finding};
use footprint::project::Project;
use serde::Serialize;

use super::{Load, require_existing};

#[derive(Args)]
pub struct CheckArgs {
    /// Files or directories to check. Defaults to the current directory.
    paths: Vec<PathBuf>,
    /// Most lexical tokens in one file.
    #[arg(long)]
    max_file_tokens: Option<u64>,
    /// Most lexical tokens in one function.
    #[arg(long)]
    max_function_tokens: Option<u64>,
    /// Highest cognitive complexity of one function.
    #[arg(long)]
    max_cognitive: Option<u64>,
    /// Most branches (cyclomatic complexity) in one function.
    #[arg(long)]
    max_branches: Option<u64>,
    /// Most lexical tokens within --hops of one file.
    #[arg(long)]
    max_reach_tokens: Option<u64>,
    /// Most files in one dependency cycle (1 forbids cycles).
    #[arg(long)]
    max_cycle_size: Option<usize>,
    /// Most distinct imported names one function uses.
    #[arg(long)]
    max_imported_names: Option<usize>,
    /// Apply the limits to test files and test functions too; by default they apply to code.
    #[arg(long)]
    include_tests: bool,
    /// Fail on the overview's findings of these kinds (comma-separated, e.g.
    /// `cycle,undeclared`; `all` for every kind check can report).
    #[arg(long, value_name = "KIND,...", value_delimiter = ',')]
    findings: Vec<String>,
    /// Print the violations and findings as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    load: Load,
}

#[derive(Serialize)]
struct Checked<'a> {
    violations: Vec<check::Violation>,
    findings: Vec<&'a Finding>,
    /// What couldn't be read, so wasn't checked.
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    unreadable: &'a [String],
}

pub fn run(args: CheckArgs, out: &mut impl Write) -> Result<ExitCode> {
    let limits = Limits {
        file_tokens: args.max_file_tokens,
        function_tokens: args.max_function_tokens,
        cognitive: args.max_cognitive,
        branches: args.max_branches,
        reach_tokens: args.max_reach_tokens,
        cycle_size: args.max_cycle_size,
        imported_names: args.max_imported_names,
        include_tests: args.include_tests,
    };
    let kinds = kinds(&args.findings)?;
    if !limits.any() && kinds.is_empty() {
        bail!("nothing to check: pass a --max-… limit or --findings (see fp check --help)");
    }
    require_existing(&args.paths)?;
    // History and agent activity only matter for findings.
    let mut options = args.load.options(!kinds.is_empty());
    options.clones = false;
    // Said below, by what it does to the answer.
    options.quiet_unreadable = true;
    let project = Project::load(&args.paths, &options)?;
    let overview = project.overview();
    let checked = Checked {
        violations: check::check(&project.files, &project.graph, &limits),
        findings: overview
            .findings
            .iter()
            .filter(|f| kinds.contains(&f.kind))
            .collect(),
        unreadable: &project.unreadable,
    };
    // What wasn't read may break any limit: it is no 0.
    let whole = project.unreadable.is_empty();
    let found = !checked.violations.is_empty() || !checked.findings.is_empty();
    if args.json {
        serde_json::to_writer(&mut *out, &checked)?;
        writeln!(out)?;
    } else {
        if limits.any() && (whole || !checked.violations.is_empty()) {
            write!(out, "{}", check::text(&checked.violations))?;
        }
        if !kinds.is_empty() {
            let mut path = "";
            for f in &checked.findings {
                if f.path != path {
                    writeln!(out, "  {}", f.path)?;
                    path = &f.path;
                }
                write!(out, "{}", overview::finding_text(f))?;
            }
            match checked.findings.len() {
                0 if whole => writeln!(out, "no findings of those kinds")?,
                0 => {}
                n => writeln!(out, "{n} finding(s) of those kinds")?,
            }
        }
    }
    if let Some(text) = footprint::walk::unreadable_text(&project.unreadable) {
        let what = if found {
            "not measured"
        } else {
            "can't tell whether this passes"
        };
        footprint::sanitize::eprintln(format_args!("fp: {what}: {text}"));
    }
    Ok(match (found, whole) {
        (true, _) => ExitCode::from(1),
        (false, true) => ExitCode::SUCCESS,
        (false, false) => ExitCode::from(2),
    })
}

/// Kinds that are not among the overview's findings, so `fp check` could never report them:
/// `model_outcomes` is kept apart (per area, for `fp report models` and `fp show`), and
/// `wide_change` is a change's measure, which only `fp plan` and `fp review` read.
const NOT_CHECKABLE: &[&str] = &["model_outcomes", "wide_change"];

/// The kinds `fp check --findings` supports.
fn checkable() -> Vec<&'static str> {
    overview::KINDS
        .iter()
        .copied()
        .filter(|k| !NOT_CHECKABLE.contains(k))
        .collect()
}

/// The finding kinds asked for, checked against the kinds `fp check` can report.
fn kinds(asked: &[String]) -> Result<Vec<&'static str>> {
    let supported = checkable();
    let mut kinds = Vec::new();
    for k in asked {
        if k == "all" {
            return Ok(supported);
        }
        match supported.iter().find(|known| **known == k.as_str()) {
            Some(known) => kinds.push(*known),
            None => bail!(
                "fp check can't report {k:?}; kinds are {}",
                supported.join(", ")
            ),
        }
    }
    Ok(kinds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_fp_check_can_never_report_are_refused_with_the_supported_list() {
        for bad in ["wide_change", "model_outcomes", "nonsense"] {
            let err = kinds(&[bad.to_owned()]).unwrap_err().to_string();
            assert!(err.contains(bad) && err.contains("cycle, "), "{err}");
            assert!(
                !err.contains("wide_change,") && !err.ends_with("wide_change"),
                "{err}"
            );
        }
        assert!(kinds(&["cycle".to_owned()]).is_ok());
        let all = kinds(&["all".to_owned()]).unwrap();
        assert!(all.contains(&"cycle") && !all.contains(&"wide_change"));
        assert!(!all.contains(&"model_outcomes"));
    }
}
