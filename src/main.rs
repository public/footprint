use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

mod cmd;

/// An evidence based linter and static analysis tool to help agents write better code.
///
/// With no command, gives an overview of the given paths: the files that need attention, with
/// evidence from the code, its tests, git history and what agents did, and what to do.
#[derive(Parser)]
#[command(
    name = "fp",
    version,
    args_conflicts_with_subcommands = true,
    after_long_help = "Words in the output: https://github.com/public/footprint/blob/main/docs/reference/findings.md\nWords in the overview: https://github.com/public/footprint/blob/main/docs/reference/metrics.md#words-on-the-overviews-first-screen"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    overview: cmd::overview::OverviewArgs,
}

#[derive(Subcommand)]
enum Command {
    /// Before changing files: whether to consider refactoring them first, what else the change
    /// will likely need, and where to test it. Short; --where and --why drill down.
    #[command(
        after_long_help = "Words in the output: https://github.com/public/footprint/blob/main/docs/reference/findings.md"
    )]
    Plan(cmd::plan::PlanArgs),
    /// Before committing: whether the change wants refactoring first, from what it added
    /// (discarded errors, functions grown complex, paired operations) and what it spans.
    /// Advice only: always exits 0.
    #[command(
        after_long_help = "Words in the output: https://github.com/public/footprint/blob/main/docs/reference/findings.md"
    )]
    Review(cmd::review::ReviewArgs),
    /// Add fp's advice to this repository's git hooks: a hint to run fp plan when a branch for
    /// an issue starts, and fp review's advice before each commit. Never changes git's result.
    InstallHooks(cmd::githook::InstallHooksArgs),
    /// Measure each finding's strength in this repository from its history (later fixes), to
    /// tune the research priors; writes footprint.calibration.json at its root, to commit.
    Calibrate(cmd::calibrate::CalibrateArgs),
    /// Walk the history a week at a time (--period month for months) and check that fp
    /// review's verdicts predict outcomes: do the changes it says to consider refactoring
    /// first get fixed later more often than the ones it says are fine? Slow on big
    /// histories: each change is checked out and measured once, and a thousand of them takes
    /// a while.
    Validate(cmd::validate::ValidateArgs),
    /// One file's footprint: what the overview says about it, its size and complexity, the
    /// files it depends on and that depend on it, everything within reach, and its functions.
    Show(cmd::show::ShowArgs),
    /// How likely two branches are to interfere, for a merge queue: shared files, directory
    /// distance and tests, co-change history, import edges between the files they change, and
    /// symbols one removes that the other uses, each with its reasons and combined into a 0-1
    /// score. `--queue` scores every pair of several branches.
    Couple(cmd::couple::CoupleArgs),
    /// Fail (exit 1) when files or functions go past limits, or the overview has findings of
    /// given kinds; print where.
    Check(cmd::check::CheckArgs),
    /// Turn agent sessions and git history into records.
    ///
    /// https://github.com/public/footprint/blob/main/docs/reference/events.md
    #[command(subcommand)]
    Mine(cmd::mine::MineCommand),
    /// Reports from fp's ledger of outcomes (`fp mine outcomes`): `fp report models` compares
    /// models per area, with counts and intervals.
    #[command(subcommand)]
    Report(cmd::report::ReportCommand),
    /// Record a Claude Code hook call (its JSON on standard input) as activity records. Prints
    /// nothing and always exits 0, so it never gets in the agent's way.
    Hook(cmd::hook::HookArgs),
    /// The store of agent activity records (a SQLite database).
    ///
    /// https://github.com/public/footprint/blob/main/docs/reference/events.md
    #[command(subcommand)]
    Db(cmd::db::DbCommand),
    /// The per-repository summary of what agents did, for boxes with no database.
    #[command(subcommand)]
    Activity(cmd::activity::ActivityCommand),
    /// Decompress a zstd file to standard output (for scripts/datasets/get where there is no
    /// zstd).
    #[command(hide = true)]
    UnpackZst(cmd::unpack_zst::UnpackZstArgs),
    /// Print footprint's licence and the third-party notices (the code it follows, the Rust
    /// standard library and the crates it is built from).
    License,
    /// Compress a file to zstd (for scripts/datasets/pin where there is no zstd).
    #[command(hide = true)]
    PackZst(cmd::pack_zst::PackZstArgs),
    /// The patterns of the small-repeated-rule detector found in a project, for the idiom
    /// tables (scripts/repeats/idioms).
    #[command(hide = true)]
    RepeatPatterns(cmd::repeat_patterns::RepeatPatternsArgs),
}

fn main() -> ExitCode {
    let code = match run() {
        Ok(code) => code,
        // The reader went away (`fp show x | head`): not a failure.
        Err(e) if broken_pipe(&e) => ExitCode::SUCCESS,
        Err(e) => {
            footprint::sanitize::eprintln(format_args!("fp: {e:#}"));
            ExitCode::from(2)
        }
    };
    // The output is out; only now the cache tidies its files.
    let _ = std::io::Write::flush(&mut std::io::stdout());
    footprint::filecache::finish_all();
    code
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let mut out = footprint::sanitize::Escaped::new(std::io::stdout().lock());
    cmd::dispatch(cli, &mut out)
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
