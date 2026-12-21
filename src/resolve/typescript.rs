//! Resolve TypeScript module specifiers to files.
//!
//! Ported from ast-metrics (internal/engine/typescript/deps/resolver.go and
//! typescript/module/module.go; MIT): relative specifiers are joined to the importing file's
//! directory and matched with or without an extension, with TypeScript's substitutions
//! (`./x.js` is `x.ts`) and `index` files. Unlike ast-metrics, a bare specifier is not tried
//! from the package root: the compiler doesn't, and the only such edge on the TypeScript
//! repository was `require("path")` landing on a `path.ts`. Additions:
//!
//! - `compilerOptions.paths` (the exact or longest-prefix pattern) and `baseUrl` from the
//!   nearest `tsconfig.json` (following `extends`), so aliases such as `@/lib/x` resolve.
//! - `package.json` `imports` (`#x`) and the `exports`, `types` or `main` of the workspace's
//!   own packages.
//! - Node's built-in modules are the standard library; other bare specifiers are libraries
//!   by package name (`@scope/name` or `name`), unless their first segment is a directory of
//!   the package, which makes them the project's own, unresolved.
//! - Named imports from a file that only re-exports the name (`export { X as Y } from './x'`,
//!   `import { X }` then `export { X }`, `export * from './x'` but never for `default`) are
//!   followed to the file that declares it, as for Rust.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::{FileId, ScopedResolver, Target, normalise};
use crate::imports::Import;
use crate::lang::Language;
use crate::measure::FileMetrics;

/// Extensions a module file can have, longest first so `.d.ts` wins over `.ts`.
const EXTENSIONS: &[&str] = &[
    ".d.mts", ".d.cts", ".d.ts", ".mts", ".cts", ".tsx", ".ts", ".jsx", ".js", ".mjs", ".cjs",
];

/// Node's built-in modules (`node:` prefixed or bare).
const NODE_BUILTINS: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "sqlite",
    "stream",
    "string_decoder",
    "sys",
    "test",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

pub struct Scoped<'a> {
    files: &'a [FileMetrics],
    /// Absolute path of each TypeScript file.
    paths: HashMap<FileId, PathBuf>,
    /// Absolute path to the file there.
    exact: HashMap<PathBuf, FileId>,
    /// Absolute path without extension (or a directory, for `index` files) to the files
    /// that can be it, best first: not an index file, then by extension.
    candidates: BTreeMap<PathBuf, Vec<(bool, usize, FileId)>>,
    /// Package root of each file.
    roots: HashMap<FileId, PathBuf>,
    /// tsconfig settings that apply to each file.
    configs: HashMap<FileId, Arc<Config>>,
    /// The workspace's own packages, by `package.json` name.
    packages: HashMap<String, Arc<Package>>,
    /// The package each file is in (its nearest `package.json`), for `imports` (`#x`).
    scopes: HashMap<FileId, Arc<Package>>,
    /// Where each tsconfig of the project puts its build output and the sources that mirror
    /// it, (`outDir`, `rootDir`), innermost output first.
    outputs: Vec<(PathBuf, PathBuf)>,
}

/// A package of the workspace: its directory and its `package.json`.
struct Package {
    dir: PathBuf,
    manifest: Value,
}

/// What footprint reads from a `tsconfig.json`.
#[derive(Debug, Default)]
struct Config {
    /// Directory bare specifiers are resolved from.
    base_url: Option<PathBuf>,
    /// Patterns (`@/*`) and the paths they map to, already absolute.
    paths: Vec<(String, Vec<PathBuf>)>,
    /// Where the build writes its output (`outDir`), absolute.
    out_dir: Option<PathBuf>,
    /// The directory the output mirrors (`rootDir`), absolute: the directory of the tsconfig
    /// that sets `outDir` when it sets none.
    root_dir: Option<PathBuf>,
}

impl Config {
    /// The `paths` entry the compiler uses for `spec`, with what its `*` matched: an exact
    /// pattern, else the matching pattern with the longest prefix before its `*`.
    fn best_path<'s>(&self, spec: &'s str) -> Option<(&'s str, &[PathBuf])> {
        if let Some((_, targets)) = self.paths.iter().find(|(p, _)| p == spec) {
            return Some(("", targets));
        }
        self.paths
            .iter()
            .filter(|(p, _)| p.contains('*'))
            .filter_map(|(p, targets)| Some((p.find('*')?, matches(p, spec)?, targets)))
            .max_by_key(|&(prefix, _, _)| prefix)
            .map(|(_, star, targets)| (star, targets.as_slice()))
    }
}

