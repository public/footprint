//! `fp` with no command: the overview of a project.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use footprint::project::Project;
use footprint::report::{Report, SCHEMA_VERSION};

use super::{Load, require_existing};

#[derive(Args)]
pub struct OverviewArgs {
    /// Files or directories to measure. Defaults to the current directory.
    paths: Vec<PathBuf>,
    /// Print the overview, and every file's and function's metrics, as JSON.
    #[arg(long)]
    json: bool,
    /// How many files the overview lists.
    #[arg(long, default_value_t = 10)]
    top: usize,
    #[command(flatten)]
    load: Load,
}

pub fn run(args: OverviewArgs, out: &mut impl Write) -> Result<()> {
    require_existing(&args.paths)?;
    let mut options = args.load.options(true);
    options.allow_unborn = true;
    // With the advice on, a bad `[copies] skip` glob fails here, before anything is measured,
    // as it does in `fp plan`. With it off the overview never reads the globs.
    let root = args.paths.first().cloned().unwrap_or_else(|| ".".into());
    let copies = footprint::project::config_of(&root, options.config.as_deref())?.copies;
    if copies.is_on() {
        footprint::clones::advice::Advice::new(&copies)?;
    }
    let project = Project::load(&args.paths, &options)?;
    let overview = project.overview();
    if args.json {
        let report = Report {
            schema_version: SCHEMA_VERSION,
            overview: &overview,
            files: &project.files,
            graph: &project.graph,
            history: project.history.as_deref(),
            skipped: &project.skipped,
            strict_typing: &project.strictness,
            selection: project.selection.as_ref(),
        };
        if project.history_unborn {
            let mut value = serde_json::to_value(&report)?;
            value["history"] = serde_json::Value::Null;
            value["history_summary"] = serde_json::Value::Null;
            serde_json::to_writer(&mut *out, &value)?;
        } else {
            serde_json::to_writer(&mut *out, &report)?;
        }
        writeln!(out)?;
    } else {
        write!(
            out,
            "{}",
            footprint::overview::text_with_history_reason(
                &overview,
                args.top,
                project.history_unborn,
                !options.history && project.repo.is_some(),
            )
        )?;
    }
    Ok(())
}
