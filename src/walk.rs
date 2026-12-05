//! Find the files to measure and measure them in parallel.

use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use rayon::prelude::*;
use serde::Serialize;

use crate::lang::Language;
use crate::measure::{FileMetrics, measure_source};

/// A file footprint tried to measure and couldn't.
#[derive(Clone, Debug, Serialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

/// Every source file under `roots` that footprint reads, honouring .gitignore and hidden files.
pub fn source_files(roots: &[PathBuf]) -> Vec<(PathBuf, Language, big_code_analysis::LANG)> {
    let mut files = Vec::new();
    for root in roots {
        for entry in WalkBuilder::new(root).build().flatten() {
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let path = entry.into_path();
            if let Some((language, grammar)) = Language::of(&path) {
                files.push((path, language, grammar));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);
    files
}

/// Measure every file, in parallel. Results come back in path order.
pub fn measure_all(roots: &[PathBuf]) -> (Vec<FileMetrics>, Vec<Skipped>) {
    let results: Vec<Result<FileMetrics, Skipped>> = source_files(roots)
        .into_par_iter()
        .map(|(path, language, grammar)| measure_path(&path, language, grammar))
        .collect();
    let mut files = Vec::with_capacity(results.len());
    let mut skipped = Vec::new();
    for r in results {
        match r {
            Ok(f) => files.push(f),
            Err(s) => skipped.push(s),
        }
    }
    (files, skipped)
}

fn measure_path(
    path: &Path,
    language: Language,
    grammar: big_code_analysis::LANG,
) -> Result<FileMetrics, Skipped> {
    let skip = |reason: String| Skipped {
        path: path.to_string_lossy().into_owned(),
        reason,
    };
    let code = std::fs::read(path).map_err(|e| skip(e.to_string()))?;
    measure_source(path, language, grammar, &code).map_err(|e| skip(format!("{e:#}")))
}
