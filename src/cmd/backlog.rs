//! `fp backlog`: refactoring issues from the overview's best-supported findings.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use footprint::project::Project;

use super::Load;

#[derive(Args)]
pub struct BacklogArgs {
    /// The project to measure. Defaults to the current directory.
    paths: Vec<PathBuf>,
    /// The most issues to propose. History is the last 90 days unless --history-days says
    /// otherwise.
    #[arg(long, default_value_t = 5)]
    max: usize,
    /// Print as JSON lines (key, path, title, body, kinds), for a tracker to sync.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    load: Load,
}

pub fn run(args: BacklogArgs, out: &mut impl Write) -> Result<()> {
    let mut options = args.load.options(true);
    // How a file behaves now: a refactor that worked clears its issue.
    options.history_days = options.history_days.or(Some(90));
    let project = Project::load(&args.paths, &options)?;
    let overview = project.overview();
    let relative = footprint::overview::relative_to(&project.base);
    let rel = |p: &str| relative(p).unwrap_or_else(|| p.to_owned());
    let proposals = footprint::backlog::proposals(&overview, args.max, &rel);
    for p in &proposals {
        if args.json {
            serde_json::to_writer(&mut *out, p)?;
            writeln!(out)?;
        } else {
            writeln!(out, "## {}\n\n{}", p.title, p.body)?;
        }
    }
    Ok(())
}
