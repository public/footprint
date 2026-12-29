//! Resolve Rust `use` and `mod` paths to files.
//!
//! Ported from ast-metrics (internal/engine/rust/deps/resolver.go and rust/module/module.go;
//! MIT): crate by manifest, module by path, the longest module prefix of a `use` path, and
//! re-exports followed to the file that declares the item. Changes from it:
//!
//! - A file's crate is the nearest directory with a `Cargo.toml` that has a `[package]`, not
//!   the nearest directory named `src` (which, for a checkout under `~/src`, is the wrong one).
//!   `src/bin`, `tests`, `benches` and `examples` hold separate crates, as Cargo has it.
//! - `use foo::Bar` with no anchor is a module in scope, then an item of the file itself
//!   (`use Kind::*`), then a name an earlier `use` brought in, and only on the 2015 edition a
//!   module at the crate root. Otherwise it is an external crate.
//! - `#[path = "…"]` on a `mod` names the file directly.
//! - When several files are one module (a package's `lib.rs` and `main.rs`), an item resolves
//!   to the ones that declare or re-export it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{FileId, Index, ScopedResolver, Target, normalise};
use crate::imports::{Import, ImportKind};
use crate::lang::Language;
use crate::measure::FileMetrics;
use cargo::{Dep, Location, Packages, crate_key};
use modtree::Placed;

mod cargo;
mod modtree;

const STD: &[&str] = &["std", "core", "alloc", "proc_macro", "test"];

/// What a crate name means in a package.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Named {
    /// A crate of the analysed code, by crate key.
    Crate(String),
    /// A crate from elsewhere, by the name the code uses.
    Library(String),
}

pub struct Scoped<'a> {
    files: &'a [FileMetrics],
    modules: Index,
    locations: HashMap<FileId, Location>,
    /// Library crate name (as written in paths) to the crate keys of every package with it,
    /// for names a package uses without declaring them.
    crates: HashMap<String, Vec<String>>,
    /// Per package directory, the crate names it declares: its dependencies and its own
    /// library.
    names: PackageNames,
    /// Crate keys that hold analysed files.
    known: HashSet<String>,
    /// Every Rust file by its normalised path, for `#[path]` declarations.
    by_path: HashMap<PathBuf, FileId>,
    /// Files their `mod` declarations place, rather than their paths.
    placed: Placed,
}

