//! Research-only exposure extractor for scripts/copy-exposures (research note 51).
//! `copy-exposures REPO HEAD [--since UNIX] [--until UNIX]` writes JSON lines to stdout.
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use footprint::exposures::{Options, extract};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: copy-exposures REPO HEAD [--since UNIX] [--until UNIX]";
    let repo = PathBuf::from(args.next().context(usage)?);
    let mut options = Options {
        head: args.next().context(usage)?,
        ..Options::default()
    };
    while let Some(flag) = args.next() {
        let value = args.next().context(usage)?.parse().context(usage)?;
        match flag.as_str() {
            "--since" => options.since = Some(value),
            "--until" => options.until = Some(value),
            _ => bail!("{usage}"),
        }
    }
    let mut out = BufWriter::new(std::io::stdout().lock());
    extract(&repo, &options, &mut out)?;
    out.flush()?;
    Ok(())
}