impl<'a> Scoped<'a> {
    pub fn new(files: &'a [FileMetrics]) -> Self {
        let mut s = Scoped {
            files,
            paths: HashMap::new(),
            exact: HashMap::new(),
            candidates: BTreeMap::new(),
            roots: HashMap::new(),
            configs: HashMap::new(),
            packages: HashMap::new(),
            scopes: HashMap::new(),
            outputs: Vec::new(),
        };
        let mut dirs = Dirs::default();
        for (id, file) in files.iter().enumerate() {
            if file.language.family() != Language::TypeScript {
                continue;
            }
            let Ok(abs) = std::path::absolute(&file.path) else {
                continue;
            };
            let abs = normalise(&abs);
            let Some(ext) = extension(&abs) else {
                continue;
            };
            let stem = strip(&abs, ext);
            // Lower is better: TypeScript sources, then declarations, then JavaScript.
            let priority = match ext {
                ".ts" => 0,
                ".tsx" => 1,
                ".mts" => 2,
                ".cts" => 3,
                ".d.ts" => 4,
                ".d.mts" => 5,
                ".d.cts" => 6,
                _ => 7,
            };
            s.candidates
                .entry(stem.clone())
                .or_default()
                .push((false, priority, id));
            if stem.file_name().is_some_and(|n| n == "index")
                && let Some(dir) = stem.parent()
            {
                s.candidates
                    .entry(dir.to_path_buf())
                    .or_default()
                    .push((true, priority, id));
            }
            s.exact.insert(abs.clone(), id);
            if let Some(dir) = abs.parent() {
                s.place(id, dir, &mut dirs);
            }
            s.paths.insert(id, abs);
        }
        for list in s.candidates.values_mut() {
            list.sort();
        }
        s.outputs = dirs.outputs();
        s
    }

    /// Record the package root, tsconfig and package of a file in `dir`.
    fn place(&mut self, id: FileId, dir: &Path, dirs: &mut Dirs) {
        if let Some(root) = dirs.root_above(dir) {
            self.roots.insert(id, root);
        }
        self.configs.insert(id, dirs.config_for(dir));
        let Some(package) = dirs.package_above(dir) else {
            return;
        };
        if let Some(name) = package.manifest.get("name").and_then(Value::as_str) {
            self.packages
                .entry(name.to_owned())
                .or_insert_with(|| package.clone());
        }
        self.scopes.insert(id, package);
    }

    fn resolve_in(
        &self,
        file: FileId,
        import: &Import,
        followed: &mut Vec<(FileId, String)>,
    ) -> Target {
        let spec = import.module.as_str();
        let found = self.find(file, spec);
        let Some(target) = found else {
            return self.classify(file, spec);
        };
        if !import.name.is_empty()
            && import.name != "*"
            && let Some(defining) = self.reexported(target, &import.name, followed)
        {
            return Target::Files(vec![defining]);
        }
        Target::Files(vec![target])
    }

    /// The file a specifier names, if it is one of the analysed files.
    fn find(&self, file: FileId, spec: &str) -> Option<FileId> {
        let from = self.paths.get(&file)?;
        if is_relative(spec) {
            return self.lookup_source(&normalise(&from.parent()?.join(spec)));
        }
        if let Some(config) = self.configs.get(&file) {
            // Only the best `paths` pattern is tried, as the compiler does.
            if let Some((star, targets)) = config.best_path(spec) {
                for target in targets {
                    let replaced = target.to_string_lossy().replacen('*', star, 1);
                    if let Some(f) = self.lookup_source(&normalise(Path::new(&replaced))) {
                        return Some(f);
                    }
                }
            }
            if let Some(base) = &config.base_url
                && let Some(f) = self.lookup_source(&normalise(&base.join(spec)))
            {
                return Some(f);
            }
        }
        if spec.starts_with('#') {
            return self.subpath_import(file, spec);
        }
        // No fallback to the package root: without `baseUrl` the compiler reads a bare
        // specifier as a package, so `import debug from 'debug'` is never a root `debug.ts`.
        self.workspace_package(spec)
    }

