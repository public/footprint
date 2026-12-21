//! How deeply a function's blocks nest: the most control blocks (conditionals, loops, match
//! arms' matches, `try`, `with`) open around any point in it. A function or closure inside it
//! starts again from zero, and is measured as a function of its own.
//!
//! Branches (cyclomatic complexity) count the ways through; depth counts how many decisions
//! enclose one another. A flat `match` of twenty arms has many branches and depth 1; three
//! nested `if`s have few branches and depth 3.

use big_code_analysis::tree_sitter::{Node, Tree};

use crate::lang::Language;
use crate::passes::{At, Visitor};

/// Node kinds that open a nested control block, per language.
fn opens_block(language: Language, kind: &str) -> bool {
    match language {
        Language::Rust => matches!(
            kind,
            "if_expression"
                | "match_expression"
                | "for_expression"
                | "while_expression"
                | "loop_expression"
        ),
        Language::Python => matches!(
            kind,
            "if_statement"
                | "for_statement"
                | "while_statement"
                | "try_statement"
                | "with_statement"
                | "match_statement"
        ),
        Language::TypeScript | Language::JavaScript => matches!(
            kind,
            "if_statement"
                | "for_statement"
                | "for_in_statement"
                | "while_statement"
                | "do_statement"
                | "switch_statement"
                | "try_statement"
        ),
        Language::Go => matches!(
            kind,
            "if_statement"
                | "for_statement"
                | "expression_switch_statement"
                | "type_switch_statement"
                | "select_statement"
        ),
    }
}

/// Node kinds that are a function of their own (depth starts again inside).
fn is_function(language: Language, kind: &str) -> bool {
    match language {
        Language::Rust => matches!(kind, "function_item" | "closure_expression"),
        Language::Python => matches!(kind, "function_definition" | "lambda"),
        Language::TypeScript | Language::JavaScript => matches!(
            kind,
            "function_declaration"
                | "function_expression"
                | "function"
                | "arrow_function"
                | "method_definition"
                | "generator_function_declaration"
                | "generator_function"
        ),
        Language::Go => matches!(
            kind,
            "function_declaration" | "method_declaration" | "func_literal"
        ),
    }
}

/// Each control block's first line (1-based) and its depth within the function around it.
pub fn blocks(language: Language, tree: &Tree) -> Vec<(usize, u32)> {
    let mut pass = Blocks::new(language);
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish()
}

/// The pass behind [`blocks`], for the combined walk. An `else if` is a chain, not a deeper
/// block: Rust's and TS's `if` inside an `else`.
pub struct Blocks {
    language: Language,
    out: Vec<(usize, u32)>,
    /// The depth of each node being visited, and so of what is under it.
    depths: Vec<u32>,
}

impl Blocks {
    pub fn new(language: Language) -> Self {
        Blocks {
            language,
            out: Vec::new(),
            depths: Vec::new(),
        }
    }

    pub fn finish(self) -> Vec<(usize, u32)> {
        self.out
    }
}

impl<'t> Visitor<'t> for Blocks {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let node = at.node;
        let kind = node.kind();
        let around = self.depths.last().copied().unwrap_or(0);
        let depth = if is_function(self.language, kind) {
            0
        } else if opens_block(self.language, kind) && !is_else_if(node, at.parent) {
            self.out.push((node.start_position().row + 1, around + 1));
            around + 1
        } else {
            around
        };
        self.depths.push(depth);
        true
    }

    fn wants_exit(&self) -> bool {
        true
    }

    fn exit(&mut self, _node: Node<'t>) {
        self.depths.pop();
    }
}

/// An `if` that is the `else` branch of another `if` (`else if`): the same level.
/// `parent` is the `if`'s parent, passed down: `Node::parent` searches from the root.
fn is_else_if(node: Node, parent: Option<Node>) -> bool {
    let Some(parent) = parent else {
        return false;
    };
    match parent.kind() {
        // Rust: `else_clause` holds the `if_expression`; TS/JS: `else_clause` holds the
        // `if_statement`; Go: the `if_statement`'s `alternative` field is the `if_statement`.
        "else_clause" => true,
        "if_statement" => parent
            .child_by_field_name("alternative")
            .is_some_and(|a| a.id() == node.id()),
        _ => false,
    }
}

/// The deepest block in lines `start..=end` (a function's span), from `blocks`; 0 for none.
pub fn depth_in(blocks: &[(usize, u32)], start: usize, end: usize) -> u32 {
    blocks
        .iter()
        .filter(|(line, _)| (start..=end).contains(line))
        .map(|&(_, d)| d)
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use big_code_analysis::tree_sitter::Parser;

    use super::*;

    fn deepest(path: &str, code: &str) -> u32 {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        depth_in(&blocks(language, &tree), 1, usize::MAX)
    }

    #[test]
    fn rust() {
        let nested =
            "fn f(x: i32) {\n if x > 0 {\n  for i in 0..x {\n   if i > 1 { g(); }\n  }\n }\n}\n";
        assert_eq!(deepest("a.rs", nested), 3);
        let chain =
            "fn f(x: i32) {\n if x > 0 { a() } else if x < 0 { b() } else if x == 1 { c() }\n}\n";
        assert_eq!(deepest("a.rs", chain), 1);
        let flat = "fn f(x: i32) {\n match x {\n  1 => a(),\n  2 => b(),\n  _ => c(),\n }\n}\n";
        assert_eq!(deepest("a.rs", flat), 1);
        // A closure starts again.
        let closure = "fn f(v: Vec<i32>) {\n if true {\n  v.iter().for_each(|x| { if *x > 0 { g(); } });\n }\n}\n";
        assert_eq!(deepest("a.rs", closure), 1);
    }

    #[test]
    fn python() {
        let code = "def f(x):\n    if x:\n        for i in x:\n            with open(i) as h:\n                pass\n    elif x is None:\n        pass\n";
        assert_eq!(deepest("a.py", code), 3);
    }

    #[test]
    fn typescript_and_javascript() {
        let code = "function f(x) {\n  if (x) {\n    for (const i of x) {\n      try { g(i); } catch (e) {}\n    }\n  } else if (y) { h(); }\n}\n";
        assert_eq!(deepest("a.ts", code), 3);
        assert_eq!(deepest("a.js", code), 3);
    }

    #[test]
    fn go() {
        let code = "package m\n\nfunc f(x int) {\n\tif x > 0 {\n\t\tfor i := 0; i < x; i++ {\n\t\t\tswitch i {\n\t\t\tcase 1:\n\t\t\t}\n\t\t}\n\t} else if x < 0 {\n\t}\n}\n";
        assert_eq!(deepest("a.go", code), 3);
    }
}
