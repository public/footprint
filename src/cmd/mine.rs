//! `fp mine`: turn agent sessions and git history into records, and study them.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use footprint::mine::{agents, claude, git, join, ledger, openhands, pi, report};

use super::db::DbPath;
use super::require_existing;

#[derive(Subcommand)]
pub enum MineCommand {
    /// Session transcripts to records, as JSON lines on standard output.
    Sessions(SessionsArgs),
    /// Published agent trajectories (benchmark runs) to records, one session per
    /// trajectory, as JSON lines on standard output.
    Trajectories(TrajectoriesArgs),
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
    /// Which metrics predict what changing a file costs agents (what the tasks that changed
    /// it read), beyond the file's size, from the activity records of each repository.
    Agents(AgentsArgs),
    /// Whether fp's reading list (a changed file's dependencies and dependents) holds what
    /// agents read, measuring each repository as it was when each task started.
    Reads(ReadsArgs),
    /// What agents read around the lines a reference patch changes, before their first edit:
    /// in the functions it touches, the rest of the file, inline tests, other files.
    Context(ContextArgs),
    /// How well fp reads agents' shell commands, from bash-only agents' published runs:
    /// classified reads checked against what each command printed, reads missed, and edits
    /// against the run's final patch, with the commonest misses by command shape.
    ShellEval(ShellEvalArgs),
    /// Whether the code a task changes predicts how many tokens agents spent on it, beyond the
    /// task's size: published runs' token counts against the reference patch's files at the
    /// base commit.
    ///
    /// https://github.com/public/footprint/blob/main/docs/research/08-tokens.md
    Tokens(TokensArgs),
    /// Effort that didn't stick, per file: changes whose CI failed on the code, that were sent
    /// back in review (and the files the review cited), that a bug fix later changed, or that
    /// were reverted; from the forge's notes and audit log and the tracker's bugs; against fp's
    /// metrics. CI minutes come from ran_s only; runs without it are counted and left out, and
    /// runs whose box ended without a status are counted apart, blamed on no file.
    ///
    /// https://github.com/public/footprint/blob/main/docs/research/10-waste.md
    Waste(WasteArgs),
    /// One JSON line per branch that reached main: its issue (type, priority, labels), what
    /// agents spent on it and on which models, and how it went (CI failures on the code,
    /// box-ended CI runs counted apart, send-backs, review threads, later bug fixes, reverts).
    /// CI minutes come from ran_s only; a run without it is counted and left out.
    Outcomes(OutcomesArgs),
    /// Label agent steps by rule: role × target × result, from steps in fp's step format
    /// (JSON lines from `scripts/motifs/convert-*`), with what no rule knows marked for the
    /// LLM labeller.
    ///
    /// https://github.com/public/footprint/blob/main/docs/research/29-agent-motifs-design.md
    Steps(StepsArgs),
}

#[derive(Args)]
pub struct StepsArgs {
    /// The steps file (default: standard input).
    file: Option<PathBuf>,
}

