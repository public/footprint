//! `fp db`: the store of agent activity records.

use std::io::Write;
use std::path::{Path, PathBuf};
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
    /// What agents spent on each branch, or each issue a branch is for: model calls, tokens and
    /// edits, each charged to the branch its task was editing then. Compactions count as model
    /// calls.
    Branches(BranchesArgs),
    /// What each model did, as main agents and as subagents: model calls and tokens it served,
    /// and the reads and edits its agents made. Compactions count as model calls, under
    /// "unknown" when their model can't be confirmed.
    Models(ModelsArgs),
}

#[derive(Args)]
pub struct ModelsArgs {
    /// JSON lines rather than a table.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    db: DbPath,
}

#[derive(Args)]
pub struct BranchesArgs {
    /// Sum each issue's branches (the issue named in each branch's name; see --config).
    #[arg(long)]
    by_issue: bool,
    /// The footprint.toml whose `[beads] branch` says how branch names name their issue;
    /// default `footprint.toml` in the current directory, else `agent/{id}-`.
    #[arg(long)]
    config: Option<PathBuf>,
    /// JSON lines rather than a table.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    db: DbPath,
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

    /// The database's path, from `--db` or the default.
    pub fn path(&self) -> Option<PathBuf> {
        self.db.clone().or_else(footprint::db::default_path)
    }

    /// Open the database to read it, without upgrading its layout. A missing database at an
    /// explicit or default path is created empty, as `open` does.
    pub fn open_read(&self) -> Result<rusqlite::Connection> {
        let Some(path) = self.db.clone().or_else(footprint::db::default_path) else {
            bail!("no database path: pass --db");
        };
        if !path.exists() {
            return footprint::db::open(&path, Duration::from_secs(10));
        }
        footprint::db::open_read(&path, Duration::from_secs(10))
    }

    /// Open the database if there is one: an explicit `--db` (created if absent, as `open`),
    /// else the default path only when it already exists.
    pub fn open_if_exists(&self) -> Result<Option<rusqlite::Connection>> {
        let Some(path) = self.db.clone().or_else(footprint::db::default_path) else {
            return Ok(None);
        };
        if self.db.is_none() && !path.exists() {
            return Ok(None);
        }
        Ok(Some(footprint::db::open_read(
            &path,
            Duration::from_secs(10),
        )?))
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
            footprint::sanitize::eprintln(format_args!(
                "fp: imported {} record(s) as {}",
                events.len(),
                args.source
            ));
        }
        DbCommand::Export(args) => {
            let conn = args.db.open_read()?;
            let events = footprint::db::export_model(
                &conn,
                args.session.as_deref(),
                args.source.as_deref(),
                args.model.as_deref(),
            )?;
            footprint::events::write(&events, out)?;
        }
        DbCommand::Stats(args) => {
            let conn = args.open_read()?;
            writeln!(
                out,
                "{:<12} {:<10} {:>9} {:>9}",
                "source", "kind", "records", "sessions"
            )?;
            for (source, kind, n, sessions) in footprint::db::stats(&conn)? {
                writeln!(out, "{source:<12} {kind:<10} {n:>9} {sessions:>9}")?;
            }
            let dir = args.path().and_then(|p| p.parent().map(Path::to_path_buf));
            if let Some((records, since)) =
                dir.and_then(|d| footprint::mine::hook::spill_report(&d))
            {
                writeln!(
                    out,
                    "\nspilled, not in the database: {records} record(s) since {since} \
                     (the hook couldn't store them; the next hook that reaches the database \
                     moves them in)"
                )?;
            }
        }
        DbCommand::Branches(args) => branches(args, out)?,
        DbCommand::Models(args) => {
            let rows = footprint::models::model_activity(&args.db.open_read()?)?;
            if args.json {
                for r in &rows {
                    writeln!(out, "{}", serde_json::to_string(r)?)?;
                }
            } else {
                writeln!(
                    out,
                    "{:<28} {:<9} {:>9} {:>7} {:>7} {:>7} {:>8}",
                    "model", "as", "tokens", "calls", "reads", "edits", "sessions"
                )?;
                for r in &rows {
                    writeln!(
                        out,
                        "{:<28} {:<9} {:>9} {:>7} {:>7} {:>7} {:>8}",
                        r.model,
                        if r.subagent { "subagent" } else { "main" },
                        format!("{:.1}M", r.tokens as f64 / 1e6),
                        r.calls,
                        r.reads,
                        r.edits,
                        r.sessions
                    )?;
                }
            }
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct Row {
    /// The branch, or the issue with --by-issue.
    name: String,
    issue: Option<String>,
    branches: u64,
    tasks: u64,
    sessions: u64,
    calls: u64,
    tokens: u64,
    edits: u64,
}

fn branches(args: BranchesArgs, out: &mut impl Write) -> Result<()> {
    let config = footprint::config::Config::load(Path::new("."), args.config.as_deref())?;
    let conn = args.db.open_read()?;
    let mut rows: Vec<Row> = Vec::new();
    for a in footprint::branches::branch_activity(&conn)? {
        let issue = config.beads.issue_of(&a.branch).map(str::to_owned);
        let row = Row {
            name: a.branch,
            issue,
            branches: 1,
            tasks: a.tasks,
            sessions: a.sessions,
            calls: a.calls,
            tokens: a.tokens,
            edits: a.edits,
        };
        if !args.by_issue {
            rows.push(row);
            continue;
        }
        let Some(issue) = row.issue.clone() else {
            continue;
        };
        match rows.iter_mut().find(|r| r.name == issue) {
            // Tasks and sessions are summed over branches: one that worked two of an issue's
            // branches counts twice.
            Some(r) => {
                r.branches += 1;
                r.tasks += row.tasks;
                r.sessions += row.sessions;
                r.calls += row.calls;
                r.tokens += row.tokens;
                r.edits += row.edits;
            }
            None => rows.push(Row { name: issue, ..row }),
        }
    }
    rows.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
    if args.json {
        for r in &rows {
            writeln!(out, "{}", serde_json::to_string(r)?)?;
        }
        return Ok(());
    }
    let (first, last) = if args.by_issue {
        ("issue", "branches")
    } else {
        ("branch", "issue")
    };
    writeln!(
        out,
        "{first:<48} {:>8} {:>6} {:>8} {:>7} {last:>8}",
        "tokens", "calls", "edits", "tasks"
    )?;
    for r in &rows {
        let tokens = format!("{:.1}M", r.tokens as f64 / 1e6);
        let issue = if args.by_issue {
            r.branches.to_string()
        } else {
            r.issue.clone().unwrap_or_else(|| "-".into())
        };
        writeln!(
            out,
            "{:<48} {tokens:>8} {:>6} {:>8} {:>7} {issue:>8}",
            r.name, r.calls, r.edits, r.tasks
        )?;
    }
    Ok(())
}