    /// The file a `#x` specifier names through the `imports` of the importing file's
    /// `package.json`: a file of the package, or a module it names.
    fn subpath_import(&self, file: FileId, spec: &str) -> Option<FileId> {
        let package = self.scopes.get(&file)?;
        let imports = package.manifest.get("imports")?;
        subpath_targets(imports, spec).iter().find_map(|t| {
            if t.starts_with("./") {
                self.package_file(package, t)
            } else {
                self.workspace_package(t)
            }
        })
    }

    /// The analysed file an entry of a package's manifest names (`./dist/x.js`), reading a
    /// build directory such as `dist/` as `src/` when the built file isn't there.
    fn package_file(&self, package: &Package, entry: &str) -> Option<FileId> {
        let entry = entry.trim_start_matches("./");
        if let Some(f) = self.lookup(&normalise(&package.dir.join(entry))) {
            return Some(f);
        }
        ["dist/", "lib/", "build/", "out/"]
            .iter()
            .find_map(|build| {
                let rest = entry.strip_prefix(build)?;
                let rest = rest.strip_suffix(".d.ts").unwrap_or(rest);
                self.lookup(&normalise(&package.dir.join("src").join(rest)))
            })
    }

    /// The file a specifier names in one of the workspace's own packages, by the package's
    /// `name`: its `exports`, `types` or `main` entry (with a build directory such as `dist/`
    /// read as `src/` when the built file isn't there), then `src/index` and `index`.
    fn workspace_package(&self, spec: &str) -> Option<FileId> {
        let (name, sub) = package_name(spec)?;
        let package = self.packages.get(name)?;
        let key = if sub.is_empty() {
            ".".to_owned()
        } else {
            format!("./{sub}")
        };
        let mut entries: Vec<String> = package
            .manifest
            .get("exports")
            .map(|e| export_targets(e, &key))
            .unwrap_or_default();
        if sub.is_empty() {
            for field in ["types", "typings", "module", "main"] {
                if let Some(t) = package.manifest.get(field).and_then(Value::as_str) {
                    entries.push(t.to_owned());
                }
            }
        }
        if let Some(f) = entries.iter().find_map(|e| self.package_file(package, e)) {
            return Some(f);
        }
        let sub = if sub.is_empty() { "index" } else { sub };
        self.lookup(&normalise(&package.dir.join("src").join(sub)))
            .or_else(|| self.lookup(&normalise(&package.dir.join(sub))))
    }

    /// The analysed file at `path`, or, for a path into a tsconfig's `outDir` that holds no
    /// analysed file (the build output isn't in the repository), the source it is built from:
    /// the same path under that tsconfig's `rootDir` (`out/gen/src/x.js` is `src/x.ts`).
    fn lookup_source(&self, path: &Path) -> Option<FileId> {
        self.lookup(path).or_else(|| {
            self.outputs.iter().find_map(|(out, root)| {
                let rest = path.strip_prefix(out).ok()?;
                self.lookup(&normalise(&root.join(rest)))
            })
        })
    }

    /// The analysed file at `path`: exactly, with an extension added or substituted, or the
    /// directory's `index` file.
    fn lookup(&self, path: &Path) -> Option<FileId> {
        let requested = extension(path);
        if requested.is_some()
            && let Some(&f) = self.exact.get(path)
        {
            return Some(f);
        }
        let stem = match requested {
            Some(ext) => strip(path, ext),
            None => path.to_path_buf(),
        };
        let candidates = self.candidates.get(&stem)?;
        candidates
            .iter()
            .find(|(_, _, f)| match requested {
                None => true,
                Some(req) => {
                    let ext = extension(&self.paths[f]).unwrap_or("");
                    substitutes(req, ext)
                }
            })
            .map(|&(_, _, f)| f)
    }

