//! `fp pack-zst`: compress a file to a zstd file, for `scripts/datasets/pin` on machines with no
//! `zstd` binary. Pure Rust (ruzstd's encoder, its fastest level, roughly `zstd -1`): the
//! result is an ordinary zstd frame that `zstd -d` and `fp unpack-zst` both read.

use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Args;
use ruzstd::encoding::{CompressionLevel, FrameCompressor};

#[derive(Args)]
pub struct PackZstArgs {
    /// The file to compress.
    file: PathBuf,
    /// Where to write the compressed file.
    #[arg(short, long)]
    output: PathBuf,
}

pub fn run(args: PackZstArgs) -> Result<()> {
    let input = File::open(&args.file).with_context(|| format!("open {}", args.file.display()))?;
    // Written beside the target and renamed, so a failed run leaves no file that looks complete.
    let part = args.output.with_extension("zst.part");
    let mut out =
        BufWriter::new(File::create(&part).with_context(|| format!("create {}", part.display()))?);
    let mut compressor = FrameCompressor::new(CompressionLevel::Fastest);
    compressor.set_source(BufReader::new(input));
    compressor.set_drain(&mut out);
    compressor.compress();
    drop(compressor);
    out.flush()?;
    drop(out);
    std::fs::rename(&part, &args.output)
        .with_context(|| format!("write {}", args.output.display()))?;
    Ok(())
}