#[derive(Args)]
pub struct OutcomesArgs {
    /// The repository, a clone with the forge's records fetched (as for `fp mine waste`); from
    /// a subdirectory too it covers the whole repository.
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// The tracker's issues as JSON (`bd list --all --json`): each row's type, priority and
    /// labels, and the bugs whose fixes count as later fixes.
    #[arg(long)]
    issues: Option<PathBuf>,
    /// Only branches merged at or after this time (RFC 3339, or a date: 2026-12-01).
    #[arg(long)]
    since: Option<String>,
    /// Only branches merged before this time.
    #[arg(long)]
    until: Option<String>,
    /// The footprint.toml whose `[beads] branch` says how branch names name their issue;
    /// default the repository's own.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Leave fp's metrics at each branch's base out (they measure the repository once for each
    /// commit branches were made on, which takes a while).
    #[arg(long)]
    no_metrics: bool,
    /// Also keep the rows in the database's `outcomes` table: the rows merged in the window
    /// (--since, --until) are replaced, so running again doesn't duplicate them. Rows there
    /// written by an earlier version of fp keep their old ci_failed_runs and first_pass until
    /// this runs again over their window; the new CI fields are in the row JSON, not new
    /// columns.
    #[arg(long)]
    into_db: bool,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct WasteArgs {
    /// The repository, a clone with the forge's notes and audit ref fetched
    /// (`git fetch origin 'refs/notes/*:refs/notes/*' 'refs/mf/reviews/*:refs/mf/reviews/*'
    /// refs/mf/audit:refs/mf/audit`).
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// The bug issues: the tracker's export as JSON (an array of objects with `id`, like
    /// `bd list --all --type bug --json`), or one id per line.
    #[arg(long)]
    bugs: Option<PathBuf>,
    /// Rank and count a file (in the table and in the correlations with fp's metrics) only with
    /// this many changes.
    #[arg(long, default_value_t = 3)]
    min_changes: usize,
    /// The ref holding the forge's CI results, as notes on commits.
    #[arg(long, default_value = "refs/notes/ci")]
    ci_notes: String,
    /// The forge's reviews, one ref each (threads included); the review notes are read only
    /// when there are none.
    #[arg(long, default_value = "refs/mf/reviews")]
    reviews: String,
    /// The ref holding older forges' reviews, as notes on commits; read only when there are no
    /// reviews.
    #[arg(long, default_value = "refs/notes/review")]
    review_notes: String,
    /// The ref holding the forge's log of merges (`audit.jsonl`).
    #[arg(long, default_value = "refs/mf/audit")]
    audit: String,
    /// Tie changes to the agent tasks that worked on their branch (`checkout` records) and
    /// count their tokens, from this database.
    #[arg(long)]
    costs: bool,
    #[command(flatten)]
    db: DbPath,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct TokensArgs {
    /// Runs as JSON lines: source, model, instance_id, turns, input_tokens,
    /// cache_read_tokens, cache_write_tokens, output_tokens, and steps with
    /// tool_output_bytes (see `footprint::mine::tokens::Run`).
    #[arg(long)]
    runs: PathBuf,
    /// Tasks as JSON lines of {instance_id, repo, base_commit, patch}.
    #[arg(long)]
    tasks: PathBuf,
    /// Directory of repository clones, `<owner>__<name>`; missing ones are cloned (no blobs).
    #[arg(long)]
    repos: PathBuf,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct ShellEvalArgs {
    /// Trajectory files, or directories of them (one level down; each directory is a label,
    /// such as one submission).
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    /// The agent that wrote them.
    #[arg(long, default_value = "mini-swe-agent", value_parser = ["mini-swe-agent", "openhands"])]
    format: String,
    /// Tasks as JSON lines of {instance_id, repo, base_commit}.
    #[arg(long)]
    tasks: PathBuf,
    /// Directory of repository clones, `<owner>__<name>`; missing ones are cloned (no blobs).
    #[arg(long)]
    repos: PathBuf,
    /// A path the agent's checkout had (repeatable), such as SWE-bench's `/testbed`. When none
    /// is given and the trajectory doesn't say, each run's commonest absolute `cd` target.
    #[arg(long, value_name = "PATH")]
    checkout_alias: Vec<String>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct SessionsArgs {
    /// Transcript files, or directories holding them (one level down; pi's `sessions/` tree is
    /// read recursively).
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    /// The agent harness that wrote them.
    #[arg(long, default_value = "claude-code", value_parser = ["claude-code", "pi"])]
    harness: String,
    /// Store the records in the database (replacing earlier mining of the same sessions)
    /// instead of printing them.
    #[arg(long)]
    into_db: bool,
    /// Record under this source (default `transcript`) and count each session once, however
    /// many copies of its transcript there are: a copy equal to what was mined, or shorter,
    /// changes nothing; a longer one that starts with it replaces the session's rows; one that
    /// differs is reported and left out. Search patterns are not stored. For a nightly job
    /// over the run directories of agents' boxes; it needs `--into-db`.
    #[arg(long, value_name = "NAME", requires = "into_db")]
    source: Option<String>,
    /// With `--source`: mine every copy again, whatever was mined before.
    #[arg(long, requires = "source")]
    remine: bool,
    /// Read the transcripts' paths under FROM as under TO on this machine (FROM=TO;
    /// repeatable): for agents that worked in a box or a cloud session, such as
    /// `/workspace/app=/home/me/src/app`.
    #[arg(long, value_name = "FROM=TO")]
    map_path: Vec<claude::PathMap>,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct TrajectoriesArgs {
    /// Files of trajectories, one JSON object per line.
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// The agent and shape they were written in.
    #[arg(long, value_parser = ["openhands"])]
    format: String,
    /// The directory holding a clone of each repository, as `<owner>__<repo>`.
    #[arg(long)]
    repos: PathBuf,
    /// The benchmark's instances, JSON lines with `instance_id`, `repo` and `base_commit`,
    /// for trajectories that don't carry them.
    #[arg(long)]
    instances: Option<PathBuf>,
    /// Keep every run of an instance, not only one (a resolved one when there is one).
    #[arg(long)]
    all_runs: bool,
    /// Another path the agent's checkout had (repeatable): a benchmark image's, such as
    /// SWE-bench's `/testbed` and `/repo`, used when the trajectory doesn't name its checkout
    /// and to place paths under it.
    #[arg(long, value_name = "PATH")]
    checkout_alias: Vec<PathBuf>,
    /// Store the records in the database under this source (replacing earlier mining of the
    /// same sessions) instead of printing them.
    #[arg(long, value_name = "SOURCE")]
    into_db: Option<String>,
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
    /// Leave out files matching this glob (gitignore syntax, from the repository's root), on
    /// top of lockfiles and the built-in generated and vendored patterns; repeatable.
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
    /// Leave out files matching this glob, from history and from measuring (gitignore syntax,
    /// from the repository's root, also when started in a subdirectory); repeatable.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// How many dependency edges reach follows.
    #[arg(long, default_value_t = 2)]
    hops: usize,
    /// Mark each row with whether a fix later blamed it, from `fp mine szz` output.
    #[arg(long, value_name = "FILE")]
    szz: Option<PathBuf>,
    /// How soon a fix must follow a change to count as its rework, in days; changes made
    /// less than this before the newest commit are left unmarked.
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
    /// The repository. Defaults to the current directory; from a subdirectory too it covers
    /// the whole repository.
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// Fix commits changing more files than this are left out (sweeping changes).
    #[arg(long, default_value_t = 50)]
    max_files: usize,
    /// Leave out files matching this glob (gitignore syntax, from the repository's root);
    /// repeatable.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
}

#[derive(Args)]
pub struct AgentsArgs {
    /// Repositories to analyse, each on its own. Defaults to the current directory.
    repos: Vec<PathBuf>,
    /// Leave out paths matching this glob (gitignore syntax, from each path given); repeatable.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct ContextArgs {
    /// Repositories to analyse, each on its own; a subdirectory stands for its repository.
    #[arg(required = true)]
    repos: Vec<PathBuf>,
    /// Reference patches as JSON lines of {instance_id, patch}; a session named
    /// `<instance>:<run>` takes its instance's patch.
    #[arg(long, value_name = "FILE")]
    gold: PathBuf,
    /// Place only reads with a line range, leaving out whole-file reads (`cat`, a whole-file
    /// view), whose size follows the file's, not the agent's choice.
    #[arg(long)]
    ranged_only: bool,
    /// Print as JSON (every task).
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct ReadsArgs {
    /// Repositories to analyse, each on its own. Defaults to the current directory.
    repos: Vec<PathBuf>,
    /// Leave out paths matching this glob (gitignore syntax, from the repository's root);
    /// repeatable.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// How many dependency edges the reading list follows.
    #[arg(long, default_value_t = 2)]
    hops: usize,
    /// Print as JSON (every task).
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct ReportArgs {
    /// Files written by `fp mine join`; each is one repository, named by its file name.
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    /// The repository root (or a directory in it) whose failed edits to read, once per report
    /// file in order (one root applies to every file). Without it, each file's stem is matched
    /// to the database repository directory's name. A directory that is gone, or was never
    /// on this machine, is accepted when the database has records under it.
    #[arg(long = "repo")]
    repos: Vec<PathBuf>,
    /// The activity database to read failed edits from (default: the usual database, if it
    /// exists).
    #[command(flatten)]
    db: DbPath,
}

/// The repositories a command is given.
fn repositories(command: &MineCommand) -> &[PathBuf] {
    use std::slice::from_ref;
    match command {
        MineCommand::Git(a) => from_ref(&a.repo),
        MineCommand::Join(a) => from_ref(&a.repo),
        MineCommand::Szz(a) => from_ref(&a.repo),
        MineCommand::Waste(a) => from_ref(&a.repo),
        MineCommand::Outcomes(a) => from_ref(&a.repo),
        MineCommand::Loops(a) => &a.repos,
        MineCommand::Agents(a) => &a.repos,
        MineCommand::Reads(a) => &a.repos,
        MineCommand::Context(a) => &a.repos,
        // Files of records, which fail on their own when missing; `--repos`, where clones go,
        // which need not be there yet; and `report --repo`, which `report` checks itself.
        MineCommand::Report(_)
        | MineCommand::Sessions(_)
        | MineCommand::Trajectories(_)
        | MineCommand::ShellEval(_)
        | MineCommand::Tokens(_)
        | MineCommand::Steps(_) => &[],
    }
}

pub fn run(command: MineCommand, out: &mut impl Write) -> Result<()> {
    require_existing(repositories(&command))?;
    match command {
        MineCommand::Sessions(args) => sessions(args, out),
        MineCommand::Trajectories(args) => trajectories(args, out),
        MineCommand::ShellEval(args) => shell_eval(args, out),
        MineCommand::Tokens(args) => tokens(args, out),
        MineCommand::Waste(args) => waste(args, out),
        MineCommand::Outcomes(args) => outcomes(args, out),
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
        MineCommand::Steps(args) => {
            let input: Box<dyn std::io::BufRead> = match &args.file {
                Some(f) => Box::new(std::io::BufReader::new(std::fs::File::open(f)?)),
                None => Box::new(std::io::stdin().lock()),
            };
            let (steps, llm) = footprint::mine::steps::label(input, &mut *out)?;
            eprintln!("fp: {steps} steps, {llm} for the LLM");
            Ok(())
        }
        MineCommand::Loops(args) => {
            let conn = args.db.open_read()?;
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
            if let Some(warning) = found.warning() {
                footprint::sanitize::eprintln(format_args!("{warning}"));
            }
            lines(out, found.inducing)
        }
        MineCommand::Agents(args) => agents(args, out),
        MineCommand::Reads(args) => reads(args, out),
        MineCommand::Context(args) => context(args, out),
        MineCommand::Report(args) => report(args, out),
    }
}

/// An explicit repository root in the form the activity database stores it.
fn repo_root(path: &Path) -> Result<String> {
    let abs = std::path::absolute(footprint::history::whole_repo(path))?;
    Ok(footprint::resolve::normalise(&abs)
        .to_string_lossy()
        .into_owned())
}

fn report(args: ReportArgs, out: &mut impl Write) -> Result<()> {
    if args.repos.len() > 1 && args.repos.len() != args.files.len() {
        bail!(
            "fp mine report: pass one --repo, or one per report file ({} files)",
            args.files.len()
        );
    }
    let conn = args.db.open_if_exists()?;
    let roots = match &conn {
        Some(conn) => footprint::db::repo_roots(conn)?,
        None => Vec::new(),
    };
    // `--repo` is a key into the database and nothing is read there: a checkout that is gone, or
    // was never on this machine, will do when the database has records under it.
    for repo in &args.repos {
        let Err(missing) = require_existing([repo]) else {
            continue;
        };
        let root = repo_root(repo)?;
        let recorded = match &conn {
            Some(conn) => {
                roots.contains(&root) || !footprint::db::failed_edits(conn, &root)?.is_empty()
            }
            None => false,
        };
        if !recorded {
            return Err(missing);
        }
    }
    let mut reports = Vec::new();
    for (i, file) in args.files.iter().enumerate() {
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
        let chosen = match args.repos.len() {
            0 => {
                let matches: Vec<&String> = roots
                    .iter()
                    .filter(|root| {
                        Path::new(root)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n == name)
                    })
                    .collect();
                (matches.len() == 1).then(|| matches[0].clone())
            }
            1 => Some(repo_root(&args.repos[0])?),
            _ => Some(repo_root(&args.repos[i])?),
        };
        let failed = match (&conn, chosen.as_deref()) {
            (Some(conn), Some(repo)) => footprint::db::failed_edits(conn, repo)?,
            _ => Default::default(),
        };
        reports.push(report::analyse(&name, &rows, &failed));
    }
    if args.json {
        serde_json::to_writer(&mut *out, &reports)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", report::text(&reports))?;
    }
    Ok(())
}

/// Each item as one line of JSON.
fn lines<T: serde::Serialize>(out: &mut impl Write, items: Vec<T>) -> Result<()> {
    for item in items {
        serde_json::to_writer(&mut *out, &item)?;
        writeln!(out)?;
    }
    Ok(())
}

/// The transcript files `args` name, a directory's in order; with `--source`, the copies of
/// one session together, the largest first: it is mined once and the others are then the same
/// or older, whatever order the run directories list in.
fn transcripts_of(args: &SessionsArgs) -> Result<Vec<PathBuf>> {
    let mut transcripts = Vec::new();
    for path in &args.paths {
        if path.is_dir() {
            let mut found: Vec<PathBuf> = if args.harness == "pi" {
                // pi keeps sessions under a directory named for their working directory.
                pi::transcripts(path)?
            } else {
                std::fs::read_dir(path)?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "jsonl"))
                    .collect()
            };
            found.sort();
            transcripts.extend(found);
        } else {
            transcripts.push(path.clone());
        }
    }
    if args.source.is_some() {
        let key = |p: &PathBuf| {
            (
                p.file_stem().map(|s| s.to_os_string()),
                std::cmp::Reverse(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)),
            )
        };
        transcripts.sort_by_cached_key(key);
    }
    Ok(transcripts)
}

/// The session a transcript file holds, as mining names it.
fn session_id(transcript: &Path) -> String {
    transcript
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_owned()
}

fn sessions(args: SessionsArgs, out: &mut impl Write) -> Result<()> {
    let transcripts = transcripts_of(&args)?;
    let conn = if args.into_db {
        Some(args.db.open()?)
    } else {
        None
    };
    let source = args.source.as_deref().unwrap_or("transcript");
    let mut tally = Tally::default();
    for transcript in transcripts {
        let session = session_id(&transcript);
        match conn.as_ref() {
            Some(conn) => {
                let decision = if args.source.is_some() {
                    ledger::decide(conn, source, &session, &transcript, args.remine)?
                } else {
                    ledger::decide_replace(conn, source, &session, &transcript)?
                };
                let ready = match decision {
                    ledger::Decision::Mine(ready) => ready,
                    ledger::Decision::Left(verdict) => {
                        tally.turned_away(verdict, &transcript);
                        continue;
                    }
                };
                mine_into_db(
                    conn,
                    source,
                    &transcript,
                    &session,
                    &args,
                    &ready,
                    &mut tally,
                )?;
            }
            None => mine_to_stdout(&args, &transcript, out, &mut tally)?,
        }
    }
    tally.report(conn.is_some(), args.source.is_some());
    Ok(())
}

/// Stream a session's records into the database in one transaction, with its ledger entry.
fn mine_into_db(
    conn: &rusqlite::Connection,
    source: &str,
    transcript: &Path,
    session: &str,
    args: &SessionsArgs,
    ready: &ledger::Ready,
    tally: &mut Tally,
) -> Result<()> {
    let mut writer: Option<footprint::db::SessionWriter<'_>> = None;
    let mined = {
        let drop_patterns = args.source.is_some();
        let mut emit = |mut e: footprint::events::Event| -> Result<()> {
            if drop_patterns {
                e.drop_pattern();
            }
            if writer.is_none() {
                writer = Some(footprint::db::SessionWriter::start(conn, source, session)?);
            }
            writer.as_mut().expect("session writer").insert(&e)
        };
        match args.harness.as_str() {
            "pi" => pi::mine_mapped_into(transcript, &args.map_path, &mut emit),
            _ => claude::mine_mapped_into(transcript, &args.map_path, &mut emit),
        }
    };
    match mined {
        Ok(true) => {
            // The session record is the first event, so the writer is open.
            let writer = writer.take().expect("a mined session");
            let whole = match ready.still_whole(transcript) {
                Ok(whole) => whole,
                Err(e) => {
                    writer.rollback();
                    return Err(e);
                }
            };
            if !whole {
                writer.rollback();
                tally.busy += 1;
                return Ok(());
            }
            let run = ledger::run_of(transcript);
            writer.finish(|tx| ledger::record_ready(tx, source, session, run.as_deref(), ready))?;
            tally.stored += 1;
        }
        Ok(false) => {
            if let Some(writer) = writer.take() {
                writer.rollback();
            }
            tally.skipped += 1;
        }
        Err(e) => {
            if let Some(writer) = writer.take() {
                writer.rollback();
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Stream a session's records as JSON lines to standard output.
fn mine_to_stdout(
    args: &SessionsArgs,
    transcript: &Path,
    out: &mut impl Write,
    tally: &mut Tally,
) -> Result<()> {
    let mined = {
        let mut emit = |e: footprint::events::Event| -> Result<()> {
            footprint::events::write(std::slice::from_ref(&e), out)?;
            Ok(())
        };
        match args.harness.as_str() {
            "pi" => pi::mine_mapped_into(transcript, &args.map_path, &mut emit),
            _ => claude::mine_mapped_into(transcript, &args.map_path, &mut emit),
        }
    };
    match mined {
        Ok(true) => {}
        Ok(false) => tally.skipped += 1,
        Err(e) => return Err(e),
    }
    Ok(())
}

#[derive(Default)]
struct Tally {
    stored: usize,
    unchanged: usize,
    older: usize,
    conflicts: usize,
    busy: usize,
    skipped: usize,
}

impl Tally {
    fn report(&self, into_db: bool, ledger: bool) {
        if into_db && ledger {
            footprint::sanitize::eprintln(format_args!(
                "fp: stored {}, unchanged {}, older {}, conflicts {}, busy {}",
                self.stored, self.unchanged, self.older, self.conflicts, self.busy
            ));
        } else if into_db {
            footprint::sanitize::eprintln(format_args!("fp: stored {} session(s)", self.stored));
        }
        if self.skipped > 0 {
            footprint::sanitize::eprintln(format_args!(
                "fp: skipped {} session(s) that didn't run in a git repository",
                self.skipped
            ));
        }
    }

    /// Count a copy that the ledger turned away, by what it said of it.
    fn turned_away(&mut self, verdict: ledger::Verdict, transcript: &Path) {
        match verdict {
            ledger::Verdict::Unchanged => self.unchanged += 1,
            ledger::Verdict::Older => self.older += 1,
            _ => {
                self.conflicts += 1;
                footprint::sanitize::eprintln(format_args!(
                    "fp: conflict: {} has the id of a mined session and different content; left out",
                    transcript.display()
                ));
            }
        }
    }
}

fn trajectories(args: TrajectoriesArgs, out: &mut impl Write) -> Result<()> {
    use std::collections::BTreeMap;
    use std::io::BufRead;
    let repos = footprint::resolve::normalise(&std::path::absolute(&args.repos)?);
    let instances = match &args.instances {
        Some(path) => openhands::instances(&std::fs::read_to_string(path)?),
        None => Default::default(),
    };
    // One run per instance unless every run is wanted: a resolved one over one that isn't,
    // else the first.
    let mut kept: BTreeMap<String, Vec<openhands::Mined>> = BTreeMap::new();
    let (mut rows, mut dropped) = (0usize, 0usize);
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    for file in &args.files {
        let reader = std::io::BufReader::new(std::fs::File::open(file)?);
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            rows += 1;
            let row: serde_json::Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => {
                    *skipped.entry("unreadable".into()).or_default() += 1;
                    continue;
                }
            };
            match openhands::mine(&row, &repos, &instances, &args.checkout_alias) {
                Ok(m) => {
                    dropped += m.dropped;
                    let runs = kept.entry(m.instance.clone()).or_default();
                    if args.all_runs || runs.is_empty() {
                        runs.push(m);
                    } else if m.resolved && !runs[0].resolved {
                        runs[0] = m;
                    }
                }
                Err(skip) => *skipped.entry(format!("{skip:?}")).or_default() += 1,
            }
        }
    }
    let mut conn = match &args.into_db {
        Some(_) => Some(args.db.open()?),
        None => None,
    };
    let mut sessions = 0;
    for m in kept.values().flatten() {
        sessions += 1;
        match (conn.as_mut(), &args.into_db) {
            (Some(conn), Some(source)) => footprint::db::replace_sessions(conn, source, &m.events)?,
            _ => footprint::events::write(&m.events, out)?,
        }
    }
    footprint::sanitize::eprintln(format_args!(
        "fp: {rows} trajectories, {sessions} session(s) from {} instance(s); {dropped} path(s) outside the checkout dropped",
        kept.len()
    ));
    for (why, n) in skipped {
        footprint::sanitize::eprintln(format_args!("fp: skipped {n}: {why}"));
    }
    Ok(())
}

fn agents(args: AgentsArgs, out: &mut impl Write) -> Result<()> {
    let conn = args.db.open_read()?;
    let repos = if args.repos.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        args.repos.clone()
    };
    let mut reports = Vec::new();
    for repo in &repos {
        let options = footprint::project::Options {
            exclude: args.exclude.clone(),
            agents_db: None,
            ..footprint::project::Options::default()
        };
        let project = footprint::project::Project::load(std::slice::from_ref(repo), &options)?;
        let Some(root) = &project.repo else {
            anyhow::bail!("{} isn't in a git repository", repo.display());
        };
        let tasks = footprint::db::editing_tasks(&conn, &root.to_string_lossy())?;
        let costs = agents::costs(&tasks);
        reports.push(agents::analyse(&project, &costs));
    }
    if args.json {
        serde_json::to_writer(&mut *out, &reports)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", agents::text(&reports))?;
    }
    Ok(())
}

fn reads(args: ReadsArgs, out: &mut impl Write) -> Result<()> {
    let conn = args.db.open_read()?;
    let repos = if args.repos.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        args.repos.clone()
    };
    let mut reports = Vec::new();
    for repo in &repos {
        // Sessions run in work trees: there is nothing to report on, and the repository around a
        // bare one is another.
        if footprint::history::bare_repo(repo).is_some() {
            anyhow::bail!(
                "{} is a bare repository: it has no work tree for sessions to have run in",
                repo.display()
            );
        }
        // A link into a repository's subdirectory is that repository's.
        let Some(root) = footprint::history::repo_of(&footprint::history::whole_repo(repo)) else {
            anyhow::bail!("{} isn't in a git repository", repo.display());
        };
        let root = footprint::resolve::normalise(&std::path::absolute(&root)?);
        let tasks = footprint::db::task_activity(&conn, &root.to_string_lossy())?;
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let report = footprint::mine::reads::analyse(
            &root,
            &tasks,
            &args.exclude,
            args.hops,
            |done, of| {
                eprint!(
                    "\rfp: {}: measured {done}/{of} snapshots",
                    footprint::sanitize::escaped(&name)
                );
            },
        )?;
        eprintln!();
        reports.push(report);
    }
    if args.json {
        serde_json::to_writer(&mut *out, &reports)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", footprint::mine::reads::text(&reports))?;
    }
    Ok(())
}

fn context(args: ContextArgs, out: &mut impl Write) -> Result<()> {
    let conn = args.db.open_read()?;
    let mut gold = std::collections::HashMap::new();
    for line in std::fs::read_to_string(&args.gold)?.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line)?;
        if let (Some(id), Some(patch)) = (v["instance_id"].as_str(), v["patch"].as_str()) {
            gold.insert(id.to_owned(), patch.to_owned());
        }
    }
    let mut reports = Vec::new();
    for repo in &args.repos {
        let root = footprint::resolve::normalise(&std::path::absolute(
            footprint::history::whole_repo(repo),
        )?);
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        reports.push(footprint::mine::context::analyse(
            &conn,
            &root,
            &gold,
            args.ranged_only,
            |done, of| {
                eprint!(
                    "\rfp: {}: measured {done}/{of} snapshots",
                    footprint::sanitize::escaped(&name)
                );
            },
        )?);
        eprintln!();
    }
    if args.json {
        serde_json::to_writer(&mut *out, &reports)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", footprint::mine::context::text(&reports))?;
    }
    Ok(())
}

fn shell_eval(args: ShellEvalArgs, out: &mut impl Write) -> Result<()> {
    use footprint::mine::shell_eval;
    let mut tasks = std::collections::HashMap::new();
    for line in std::fs::read_to_string(&args.tasks)?.lines() {
        let v: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let (Some(i), Some(r), Some(c)) = (
            v.get("instance_id").and_then(|x| x.as_str()),
            v.get("repo").and_then(|x| x.as_str()),
            v.get("base_commit").and_then(|x| x.as_str()),
        ) {
            tasks.insert(i.to_owned(), (r.to_owned(), c.to_owned()));
        }
    }
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for p in &args.paths {
        if p.is_dir() {
            let label = p
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let mut entries: Vec<PathBuf> = std::fs::read_dir(p)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|f| f.is_file())
                .collect();
            entries.sort();
            files.extend(entries.into_iter().map(|f| (label.clone(), f)));
        } else {
            let label = p
                .parent()
                .and_then(|d| d.file_name())
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            files.push((label, p.clone()));
        }
    }
    let mut runs = Vec::new();
    for (label, f) in files {
        let text = std::fs::read_to_string(&f)?;
        if args.format == "openhands" {
            // JSON lines, one trajectory each.
            runs.extend(
                text.lines()
                    .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                    .filter_map(|v| shell_eval::openhands(&v)),
            );
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            footprint::sanitize::eprintln(format_args!("fp: {}: not JSON", f.display()));
            continue;
        };
        if let Some(r) = shell_eval::mini_swe_agent(&label, &v) {
            runs.push(r);
        }
    }
    let tallies = shell_eval::evaluate(&runs, &tasks, &args.repos, &args.checkout_alias)?;
    if args.json {
        writeln!(out, "{}", serde_json::to_string_pretty(&tallies)?)?;
    } else {
        write!(out, "{}", shell_eval::text(&tallies))?;
    }
    Ok(())
}

