//! What the Rust resolver reads from Cargo manifests: each package's targets, edition and
//! dependencies, and where a file sits among its package's crates.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use toml::{Table, Value};

use super::super::normalise;

/// Where a file sits in its crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Location {
    /// The crate target the file belongs to: its package directory and target root.
    pub krate: String,
    /// The module path inside it, `::`-separated; empty for the crate root.
    pub module: String,
    /// The package is on the 2015 edition, where `use a::b` starts at the crate root.
    pub edition_2015: bool,
    /// The package's directory, as `Packages` knows it.
    pub package: PathBuf,
    /// For a file directly in a target directory (`src/bin`, `tests`, `benches`,
    /// `examples`), the key of that directory's shared module tree. The file's own crate
    /// root is separate; it can still declare the shared helper modules and sibling roots.
    pub shared: Option<String>,
}

/// A dependency of a package, as its manifest declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Dep {
    /// A package at this directory (`path = "…"`, or a `[patch]` naming one).
    Path(PathBuf),
    /// A package from a registry or git: a library, by the name the code uses.
    Elsewhere,
}

/// What footprint needs from a package's `Cargo.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Package {
    /// The library crate name as written in paths (`-` becomes `_`).
    pub lib: String,
    /// `edition` is 2015 or unset (Cargo's default). An inherited edition
    /// (`edition.workspace = true`) is taken to be a later one.
    pub edition_2015: bool,
    /// The library's root file relative to the package (`[lib] path`), else `src/lib.rs`.
    pub lib_path: String,
    /// Binary roots named with `[[bin]] path`, relative to the package.
    pub bin_paths: Vec<String>,
    /// Dependencies (normal, dev and build, of every target) by the name the package's code
    /// uses for them: the key, `-` as `_`.
    pub deps: HashMap<String, Dep>,
}

impl Package {
    /// The directory of the library's root, relative to the package.
    pub fn lib_dir(&self) -> &str {
        parent(&self.lib_path)
    }
}

/// The directory part of a relative path; `.` when there is none.
fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[..i],
        None => ".",
    }
}

/// The crate key of a target rooted in `root_dir` of the package at `dir`.
pub(super) fn crate_key(dir: &Path, root_dir: &str) -> String {
    format!("{}#{root_dir}", dir.display())
}

/// Cargo packages found so far, by directory.
#[derive(Default)]
pub(super) struct Packages {
    /// Directory to the package there, if the directory holds one.
    by_dir: HashMap<PathBuf, Option<Package>>,
    /// Directory to the parsed manifest of the workspace there, if it holds one.
    workspaces: HashMap<PathBuf, Option<Table>>,
}

impl Packages {
    /// The file's crate target and module.
    pub fn locate(&mut self, path: &Path) -> Option<Location> {
        // Absolute, so a package above the directory fp was started in is still found.
        let path = normalise(&std::path::absolute(path).ok()?);
        let mut dir = path.parent();
        while let Some(d) = dir {
            if let Some(package) = self.package_at(d) {
                let rel = path.strip_prefix(d).ok()?;
                let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
                let is_target_dir = |sub: &str| d.join(sub).join("main.rs").is_file();
                return Some(place(d, &parts, &package, is_target_dir));
            }
            dir = d.parent();
        }
        None
    }

    /// The Cargo package in `dir`, if there is one.
    pub fn package_at(&mut self, dir: &Path) -> Option<Package> {
        if let Some(found) = self.by_dir.get(dir) {
            return found.clone();
        }
        let found = std::fs::read_to_string(dir.join("Cargo.toml"))
            .ok()
            .and_then(|m| m.parse::<Table>().ok())
            .and_then(|m| {
                let workspace = self.workspace_above(dir, &m);
                package(&m, dir, workspace.as_ref())
            });
        self.by_dir.insert(dir.to_path_buf(), found.clone());
        found
    }

    /// The workspace a package belongs to: its own manifest if that has `[workspace]`, else
    /// `package.workspace`, else the nearest directory above with a `[workspace]` manifest.
    fn workspace_above(&mut self, dir: &Path, manifest: &Table) -> Option<(PathBuf, Table)> {
        if manifest.contains_key("workspace") {
            return Some((dir.to_path_buf(), manifest.clone()));
        }
        let named = manifest
            .get("package")
            .and_then(|p| p.get("workspace"))
            .and_then(Value::as_str);
        if let Some(rel) = named {
            let root = normalise(&dir.join(rel));
            return self.workspace_at(&root).map(|t| (root, t));
        }
        let mut up = dir.parent();
        while let Some(d) = up {
            if let Some(t) = self.workspace_at(d) {
                return Some((d.to_path_buf(), t));
            }
            up = d.parent();
        }
        None
    }

