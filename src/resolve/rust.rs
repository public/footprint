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

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{FileId, Index, ScopedResolver, Target, normalise};
use crate::imports::{Import, ImportKind};
use crate::lang::Language;
use crate::measure::FileMetrics;

const STD: &[&str] = &["std", "core", "alloc", "proc_macro", "test"];

/// Where a file sits in its crate.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Location {
    /// The crate target the file belongs to: its package directory and target root.
    krate: String,
    /// The module path inside it, `::`-separated; empty for the crate root.
    module: String,
    /// The package is on the 2015 edition, where `use a::b` starts at the crate root.
    edition_2015: bool,
}

pub struct Scoped<'a> {
    files: &'a [FileMetrics],
    modules: Index,
    locations: HashMap<FileId, Location>,
    /// Library crate name (as written in paths) to its crate key.
    crates: HashMap<String, String>,
    /// Every Rust file by its normalised path, for `#[path]` declarations.
    by_path: HashMap<PathBuf, FileId>,
}

impl<'a> Scoped<'a> {
    pub fn new(files: &'a [FileMetrics]) -> Self {
        let mut packages = Packages::default();
        let mut modules = Index::default();
        let mut locations = HashMap::new();
        let mut crates = HashMap::new();
        let mut by_path = HashMap::new();
        for (id, file) in files.iter().enumerate() {
            if file.language != Language::Rust {
                continue;
            }
            by_path.insert(normalise(Path::new(&file.path)), id);
            let Some((location, lib_name)) = packages.locate(Path::new(&file.path)) else {
                continue;
            };
            modules.add(key(&location.krate, &location.module), id);
            // A file directly in `tests/` (or `benches/`, `examples/`, `src/bin/`) is a crate
            // root, and also a module the other roots there can declare (`mod common;`).
            if location.module.is_empty()
                && !location.krate.ends_with("#src")
                && let Some(stem) = Path::new(&file.path).file_stem().and_then(|s| s.to_str())
                && stem != "main"
            {
                modules.add(key(&location.krate, stem), id);
            }
            if let Some(name) = lib_name {
                crates.insert(name, location.krate.clone());
            }
            locations.insert(id, location);
        }
        Scoped {
            files,
            modules,
            locations,
            crates,
            by_path,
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
        let rebased = |base: &[&str], rest: &[&str]| -> Vec<String> {
            base.iter().chain(rest).map(|s| s.to_string()).collect()
        };
        // A module declared with `#[path]` (`#[path = "nodegw.rs"] mod gw;`), used as `gw::X`
        // or `self::gw::X`: its file, whatever its name.
        let bound = match (first, segments.get(1)) {
            ("self", Some(&second)) => self.path_module(file, second),
            _ => self.path_module(file, first),
        };
        if let Some(target) = bound {
            return Target::Files(vec![target]);
        }
        match first {
            "crate" => self.lookup(&from.krate, &rebased(&[], &segments[1..]), 0, followed),
            "self" => self.lookup(&from.krate, &rebased(&current, &segments[1..]), 0, followed),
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
            _ => {
                if let Some(krate) = self.crates.get(first) {
                    return self.lookup(krate, &rebased(&[], &segments[1..]), 0, followed);
                }
                // A module in scope, as the 2018 edition reads it.
                let relative = rebased(&current, &segments);
                if let Target::Files(f) =
                    self.lookup(&from.krate, &relative, current.len() + 1, followed)
                {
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
                    let mut via = facts.imports.iter().filter(|i| {
                        i.kind == ImportKind::Use && i.name == first && i.module != path
                    });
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
                    && let Target::Files(f) =
                        self.lookup(&from.krate, &rebased(&[], &segments), 1, followed)
                {
                    return Target::Files(f);
                }
                Target::Library(first.to_owned())
            }
        }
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
            if end + 1 == segments.len() {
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
        let dir = Path::new(&self.files[file].path)
            .parent()
            .unwrap_or(Path::new(""));
        self.by_path
            .get(&normalise(&dir.join(import.file.as_deref()?)))
            .copied()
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
        for import in &facts.imports {
            if import.kind != ImportKind::Use || import.name != item {
                continue;
            }
            if let Target::Files(f) = self.resolve_path(file, from, &joined(import), followed) {
                return Some(f);
            }
        }
        None
    }
}

impl ScopedResolver for Scoped<'_> {
    fn resolve(&self, file: FileId, import: &Import) -> Target {
        if let Some(target) = &import.file {
            // `#[path]` is relative to the declaring file's directory.
            let dir = Path::new(&self.files[file].path)
                .parent()
                .unwrap_or(Path::new(""));
            return match self.by_path.get(&normalise(&dir.join(target))) {
                Some(&id) => Target::Files(vec![id]),
                None => Target::Unresolved,
            };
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

/// Cargo packages found so far, by directory.
#[derive(Default)]
struct Packages {
    /// Directory to the library name of the package there, if the directory holds a package.
    by_dir: HashMap<PathBuf, Option<Package>>,
}

impl Packages {
    /// The file's crate target and module, and the library crate name when the file is in
    /// the package's library.
    fn locate(&mut self, path: &Path) -> Option<(Location, Option<String>)> {
        // Absolute, so a package above the directory fp was started in is still found.
        let path = std::path::absolute(path).ok()?;
        let mut dir = path.parent();
        while let Some(d) = dir {
            if let Some(package) = self.package_at(d) {
                let rel = path.strip_prefix(d).ok()?;
                let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
                let is_target_dir = |sub: &str| d.join(sub).join("main.rs").is_file();
                return Some(place(&d.to_string_lossy(), &parts, &package, is_target_dir));
            }
            dir = d.parent();
        }
        None
    }

    /// The Cargo package in `dir`, if there is one.
    fn package_at(&mut self, dir: &Path) -> Option<Package> {
        if let Some(found) = self.by_dir.get(dir) {
            return found.clone();
        }
        let found = std::fs::read_to_string(dir.join("Cargo.toml"))
            .ok()
            .and_then(|m| package(&m));
        self.by_dir.insert(dir.to_path_buf(), found.clone());
        found
    }
}

/// A file's crate target and module from its path inside its package (`parts`).
///
/// Under `src/bin`, `tests`, `benches` and `examples`, each file directly inside is its own
/// crate root, and so is each subdirectory with a `main.rs` (`is_target_dir` says which), as
/// Cargo discovers targets. Other subdirectories (`tests/common/`) are modules the roots share.
fn place(
    dir: &str,
    parts: &[&str],
    package: &Package,
    is_target_dir: impl Fn(&str) -> bool,
) -> (Location, Option<String>) {
    let at = |root: &str, module: String| Location {
        krate: format!("{dir}#{root}"),
        module,
        edition_2015: package.edition_2015,
    };
    let target = |root: &str, rest: &[&str]| {
        let module = match rest {
            [] | [_] => String::new(),
            [dir, inner @ ..] if is_target_dir(&format!("{root}/{dir}")) => module_of(inner),
            _ => module_of(rest),
        };
        (at(root, module), None)
    };
    match parts {
        ["src", "bin", rest @ ..] => target("src/bin", rest),
        ["src", rest @ ..] => (at("src", module_of(rest)), Some(package.lib.clone())),
        [dir @ ("tests" | "benches" | "examples"), rest @ ..] => target(dir, rest),
        _ => (at(&parts.join("/"), String::new()), None),
    }
}

/// The module a file under a source root is, from its path: `a/b.rs` and `a/b/mod.rs` are
/// `a::b`; `lib.rs` and `main.rs` are the root.
fn module_of(rest: &[&str]) -> String {
    let mut segments: Vec<&str> = rest.to_vec();
    if let Some(last) = segments.pop() {
        let stem = last.strip_suffix(".rs").unwrap_or(last);
        let is_root = stem == "mod" || (segments.is_empty() && (stem == "lib" || stem == "main"));
        if !is_root {
            segments.push(stem);
        }
    }
    segments.join("::")
}

/// What footprint needs from a package's `Cargo.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Package {
    /// The library crate name as written in paths (`-` becomes `_`).
    lib: String,
    /// `edition` is 2015 or unset (Cargo's default). An inherited edition
    /// (`edition.workspace = true`) is taken to be a later one.
    edition_2015: bool,
}

/// The package a `Cargo.toml` declares, or `None` for a manifest without `[package]` (a
/// virtual workspace).
fn package(manifest: &str) -> Option<Package> {
    let mut section = "";
    let mut name = None;
    let mut lib = None;
    let mut edition_2015 = true;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
        match (section, k.trim()) {
            ("[package]", "name") => name = Some(v.replace('-', "_")),
            ("[package]", "edition") => edition_2015 = v == "2015",
            ("[package]", "edition.workspace") => edition_2015 = false,
            ("[lib]", "name") => lib = Some(v.replace('-', "_")),
            _ => {}
        }
    }
    name.map(|n| Package {
        lib: lib.unwrap_or(n),
        edition_2015,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_from_paths() {
        assert_eq!(module_of(&["lib.rs"]), "");
        assert_eq!(module_of(&["main.rs"]), "");
        assert_eq!(module_of(&["a.rs"]), "a");
        assert_eq!(module_of(&["a", "mod.rs"]), "a");
        assert_eq!(module_of(&["a", "b.rs"]), "a::b");
        assert_eq!(module_of(&["a", "lib.rs"]), "a::lib");
    }

    #[test]
    fn crate_targets() {
        let pkg = Package {
            lib: "pkg".into(),
            edition_2015: false,
        };
        let p = |parts: &[&str]| place("pkg", parts, &pkg, |dir| dir == "src/bin/tool");
        assert_eq!(
            p(&["src", "lib.rs"]).0,
            Location {
                krate: "pkg#src".into(),
                module: "".into(),
                edition_2015: false,
            }
        );
        assert_eq!(p(&["src", "lib.rs"]).1.as_deref(), Some("pkg"));
        assert_eq!(p(&["src", "bin", "tool.rs"]).0.module, "");
        assert_eq!(p(&["src", "bin", "tool", "main.rs"]).0.module, "");
        assert_eq!(p(&["src", "bin", "tool", "cli.rs"]).0.module, "cli");
        assert_eq!(
            p(&["tests", "it.rs"]).0,
            Location {
                krate: "pkg#tests".into(),
                module: "".into(),
                edition_2015: false,
            }
        );
        assert_eq!(p(&["tests", "common", "mod.rs"]).0.module, "common");
        assert_eq!(
            p(&["build.rs"]).0,
            Location {
                krate: "pkg#build.rs".into(),
                module: "".into(),
                edition_2015: false,
            }
        );
    }

    #[test]
    fn manifests() {
        let lib = |m: &str| package(m).map(|p| p.lib);
        assert_eq!(
            lib("[package]\nname = \"wicket-proto\"\n").as_deref(),
            Some("wicket_proto")
        );
        assert_eq!(
            lib("[package]\nname = \"a\"\n[lib]\nname = \"b\"\n").as_deref(),
            Some("b")
        );
        assert_eq!(package("[workspace]\nmembers = []\n"), None);

        let old = |m: &str| package(m).unwrap().edition_2015;
        assert!(old("[package]\nname = \"a\"\n"));
        assert!(old("[package]\nname = \"a\"\nedition = \"2015\"\n"));
        assert!(!old("[package]\nname = \"a\"\nedition = \"2021\"\n"));
        assert!(!old("[package]\nname = \"a\"\nedition.workspace = true\n"));
    }
}
