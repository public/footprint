//! Mark and sweep over the project's definitions (note 34).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ignore::gitignore::Gitignore;

use super::{
    Confidence, Dead, Def, Facts, Form, Kind as DefKind, TestOnly, UnusedApi, UnusedApiPattern, Use,
};
use crate::lang::Language;
use crate::measure::FileMetrics;

/// Whether a project (per language) is a library, whose API is a root, or an application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Library,
    Application,
}

/// What `footprint.toml`'s `[dead]` says.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// More roots: `path::name` (a definition of that name in the files the path matches) or a
    /// path alone (every definition of the files). The path is in gitignore syntax
    /// (`crate::globs`), from the repository's root; of the entries for a definition, the last
    /// that matches wins, so a `!` one takes roots back.
    pub roots: Vec<String>,
    /// `"library"` or `"application"`: instead of what fp infers.
    pub kind: Option<String>,
}

impl Config {
    /// Rejects what `find` would otherwise ignore: a `kind` that is neither word, a `roots`
    /// entry whose glob doesn't parse. The error names the key.
    pub fn check(&self) -> anyhow::Result<()> {
        if let Some(k) = &self.kind
            && !matches!(k.as_str(), "library" | "application")
        {
            anyhow::bail!(
                "footprint.toml [dead] kind = {k:?}: expected \"library\" or \"application\""
            );
        }
        self.compiled_roots()?;
        Ok(())
    }

    fn compiled_roots(&self) -> anyhow::Result<Roots> {
        const SETTING: &str = "footprint.toml [dead] roots";
        let entries: Vec<(&str, Option<&str>)> = self
            .roots
            .iter()
            .map(|r| match r.split_once("::") {
                Some((path, name)) => (path, Some(name)),
                None => (r.as_str(), None),
            })
            .collect();
        // The lines that speak of a definition called `name`, in the order written.
        let set = |name: Option<&str>| {
            let lines: Vec<&str> = entries
                .iter()
                .filter(|(_, n)| n.is_none() || *n == name)
                .map(|(path, _)| *path)
                .collect();
            crate::globs::compile(&lines, SETTING)
        };
        let mut named = HashMap::new();
        for name in entries.iter().filter_map(|(_, n)| *n) {
            if !named.contains_key(name) {
                named.insert(name.to_owned(), set(Some(name))?);
            }
        }
        Ok(Roots {
            any: set(None)?,
            named,
        })
    }
}

/// `[dead] roots`, compiled: the paths whose definitions are roots, for each name the entries
/// give and for every other name.
struct Roots {
    any: Gitignore,
    named: HashMap<String, Gitignore>,
}

impl Roots {
    /// Whether the definition `name` of the file at `path` (from the repository's root) is one.
    fn holds(&self, path: &str, name: &str) -> bool {
        crate::globs::matches(self.named.get(name).unwrap_or(&self.any), path)
    }
}

/// What is known about the project outside its files: the metadata at its root.
#[derive(Clone, Debug, Default)]
pub struct Packaging {
    /// Python: a `pyproject.toml`, `setup.py` or `setup.cfg` that describes a distribution.
    pub python_distribution: bool,
    /// Python: it lists console scripts.
    pub python_scripts: bool,
    /// Python: the names the packaging files give as entry points (`pkg.mod:Class.method` gives
    /// `Class` and `method`): by name, as everything here, so roots wherever they are defined.
    pub python_entries: HashSet<String>,
    /// The scripts with a Python shebang and no extension (note 34): entry points.
    pub scripts: super::scripts::Scripts,
    /// What `[dead] roots` counts from: the repository `dir` is in, or `dir`.
    pub base: crate::globs::Base,
    /// The top of the tree Cargo.toml files are read in for the build scripts (note 34): the
    /// repository's root, or the measured directory outside one; manifests are looked for from a
    /// file's directory up to it. Without it a file named `build.rs` is the script of its
    /// directory.
    pub root: Option<PathBuf>,
    /// The tops of the run's other roots (`fp REPO PLAIN`): each root's repository, else the
    /// directory itself, as `root` is for the first.
    pub other_roots: Vec<PathBuf>,
    /// TypeScript: package.json names at least one entry point (`main`, `exports`, `types`,
    /// `bin`).
    pub ts_package: bool,
    /// TypeScript: the entry files named by package.json, from the repository root.
    pub ts_entries: HashSet<String>,
}

impl Packaging {
    /// Reads the metadata files in `dir` (and its parent when `dir` is itself a package).
    pub fn read(dir: &Path) -> Packaging {
        Self::read_with(dir, None)
    }

    /// Reads them in `dir` as `read` does, with the base and project root of another packaging
    /// (a parent's metadata read in a scratch tree, whose paths are relative to the project).
    pub fn read_with(dir: &Path, at: Option<(&crate::globs::Base, &Path)>) -> Packaging {
        let mut p = Packaging {
            base: at.map(|(b, _)| b.clone()).unwrap_or_else(|| {
                crate::globs::Base::new(
                    crate::history::repo_of(dir).as_deref(),
                    &[dir.to_path_buf()],
                )
            }),
            root: Some(
                crate::history::repo_of(dir).unwrap_or_else(|| crate::history::spelled(dir)),
            ),
            ..Packaging::default()
        };
        let mut dirs: Vec<PathBuf> = vec![dir.to_path_buf()];
        if dir.join("__init__.py").exists()
            && let Some(up) = dir.parent()
        {
            dirs.push(up.to_path_buf());
        }
        for d in dirs {
            if let Ok(t) = std::fs::read_to_string(d.join("pyproject.toml")) {
                if t.contains("[project]") || t.contains("[tool.poetry]") {
                    p.python_distribution = true;
                }
                if t.contains("[project.scripts]") || t.contains("[tool.poetry.scripts]") {
                    p.python_scripts = true;
                }
                if let Ok(v) = t.parse::<toml::Table>() {
                    for key in [
                        &["project", "scripts"][..],
                        &["project", "gui-scripts"],
                        &["tool", "poetry", "scripts"],
                    ] {
                        if let Some(t) = table_at(&v, key) {
                            for val in t.values() {
                                if let Some(s) = val.as_str() {
                                    entry_names(s, false, &mut p.python_entries);
                                }
                            }
                        }
                    }
                    for key in [
                        &["project", "entry-points"][..],
                        &["tool", "poetry", "plugins"],
                    ] {
                        for group in table_at(&v, key).into_iter().flat_map(|t| t.values()) {
                            for val in group.as_table().into_iter().flat_map(|t| t.values()) {
                                if let Some(s) = val.as_str() {
                                    entry_names(s, false, &mut p.python_entries);
                                }
                            }
                        }
                    }
                }
            }
            for f in ["setup.py", "setup.cfg"] {
                if let Ok(t) = std::fs::read_to_string(d.join(f)) {
                    p.python_distribution = true;
                    if t.contains("console_scripts") || t.contains("entry_points") {
                        p.python_scripts = true;
                    }
                    // `name = module:attr` on a line of setup.cfg's entry points, or inside a
                    // quoted string of setup.py.
                    if f == "setup.py" {
                        setup_py_entries(t.as_bytes(), &mut p.python_entries);
                    } else {
                        // setup.cfg: `name = module:attr` lines of the entry-point sections.
                        let mut in_entries = false;
                        for line in t.lines() {
                            let l = line.trim();
                            if l.starts_with('[') {
                                in_entries = l.contains("entry_points");
                            } else if in_entries {
                                entry_names(l, true, &mut p.python_entries);
                            }
                        }
                    }
                }
            }
            if let Ok(t) = std::fs::read_to_string(d.join("package.json"))
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
            {
                let prefix = match at {
                    Some((_, root)) => p.base.relative(root).unwrap_or_default(),
                    None => p.base.relative(&d).unwrap_or_default(),
                };
                let mut entries = Vec::new();
                let mut present = false;
                let strings = |v: &serde_json::Value, out: &mut Vec<String>| match v {
                    serde_json::Value::String(s) => out.push(s.clone()),
                    serde_json::Value::Array(a) => {
                        for x in a {
                            collect_json_strings(x, out);
                        }
                    }
                    serde_json::Value::Object(o) => {
                        for x in o.values() {
                            collect_json_strings(x, out);
                        }
                    }
                    _ => {}
                };
                for key in ["main", "exports", "types", "bin"] {
                    if let Some(v) = v.get(key) {
                        present = true;
                        strings(v, &mut entries);
                    }
                }
                if present {
                    p.ts_package = true;
                }
                for e in entries {
                    let e = e.trim();
                    if e.is_empty() || e.starts_with('/') {
                        continue;
                    }
                    let e = e.trim_start_matches("./");
                    let full = if prefix.is_empty() {
                        e.to_owned()
                    } else {
                        format!("{prefix}/{e}")
                    };
                    p.ts_entries.insert(norm(&full));
                }
            }
        }
        p
    }
}

