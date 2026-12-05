use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use footprint::graph;
use footprint::report::{Report, SCHEMA_VERSION, summary};
use footprint::walk::measure_all;

/// Measure how much context code demands of an agent: size, complexity and (soon) reach.
#[derive(Parser)]
#[command(name = "fp", version)]
struct Args {
    /// Files or directories to measure. Defaults to the current directory.
    paths: Vec<PathBuf>,
    /// Print every file's and function's metrics as JSON.
    #[arg(long)]
    json: bool,
    /// How many of the largest files and most complex functions to list.
    #[arg(long, default_value_t = 10)]
    top: usize,
    /// How many dependency edges reach follows from each file.
    #[arg(long, default_value_t = 2)]
    hops: usize,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let roots = if args.paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        args.paths
    };
    let (files, skipped) = measure_all(&roots);
    let graph = graph::build(&files, args.hops);

    let mut out = std::io::stdout().lock();
    if args.json {
        let report = Report {
            schema_version: SCHEMA_VERSION,
            files: &files,
            graph: &graph,
            skipped: &skipped,
        };
        serde_json::to_writer(&mut out, &report)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", summary(&files, &graph, &skipped, args.top))?;
    }
    Ok(())
}
