//! What each file imports and declares, read from its syntax tree.
//!
//! Shaped after ast-metrics' `LangAdapter.Imports` (internal/engine/treesitter/lang_adapter.go):
//! each language turns its import syntax into language-neutral [`Import`]s, and a resolver
//! (see [`crate::resolve`]) later maps them to files.

use big_code_analysis::tree_sitter::{Node, Tree};
use serde::Serialize;

use crate::lang::Language;

mod go;
mod python;
mod rust;
mod typescript;

pub(crate) use rust::MODULE_DIR;

/// How a file refers to another unit of code.
#[derive(serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportKind {
    /// It reads items from it (`use`, `import`, `from … import`).
    Use,
    /// It makes it part of the program (Rust's `mod x;`). Not a reading dependency: a parent
    /// module doesn't need its children to be understood, but a file no `mod` declares isn't
    /// compiled at all.
    Declare,
}

/// One imported path, split into the module and the item taken from it.
#[derive(serde::Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Import {
    /// The module path as written, e.g. `crate::proto` or `std::collections`.
    pub module: String,
    /// The item taken from the module (`Body` in `use crate::proto::Body`); empty when the
    /// whole module is meant; `*` for TypeScript's `export * from`, which re-exports every
    /// name.
    pub name: String,
    pub kind: ImportKind,
    /// A file the import names directly, relative to the importing file's directory (Rust's
    /// `#[path = "…"]` on a `mod`). Resolvers use it instead of the module path.
    pub file: Option<String>,
    /// The name the import introduces into the file (`B` for `use a::B`, `c` for `import a.b
    /// as c`, `fmt` for Go's `import "fmt"`), if any.
    pub binds: Option<String>,
    /// Written in code (`other_crate::module::f()`) rather than in an import: when it resolves
    /// to nothing, it isn't an unresolved import (it may name an item of the file's own).
    pub in_code: bool,
    /// A `mod` behind a `cfg` that a plain test build never turns on (`#[cfg(kani)]`): the
    /// predicate as written. Its file is compiled only when that configuration is set.
    pub only_under: Option<String>,
    /// A `mod` compiled only into its crate's own tests (`#[cfg(test)] mod tests;`).
    pub test_only: bool,
}

impl Import {
    /// A use of `name` from `module` (`name` empty for the whole module).
    pub fn uses(module: impl Into<String>, name: impl Into<String>) -> Self {
        Import {
            module: module.into(),
            name: name.into(),
            kind: ImportKind::Use,
            file: None,
            binds: None,
            in_code: false,
            only_under: None,
            test_only: false,
        }
    }

    /// A declaration of `module` as one of the file's modules (Rust's `mod x;`).
    pub fn declares(module: impl Into<String>) -> Self {
        Import {
            kind: ImportKind::Declare,
            ..Import::uses(module, "")
        }
    }

    /// The same import, introducing `binds` into the file.
    pub fn binding(self, binds: Option<String>) -> Self {
        Import { binds, ..self }
    }

    /// The same import, written in code rather than in an import.
    pub fn written_in_code(self) -> Self {
        Import {
            in_code: true,
            ..self
        }
    }

    /// The same import, compiled only under the configuration `cfg` (see `only_under`).
    pub fn gated(self, only_under: Option<String>) -> Self {
        Import { only_under, ..self }
    }

    /// The same import, a `mod` compiled only into its crate's tests when `test_only`.
    pub fn for_tests(self, test_only: bool) -> Self {
        Import { test_only, ..self }
    }

    /// The same import, naming `file` directly.
    pub fn in_file(self, file: Option<String>) -> Self {
        Import { file, ..self }
    }
}

/// A name a file declares at its top level, and the line it is declared on (1-based).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    pub name: String,
    pub line: usize,
}

impl Declared {
    pub fn new(name: impl Into<String>, line: usize) -> Self {
        Declared {
            name: name.into(),
            line,
        }
    }

    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }
}

/// What a file brings in and what it defines at its top level.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct FileFacts {
    pub imports: Vec<Import>,
    /// Names of the items the file declares at its top level (types, traits, functions…). A
    /// resolver uses them to tell an item a file defines from one it re-exports.
    pub declared: Vec<Declared>,
    /// The build never includes the file (Go's `//go:build ignore`): it is no package's.
    pub excluded: bool,
    /// Binaries of its own crate the file runs (Rust's `CARGO_BIN_EXE_<name>`): a test that
    /// runs a binary tests the binary's code without importing it.
    pub runs: Vec<String>,
    /// It includes code a build script generates (`include!(concat!(env!("OUT_DIR"), …))`),
    /// which may declare its modules: Rust only.
    pub includes_generated: bool,
    /// Files whose contents it embeds (Rust's `include_str!`, `include_bytes!`, `include!` of a
    /// literal path), relative to its own directory: a change to one changes this file's
    /// build, and so what its tests see.
    pub included: Vec<String>,
    /// It has `impl` blocks at its top level: their methods and trait impls are reachable
    /// through the types they're for, without naming this file (Rust only).
    pub has_impls: bool,
    /// Names it imports and passes on (TypeScript's `export { X }`, `export … from`, and the
    /// base of an exported `class Y extends X`): a wrapper's test exercises what they name.
    pub reexports: Vec<String>,
    /// Names it exports from somewhere else (TypeScript's `export { a as b }` and
    /// `export … from`), so a resolver can follow an import of the name to its definition.
    pub exports: Vec<Exported>,
    /// The names it declares that other files may use (its interface): Rust's `pub` items,
    /// TypeScript's and JavaScript's exported declarations, Python's top-level names without a
    /// leading `_`, Go's capitalised names.
    pub exported: Vec<String>,
    /// Key-like string literals and particular numbers it holds (`crate::literals`), to find
    /// files tied by a literal rather than an import. Never written out.
    pub literals: Vec<String>,
    /// Names its code uses (`crate::locality::uses`, inline tests left out) that it doesn't
    /// declare itself: what an agent would grep for to find their definitions. Not written
    /// out.
    pub used: Vec<String>,
    /// Names of the mutable globals it defines (`crate::hazards::global_names`). Not written
    /// out.
    pub globals: Vec<String>,
}

