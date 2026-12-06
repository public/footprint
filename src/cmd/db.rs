//! `fp db`: the store of agent activity records.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};

#[derive(Subcommand)]
pub enum DbCommand {
    /// Load records from a JSON-lines file.
    Import(ImportArgs),
    /// Write records out as JSON lines.
    Export(ExportArgs),
    /// How many records of each kind each source has.
    Stats(DbPath),
}

#[derive(Args)]
pub struct DbPath {
    /// The database. Defaults to $XDG_DATA_HOME/footprint/footprint.db, else
    /// ~/.local/share/footprint/footprint.db.
    #[arg(long)]
    db: Option<PathBuf>,
}

impl DbPath {
    pub fn open(&self) -> Result<rusqlite::Connection> {
        let Some(path) = self.db.clone().or_else(footprint::db::default_path) else {
            bail!("no database path: pass --db");
        };
        footprint::db::open(&path, Duration::from_secs(10))
    }
}

#[derive(Args)]
pub struct ImportArgs {
    /// A JSON-lines file of records (fp mine sessions output, a hook's spill, an export).
    file: PathBuf,
    /// What to call where they came from.
    #[arg(long, default_value = "import")]
    source: String,
    /// Replace what this source already has for the file's sessions, rather than adding.
    #[arg(long)]
    replace: bool,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct ExportArgs {
    /// Only this session's records.
    #[arg(long)]
    session: Option<String>,
    /// Only this source's records.
    #[arg(long)]
    source: Option<String>,
    /// Only the sessions whose model's name contains this (`sonnet`, `deepseek`), to analyse
    /// one model at a time: export into a database of its own.
    #[arg(long)]
    model: Option<String>,
    #[command(flatten)]
    db: DbPath,
}

pub fn run(command: DbCommand, out: &mut impl Write) -> Result<()> {
    match command {
        DbCommand::Import(args) => {
            let text = std::fs::read_to_string(&args.file)?;
            let events = footprint::events::parse(&text)?;
            let mut conn = args.db.open()?;
            if args.replace {
                footprint::db::replace_sessions(&mut conn, &args.source, &events)?;
            } else {
                footprint::db::append(&mut conn, &args.source, &events)?;
            }
            eprintln!("fp: imported {} record(s) as {}", events.len(), args.source);
        }
        DbCommand::Export(args) => {
            let conn = args.db.open()?;
            let events = footprint::db::export_model(
                &conn,
                args.session.as_deref(),
                args.source.as_deref(),
                args.model.as_deref(),
            )?;
            footprint::events::write(&events, out)?;
        }
        DbCommand::Stats(args) => {
            let conn = args.open()?;
            writeln!(
                out,
                "{:<12} {:<10} {:>9} {:>9}",
                "source", "kind", "records", "sessions"
            )?;
            for (source, kind, n, sessions) in footprint::db::stats(&conn)? {
                writeln!(out, "{source:<12} {kind:<10} {n:>9} {sessions:>9}")?;
            }
        }
    }
    Ok(())
}
