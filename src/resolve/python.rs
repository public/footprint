//! Resolve Python imports to files.
//!
//! Ported from ast-metrics (internal/engine/python/deps/resolver.go and python/module/module.go;
//! MIT): a file's dotted module comes from the packages (`__init__.py`) above it and, past
//! them, the project root (`pyproject.toml`, `setup.py`, `setup.cfg`; a leading `src/` is not
//! part of the name); `from m import n` is the submodule `m.n` if there is one, else `m`;
//! failing those, an unambiguous dotted suffix of a file's path. Changes from it:
//!
//! - Relative imports are found by directory, as Python finds them: up one directory per dot
//!   past the first, from the importer's own, but not to the project root (or its `src/`) or
//!   above. So they reach through namespace packages (directories without `__init__.py`),
//!   which end the dotted name.
//! - The standard library (CPython's list) and the project's own modules are told apart from
//!   third-party libraries: an import is the project's own when its first segment is one of
//!   the project's top-level packages, or names a directory the importer is in and one
//!   inside it (a namespace package: `nested.portion.missing` from `nested/portion/sub/x.py`).
//! - `from pkg import Name`, where `pkg/__init__.py` only re-exports `Name`, is followed to the
//!   file that defines it, as for Rust.
//! - A script (a file outside any package) finds modules beside it, as Python puts its
//!   directory first on the import path; and when several files share a module name, the one
//!   beside the importer or in its project is preferred, and none is linked when that does
//!   not tell them apart.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::python_stdlib;
use super::{FileId, Index, ScopedResolver, Target};
use crate::imports::Import;
use crate::lang::Language;
use crate::measure::FileMetrics;

pub struct Scoped<'a> {
    files: &'a [FileMetrics],
    /// Dotted module to the files that are it.
    modules: Index,
    /// Dotted suffixes of file paths (`pkg.mod` for `x/pkg/mod.py`), for layouts with no
    /// package or project marker.
    suffixes: Index,
    /// First segments of the project's own modules.
    roots: HashSet<String>,
    /// Where each file is.
    places: HashMap<FileId, Place>,
    /// Python files (`.py` and `.pyi`) by absolute path without the extension.
    by_stem: HashMap<PathBuf, Vec<FileId>>,
}

/// Where a file is, for finding modules beside and above it.
struct Place {
    /// Its absolute directory.
    dir: PathBuf,
    /// Whether that directory is a package.
    in_package: bool,
    /// The directory on the import path its project gives it (the project root, or its
    /// `src/`), if there is a project marker: relative imports stay below it.
    import_root: Option<PathBuf>,
}

impl<'a> Scoped<'a> {
    pub fn new(files: &'a [FileMetrics]) -> Self {
        let mut dirs = Dirs::default();
        let mut modules = Index::default();
        let mut suffixes = Index::default();
        let mut roots = HashSet::new();
        let mut places = HashMap::new();
        let mut by_stem: HashMap<PathBuf, Vec<FileId>> = HashMap::new();
        for (id, file) in files.iter().enumerate() {
            if file.language != Language::Python {
                continue;
            }
            let path = Path::new(&file.path);
            if let Ok(abs) = std::path::absolute(path) {
                let abs = super::normalise(&abs);
                if let Some(dir) = abs.parent() {
                    places.insert(id, dirs.place(dir));
                }
                by_stem.entry(abs.with_extension("")).or_default().push(id);
            }
            for suffix in dotted_suffixes(path) {
                suffixes.add(suffix, id);
            }
            let module = dirs.module_of(path);
            if module.is_empty() {
                continue;
            }
            if let Some(first) = module.split('.').next() {
                roots.insert(first.to_owned());
            }
            modules.add(module, id);
        }
        Scoped {
            files,
            modules,
            suffixes,
            roots,
            places,
            by_stem,
        }
    }

    fn resolve_in(
        &self,
        file: FileId,
        import: &Import,
        followed: &mut Vec<(FileId, String)>,
    ) -> Target {
        if import.module.starts_with('.') {
            return self.relative(file, import, followed);
        }
        let module = import.module.as_str();

        if !import.name.is_empty() {
            let submodule = join(module, &import.name);
            if let Some(f) = self.exact(file, &submodule) {
                return Target::Files(f);
            }
        }
        if let Some(f) = self.exact(file, module) {
            if !import.name.is_empty()
                && let [only] = f[..]
                && let Some(defining) = self.reexported(only, &import.name, followed)
            {
                return Target::Files(defining);
            }
            return Target::Files(f);
        }

        // A script's own directory comes first on its import path.
        if let Some(f) = self.beside_script(file, module, &import.name) {
            return Target::Files(f);
        }
        let first = module.split('.').next().unwrap_or("");
        if is_stdlib(first) {
            return Target::Std(first.to_owned());
        }
        for candidate in [join(module, &import.name), module.to_owned()] {
            let found = self.suffixes.get_unambiguous(candidate.trim_matches('.'));
            if !found.is_empty() {
                return Target::Files(found);
            }
        }
        if first.is_empty() || self.roots.contains(first) || self.in_namespace(file, module) {
            Target::Unresolved
        } else {
            Target::Library(first.to_owned())
        }
    }

