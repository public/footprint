//! `fp validate`: walk the first-parent history month by month and check that `fp review`'s
//! verdicts predict later fixes, with the calibration as of each month's start.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use footprint::validate::{self, Options};

#[derive(Args)]
pub struct ValidateArgs {
    /// The repository (default: the one the current directory is in).
    #[arg(long)]
    root: Option<PathBuf>,
    /// The first month to validate, as YYYY-MM (default: the oldest month of the changes
    /// measured).
    #[arg(long)]
    from: Option<String>,
    /// The last month to validate, as YYYY-MM (default: HEAD's month).
    #[arg(long)]
    to: Option<String>,
    /// How many changes on the default branch to walk, newest first, and the most a month's
    /// calibration may rest on.
    #[arg(long, default_value_t = 1000)]
    max_changes: usize,
    /// Write the whole report to this file as JSON: every validated change, its month, its
    /// verdict under each mode, its findings and whether it was fixed later.
    #[arg(long, value_name = "FILE")]
    json: Option<PathBuf>,
}

pub fn run(args: ValidateArgs, out: &mut impl Write) -> Result<()> {
    let start = args.root.unwrap_or_else(|| PathBuf::from("."));
    let top = std::process::Command::new("git")
        .arg("-C")
        .arg(&start)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    anyhow::ensure!(top.status.success(), "not in a git repository");
    let repo = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    let options = Options {
        from: args.from.clone(),
        to: args.to.clone(),
        max_changes: args.max_changes,
    };
    let report = validate::validate(&repo, &options, |what, done, of| {
        if of > 0 {
            eprint!("\rfp: {what} {done}/{of}   ");
        } else {
            eprint!("\rfp: {what}   ");
        }
    })?;
    eprintln!();
    write!(out, "{}", validate::text(&report))?;
    if let Some(file) = &args.json {
        let json = serde_json::to_string_pretty(&report)?;
        std::fs::write(file, json)?;
        writeln!(out, "\nwrote {}", file.display())?;
    }
    Ok(())
}
