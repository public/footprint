//! `fp calibrate`: measure each finding's strength in this repository from its own history, and
//! write it to footprint.calibration.json at the repository's root, to be committed.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use footprint::calibrate::{self, Options};
use footprint::priors;

#[derive(Args)]
pub struct CalibrateArgs {
    /// The repository (default: the one the current directory is in).
    #[arg(long)]
    root: Option<PathBuf>,
    /// The most recent changes on the default branch to measure.
    #[arg(long, default_value_t = 1000)]
    max_changes: usize,
    /// Print what it found without writing the file.
    #[arg(long)]
    dry_run: bool,
    /// Also write every change's measures, date and whether it was fixed later to this file,
    /// one JSON line each: for studying metrics the priors don't cover.
    #[arg(long)]
    dump: Option<PathBuf>,
}

pub fn run(args: CalibrateArgs, out: &mut impl Write) -> Result<()> {
    let start = args.root.unwrap_or_else(|| PathBuf::from("."));
    let top = std::process::Command::new("git")
        .arg("-C")
        .arg(&start)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    anyhow::ensure!(top.status.success(), "not in a git repository");
    let repo = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    let options = Options {
        max_changes: args.max_changes,
        dump: args.dump.clone(),
        ..Options::default()
    };
    let c = calibrate::calibrate(&repo, &options, |what, done, of| {
        if of > 0 {
            eprint!("\rfp: {what} {done}/{of}   ");
        } else {
            eprint!("\rfp: {what}   ");
        }
    })?;
    eprintln!();
    writeln!(
        out,
        "{} changes from {} to {}, {} fixed later",
        c.changes, c.from, c.to, c.later_fixed
    )?;
    writeln!(
        out,
        "{:<18} {:>14} {:>14} {:>14}  decides",
        "finding", "research", "here", "combined"
    )?;
    for l in &c.findings {
        let Some(k) = priors::combined(&l.kind, Some(&c)) else {
            continue;
        };
        writeln!(
            out,
            "{:<18} {:>+7.2} ±{:<5.2} {:>+7.2} ±{:<5.2} {:>+7.2} ±{:<5.2}  {}",
            l.kind,
            k.research.mean,
            k.research.sd,
            l.estimate,
            l.se,
            k.mean,
            k.sd,
            if k.confident() { "yes" } else { "no" }
        )?;
    }
    if !args.dry_run {
        let file = calibrate::write(&repo, &c)?;
        writeln!(
            out,
            "wrote {}: commit it, so everyone working here shares it",
            file.display()
        )?;
    }
    Ok(())
}
