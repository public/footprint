//! Research-only history producer for scripts/copy-exposures (research note 51).
//! `copy-history REPO EXPOSURES` writes `fp-copy-history/1` JSON lines to stdout.
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use footprint::lineage::history::trace;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: copy-history REPO EXPOSURES";
    let mut next = || args.next().context(usage);
    let repo = PathBuf::from(next()?);
    let exposures = std::fs::read_to_string(next()?)?;
    let mut out = BufWriter::new(std::io::stdout().lock());
    let unknown = trace(&repo, &exposures, &mut out)?;
    out.flush()?;
    for (reason, functions) in unknown {
        eprintln!("unknown {reason}: {functions}");
    }
    Ok(())
}
