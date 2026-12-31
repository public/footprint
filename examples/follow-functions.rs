//! Research-only function follower for scripts/copy-exposures (research note 51).
//! `follow-functions REPO END OBSERVED REQUESTS` writes JSON lines to stdout.
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use footprint::lineage::{Options, Request, follow};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: follow-functions REPO END OBSERVED REQUESTS";
    let mut next = || args.next().context(usage);
    let repo = PathBuf::from(next()?);
    let options = Options {
        end: next()?,
        observed: next()?.parse().context(usage)?,
    };
    let requests = std::fs::read_to_string(next()?)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Request>(l).context("a request"))
        .collect::<Result<Vec<_>>>()?;
    let mut out = BufWriter::new(std::io::stdout().lock());
    follow(&repo, &requests, &options, &mut out)?;
    out.flush()?;
    Ok(())
}