fn collect_json_strings(v: &serde_json::Value, out: &mut Vec<String>) {
    match v {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(a) => {
            for x in a {
                collect_json_strings(x, out);
            }
        }
        serde_json::Value::Object(o) => {
            for x in o.values() {
                collect_json_strings(x, out);
            }
        }
        _ => {}
    }
}

fn table_at<'a>(v: &'a toml::Table, key: &[&str]) -> Option<&'a toml::Table> {
    let mut t = v;
    for k in key {
        t = t.get(*k)?.as_table()?;
    }
    Some(t)
}

/// setup.py: the strings of the `entry_points=` argument of a call (and of what a name in it is
/// assigned elsewhere in the file), as `name = module:attr` lines. Anything else in the file
/// (`description="a = b:c"`) is not an entry point.
fn setup_py_entries(code: &[u8], out: &mut HashSet<String>) {
    use big_code_analysis::prelude::*;
    let Ok(ast) = Ast::parse(Source::new(LANG::Python, code)) else {
        return;
    };
    let text = |n: big_code_analysis::tree_sitter::Node<'_>| {
        String::from_utf8_lossy(&code[n.byte_range()]).into_owned()
    };
    // Every node, once.
    let mut all = Vec::new();
    let mut todo = vec![ast.as_tree_sitter().root_node()];
    while let Some(n) = todo.pop() {
        all.push(n);
        let mut cur = n.walk();
        todo.extend(n.children(&mut cur));
    }
    // The strings and the names inside a subtree.
    let collect = |root: big_code_analysis::tree_sitter::Node<'_>,
                   strings: &mut Vec<String>,
                   names: &mut Vec<String>| {
        let mut todo = vec![root];
        while let Some(n) = todo.pop() {
            match n.kind() {
                "string_content" => strings.push(text(n)),
                "identifier" => names.push(text(n)),
                _ => {}
            }
            let mut cur = n.walk();
            todo.extend(n.children(&mut cur));
        }
    };
    let mut strings = Vec::new();
    let mut pending = Vec::new();
    for n in &all {
        if n.kind() == "keyword_argument"
            && n.child_by_field_name("name")
                .is_some_and(|k| text(k) == "entry_points")
            && let Some(v) = n.child_by_field_name("value")
        {
            collect(v, &mut strings, &mut pending);
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(name) = pending.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        for n in &all {
            if n.kind() == "assignment"
                && n.child_by_field_name("left")
                    .is_some_and(|l| text(l) == name)
                && let Some(r) = n.child_by_field_name("right")
            {
                collect(r, &mut strings, &mut pending);
            }
        }
    }
    for s in strings {
        for line in s.lines() {
            entry_names(line.trim(), true, out);
        }
    }
}

/// The names of an entry point written `name = module:attr [extras]` (or just `module:attr`):
/// each part of the dotted `attr`.
fn entry_names(text: &str, with_key: bool, out: &mut HashSet<String>) {
    let target = if with_key {
        // `name = module:attr`: a key of one word (a script's name), then the target.
        let Some((key, t)) = text.split_once('=') else {
            return;
        };
        let key = key.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return;
        }
        t
    } else {
        text
    };
    let target = target.split('[').next().unwrap_or("").trim();
    let Some((module, attr)) = target.split_once(':') else {
        return;
    };
    let dotted = |s: &str| {
        !s.is_empty()
            && s.split('.').all(|p| {
                !p.is_empty()
                    && !p.starts_with(|c: char| c.is_ascii_digit())
                    && p.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
    };
    if dotted(module.trim()) && dotted(attr.trim()) {
        out.extend(attr.trim().split('.').map(str::to_owned));
    }
}

/// The name of a definition and where it is: a global index over the files' definitions.
type Gid = usize;

struct World<'a> {
    files: &'a [&'a FileMetrics],
    /// (file, def) of each global index.
    at: Vec<(usize, usize)>,
    first: Vec<usize>,
    by_name: HashMap<(Language, &'a str), Vec<Gid>>,
    /// Definitions reached together with the definition of a name (trait impls).
    with_type: HashMap<(Language, &'a str), Vec<Gid>>,
}

impl World<'_> {
    fn def(&self, g: Gid) -> &Def {
        let (f, d) = self.at[g];
        &self.files[f].dead_facts.as_ref().expect("facts").defs[d]
    }
    fn facts(&self, f: usize) -> &Facts {
        self.files[f].dead_facts.as_ref().expect("facts")
    }
    fn language(&self, g: Gid) -> Language {
        self.files[self.at[g].0].language.family()
    }
}

fn lang_of(f: &FileMetrics) -> Language {
    f.language.family()
}

/// The Rust crate structure: for each file, whether it is reached from a `lib.rs` through `pub
/// mod`s only (`public`), reached from one at all (`lib`), or from a binary's root.
#[derive(Clone, Copy, Default)]
struct Crate {
    lib_public: bool,
    lib: bool,
    bin: bool,
    /// A root of its own that is never a library or binary of the project's API: `build.rs`,
    /// benches and examples.
    side: bool,
}

fn rust_crates(files: &[&FileMetrics]) -> Vec<Crate> {
    let index: HashMap<String, usize> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| lang_of(f) == Language::Rust)
        .map(|(i, f)| (norm(&f.path), i))
        .collect();
    let mut out = vec![Crate::default(); files.len()];
    let mut stack: Vec<(usize, bool, bool)> = Vec::new(); // (file, public, from lib)
    for (i, f) in files.iter().enumerate() {
        if lang_of(f) != Language::Rust {
            continue;
        }
        let p = norm(&f.path);
        let name = p.rsplit('/').next().unwrap_or("");
        let in_dir = |d: &str| p.contains(&format!("/{d}/")) || p.starts_with(&format!("{d}/"));
        if name == "lib.rs" {
            stack.push((i, true, true));
        } else if name == "main.rs" || (in_dir("bin") && p.ends_with(".rs")) {
            stack.push((i, true, false));
        } else if name == "build.rs" || in_dir("benches") || in_dir("examples") {
            out[i].side = true;
        }
    }
    while let Some((i, public, lib)) = stack.pop() {
        let seen = if lib { out[i].lib } else { out[i].bin };
        let better = lib && public && !out[i].lib_public;
        if seen && !better {
            continue;
        }
        if lib {
            out[i].lib = true;
            out[i].lib_public |= public;
        } else {
            out[i].bin = true;
        }
        let Some(facts) = files[i].dead_facts.as_ref() else {
            continue;
        };
        let p = norm(&files[i].path);
        let (dir, stem) = match p.rsplit_once('/') {
            Some((d, f)) => (d.to_owned(), f.trim_end_matches(".rs").to_owned()),
            None => (String::new(), p.trim_end_matches(".rs").to_owned()),
        };
        let base = if matches!(stem.as_str(), "lib" | "main" | "mod") {
            dir
        } else if dir.is_empty() {
            stem
        } else {
            format!("{dir}/{stem}")
        };
        for (m, is_pub) in &facts.mods {
            for cand in [
                join(&base, &format!("{m}.rs")),
                join(&base, &format!("{m}/mod.rs")),
            ] {
                if let Some(&c) = index.get(&cand) {
                    stack.push((c, public && *is_pub, lib));
                }
            }
        }
    }
    out
}

fn join(dir: &str, f: &str) -> String {
    if dir.is_empty() {
        f.to_owned()
    } else {
        format!("{dir}/{f}")
    }
}

fn norm(p: &str) -> String {
    p.trim_start_matches("./").replace('\\', "/")
}

