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
    /// Where agents' turns go within a task (orientation, editing, fix loops after a failed
    /// check), and which files send them round fix loops, from the activity records.
    Loops(LoopsArgs),
    /// The changes that later needed fixing (SZZ): for each fix commit, the commits its
    /// removed or changed lines blame, as JSON lines.
    Szz(SzzArgs),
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
    /// Mark each row with whether a fix later blamed it, from `fp mine szz` output.
    #[arg(long, value_name = "FILE")]
    szz: Option<PathBuf>,
    /// How soon a fix must follow a change to count as its rework, in days; changes younger
    /// than this are left unmarked.
    #[arg(long, default_value_t = 7)]
    rework_days: i64,
    /// Count every commit a fix blames, not only the most recent per file.
    #[arg(long)]
    all_candidates: bool,
    /// Sample commits by bots too (agents may commit as one).
    #[arg(long)]
    include_bots: bool,
}

#[derive(Args)]
pub struct LoopsArgs {
    /// Repositories to analyse, each on its own. Defaults to the current directory.
    repos: Vec<PathBuf>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct SzzArgs {
    /// The repository. Defaults to the current directory.
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// Fix commits changing more files than this are left out (sweeping changes).
    #[arg(long, default_value_t = 50)]
    max_files: usize,
    /// Leave out files matching this glob; repeatable.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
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
                include_bots: args.include_bots,
            };
            let mut rows = join::join(&args.repo, &commits, &options, |done, of| {
                eprint!("\rfp: measured {done}/{of} changes");
            })?;
            eprintln!();
            if let Some(file) = &args.szz {
                let text = std::fs::read_to_string(file)?;
                let inducing: Vec<footprint::mine::szz::Inducing> = text
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(serde_json::from_str)
                    .collect::<Result<_, _>>()?;
                footprint::mine::szz::attach(
                    &mut rows,
                    &inducing,
                    &commits,
                    args.rework_days * 86_400,
                    !args.all_candidates,
                );
            }
            lines(out, rows)
        }
        MineCommand::Loops(args) => {
            let conn = args.db.open()?;
            let repos = if args.repos.is_empty() {
                vec![PathBuf::from(".")]
            } else {
                args.repos.clone()
            };
            let mut reports = Vec::new();
            for repo in &repos {
                let project = footprint::project::Project::load(
                    std::slice::from_ref(repo),
                    &footprint::project::Options {
                        agents_db: None,
                        history: false,
                        ..footprint::project::Options::default()
                    },
                )?;
                reports.push(footprint::mine::loops::analyse(&conn, &project)?);
            }
            if args.json {
                serde_json::to_writer(&mut *out, &reports)?;
                writeln!(out)?;
            } else {
                write!(out, "{}", footprint::mine::loops::text(&reports))?;
            }
            Ok(())
        }
        MineCommand::Szz(args) => {
            let commits = git::mine(
                &args.repo,
                &git::Options {
                    max_files: args.max_files,
                    exclude: args.exclude,
                    log_args: Vec::new(),
                },
            )?;
            let found = footprint::mine::szz::mine(&args.repo, &commits, |done, of| {
                eprint!("\rfp: blamed {done}/{of} fixes");
            })?;
            eprintln!();
            lines(out, found)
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