    fn workspace_at(&mut self, dir: &Path) -> Option<Table> {
        if let Some(found) = self.workspaces.get(dir) {
            return found.clone();
        }
        let found = std::fs::read_to_string(dir.join("Cargo.toml"))
            .ok()
            .and_then(|m| m.parse::<Table>().ok())
            .filter(|m| m.contains_key("workspace"));
        self.workspaces.insert(dir.to_path_buf(), found.clone());
        found
    }
}

/// A file's crate target and module from its path inside its package (`parts`).
///
/// A root named by `[lib] path` or `[[bin]] path` is the root of a crate rooted in its
/// directory, which holds that crate's modules. Under `src/bin`, `tests`, `benches` and
/// `examples`, each file directly inside is its own crate root, and so is each subdirectory
/// with a `main.rs` (`is_target_dir` says which), as Cargo discovers targets. Other
/// subdirectories (`tests/common/`) are modules the roots share.
fn place(
    dir: &Path,
    parts: &[&str],
    package: &Package,
    is_target_dir: impl Fn(&str) -> bool,
) -> Location {
    let at = |root: &str, module: String| Location {
        krate: crate_key(dir, root),
        module,
        edition_2015: package.edition_2015,
        package: dir.to_path_buf(),
        shared: None,
    };
    let target = |root: &str, rest: &[&str]| {
        let location = |key: String, module: String, shared: Option<String>| Location {
            krate: crate_key(dir, &key),
            module,
            edition_2015: package.edition_2015,
            package: dir.to_path_buf(),
            shared,
        };
        match rest {
            [] => at(root, String::new()),
            // A file directly in a target directory is its own crate root. Its sibling
            // files and helper modules live in the directory's shared module tree.
            [file] => location(
                format!("{root}/{file}"),
                String::new(),
                Some(crate_key(dir, root)),
            ),
            // A subdirectory with `main.rs` is its own crate: everything under it is that
            // crate's module tree, not the directory's shared one.
            [name, inner @ ..] if is_target_dir(&format!("{root}/{name}")) => {
                location(format!("{root}/{name}"), module_of(inner), None)
            }
            _ => at(root, module_of(rest)),
        }
    };
    let rel = parts.join("/");
    let roots = || std::iter::once(&package.lib_path).chain(&package.bin_paths);
    if roots().any(|r| *r == rel) {
        // Targets named in the manifest normally share their directory's tree (a library
        // and binary in `src`), except under the target directories, where each target has
        // its own tree as Cargo discovers them.
        return match parts {
            ["src", "bin", rest @ ..] => target("src/bin", rest),
            [dir @ ("tests" | "benches" | "examples"), rest @ ..] => target(dir, rest),
            _ => at(parent(&rel), String::new()),
        };
    }
    match parts {
        ["src", "bin", rest @ ..] => return target("src/bin", rest),
        [dir @ ("tests" | "benches" | "examples"), rest @ ..] => return target(dir, rest),
        ["build.rs"] => return at(&rel, String::new()),
        _ => {}
    }
    // The deepest target directory holding the file, `src` by default.
    let mut dirs: Vec<&str> = roots().map(|r| parent(r)).collect();
    dirs.push("src");
    dirs.sort_by_key(|d| std::cmp::Reverse(d.len()));
    for root in dirs {
        let rest = if root == "." {
            Some(parts)
        } else {
            let depth = root.split('/').count();
            (parts.len() > depth && parts[..depth].join("/") == root).then(|| &parts[depth..])
        };
        if let Some(rest) = rest {
            return at(root, module_of(rest));
        }
    }
    at(&rel, String::new())
}

/// The module a file under a source root is, from its path: `a/b.rs` and `a/b/mod.rs` are
/// `a::b`; `lib.rs` and `main.rs` are the root.
pub(super) fn module_of(rest: &[&str]) -> String {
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

/// The package a manifest at `dir` declares, or `None` for a manifest without `[package]` (a
/// virtual workspace). `workspace` is the workspace's directory and manifest, for inherited
/// dependencies and `[patch]`.
fn package(manifest: &Table, dir: &Path, workspace: Option<&(PathBuf, Table)>) -> Option<Package> {
    let pkg = manifest.get("package")?.as_table()?;
    let name = pkg.get("name")?.as_str()?.replace('-', "_");
    let edition_2015 = match pkg.get("edition") {
        Some(Value::String(e)) => e == "2015",
        Some(Value::Table(_)) => false,
        _ => true,
    };
    let lib = manifest.get("lib");
    let bin_paths = match manifest.get("bin") {
        Some(Value::Array(bins)) => bins
            .iter()
            .filter_map(|b| str_of(Some(b), "path"))
            .map(clean)
            .collect(),
        _ => Vec::new(),
    };
    Some(Package {
        lib: str_of(lib, "name").map_or(name, |n| n.replace('-', "_")),
        edition_2015,
        lib_path: str_of(lib, "path").map_or_else(|| "src/lib.rs".to_owned(), clean),
        bin_paths,
        deps: dependencies(manifest, dir, workspace),
    })
}

/// The string at `key` of a table, if there is one.
fn str_of<'a>(table: Option<&'a Value>, key: &str) -> Option<&'a str> {
    table?.get(key)?.as_str()
}

