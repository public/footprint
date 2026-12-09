//! `fp show <file>`: one file's footprint and what the overview says about it.

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Args;
use footprint::project::Project;
use footprint::show;

use super::Load;

#[derive(Args)]
pub struct ShowArgs {
    /// The file to show.
    file: PathBuf,
    /// The directory to measure around it. Defaults to the nearest one holding `.git`, so the
    /// files that use it are found.
    #[arg(long)]
    root: Option<PathBuf>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    load: Load,
}

pub fn run(args: ShowArgs, out: &mut impl Write) -> Result<()> {
    if !args.file.is_file() {
        bail!("no file {}", args.file.display());
    }
    let root = args.root.unwrap_or_else(|| show::root_for(&args.file));
    let project = Project::load(&[root], &args.load.options(true))?;
    let Some(id) = project.find(&args.file) else {
        bail!(
            "{} isn't a file fp reads (Python, TypeScript, Rust or Go, not ignored)",
            args.file.display()
        );
    };
    let overview = project.overview();
    let mut shown = show::shown(&project.files, &project.graph, id);
    shown.history = project.history.as_ref().map(|h| h[id].clone());
    shown.hidden_with = shown
        .history
        .as_ref()
        .and_then(|h| h.hidden_partner)
        .map(|(p, _)| project.files[p].path.as_str());
    shown.findings = project.findings_for(&overview, id);
    shown.selected = project
        .selection
        .as_ref()
        .and_then(|s| Some((s.tool, s.files[id].clone()?)));
    if args.json {
        serde_json::to_writer(&mut *out, &shown)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", show::text(&shown))?;
    }
    Ok(())
}
