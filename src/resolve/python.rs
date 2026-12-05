//! Resolve Python imports to files.
//!
//! Ported from ast-metrics (internal/engine/python/deps/resolver.go and python/module/module.go;
//! MIT): a file's dotted module comes from the packages (`__init__.py`) above it and, past
//! them, the project root (`pyproject.toml`, `setup.py`, `setup.cfg`; a leading `src/` is not
//! part of the name); relative imports are rebased on it; `from m import n` is the submodule
//! `m.n` if there is one, else `m`; failing those, an unambiguous dotted suffix of a file's
//! path. Changes from it:
//!
//! - The standard library (CPython's list) and the project's own top-level packages are told
//!   apart from third-party libraries.
//! - `from pkg import Name`, where `pkg/__init__.py` only re-exports `Name`, is followed to the
//!   file that defines it, as for Rust.
//! - A script (a file outside any package) finds modules beside it, as Python puts its
//!   directory first on the import path; and when several files share a module name, the one
//!   beside the importer is preferred.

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
    /// Each file's module, and whether it is a package (`__init__.py`).
    located: HashMap<FileId, (String, bool)>,
    /// First segments of the project's own modules.
    roots: HashSet<String>,
    /// Absolute directory of each file, and whether it is inside a package.
    dirs: HashMap<FileId, (PathBuf, bool)>,
    /// Every Python file by absolute path.
    by_path: HashMap<PathBuf, FileId>,
}

impl<'a> Scoped<'a> {
    pub fn new(files: &'a [FileMetrics]) -> Self {
        let mut dirs = Dirs::default();
        let mut modules = Index::default();
        let mut suffixes = Index::default();
        let mut located = HashMap::new();
        let mut roots = HashSet::new();
        let mut dir_of = HashMap::new();
        let mut by_path = HashMap::new();
        for (id, file) in files.iter().enumerate() {
            if file.language != Language::Python {
                continue;
            }
            let path = Path::new(&file.path);
            if let Ok(abs) = std::path::absolute(path) {
                let abs = super::normalise(&abs);
                if let Some(dir) = abs.parent() {
                    let in_package = dirs.is_package(dir);
                    dir_of.insert(id, (dir.to_path_buf(), in_package));
                }
                by_path.insert(abs, id);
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
            modules.add(module.clone(), id);
            let is_package = path.file_stem().is_some_and(|s| s == "__init__");
            located.insert(id, (module, is_package));
        }
        Scoped {
            files,
            modules,
            suffixes,
            located,
            roots,
            dirs: dir_of,
            by_path,
        }
    }

    fn resolve_in(
        &self,
        file: FileId,
        import: &Import,
        followed: &mut Vec<(FileId, String)>,
    ) -> Target {
        let relative = import.module.starts_with('.');
        let module = if relative {
            let Some((own, is_package)) = self.located.get(&file) else {
                return Target::Unresolved;
            };
            match rebase(own, *is_package, &import.module) {
                Some(m) => m,
                None => return Target::Unresolved,
            }
        } else {
            import.module.clone()
        };

        if !import.name.is_empty() {
            let submodule = join(&module, &import.name);
            if let Some(f) = self.exact(file, &submodule) {
                return Target::Files(f);
            }
        }
        if let Some(f) = self.exact(file, &module) {
            if !import.name.is_empty()
                && let [only] = f[..]
                && let Some(defining) = self.reexported(only, &import.name, followed)
            {
                return Target::Files(defining);
            }
            return Target::Files(f);
        }

        // A script's own directory comes first on its import path.
        if !relative && let Some(f) = self.beside_script(file, &module, &import.name) {
            return Target::Files(vec![f]);
        }
        let first = module.split('.').next().unwrap_or("");
        if !relative && is_stdlib(first) {
            return Target::Std(first.to_owned());
        }
        for candidate in [join(&module, &import.name), module.clone()] {
            let found = self.suffixes.get_unambiguous(candidate.trim_matches('.'));
            if !found.is_empty() {
                return Target::Files(found);
            }
        }
        if relative || first.is_empty() || self.roots.contains(first) {
            Target::Unresolved
        } else {
            Target::Library(first.to_owned())
        }
    }

    /// The files that are `module`. When several are (loose scripts with the same name and no
    /// project root to tell them apart), the one beside the importer if there is one.
    fn exact(&self, file: FileId, module: &str) -> Option<Vec<FileId>> {
        let found = self.modules.get(module.trim_matches('.'));
        if found.len() > 1
            && let Some((dir, _)) = self.dirs.get(&file)
        {
            let beside: Vec<FileId> = found
                .iter()
                .copied()
                .filter(|f| self.dirs.get(f).is_some_and(|(d, _)| d == dir))
                .collect();
            if beside.len() == 1 {
                return Some(beside);
            }
        }
        (!found.is_empty()).then_some(found)
    }

    /// For a file outside any package (a script), the module beside it: `import helper` from
    /// `misc/tool.py` is `misc/helper.py`.
    fn beside_script(&self, file: FileId, module: &str, name: &str) -> Option<FileId> {
        let (dir, in_package) = self.dirs.get(&file)?;
        if *in_package || module.is_empty() {
            return None;
        }
        let base = dir.join(module.replace('.', "/"));
        let mut candidates = Vec::new();
        if !name.is_empty() {
            candidates.push(base.join(format!("{name}.py")));
        }
        candidates.push(base.with_extension("py"));
        candidates.push(base.join("__init__.py"));
        candidates
            .into_iter()
            .find_map(|c| self.by_path.get(&c).copied())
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

/// The absolute module a relative import names, from the importing module. Port of
/// ast-metrics' `module.Rebase`.
fn rebase(module: &str, is_package: bool, specifier: &str) -> Option<String> {
    let level = specifier.len() - specifier.trim_start_matches('.').len();
    let mut segments: Vec<&str> = module.split('.').filter(|s| !s.is_empty()).collect();
    if !is_package {
        segments.pop()?;
    }
    if level - 1 > segments.len() {
        return None;
    }
    segments.truncate(segments.len() - (level - 1));
    Some(join(&segments.join("."), specifier.trim_start_matches('.')))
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
    fn rebasing_relative_imports() {
        assert_eq!(rebase("pkg.mod", false, ".").as_deref(), Some("pkg"));
        assert_eq!(rebase("pkg.mod", false, ".sib").as_deref(), Some("pkg.sib"));
        assert_eq!(rebase("pkg", true, ".sub").as_deref(), Some("pkg.sub"));
        assert_eq!(rebase("a.b.c", false, "..x").as_deref(), Some("a.x"));
        assert_eq!(rebase("a.b", false, "...x"), None);
        assert_eq!(rebase("mod", false, ".x").as_deref(), Some("x"));
    }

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