/// A relative path as written in a manifest, without `./`.
fn clean(path: &str) -> String {
    normalise(Path::new(path)).to_string_lossy().into_owned()
}

/// Every dependency table of a manifest: `[dependencies]`, `[dev-dependencies]` and
/// `[build-dependencies]`, plain and under `[target.'…']`.
fn dependency_tables(manifest: &Table) -> Vec<&Table> {
    const KINDS: [&str; 4] = [
        "dependencies",
        "dev-dependencies",
        "build-dependencies",
        "dev_dependencies",
    ];
    let mut out: Vec<&Table> = KINDS
        .iter()
        .filter_map(|k| manifest.get(*k).and_then(Value::as_table))
        .collect();
    if let Some(targets) = manifest.get("target").and_then(Value::as_table) {
        for t in targets.values() {
            out.extend(
                KINDS
                    .iter()
                    .filter_map(|k| t.get(*k).and_then(Value::as_table)),
            );
        }
    }
    out
}

fn dependencies(
    manifest: &Table,
    dir: &Path,
    workspace: Option<&(PathBuf, Table)>,
) -> HashMap<String, Dep> {
    let shared = workspace.and_then(|(base, w)| {
        let t = w.get("workspace")?.get("dependencies")?.as_table()?;
        Some((t, base.as_path()))
    });
    let patched = workspace.map(|(d, w)| patches(w, d)).unwrap_or_default();
    let mut out = HashMap::new();
    for table in dependency_tables(manifest) {
        for (key, spec) in table {
            let inherited = spec.get("workspace").and_then(Value::as_bool) == Some(true);
            let (spec, base) = match (inherited, shared) {
                (true, Some((t, base))) => match t.get(key) {
                    Some(s) => (s, base),
                    None => continue,
                },
                (true, None) => continue,
                (false, _) => (spec, dir),
            };
            let package = spec
                .get("package")
                .and_then(Value::as_str)
                .unwrap_or(key)
                .replace('-', "_");
            let dep = match spec.get("path").and_then(Value::as_str) {
                Some(p) => Dep::Path(normalise(&base.join(p))),
                None => match patched.get(&package) {
                    Some(p) => Dep::Path(p.clone()),
                    None => Dep::Elsewhere,
                },
            };
            out.insert(key.replace('-', "_"), dep);
        }
    }
    out
}

