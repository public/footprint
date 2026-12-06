//! Resolve TypeScript module specifiers to files.
//!
//! Ported from ast-metrics (internal/engine/typescript/deps/resolver.go and
//! typescript/module/module.go; MIT): relative specifiers are joined to the importing file's
//! directory and matched with or without an extension, with TypeScript's substitutions
//! (`./x.js` is `x.ts`) and `index` files; a bare specifier can name a module from the package
//! root (the nearest `package.json`, `tsconfig.json` or `jsconfig.json`). Additions:
//!
//! - `compilerOptions.paths` and `baseUrl` from the nearest `tsconfig.json` (following
//!   `extends`), so aliases such as `@/lib/x` resolve.
//! - Node's built-in modules are the standard library; other bare specifiers are libraries
//!   by package name (`@scope/name` or `name`), unless their first segment is a directory of
//!   the package, which makes them the project's own, unresolved.
//! - Named imports from a file that only re-exports the name (`export { X } from './x'`,
//!   `export * from './x'`) are followed to the file that declares it, as for Rust.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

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
    configs: HashMap<FileId, std::sync::Arc<Config>>,
    /// The workspace's own packages, by `package.json` name.
    packages: HashMap<String, Package>,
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
                if let Some(root) = dirs.root_above(dir) {
                    s.roots.insert(id, root);
                }
                s.configs.insert(id, dirs.config_for(dir));
                if let Some((pkg_dir, manifest)) = dirs.package_above(dir)
                    && let Some(name) = manifest.get("name").and_then(Value::as_str)
                {
                    s.packages
                        .entry(name.to_owned())
                        .or_insert_with(|| Package {
                            dir: pkg_dir,
                            manifest,
                        });
                }
            }
            s.paths.insert(id, abs);
        }
        for list in s.candidates.values_mut() {
            list.sort();
        }
        s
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
            return self.lookup(&normalise(&from.parent()?.join(spec)));
        }
        let config = self.configs.get(&file);
        if let Some(config) = config {
            for (pattern, targets) in &config.paths {
                let Some(star) = matches(pattern, spec) else {
                    continue;
                };
                for target in targets {
                    let replaced = target.to_string_lossy().replacen('*', star, 1);
                    if let Some(f) = self.lookup(&normalise(Path::new(&replaced))) {
                        return Some(f);
                    }
                }
            }
            if let Some(base) = &config.base_url
                && let Some(f) = self.lookup(&normalise(&base.join(spec)))
            {
                return Some(f);
            }
        }
        if let Some(f) = self.workspace_package(spec) {
            return Some(f);
        }
        // A module named from the package root, as ast-metrics anchors it.
        let root = self.roots.get(&file)?;
        self.lookup(&normalise(&root.join(spec)))
    }

    /// The file a specifier names in one of the workspace's own packages, by the package's
    /// `name`: its `exports`, `types` or `main` entry (with a build directory such as `dist/`
    /// read as `src/` when the built file isn't there), then `src/index` and `index`.
    fn workspace_package(&self, spec: &str) -> Option<FileId> {
        let (name, sub) = package_name(spec)?;
        let package = self.packages.get(name)?;
        let mut entries: Vec<String> = Vec::new();
        let key = if sub.is_empty() {
            ".".to_owned()
        } else {
            format!("./{sub}")
        };
        if let Some(target) = package
            .manifest
            .get("exports")
            .and_then(|e| export_target(e, &key))
        {
            entries.push(target);
        }
        if sub.is_empty() {
            for field in ["types", "typings", "module", "main"] {
                if let Some(t) = package.manifest.get(field).and_then(Value::as_str) {
                    entries.push(t.to_owned());
                }
            }
        }
        for entry in &entries {
            let entry = entry.trim_start_matches("./");
            if let Some(f) = self.lookup(&normalise(&package.dir.join(entry))) {
                return Some(f);
            }
            for build in ["dist/", "lib/", "build/", "out/"] {
                if let Some(rest) = entry.strip_prefix(build) {
                    let rest = rest.strip_suffix(".d.ts").unwrap_or(rest);
                    if let Some(f) = self.lookup(&normalise(&package.dir.join("src").join(rest))) {
                        return Some(f);
                    }
                }
            }
        }
        let sub = if sub.is_empty() { "index" } else { sub };
        self.lookup(&normalise(&package.dir.join("src").join(sub)))
            .or_else(|| self.lookup(&normalise(&package.dir.join(sub))))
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
                .is_some_and(|dir| dir.join(spec).is_file());
            return if exists {
                Target::Elsewhere
            } else {
                Target::Unresolved
            };
        }
        if let Some((name, _)) = package_name(spec)
            && self.packages.contains_key(name)
        {
            // One of the workspace's own packages, but no analysed file answers.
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
        if facts.declared.iter().any(|d| d.is(name)) {
            return None;
        }
        // `export { name } from './x'`, then `export * from './x'` that declares it.
        for import in facts.imports.iter().filter(|i| i.name == name) {
            if let Some(target) = self.find(file, &import.module) {
                return Some(self.reexported(target, name, followed).unwrap_or(target));
            }
        }
        for import in facts.imports.iter().filter(|i| i.name == "*") {
            if let Some(target) = self.find(file, &import.module) {
                if self.files[target].facts.declared.iter().any(|d| d.is(name)) {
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

impl ScopedResolver for Scoped<'_> {
    fn resolve(&self, file: FileId, import: &Import) -> Target {
        if import.module.is_empty() {
            return Target::Unresolved;
        }
        self.resolve_in(file, import, &mut Vec::new())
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

/// The file an `exports` map gives for `key` (`.` or `./sub`): a string, or the first of the
/// `types`, `import`, `default`, `require` conditions, looked through nested conditions.
fn export_target(exports: &Value, key: &str) -> Option<String> {
    fn pick(v: &Value) -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Object(m) => ["types", "import", "default", "require", "node"]
                .iter()
                .find_map(|c| m.get(*c).and_then(pick)),
            Value::Array(a) => a.iter().find_map(pick),
            _ => None,
        }
    }
    match exports {
        Value::String(s) if key == "." => Some(s.clone()),
        Value::Object(m) if m.keys().any(|k| k.starts_with('.')) => m.get(key).and_then(pick),
        Value::Object(_) if key == "." => pick(exports),
        _ => None,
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
    configs: HashMap<PathBuf, std::sync::Arc<Config>>,
    manifests: HashMap<PathBuf, Option<(PathBuf, Value)>>,
}

impl Dirs {
    /// The nearest `package.json` at or above `dir`, with its directory.
    fn package_above(&mut self, dir: &Path) -> Option<(PathBuf, Value)> {
        if let Some(found) = self.manifests.get(dir) {
            return found.clone();
        }
        let manifest = dir.join("package.json");
        let found = if manifest.is_file() {
            std::fs::read_to_string(&manifest)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| (dir.to_path_buf(), v))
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

    /// The settings of the nearest `tsconfig.json` at or above `dir`.
    fn config_for(&mut self, dir: &Path) -> std::sync::Arc<Config> {
        if let Some(found) = self.configs.get(dir) {
            return found.clone();
        }
        let tsconfig = dir.join("tsconfig.json");
        let found = if tsconfig.is_file() {
            std::sync::Arc::new(read_config(&tsconfig, 0))
        } else {
            match dir.parent() {
                Some(parent) => self.config_for(parent),
                None => std::sync::Arc::default(),
            }
        };
        self.configs.insert(dir.to_path_buf(), found.clone());
        found
    }
}

/// `baseUrl` and `paths` from a tsconfig file, following relative `extends`.
fn read_config(path: &Path, depth: usize) -> Config {
    let dir = path.parent().unwrap_or(Path::new(""));
    let Some(json) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&strip_jsonc(&t)).ok())
    else {
        return Config::default();
    };
    let mut config = match json.get("extends").and_then(Value::as_str) {
        Some(parent) if depth < 5 && is_relative(parent) => {
            let mut parent_path = dir.join(parent);
            if parent_path.extension().is_none() {
                parent_path.set_extension("json");
            }
            read_config(&parent_path, depth + 1)
        }
        _ => Config::default(),
    };
    let options = json.get("compilerOptions");
    if let Some(base) = options
        .and_then(|o| o.get("baseUrl"))
        .and_then(Value::as_str)
    {
        config.base_url = Some(normalise(&dir.join(base)));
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

/// JSON with comments and trailing commas (what tsconfig files are) to plain JSON.
fn strip_jsonc(text: &str) -> String {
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
            "./sub": "./dist/sub.js"
        });
        assert_eq!(export_target(&e, ".").as_deref(), Some("./dist/index.d.ts"));
        assert_eq!(export_target(&e, "./sub").as_deref(), Some("./dist/sub.js"));
        assert_eq!(
            export_target(&serde_json::json!("./main.js"), ".").as_deref(),
            Some("./main.js")
        );
        assert_eq!(
            export_target(&serde_json::json!({ "import": "./esm.js" }), ".").as_deref(),
            Some("./esm.js")
        );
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
