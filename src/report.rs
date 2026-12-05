//! What `fp` prints: a short summary for people, or everything as JSON.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::lang::Language;
use crate::measure::{FileMetrics, FunctionMetrics};
use crate::walk::Skipped;

/// Version of the JSON output's shape. Bump it when a field changes meaning or goes away.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize)]
pub struct Report<'a> {
    pub schema_version: u32,
    pub files: &'a [FileMetrics],
    pub skipped: &'a [Skipped],
}

#[derive(Default)]
struct Totals {
    files: u64,
    sloc: u64,
    tokens: u64,
    functions: u64,
    cognitive: u64,
}

/// A plain-text summary: totals per language, then the largest files and the most complex functions.
pub fn summary(files: &[FileMetrics], skipped: &[Skipped], top: usize) -> String {
    let mut by_lang: BTreeMap<Language, Totals> = BTreeMap::new();
    for f in files {
        let t = by_lang.entry(f.language).or_default();
        t.files += 1;
        t.sloc += f.lines.sloc;
        t.tokens += f.lexical_tokens;
        t.functions += f.functions.len() as u64;
        t.cognitive += f.cognitive;
    }

    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<11} {:>7} {:>10} {:>12} {:>10} {:>14}",
        "language", "files", "lines", "tokens", "functions", "cognitive/fn"
    );
    for (lang, t) in &by_lang {
        let per_fn = if t.functions == 0 {
            0.0
        } else {
            t.cognitive as f64 / t.functions as f64
        };
        let _ = writeln!(
            out,
            "{:<11} {:>7} {:>10} {:>12} {:>10} {:>14.2}",
            lang.name(),
            t.files,
            t.sloc,
            t.tokens,
            t.functions,
            per_fn
        );
    }

    if top > 0 && !files.is_empty() {
        let mut largest: Vec<&FileMetrics> = files.iter().collect();
        largest.sort_by(|a, b| {
            b.lexical_tokens
                .cmp(&a.lexical_tokens)
                .then(a.path.cmp(&b.path))
        });
        let _ = writeln!(out, "\nlargest files (lexical tokens)");
        for f in largest.iter().take(top) {
            let _ = writeln!(out, "{:>10}  {}", f.lexical_tokens, f.path);
        }

        let mut complex: Vec<(&FileMetrics, &FunctionMetrics)> = files
            .iter()
            .flat_map(|f| f.functions.iter().map(move |g| (f, g)))
            .collect();
        complex.sort_by(|(fa, a), (fb, b)| {
            b.cognitive
                .cmp(&a.cognitive)
                .then(fa.path.cmp(&fb.path))
                .then(a.start_line.cmp(&b.start_line))
        });
        if !complex.is_empty() {
            let _ = writeln!(out, "\nmost complex functions (cognitive)");
            for (f, g) in complex.iter().take(top) {
                let _ = writeln!(
                    out,
                    "{:>10}  {}:{} {}",
                    g.cognitive, f.path, g.start_line, g.name
                );
            }
        }
    }

    if !skipped.is_empty() {
        let _ = writeln!(
            out,
            "\nskipped {} file(s); --json lists them",
            skipped.len()
        );
    }
    out
}