impl<'a> Scoped<'a> {
    pub fn new(files: &'a [FileMetrics]) -> Self {
        let mut packages = Packages::default();
        let mut modules = Index::default();
        let mut locations = HashMap::new();
        let mut by_path = HashMap::new();
        for (id, file) in files.iter().enumerate() {
            if file.language != Language::Rust {
                continue;
            }
            by_path.insert(normalise(Path::new(&file.path)), id);
            let Some(location) = packages.locate(Path::new(&file.path)) else {
                continue;
            };
            locations.insert(id, location);
        }
        let shared_trees: HashSet<String> = locations
            .values()
            .filter_map(|l| l.shared.clone())
            .collect();
        let mut shared_modules: HashMap<String, Vec<(String, FileId)>> = HashMap::new();
        for (&id, location) in &locations {
            modules.add(key(&location.krate, &location.module), id);
            if let Some(base) = &location.shared {
                // A file directly in a target directory (`tests/`, `benches/`,
                // `examples/`, `src/bin/`) is a crate root, and also a module the sibling
                // roots there can declare (`mod common;`).
                if location.module.is_empty()
                    && let Some(stem) = Path::new(&files[id].path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                    && stem != "main"
                {
                    modules.add(key(base, stem), id);
                    shared_modules
                        .entry(base.clone())
                        .or_default()
                        .push((stem.to_owned(), id));
                }
            }
        }
        for (&id, location) in &locations {
            if shared_trees.contains(&location.krate) && !location.module.is_empty() {
                shared_modules
                    .entry(location.krate.clone())
                    .or_default()
                    .push((location.module.clone(), id));
            }
        }
        // Each direct root has its own crate tree, holding the shared directory's helper
        // modules and sibling roots.
        for location in locations.values() {
            let Some(base) = &location.shared else {
                continue;
            };
            if let Some(entries) = shared_modules.get(base) {
                for (module, id) in entries {
                    modules.add(key(&location.krate, module), *id);
                }
            }
        }
        let placed = Placed::new(files, &by_path, &mut locations, &mut modules);
        let known = locations.values().map(|l| l.krate.clone()).collect();
        let (crates, names) = crate_names(&mut packages, &locations);
        Scoped {
            files,
            modules,
            locations,
            crates,
            names,
            known,
            by_path,
            placed,
        }
    }

    fn resolve_path(
        &self,
        file: FileId,
        from: &Location,
        path: &str,
        followed: &mut Vec<(FileId, String)>,
    ) -> Target {
        let segments = split(path);
        let Some(&first) = segments.first() else {
            return Target::Unresolved;
        };
        let current = split(&from.module);
        // A module declared with `#[path]` (`#[path = "nodegw.rs"] mod gw;`), used as `gw::X`
        // or `self::gw::X`: its file, whatever its name, when it is another crate's file.
        // A module placed in this crate's tree is found by module path like any other.
        let bound = match (first, segments.get(1)) {
            ("self", Some(&second)) => self.path_module(file, second),
            _ => self.path_module(file, first),
        }
        .filter(|&t| {
            !(self.placed.rehomed(t)
                && self
                    .locations
                    .get(&t)
                    .is_some_and(|l| l.krate == from.krate))
        });
        if let Some(target) = bound {
            return Target::Files(vec![target]);
        }
        match first {
            "crate" => self.lookup(&from.krate, &rebased(&[], &segments[1..]), 0, followed),
            "self" => {
                match self.lookup(&from.krate, &rebased(&current, &segments[1..]), 0, followed) {
                    // The module is several files (a package's lib.rs and main.rs): `self` is
                    // this one, and a path into its inline modules stays in it.
                    Target::Files(f) if f.len() > 1 && f.contains(&file) => {
                        Target::Files(vec![file])
                    }
                    t => t,
                }
            }
            "super" => {
                let mut base = current.clone();
                let mut rest = &segments[..];
                while rest.first() == Some(&"super") {
                    if base.pop().is_none() {
                        return Target::Unresolved;
                    }
                    rest = &rest[1..];
                }
                self.lookup(&from.krate, &rebased(&base, rest), 0, followed)
            }
            _ if STD.contains(&first) => Target::Std(first.to_owned()),
            _ => self.resolve_unanchored(file, from, path, &segments, followed),
        }
    }

    /// A path with no `crate`, `self` or `super` in front: another crate, a module in scope,
    /// an item of the file, or a name an earlier `use` brought in.
    fn resolve_unanchored(
        &self,
        file: FileId,
        from: &Location,
        path: &str,
        segments: &[&str],
        followed: &mut Vec<(FileId, String)>,
    ) -> Target {
        let first = segments[0];
        let current = split(&from.module);
        // A module declared in scope was anchored with `self::` when the file was read.
        match self.crate_named(from, first) {
            Some(Named::Crate(krate)) => {
                return self.lookup(&krate, &rebased(&[], &segments[1..]), 0, followed);
            }
            Some(Named::Library(name)) => return Target::Library(name),
            None => {}
        }
        // A module in scope, as the 2018 edition reads it.
        let relative = rebased(&current, segments);
        if let Target::Files(f) = self.lookup(&from.krate, &relative, current.len() + 1, followed) {
            return Target::Files(f);
        }
        let facts = &self.files[file].facts;
        // An item of this file (`use Kind::*` for an enum declared here).
        if facts.declared.iter().any(|d| d.is(first)) {
            return Target::Files(vec![file]);
        }
        // A name an earlier `use` brought in (`use crate::a::schema; use schema::X;`).
        let alias = format!("{file}\0alias\0{first}");
        if !followed.iter().any(|(_, k)| *k == alias) {
            followed.push((file, alias));
            let mut via = facts
                .imports
                .iter()
                .filter(|i| i.kind == ImportKind::Use && i.name == first && i.module != path);
            if let Some(import) = via.next() {
                let rest = segments[1..].join("::");
                let rewritten = if rest.is_empty() {
                    joined(import)
                } else {
                    format!("{}::{rest}", joined(import))
                };
                return self.resolve_path(file, from, &rewritten, followed);
            }
        }
        // A module at the crate root, as the 2015 edition reads it.
        if from.edition_2015
            && let Target::Files(f) = self.lookup(&from.krate, &rebased(&[], segments), 1, followed)
        {
            return Target::Files(f);
        }
        Target::Library(first.to_owned())
    }

    /// What `name` names as a crate in the package of `from`: one of its dependencies or its
    /// own library, else the only analysed crate of that name. A dependency whose files
    /// aren't analysed is a library.
    fn crate_named(&self, from: &Location, name: &str) -> Option<Named> {
        let named = match self.names.get(&from.package).and_then(|n| n.get(name)) {
            Some(n) => n.clone(),
            None => match self.crates.get(name).map(|k| &k[..]) {
                Some([only]) => Named::Crate(only.clone()),
                _ => return None,
            },
        };
        Some(match named {
            Named::Crate(k) if !self.known.contains(&k) => Named::Library(name.to_owned()),
            n => n,
        })
    }

    /// The files of the longest prefix of `segments` that is a module, trying no prefix
    /// shorter than `shortest`. The rest of the path names items inside that module.
    fn lookup(
        &self,
        krate: &str,
        segments: &[String],
        shortest: usize,
        followed: &mut Vec<(FileId, String)>,
    ) -> Target {
        for end in (shortest..=segments.len()).rev() {
            let targets = self.modules.get(&key(krate, &segments[..end].join("::")));
            if targets.is_empty() {
                continue;
            }
            // The segment after the module names an item, whatever follows it (`crate::Kind`,
            // `crate::Kind::A`, `crate::Item::new()`): follow it to where it is defined.
            if end < segments.len() {
                let item = &segments[end];
                if let [only] = targets[..] {
                    if let Some(defining) = self.reexported(only, item, followed) {
                        return Target::Files(defining);
                    }
                } else {
                    // Several files are this module (a package's lib.rs and main.rs are both
                    // its root): keep the ones that declare or re-export the item.
                    let mut defining = Vec::new();
                    for &t in &targets {
                        if self.files[t].facts.declared.iter().any(|d| d.is(item)) {
                            defining.push(t);
                        } else if let Some(f) = self.reexported(t, item, followed) {
                            defining.extend(f);
                        }
                    }
                    if !defining.is_empty() {
                        defining.sort_unstable();
                        defining.dedup();
                        return Target::Files(defining);
                    }
                }
            }
            return Target::Files(targets);
        }
        Target::Unresolved
    }

    /// The file of a module `file` declares as `name` with `#[path = "…"]`.
    fn path_module(&self, file: FileId, name: &str) -> Option<FileId> {
        let import = self.files[file].facts.imports.iter().find(|i| {
            i.kind == ImportKind::Declare && i.binds.as_deref() == Some(name) && i.file.is_some()
        })?;
        self.placed
            .file_of(self.files, &self.by_path, &self.locations, file, import)
    }

    /// When `file` doesn't declare `item` but imports it, the file that does: following a
    /// re-export (`pub use inner::Item;`) to where the item lives.
    fn reexported(
        &self,
        file: FileId,
        item: &str,
        followed: &mut Vec<(FileId, String)>,
    ) -> Option<Vec<FileId>> {
        if followed.iter().any(|(f, i)| *f == file && i == item) {
            return None;
        }
        followed.push((file, item.to_owned()));
        let facts = &self.files[file].facts;
        if facts.declared.iter().any(|d| d.is(item)) {
            return None;
        }
        let from = self.locations.get(&file)?;
        // A name brought in by `pub use a::Item;` or `pub use a::Item as Other;`.
        for import in &facts.imports {
            let binds = import.binds.as_deref().unwrap_or(&import.name);
            if import.kind != ImportKind::Use || binds != item {
                continue;
            }
            if let Target::Files(f) = self.resolve_path(file, from, &joined(import), followed) {
                return Some(f);
            }
        }
        // A name a glob re-export (`pub use a::*;`) passes on: the module's own item, or one it
        // passes on in turn.
        for import in &facts.imports {
            if import.kind != ImportKind::Use || import.binds.is_some() {
                continue;
            }
            let Target::Files(modules) = self.resolve_path(file, from, &joined(import), followed)
            else {
                continue;
            };
            for module in modules {
                if module == file {
                    continue;
                }
                if self.files[module].facts.declared.iter().any(|d| d.is(item)) {
                    return Some(vec![module]);
                }
                if let Some(f) = self.reexported(module, item, followed) {
                    return Some(f);
                }
            }
        }
        None
    }
}

impl ScopedResolver for Scoped<'_> {
    fn resolve(&self, file: FileId, import: &Import) -> Target {
        if import.kind == ImportKind::Declare {
            let placed =
                self.placed
                    .file_of(self.files, &self.by_path, &self.locations, file, import);
            match placed {
                Some(id) => return Target::Files(vec![id]),
                None if import.file.is_some() => return Target::Unresolved,
                None => {}
            }
        }
        let Some(from) = self.locations.get(&file) else {
            return Target::Unresolved;
        };
        self.resolve_path(file, from, &joined(import), &mut Vec::new())
    }

