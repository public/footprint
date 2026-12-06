//! Find the files to measure and measure them in parallel.

use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use rayon::prelude::*;
use serde::Serialize;

use crate::lang::Language;
use crate::measure::{FileMetrics, measure_file};

/// A file footprint tried to measure and couldn't.
#[derive(Clone, Debug, Serialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

/// A file to measure.
pub struct SourceFile {
    /// As reported (see `tidy`).
    pub path: PathBuf,
    /// Within the root it was found under: what decides whether it is a test file.
    pub role: PathBuf,
    pub language: Language,
    pub grammar: big_code_analysis::LANG,
}

/// Every source file under `roots` that footprint reads, honouring .gitignore and hidden
/// files, and leaving out paths matching an `exclude` glob (gitignore syntax, relative to
/// each root: `third_party/`, `**/generated/*.rs`).
pub fn source_files(roots: &[PathBuf], exclude: &[String]) -> anyhow::Result<Vec<SourceFile>> {
    let mut files = Vec::new();
    for root in roots {
        let mut overrides = ignore::overrides::OverrideBuilder::new(root);
        for glob in exclude {
            overrides.add(&format!("!{glob}"))?;
        }
        let walker = WalkBuilder::new(root).overrides(overrides.build()?).build();
        for entry in walker.flatten() {
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            // Its path within the project being measured decides its role.
            let role = entry
                .path()
                .strip_prefix(root)
                .map_or_else(|_| entry.path().to_path_buf(), Path::to_path_buf);
            let path = tidy(entry.path());
            if let Some((language, grammar)) = Language::of(&path) {
                files.push(SourceFile {
                    path,
                    role,
                    language,
                    grammar,
                });
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files.dedup_by(|a, b| a.path == b.path);
    Ok(files)
}

/// What a project leaves out unless asked not to: directories of vendored code (`vendor/`,
/// `third_party/`, `third-party/`), and paths its root's `.gitattributes` marks
/// `linguist-vendored` or `linguist-generated`. Code the project didn't write isn't what
/// its agents should be guided to change. Globs in gitignore syntax, as `--exclude` takes.
pub fn vendored(root: &Path) -> Vec<String> {
    let mut globs: Vec<String> = ["vendor/", "third_party/", "third-party/"]
        .map(str::to_owned)
        .to_vec();
    let Ok(text) = std::fs::read_to_string(root.join(".gitattributes")) else {
        return globs;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(pattern) = parts.next() else {
            continue;
        };
        let marked = parts.any(|a| {
            matches!(
                a,
                "linguist-vendored"
                    | "linguist-vendored=true"
                    | "linguist-generated"
                    | "linguist-generated=true"
            )
        });
        if marked {
            globs.push(pattern.to_owned());
        }
    }
    globs
}

/// The form paths are reported in: relative to the working directory when under it, else
/// absolute; without `.` components (`crates/x.rs`, as git prints it, not `./crates/x.rs`).
pub fn tidy(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path)
        .map(|p| crate::resolve::normalise(&p))
        .unwrap_or_else(|_| path.to_path_buf());
    match std::env::current_dir() {
        Ok(cwd) => match abs.strip_prefix(&cwd) {
            Ok(rel) if !rel.as_os_str().is_empty() => rel.to_path_buf(),
            _ => abs,
        },
        Err(_) => abs,
    }
}

/// Measure every file, in parallel. Results come back in path order.
pub fn measure_all(
    roots: &[PathBuf],
    exclude: &[String],
    tests: &crate::testcode::TestRules,
) -> anyhow::Result<(Vec<FileMetrics>, Vec<Skipped>)> {
    let results: Vec<Result<FileMetrics, Skipped>> = source_files(roots, exclude)?
        .into_par_iter()
        .map(|f| measure_path(&f.path, &f.role, f.language, f.grammar, tests))
        .collect();
    let mut files = Vec::with_capacity(results.len());
    let mut skipped = Vec::new();
    for r in results {
        match r {
            Ok(f) => files.push(f),
            Err(s) => skipped.push(s),
        }
    }
    Ok((files, skipped))
}

/// Why `code` reads as machine-written, if it does: a generated-file header in its first lines
/// (Go's `Code generated … DO NOT EDIT.`, the cross-tool `@generated`), or lines too long for a
/// person to have written (averaging over 300 bytes, or lines over 2,000 bytes making up most
/// of it: a minified bundle, a data table). Nobody reads or edits these as code.
fn machine_written(code: &[u8]) -> Option<&'static str> {
    let head = String::from_utf8_lossy(&code[..code.len().min(2_000)]);
    if head.lines().take(10).any(|l| {
        (l.contains("Code generated") && l.contains("DO NOT EDIT")) || l.contains("@generated")
    }) {
        return Some("generated: its header says so");
    }
    let lines = code
        .split(|&b| b == b'\n')
        .filter(|l| !l.is_empty())
        .count()
        .max(1);
    let long: usize = code
        .split(|&b| b == b'\n')
        .filter(|l| l.len() > 2_000)
        .map(<[u8]>::len)
        .sum();
    (code.len() / lines > 300 || long * 2 > code.len())
        .then_some("minified or generated: its lines are too long for a person to have written")
}

fn measure_path(
    path: &Path,
    role: &Path,
    language: Language,
    grammar: big_code_analysis::LANG,
    tests: &crate::testcode::TestRules,
) -> Result<FileMetrics, Skipped> {
    let skip = |reason: String| Skipped {
        path: path.to_string_lossy().into_owned(),
        reason,
    };
    let code = std::fs::read(path).map_err(|e| skip(e.to_string()))?;
    if let Some(why) = machine_written(&code) {
        return Err(skip(why.into()));
    }
    measure_file(path, role, language, grammar, &code, tests).map_err(|e| skip(format!("{e:#}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_written_files() {
        assert_eq!(machine_written(b"const a = 1;\nconst b = 2;\n"), None);
        let bundle = format!("var a={};\n", "x,".repeat(1500));
        assert!(machine_written(bundle.as_bytes()).is_some());
        let wide = format!("{}\n", "a;".repeat(200)).repeat(3);
        assert!(machine_written(wide.as_bytes()).is_some());
        // One long table line in a hand-written file doesn't make it machine-written.
        let mixed = format!("{}{}\n", "let x = 1;\n".repeat(2000), "1,".repeat(1500));
        assert_eq!(machine_written(mixed.as_bytes()), None);
        let go = b"// Code generated by stringer. DO NOT EDIT.\n\npackage x\n";
        assert!(machine_written(go).is_some());
        assert!(machine_written(b"/** @generated */\nexport const a = 1;\n").is_some());
    }
}
