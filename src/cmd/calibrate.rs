//! `fp calibrate`: measure each finding's strength in this repository from its own history, and
//! write it to footprint.calibration.json at the repository's root, to be committed.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use footprint::calibrate::{
    self, AUTO_FALLBACK_DAYS, DEFAULT_PER_WEEK, MIN_FIX_PAIRS, MIN_LOCAL_CHANGES, Options, Window,
    WindowChoice,
};
use footprint::priors;

#[derive(Args)]
pub struct CalibrateArgs {
    /// The repository (default: the one the current directory is in).
    #[arg(long)]
    root: Option<PathBuf>,
    /// The most recent changes on the default branch to measure (unless --since/--per-week
    /// sample a span instead).
    #[arg(long, default_value_t = 1000)]
    max_changes: usize,
    /// Print what it found without writing the file.
    #[arg(long)]
    dry_run: bool,
    /// Also write every change's measures, date and whether it was fixed later to this file,
    /// one JSON line each: for studying metrics the priors don't cover. Changes still inside the
    /// window are kept, with `fixed_later` null and `observed` false; `fixed_ever` says whether
    /// any fix so far touched a change. Written even when too few changes to calibrate from.
    #[arg(long)]
    dump: Option<PathBuf>,
    /// How long a change has to be fixed, in days: "auto" (the 75th percentile of the
    /// history's fix delays, 60 days with fewer than 20 fix pairs), "none" (no window), or a
    /// number of days.
    #[arg(long, default_value = "auto")]
    window: String,
    /// Hold each change's date as a control: on by default only when no window applies, since
    /// the window replaces it.
    #[arg(long)]
    date_control: bool,
    /// First day of the span to measure (YYYY-MM-DD): sample the span from there to HEAD at
    /// --per-week changes a week instead of measuring the newest --max-changes changes.
    #[arg(long)]
    since: Option<String>,
    /// At most this many changes measured per calendar week of the sampled span, chosen evenly
    /// by commit order; given alone, samples all of history. Default with --since: the same 25
    /// as fp validate.
    #[arg(long)]
    per_week: Option<usize>,
}

pub fn run(args: CalibrateArgs, out: &mut impl Write) -> Result<()> {
    super::require_existing(&args.root)?;
    let start = args.root.unwrap_or_else(|| PathBuf::from("."));
    let top = std::process::Command::new("git")
        .arg("-C")
        .arg(&start)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    anyhow::ensure!(top.status.success(), "not in a git repository");
    let repo = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    let window = Window::parse(&args.window).map_err(anyhow::Error::msg)?;
    let per_week = args
        .per_week
        .or_else(|| args.since.as_ref().map(|_| DEFAULT_PER_WEEK));
    let options = Options {
        max_changes: args.max_changes,
        dump: args.dump.clone(),
        window,
        date_control: args.date_control.then_some(true),
        since: args.since,
        per_week,
        ..Options::default()
    };
    let mut last = 0;
    let mut drawn = false;
    let result = calibrate::calibrate(&repo, &options, |what, done, of| {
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
    let c = result?;
    if c.without_code == 0 && c.unobserved == 0 {
        writeln!(
            out,
            "{} changes from {} to {}, {} fixed later",
            c.changes, c.from, c.to, c.later_fixed
        )?;
    } else {
        writeln!(
            out,
            "{} changes measured, {} used, from {} to {}; {} of them fixed later",
            c.changes + c.without_code + c.unobserved,
            c.changes,
            c.from,
            c.to,
            c.later_fixed
        )?;
    }
    if let Some(days) = c.window_days {
        let why = match c.window {
            Some(WindowChoice::Auto) => "auto, the 75th percentile of the fix delays",
            Some(WindowChoice::Fallback) => {
                "fallback: fewer than 20 fix pairs, so no percentile to trust"
            }
            Some(WindowChoice::Given) => "given",
            None => "",
        };
        writeln!(out, "window {days:.1} days ({why})")?;
    }
    if matches!(c.window, Some(WindowChoice::Fallback)) {
        writeln!(
            out,
            "fewer than {MIN_FIX_PAIRS} fix pairs: using a {AUTO_FALLBACK_DAYS}-day window"
        )?;
    }
    if let Some(d) = &c.fix_delays {
        writeln!(
            out,
            "fix delays: {} pairs, median {:.1} days, 75th {:.1}, 90th {:.1}",
            d.count, d.median_days, d.p75_days, d.p90_days
        )?;
    }
    if c.without_code > 0 {
        writeln!(
            out,
            "left out: {} with no code file left to measure (only tests or files fp leaves out, or code moved to one of those)",
            c.without_code
        )?;
    }
    if c.unobserved > 0 {
        writeln!(
            out,
            "left out: {} younger than the window (too early to say whether they needed a fix)",
            c.unobserved
        )?;
    }
    if c.not_measured > 0 {
        writeln!(out, "{}", calibrate::not_measured_line(c.not_measured))?;
    }
    if c.date_control {
        writeln!(out, "date held as a control")?;
    }
    if c.changes < MIN_LOCAL_CHANGES {
        writeln!(
            out,
            "only {} changes remain after the window: the research weighs more than here",
            c.changes
        )?;
    }
    writeln!(
        out,
        "{:<18} {:>14} {:>14} {:>14}  decides",
        "finding", "research", "here", "combined"
    )?;
    let purposes = footprint::config::Config::load(&repo, None)?
        .decide
        .purposes;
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
            if priors::decides_in(&l.kind, &purposes, Some(&c)) {
                "yes"
            } else {
                "no"
            }
        )?;
    }
    if c.findings.iter().any(|l| !l.bands.is_empty()) {
        writeln!(
            out,
            "\nstrength by percentile band of the metric (changes at or above the band's start)"
        )?;
        for l in c.findings.iter().filter(|l| !l.bands.is_empty()) {
            let l_total = c.changes;
            let bands: Vec<String> = l
                .bands
                .iter()
                .map(|b| {
                    if b.enough {
                        format!(
                            "{:.0}th {:+.2} (n={})",
                            b.from * 100.0,
                            b.estimate,
                            b.changes
                        )
                    } else if b.changes >= l_total {
                        format!("{:.0}th no spread", b.from * 100.0)
                    } else {
                        format!("{:.0}th too few (n={})", b.from * 100.0, b.changes)
                    }
                })
                .collect();
            writeln!(out, "{:<18} {}", l.kind, bands.join("  "))?;
            if let Some(t) = &l.threshold {
                writeln!(
                    out,
                    "{:<18} flags files at {} or more ({}): {}",
                    "",
                    t.cutoff.map_or_else(
                        || format!("the top {:.0}%", t.top * 100.0),
                        |c| format!("{c}")
                    ),
                    t.source,
                    t.why
                )?;
            }
        }
    }
    if !c.guidance.is_empty() {
        writeln!(
            out,
            "\n{:<28} {:>10} {:>12}  fixed later, others of their size",
            "guidance block", "fired", "fixed"
        )?;
        for b in &c.guidance {
            let fixed = format!("{}/{}", b.fired_fixed, b.fired);
            let ratio = match (b.ratio, b.lo, b.hi) {
                _ if b.always => "always on: nothing to compare with".to_owned(),
                (Some(r), Some(lo), Some(hi)) => {
                    format!(
                        "{r:.1}x ({lo:.1} to {hi:.1}); others {}/{}",
                        b.others_fixed, b.others
                    )
                }
                _ => format!("no ratio; others {}/{}", b.others_fixed, b.others),
            };
            writeln!(
                out,
                "{:<28} {:>10} {:>12}  {ratio}",
                b.title, b.fired, fixed
            )?;
        }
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