    fn needs_declaration(&self, file: FileId) -> bool {
        self.locations
            .get(&file)
            .is_some_and(|l| !l.module.is_empty())
    }

    fn crate_roots(&self, file: FileId) -> Vec<FileId> {
        self.locations
            .get(&file)
            .map(|l| self.modules.get(&key(&l.krate, "")))
            .unwrap_or_default()
    }
}

/// Per package directory, the crate names it declares and what each is.
type PackageNames = HashMap<PathBuf, HashMap<String, Named>>;

/// `base` then `rest`, as owned segments.
fn rebased(base: &[&str], rest: &[&str]) -> Vec<String> {
    base.iter().chain(rest).map(|s| s.to_string()).collect()
}

/// The library crates of every package files were found in, by name, and per package the
/// crate names its manifest declares: its dependencies (a path dependency also by its target's
/// library name) and its own library.
fn crate_names(
    packages: &mut Packages,
    locations: &HashMap<FileId, Location>,
) -> (HashMap<String, Vec<String>>, PackageNames) {
    let mut dirs: Vec<&PathBuf> = locations.values().map(|l| &l.package).collect();
    dirs.sort();
    dirs.dedup();
    let mut crates: HashMap<String, Vec<String>> = HashMap::new();
    let mut names = HashMap::new();
    for dir in dirs {
        let Some(package) = packages.package_at(dir) else {
            continue;
        };
        let own = crate_key(dir, package.lib_dir());
        crates
            .entry(package.lib.clone())
            .or_default()
            .push(own.clone());
        let mut declared = HashMap::new();
        for (name, dep) in &package.deps {
            match dep {
                Dep::Path(d) => match packages.package_at(d) {
                    Some(p) => {
                        let krate = Named::Crate(crate_key(d, p.lib_dir()));
                        declared.entry(p.lib.clone()).or_insert(krate.clone());
                        declared.insert(name.clone(), krate);
                    }
                    None => {
                        declared.insert(name.clone(), Named::Library(name.clone()));
                    }
                },
                Dep::Elsewhere => {
                    declared.insert(name.clone(), Named::Library(name.clone()));
                }
            }
        }
        declared.insert(package.lib.clone(), Named::Crate(own));
        names.insert(dir.clone(), declared);
    }
    for keys in crates.values_mut() {
        keys.sort();
        keys.dedup();
    }
    (crates, names)
}