    /// A specifier that names no analysed file.
    fn classify(&self, file: FileId, spec: &str) -> Target {
        if is_relative(spec) {
            let exists = self
                .paths
                .get(&file)
                .and_then(|p| p.parent())
                .is_some_and(|dir| on_disk(&normalise(&dir.join(spec))));
            return if exists {
                Target::Elsewhere
            } else {
                Target::Unresolved
            };
        }
        if spec.starts_with('#') {
            return self.classify_subpath_import(file, spec);
        }
        if let Some((name, sub)) = package_name(spec)
            && let Some(package) = self.packages.get(name)
        {
            // One of the workspace's own packages, but no analysed file answers: an export
            // that isn't code (`./tuning` to a `.json`), or unresolved.
            let key = if sub.is_empty() {
                ".".to_owned()
            } else {
                format!("./{sub}")
            };
            let exports = package.manifest.get("exports");
            let targets = exports.map(|e| export_targets(e, &key)).unwrap_or_default();
            if targets.iter().any(|t| package.dir.join(t).is_file()) {
                return Target::Elsewhere;
            }
            return Target::Unresolved;
        }
        let bare = spec.strip_prefix("node:").unwrap_or(spec);
        let first = bare.split('/').next().unwrap_or("");
        if spec.starts_with("node:") || NODE_BUILTINS.contains(&first) {
            return Target::Std(first.to_owned());
        }
        if first.starts_with('@') {
            return Target::Library(package_name(spec).map_or(spec, |(n, _)| n).to_owned());
        }
        if first.is_empty() || first.contains(':') {
            return Target::Library(spec.to_owned());
        }
        match self.roots.get(&file) {
            Some(root) if root.join(first).is_dir() => Target::Unresolved,
            _ => Target::Library(first.to_owned()),
        }
    }

    /// A `#x` specifier that names no analysed file: a package it maps to, a file that isn't
    /// code, or the package's own, unresolved (a `#` specifier never names a package itself).
    fn classify_subpath_import(&self, file: FileId, spec: &str) -> Target {
        let Some(package) = self.scopes.get(&file) else {
            return Target::Unresolved;
        };
        let targets = package
            .manifest
            .get("imports")
            .map(|i| subpath_targets(i, spec))
            .unwrap_or_default();
        for target in &targets {
            if target.starts_with("./") {
                if on_disk(&normalise(&package.dir.join(target))) {
                    return Target::Elsewhere;
                }
            } else if !target.starts_with('#') {
                return self.classify(file, target);
            }
        }
        Target::Unresolved
    }

    /// When `file` doesn't declare `name` but re-exports it, the file that does.
    fn reexported(
        &self,
        file: FileId,
        name: &str,
        followed: &mut Vec<(FileId, String)>,
    ) -> Option<FileId> {
        if followed.iter().any(|(f, n)| *f == file && n == name) {
            return None;
        }
        followed.push((file, name.to_owned()));
        let facts = &self.files[file].facts;
        let declares = |f: FileId, n: &str| self.files[f].facts.declared.iter().any(|d| d.is(n));
        if declares(file, name) {
            return None;
        }
        // `export { x as name } from './m'`, or `export { x as name }` of an imported `x`.
        for export in facts.exports.iter().filter(|e| e.name == name) {
            let (module, inner) = match &export.from {
                Some(module) => (module.as_str(), export.local.as_str()),
                None if declares(file, &export.local) => return None,
                None => match facts
                    .imports
                    .iter()
                    .find(|i| i.binds.as_deref() == Some(export.local.as_str()))
                {
                    Some(i) => (i.module.as_str(), i.name.as_str()),
                    None => continue,
                },
            };
            if let Some(target) = self.find(file, module) {
                if inner.is_empty() {
                    return Some(target);
                }
                return Some(self.reexported(target, inner, followed).unwrap_or(target));
            }
        }
        // `export * from './m'` where `m` has it; never `default`.
        if name == "default" {
            return None;
        }
        let stars = facts.exports.iter().filter(|e| e.local == "*");
        for module in stars.filter_map(|e| e.from.as_deref()) {
            if let Some(target) = self.find(file, module) {
                if declares(target, name) {
                    return Some(target);
                }
                if let Some(deeper) = self.reexported(target, name, followed) {
                    return Some(deeper);
                }
            }
        }
        None
    }
}

impl Scoped<'_> {
    /// Whether `import` is the first of its file's imports of its module.
    fn first_of_module(&self, file: FileId, import: &Import) -> bool {
        let imports = &self.files[file].facts.imports;
        imports
            .iter()
            .find(|i| i.module == import.module)
            .is_none_or(|i| i.name == import.name)
    }
}

