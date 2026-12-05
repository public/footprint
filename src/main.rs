use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::{Args, Parser, Subcommand};
use footprint::check::{self, Limits};
use footprint::graph;
use footprint::report::{Report, SCHEMA_VERSION, summary};
use footprint::show;
use footprint::walk::measure_all;

/// Measure how much context code asks of an agent that has to change it.
///
/// With no command, summarises the given paths: totals per language, the largest files, the
/// functions most dependent on other files, the most complex functions, coupling, reach and
/// cycles.
#[derive(Parser)]
#[command(name = "fp", version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    summary: SummaryArgs,
}

#[derive(Subcommand)]
enum Command {
    /// One file's footprint: its size and complexity, the files it depends on and that depend
    /// on it, everything within reach, and its functions.
    Show(ShowArgs),
    /// Fail (exit 1) when files or functions go past limits; print where.
    Check(CheckArgs),
    /// Turn agent sessions into activity records (see docs/events.md).
    #[command(subcommand)]
    Mine(MineCommand),
    /// Record a Claude Code hook call (its JSON on standard input) as activity records. Prints
    /// nothing and always exits 0, so it never gets in the agent's way.
    Hook(HookArgs),
    /// The store of agent activity records (a SQLite database; see docs/events.md).
    #[command(subcommand)]
    Db(DbCommand),
}

#[derive(Subcommand)]
enum DbCommand {
    /// Load records from a JSON-lines file.
    Import(DbImportArgs),
    /// Write records out as JSON lines.
    Export(DbExportArgs),
    /// How many records of each kind each source has.
    Stats(DbPathArg),
}

#[derive(Args)]
struct DbPathArg {
    /// The database. Defaults to $XDG_DATA_HOME/footprint/footprint.db, else
    /// ~/.local/share/footprint/footprint.db.
    #[arg(long)]
    db: Option<PathBuf>,
}

#[derive(Args)]
struct DbImportArgs {
    /// A JSON-lines file of records (fp mine sessions output, a hook's spill, an export).
    file: PathBuf,
    /// What to call where they came from.
    #[arg(long, default_value = "import")]
    source: String,
    /// Replace what this source already has for the file's sessions, rather than adding.
    #[arg(long)]
    replace: bool,
    #[command(flatten)]
    db: DbPathArg,
}

#[derive(Args)]
struct DbExportArgs {
    /// Only this session's records.
    #[arg(long)]
    session: Option<String>,
    /// Only this source's records.
    #[arg(long)]
    source: Option<String>,
    #[command(flatten)]
    db: DbPathArg,
}

#[derive(Args)]
struct HookArgs {
    /// footprint's data directory, holding the database. Defaults to $XDG_DATA_HOME/footprint,
    /// else ~/.local/share/footprint.
    #[arg(long)]
    dir: Option<PathBuf>,
}