fn tokens(args: TokensArgs, out: &mut impl Write) -> Result<()> {
    use footprint::mine::tokens;
    let read_lines = |path: &PathBuf| -> Result<Vec<String>> {
        Ok(std::fs::read_to_string(path)?
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_owned)
            .collect())
    };
    let runs: Vec<tokens::Run> = read_lines(&args.runs)?
        .iter()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let tasks: Vec<tokens::Task> = read_lines(&args.tasks)?
        .iter()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let report = tokens::analyse(&runs, &tasks, &args.repos, |done, of| {
        eprint!("\rfp: measuring {done}/{of} snapshots");
    })?;
    eprintln!();
    if args.json {
        writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
    } else {
        write!(out, "{}", tokens::text(&report))?;
    }
    Ok(())
}

fn waste(args: WasteArgs, out: &mut impl Write) -> Result<()> {
    use footprint::mine::waste;
    let mut bugs = std::collections::BTreeSet::new();
    if let Some(path) = &args.bugs {
        let text = std::fs::read_to_string(path)?;
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Array(items)) => {
                bugs.extend(
                    items
                        .iter()
                        .filter_map(|i| i.get("id")?.as_str().map(str::to_owned)),
                );
            }
            _ => bugs.extend(
                text.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_owned),
            ),
        }
    }
    let refs = waste::Refs {
        ci_notes: args.ci_notes,
        reviews: args.reviews,
        review_notes: args.review_notes,
        audit: args.audit,
        ..waste::Refs::default()
    };
    let mut changes = waste::changes(&args.repo, &refs, &bugs)?;
    if args.costs {
        let conn = args.db.open_read()?;
        waste::attach_costs(&mut changes, &waste::branch_costs(&conn)?);
    }
    // History too: the file metrics every change is scored on include history's. It is found by
    // the path's text, which misses a bare repository (git knows it) and a link into a
    // subdirectory (measure where it leads).
    // A git directory called `.git` has a work tree around it, whatever `core.bare` says: the
    // name and the files are that tree's, found by the path as for any other.
    let bare = footprint::history::bare_repo(&args.repo).filter(|dir| !dir.ends_with(".git"));
    let top = footprint::history::whole_repo(&args.repo);
    let by_text = footprint::history::repo_of(&args.repo).and_then(|r| r.canonicalize().ok());
    let dir = if top != args.repo && top.canonicalize().ok() != by_text {
        args.repo.canonicalize()?
    } else {
        args.repo.clone()
    };
    let project = footprint::project::Project::load_in(
        std::slice::from_ref(&dir),
        bare.as_deref(),
        &footprint::project::Options {
            agents_db: None,
            ..footprint::project::Options::default()
        },
    )?;
    let report = waste::analyse(&project, &changes, args.min_changes);
    if args.json {
        writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
    } else {
        write!(out, "{}", waste::text(&report, args.min_changes))?;
    }
    Ok(())
}

