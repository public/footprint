//! `fp unpack-zst`: decompress a zstd file to standard output, for `scripts/datasets/get` on
//! machines with no `zstd` binary. Streams, so a package never sits in memory.

use std::fs::File;
use std::io::{BufReader, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Args;
use ruzstd::decoding::StreamingDecoder;

#[derive(Args)]
pub struct UnpackZstArgs {
    /// The `.zst` file to decompress.
    file: PathBuf,
}

/// Writes to the process's standard output directly: the escaping writer is for text.
pub fn run(args: UnpackZstArgs) -> Result<()> {
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let file = File::open(&args.file).with_context(|| format!("open {}", args.file.display()))?;
    let mut decoder = StreamingDecoder::new(BufReader::new(file))
        .map_err(|e| anyhow::anyhow!("{}: {e}", args.file.display()))?;
    std::io::copy(&mut decoder, &mut out)
        .with_context(|| format!("decompress {}", args.file.display()))?;
    out.flush()?;
    Ok(())
}