impl ScopedResolver for Scoped<'_> {
    fn resolve(&self, file: FileId, import: &Import) -> Target {
        if import.module.is_empty() {
            return Target::Unresolved;
        }
        match self.resolve_in(file, import, &mut Vec::new()) {
            // One import statement names several names, each an import: count the module
            // as unresolved once, at its first name.
            Target::Unresolved if !self.first_of_module(file, import) => Target::Elsewhere,
            target => target,
        }
    }
}

/// A bare specifier split into its package name (`@scope/name` or `name`) and the path
/// inside the package.
fn package_name(spec: &str) -> Option<(&str, &str)> {
    if is_relative(spec) || spec.starts_with('/') {
        return None;
    }
    let mut cut = spec.match_indices('/').map(|(i, _)| i);
    let end = if spec.starts_with('@') {
        cut.nth(1)
    } else {
        cut.next()
    };
    Some(match end {
        Some(i) => (&spec[..i], &spec[i + 1..]),
        None => (spec, ""),
    })
}

/// The files an `exports` map can give for `key` (`.` or `./sub`), best first.
fn export_targets(exports: &Value, key: &str) -> Vec<String> {
    match exports {
        Value::Object(m) if m.keys().any(|k| k.starts_with('.')) => subpath_targets(exports, key),
        _ if key == "." => conditions(exports, ""),
        _ => Vec::new(),
    }
}

/// The targets a map of subpaths (`exports` keyed by `./x`, `imports` keyed by `#x`) gives
/// for `key`: its own entry, else the pattern (`./x/*`, `#x/*`) with the longest prefix, its
/// `*` replaced by what it matched, which may not step out with `..` or `.`.
fn subpath_targets(map: &Value, key: &str) -> Vec<String> {
    let Some(map) = map.as_object() else {
        return Vec::new();
    };
    if let Some(v) = map.get(key) {
        return conditions(v, "");
    }
    map.iter()
        .filter_map(|(pattern, v)| {
            let (prefix, suffix) = pattern.split_once('*')?;
            let star = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
            let steps = star.split('/').any(|s| s == ".." || s == ".");
            (!steps).then_some((prefix.len(), pattern.len(), star, v))
        })
        .max_by_key(|&(prefix, len, _, _)| (prefix, len))
        .map(|(_, _, star, v)| conditions(v, star))
        .unwrap_or_default()
}

/// The paths a target gives, `*` replaced by `star`: a string, or under conditions `types`,
/// `import`, `default`, `require`, `node` and then any other (`browser`), nested or in a
/// fallback array, in that order. Which conditions a build sets isn't known, so all are tried.
fn conditions(v: &Value, star: &str) -> Vec<String> {
    const ORDER: &[&str] = &["types", "import", "default", "require", "node"];
    match v {
        Value::String(s) => vec![s.replace('*', star)],
        Value::Array(a) => a.iter().flat_map(|v| conditions(v, star)).collect(),
        Value::Object(m) => {
            let known = ORDER.iter().filter_map(|c| m.get(*c));
            let other = m.iter().filter(|(k, _)| !ORDER.contains(&k.as_str()));
            known
                .chain(other.map(|(_, v)| v))
                .flat_map(|v| conditions(v, star))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn is_relative(spec: &str) -> bool {
    spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../")
}

fn extension(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    EXTENSIONS.iter().copied().find(|e| name.ends_with(e))
}

fn strip(path: &Path, ext: &str) -> PathBuf {
    let s = path.to_string_lossy();
    PathBuf::from(&s[..s.len() - ext.len()])
}

/// Whether a file `path` names is on disk, read or not (a vendored `x.ts` for `./x.js`): as
/// written, with an extension substituted or added, or a directory's `index` file.
fn on_disk(path: &Path) -> bool {
    if path.is_file() {
        return true;
    }
    let requested = extension(path);
    let stem = requested.map_or_else(|| path.to_path_buf(), |ext| strip(path, ext));
    let with = |base: &Path, ext: &str| {
        let mut name = base.as_os_str().to_owned();
        name.push(ext);
        PathBuf::from(name).is_file()
    };
    EXTENSIONS.iter().any(|ext| match requested {
        Some(req) => substitutes(req, ext) && with(&stem, ext),
        None => with(&stem, ext) || with(&stem.join("index"), ext),
    })
}

/// Whether a file with extension `actual` answers an import written with `requested`.
/// TypeScript lets `./x.js` name `x.ts`. Port of ast-metrics' `isExtensionSubstitution`.
fn substitutes(requested: &str, actual: &str) -> bool {
    requested == actual
        || match requested {
            ".js" => matches!(actual, ".ts" | ".tsx" | ".d.ts"),
            ".jsx" => matches!(actual, ".tsx" | ".d.ts"),
            ".mjs" => matches!(actual, ".mts" | ".d.mts"),
            ".cjs" => matches!(actual, ".cts" | ".d.cts"),
            _ => false,
        }
}

/// What `*` stands for when `spec` matches a `paths` pattern; `Some("")` for an exact match.
fn matches<'s>(pattern: &str, spec: &'s str) -> Option<&'s str> {
    match pattern.split_once('*') {
        None => (pattern == spec).then_some(""),
        Some((prefix, suffix)) => spec
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(suffix)),
    }
}

