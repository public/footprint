//! `fp report`: what fp's ledger of outcomes says.

use std::io::{Read, Write};
use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use footprint::model_report;

use super::db::DbPath;

#[derive(Subcommand)]
pub enum ReportCommand {
    /// Models compared per area, from the outcomes ledger: counts and rates with intervals,
    /// no call where there are too few beads.
    Models(ModelsArgs),
}

#[derive(Args)]
pub struct ModelsArgs {
    /// The ledger as JSON lines (`fp mine outcomes` output; `-` for standard input), instead of
    /// the database's `outcomes` table (`fp mine outcomes --into-db`).
    #[arg(long)]
    rows: Option<PathBuf>,
    /// With the table: only this repository's rows (a clone's path).
    #[arg(long)]
    repo: Option<PathBuf>,
    /// Only beads with the label `lane:<LANE>`; all lanes when left out.
    #[arg(long)]
    lane: Option<String>,
    /// The fewest beads a model needs in an area to be compared there.
    #[arg(long, default_value_t = 5)]
    min_beads: usize,
    /// Only beads merged at or after this time (RFC 3339, or a date: 2026-12-01).
    #[arg(long)]
    since: Option<String>,
    /// Only beads merged before this time.
    #[arg(long)]
    until: Option<String>,
    /// The same as one JSON document, for programs.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    db: DbPath,
}

pub fn run(command: ReportCommand, out: &mut impl Write) -> Result<()> {
    match command {
        ReportCommand::Models(args) => models(args, out),
    }
}

fn models(args: ModelsArgs, out: &mut impl Write) -> Result<()> {
    let mut rows = match &args.rows {
        Some(path) if path.as_os_str() == "-" => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text)?;
            model_report::parse_rows(&text)?
        }
        Some(path) => model_report::parse_rows(&std::fs::read_to_string(path)?)?,
        None => {
            let repo = args.repo.as_ref().map(std::fs::canonicalize).transpose()?;
            let conn = args.db.open_read()?;
            let Ok(mut stmt) = conn.prepare(
                "SELECT row FROM outcomes WHERE (?1 IS NULL OR repo = ?1) ORDER BY merged_at",
            ) else {
                bail!(
                    "the database has no `outcomes` table: run `fp mine outcomes REPO --into-db`"
                );
            };
            let repo = repo.map(|r| r.to_string_lossy().into_owned());
            let texts = stmt
                .query_map([repo], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            model_report::parse_rows(&texts.join("\n"))?
        }
    };
    rows.retain(|r| {
        args.since
            .as_deref()
            .is_none_or(|s| r.merged_at.as_str() >= s)
            && args
                .until
                .as_deref()
                .is_none_or(|u| r.merged_at.as_str() < u)
    });
    let report = model_report::report(&rows, args.lane.as_deref(), args.min_beads);
    if args.json {
        writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
    } else {
        write!(out, "{}", model_report::text(&report))?;
    }
    Ok(())
}
