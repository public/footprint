//! What each file imports and declares, read from its syntax tree.
//!
//! Shaped after ast-metrics' `LangAdapter.Imports` (internal/engine/treesitter/lang_adapter.go):
//! each language turns its import syntax into language-neutral [`Import`]s, and a resolver
//! (see [`crate::resolve`]) later maps them to files.

use big_code_analysis::tree_sitter::Tree;
use serde::Serialize;

use crate::lang::Language;

mod go;
mod python;
mod rust;
mod typescript;

/// How a file refers to another unit of code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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
}

/// A name a file declares at its top level, and the line it is declared on (1-based).
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
}

/// Read a file's imports and declarations from its parsed tree.
pub fn facts(language: Language, tree: &Tree, code: &[u8]) -> FileFacts {
    match language {
        Language::Rust => rust::facts(tree, code),
        Language::Python => python::facts(tree, code),
        Language::TypeScript => typescript::facts(tree, code),
        Language::Go => go::facts(tree, code),
    }
}
