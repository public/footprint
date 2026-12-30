//! `fp plan FILE...`: before changing files, whether to consider refactoring them first.

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use clap::Args;
use footprint::plan::{self, Detail, Target};
use footprint::project::Project;
use footprint::show;

use super::{Load, require_existing, require_readable};

#[derive(Args)]
pub struct PlanArgs {
    /// The files to change: `FILE`, `FILE:START-END` for the lines being changed, or
    /// `FILE#function` for one function. The verdict judges that part.
    #[arg(required_unless_present = "pickup")]
    files: Vec<String>,
    /// The lines behind each reason.
    #[arg(long = "where")]
    locations: bool,
    /// Every finding about each file, with its evidence and suggested action.
    #[arg(long)]
    why: bool,
    /// The notes in full (the reference tier), not as a count, and the partners below the share
    /// `fp plan` names.
    #[arg(long)]
    all: bool,
    /// The directory to measure. Defaults to the nearest one holding `.git` above the first
    /// file, so its history, partners and tests are found.
    #[arg(long)]
    root: Option<PathBuf>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    /// For a post-checkout hook: when the current branch was just created for an issue, say to
    /// run fp plan, and which files earlier work on the issue's family changed; else nothing.
    #[arg(long)]
    pickup: bool,
    #[command(flatten)]
    load: Load,
}

pub fn run(args: PlanArgs, out: &mut impl Write) -> Result<()> {
    let start = args.root.clone().unwrap_or_else(|| PathBuf::from("."));
    if args.pickup {
        // A hook: nothing on any failure.
        if let Ok(Some(hint)) = plan::pickup(&start) {
            write!(out, "{hint}")?;
        }
        return Ok(());
    }
    require_existing(&args.root)?;
    let targets = args
        .files
        .iter()
        .map(|s| Target::parse(s).map_err(|e| anyhow!(e)))
        .collect::<Result<Vec<_>>>()?;
    for t in &targets {
        require_readable(&t.path)?;
        if !t.path.is_file() {
            bail!("no file {}", t.path.display());
        }
    }
    let named_root = args.root.is_some();
    let root = args
        .root
        .unwrap_or_else(|| show::root_for(&targets[0].path));
    let mut options = args.load.options(true);
    options.allow_unborn = true;
    options.splits = false;
    // The clone search, the repeated rules and the unused code run only when something shows
    // them: the lines being studied (`[studying] show`) or the advice on copies.
    let config = footprint::project::config_of(&root, options.config.as_deref())?;
    let copies = config.copies;
    // A bad `skip` glob fails here, before anything is measured, whether the advice is on or not.
    footprint::clones::advice::Advice::new(&copies)?;
    options.clones = copies.is_on() || config.studying.show;
    // Only claim unused code when the whole repository was measured.
    let whole = options.exclude.is_empty()
        && match footprint::history::repo_of(&root) {
            Some(repo) => repo.canonicalize()? == root.canonicalize()?,
            None => named_root,
        };
    let mut project = Project::load(&[root], &options)?;
    let whole = whole
        && project.unreadable.is_empty()
        && project.config.paths.exclude.is_empty()
        && project.files.iter().all(|f| f.parse_error.is_none())
        && project.skipped.is_empty();
    // With history deliberately off, the loader has not needed to check HEAD. We still need to
    // know whether calibration advice can apply, without reading the branch's history.
    if !options.history
        && let Some(repo) = &project.repo
    {
        // `--no-history` must still work when HEAD cannot be read.
        project.history_unborn = footprint::history::probe_unborn_head(repo).unwrap_or(false);
    }
    let cwd = std::env::current_dir()?;
    let shown = |p: &str| -> String {
        let abs = std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p));
        abs.strip_prefix(&cwd)
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|_| p.to_owned())
    };
    let planned = plan::plan(&project, &targets, &shown, whole).map_err(|e| anyhow!(e))?;
    if args.json {
        if project.history_unborn {
            let mut value = serde_json::to_value(&planned)?;
            value["with_partners"] = serde_json::Value::Null;
            value["stale_calibration"] = serde_json::Value::Null;
            if let Some(files) = value["files"].as_array_mut() {
                for file in files {
                    file["partners"] = serde_json::Value::Null;
                    file["weak_partners"] = serde_json::Value::Null;
                }
            }
            serde_json::to_writer(&mut *out, &value)?;
        } else {
            serde_json::to_writer(&mut *out, &planned)?;
        }
        writeln!(out)?;
    } else {
        // The command that lists the rest: this one, with its files.
        let command = format!("fp plan {} --all", args.files.join(" "));
        let detail = Detail {
            locations: args.locations,
            why: args.why,
            all: args.all,
            command: &command,
        };
        write!(
            out,
            "{}",
            plan::text_with_unborn(
                &planned,
                detail,
                project.repo.as_deref(),
                project.history_unborn
            )
        )?;
        if project.history_unborn {
            writeln!(out, "history unavailable: this branch has no commits yet")?;
        }
    }
    Ok(())
}