/// Facts about directories, looked up once each.
#[derive(Default)]
struct Dirs {
    roots: HashMap<PathBuf, Option<PathBuf>>,
    configs: HashMap<PathBuf, Arc<Config>>,
    manifests: HashMap<PathBuf, Option<Arc<Package>>>,
}

impl Dirs {
    /// The nearest `package.json` at or above `dir`, with its directory.
    fn package_above(&mut self, dir: &Path) -> Option<Arc<Package>> {
        if let Some(found) = self.manifests.get(dir) {
            return found.clone();
        }
        let manifest = dir.join("package.json");
        let found = if manifest.is_file() {
            std::fs::read_to_string(&manifest)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|manifest| {
                    Arc::new(Package {
                        dir: dir.to_path_buf(),
                        manifest,
                    })
                })
        } else {
            dir.parent().and_then(|p| self.package_above(p))
        };
        self.manifests.insert(dir.to_path_buf(), found.clone());
        found
    }

    /// The nearest directory at or above `dir` with a package or project manifest.
    fn root_above(&mut self, dir: &Path) -> Option<PathBuf> {
        if let Some(found) = self.roots.get(dir) {
            return found.clone();
        }
        let found = if ["package.json", "tsconfig.json", "jsconfig.json"]
            .iter()
            .any(|m| dir.join(m).is_file())
        {
            Some(dir.to_path_buf())
        } else {
            dir.parent().and_then(|p| self.root_above(p))
        };
        self.roots.insert(dir.to_path_buf(), found.clone());
        found
    }

    /// The (`outDir`, `rootDir`) of every tsconfig read, each once, innermost output first.
    fn outputs(&self) -> Vec<(PathBuf, PathBuf)> {
        let mut seen = std::collections::HashSet::new();
        let mut outputs: Vec<(PathBuf, PathBuf)> = self
            .configs
            .values()
            .filter(|c| seen.insert(Arc::as_ptr(c)))
            .filter_map(|c| Some((c.out_dir.clone()?, c.root_dir.clone()?)))
            .collect();
        outputs.sort_by(|a, b| {
            let depth = |p: &PathBuf| p.components().count();
            depth(&b.0).cmp(&depth(&a.0)).then_with(|| a.cmp(b))
        });
        outputs.dedup();
        outputs
    }

    /// The settings of the nearest `tsconfig.json` (or `jsconfig.json`) at or above `dir`.
    fn config_for(&mut self, dir: &Path) -> Arc<Config> {
        if let Some(found) = self.configs.get(dir) {
            return found.clone();
        }
        // A JavaScript project's `jsconfig.json` counts where there is no `tsconfig.json`.
        let file = ["tsconfig.json", "jsconfig.json"]
            .iter()
            .map(|name| dir.join(name))
            .find(|f| f.is_file());
        let found = match (file, dir.parent()) {
            (Some(file), _) => Arc::new(read_config(&file, 0)),
            (None, Some(parent)) => self.config_for(parent),
            (None, None) => Arc::default(),
        };
        self.configs.insert(dir.to_path_buf(), found.clone());
        found
    }
}

