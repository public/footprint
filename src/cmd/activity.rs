//! `fp activity`: the per-repository summary of agents' work, for boxes with no database
//! (docs/data-loop.md).

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use footprint::activity;
use sha2::{Digest, Sha256};

use super::db::DbPath;
use super::require_existing;

#[derive(Subcommand)]
pub enum ActivityCommand {
    /// Write the summary of what agents did in a repository over the last days, from the
    /// database: per file, reads, bytes read, edits, failed edits, failed checks and tasks.
    /// Counts and file names only. Writes nothing when there was no activity.
    Export(ExportArgs),
}

#[derive(Args)]
pub struct ExportArgs {
    /// The repository: a clone, as the database's records name its root.
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// The repository's name in the summary (default: its directory's name).
    #[arg(long)]
    name: Option<String>,
    /// Days the summary covers, ending yesterday (UTC).
    #[arg(long, default_value_t = 90)]
    days: u32,
    /// Today, `YYYY-MM-DD` (default: the clock's, UTC); for tests and reruns.
    #[arg(long, value_name = "DATE")]
    today: Option<String>,
    /// The directory to write `activity.json` and `activity.manifest.json` to.
    #[arg(short, long, value_name = "DIR")]
    output: PathBuf,
    #[command(flatten)]
    db: DbPath,
}

pub fn run(command: ActivityCommand, out: &mut impl Write) -> Result<()> {
    match command {
        ActivityCommand::Export(args) => export(args, out),
    }
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()?;
    if !out.status.success() {
        bail!(
            "git {} failed in {}: {}",
            args.join(" "),
            repo.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn export(args: ExportArgs, out: &mut impl Write) -> Result<()> {
    require_existing([&args.repo])?;
    let repo = footprint::resolve::normalise(&std::path::absolute(&args.repo)?);
    let root = repo;
    let name = args.name.clone().unwrap_or_else(|| {
        root.file_name()
            .map_or_else(|| "repo".into(), |n| n.to_string_lossy().into_owned())
    });
    let today = match &args.today {
        Some(d) => d.clone(),
        None => {
            rusqlite::Connection::open_in_memory()?
                .query_row("SELECT date('now')", [], |r| r.get(0))?
        }
    };
    let (from, to) = activity::window(&today, args.days)?;
    let head = git(&root, &["rev-parse", "HEAD"])?.trim().to_owned();
    let tree: HashSet<String> = git(&root, &["ls-tree", "-r", "--name-only", "HEAD"])?
        .lines()
        .map(str::to_owned)
        .collect();
    let conn = args.db.open_read()?;
    let summary = activity::summarise(
        &conn,
        &root.to_string_lossy(),
        &name,
        (&from, &to),
        &today,
        &head,
        &|path| tree.contains(path),
    )?;
    let Some(summary) = summary else {
        writeln!(
            out,
            "no activity in {name} from {from} to {to}: nothing written"
        )?;
        return Ok(());
    };
    let json = summary.json();
    std::fs::create_dir_all(&args.output)?;
    let manifest = serde_json::json!({
        "package": format!("fp-activity-{name}"), "version": today, "repo": name,
        "format": activity::FORMAT, "bytes": json.len(),
        "sha256": Sha256::digest(json.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>(),
    });
    std::fs::write(args.output.join("activity.json"), &json).context("writing activity.json")?;
    std::fs::write(
        args.output.join("activity.manifest.json"),
        serde_json::to_string_pretty(&manifest)? + "\n",
    )?;
    writeln!(
        out,
        "{name}: {} file(s), {} task(s), {from} to {to}, {} bytes{}",
        summary.files.len(),
        summary.tasks,
        json.len(),
        if summary.truncated {
            " (truncated)"
        } else {
            ""
        }
    )?;
    Ok(())
}