fn outcomes(args: OutcomesArgs, out: &mut impl Write) -> Result<()> {
    use footprint::mine::{outcomes, waste};
    let repo = footprint::history::whole_repo(&args.repo);
    let issues = match &args.issues {
        Some(path) => outcomes::issues(&serde_json::from_str(&std::fs::read_to_string(path)?)?),
        None => Default::default(),
    };
    let bugs: std::collections::BTreeSet<String> = issues
        .iter()
        .filter(|(_, i)| i.issue_type == "bug")
        .map(|(id, _)| id.clone())
        .collect();
    let mut changes = waste::changes(&repo, &waste::Refs::default(), &bugs)?;
    changes.retain(|c| {
        args.since.as_deref().is_none_or(|s| c.at.as_str() >= s)
            && args.until.as_deref().is_none_or(|u| c.at.as_str() < u)
    });
    let mut conn = args.db.open()?;
    let activity = footprint::branches::branch_activity(&conn)?;
    let config = footprint::config::Config::load(&repo, args.config.as_deref())?;
    let base = if args.no_metrics {
        Default::default()
    } else {
        outcomes::base_metrics(&repo, &changes)
    };
    let rows = outcomes::outcomes(&repo, &changes, &activity, &issues, &config.beads, &base);
    for row in &rows {
        writeln!(out, "{}", serde_json::to_string(row)?)?;
    }
    if args.into_db {
        let repo = std::fs::canonicalize(&repo)?;
        let (since, until) = (args.since.as_deref(), args.until.as_deref());
        outcomes::into_db(&mut conn, &repo.to_string_lossy(), &rows, since, until)?;
    }
    footprint::sanitize::eprintln(format_args!(
        "fp: only branches that merged have rows; branches that never merged are left out until \
         the forge records them (mf-em5)"
    ));
    Ok(())
}
