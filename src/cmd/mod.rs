//! fp's commands, one module each; main.rs parses and dispatches.

mod progress;

pub mod activity;
pub mod calibrate;
pub mod check;
pub mod couple;
pub mod db;
pub mod githook;
pub mod hook;
pub mod license;
pub mod mine;
pub mod overview;
pub mod pack_zst;
pub mod plan;
pub mod repeat_patterns;
pub mod report;
pub mod review;
pub mod show;
pub mod unpack_zst;
pub mod validate;

use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::Args;
use footprint::project::Options;

use crate::{Cli, Command};

/// Fails when a path or repository of the command line isn't there, or may not be read:
/// measuring it as an empty one would pass any limit. Each command calls this on what it is
/// given, before it measures anything. A path is there if the kernel finds it, following links.
pub fn require_existing(paths: impl IntoIterator<Item = impl AsRef<Path>>) -> Result<()> {
    for path in paths {
        let path = path.as_ref();
        match read_error(path) {
            None => {}
            Some(e) if is_missing(&e) => bail!("no file or directory {}", path.display()),
            Some(e) => bail!("{}: {e}", path.display()),
        }
    }
    Ok(())
}

/// Fails when `path` is there and may not be read; that it isn't there is left to the caller.
pub fn require_readable(path: &Path) -> Result<()> {
    match read_error(path) {
        Some(e) if !is_missing(&e) => bail!("{}: {e}", path.display()),
        _ => Ok(()),
    }
}

fn is_missing(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Why `path` can't be read, if it can't: it may not be looked at, a directory can't be listed,
/// or a file can't be opened. Other kinds of file aren't opened: a pipe would wait for a writer.
fn read_error(path: &Path) -> Option<std::io::Error> {
    let read = std::fs::metadata(path).and_then(|m| {
        if m.is_dir() {
            std::fs::read_dir(path).map(drop)
        } else if m.is_file() {
            std::fs::File::open(path).map(drop)
        } else {
            Ok(())
        }
    });
    read.err()
}

/// How to load a project: shared by the commands that measure one.
#[derive(Args)]
pub struct Load {
    /// Leave out paths matching this glob (gitignore syntax, relative to each path measured:
    /// `plan`, `review` and `couple` measure the repository's root); repeatable:
    /// `--exclude third_party/ --exclude '**/*_generated.rs'`. What footprint.toml's
    /// `[paths] exclude` names counts from the repository's root instead.
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// How many dependency edges reach follows from each file.
    #[arg(long, default_value_t = 2)]
    hops: usize,
    /// Leave out git history, even in a git repository.
    #[arg(long)]
    no_history: bool,
    /// Leave out what agents did, even when the database has records for this repository.
    #[arg(long)]
    no_agents: bool,
    /// Measure vendored and generated code too: `vendor/`, `third_party/`, `third-party/`,
    /// Python's `_vendor/`, and what `.gitattributes` marks linguist-vendored or
    /// linguist-generated; and files whose header says they are generated.
    #[arg(long)]
    include_vendored: bool,
    /// Read only the last N days of git history (default: all of it).
    #[arg(long, value_name = "N")]
    history_days: Option<u32>,
    /// The configuration file (default: `footprint.toml` at the repository's root, if any). Its `[copies]` table
    /// switches on the advice on copies (off by default; https://github.com/public/footprint/blob/main/docs/reference/configuration.md).
    #[arg(long, value_name = "FILE")]
    config: Option<std::path::PathBuf>,
    /// A JUnit report with test durations (nextest's junit.xml): over_selection then says
    /// how much CI time a change spends on tests it can't affect.
    #[arg(long, value_name = "FILE")]
    test_timings: Option<std::path::PathBuf>,
}

impl Load {
    /// The options to load with; `sources` false leaves history and agents out whatever the
    /// flags say (for commands that don't use them).
    fn options(&self, sources: bool) -> Options {
        Options {
            exclude: self.exclude.clone(),
            hops: self.hops,
            vendored: self.include_vendored,
            history_days: self.history_days,
            config: self.config.clone(),
            test_timings: self.test_timings.clone(),
            history: sources && !self.no_history,
            allow_unborn: false,
            agents_db: if sources && !self.no_agents {
                footprint::db::default_path()
            } else {
                None
            },
            cache: None,
            splits: true,
            clones: true,
            clone_tokens: false,
            quiet_unreadable: false,
        }
    }
}

/// Run the parsed CLI, dispatching each subcommand to its module.
pub fn dispatch(cli: Cli, out: &mut impl Write) -> Result<ExitCode> {
    let done = |r: Result<()>| r.map(|()| ExitCode::SUCCESS);
    match cli.command {
        None => done(overview::run(cli.overview, out)),
        Some(Command::Plan(args)) => done(plan::run(args, out)),
        Some(Command::Couple(args)) => done(couple::run(args, out)),
        Some(Command::Review(args)) => {
            review::run(args, out);
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::InstallHooks(args)) => done(githook::run(args, out)),
        Some(Command::Calibrate(args)) => done(calibrate::run(args, out)),
        Some(Command::Validate(args)) => done(validate::run(args, out)),
        Some(Command::Show(args)) => done(show::run(args, out)),
        Some(Command::Check(args)) => check::run(args, out),
        Some(Command::Mine(command)) => done(mine::run(command, out)),
        Some(Command::Report(command)) => done(report::run(command, out)),
        Some(Command::Hook(args)) => {
            hook::run(&args);
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Db(command)) => done(db::run(command, out)),
        Some(Command::Activity(command)) => done(activity::run(command, out)),
        Some(Command::RepeatPatterns(args)) => done(repeat_patterns::run(args, out)),
        Some(Command::PackZst(args)) => done(pack_zst::run(args)),
        Some(Command::UnpackZst(args)) => done(unpack_zst::run(args)),
        Some(Command::License) => done(license::run()),
    }
}