    /// A relative import, by directory: `from ..a.b import c` from `p/q/x.py` is `p/a/b/c.py`
    /// if there is one, else `p/a/b.py` (or its package).
    fn relative(
        &self,
        file: FileId,
        import: &Import,
        followed: &mut Vec<(FileId, String)>,
    ) -> Target {
        let Some(place) = self.places.get(&file) else {
            return Target::Unresolved;
        };
        let rest = import.module.trim_start_matches('.');
        let level = import.module.len() - rest.len();
        let Some(base) = place.dir.ancestors().nth(level - 1) else {
            return Target::Unresolved;
        };
        if let Some(root) = &place.import_root
            && (base == root || !base.starts_with(root))
        {
            return Target::Unresolved;
        }
        let target = rest
            .split('.')
            .filter(|s| !s.is_empty())
            .fold(base.to_path_buf(), |dir, s| dir.join(s));
        if !import.name.is_empty()
            && let Some(f) = self.module_at(&target.join(&import.name), true)
        {
            return Target::Files(f);
        }
        let Some(f) = self.module_at(&target, !rest.is_empty()) else {
            return Target::Unresolved;
        };
        if !import.name.is_empty()
            && let [only] = f[..]
            && let Some(defining) = self.reexported(only, &import.name, followed)
        {
            return Target::Files(defining);
        }
        Target::Files(f)
    }

    /// The files of the module at `path` (without extension): `path.py` or `.pyi` when
    /// `as_file`, else the package `path/__init__.py`.
    fn module_at(&self, path: &Path, as_file: bool) -> Option<Vec<FileId>> {
        let file = as_file.then(|| path.to_path_buf());
        file.into_iter()
            .chain([path.join("__init__")])
            .find_map(|c| self.by_stem.get(&c).cloned())
    }

    /// Whether `module` starts in a namespace package `file` is in: a directory named by its
    /// first segment (below the import root) holding its second. Then the rest is missing
    /// from the project, not a library. A directory merely named like a library isn't enough.
    fn in_namespace(&self, file: FileId, module: &str) -> bool {
        let (Some(place), Some((first, rest))) = (self.places.get(&file), module.split_once('.'))
        else {
            return false;
        };
        let second = rest.split('.').next().unwrap_or(rest);
        place
            .dir
            .ancestors()
            .take_while(|d| place.import_root.as_deref() != Some(*d))
            .filter(|d| d.file_name().is_some_and(|n| n == first))
            .any(|d| d.join(second).is_dir() || self.by_stem.contains_key(&d.join(second)))
    }

    /// The files that are `module`. When several are, the one beside the importer if there is
    /// exactly one, else the one in the importer's project if there is exactly one; when
    /// neither tells them apart, none (no guessed link).
    fn exact(&self, file: FileId, module: &str) -> Option<Vec<FileId>> {
        let found = self.modules.get(module.trim_matches('.'));
        match found.len() {
            0 => None,
            1 => Some(found),
            _ => {
                let place = self.places.get(&file)?;
                let beside: Vec<FileId> = found
                    .iter()
                    .copied()
                    .filter(|f| self.places.get(f).is_some_and(|p| p.dir == place.dir))
                    .collect();
                if beside.len() == 1 {
                    return Some(beside);
                }
                if let Some(root) = &place.import_root {
                    let same: Vec<FileId> = found
                        .iter()
                        .copied()
                        .filter(|f| {
                            self.places
                                .get(f)
                                .is_some_and(|p| p.import_root.as_ref() == Some(root))
                        })
                        .collect();
                    if same.len() == 1 {
                        return Some(same);
                    }
                }
                None
            }
        }
    }

    /// For a file outside any package (a script), the module beside it: `import helper` from
    /// `misc/tool.py` is `misc/helper.py`.
    fn beside_script(&self, file: FileId, module: &str, name: &str) -> Option<Vec<FileId>> {
        let place = self.places.get(&file)?;
        if place.in_package || module.is_empty() {
            return None;
        }
        let base = place.dir.join(module.replace('.', "/"));
        let submodule = (!name.is_empty()).then(|| self.module_at(&base.join(name), true));
        submodule.flatten().or_else(|| self.module_at(&base, true))
    }

    /// When the package `file` doesn't define `name` but imports it, the file that does.
    fn reexported(
        &self,
        file: FileId,
        name: &str,
        followed: &mut Vec<(FileId, String)>,
    ) -> Option<Vec<FileId>> {
        if followed.iter().any(|(f, n)| *f == file && n == name) {
            return None;
        }
        followed.push((file, name.to_owned()));
        let facts = &self.files[file].facts;
        if facts.declared.iter().any(|d| d.is(name)) {
            return None;
        }
        for import in &facts.imports {
            if import.name == name
                && let Target::Files(f) = self.resolve_in(file, import, followed)
            {
                return Some(f);
            }
        }
        None
    }
}