fn joined(import: &Import) -> String {
    if import.name.is_empty() {
        import.module.clone()
    } else if import.module.is_empty() {
        import.name.clone()
    } else {
        format!("{}::{}", import.module, import.name)
    }
}

fn key(krate: &str, module: &str) -> String {
    format!("{krate}\0{module}")
}

fn split(path: &str) -> Vec<&str> {
    path.split("::")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::walk::measure_all;

    /// The resolver scoped to a fixture under tests/fixtures, and a file's id by relative path.
    fn fixture(name: &'static str) -> (Vec<FileMetrics>, impl Fn(&[FileMetrics], &str) -> FileId) {
        let root = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        let (files, _) = measure_all(
            &[PathBuf::from(&root)],
            &[],
            &crate::testcode::TestRules::default(),
        )
        .unwrap();
        let id = move |files: &[FileMetrics], rel: &str| {
            let rel = format!("/{name}/{rel}");
            files.iter().position(|f| f.path.ends_with(&rel)).unwrap()
        };
        (files, id)
    }

    #[test]
    fn declarations_and_crate_names() {
        let (files, id) = fixture("rust_scope");
        let scoped = Scoped::new(&files);
        let lib = id(&files, "paths/src/lib.rs");
        let declared = |module: &str| {
            let import = files[lib]
                .facts
                .imports
                .iter()
                .find(|i| i.kind == ImportKind::Declare && i.module == module)
                .unwrap();
            scoped.resolve(lib, import)
        };
        assert_eq!(
            declared("self::n::q"),
            Target::Files(vec![id(&files, "paths/src/n/qwe.rs")])
        );
        assert_eq!(
            declared("self::m::user"),
            Target::Files(vec![id(&files, "paths/src/models/user.rs")])
        );
        // The file `#[path = "module/m2.rs"] mod module;` loads is the module `module`.
        let m2 = id(&files, "paths/src/module/m2.rs");
        assert_eq!(scoped.locations[&m2].module, "module");

        // In app, `util` is the util crate by its manifest; `chrono` is a library.
        let app = id(&files, "app/src/main.rs");
        let from = &scoped.locations[&app];
        assert_eq!(
            scoped.crate_named(from, "util"),
            Some(Named::Crate(crate_key(
                &from.package.parent().unwrap().join("util"),
                "src"
            )))
        );
        assert_eq!(
            scoped.crate_named(from, "chrono"),
            Some(Named::Library("chrono".into()))
        );
        assert_eq!(scoped.crate_named(from, "serde"), None);
    }
}
