//! Scripts without an extension whose first line is a Python shebang (`#!/usr/bin/env python3`):
//! entry points that use the project's functions. They are read for what they use and are not
//! measured: no file entry, no metric, no finding of any other measure.

use std::io::Read;
use std::path::PathBuf;

use big_code_analysis::prelude::*;

use super::{Use, facts::DeadPass};
use crate::lang::Language;

/// What the scripts under `roots` use (module level and in their functions, all live), and the
/// whole-identifier strings they hold; and how many there are.
#[derive(Clone, Debug, Default)]
pub struct Scripts {
    pub count: usize,
    pub uses: Vec<Use>,
    pub strings: Vec<String>,
    /// `import x as y` in them: (alias, original).
    pub aliases: Vec<(String, String)>,
    /// The names their imports bring in.
    pub imports: Vec<String>,
}

/// Whether a file's first bytes are a Python shebang.
fn python_shebang(first: &[u8]) -> bool {
    let line = first.split(|&b| b == b'\n').next().unwrap_or(&[]);
    line.starts_with(b"#!") && String::from_utf8_lossy(line).contains("python")
}

/// The files among `bare` that can't be read, so whose uses are unknown.
pub fn unreadable(bare: &[PathBuf]) -> impl Iterator<Item = &PathBuf> {
    bare.iter()
        .filter(|p| std::fs::File::open(p).is_err_and(|e| crate::walk::cannot_read(&e)))
}

/// Reads the scripts among `bare`, the files without an extension that the walk of the tree
/// (`crate::walk::walk_files`) met.
pub fn read(bare: &[PathBuf]) -> Scripts {
    let mut out = Scripts::default();
    // Only the first bytes of a file that isn't a script are read; many files, so in parallel.
    use rayon::prelude::*;
    let scripts: Vec<&PathBuf> = bare
        .par_iter()
        .filter(|p| {
            let mut head = [0u8; 256];
            let n = std::fs::File::open(p)
                .and_then(|mut f| f.read(&mut head))
                .unwrap_or(0);
            python_shebang(&head[..n])
        })
        .collect();
    for p in scripts {
        let Ok(code) = std::fs::read(p) else { continue };
        let Ok(ast) = Ast::parse(Source::new(LANG::Python, &code[..])) else {
            continue;
        };
        let mut pass = DeadPass::new(Language::Python, &code);
        crate::passes::walk(ast.as_tree_sitter().root_node(), &mut [&mut pass]);
        let f = pass.finish();
        out.count += 1;
        out.uses.extend(f.module_uses);
        for d in f.defs {
            out.uses.extend(d.uses);
        }
        out.strings.extend(f.strings);
        out.aliases.extend(f.aliases);
        out.imports.extend(f.imports);
    }
    out.uses.sort();
    out.uses.dedup();
    out.strings.sort();
    out.strings.dedup();
    out.imports.sort();
    out.imports.dedup();
    out
}