#[derive(Subcommand)]
enum MineCommand {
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
struct ReportArgs {
    /// Files written by `fp mine join`; each is one repository, named by its file name.
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct JoinArgs {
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
struct GitArgs {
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
struct SessionsArgs {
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
    #[command(flatten)]
    db: DbPathArg,
}

#[derive(Args)]
struct SummaryArgs {
    /// Files or directories to measure. Defaults to the current directory.
    paths: Vec<PathBuf>,
    /// Print the overview, and every file's and function's metrics, as JSON.
    #[arg(long)]
    json: bool,
    /// Print the older lists (largest files, most complex functions, …) instead of the
    /// overview.
    #[arg(long)]
    lists: bool,
    /// Leave out git history, even in a git repository.
    #[arg(long)]
    no_history: bool,
    /// Leave out what agents did, even when the database has records for this repository.
    #[arg(long)]
    no_agents: bool,
    /// Leave out paths matching this glob (gitignore syntax, relative to each path given);
    /// repeatable: `--exclude third_party/ --exclude '**/*_generated.rs'`.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// How many files the overview lists (each list, with --lists).
    #[arg(long, default_value_t = 10)]
    top: usize,
    /// How many dependency edges reach follows from each file.
    #[arg(long, default_value_t = 2)]
    hops: usize,
}

#[derive(Args)]
struct ShowArgs {
    /// The file to show.
    file: PathBuf,
    /// The directory to measure around it. Defaults to the nearest one holding `.git`, so the
    /// files that use it are found.
    #[arg(long)]
    root: Option<PathBuf>,
    /// Leave out paths matching this glob (gitignore syntax, relative to each path given);
    /// repeatable: `--exclude third_party/ --exclude '**/*_generated.rs'`.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    /// How many dependency edges reach follows.
    #[arg(long, default_value_t = 2)]
    hops: usize,
    /// Add each file's git history: changes, co-changing files, and how often its dependents
    /// change with it.
    #[arg(long)]
    history: bool,
}

#[derive(Args)]
struct CheckArgs {
    /// Files or directories to check. Defaults to the current directory.
    paths: Vec<PathBuf>,
    /// Leave out paths matching this glob (gitignore syntax, relative to each path given);
    /// repeatable: `--exclude third_party/ --exclude '**/*_generated.rs'`.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// Most lexical tokens in one file.
    #[arg(long)]
    max_file_tokens: Option<u64>,
    /// Most lexical tokens in one function.
    #[arg(long)]
    max_function_tokens: Option<u64>,
    /// Highest cognitive complexity of one function.
    #[arg(long)]
    max_cognitive: Option<u64>,
    /// Most lexical tokens within --hops of one file.
    #[arg(long)]
    max_reach_tokens: Option<u64>,
    /// Most files in one dependency cycle (1 forbids cycles).
    #[arg(long)]
    max_cycle_size: Option<usize>,
    /// Most distinct imported names one function uses.
    #[arg(long)]
    max_imported_names: Option<usize>,
    /// Apply the limits to test files and test functions too; by default they apply to code.
    #[arg(long)]
    include_tests: bool,
    /// How many dependency edges reach follows.
    #[arg(long, default_value_t = 2)]
    hops: usize,
    /// Print the violations as JSON.
    #[arg(long)]
    json: bool,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        // The reader went away (`fp show x | head`): not a failure.
        Err(e) if broken_pipe(&e) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fp: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    if let Some(Command::Hook(args)) = &cli.command {
        // Whatever happens, the agent goes on.
        let mut input = String::new();
        let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
        if let Some(dir) = args.dir.clone().or_else(footprint::mine::hook::default_dir) {
            let _ = footprint::mine::hook::handle(&input, &dir);
        }
        return Ok(ExitCode::SUCCESS);
    }
    let mut out = std::io::stdout().lock();
    match cli.command {
        None => {
            let args = cli.summary;
            let roots = roots(args.paths);
            let (files, skipped) = measure_all(&roots, &args.exclude)?;
            let graph = graph::build(&files, args.hops);
            let repo = roots.first().and_then(|r| footprint::history::repo_of(r));
            let (history, commits) = match &repo {
                Some(repo) if !args.no_history => {
                    let (h, n) = history_in(repo, &files, &graph)?;
                    (Some(h), Some(n))
                }
                _ => (None, None),
            };
            let agents = match &repo {
                Some(repo) if !args.no_agents => agent_activity(repo),
                _ => None,
            };
            let name = repo
                .as_deref()
                .or(roots.first().map(PathBuf::as_path))
                .and_then(|p| std::path::absolute(p).ok())
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| ".".into());
            let base = repo.clone().unwrap_or_else(|| {
                std::path::absolute(roots.first().cloned().unwrap_or_default()).unwrap_or_default()
            });
            let overview = footprint::overview::build(
                &name,
                &files,
                &graph,
                history.as_deref(),
                commits,
                agents.as_ref(),
                &footprint::overview::relative_to(&base),
            );
            if args.json {
                let report = Report {
                    schema_version: SCHEMA_VERSION,
                    overview: &overview,
                    files: &files,
                    graph: &graph,
                    history: history.as_deref(),
                    skipped: &skipped,
                };
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else if args.lists {
                write!(out, "{}", summary(&files, &graph, &skipped, args.top))?;
            } else {
                write!(out, "{}", footprint::overview::text(&overview, args.top))?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Show(args)) => {
            if !args.file.is_file() {
                bail!("no file {}", args.file.display());
            }
            let root = args.root.unwrap_or_else(|| show::root_for(&args.file));
            let (files, _) = measure_all(&[root], &args.exclude)?;
            let Some(id) = show::find(&files, &args.file) else {
                bail!(
                    "{} isn't a file fp reads (Python, TypeScript, Rust or Go, not ignored)",
                    args.file.display()
                );
            };
            let graph = graph::build(&files, args.hops);
            let mut shown = show::shown(&files, &graph, id);
            if args.history {
                let history = history_of(std::slice::from_ref(&args.file), &files, &graph)?;
                shown.history = history.into_iter().nth(id);
            }
            if args.json {
                serde_json::to_writer(&mut out, &shown)?;
                writeln!(out)?;
            } else {
                write!(out, "{}", show::text(&shown))?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Mine(MineCommand::Git(args))) => {
            let options = footprint::mine::git::Options {
                max_files: args.max_files,
                exclude: args.exclude,
                log_args: args.log_args,
            };
            for commit in footprint::mine::git::mine(&args.repo, &options)? {
                serde_json::to_writer(&mut out, &commit)?;
                writeln!(out)?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Mine(MineCommand::Join(args))) => {
            let git_options = footprint::mine::git::Options {
                max_files: args.max_files,
                exclude: args.exclude.clone(),
                log_args: Vec::new(),
            };
            let commits = footprint::mine::git::mine(&args.repo, &git_options)?;
            let options = footprint::mine::join::Options {
                sample: args.sample,
                exclude: args.exclude,
                hops: args.hops,
            };
            let rows = footprint::mine::join::join(&args.repo, &commits, &options, |done, of| {
                eprint!("\rfp: measured {done}/{of} changes");
            })?;
            eprintln!();
            for row in rows {
                serde_json::to_writer(&mut out, &row)?;
                writeln!(out)?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Mine(MineCommand::Report(args))) => {
            let mut reports = Vec::new();
            for file in &args.files {
                let text = std::fs::read_to_string(file)?;
                let rows: Vec<footprint::mine::join::Row> = text
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(serde_json::from_str)
                    .collect::<Result<_, _>>()?;
                let name = file
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("repo")
                    .to_owned();
                reports.push(footprint::mine::report::analyse(&name, &rows));
            }
            if args.json {
                serde_json::to_writer(&mut out, &reports)?;
                writeln!(out)?;
            } else {
                write!(out, "{}", footprint::mine::report::text(&reports))?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Hook(_)) => Ok(ExitCode::SUCCESS),
        Some(Command::Db(DbCommand::Import(args))) => {
            let text = std::fs::read_to_string(&args.file)?;
            let events = footprint::events::parse(&text)?;
            let mut conn = open_db(&args.db)?;
            if args.replace {
                footprint::db::replace_sessions(&mut conn, &args.source, &events)?;
            } else {
                footprint::db::append(&mut conn, &args.source, &events)?;
            }
            eprintln!("fp: imported {} record(s) as {}", events.len(), args.source);
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Db(DbCommand::Export(args))) => {
            let conn = open_db(&args.db)?;
            let events =
                footprint::db::export(&conn, args.session.as_deref(), args.source.as_deref())?;
            footprint::events::write(&events, &mut out)?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Db(DbCommand::Stats(args))) => {
            let conn = open_db(&args)?;
            writeln!(
                out,
                "{:<12} {:<10} {:>9} {:>9}",
                "source", "kind", "records", "sessions"
            )?;
            for (source, kind, n, sessions) in footprint::db::stats(&conn)? {
                writeln!(out, "{source:<12} {kind:<10} {n:>9} {sessions:>9}")?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Mine(MineCommand::Sessions(args))) => {
            mine_sessions(args, &mut out)?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Check(args)) => {
            let limits = Limits {
                file_tokens: args.max_file_tokens,
                function_tokens: args.max_function_tokens,
                cognitive: args.max_cognitive,
                reach_tokens: args.max_reach_tokens,
                cycle_size: args.max_cycle_size,
                imported_names: args.max_imported_names,
                include_tests: args.include_tests,
            };
            if !limits.any() {
                bail!("no limits given: pass at least one --max-… (see fp check --help)");
            }
            let (files, _) = measure_all(&roots(args.paths), &args.exclude)?;
            let graph = graph::build(&files, args.hops);
            let violations = check::check(&files, &graph, &limits);
            if args.json {
                serde_json::to_writer(&mut out, &violations)?;
                writeln!(out)?;
            } else {
                write!(out, "{}", check::text(&violations))?;
            }
            Ok(if violations.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        }
    }
}

/// Git history for `files` from `repo`, and how many commits it read.
fn history_in(
    repo: &std::path::Path,
    files: &[footprint::measure::FileMetrics],
    graph: &footprint::graph::Graph,
) -> Result<(Vec<footprint::history::FileHistory>, usize)> {
    let options = footprint::mine::git::Options {
        max_files: 50,
        exclude: Vec::new(),
        log_args: Vec::new(),
    };
    let commits = footprint::mine::git::mine(repo, &options)?;
    let n = commits.len();
    Ok((footprint::history::analyse(files, graph, repo, &commits), n))
}

/// What agents did in `repo`, if the database exists and has anything for it.
fn agent_activity(repo: &std::path::Path) -> Option<footprint::db::RepoActivity> {
    let path = footprint::db::default_path()?;
    if !path.is_file() {
        return None;
    }
    let conn = footprint::db::open(&path, std::time::Duration::from_secs(2)).ok()?;
    let repo = footprint::resolve::normalise(&std::path::absolute(repo).ok()?);
    footprint::db::repo_activity(&conn, &repo.to_string_lossy()).ok()
}

/// Git history for `files`, from the repository the first of `paths` is in.
fn history_of(
    paths: &[PathBuf],
    files: &[footprint::measure::FileMetrics],
    graph: &footprint::graph::Graph,
) -> Result<Vec<footprint::history::FileHistory>> {
    let Some(repo) = paths.first().and_then(|p| footprint::history::repo_of(p)) else {
        bail!("--history needs a git repository");
    };
    let options = footprint::mine::git::Options {
        max_files: 50,
        exclude: Vec::new(),
        log_args: Vec::new(),
    };
    let commits = footprint::mine::git::mine(&repo, &options)?;
    Ok(footprint::history::analyse(files, graph, &repo, &commits))
}

fn mine_sessions(args: SessionsArgs, out: &mut impl Write) -> Result<()> {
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
        Some(open_db(&args.db)?)
    } else {
        None
    };
    let mut skipped = 0;
    let mut stored = 0;
    for transcript in transcripts {
        match footprint::mine::claude::mine(&transcript)? {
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

fn open_db(arg: &DbPathArg) -> Result<rusqlite::Connection> {
    let Some(path) = arg.db.clone().or_else(footprint::db::default_path) else {
        bail!("no database path: pass --db");
    };
    footprint::db::open(&path, std::time::Duration::from_secs(10))
}

fn broken_pipe(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
            || cause
                .downcast_ref::<serde_json::Error>()
                .and_then(serde_json::Error::io_error_kind)
                == Some(std::io::ErrorKind::BrokenPipe)
    })
}

fn roots(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    if paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        paths
    }
}
