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
}

#[derive(Args)]
struct SummaryArgs {
    /// Files or directories to measure. Defaults to the current directory.
    paths: Vec<PathBuf>,
    /// Print every file's and function's metrics, and the graph, as JSON.
    #[arg(long)]
    json: bool,
    /// Leave out paths matching this glob (gitignore syntax, relative to each path given);
    /// repeatable: `--exclude third_party/ --exclude '**/*_generated.rs'`.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// How many entries each list in the summary shows.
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
    let mut out = std::io::stdout().lock();
    match cli.command {
        None => {
            let args = cli.summary;
            let (files, skipped) = measure_all(&roots(args.paths), &args.exclude)?;
            let graph = graph::build(&files, args.hops);
            if args.json {
                let report = Report {
                    schema_version: SCHEMA_VERSION,
                    files: &files,
                    graph: &graph,
                    skipped: &skipped,
                };
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else {
                write!(out, "{}", summary(&files, &graph, &skipped, args.top))?;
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
            let shown = show::shown(&files, &graph, id);
            if args.json {
                serde_json::to_writer(&mut out, &shown)?;
                writeln!(out)?;
            } else {
                write!(out, "{}", show::text(&shown))?;
            }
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
