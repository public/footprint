//! `fp show <file>...`: what to read before changing the files, then each file's footprint and
//! what the overview says about it.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Args;
use footprint::project::Project;
use footprint::show;
use serde::Serialize;

use super::{Load, require_existing, require_readable};

#[derive(Args)]
pub struct ShowArgs {
    /// The files to show: the ones a change will touch.
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// The directory to measure around them. Defaults to the nearest one above the first
    /// holding `.git`, so the files that use them are found.
    #[arg(long)]
    root: Option<PathBuf>,
    /// How many files "read these first" lists.
    #[arg(long, default_value_t = 10)]
    read_first: usize,
    /// List every function, not the 20 most complex.
    #[arg(long)]
    all: bool,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    load: Load,
}

/// More than one file, as JSON.
#[derive(Serialize)]
struct Several<'a> {
    schema_version: u32,
    read_first: &'a [footprint::reading::ReadFirst],
    files: Vec<show::Shown<'a>>,
}

/// Where the agent findings come from, when from a published summary and not a database.
fn agents_line(project: &Project, out: &mut impl Write) -> Result<()> {
    if let Some(info) = project.agents.as_ref().and_then(|a| a.summary.as_ref()) {
        writeln!(out, "agents    {}\n", info.text())?;
    }
    Ok(())
}

pub fn run(args: ShowArgs, out: &mut impl Write) -> Result<()> {
    require_existing(&args.root)?;
    for file in &args.files {
        require_readable(file)?;
        if !file.is_file() {
            bail!("no file {}", file.display());
        }
    }
    let root = args.root.unwrap_or_else(|| show::root_for(&args.files[0]));
    let project = Project::load(&[root], &args.load.options(true))?;
    let mut ids = Vec::new();
    for file in &args.files {
        let Some(id) = project.find(file) else {
            bail!(
                "{} isn't a file fp reads (Python, TypeScript, Rust or Go, not ignored)",
                file.display()
            );
        };
        ids.push(id);
    }
    let relative = footprint::overview::relative_to(&project.base);
    let rel: Vec<String> = project
        .files
        .iter()
        .map(|f| relative(&f.path).unwrap_or_default())
        .collect();
    let edited: BTreeSet<usize> = ids.iter().copied().collect();
    let read_first = footprint::reading::read_first(
        &project,
        &rel,
        &edited,
        project.graph.hops,
        args.read_first,
    );
    let overview = project.overview();
    let shown: Vec<show::Shown<'_>> = ids
        .iter()
        .map(|&id| {
            let mut s = show::shown(&project.files, &project.graph, id);
            if !args.all {
                s.limit_functions();
            }
            s.history = project.history.as_ref().map(|h| h[id].clone());
            s.hidden_with = s
                .history
                .as_ref()
                .and_then(|h| h.hidden_partner)
                .map(|(p, _)| project.files[p].path.as_str());
            s.findings = project.findings_for(&overview, id);
            s.selected = project
                .selection
                .as_ref()
                .and_then(|sel| Some((sel.tool, sel.files[id].clone()?)));
            s
        })
        .collect();
    match (args.json, shown.len()) {
        (true, 1) => {
            let mut one = shown.into_iter().next().unwrap();
            one.read_first = read_first;
            serde_json::to_writer(&mut *out, &one)?;
            writeln!(out)?;
        }
        (true, _) => {
            let several = Several {
                schema_version: footprint::report::SCHEMA_VERSION,
                read_first: &read_first,
                files: shown,
            };
            serde_json::to_writer(&mut *out, &several)?;
            writeln!(out)?;
        }
        (false, _) => {
            let changing: Vec<&str> = ids
                .iter()
                .map(|&i| project.files[i].path.as_str())
                .collect();
            let head = show::read_first_text(&read_first, &changing);
            if !head.is_empty() {
                writeln!(out, "{head}")?;
            }
            agents_line(&project, out)?;
            for (n, s) in shown.iter().enumerate() {
                if n > 0 {
                    writeln!(out)?;
                }
                write!(out, "{}", show::text(s))?;
            }
        }
    }
    Ok(())
}