/// `baseUrl`, `paths`, `outDir` and `rootDir` from a tsconfig file, following relative
/// `extends`.
fn read_config(path: &Path, depth: usize) -> Config {
    let dir = path.parent().unwrap_or(Path::new(""));
    let Some(json) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&strip_jsonc(&t)).ok())
    else {
        return Config::default();
    };
    // `extends` is a file or (since TypeScript 5.0) a list of them, later ones winning.
    let parents: Vec<&str> = match json.get("extends") {
        Some(Value::String(s)) => vec![s],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let mut config = Config::default();
    for parent in parents.into_iter().filter(|p| depth < 5 && is_relative(p)) {
        let inherited = read_config(&extended_path(&dir.join(parent)), depth + 1);
        if inherited.base_url.is_some() {
            config.base_url = inherited.base_url;
        }
        if !inherited.paths.is_empty() {
            config.paths = inherited.paths;
        }
        if inherited.out_dir.is_some() {
            config.out_dir = inherited.out_dir;
        }
        if inherited.root_dir.is_some() {
            config.root_dir = inherited.root_dir;
        }
    }
    let options = json.get("compilerOptions");
    if let Some(base) = options
        .and_then(|o| o.get("baseUrl"))
        .and_then(Value::as_str)
    {
        config.base_url = Some(normalise(&dir.join(base)));
    }
    // Each is relative to the file that sets it. Without a `rootDir` the output mirrors the
    // directory of the tsconfig that has the `outDir`.
    let directory = |name: &str| {
        options
            .and_then(|o| o.get(name))
            .and_then(Value::as_str)
            .map(|d| normalise(&dir.join(d)))
    };
    if let Some(out) = directory("outDir") {
        config.out_dir = Some(out);
        config.root_dir = Some(
            directory("rootDir")
                .or(config.root_dir.take())
                .unwrap_or_else(|| normalise(dir)),
        );
    } else if let Some(root) = directory("rootDir") {
        config.root_dir = Some(root);
    }
    if let Some(paths) = options
        .and_then(|o| o.get("paths"))
        .and_then(Value::as_object)
    {
        // Since TypeScript 4.1, `paths` are relative to `baseUrl` if set, else to this file.
        let from = config.base_url.clone().unwrap_or_else(|| dir.to_path_buf());
        config.paths = paths
            .iter()
            .map(|(pattern, targets)| {
                let targets = targets
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|t| normalise(&from.join(t)))
                            .collect()
                    })
                    .unwrap_or_default();
                (pattern.clone(), targets)
            })
            .collect();
    }
    config
}

/// The file an `extends` entry names: as written if it exists, else with `.json` added
/// (`./tsconfig.base` is `tsconfig.base.json`), as the compiler looks for it.
fn extended_path(path: &Path) -> PathBuf {
    if path.is_file() || path.to_string_lossy().ends_with(".json") {
        return path.to_path_buf();
    }
    let mut with_json = path.as_os_str().to_owned();
    with_json.push(".json");
    PathBuf::from(with_json)
}

