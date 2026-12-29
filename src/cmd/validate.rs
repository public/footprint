//! `fp validate`: walk the first-parent history a week (or a month) at a time and check that
//! `fp review`'s verdicts predict later fixes, with the calibration as of each period's start.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use footprint::validate::{self, Options, Period};

#[derive(Args)]
pub struct ValidateArgs {
    /// The repository (default: the one the current directory is in).
    #[arg(long)]
    root: Option<PathBuf>,
    /// How wide each step of the walk is: "week" (Monday 00:00 UTC to the next Monday,
    /// labelled by its Monday, YYYY-MM-DD) or "month" (labelled YYYY-MM).
    #[arg(long, default_value = "week")]
    period: String,
    /// The first period to validate, as YYYY-MM-DD or YYYY-MM (that month's first day);
    /// default: the period the oldest change measured falls in.
    #[arg(long)]
    from: Option<String>,
    /// The last period to validate, as YYYY-MM-DD or YYYY-MM (that month's first day);
    /// default: the period HEAD falls in.
    #[arg(long)]
    to: Option<String>,
    /// First day of the span to measure (YYYY-MM-DD); default: far enough back that the
    /// earliest validated period has its window and 30 calibration changes behind it, or all
    /// of history when --from is not given.
    #[arg(long)]
    since: Option<String>,
    /// At most this many changes measured per calendar week, chosen evenly by commit order.
    #[arg(long, default_value_t = footprint::calibrate::DEFAULT_PER_WEEK)]
    per_week: usize,
    /// Measure only the newest N changes instead of sampling the span per week.
    #[arg(long)]
    max_changes: Option<usize>,
    /// Leave a prior source out of the research and combined verdicts, so the project can be
    /// validated out of sample when it supplied priors: any source in priors.toml whose name
    /// contains this text, ignoring case (for example, "note 19"). Source names in priors.toml
    /// identify the studies; repeat for more than one source. An unknown name is an error.
    #[arg(long = "exclude-source", value_name = "SOURCE")]
    exclude_source: Vec<String>,
    /// Write the whole report to this file as JSON: every validated change, its period, its
    /// verdict under each mode, its findings and whether it was fixed later, and every
    /// period's statistics under each mode.
    #[arg(long, value_name = "FILE")]
    json: Option<PathBuf>,
}

pub fn run(args: ValidateArgs, out: &mut impl Write) -> Result<()> {
    super::require_existing(&args.root)?;
    let start = args.root.unwrap_or_else(|| PathBuf::from("."));
    let top = std::process::Command::new("git")
        .arg("-C")
        .arg(&start)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    anyhow::ensure!(top.status.success(), "not in a git repository");
    let repo = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    let period = Period::parse(&args.period).map_err(anyhow::Error::msg)?;
    let options = Options {
        period,
        from: args.from.clone(),
        to: args.to.clone(),
        max_changes: args.max_changes,
        since: args.since.clone(),
        per_week: args.per_week,
        exclude_sources: args.exclude_source.clone(),
    };
    let mut last = 0;
    let mut drawn = false;
    let result = validate::validate(&repo, &options, |what, done, of| {
        drawn = true;
        let text = if of > 0 {
            format!("fp: {what} {done}/{of}")
        } else {
            format!("fp: {what}")
        };
        eprint!("{}", super::progress::line(&mut last, &text));
    });
    if drawn {
        eprintln!();
    }
    let report = result?;
    write!(out, "{}", validate::text(&report))?;
    if let Some(file) = &args.json {
        let json = serde_json::to_string_pretty(&report)?;
        std::fs::write(file, json)?;
        writeln!(out, "\nwrote {}", file.display())?;
    }
    Ok(())
}
