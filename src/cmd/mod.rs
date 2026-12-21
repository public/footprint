//! fp's commands, one module each; main.rs parses and dispatches.

pub mod calibrate;
pub mod check;
pub mod couple;
pub mod db;
pub mod githook;
pub mod hook;
pub mod mine;
pub mod overview;
pub mod plan;
pub mod report;
pub mod review;
pub mod show;
pub mod validate;

use clap::Args;
use footprint::project::Options;

/// How to load a project: shared by the commands that measure one.
#[derive(Args)]
pub struct Load {
    /// Leave out paths matching this glob (gitignore syntax, relative to each path given);
    /// repeatable: `--exclude third_party/ --exclude '**/*_generated.rs'`.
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
    /// and what `.gitattributes` marks linguist-vendored or linguist-generated.
    #[arg(long)]
    include_vendored: bool,
    /// Read only the last N days of git history (default: all of it).
    #[arg(long, value_name = "N")]
    history_days: Option<u32>,
    /// The configuration file (default: `footprint.toml` at the repository's root, if any).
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
            agents_db: if sources && !self.no_agents {
                footprint::db::default_path()
            } else {
                None
            },
            cache: None,
        }
    }
}