/// The package roots: the `__init__.py` files nearest to the top of the measured tree. Only
/// their `__all__` narrows the API.
fn python_roots(files: &[&FileMetrics]) -> Vec<usize> {
    let is_init = |f: &FileMetrics| {
        lang_of(f) == Language::Python
            && f.dead_facts.is_some()
            && norm(&f.path).rsplit('/').next() == Some("__init__.py")
    };
    let inits: HashSet<String> = files
        .iter()
        .filter(|f| is_init(f))
        .map(|f| norm(&f.path).to_string())
        .collect();
    // A package root: an `__init__.py` whose directory's parent has none, that isn't test code.
    files
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            is_init(f) && !f.is_test && {
                let p = norm(&f.path);
                let dir = p.rsplit_once('/').map_or("", |(d, _)| d);
                let parent = dir.rsplit_once('/').map_or("", |(d, _)| d);
                let up = if parent.is_empty() {
                    "__init__.py".to_string()
                } else {
                    format!("{parent}/__init__.py")
                };
                // A file at the top has no parent to ask: it is a root.
                dir.is_empty() || !inits.contains(&up)
            }
        })
        .map(|(i, _)| i)
        .collect()
}

/// Python: the kind of the project.
fn python_kind(files: &[&FileMetrics], pack: &Packaging) -> Kind {
    let py: Vec<&FileMetrics> = files
        .iter()
        .copied()
        .filter(|f| lang_of(f) == Language::Python && f.dead_facts.is_some())
        .collect();
    let entry = pack.python_scripts
        || py.iter().any(|f| {
            !f.is_test
                && (f.path.ends_with("__main__.py")
                    || f.dead_facts.as_ref().is_some_and(|d| d.main_guard))
        });
    if entry {
        return Kind::Application;
    }
    let all = python_roots(files).iter().any(|&i| {
        files[i]
            .dead_facts
            .as_ref()
            .is_some_and(|d| d.all_names.is_some())
    });
    if all || pack.python_distribution {
        Kind::Library
    } else {
        Kind::Application
    }
}

/// How reached definitions are found: the same walk for both sweeps.
struct Marks {
    marked: Vec<bool>,
    queue: Vec<Gid>,
    /// The (language, name, form) already followed in this sweep: what following marks depends
    /// on nothing else.
    done: HashSet<(Language, super::Name, Form)>,
}

impl Marks {
    fn mark(&mut self, g: Gid) {
        if !self.marked[g] {
            self.marked[g] = true;
            self.queue.push(g);
        }
    }
}

/// Whether Python is read as a library, and each Rust file by its path (see [`kinds`]).
pub type Kinds = (bool, std::collections::BTreeMap<String, bool>);

/// Whether the sweep reads each part of the project as a library (its public items are roots)
/// rather than an application: Python as a whole, Rust crate by crate (by each Rust file's
/// path). When this differs between two versions of a project, the roots moved.
pub fn kinds(files: &[&FileMetrics], config: &Config, pack: &Packaging) -> Kinds {
    let forced = forced_kind(config);
    let py = forced.unwrap_or_else(|| python_kind(files, pack)) == Kind::Library;
    let crates = rust_crates(files);
    let rust = files
        .iter()
        .enumerate()
        .filter(|(_, f)| lang_of(f) == Language::Rust && f.dead_facts.is_some())
        .map(|(i, f)| {
            (
                f.path.clone(),
                rust_kind(forced, &crates[i]) == Kind::Library,
            )
        })
        .collect();
    (py, rust)
}

/// The kind the configuration forces, if it does.
fn forced_kind(config: &Config) -> Option<Kind> {
    match config.kind.as_deref() {
        Some("library") => Some(Kind::Library),
        Some("application") => Some(Kind::Application),
        _ => None,
    }
}

/// Whether the sweep reads a Rust file's crate as a library: the one rule `find` and `kinds`
/// share.
fn rust_kind(forced: Option<Kind>, krate: &Crate) -> Kind {
    forced.unwrap_or(if krate.lib || (!krate.bin && !krate.side) {
        Kind::Library
    } else {
        Kind::Application
    })
}

/// Finds the dead definitions of the files that have facts, and writes each file's measures.
pub fn find(files: &mut [FileMetrics], config: &Config, pack: &Packaging) {
    find_with_reach(files, config, pack);
}

/// What the sweep found in one file that has facts.
pub struct Swept {
    pub dead: Vec<Dead>,
    pub test_only: Vec<TestOnly>,
    /// Public API items of a Rust or Python library that nothing in the project uses.
    pub unused_api: Vec<UnusedApi>,
    /// The code lines of the dead definitions it counts, and the file's own code lines.
    pub dead_lines: u32,
    pub code_lines: u32,
}

/// `find`, and which definitions the sweep reached: per file, per definition (in the order of
/// its facts), whether it is live, and whether it is live without the tests' help.
pub fn find_with_reach(
    files: &mut [FileMetrics],
    config: &Config,
    pack: &Packaging,
) -> Vec<Vec<(bool, bool)>> {
    let (reach, swept) = {
        let view: Vec<&FileMetrics> = files.iter().collect();
        sweep_with(&view, config, pack, true)
    };
    for (f, swept) in files.iter_mut().zip(swept) {
        let Some(Swept {
            dead,
            test_only: tests,
            unused_api,
            dead_lines: lines,
            code_lines,
        }) = swept
        else {
            continue;
        };
        f.dead_run = true;
        let count = |c: Confidence| dead.iter().filter(|d| d.confidence == c).count() as u64;
        f.dead_definitions = Some(count(Confidence::High) + count(Confidence::Medium));
        f.dead_high = Some(count(Confidence::High));
        f.dead_medium = Some(count(Confidence::Medium));
        f.dead_low = Some(count(Confidence::Low));
        f.test_only_definitions = Some(tests.len() as u64);
        f.unused_api = matches!(f.language.family(), Language::Rust | Language::Python)
            .then_some(unused_api.len() as u64);
        f.unused_api_items = unused_api;
        f.dead_density = Some(if code_lines == 0 {
            0.0
        } else {
            f64::from(lines) / f64::from(code_lines)
        });
        f.dead_code_lines = (lines, code_lines);
        f.dead = dead;
        f.test_only = tests;
        // Nothing after the sweep reads the facts: give their memory back.
        f.dead_facts = None;
    }
    reach
}

/// Per file, per definition, whether it is live and live without tests (see [`find_with_reach`]).
type Reach = Vec<Vec<(bool, bool)>>;

