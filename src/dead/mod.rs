//! Dead code: definitions that nothing reaches from the roots of the program (note 34).
//!
//! Mark and sweep, not counting: two dead functions that call each other are both dead. A file's
//! definitions and the names each uses are read in the one walk of its tree ([`facts`]); once
//! every file is measured, [`find`] marks what the roots reach across the project ([`sweep`]) and
//! reports the rest per file, by confidence. Python, Rust, TypeScript (including JavaScript) and
//! Go; the other languages leave the measures out (they are missing, not 0).
//!
//! Matching is by name wherever fp does not resolve a use to its definition, and every such
//! case errs toward "not dead": a name used anywhere in live code keeps every definition of that
//! name alive that its form (bare name, member of some receiver, path) may refer to.

pub mod build_script;
pub mod facts;
pub mod scripts;
pub mod sweep;

use serde::Serialize;

pub use sweep::{Config, Kind as ProjectKind, find};

/// What a definition is.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Function,
    Method,
    Class,
    Constant,
    Macro,
}

/// How a name is written where it is used: what it may refer to.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, serde::Deserialize,
)]
pub enum Form {
    /// `f(x)`, `Name`: a function, a class, a constant; never a method.
    Bare,
    /// `x.f`: a member of some receiver (and in Python a module's own name).
    Member,
    /// `a::f`: the end of a path, which may be an associated item.
    Path,
    /// In a macro's tokens: the form is not certain, it may be any.
    Macro,
}

/// A name, interned for the whole run: four bytes, whatever its length. Many uses of few names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(u32);

#[derive(Default)]
struct Interner {
    ids: std::collections::HashMap<&'static str, u32>,
    names: Vec<&'static str>,
}

static NAMES: std::sync::RwLock<Option<Interner>> = std::sync::RwLock::new(None);

impl Name {
    pub fn new(text: &str) -> Name {
        if let Some(i) = NAMES.read().unwrap().as_ref()
            && let Some(&id) = i.ids.get(text)
        {
            return Name(id);
        }
        let mut guard = NAMES.write().unwrap();
        let i = guard.get_or_insert_with(Interner::default);
        if let Some(&id) = i.ids.get(text) {
            return Name(id);
        }
        // Kept for the rest of the run: the names of one project are few.
        let kept: &'static str = Box::leak(text.to_owned().into_boxed_str());
        let id = i.names.len() as u32;
        i.names.push(kept);
        i.ids.insert(kept, id);
        Name(id)
    }

    pub fn as_str(self) -> &'static str {
        NAMES.read().unwrap().as_ref().expect("interned").names[self.0 as usize]
    }
}

// Interned numeric IDs belong to a process, so the cache stores their text instead.
impl Serialize for Name {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for Name {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = <String as serde::Deserialize>::deserialize(deserializer)?;
        Ok(Self::new(&name))
    }
}

impl std::ops::Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

/// A name a definition (or the module's own code) uses.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, serde::Deserialize,
)]
pub struct Use {
    pub name: Name,
    pub form: Form,
}

/// A Python class base as written, before any subscription (`Generic[T]` is `Generic`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct PyBase {
    /// The dotted path of identifiers as written, e.g. `layer.Layer` or `urllib.request.Request`.
    pub path: String,
    /// Its last identifier (`Layer`, `Request`).
    pub last: String,
    /// Whether it was written dotted.
    pub dotted: bool,
}

/// One definition in a file.
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Def {
    pub name: String,
    pub kind: Kind,
    /// The definition around it (a class for a method, a function for a nested function).
    pub owner: Option<u32>,
    /// Its first and last line (1-based), decorators included.
    pub start: u32,
    pub end: u32,
    /// Public by its spelling: a name without a leading underscore (Python), `pub` (Rust).
    pub public: bool,
    /// A decorator or attribute that registers it somewhere (anything not on the list of those
    /// that only change how it is written): a root.
    pub hook: bool,
    /// Rust's `main`: a root.
    pub entry: bool,
    /// In test code: a root, never reported.
    pub test: bool,
    /// Under `allow(dead_code)`: still reported, and left out of the rustc comparison.
    pub allow_dead: bool,
    /// A dunder method (Python), reached when its class is.
    pub dunder: bool,
    /// Reached when the definition of this name is: a trait implementation's methods (the
    /// type's name) and a trait's own methods (the trait's name).
    pub with_type: Option<String>,
    /// The type an `impl` block (inherent or of a trait) around it is for: it belongs to that
    /// type, and is one finding with it when the type is dead.
    pub impl_of: Option<String>,
    /// The bases of a class as written: the whole dotted path, its last name, and whether it
    /// was written dotted (so from another module).
    pub bases: Vec<PyBase>,
    /// What it uses, once each; not what a definition inside it uses.
    pub uses: Vec<Use>,
    /// Its lines that hold code (filled once the file's lines are known).
    pub code_lines: u32,
}

