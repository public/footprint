//! Resolve Go import paths to files.
//!
//! Ported from ast-metrics (internal/engine/golang/deps/resolver.go and golang/module/
//! module.go; MIT): a package is a directory, named by the nearest `go.mod`'s module path and
//! the directory below it; an import names every non-test file of the package; an import
//! path whose first element has no dot is the standard library; for code outside any module,
//! an unambiguous suffix of a directory path. Changes from it:
//!
//! - A third-party library is named by the longest module path the importing module
//!   `require`s that prefixes the import (`golang.org/x/sync` for `golang.org/x/sync/errgroup`),
//!   not just by its first element.
//! - An import under the file's own module path that names no analysed package is
//!   unresolved, not a library or the standard library (a module path needn't have a dot).
//! - Files a build constraint keeps out of every build (`//go:build ignore`, `ignore &&
//!   linux`) aren't targets. Other constraints and GOOS/GOARCH file suffixes are not
//!   applied: the graph is one across platforms.
//! - The directory-suffix guess is only for code outside any module, so a third-party import
//!   can't land on a local directory that happens to end the same way.
//!
//! Files of the same package use each other without imports; those aren't edges.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{FileId, Index, ScopedResolver, Target};
use crate::imports::Import;
use crate::lang::Language;
use crate::measure::FileMetrics;

pub struct Scoped {
    /// Import path of a package to its non-test files.
    packages: Index,
    /// Slash-separated suffixes of package directories, for code outside any module.
    suffixes: Index,
    /// The module each file belongs to.
    modules: HashMap<FileId, std::sync::Arc<Module>>,
}

/// What footprint reads from a `go.mod`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Module {
    path: String,
    requires: Vec<String>,
}

impl Scoped {
    pub fn new(files: &[FileMetrics]) -> Self {
        let mut dirs = Dirs::default();
        let mut packages = Index::default();
        let mut suffixes = Index::default();
        let mut modules = HashMap::new();
        for (id, file) in files.iter().enumerate() {
            if file.language != Language::Go {
                continue;
            }
            let Ok(abs) = std::path::absolute(&file.path) else {
                continue;
            };
            let Some(dir) = abs.parent() else {
                continue;
            };
            // Tests and files no build includes are no package's targets.
            let is_test = file.path.ends_with("_test.go") || file.facts.excluded;
            if let Some((root, module)) = dirs.module_above(dir) {
                if !is_test {
                    let rel = dir.strip_prefix(&root).unwrap_or(Path::new(""));
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    let import_path = if rel.is_empty() {
                        module.path.clone()
                    } else {
                        format!("{}/{rel}", module.path)
                    };
                    packages.add(import_path, id);
                }
                modules.insert(id, module);
            }
            // Directory suffixes stand in for import paths only for code outside any module.
            if !is_test && !modules.contains_key(&id) {
                for suffix in dir_suffixes(Path::new(&file.path).parent().unwrap_or(Path::new("")))
                {
                    suffixes.add(suffix, id);
                }
            }
        }
        Scoped {
            packages,
            suffixes,
            modules,
        }
    }
}

impl ScopedResolver for Scoped {
    fn resolve(&self, file: FileId, import: &Import) -> Target {
        let path = import.module.as_str();
        let found = self.packages.get(path);
        if !found.is_empty() {
            return Target::Files(found);
        }
        // A relative import (GOPATH-era code) names a directory, not a package path.
        if path.starts_with("./") || path.starts_with("../") {
            return Target::Unresolved;
        }
        let module = self.modules.get(&file);
        // Checked before the standard library's rule, for module paths without a dot.
        if let Some(m) = module
            && (path == m.path || path.starts_with(&format!("{}/", m.path)))
        {
            return Target::Unresolved;
        }
        let first = path.split('/').next().unwrap_or("");
        if !first.is_empty() && !first.contains('.') {
            return Target::Std(first.to_owned());
        }
        if module.is_none() {
            for suffix in path_suffixes(path) {
                let found = self.suffixes.get_unambiguous(&suffix);
                if !found.is_empty() {
                    return Target::Files(found);
                }
            }
        }
        let required = module.and_then(|m| {
            m.requires
                .iter()
                .filter(|r| path == r.as_str() || path.starts_with(&format!("{r}/")))
                .max_by_key(|r| r.len())
        });
        match required {
            Some(r) => Target::Library(r.clone()),
            None => Target::Library(path.split('/').take(3).collect::<Vec<_>>().join("/")),
        }
    }
}