/// A TypeScript module written relative (`./x`, `../y`) in `from`, resolved to one of the
/// project's files in `known` (relative paths): the file itself, with a TypeScript or
/// JavaScript extension, or an `index` file in a directory.
fn ts_relative_target(from: &str, module: &str, known: &HashMap<&str, usize>) -> Option<usize> {
    if !module.starts_with('.') {
        return None;
    }
    let dir = from.rsplit_once('/').map_or("", |(d, _)| d);
    let mut parts: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(module.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let base = parts.join("/");
    if let Some(&i) = known.get(base.as_str()) {
        return Some(i);
    }
    const EXTS: [&str; 9] = [
        ".ts", ".tsx", ".d.ts", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs",
    ];
    let mut stems = vec![base.clone()];
    for ext in [
        ".ts", ".tsx", ".d.ts", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs",
    ] {
        if let Some(stem) = base.strip_suffix(ext) {
            stems.push(stem.to_owned());
            break;
        }
    }
    for stem in &stems {
        for ext in EXTS {
            let p = format!("{stem}{ext}");
            if let Some(&i) = known.get(p.as_str()) {
                return Some(i);
            }
        }
        for ext in EXTS {
            let p = format!("{stem}/index{ext}");
            if let Some(&i) = known.get(p.as_str()) {
                return Some(i);
            }
        }
    }
    None
}

/// The sweep itself, on files it only reads: the reach, and per file with facts what it found.
/// `unused_api` asks for the extra sweep without API roots that fills [`Swept::unused_api`]; the
/// change measures do not need it.
pub fn sweep(
    files: &[&FileMetrics],
    config: &Config,
    pack: &Packaging,
) -> (Reach, Vec<Option<Swept>>) {
    sweep_with(files, config, pack, false)
}

fn sweep_with(
    files: &[&FileMetrics],
    config: &Config,
    pack: &Packaging,
    with_unused_api: bool,
) -> (Reach, Vec<Option<Swept>>) {
    let forced = forced_kind(config);
    let py_kind = forced.unwrap_or_else(|| python_kind(files, pack));
    let ts_kind = forced.unwrap_or(if pack.ts_package {
        Kind::Library
    } else {
        Kind::Application
    });
    let crates = rust_crates(files);
    let rust_kind_of = |i: usize| -> Kind { rust_kind(forced, &crates[i]) };

    // Python's package roots: the directory, the names of its `__all__` (with the originals of
    // what it imports under a name that is listed), and the originals of what it imports under
    // a public name (`from ._core import _run as run`), which are API under their own name.
    struct PyRoot<'a> {
        dir: String,
        all: Option<HashSet<&'a str>>,
        orig: HashSet<&'a str>,
    }
    let py_roots: Vec<PyRoot> = python_roots(files)
        .iter()
        .filter_map(|&i| {
            let d = files[i].dead_facts.as_ref()?;
            let p = norm(&files[i].path);
            let dir = p.rsplit_once('/').map_or("", |(d, _)| d).to_string();
            // An alias the package lists in `__all__` is meant, whatever it is spelled like;
            // without a list, an underscore says it is not.
            let listed = |a: &String| match d.all_names.as_ref() {
                Some(n) => n.iter().any(|x| x == a),
                None => !a.starts_with('_'),
            };
            let orig: HashSet<&str> = d
                .aliases
                .iter()
                .filter(|(a, _)| listed(a))
                .map(|(_, o)| o.as_str())
                .collect();
            let all = d.all_names.as_ref().map(|n| {
                n.iter()
                    .map(String::as_str)
                    .chain(orig.iter().copied())
                    .collect()
            });
            Some(PyRoot { dir, all, orig })
        })
        .collect();
    // The root of the package a file is in: the one whose directory holds it.
    let root_of = |fi: usize| -> Option<&PyRoot> {
        let p = norm(&files[fi].path);
        py_roots.iter().find(|r| {
            r.dir.is_empty()
                || p.strip_prefix(r.dir.as_str())
                    .is_some_and(|x| x.starts_with('/'))
        })
    };
    let pub_use: HashSet<&str> = files
        .iter()
        .filter_map(|f| f.dead_facts.as_ref())
        .flat_map(|d| d.pub_use_names.iter().map(String::as_str))
        .collect();
    // Rust: the files whose pub items a `pub use module::*` of the public API re-exports: the
    // module is found by its name, and its own globs are followed (once each).
    let glob_files: HashSet<usize> = {
        let mut by_module: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            if lang_of(f) != Language::Rust || f.dead_facts.is_none() {
                continue;
            }
            let p = f.path.trim_start_matches("./");
            let mut parts = p.rsplit('/');
            let stem = parts.next().unwrap_or("").trim_end_matches(".rs");
            let module = if matches!(stem, "mod" | "lib" | "main") {
                parts.next().unwrap_or("")
            } else {
                stem
            };
            by_module.entry(module).or_default().push(i);
        }
        let mut seen: HashSet<usize> = HashSet::new();
        let mut todo: Vec<usize> = (0..files.len())
            .filter(|&i| {
                lang_of(files[i]) == Language::Rust
                    && files[i].dead_facts.is_some()
                    && (crates[i].lib_public || (!crates[i].lib && !crates[i].bin))
                    && !crates[i].side
            })
            .collect();
        let mut visited: HashSet<usize> = todo.iter().copied().collect();
        while let Some(i) = todo.pop() {
            let Some(d) = files[i].dead_facts.as_ref() else {
                continue;
            };
            for m in &d.pub_globs {
                for &t in by_module.get(m.as_str()).into_iter().flatten() {
                    seen.insert(t);
                    if visited.insert(t) {
                        todo.push(t);
                    }
                }
            }
        }
        seen
    };
    // What a dotted string can name a part of: the stem of a file, a directory, a class.
    let mut measured: HashSet<String> = HashSet::new();
    let tops: Vec<PathBuf> = pack
        .root
        .iter()
        .chain(&pack.other_roots)
        .map(|r| {
            r.canonicalize()
                .unwrap_or_else(|_| crate::globs::absolute(r))
        })
        .collect();
    let mut dirs: HashMap<PathBuf, PathBuf> = HashMap::new();
    for f in files.iter().filter(|f| f.dead_facts.is_some()) {
        let path = Path::new(&f.path);
        if lang_of(f) == Language::Python {
            measured.extend(path.file_stem().and_then(|s| s.to_str()).map(str::to_owned));
            // Only the directories below the project's top count (its repository's root, else
            // the root measured; the top's own name and what lies above it don't), so that
            // the answer is the same whatever directory fp is started in and however the path
            // is spelled.
            // The nearest top that holds the file decides, whichever root is named first.
            // Links are followed (directories once each), so that a root named through a link
            // and the same place named plainly give the same answer.
            let real = |p: &Path| {
                p.canonicalize()
                    .unwrap_or_else(|_| crate::globs::absolute(p))
            };
            let abs = match (path.parent(), path.file_name()) {
                (Some(dir), Some(name)) => dirs
                    .entry(dir.to_path_buf())
                    .or_insert_with(|| real(dir))
                    .join(name),
                _ => real(path),
            };
            let within = tops
                .iter()
                .filter_map(|r| abs.strip_prefix(r).ok())
                .min_by_key(|rest| rest.components().count())
                .map(Path::to_path_buf)
                .or_else(|| pack.base.relative(path).map(PathBuf::from))
                .unwrap_or_default();
            measured.extend(
                within
                    .parent()
                    .into_iter()
                    .flat_map(|p| p.components().filter_map(|c| c.as_os_str().to_str()))
                    .map(str::to_owned),
            );
        }
        if lang_of(f) == Language::Python
            && let Some(d) = f.dead_facts.as_ref()
        {
            measured.extend(
                d.defs
                    .iter()
                    .filter(|x| x.kind == DefKind::Class)
                    .map(|x| x.name.clone()),
            );
        }
    }
    // Whole-name strings count for every language. A dotted path names its last part only for
    // Python items, and only from Python files: the rule is Python's, and another language's
    // answers are those of a string that must be the whole name.
    let known = &measured;
    let strings: HashSet<&str> = files
        .iter()
        .filter_map(|f| f.dead_facts.as_ref())
        .flat_map(|d| d.strings.iter().map(String::as_str))
        .chain(pack.scripts.strings.iter().map(String::as_str))
        .collect();
    let dotted_names: HashSet<&str> = files
        .iter()
        .filter(|f| lang_of(f) == Language::Python)
        .filter_map(|f| f.dead_facts.as_ref())
        .flat_map(|d| {
            d.dotted
                .iter()
                .filter(|(prev, _)| known.contains(prev.as_str()))
                .map(|(_, last)| last.as_str())
        })
        .collect();
    // `check` rejects a `[dead]` that doesn't compile before anything is measured.
    let roots = config.compiled_roots().ok();
    let from_base: Vec<Option<String>> = files
        .iter()
        .map(|f| pack.base.relative(Path::new(&f.path)))
        .collect();

    // The world.
    let mut at = Vec::new();
    let mut first = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        first.push(at.len());
        if let Some(d) = &f.dead_facts {
            for di in 0..d.defs.len() {
                at.push((fi, di));
            }
        }
    }
    let world = {
        let mut w = World {
            files,
            at,
            first,
            by_name: HashMap::new(),
            with_type: HashMap::new(),
        };
        let n = w.at.len();
        for g in 0..n {
            let (f, d) = w.at[g];
            let facts = files[f].dead_facts.as_ref().expect("facts");
            let def = &facts.defs[d];
            let l = lang_of(files[f]);
            w.by_name.entry((l, def.name.as_str())).or_default().push(g);
            if let Some(t) = &def.with_type
                && !t.is_empty()
            {
                w.with_type.entry((l, t.as_str())).or_default().push(g);
            }
        }
        w
    };
    let n = world.at.len();

    let mut alias_of: HashMap<(Language, &str), Vec<&str>> = HashMap::new();
    for f in files.iter() {
        if let Some(d) = f.dead_facts.as_ref() {
            for (a, o) in &d.aliases {
                alias_of
                    .entry((lang_of(f), a.as_str()))
                    .or_default()
                    .push(o.as_str());
            }
        }
    }
    for (a, o) in &pack.scripts.aliases {
        alias_of
            .entry((Language::Python, a.as_str()))
            .or_default()
            .push(o.as_str());
    }
    // TypeScript default imports: a local name bound to the default export's declared name
    // in the file a relative module names.
    let has_ts = files.iter().any(|f| lang_of(f) == Language::TypeScript);
    let mut ts_files: HashMap<&str, usize> = HashMap::new();
    let ts_path: Vec<String> = if has_ts {
        (0..files.len())
            .map(|fi| {
                from_base[fi]
                    .as_deref()
                    .map(norm)
                    .unwrap_or_else(|| norm(&files[fi].path))
            })
            .collect()
    } else {
        Vec::new()
    };
    if has_ts {
        for (fi, key) in ts_path.iter().enumerate() {
            if lang_of(files[fi]) == Language::TypeScript {
                ts_files.entry(key.as_str()).or_insert(fi);
            }
        }
        for (fi, f) in files.iter().enumerate() {
            let Some(d) = f.dead_facts.as_ref() else {
                continue;
            };
            if lang_of(f) != Language::TypeScript {
                continue;
            }
            for (local, module) in &d.ts_default_imports {
                let Some(tfi) = ts_relative_target(&ts_path[fi], module, &ts_files) else {
                    continue;
                };
                let Some(target) = files[tfi].dead_facts.as_ref() else {
                    continue;
                };
                if let Some(name) = target.ts_default_export.as_deref() {
                    alias_of
                        .entry((Language::TypeScript, local.as_str()))
                        .or_default()
                        .push(name);
                }
            }
        }
    }

    // Python modules and packages of the project: their module paths, files, top-level classes
    // and the names their imports bind (with module paths, across relative imports).
    let py_module: Vec<Option<String>> = (0..files.len())
        .map(|fi| {
            let f = files[fi];
            if lang_of(f) != Language::Python || f.dead_facts.is_none() {
                return None;
            }
            let raw = from_base[fi]
                .as_deref()
                .map(norm)
                .unwrap_or_else(|| norm(&f.path));
            let stripped = raw.strip_suffix(".py")?;
            let mut parts: Vec<&str> = stripped
                .split('/')
                .filter(|part| !part.is_empty())
                .collect();
            if parts.last() == Some(&"__init__") {
                parts.pop();
            }
            Some(parts.join("."))
        })
        .collect();
    let py_package: Vec<Option<String>> = (0..files.len())
        .map(|fi| {
            let module = py_module[fi].as_deref()?;
            let is_init = norm(&files[fi].path).ends_with("__init__.py");
            if is_init {
                Some(module.to_owned())
            } else {
                Some(module.rsplit_once('.').map_or("", |(p, _)| p).to_owned())
            }
        })
        .collect();
    let mut module_files: HashMap<String, Vec<usize>> = HashMap::new();
    for (fi, module) in py_module.iter().enumerate() {
        if let Some(m) = module {
            module_files.entry(m.clone()).or_default().push(fi);
        }
    }
    let join_module = |base: &str, part: &str| -> String {
        if base.is_empty() {
            part.to_owned()
        } else if part.is_empty() {
            base.to_owned()
        } else {
            format!("{base}.{part}")
        }
    };
    #[derive(Clone)]
    struct BoundImport {
        module: Option<String>,
        name: Option<String>,
    }
    let file_bindings: Vec<Vec<(String, BoundImport)>> = (0..files.len())
        .map(|fi| {
            let Some(facts) = files[fi].dead_facts.as_ref() else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for (local, module, name, level) in &facts.py_imports {
                let resolved = if *level == 0 {
                    Some(module.clone())
                } else {
                    let Some(package) = py_package[fi].as_deref() else {
                        continue;
                    };
                    let mut parts: Vec<&str> =
                        package.split('.').filter(|part| !part.is_empty()).collect();
                    let up = usize::from(level.saturating_sub(1));
                    if up > parts.len() {
                        None
                    } else {
                        parts.truncate(parts.len() - up);
                        let base = parts.join(".");
                        Some(if module.is_empty() {
                            base
                        } else {
                            join_module(&base, module)
                        })
                    }
                };
                out.push((
                    local.clone(),
                    BoundImport {
                        module: resolved,
                        name: name.clone(),
                    },
                ));
            }
            out
        })
        .collect();
    let mut top_classes: HashMap<(usize, &str), Vec<Gid>> = HashMap::new();
    for g in 0..n {
        let d = world.def(g);
        if d.kind == DefKind::Class && world.language(g) == Language::Python && d.owner.is_none() {
            let fi = world.at[g].0;
            top_classes
                .entry((fi, d.name.as_str()))
                .or_default()
                .push(g);
        }
    }
    let resolve_class = |module: &str, name: &str| -> Vec<Gid> {
        let mut out = Vec::new();
        let mut seen: HashSet<(usize, String)> = HashSet::new();
        let mut stack: Vec<(usize, String)> = Vec::new();
        for &fi in module_files.get(module).into_iter().flatten() {
            stack.push((fi, name.to_owned()));
        }
        while let Some((fi, want)) = stack.pop() {
            if !seen.insert((fi, want.clone())) {
                continue;
            }
            if let Some(gs) = top_classes.get(&(fi, want.as_str())) {
                for &g in gs {
                    if !out.contains(&g) {
                        out.push(g);
                    }
                }
                continue;
            }
            for (local, bound) in &file_bindings[fi] {
                if local != &want {
                    continue;
                }
                let (Some(target), Some(target_module)) = (&bound.name, &bound.module) else {
                    continue;
                };
                for &tfi in module_files.get(target_module).into_iter().flatten() {
                    stack.push((tfi, target.clone()));
                }
            }
        }
        out
    };
    let resolve_bare = |fi: usize, local: &str| -> (Vec<Gid>, bool, bool) {
        let mut found = Vec::new();
        let mut has_binding = false;
        let mut outside = false;
        for (name, bound) in &file_bindings[fi] {
            if name != local {
                continue;
            }
            has_binding = true;
            let classes = match (&bound.name, &bound.module) {
                (Some(target), Some(module)) => resolve_class(module, target),
                _ => Vec::new(),
            };
            if classes.is_empty() {
                outside = true;
            } else {
                for g in classes {
                    if !found.contains(&g) {
                        found.push(g);
                    }
                }
            }
        }
        (found, has_binding, outside)
    };
    let resolve_dotted = |fi: usize, path: &str| -> Vec<Gid> {
        let parts: Vec<&str> = path.split('.').collect();
        if parts.len() < 2 {
            return Vec::new();
        }
        let first = parts[0];
        let class_name = parts[parts.len() - 1];
        let middle = &parts[1..parts.len() - 1];
        let mut out = Vec::new();
        for (local, bound) in &file_bindings[fi] {
            if local != first {
                continue;
            }
            let Some(base) = &bound.module else {
                continue;
            };
            let mut module = base.clone();
            if let Some(imported) = &bound.name {
                module = join_module(&module, imported);
            }
            for segment in middle {
                module = join_module(&module, segment);
            }
            for g in resolve_class(&module, class_name) {
                if !out.contains(&g) {
                    out.push(g);
                }
            }
        }
        out
    };

    // The names a Python class's bases stand for: each bare base as written, always, and
    // besides it what the class's own file renames to it (`import ... as`, `from ... import X as
    // Y`, every branch of an `if` or a `try`), or what the project's aliases name by name. A
    // dotted base is resolved through the file's imports to a project module or package that
    // defines the class; if it doesn't, it stays outside and names no project class. A name the
    // file defines as a class at its top level stands for itself and nothing else. Every rule
    // that goes by a base's name asks these.
    let mut closure: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut base_names: Vec<Vec<&str>> = vec![Vec::new(); n];
    // Per file: what it renames to each name, and the classes it defines at its top level.
    type Names<'a> = (HashMap<&'a str, Vec<&'a str>>, HashSet<&'a str>);
    let mut file_names: HashMap<usize, Names> = HashMap::new();
    for (g, slot) in base_names.iter_mut().enumerate() {
        let d = world.def(g);
        if d.kind != DefKind::Class || world.language(g) != Language::Python {
            continue;
        }
        let fi = world.at[g].0;
        let (renames, tops) = file_names.entry(fi).or_insert_with(|| {
            let mut m: HashMap<&str, Vec<&str>> = HashMap::new();
            for (a, o) in &world.facts(fi).aliases {
                m.entry(a.as_str()).or_default().push(o.as_str());
            }
            let tops = (world.facts(fi).defs.iter())
                .filter(|x| x.owner.is_none() && x.kind == DefKind::Class)
                .map(|x| x.name.as_str())
                .collect();
            (m, tops)
        });
        let mut names: Vec<&str> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for base in &d.bases {
            if base.dotted {
                for x in resolve_dotted(fi, &base.path) {
                    let name = world.def(x).name.as_str();
                    if seen.insert(name) {
                        names.push(name);
                    }
                }
                continue;
            }
            let b = base.last.as_str();
            if seen.insert(b) {
                names.push(b);
            }
            let roots: Vec<&str> = match renames.get(b) {
                Some(v) => v.clone(),
                None if tops.contains(b) => continue,
                None => vec![b],
            };
            for r in roots {
                let all = closure.entry(r).or_insert_with(|| {
                    let mut list = vec![r];
                    let mut set: HashSet<&str> = HashSet::from([r]);
                    let mut i = 0;
                    while i < list.len() {
                        for &o in alias_of
                            .get(&(Language::Python, list[i]))
                            .into_iter()
                            .flatten()
                        {
                            if set.insert(o) {
                                list.push(o);
                            }
                        }
                        i += 1;
                    }
                    // Only a project class's name can be looked up by a rule.
                    list.retain(|&x| {
                        (world.by_name.get(&(Language::Python, x)))
                            .is_some_and(|v| v.iter().any(|&g| world.def(g).kind == DefKind::Class))
                    });
                    list
                });
                for &x in all.iter() {
                    if seen.insert(x) {
                        names.push(x);
                    }
                }
            }
            for x in resolve_bare(fi, b).0 {
                let name = world.def(x).name.as_str();
                if seen.insert(name) {
                    names.push(name);
                }
            }
        }
        *slot = names;
    }
    // Python classes that something outside can subclass or call into: a base the project
    // doesn't define, or a project class that has one. A dotted base is project only when its
    // import and project module resolve to a project class; a bare imported base is project
    // only when its import resolves to one. `object` is not an outside base.
    let mut extensible: Vec<bool> = vec![false; n];
    for (g, ext) in extensible.iter_mut().enumerate() {
        let d = world.def(g);
        if d.kind != DefKind::Class || world.language(g) != Language::Python {
            continue;
        }
        let fi = world.at[g].0;
        for base in &d.bases {
            if base.last == "object" && !base.dotted {
                continue;
            }
            if base.dotted {
                if resolve_dotted(fi, &base.path).is_empty() {
                    *ext = true;
                    break;
                }
                continue;
            }
            let (found, has_binding, outside) = resolve_bare(fi, &base.last);
            if has_binding {
                if outside || found.is_empty() {
                    *ext = true;
                    break;
                }
                continue;
            }
            let project = world
                .by_name
                .get(&(Language::Python, base.last.as_str()))
                .is_some_and(|v| v.iter().any(|&x| world.def(x).kind == DefKind::Class));
            if !project {
                *ext = true;
                break;
            }
        }
    }
    loop {
        let mut changed = false;
        for g in 0..n {
            if extensible[g] || world.def(g).kind != DefKind::Class {
                continue;
            }
            if world.language(g) != Language::Python {
                continue;
            }
            let inherits = base_names[g].iter().any(|b| {
                world.by_name.get(&(Language::Python, *b)).is_some_and(|v| {
                    v.iter()
                        .any(|&x| world.def(x).kind == DefKind::Class && extensible[x])
                })
            });
            if inherits {
                extensible[g] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // Python classes whose `__init_subclass__` runs for each class derived from them: their own,
    // and one a project base has. A class derived from one that is reached is reached (the
    // hook registers it). Bases the project doesn't define say nothing here.
    let mut hooked: Vec<bool> = (0..n)
        .map(|g| {
            let (fi, di) = world.at[g];
            world.def(g).kind == DefKind::Class
                && world.language(g) == Language::Python
                && world.facts(fi).defs.iter().any(|m| {
                    m.owner == Some(di as u32)
                        && m.kind == DefKind::Method
                        && m.name == "__init_subclass__"
                })
        })
        .collect();
    loop {
        let mut changed = false;
        for g in 0..n {
            if hooked[g] || world.def(g).kind != DefKind::Class {
                continue;
            }
            if world.language(g) != Language::Python {
                continue;
            }
            let inherits = base_names[g].iter().any(|b| {
                world
                    .by_name
                    .get(&(Language::Python, *b))
                    .is_some_and(|v| v.iter().any(|&x| hooked[x]))
            });
            if inherits {
                hooked[g] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // The classes derived from a hooked class, by its name.
    let mut derived: HashMap<&str, Vec<Gid>> = HashMap::new();
    for (g, names) in base_names.iter().enumerate() {
        for &b in names {
            derived.entry(b).or_default().push(g);
        }
    }

    // API: roots of a library (and of an application, the names of its `__all__`).
    let owner_g = |g: Gid| {
        world
            .def(g)
            .owner
            .map(|o| world.first[world.at[g].0] + o as usize)
    };
    // Python classes that are test cases: a base named `TestCase` (or the async one, also
    // under another name), or a project class that is one (what is inside one is test code too).
    let mut test_class = vec![false; n];
    loop {
        let mut changed = false;
        for g in 0..n {
            let d = world.def(g);
            if test_class[g] || d.kind != DefKind::Class || world.language(g) != Language::Python {
                continue;
            }
            // A base may be imported under another name: follow the aliases.
            let is = d.bases.iter().any(|base| {
                let b = base.last.as_str();
                let mut seen = vec![b];
                let mut i = 0;
                while i < seen.len() {
                    for &o in alias_of
                        .get(&(Language::Python, seen[i]))
                        .into_iter()
                        .flatten()
                    {
                        if !seen.contains(&o) {
                            seen.push(o);
                        }
                    }
                    i += 1;
                }
                seen.iter().any(|&b| {
                    matches!(b, "TestCase" | "IsolatedAsyncioTestCase")
                        || world
                            .by_name
                            .get(&(Language::Python, b))
                            .is_some_and(|v| v.iter().any(|&x| test_class[x]))
                })
            });
            if is {
                test_class[g] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let is_test_def = |g: Gid| {
        let (f, _) = world.at[g];
        if files[f].is_test || world.def(g).test {
            return true;
        }
        // The class, and what is inside it, at any depth.
        let mut at = Some(g);
        while let Some(x) = at {
            if test_class[x] {
                return true;
            }
            at = owner_g(x);
        }
        false
    };
    // TypeScript: the entry files package.json names, the names they export, and what a
    // wildcard `export * from` brings in.
    let mut ts_api_names: HashSet<String> = HashSet::new();
    if has_ts {
        let mut ts_api_queue: Vec<usize> = Vec::new();
        for fi in 0..files.len() {
            let f = &files[fi];
            if lang_of(f) != Language::TypeScript || f.dead_facts.is_none() {
                continue;
            }
            let Some(path) = from_base[fi].as_deref().map(norm) else {
                continue;
            };
            if pack.ts_entries.contains(&path) {
                ts_api_queue.push(fi);
            }
        }
        let mut ts_api_seen: HashSet<usize> = HashSet::new();
        while let Some(fi) = ts_api_queue.pop() {
            if !ts_api_seen.insert(fi) {
                continue;
            }
            let facts = world.facts(fi);
            ts_api_names.extend(facts.exported_names.iter().cloned());
            ts_api_names.extend(
                facts
                    .defs
                    .iter()
                    .filter(|d| d.owner.is_none() && d.public)
                    .map(|d| d.name.clone()),
            );
            for module in &facts.ts_export_stars {
                if let Some(tfi) = ts_relative_target(&ts_path[fi], module, &ts_files) {
                    ts_api_queue.push(tfi);
                }
            }
        }
    }
    let api = |g: Gid| -> bool {
        let (fi, _) = world.at[g];
        let d = world.def(g);
        let f = &files[fi];
        match lang_of(f) {
            Language::Python => {
                let root = root_of(fi);
                let narrowed = root.and_then(|r| r.all.as_ref());
                // Names a module lists in its own `__all__`, or the root of its package, are
                // meant to be used.
                let in_all = d.owner.is_none()
                    && (world
                        .facts(fi)
                        .all_names
                        .as_ref()
                        .is_some_and(|a| a.iter().any(|x| x == &d.name))
                        || narrowed.is_some_and(|set| set.contains(d.name.as_str()))
                        || (py_kind == Kind::Library
                            && root.is_some_and(|r| r.orig.contains(d.name.as_str()))));
                if in_all {
                    return true;
                }
                if py_kind != Kind::Library {
                    return false;
                }
                match d.owner {
                    None => match narrowed {
                        Some(_) => false,
                        None => d.public,
                    },
                    Some(_) => {
                        // A public member of an exported class.
                        d.public
                            && !d.dunder
                            && owner_g(g).is_some_and(|o| {
                                world.def(o).owner.is_none()
                                    && match narrowed {
                                        Some(set) => set.contains(world.def(o).name.as_str()),
                                        // Exported under another name counts.
                                        None => {
                                            world.def(o).public
                                                || root.is_some_and(|r| {
                                                    r.orig.contains(world.def(o).name.as_str())
                                                })
                                        }
                                    }
                            })
                    }
                }
            }
            Language::Rust => {
                if rust_kind_of(fi) != Kind::Library || !d.public {
                    return false;
                }
                let c = crates[fi];
                if c.side {
                    return false;
                }
                c.lib_public
                    || glob_files.contains(&fi)
                    || pub_use.contains(d.name.as_str())
                    // A public item of an `impl` of a type the crate re-exports.
                    || d.impl_of.as_deref().is_some_and(|t| pub_use.contains(t))
                    || (!c.lib && !c.bin)
            }
            Language::TypeScript => {
                if ts_kind != Kind::Library || !d.public {
                    return false;
                }
                if d.owner.is_none() {
                    return ts_api_names.contains(d.name.as_str());
                }
                owner_g(g).is_some_and(|o| {
                    let od = world.def(o);
                    od.owner.is_none()
                        && od.kind == DefKind::Class
                        && od.public
                        && ts_api_names.contains(od.name.as_str())
                })
            }
            Language::Go => {
                if forced == Some(Kind::Application) {
                    return false;
                }
                let path = from_base[fi]
                    .as_deref()
                    .map(norm)
                    .unwrap_or_else(|| norm(&f.path));
                if path.split('/').any(|c| c == "internal") {
                    return false;
                }
                world.facts(fi).go_package.as_deref() != Some("main") && d.public
            }
            _ => false,
        }
    };

    let configured_root = |g: Gid| -> bool {
        let (fi, _) = world.at[g];
        roots.as_ref().is_some_and(|r| {
            from_base[fi]
                .as_deref()
                .is_some_and(|p| r.holds(p, &world.def(g).name))
        })
    };
    let side_file = |g: Gid| {
        let (fi, _) = world.at[g];
        lang_of(files[fi]) == Language::Rust && crates[fi].side
    };
    // A trait implemented for a type the project doesn't define (`String`, `io::Error`, a type
    // parameter) is reached from outside: its items are roots.
    let foreign_type = |d: &Def| -> bool {
        d.with_type.as_deref().is_some_and(|t| {
            t.is_empty()
                || !world
                    .by_name
                    .get(&(Language::Rust, t))
                    .is_some_and(|v| v.iter().any(|&x| world.def(x).kind == DefKind::Class))
        })
    };
    // Python files nothing imports and that are no program (no main guard): a tool outside
    // reads their module-level names (Sphinx's `conf.py`, a PyInstaller hook, a server's
    // configuration). A module counts as imported when any import names it by its last name, so
    // an unrelated module of the same name hides it: that errs toward reporting.
    let imported: HashSet<&str> = files
        .iter()
        .filter_map(|f| f.dead_facts.as_ref())
        .flat_map(|d| d.imports.iter().map(String::as_str))
        .chain(pack.scripts.imports.iter().map(String::as_str))
        .collect();
    let read_from_outside = |fi: usize| -> bool {
        let f = &files[fi];
        let Some(facts) = f.dead_facts.as_ref() else {
            return false;
        };
        let p = norm(&f.path);
        let stem = p.rsplit('/').next().unwrap_or("").trim_end_matches(".py");
        lang_of(f) == Language::Python
            && !facts.main_guard
            && stem != "__init__"
            && !imported.contains(stem)
    };
    let root = |g: Gid, with_api: bool| -> bool {
        let d = world.def(g);
        d.hook
            || d.entry
            || (d.kind == DefKind::Constant
                && d.owner.is_none()
                && world.language(g) == Language::Python
                && read_from_outside(world.at[g].0))
            || (world.language(g) == Language::Python && pack.python_entries.contains(&d.name))
            || foreign_type(d)
            || (with_api && api(g))
            || configured_root(g)
            || side_file(g)
    };

    // Build scripts: the names a crate's script writes as code are used in that crate.
    let script_uses: Vec<Gid> = {
        let mut packages =
            super::build_script::Packages::new(pack.root.as_deref(), &pack.other_roots);
        let mut found = Vec::new();
        for f in files.iter() {
            let Some(d) = f.dead_facts.as_ref() else {
                continue;
            };
            if lang_of(f) != Language::Rust || d.build_names.is_empty() || f.is_test {
                continue;
            }
            if let Some(pdir) = packages.script_of(&f.path) {
                found.push((pdir, d.build_names.as_slice()));
            }
        }
        let mut credited = Vec::new();
        for (pdir, names) in found {
            for name in names {
                for &t in world
                    .by_name
                    .get(&(Language::Rust, name.as_str()))
                    .into_iter()
                    .flatten()
                {
                    if packages.in_package(&files[world.at[t].0].path, &pdir) {
                        credited.push(t);
                    }
                }
            }
        }
        credited
    };
    let sweep = |with_tests: bool, with_api: bool| -> Vec<bool> {
        let mut m = Marks {
            marked: vec![false; n],
            queue: Vec::new(),
            done: HashSet::new(),
        };
        let link_name = |m: &mut Marks, name: &str, form: Form, lang: Language| {
            let Some(targets) = world.by_name.get(&(lang, name)) else {
                return;
            };
            for &t in targets {
                let kind = world.def(t).kind;
                let ok = match (lang, form) {
                    (_, Form::Path | Form::Macro) => true,
                    (_, Form::Bare) => kind != DefKind::Method,
                    (Language::Python, Form::Member) => true,
                    (_, Form::Member) => kind == DefKind::Method,
                };
                if ok {
                    m.mark(t);
                }
            }
        };
        let link = |m: &mut Marks, u: &Use, lang: Language| {
            if !m.done.insert((lang, u.name, u.form)) {
                return;
            }
            // A use of an alias, in whatever file the alias is written, is a use of what it
            // names; chains of any length.
            if !alias_of.contains_key(&(lang, &*u.name)) {
                link_name(m, &u.name, u.form, lang);
                return;
            }
            let mut seen = vec![&*u.name];
            let mut i = 0;
            while i < seen.len() {
                if let Some(v) = alias_of.get(&(lang, seen[i])) {
                    for &o in v {
                        if !seen.contains(&o) {
                            seen.push(o);
                        }
                    }
                }
                i += 1;
            }
            for name in seen {
                link_name(m, name, u.form, lang);
            }
        };
        for f in files.iter() {
            let Some(facts) = f.dead_facts.as_ref() else {
                continue;
            };
            if f.is_test && !with_tests {
                continue;
            }
            for u in &facts.module_uses {
                link(&mut m, u, lang_of(f));
            }
        }
        for u in &pack.scripts.uses {
            link(&mut m, u, Language::Python);
        }
        for &g in &script_uses {
            if !is_test_def(g) {
                m.mark(g);
            }
        }
        for g in 0..n {
            let test = is_test_def(g);
            if test {
                if with_tests {
                    m.mark(g);
                }
            } else if root(g, with_api) {
                m.mark(g);
            }
        }
        // The project classes whose methods a reached subclass with an outside base reaches.
        let mut from_outside = vec![false; n];
        while let Some(g) = m.queue.pop() {
            let d = world.def(g);
            let lang = world.language(g);
            for u in &d.uses {
                link(&mut m, u, lang);
            }
            // A trait is in use when one of its methods is called: the call needs it in scope.
            if lang == Language::Rust
                && let Some(o) = owner_g(g)
                && world.def(o).kind == DefKind::Class
            {
                m.mark(o);
            }
            if d.kind == DefKind::Class {
                if let Some(v) = world.with_type.get(&(lang, d.name.as_str())) {
                    for &t in v {
                        m.mark(t);
                    }
                }
                // A class with an `__init_subclass__` hook reaches the classes derived from it.
                if hooked[g]
                    && let Some(v) = derived.get(d.name.as_str())
                {
                    for &t in v {
                        if with_tests || !is_test_def(t) {
                            m.mark(t);
                        }
                    }
                }
                // A reached class with a base outside the project (directly or through project
                // bases) is called into by that base: the methods of the project bases it
                // derives from, at any depth, are reached as its own are. A base seen once.
                if extensible[g] {
                    let mut up = vec![g];
                    while let Some(c) = up.pop() {
                        for &b in &base_names[c] {
                            for &x in world
                                .by_name
                                .get(&(Language::Python, b))
                                .into_iter()
                                .flatten()
                            {
                                if world.def(x).kind != DefKind::Class
                                    || from_outside[x]
                                    || (!with_tests && is_test_def(x))
                                {
                                    continue;
                                }
                                from_outside[x] = true;
                                m.mark(x);
                                let (xi, xd) = world.at[x];
                                for (j, other) in world.facts(xi).defs.iter().enumerate() {
                                    if other.owner == Some(xd as u32)
                                        && other.kind == DefKind::Method
                                    {
                                        m.mark(world.first[xi] + j);
                                    }
                                }
                                up.push(x);
                            }
                        }
                    }
                }
                // A class's dunder methods, and all the methods of one something outside can
                // subclass, are reached with it.
                let (fi, di) = world.at[g];
                let facts = world.facts(fi);
                for (j, other) in facts.defs.iter().enumerate() {
                    if other.owner == Some(di as u32)
                        && other.kind == DefKind::Method
                        && (other.dunder || extensible[g])
                    {
                        m.mark(world.first[fi] + j);
                    }
                }
            }
        }
        m.marked
    };
    let live = sweep(true, true);
    let live_without_tests = sweep(false, true);

    let mut unused_api: Vec<Vec<UnusedApi>> = vec![Vec::new(); files.len()];
    if with_unused_api {
        let live_without_api = sweep(true, false);
        // Public API items of Rust and Python libraries that this last sweep without the API
        // roots does not reach: nothing in the project uses them. Only the outermost of a
        // dead owner (and of a dead type or trait) is listed, as in `dead`.
        let used_without_api = |lang: Language, name: &str| {
            world
                .by_name
                .get(&(lang, name))
                .is_some_and(|v| v.iter().any(|&x| live_without_api[x]))
        };
        for g in 0..n {
            if !live[g] || live_without_api[g] || !api(g) || is_test_def(g) {
                continue;
            }
            let d = world.def(g);
            let mut inside_dead = false;
            let mut o = owner_g(g);
            while let Some(x) = o {
                if !live_without_api[x] {
                    inside_dead = true;
                    break;
                }
                o = owner_g(x);
            }
            if inside_dead {
                continue;
            }
            let lang = world.language(g);
            if let Some(t) = d
                .impl_of
                .as_deref()
                .or(d.with_type.as_deref())
                .filter(|t| !t.is_empty())
                && let Some(v) = world.by_name.get(&(lang, t))
                && v.iter().all(|&x| !live_without_api[x])
            {
                continue;
            }
            let pattern = match d.kind {
                DefKind::Function | DefKind::Method => {
                    let with = format!("{}_with", d.name);
                    (d.code_lines <= 6
                        && d.uses.iter().any(|u| u.name.as_str() == with)
                        && used_without_api(lang, &with))
                    .then_some(UnusedApiPattern::WithVariant)
                }
                DefKind::Constant => {
                    let mut twins = vec![format!("{}_MS", d.name)];
                    if let Some(base) = d.name.strip_suffix("_SECS") {
                        twins.push(format!("{base}_MS"));
                    }
                    twins
                        .iter()
                        .any(|x| used_without_api(lang, x))
                        .then_some(UnusedApiPattern::DocsTwin)
                }
                _ => None,
            };
            let (fi, _) = world.at[g];
            unused_api[fi].push(UnusedApi {
                name: d.name.clone(),
                line: d.start,
                end_line: d.end,
                kind: d.kind,
                pattern,
            });
        }
        for list in &mut unused_api {
            list.sort_by_key(|d| (d.line, d.name.clone()));
        }
    }

    let reach: Vec<Vec<(bool, bool)>> = (0..files.len())
        .map(|fi| {
            let end = world.first.get(fi + 1).copied().unwrap_or(n);
            (world.first[fi]..end)
                .map(|g| (live[g], live_without_tests[g]))
                .collect()
        })
        .collect();

    // The names live code uses, whatever they were linked to.
    let mut used_names: HashSet<(Language, &str)> = HashSet::new();
    for f in files.iter() {
        if let Some(facts) = f.dead_facts.as_ref() {
            let l = lang_of(f);
            used_names.extend(facts.module_uses.iter().map(|u| (l, &*u.name)));
        }
    }
    used_names.extend(
        pack.scripts
            .uses
            .iter()
            .map(|u| (Language::Python, &*u.name)),
    );
    for g in (0..n).filter(|&g| live[g]) {
        let l = world.language(g);
        used_names.extend(world.def(g).uses.iter().map(|u| (l, &*u.name)));
    }
    // A name an alias stands for is used with it.
    let mut pending: Vec<(Language, &str)> = used_names.iter().copied().collect();
    while let Some(key) = pending.pop() {
        for &o in alias_of.get(&key).into_iter().flatten() {
            if used_names.insert((key.0, o)) {
                pending.push((key.0, o));
            }
        }
    }

    // Report.
    // The methods that belong to a dead type: (file, code lines, the type's name).
    let mut parts: Vec<(usize, u32, String)> = Vec::new();
    let mut results: Vec<(Vec<Dead>, Vec<TestOnly>)> = vec![(Vec::new(), Vec::new()); files.len()];
    for g in 0..n {
        let (fi, _) = world.at[g];
        let d = world.def(g);
        let lang = lang_of(files[fi]);
        let lib = match lang {
            Language::Python => py_kind == Kind::Library,
            Language::Rust => rust_kind_of(fi) == Kind::Library,
            Language::TypeScript => ts_kind == Kind::Library,
            Language::Go => {
                forced != Some(Kind::Application)
                    && world.facts(fi).go_package.as_deref() != Some("main")
            }
            _ => false,
        };
        if is_test_def(g) {
            continue;
        }
        let owner_live = |o: Option<Gid>, set: &[bool]| o.is_none_or(|o| set[o]);
        if !live[g] {
            // The outermost only.
            let mut o = owner_g(g);
            let mut inside_dead = false;
            while let Some(x) = o {
                if !live[x] {
                    inside_dead = true;
                    break;
                }
                o = owner_g(x);
            }
            if inside_dead {
                continue;
            }
            // A trait implementation's method, or a trait's, is part of a dead type or trait.
            if let Some(t) = d
                .impl_of
                .as_deref()
                .or(d.with_type.as_deref())
                .filter(|t| !t.is_empty())
                && let Some(v) = world.by_name.get(&(world.language(g), t))
                && v.iter().all(|&x| !live[x])
            {
                parts.push((fi, d.code_lines, t.to_owned()));
                continue;
            }
            let confidence = if strings.contains(d.name.as_str())
                || (world.language(g) == Language::Python && dotted_names.contains(d.name.as_str()))
            {
                Confidence::Low
            } else if (matches!(lang, Language::TypeScript | Language::Go) && d.public)
                || (!lib && d.public)
                || used_names.contains(&(world.language(g), d.name.as_str()))
            {
                Confidence::Medium
            } else {
                Confidence::High
            };
            results[fi].0.push(Dead {
                name: d.name.clone(),
                line: d.start,
                end_line: d.end,
                kind: d.kind,
                confidence,
                allowed: d.allow_dead,
            });
        } else if !live_without_tests[g] && owner_live(owner_g(g), &live_without_tests) {
            results[fi].1.push(TestOnly {
                name: d.name.clone(),
                line: d.start,
                kind: d.kind,
            });
        }
    }
    // Low items are listed but not counted: a name that also appears in a string is mostly live.
    let counted: HashSet<String> = results
        .iter()
        .flat_map(|r| r.0.iter())
        .filter(|d| d.confidence != Confidence::Low)
        .map(|d| d.name.clone())
        .collect();
    let mut swept: Vec<Option<Swept>> = Vec::with_capacity(files.len());
    for (fi, f) in files.iter().enumerate() {
        let Some(facts) = f.dead_facts.as_ref() else {
            swept.push(None);
            continue;
        };
        let (mut dead, mut tests) = std::mem::take(&mut results[fi]);
        dead.sort_by_key(|d| (d.line, d.name.clone()));
        tests.sort_by_key(|d| (d.line, d.name.clone()));
        let lines: u32 = facts
            .defs
            .iter()
            .filter(|d| {
                dead.iter().any(|x| {
                    x.line == d.start
                        && x.name == d.name
                        && x.kind == d.kind
                        && x.confidence != Confidence::Low
                })
            })
            .map(|d| d.code_lines)
            .sum::<u32>()
            + parts
                .iter()
                .filter(|(i, _, t)| *i == fi && counted.contains(t))
                .map(|p| p.1)
                .sum::<u32>();
        swept.push(Some(Swept {
            dead,
            test_only: tests,
            unused_api: std::mem::take(&mut unused_api[fi]),
            dead_lines: lines,
            code_lines: facts.code_lines,
        }));
    }
    (reach, swept)
}