/// JSON with comments and trailing commas (what tsconfig files are) to plain JSON.
pub(crate) fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => {
                    if let Some(n) = chars.next() {
                        out.push(n);
                    }
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for n in chars.by_ref() {
                    if last == '*' && n == '/' {
                        break;
                    }
                    last = n;
                }
            }
            _ => out.push(c),
        }
    }
    // Trailing commas: a comma followed only by whitespace before `}` or `]`.
    let mut cleaned = String::with_capacity(out.len());
    let bytes: Vec<char> = out.chars().collect();
    let mut in_string = false;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if in_string {
            cleaned.push(c);
            if c == '\\' && i + 1 < bytes.len() {
                cleaned.push(bytes[i + 1]);
                i += 1;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            cleaned.push(c);
        } else if c == ',' {
            let next = bytes[i + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                cleaned.push(c);
            }
        } else {
            cleaned.push(c);
        }
        i += 1;
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_substitution() {
        assert!(substitutes(".js", ".ts"));
        assert!(substitutes(".js", ".tsx"));
        assert!(substitutes(".mjs", ".mts"));
        assert!(!substitutes(".ts", ".js"));
        assert!(substitutes(".ts", ".ts"));
    }

    #[test]
    fn path_patterns() {
        assert_eq!(matches("@/*", "@/lib/x"), Some("lib/x"));
        assert_eq!(matches("~utils", "~utils"), Some(""));
        assert_eq!(matches("@/*", "lodash"), None);
        assert_eq!(matches("*.svg", "logo.svg"), Some("logo"));
    }

    #[test]
    fn package_names() {
        assert_eq!(package_name("react"), Some(("react", "")));
        assert_eq!(package_name("lodash/fp/map"), Some(("lodash", "fp/map")));
        assert_eq!(package_name("@scope/pkg"), Some(("@scope/pkg", "")));
        assert_eq!(
            package_name("@scope/pkg/sub/x"),
            Some(("@scope/pkg", "sub/x"))
        );
        assert_eq!(package_name("./x"), None);
    }

    #[test]
    fn exports_maps() {
        let e = serde_json::json!({
            ".": { "types": "./dist/index.d.ts", "default": "./dist/index.js" },
            "./sub": "./dist/sub.js",
            "./format/*": { "types": "./dist/*.format.d.ts" },
            "./format/x/*": "./x/*.ts"
        });
        let first = |e: &Value, k: &str| export_targets(e, k).into_iter().next();
        assert_eq!(first(&e, ".").as_deref(), Some("./dist/index.d.ts"));
        assert_eq!(first(&e, "./sub").as_deref(), Some("./dist/sub.js"));
        assert_eq!(
            first(&e, "./format/json").as_deref(),
            Some("./dist/json.format.d.ts")
        );
        // The longest prefix wins.
        assert_eq!(first(&e, "./format/x/y").as_deref(), Some("./x/y.ts"));
        assert_eq!(first(&e, "./other"), None);
        assert_eq!(
            first(&serde_json::json!("./main.js"), ".").as_deref(),
            Some("./main.js")
        );
        assert_eq!(
            first(&serde_json::json!({ "import": "./esm.js" }), ".").as_deref(),
            Some("./esm.js")
        );
    }

    #[test]
    fn subpath_imports() {
        let i = serde_json::json!({
            "#dep": { "node": "dep-native", "default": "./lib/dep.js" },
            "#internals/*": "./src/internals/*.ts",
            "#c/*": { "node": "./dist/*.js", "browser": "./src/*.ts" }
        });
        assert_eq!(subpath_targets(&i, "#dep"), ["./lib/dep.js", "dep-native"]);
        assert_eq!(
            subpath_targets(&i, "#internals/used"),
            ["./src/internals/used.ts"]
        );
        assert_eq!(subpath_targets(&i, "#c/a"), ["./dist/a.js", "./src/a.ts"]);
        assert!(subpath_targets(&i, "#none").is_empty());
    }

    #[test]
    fn paths_take_the_longest_prefix() {
        let config = Config {
            base_url: None,
            paths: vec![
                ("*".into(), vec![PathBuf::from("/typos/*")]),
                ("gewoon/*".into(), vec![PathBuf::from("/common/*")]),
                ("exact".into(), vec![PathBuf::from("/e")]),
            ],
            ..Config::default()
        };
        let best = |s| config.best_path(s).map(|(star, t)| (star, t[0].clone()));
        assert_eq!(
            best("gewoon/wood"),
            Some(("wood", PathBuf::from("/common/*")))
        );
        assert_eq!(best("other"), Some(("other", PathBuf::from("/typos/*"))));
        assert_eq!(best("exact"), Some(("", PathBuf::from("/e"))));
    }

    #[test]
    fn files_on_disk_with_substitutions() {
        // Files fp may not read: `./x.js` is `x.ts`, `./dir` its `index.ts`.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ts_cases");
        assert!(on_disk(&dir.join("barrel/main.js")));
        assert!(on_disk(&dir.join("barrel/main")));
        assert!(on_disk(&dir.join("subpath_imports/libs/mies")));
        assert!(on_disk(&dir.join("subpath_imports/src/data.json")));
        assert!(!on_disk(&dir.join("barrel/main.cjs")));
        assert!(!on_disk(&dir.join("barrel/missing.js")));
    }

    #[test]
    fn jsonc() {
        let text = "{\n  // comment\n  \"a\": \"http://x\", /* block */\n  \"b\": [1, 2,],\n}\n";
        let v: Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(v["a"], "http://x");
        assert_eq!(v["b"], serde_json::json!([1, 2]));
    }

    #[test]
    fn extensions() {
        assert_eq!(extension(Path::new("a/b.d.ts")), Some(".d.ts"));
        assert_eq!(extension(Path::new("a/b.ts")), Some(".ts"));
        assert_eq!(extension(Path::new("a/b")), None);
    }
}