/// What a file's walk found for the sweep.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct Facts {
    pub defs: Vec<Def>,
    /// What the file's own code outside every definition uses: a root.
    pub module_uses: Vec<Use>,
    /// Strings that are one identifier (the whole string): a possible dynamic use.
    pub strings: Vec<String>,
    /// Python: strings that are dotted paths of identifiers, as (the part before the last, the
    /// last): the last names something when the project has a file, a directory or a class by
    /// the part before it.
    pub dotted: Vec<(String, String)>,
    /// Rust, a file with a `main`: the names its string literals use as code (a build script
    /// writes code; see [`build_script`]).
    pub build_names: Vec<String>,
    /// Python's `__all__`, when the file has one.
    pub all_names: Option<Vec<String>>,
    /// Python: the last names of the modules and names its imports bring in (`import a.b`,
    /// `from a import b`: `b`; `a` of `from a import b` too).
    pub imports: Vec<String>,
    /// Python: a module-level `if __name__ == "__main__":`.
    pub main_guard: bool,
    /// Rust: the names a `pub use` brings in or names.
    pub pub_use_names: Vec<String>,
    /// Rust: the modules a `pub use path::*` re-exports (the last name of the path).
    pub pub_globs: Vec<String>,
    /// Rust: the modules it declares as files (`mod x;`), and whether each is `pub`.
    pub mods: Vec<(String, bool)>,
    /// `import x as y` / `use a::x as y`: (alias, original), for the whole project to follow.
    pub aliases: Vec<(String, String)>,
    /// Python imports with their module path: (bound local name, module path, imported name
    /// for `from module import name`, leading dots for a relative import).
    pub py_imports: Vec<(String, String, Option<String>, u8)>,
    /// TypeScript: the names this file exports (declarations, specifiers and their aliases).
    pub exported_names: Vec<String>,
    /// TypeScript: the name a default export declares, when it has one.
    pub ts_default_export: Option<String>,
    /// TypeScript: modules a wildcard `export * from` names, as written.
    pub ts_export_stars: Vec<String>,
    /// TypeScript: default imports: (local name, module as written).
    pub ts_default_imports: Vec<(String, String)>,
    /// Go: the package name written in the file.
    pub go_package: Option<String>,
    /// How many lines of the file hold code (filled once the file's lines are known).
    pub code_lines: u32,
}

/// A definition reported as dead.
#[derive(serde::Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Dead {
    pub name: String,
    pub line: u32,
    pub end_line: u32,
    pub kind: Kind,
    pub confidence: Confidence,
    /// Under `allow(dead_code)`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allowed: bool,
}

/// A public API definition of a Rust or Python library that nothing in the project uses.
#[derive(serde::Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnusedApi {
    pub name: String,
    pub line: u32,
    pub end_line: u32,
    pub kind: Kind,
    /// A common pattern, when the item fits one (see [`UnusedApiPattern`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<UnusedApiPattern>,
}

/// Two simple patterns among unused public API items; reported apart when the item fits.
#[derive(serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnusedApiPattern {
    /// A thin public function or method whose `<name>_with` variant is used in the project.
    WithVariant,
    /// A public constant kept for the docs beside its used `<name>_MS` twin.
    DocsTwin,
}

#[derive(serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

/// A definition that only tests reach.
#[derive(serde::Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TestOnly {
    pub name: String,
    pub line: u32,
    pub kind: Kind,
}
