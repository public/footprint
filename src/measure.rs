//! Per-file and per-function metrics, from one parse of each file.

use std::path::Path;

use anyhow::{Context, Result};
use big_code_analysis::prelude::*;
use serde::Serialize;

use crate::imports::{self, FileFacts};
use crate::lang::Language;
use crate::locality;

/// Line counts. `sloc` is every line the unit spans; the others split it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Lines {
    /// Source lines: every line from the first to the last.
    pub sloc: u64,
    /// Physical lines holding code.
    pub ploc: u64,
    /// Logical lines: statements.
    pub lloc: u64,
    /// Lines holding comments.
    pub cloc: u64,
    /// Blank lines.
    pub blank: u64,
}

/// One file's metrics.
#[derive(Clone, Debug, Serialize)]
pub struct FileMetrics {
    pub path: String,
    pub language: Language,
    pub bytes: u64,
    pub lines: Lines,
    /// Lexical tokens (the parser's leaves), not LLM tokens.
    pub lexical_tokens: u64,
    /// Sum of every function's cyclomatic complexity.
    pub cyclomatic: u64,
    /// Sum of every function's cognitive complexity.
    pub cognitive: u64,
    pub functions: Vec<FunctionMetrics>,
    /// Imports and declarations, for the dependency graph. Not part of the output.
    #[serde(skip)]
    pub facts: FileFacts,
}

/// One function's (or method's) metrics.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FunctionMetrics {
    /// The function's name, qualified by the classes, impls or modules around it.
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub lines: Lines,
    /// Lexical tokens in the function, nested functions included.
    pub lexical_tokens: u64,
    pub params: u64,
    pub cyclomatic: u64,
    pub cognitive: u64,
    /// Distinct names it uses that an import of the file brings in.
    pub imported_names: usize,
    /// Distinct names it uses that the file declares at top level.
    pub local_names: usize,
    /// imported / (imported + local); `None` when it uses neither.
    pub external_ratio: Option<f64>,
    /// Mean lines from the function to the top-level definitions of the local names it uses.
    pub definition_span: Option<f64>,
}

/// Measure one file's source.
pub fn measure_source(
    path: &Path,
    language: Language,
    grammar: LANG,
    code: &[u8],
) -> Result<FileMetrics> {
    let display = path.to_string_lossy().into_owned();
    let ast = Ast::parse(Source::new(grammar, code).with_name(Some(display.clone())))
        .with_context(|| format!("parsing {display}"))?;
    let unit = ast
        .metrics(MetricsOptions::default())
        .with_context(|| format!("measuring {display}"))?;

    let mut functions = Vec::new();
    collect_functions(&unit, &mut Vec::new(), &mut functions);
    let facts = imports::facts(language, ast.as_tree_sitter(), code);
    let uses = locality::uses(language, ast.as_tree_sitter(), code);
    locality::annotate(&uses, &facts, &mut functions);
    let m = &unit.metrics;
    Ok(FileMetrics {
        path: display,
        language,
        bytes: code.len() as u64,
        lines: lines(m),
        lexical_tokens: m.tokens.tokens_sum(),
        cyclomatic: functions.iter().map(|f| f.cyclomatic).sum(),
        cognitive: functions.iter().map(|f| f.cognitive).sum(),
        functions,
        facts,
    })
}

fn lines(m: &CodeMetrics) -> Lines {
    Lines {
        sloc: m.loc.sloc(),
        ploc: m.loc.ploc(),
        lloc: m.loc.lloc(),
        cloc: m.loc.cloc(),
        blank: m.loc.blank(),
    }
}

/// Walk the space tree, recording every function with its enclosing names.
fn collect_functions<'a>(
    space: &'a FuncSpace,
    scope: &mut Vec<&'a str>,
    out: &mut Vec<FunctionMetrics>,
) {
    let named = space.kind != SpaceKind::Unit;
    let name = space.name.as_deref().unwrap_or("<anonymous>");
    if named {
        scope.push(name);
    }
    if space.kind == SpaceKind::Function {
        let m = &space.metrics;
        out.push(FunctionMetrics {
            name: scope.join("."),
            start_line: space.start_line,
            end_line: space.end_line,
            lines: lines(m),
            lexical_tokens: m.tokens.tokens_sum(),
            params: m.nargs.own_args(),
            cyclomatic: m.cyclomatic.cyclomatic(),
            cognitive: m.cognitive.cognitive(),
            imported_names: 0,
            local_names: 0,
            external_ratio: None,
            definition_span: None,
        });
    }
    for child in &space.spaces {
        collect_functions(child, scope, out);
    }
    if named {
        scope.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(path: &str, code: &str) -> FileMetrics {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        measure_source(Path::new(path), language, grammar, code.as_bytes()).unwrap()
    }

    fn names(f: &FileMetrics) -> Vec<&str> {
        f.functions.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn python_functions_and_methods() {
        let f = measure(
            "m.py",
            "def top(a, b):\n    if a:\n        return b\n    return a\n\nclass C:\n    def method(self, x):\n        return x\n",
        );
        assert_eq!(f.language, Language::Python);
        assert_eq!(names(&f), ["top", "C.method"]);
        let top = &f.functions[0];
        assert_eq!(top.params, 2);
        assert_eq!(top.cyclomatic, 2);
        assert_eq!((top.start_line, top.end_line), (1, 4));
        assert!(f.lexical_tokens > top.lexical_tokens);
    }

    #[test]
    fn typescript_functions() {
        let f = measure(
            "m.ts",
            "export function add(a: number, b: number): number {\n  return a + b;\n}\nclass K { run(x: string) { if (x) { return 1; } return 0; } }\n",
        );
        assert_eq!(names(&f), ["add", "K.run"]);
        assert_eq!(f.functions[0].params, 2);
        assert_eq!(f.functions[1].cyclomatic, 2);
    }

    #[test]
    fn rust_functions_in_impls() {
        let f = measure(
            "m.rs",
            "fn free(a: u8) -> u8 { a }\nstruct S;\nimpl S {\n    fn m(&self, x: u8) -> u8 { if x > 0 { 1 } else { 0 } }\n}\n",
        );
        assert_eq!(names(&f), ["free", "S.m"]);
        assert_eq!(f.functions[1].cyclomatic, 2);
    }

    #[test]
    fn go_functions_and_methods() {
        let f = measure(
            "m.go",
            "package m\n\nfunc Add(a, b int) int {\n\treturn a + b\n}\n\ntype T struct{}\n\nfunc (t T) Run(x int) int {\n\tif x > 0 {\n\t\treturn 1\n\t}\n\treturn 0\n}\n",
        );
        assert_eq!(f.functions.len(), 2);
        assert_eq!(f.functions[0].params, 2);
        assert_eq!(f.functions[1].cyclomatic, 2);
    }

    #[test]
    fn file_totals_add_up() {
        let f = measure(
            "m.py",
            "def a():\n    pass\n\ndef b(x):\n    if x:\n        pass\n",
        );
        assert_eq!(f.cyclomatic, 1 + 2);
        assert_eq!(f.lines.sloc, 6);
        assert_eq!(f.bytes, 52);
    }
}