/// Packages a workspace replaces with a local copy (`[patch.crates-io] x = { path = … }`), by
/// package name as written in paths.
fn patches(workspace: &Table, dir: &Path) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let Some(sources) = workspace.get("patch").and_then(Value::as_table) else {
        return out;
    };
    for patch in sources.values().filter_map(Value::as_table) {
        for (key, spec) in patch {
            if let Some(p) = spec.get("path").and_then(Value::as_str) {
                let package = spec.get("package").and_then(Value::as_str).unwrap_or(key);
                out.insert(package.replace('-', "_"), normalise(&dir.join(p)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(m: &str) -> Option<Package> {
        package(&m.parse::<Table>().unwrap(), Path::new("/w/pkg"), None)
    }

    fn pkg() -> Package {
        parse("[package]\nname = \"pkg\"\nedition = \"2021\"\n").unwrap()
    }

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
        let pkg = pkg();
        let dir = Path::new("pkg");
        let p = |parts: &[&str]| place(dir, parts, &pkg, |d| d == "src/bin/tool");
        let loc = |krate: &str, module: &str| Location {
            krate: krate.into(),
            module: module.into(),
            edition_2015: false,
            package: dir.into(),
            shared: None,
        };
        assert_eq!(p(&["src", "lib.rs"]), loc("pkg#src", ""));
        assert_eq!(p(&["src", "a", "b.rs"]), loc("pkg#src", "a::b"));
        assert_eq!(p(&["src", "bin", "tool.rs"]).module, "");
        assert_eq!(p(&["src", "bin", "tool.rs"]).krate, "pkg#src/bin/tool.rs");
        assert_eq!(
            p(&["src", "bin", "tool.rs"]).shared.as_deref(),
            Some("pkg#src/bin")
        );
        assert_ne!(
            p(&["src", "bin", "one.rs"]).krate,
            p(&["src", "bin", "two.rs"]).krate
        );
        assert_eq!(
            p(&["src", "bin", "tool", "main.rs"]).krate,
            "pkg#src/bin/tool"
        );
        assert_eq!(p(&["src", "bin", "tool", "main.rs"]).module, "");
        assert_eq!(p(&["src", "bin", "tool", "main.rs"]).shared, None);
        assert_eq!(
            p(&["src", "bin", "tool", "cli.rs"]).krate,
            "pkg#src/bin/tool"
        );
        assert_eq!(p(&["src", "bin", "tool", "cli.rs"]).module, "cli");
        assert_eq!(p(&["tests", "it.rs"]).krate, "pkg#tests/it.rs");
        assert_eq!(p(&["tests", "it.rs"]).module, "");
        assert_eq!(p(&["tests", "it.rs"]).shared.as_deref(), Some("pkg#tests"));
        assert_eq!(p(&["tests", "common", "mod.rs"]).krate, "pkg#tests");
        assert_eq!(p(&["tests", "common", "mod.rs"]).module, "common");
        assert_eq!(p(&["build.rs"]), loc("pkg#build.rs", ""));
    }

    #[test]
    fn targets_named_in_the_manifest_are_roots() {
        let pkg = parse(
            "[package]\nname = \"odd\"\nedition = \"2021\"\n[lib]\npath = \"lib.rs\"\n[[bin]]\nname = \"gen\"\npath = \"src/gen_main.rs\"\n",
        )
        .unwrap();
        let dir = Path::new("odd");
        let p = |parts: &[&str]| place(dir, parts, &pkg, |_| false);
        assert_eq!(p(&["lib.rs"]).krate, "odd#.");
        assert_eq!(p(&["lib.rs"]).module, "");
        assert_eq!(p(&["util.rs"]).module, "util");
        assert_eq!(p(&["src", "gen_main.rs"]).module, "");
        assert_eq!(p(&["src", "gen_main.rs"]).krate, "odd#src");
        assert_eq!(p(&["src", "local.rs"]).module, "local");
        assert_eq!(p(&["build.rs"]).krate, "odd#build.rs");
        assert_eq!(p(&["tests", "t.rs"]).krate, "odd#tests/t.rs");
        assert_eq!(p(&["tests", "t.rs"]).shared.as_deref(), Some("odd#tests"));
        assert_eq!(pkg.lib_dir(), ".");
    }

    #[test]
    fn manifests() {
        let lib = |m: &str| parse(m).map(|p| p.lib);
        assert_eq!(
            lib("[package]\nname = \"wicket-proto\"\n").as_deref(),
            Some("wicket_proto")
        );
        assert_eq!(
            lib("[package]\nname = \"a\"\n[lib]\nname = \"b\"\n").as_deref(),
            Some("b")
        );
        // A `name` under another table before `[package]` is not the package's.
        assert_eq!(
            lib("[dependencies]\nname = \"serde\"\n[package]\nname = \"core\"\n").as_deref(),
            Some("core")
        );
        assert_eq!(parse("[workspace]\nmembers = []\n"), None);

        let old = |m: &str| parse(m).unwrap().edition_2015;
        assert!(old("[package]\nname = \"a\"\n"));
        assert!(old("[package]\nname = \"a\"\nedition = \"2015\"\n"));
        assert!(!old("[package]\nname = \"a\"\nedition = \"2021\"\n"));
        assert!(!old("[package]\nname = \"a\"\nedition.workspace = true\n"));
    }

    #[test]
    fn dependencies_by_the_name_code_uses() {
        let workspace: Table = "[workspace]\n[workspace.dependencies]\nshared-dep = { path = \"crates/shared\" }\nserde = \"1\"\n[patch.crates-io]\nhttp = { path = \"vendor/http\" }\n"
            .parse()
            .unwrap();
        let ws = (PathBuf::from("/w"), workspace);
        let m: Table = "[package]\nname = \"pkg\"\n[dependencies]\nfork = { package = \"biscuit-auth\", path = \"../vendor/biscuit-auth\" }\nstock = { package = \"biscuit-auth\", version = \"6\" }\nshared-dep = { workspace = true }\nserde.workspace = true\nhttp = \"1\"\n[target.'cfg(unix)'.dev-dependencies]\nlocal = { path = \"local\" }\n"
            .parse()
            .unwrap();
        let deps = package(&m, Path::new("/w/pkg"), Some(&ws)).unwrap().deps;
        let path = |p: &str| Some(Dep::Path(PathBuf::from(p)));
        assert_eq!(deps.get("fork").cloned(), path("/w/vendor/biscuit-auth"));
        assert_eq!(deps.get("stock"), Some(&Dep::Elsewhere));
        assert_eq!(deps.get("shared_dep").cloned(), path("/w/crates/shared"));
        assert_eq!(deps.get("serde"), Some(&Dep::Elsewhere));
        assert_eq!(deps.get("http").cloned(), path("/w/vendor/http"));
        assert_eq!(deps.get("local").cloned(), path("/w/pkg/local"));
    }
}