impl ScopedResolver for Scoped<'_> {
    fn resolve(&self, file: FileId, import: &Import) -> Target {
        if import.module.is_empty() {
            return Target::Unresolved;
        }
        self.resolve_in(file, import, &mut Vec::new())
    }
}

fn is_stdlib(first: &str) -> bool {
    python_stdlib::MODULES.binary_search(&first).is_ok() || python_stdlib::REMOVED.contains(&first)
}

fn join(module: &str, name: &str) -> String {
    match (module.is_empty(), name.is_empty()) {
        (_, true) => module.to_owned(),
        (true, false) => name.to_owned(),
        (false, false) => format!("{module}.{name}"),
    }
}

/// Dotted suffixes of a path of two segments or more: `x/pkg/mod.py` gives `x.pkg.mod` and
/// `pkg.mod`; `__init__` is dropped. Port of ast-metrics' `dottedPathSuffixes`.
fn dotted_suffixes(path: &Path) -> Vec<String> {
    let mut segments: Vec<String> = path
        .with_extension("")
        .iter()
        .filter_map(|s| s.to_str())
        .filter(|s| !s.is_empty() && *s != "." && *s != "/")
        .map(str::to_owned)
        .collect();
    if segments.last().is_some_and(|s| s == "__init__") {
        segments.pop();
    }
    (0..segments.len().saturating_sub(1))
        .map(|i| segments[i..].join("."))
        .collect()
}

/// Facts about directories, looked up once each.
#[derive(Default)]
struct Dirs {
    package: HashMap<PathBuf, bool>,
    project: HashMap<PathBuf, bool>,
}

impl Dirs {
    /// The dotted module a file is. Port of ast-metrics' `module.Cache.ModuleOf`.
    fn module_of(&mut self, path: &Path) -> String {
        let Ok(path) = std::path::absolute(path) else {
            return String::new();
        };
        let mut segments: Vec<String> = Vec::new();
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && stem != "__init__"
        {
            segments.push(stem.to_owned());
        }
        let mut current = path.parent().map(Path::to_path_buf).unwrap_or_default();
        while self.is_package(&current) {
            let Some(name) = current.file_name().and_then(|s| s.to_str()) else {
                break;
            };
            segments.insert(0, name.to_owned());
            match current.parent() {
                Some(parent) => current = parent.to_path_buf(),
                None => break,
            }
        }
        if let Some(root) = self.project_root_above(&current)
            && let Ok(rel) = current.strip_prefix(&root)
        {
            let mut above: Vec<String> = rel
                .iter()
                .filter_map(|s| s.to_str())
                .map(str::to_owned)
                .collect();
            if above.first().is_some_and(|s| s == "src") {
                above.remove(0);
            }
            above.extend(segments);
            segments = above;
        }
        segments.join(".")
    }

    fn place(&mut self, dir: &Path) -> Place {
        // As for the module's name, the project root is looked for above the packages.
        let mut top = dir;
        while self.is_package(top)
            && let Some(parent) = top.parent()
        {
            top = parent;
        }
        let import_root = self.project_root_above(top).map(|root| {
            let src = root.join("src");
            if top.starts_with(&src) { src } else { root }
        });
        Place {
            dir: dir.to_path_buf(),
            in_package: self.is_package(dir),
            import_root,
        }
    }

    fn is_package(&mut self, dir: &Path) -> bool {
        *self
            .package
            .entry(dir.to_path_buf())
            .or_insert_with(|| dir.join("__init__.py").is_file())
    }

    fn project_root_above(&mut self, dir: &Path) -> Option<PathBuf> {
        let mut current = Some(dir);
        while let Some(d) = current {
            let is_project = *self.project.entry(d.to_path_buf()).or_insert_with(|| {
                ["pyproject.toml", "setup.py", "setup.cfg"]
                    .iter()
                    .any(|m| d.join(m).is_file())
            });
            if is_project {
                return Some(d.to_path_buf());
            }
            current = d.parent();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_suffixes() {
        assert_eq!(
            dotted_suffixes(Path::new("x/pkg/mod.py")),
            ["x.pkg.mod", "pkg.mod"]
        );
        assert_eq!(dotted_suffixes(Path::new("x/pkg/__init__.py")), ["x.pkg"]);
        assert!(dotted_suffixes(Path::new("mod.py")).is_empty());
    }

    #[test]
    fn stdlib() {
        assert!(is_stdlib("os"));
        assert!(is_stdlib("collections"));
        assert!(is_stdlib("distutils"));
        assert!(!is_stdlib("requests"));
    }
}
