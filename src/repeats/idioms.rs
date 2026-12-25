//! Idiom weights: in how many projects a pattern is found.
//!
//! `scripts/repeats/idioms` builds one table per language from projects of that language (no
//! project's own rules are in fp's code: only hashes and counts), and `idioms/<language>.txt`
//! holds it. A group whose pattern is in many projects is ranked below the project's own.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::lang::Language;

/// The table of one language: its header (`# version N projects M`) and one `hash count` line
/// for each pattern found in two or more of the projects.
fn table(language: Language) -> Option<&'static str> {
    Some(match language.family() {
        Language::Python => include_str!("idioms/python.txt"),
        Language::TypeScript | Language::JavaScript => include_str!("idioms/typescript.txt"),
        Language::Rust => include_str!("idioms/rust.txt"),
        Language::Go => include_str!("idioms/go.txt"),
    })
}

/// In how many of the table's projects `pattern` occurs (0 for a pattern not in it); `None`
/// when the language has no table.
pub fn projects(language: Language, pattern: u64) -> Option<u32> {
    static PARSED: OnceLock<HashMap<Language, HashMap<u64, u32>>> = OnceLock::new();
    let all = PARSED.get_or_init(|| {
        [
            Language::Python,
            Language::TypeScript,
            Language::Rust,
            Language::Go,
        ]
        .into_iter()
        .filter_map(|l| table(l).map(|t| (l, parse(t))))
        .collect()
    });
    let table = all.get(&language.family())?;
    Some(table.get(&pattern).copied().unwrap_or(0))
}

fn parse(text: &str) -> HashMap<u64, u32> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let (hash, count) = l.split_once(' ')?;
            Some((
                u64::from_str_radix(hash, 16).ok()?,
                count.trim().parse().ok()?,
            ))
        })
        .collect()
}