/// Suffixes of a slash path with two elements or more. Port of ast-metrics' `pathSuffixes`.
fn path_suffixes(path: &str) -> Vec<String> {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    (0..segments.len().saturating_sub(1))
        .map(|i| segments[i..].join("/"))
        .collect()
}

fn dir_suffixes(dir: &Path) -> Vec<String> {
    let joined: Vec<String> = dir
        .iter()
        .filter_map(|s| s.to_str())
        .filter(|s| !s.is_empty() && *s != "." && *s != "/")
        .map(str::to_owned)
        .collect();
    path_suffixes(&joined.join("/"))
}

/// `go.mod` files found so far, by directory.
#[derive(Default)]
struct Dirs {
    by_dir: HashMap<PathBuf, Option<(PathBuf, std::sync::Arc<Module>)>>,
}

impl Dirs {
    /// The nearest `go.mod` at or above `dir`: its directory and what it declares.
    fn module_above(&mut self, dir: &Path) -> Option<(PathBuf, std::sync::Arc<Module>)> {
        if let Some(found) = self.by_dir.get(dir) {
            return found.clone();
        }
        let found = match std::fs::read_to_string(dir.join("go.mod"))
            .ok()
            .and_then(|t| parse_go_mod(&t))
        {
            Some(module) => Some((dir.to_path_buf(), std::sync::Arc::new(module))),
            None => dir.parent().and_then(|p| self.module_above(p)),
        };
        self.by_dir.insert(dir.to_path_buf(), found.clone());
        found
    }
}

/// The module path and required modules of a `go.mod`.
fn parse_go_mod(text: &str) -> Option<Module> {
    let mut module = Module::default();
    let mut in_require = false;
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.as_slice() {
            ["module", path, ..] => module.path = path.trim_matches('"').to_owned(),
            ["require", "("] => in_require = true,
            [")"] => in_require = false,
            ["require", path, ..] => module.requires.push(path.trim_matches('"').to_owned()),
            [path, _version, ..] if in_require => {
                module.requires.push(path.trim_matches('"').to_owned())
            }
            _ => {}
        }
    }
    (!module.path.is_empty()).then_some(module)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_mod() {
        let m = parse_go_mod(
            "module example.com/fx // comment\n\ngo 1.22\n\nrequire github.com/a/b v1.0.0\n\nrequire (\n\tgolang.org/x/sync v0.7.0 // indirect\n\tgithub.com/c/d/v2 v2.1.0\n)\n",
        )
        .unwrap();
        assert_eq!(m.path, "example.com/fx");
        assert_eq!(
            m.requires,
            ["github.com/a/b", "golang.org/x/sync", "github.com/c/d/v2"]
        );
        assert_eq!(parse_go_mod("go 1.22\n"), None);
        // Variants from ast-metrics' module tests: comments and blank lines before the
        // directive, a quoted path, a word that only starts like the directive.
        let quoted = parse_go_mod("// header\n\n// more\nmodule \"example.com/q\"\n").unwrap();
        assert_eq!(quoted.path, "example.com/q");
        assert_eq!(parse_go_mod("modules example.com/x\n"), None);
    }

    #[test]
    fn suffixes() {
        assert_eq!(path_suffixes("a/b/c"), ["a/b/c", "b/c"]);
        assert!(path_suffixes("a").is_empty());
    }
}
