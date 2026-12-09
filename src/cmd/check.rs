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

use super::Load;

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
    /// `cycle,undeclared`; `all` for every kind).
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
    // History and agent activity only matter for findings.
    let project = Project::load(&args.paths, &args.load.options(!kinds.is_empty()))?;
    let overview = project.overview();
    let checked = Checked {
        violations: check::check(&project.files, &project.graph, &limits),
        findings: overview
            .findings
            .iter()
            .filter(|f| kinds.contains(&f.kind))
            .collect(),
    };
    if args.json {
        serde_json::to_writer(&mut *out, &checked)?;
        writeln!(out)?;
    } else {
        if limits.any() {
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
                0 => writeln!(out, "no findings of those kinds")?,
                n => writeln!(out, "{n} finding(s) of those kinds")?,
            }
        }
    }
    Ok(
        if checked.violations.is_empty() && checked.findings.is_empty() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        },
    )
}

/// The finding kinds asked for, checked against the kinds there are.
fn kinds(asked: &[String]) -> Result<Vec<&'static str>> {
    let mut kinds = Vec::new();
    for k in asked {
        if k == "all" {
            return Ok(overview::KINDS.to_vec());
        }
        match overview::KINDS.iter().find(|known| **known == k.as_str()) {
            Some(known) => kinds.push(*known),
            None => bail!(
                "no finding kind {k:?}; kinds are {}",
                overview::KINDS.join(", ")
            ),
        }
    }
    Ok(kinds)
}
