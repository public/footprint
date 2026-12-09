//! `fp check`: fail when code goes past limits, for CI or an agent's gate before it pushes.

use serde::Serialize;

use crate::graph::Graph;
use crate::measure::FileMetrics;

/// Limits; `None` means no limit.
#[derive(Clone, Debug, Default)]
pub struct Limits {
    pub file_tokens: Option<u64>,
    pub function_tokens: Option<u64>,
    pub cognitive: Option<u64>,
    /// Most branches (cyclomatic complexity) in one function.
    pub branches: Option<u64>,
    pub reach_tokens: Option<u64>,
    pub cycle_size: Option<usize>,
    pub imported_names: Option<usize>,
    /// Apply the limits to test files and test functions too (by default they apply to code).
    pub include_tests: bool,
}

impl Limits {
    /// Whether any limit is set: a check with none would pass whatever the code.
    pub fn any(&self) -> bool {
        self.file_tokens.is_some()
            || self.function_tokens.is_some()
            || self.cognitive.is_some()
            || self.branches.is_some()
            || self.reach_tokens.is_some()
            || self.cycle_size.is_some()
            || self.imported_names.is_some()
    }
}

/// One place past a limit.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Violation {
    pub path: String,
    /// The function's first line, for a function's limit.
    pub line: Option<usize>,
    /// The function, for a function's limit.
    pub function: Option<String>,
    /// The limit's name, as its flag without `--max-`.
    pub limit: &'static str,
    pub value: u64,
    pub max: u64,
}

pub fn check(files: &[FileMetrics], graph: &Graph, limits: &Limits) -> Vec<Violation> {
    let mut out = Vec::new();
    for (id, f) in files.iter().enumerate() {
        let g = &graph.files[id];
        let mut file_limit = |limit: &'static str, value: u64, max: Option<u64>| {
            if let Some(max) = max
                && value > max
            {
                out.push(Violation {
                    path: f.path.clone(),
                    line: None,
                    function: None,
                    limit,
                    value,
                    max,
                });
            }
        };
        let (tokens, reach) = if limits.include_tests {
            (f.lexical_tokens, g.reach_tokens)
        } else {
            (f.code_tokens, g.reach_code_tokens)
        };
        if limits.include_tests || !f.is_test {
            file_limit("file-tokens", tokens, limits.file_tokens);
            file_limit("reach-tokens", reach, limits.reach_tokens);
        }
        // A cycle is reported once, at its first file.
        if graph.cycles.iter().any(|c| c.first() == Some(&id)) {
            file_limit(
                "cycle-size",
                g.cycle_size as u64,
                limits.cycle_size.map(|m| m as u64),
            );
        }
        for func in f
            .functions
            .iter()
            .filter(|g| limits.include_tests || !g.is_test)
        {
            let mut function_limit = |limit: &'static str, value: u64, max: Option<u64>| {
                if let Some(max) = max
                    && value > max
                {
                    out.push(Violation {
                        path: f.path.clone(),
                        line: Some(func.start_line),
                        function: Some(func.name.clone()),
                        limit,
                        value,
                        max,
                    });
                }
            };
            function_limit(
                "function-tokens",
                func.lexical_tokens,
                limits.function_tokens,
            );
            function_limit("cognitive", func.cognitive, limits.cognitive);
            function_limit("branches", func.cyclomatic, limits.branches);
            function_limit(
                "imported-names",
                func.imported_names as u64,
                limits.imported_names.map(|m| m as u64),
            );
        }
    }
    out
}

/// One line per violation, then a count.
pub fn text(violations: &[Violation]) -> String {
    let mut out = String::new();
    for v in violations {
        let place = match (&v.line, &v.function) {
            (Some(line), Some(name)) => format!("{}:{} {}", v.path, line, name),
            _ => v.path.clone(),
        };
        out.push_str(&format!("{place}: {} {} > {}\n", v.limit, v.value, v.max));
    }
    out.push_str(&match violations.len() {
        0 => "within limits\n".to_owned(),
        n => format!("{n} past limits\n"),
    });
    out
}
