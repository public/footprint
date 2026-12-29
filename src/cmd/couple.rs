//! `fp couple A B`: how likely two branches are to interfere.

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Args;
use footprint::couple;
use footprint::project::Project;
use footprint::show;

use super::{Load, require_existing};

#[derive(Args)]
pub struct CoupleArgs {
    /// The branches (or any revisions): two, or more with --queue.
    #[arg(required = true, value_name = "BRANCH")]
    branches: Vec<String>,
    /// Score every pair of the branches, as a merge queue holding them would: a line per pair,
    /// likeliest first.
    #[arg(long)]
    queue: bool,
    /// The branch each change is measured from: what a branch changes is its difference from
    /// the commit it shares with this one. Defaults to main, else origin/main, master or
    /// origin/master.
    #[arg(long, value_name = "REV")]
    base: Option<String>,
    /// The repository to measure. Defaults to the one holding the current directory.
    #[arg(long)]
    root: Option<PathBuf>,
    /// Print as JSON (schema in https://github.com/public/footprint/blob/main/docs/reference/json.md).
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    load: Load,
}

pub fn run(args: CoupleArgs, out: &mut impl Write) -> Result<()> {
    if !args.queue && args.branches.len() != 2 {
        bail!("name two branches, or more with --queue");
    }
    if args.queue && args.branches.len() < 2 {
        bail!("--queue needs at least two branches");
    }
    require_existing(&args.root)?;
    let start = args.root.clone().unwrap_or_else(|| PathBuf::from("."));
    let root = show::root_for(&start.join("x"));
    let mut options = args.load.options(true);
    options.clones = false;
    let project = Project::load(std::slice::from_ref(&root), &options)?;
    let repo = project.repo.clone().unwrap_or(root);
    let base = match &args.base {
        Some(b) => b.clone(),
        None => couple::default_base(&repo)?,
    };
    let coupling = couple::couple(&project, &repo, &base, &args.branches)?;
    if args.json {
        serde_json::to_writer(&mut *out, &coupling)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", couple::text(&coupling))?;
    }
    Ok(())
}