/// A name a file exports that is defined elsewhere: `export { local as name }` (an imported
/// binding) or `export { local as name } from "from"`. `local` is empty for a whole module
/// (`export * as name from`) and `*` for `export * from`, which exports every name but
/// `default`.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Exported {
    pub name: String,
    pub local: String,
    pub from: Option<String>,
}

/// Read a file's imports and declarations from its parsed tree.
pub fn facts(language: Language, tree: &Tree, code: &[u8]) -> FileFacts {
    let mut pass = ImportPass::new(language, tree, code);
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish()
}

/// The pass that reads a file's facts, for the combined walk (see [`crate::passes`]):
/// [`ImportPass::new`] reads its top-level items, the walk the rest, and
/// [`ImportPass::finish`] gives the facts.
pub enum ImportPass<'a> {
    Rust(rust::Pass<'a>),
    Python(python::Pass<'a>),
    TypeScript(typescript::Pass<'a>),
    Go(go::Pass<'a>),
}

impl<'a> ImportPass<'a> {
    pub fn new(language: Language, tree: &Tree, code: &'a [u8]) -> Self {
        match language {
            Language::Rust => ImportPass::Rust(rust::Pass::new(tree, code)),
            Language::Python => ImportPass::Python(python::Pass::new(tree, code)),
            Language::TypeScript | Language::JavaScript => {
                ImportPass::TypeScript(typescript::Pass::new(tree, code))
            }
            Language::Go => ImportPass::Go(go::Pass::new(tree, code)),
        }
    }

    /// The names the file exports, known before the walk.
    pub fn exported(&self) -> &[String] {
        match self {
            ImportPass::Rust(p) => p.exported(),
            ImportPass::Python(p) => p.exported(),
            ImportPass::TypeScript(p) => p.exported(),
            ImportPass::Go(p) => p.exported(),
        }
    }

    pub fn finish(self) -> FileFacts {
        match self {
            ImportPass::Rust(p) => p.finish(),
            ImportPass::Python(p) => p.finish(),
            ImportPass::TypeScript(p) => p.finish(),
            ImportPass::Go(p) => p.finish(),
        }
    }
}

impl<'t> crate::passes::Visitor<'t> for ImportPass<'_> {
    fn enter(&mut self, at: &crate::passes::At<'t>) -> bool {
        match self {
            ImportPass::Rust(p) => p.enter(at),
            ImportPass::Python(p) => p.enter(at),
            ImportPass::TypeScript(p) => p.enter(at),
            ImportPass::Go(p) => p.enter(at),
        }
    }
}

/// Pushes `node`'s named children onto `stack` in reverse, so they are popped in source order.
/// Walks them with a cursor: `named_child(i)` scans from the first child on every call, which
/// is quadratic on a node with tens of thousands of children (a large generated file).
fn push_children<'t>(node: Node<'t>, stack: &mut Vec<Node<'t>>) {
    let start = stack.len();
    let mut cursor = node.walk();
    stack.extend(node.named_children(&mut cursor));
    stack[start..].reverse();
}

#[cfg(test)]
mod tests {
    use super::*;
    use big_code_analysis::tree_sitter::Parser;

    /// The facts of `code` as a file named `name`, read by the extractor for its language.
    fn facts_of(name: &str, code: &str) -> FileFacts {
        let (language, grammar) = Language::of(std::path::Path::new(name)).unwrap();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        facts(language, &tree, code.as_bytes())
    }

    #[test]
    fn each_language_goes_to_its_own_extractor() {
        let cases = [
            (
                "a.rs",
                "use crate::b::C;\nmod d;\n",
                vec![
                    Import::uses("crate::b", "C").binding(Some("C".into())),
                    Import::declares("self::d").binding(Some("d".into())),
                ],
            ),
            (
                "a.py",
                "from b import c\n",
                vec![Import::uses("b", "c").binding(Some("c".into()))],
            ),
            (
                "a.ts",
                "import { c } from './b';\n",
                vec![Import::uses("./b", "c").binding(Some("c".into()))],
            ),
            (
                "a.go",
                "package a\nimport \"fmt\"\n",
                vec![Import::uses("fmt", "").binding(Some("fmt".into()))],
            ),
        ];
        for (name, code, want) in cases {
            let mut got = facts_of(name, code).imports;
            got.sort_by(|x, y| x.module.cmp(&y.module));
            assert_eq!(got, want, "{name}");
        }
    }

    #[test]
    fn constructors_fill_the_defaults() {
        let i = Import::declares("self::x").in_file(Some("x_impl.rs".into()));
        assert_eq!(i.kind, ImportKind::Declare);
        assert_eq!((i.name.as_str(), i.binds), ("", None));
        assert_eq!(i.file.as_deref(), Some("x_impl.rs"));
    }
}
