//! `fp repeat-patterns DIR...`: every pattern of the small-repeated-rule detector found in a
//! project, one `language hash` line each, for `scripts/repeats/idioms` (which counts the
//! projects a pattern is in). Hidden: a build step of the idiom tables, not a report.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;

#[derive(Args)]
pub struct RepeatPatternsArgs {
    /// The project's directory.
    dir: PathBuf,
}

pub fn run(args: RepeatPatternsArgs, out: &mut impl Write) -> Result<()> {
    super::require_existing([&args.dir])?;
    let rules = footprint::testcode::TestRules::default();
    let exclude = footprint::walk::VENDORED.map(str::to_owned);
    // A `..` the kernel reads differently from the text names the real place everywhere below.
    let dir = footprint::history::resolved(&args.dir);
    let repo = footprint::history::repo_of(&dir);
    let left_out = footprint::walk::LeftOut {
        base: footprint::globs::Base::new(repo.as_deref(), std::slice::from_ref(&dir)),
        attributes: Some(Default::default()),
        ..Default::default()
    };
    let footprint::walk::Measured {
        files, unreadable, ..
    } = footprint::walk::measure_all_and_bare_without(&[dir], &exclude, &left_out, &rules, None)?;
    if let Some(text) = footprint::walk::unreadable_text(&unreadable) {
        footprint::sanitize::eprintln(format_args!("fp: not measured: {text}"));
    }
    let mut seen = BTreeSet::new();
    for f in files.iter().filter(|f| !f.is_test) {
        for t in &f.clone_tokens {
            if f.functions.get(t.function).is_some_and(|g| !g.is_test) {
                for s in &t.subs {
                    seen.insert((f.language.family().name(), s.hash));
                }
            }
        }
    }
    for (language, hash) in seen {
        writeln!(out, "{language} {hash:016x}")?;
    }
    Ok(())
}
