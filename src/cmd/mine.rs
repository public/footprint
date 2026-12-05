//! `fp mine`: turn agent sessions and git history into records, and study them.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Subcommand};
use footprint::mine::{claude, git, join, report};

use super::db::DbPath;

#[derive(Subcommand)]
pub enum MineCommand {
    /// Session transcripts to records, as JSON lines on standard output.
    Sessions(SessionsArgs),
    /// A repository's history as the files each commit changed, as JSON lines.
    Git(GitArgs),
    /// For sampled changes, each edited file with fp's metrics from before the change, and
    /// how far the change spread, as JSON lines.
    Join(JoinArgs),
    /// Which metrics say anything beyond size, from `fp mine join` output (one file per
    /// repository).
    Report(ReportArgs),
}

#[derive(Args)]
pub struct SessionsArgs {
    /// Transcript files, or directories holding them (one level down).
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    /// The agent harness that wrote them.
    #[arg(long, default_value = "claude-code", value_parser = ["claude-code"])]
    harness: String,
    /// Store the records in the database (replacing earlier mining of the same sessions)
    /// instead of printing them.
    #[arg(long)]
    into_db: bool,
    /// Read the transcripts' paths under FROM as under TO on this machine (FROM=TO;
    /// repeatable): for agents that worked in a box or a cloud session, such as
    /// `/workspace/app=/home/me/src/app`.
    #[arg(long, value_name = "FROM=TO")]
    map_path: Vec<claude::PathMap>,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct GitArgs {
    /// The repository. Defaults to the current directory.
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// Mark commits changing more files than this as skipped (sweeping changes).
    #[arg(long, default_value_t = 50)]
    max_files: usize,
    /// Leave out files matching this glob, on top of lockfiles and the built-in generated and
    /// vendored patterns; repeatable.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// Arguments for `git log` after `--`: a revision range, `--since=…`.
    #[arg(last = true)]
    log_args: Vec<String>,
}

#[derive(Args)]
pub struct JoinArgs {
    /// The repository. Defaults to the current directory.
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// How many changes to sample, evenly spaced through history.
    #[arg(long, default_value_t = 100)]
    sample: usize,
    /// Commits changing more files than this aren't one change.
    #[arg(long, default_value_t = 50)]
    max_files: usize,
    /// Leave out files matching this glob, from history and from measuring; repeatable.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// How many dependency edges reach follows.
    #[arg(long, default_value_t = 2)]
    hops: usize,
}

#[derive(Args)]
pub struct ReportArgs {
    /// Files written by `fp mine join`; each is one repository, named by its file name.
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
}

pub fn run(command: MineCommand, out: &mut impl Write) -> Result<()> {
    match command {
        MineCommand::Sessions(args) => sessions(args, out),
        MineCommand::Git(args) => {
            let options = git::Options {
                max_files: args.max_files,
                exclude: args.exclude,
                log_args: args.log_args,
            };
            lines(out, git::mine(&args.repo, &options)?)
        }
        MineCommand::Join(args) => {
            let git_options = git::Options {
                max_files: args.max_files,
                exclude: args.exclude.clone(),
                log_args: Vec::new(),
            };
            let commits = git::mine(&args.repo, &git_options)?;
            let options = join::Options {
                sample: args.sample,
                exclude: args.exclude,
                hops: args.hops,
            };
            let rows = join::join(&args.repo, &commits, &options, |done, of| {
                eprint!("\rfp: measured {done}/{of} changes");
            })?;
            eprintln!();
            lines(out, rows)
        }
        MineCommand::Report(args) => {
            let mut reports = Vec::new();
            for file in &args.files {
                let text = std::fs::read_to_string(file)?;
                let rows: Vec<join::Row> = text
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(serde_json::from_str)
                    .collect::<Result<_, _>>()?;
                let name = file
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("repo")
                    .to_owned();
                reports.push(report::analyse(&name, &rows));
            }
            if args.json {
                serde_json::to_writer(&mut *out, &reports)?;
                writeln!(out)?;
            } else {
                write!(out, "{}", report::text(&reports))?;
            }
            Ok(())
        }
    }
}

/// Each item as one line of JSON.
fn lines<T: serde::Serialize>(out: &mut impl Write, items: Vec<T>) -> Result<()> {
    for item in items {
        serde_json::to_writer(&mut *out, &item)?;
        writeln!(out)?;
    }
    Ok(())
}

fn sessions(args: SessionsArgs, out: &mut impl Write) -> Result<()> {
    let mut transcripts = Vec::new();
    for path in &args.paths {
        if path.is_dir() {
            let mut found: Vec<PathBuf> = std::fs::read_dir(path)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "jsonl"))
                .collect();
            found.sort();
            transcripts.extend(found);
        } else {
            transcripts.push(path.clone());
        }
    }
    let mut conn = if args.into_db {
        Some(args.db.open()?)
    } else {
        None
    };
    let mut skipped = 0;
    let mut stored = 0;
    for transcript in transcripts {
        match claude::mine_mapped(&transcript, &args.map_path)? {
            Some(events) => match conn.as_mut() {
                Some(conn) => {
                    footprint::db::replace_sessions(conn, "transcript", &events)?;
                    stored += 1;
                }
                None => footprint::events::write(&events, out)?,
            },
            None => skipped += 1,
        }
    }
    if conn.is_some() {
        eprintln!("fp: stored {stored} session(s)");
    }
    if skipped > 0 {
        eprintln!("fp: skipped {skipped} session(s) that didn't run in a git repository");
    }
    Ok(())
}
