//! Which tests a change to each file makes the repository's test selection run.
//!
//! The rules follow the tools themselves (docs/research/03-test-selection-tools.md), detected
//! from the repository:
//!
//! - **guppy's determinator** (a rules file of `[[path-rule]]` tables, found by its contents or
//!   named in `footprint.toml`): a changed file
//!   marks the workspace package it is in, after the rules file's path rules; a package whose
//!   test build includes a marked one is affected (normal and build dependencies at any
//!   distance, then at most one dev-dependency), and nextest runs the tests of those packages
//!   (`-p` for each, with `rdeps()`), as wicket's CI does.
//! - **nextest `rdeps()`** in CI scripts, on its own: every dependency edge is followed,
//!   dev-dependencies included (guppy's `depends_on`), with no path rules.
//! - Otherwise **`cargo test`** from the workspace root: its default members (every member of
//!   a virtual workspace without `default-members`; only the root package of a non-virtual
//!   one), whatever changed.
//!
//! The tests are the files with tests in the selected packages: test files, and files with
//! inline tests. Only Cargo workspaces are modelled so far.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};

use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::Serialize;
use toml::Value;

use crate::measure::FileMetrics;
use crate::resolve::normalise;

/// The tests a change to each file selects, and how that was decided.
#[derive(Clone, Debug, Serialize)]
pub struct Selection {
    /// The selection modelled: `determinator`, `nextest-rdeps` or `cargo-test`.
    pub tool: &'static str,
    /// The file that showed it (relative to the workspace root), if any.
    pub evidence: Option<String>,
    /// Per measured file, same order; `None` for a file outside the workspace.
    pub files: Vec<Option<Selected>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Selected {
    /// Files with tests the selection runs.
    pub tests: usize,
    /// Their test tokens.
    pub test_tokens: u64,
    /// The packages whose tests run.
    pub packages: usize,
    /// It selects every test (a rule or an unclaimed path marks everything).
    pub everything: bool,
    /// Selected packages (other than its own) none of whose tests a change to it can affect:
    /// pulled in only because they depend on its package. Their names, most tests first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unneeded_packages: Vec<String>,
    /// The test files in those packages.
    pub unneeded_tests: usize,
    /// Its own package's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// It is compiled only under this `cfg`, which no selected test build sets: every selected
    /// test, its own package's too, is unneeded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_under: Option<String>,
    /// It is test code compiled only into its own crate's tests (`#[cfg(test)] mod x;`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub test_code: bool,
    /// It is an example or a benchmark: a target of its own that no test imports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own_target: Option<&'static str>,
    /// It is a binary (`src/main.rs`, `src/bin/`): other packages can't import it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    /// Unneeded packages that list its package as a dependency yet import none of its code.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unused_by: Vec<String>,
    /// With test timings: the seconds the selected packages' tests take, and the unneeded
    /// packages' share of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unneeded_seconds: Option<f64>,
}

/// The selection for `files`, measured under `root`, when they are in a Cargo workspace.
pub fn select(
    root: &Path,
    files: &[FileMetrics],
    graph: &crate::graph::Graph,
    config: &crate::config::Selection,
    timings: Option<&HashMap<String, f64>>,
) -> Option<Selection> {
    let ws = Workspace::find(root)?;
    let (tool, evidence) = detect(&ws.root, config);
    let rules = match tool {
        "determinator" => evidence
            .as_deref()
            .and_then(|e| Rules::read(&ws.root.join(e))),
        _ => None,
    };
    let abs: Vec<PathBuf> = files
        .iter()
        .map(|f| normalise(&std::path::absolute(&f.path).unwrap_or_default()))
        .collect();
    let package_of: Vec<Option<usize>> = abs.iter().map(|p| ws.package_of(p)).collect();
    // Each package's files with tests.
    let mut tests: Vec<Vec<usize>> = vec![Vec::new(); ws.packages.len()];
    for (i, f) in files.iter().enumerate() {
        if let Some(p) = package_of[i]
            && (f.is_test || !f.test_regions.is_empty())
        {
            tests[p].push(i);
        }
    }
    let affected = graph.all_affected_tests(files);
    // The workspace packages each package's code imports from.
    let mut imports_from: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); ws.packages.len()];
    for (i, g) in graph.files.iter().enumerate() {
        if let Some(p) = package_of[i] {
            imports_from[p].extend(
                g.dependencies
                    .iter()
                    .chain(&g.test_dependencies)
                    .filter_map(|&d| package_of[d]),
            );
        }
    }
    // `declared`: packages the selection's own rules mark for this path (a rule naming the
    // crates that read it, as for files a build script embeds): affected by the repository's
    // own account, whatever fp's graph sees.
    let run =
        |file: usize, packages: &BTreeSet<usize>, everything: bool, declared: &BTreeSet<usize>| {
            let ids: Vec<usize> = packages.iter().flat_map(|&p| tests[p].clone()).collect();
            // Packages whose tests can't be affected: pulled in only by depending on its package;
            // all of them, its own too, when no test build compiles it.
            let only_under = graph.files[file].only_under.clone();
            let mut reached: BTreeSet<usize> = affected[file]
                .iter()
                .filter_map(|&t| package_of[t])
                .collect();
            // Its own package is marked by default, not by a rule.
            reached.extend(declared.iter().filter(|&&d| Some(d) != package_of[file]));
            // An example or benchmark is a target of its own, which no test imports; a binary
            // only its own package's tests can run.
            let target = package_of[file].and_then(|p| {
                let rel = abs[file].strip_prefix(&ws.packages[p].dir).ok()?;
                let parts: Vec<&str> = rel.iter().filter_map(|c| c.to_str()).collect();
                match parts.as_slice() {
                    ["examples", ..] => Some("example"),
                    ["benches", ..] => Some("benchmark"),
                    ["src", "bin", ..] | ["src", "main.rs"] => Some("binary"),
                    _ => None,
                }
            });
            let own_target = target.filter(|t| *t != "binary");
            let mut unneeded: Vec<(usize, usize)> = packages
                .iter()
                .filter(|&&p| {
                    (only_under.is_some() || own_target.is_some() || Some(p) != package_of[file])
                        && !tests[p].is_empty()
                        && !reached.contains(&p)
                })
                .map(|&p| (p, tests[p].len()))
                .collect();
            unneeded.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            // Unneeded packages that list its package as a dependency but import none of its code.
            let unused_by: Vec<String> = package_of[file]
                .map(|own| {
                    unneeded
                        .iter()
                        .filter(|&&(q, _)| {
                            let pkg = &ws.packages[q];
                            (pkg.depends_on.contains(&own) || pkg.dev_depends_on.contains(&own))
                                && !imports_from[q].contains(&own)
                        })
                        .map(|&(q, _)| ws.packages[q].name.clone())
                        .collect()
                })
                .unwrap_or_default();
            Selected {
                tests: ids.len(),
                test_tokens: ids.iter().map(|&i| files[i].test_tokens).sum(),
                packages: packages.len(),
                everything,
                unneeded_tests: unneeded.iter().map(|u| u.1).sum(),
                unneeded_packages: unneeded
                    .iter()
                    .map(|u| ws.packages[u.0].name.clone())
                    .collect(),
                package: package_of[file].map(|p| ws.packages[p].name.clone()),
                only_under,
                test_code: graph.files[file].test_only,
                own_target,
                binary: target == Some("binary"),
                unused_by,
                seconds: timings.map(|t| {
                    packages
                        .iter()
                        .map(|&p| t.get(&ws.packages[p].name).copied().unwrap_or(0.0))
                        .sum()
                }),
                unneeded_seconds: timings.map(|t| {
                    unneeded
                        .iter()
                        .map(|u| t.get(&ws.packages[u.0].name).copied().unwrap_or(0.0))
                        .sum()
                }),
            }
        };
    let all: BTreeSet<usize> = (0..ws.packages.len()).collect();
    let defaults = ws.default_members();
    let rdeps = ws.reverse_dependencies();

    let per_file = abs
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let rel = path.strip_prefix(&ws.root).ok()?;
            Some(match tool {
                "cargo-test" => run(i, &defaults, false, &BTreeSet::new()),
                _ => {
                    let marked = match &rules {
                        Some(rules) => rules.mark(rel, package_of[i], &ws),
                        None => match package_of[i] {
                            Some(p) => Marked::Packages(BTreeSet::from([p])),
                            None => Marked::All,
                        },
                    };
                    match marked {
                        Marked::All => run(i, &all, true, &BTreeSet::new()),
                        Marked::Packages(p) => {
                            run(i, &closure(&rdeps, &p, tool == "determinator"), false, &p)
                        }
                    }
                }
            })
        })
        .collect();
    Some(Selection {
        tool,
        evidence,
        files: per_file,
    })
}

/// Which selection the repository uses, and the file that shows it: as configured
/// (`[selection]` in `footprint.toml`), else found. A determinator rules file is found by what
/// it holds (`[[path-rule]]` tables), wherever it is; `nextest` with `rdeps(` in CI's files.
fn detect(root: &Path, config: &crate::config::Selection) -> (&'static str, Option<String>) {
    let rules = config
        .rules
        .clone()
        .filter(|r| crate::config::confine(root, r, "[selection] rules").is_some())
        .or_else(|| find_rules(root));
    let ci = || {
        ci_files(root, &config.ci).into_iter().find_map(|script| {
            let text = std::fs::read_to_string(&script).ok()?;
            (text.contains("nextest") && text.contains("rdeps(")).then(|| {
                let rel = script.strip_prefix(root).unwrap_or(&script);
                rel.to_string_lossy().into_owned()
            })
        })
    };
    match config.tool.as_deref() {
        Some("determinator") => ("determinator", rules),
        Some("nextest-rdeps") => ("nextest-rdeps", ci()),
        Some("cargo-test") => ("cargo-test", None),
        _ => match rules {
            Some(r) => ("determinator", Some(r)),
            None => match ci() {
                Some(c) => ("nextest-rdeps", Some(c)),
                None => ("cargo-test", None),
            },
        },
    }
}

/// A TOML file of determinator path rules (`[[path-rule]]`) in the repository, relative to
/// it: the shallowest, outside build output and dependencies.
fn find_rules(root: &Path) -> Option<String> {
    let mut found: Vec<(usize, PathBuf)> = Vec::new();
    let walker = ignore::WalkBuilder::new(root).max_depth(Some(4)).build();
    for entry in walker.flatten() {
        let p = entry.path();
        if p.extension().is_some_and(|e| e == "toml")
            && p.file_name().is_some_and(|n| n != "Cargo.toml")
            && crate::config::resolves_inside(root, p)
            && std::fs::read_to_string(p).is_ok_and(|t| t.contains("[[path-rule]]"))
        {
            found.push((p.components().count(), p.to_path_buf()));
        }
    }
    found.sort();
    let (_, p) = found.into_iter().next()?;
    Some(
        p.strip_prefix(root)
            .unwrap_or(&p)
            .to_string_lossy()
            .into_owned(),
    )
}

/// The files where CI's commands are: every forge's workflow directory (`.github/workflows`,
/// `.forgejo/workflows`, any `.<forge>/workflows`), `ci/` and `scripts/`, the common CI files
/// at the root, and what `[selection] ci` adds.
fn ci_files(root: &Path, extra: &[String]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec![root.join(".gitlab"), root.join("ci"), root.join("scripts")];
    if let Ok(entries) = std::fs::read_dir(root) {
        let mut forges: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("workflows"))
            .filter(|w| {
                w.parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
                    && w.is_dir()
            })
            .collect();
        forges.sort();
        dirs.extend(forges);
    }
    let mut out = Vec::new();
    for e in extra {
        let Some(p) = crate::config::confine(root, e, "[selection] ci") else {
            continue;
        };
        if p.is_dir() {
            dirs.push(p);
        } else if p.is_file() {
            out.push(p);
        }
    }
    for dir in dirs {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            found.sort();
            out.extend(found);
        }
    }
    for file in [".gitlab-ci.yml", "Makefile", "justfile", "Justfile"] {
        if root.join(file).is_file() {
            out.push(root.join(file));
        }
    }
    // A listed file may be a symlink out of the repository: never read it.
    out.retain(|p| crate::config::resolves_inside(root, p));
    out
}

/// What a changed path marks.
enum Marked {
    All,
    Packages(BTreeSet<usize>),
}

/// Packages depending on others, by kind of dependency.
struct Reverse {
    normal: Vec<BTreeSet<usize>>,
    dev: Vec<BTreeSet<usize>>,
}

/// The packages whose tests a change to `start` affects.
///
/// `builds` (the determinator, cargo's build graph): a package is affected when its test
/// build includes a changed one: it depends on it through normal or build dependencies, at
/// any distance, or dev-depends on such a package. A dev-dependency ends the chain: it is
/// built for that package's own tests only. Otherwise (nextest's `rdeps()` on its own) every
/// edge is followed, dev-dependencies included, as guppy's `depends_on` does.
fn closure(rev: &Reverse, start: &BTreeSet<usize>, builds: bool) -> BTreeSet<usize> {
    let mut seen = start.clone();
    let mut queue: VecDeque<usize> = start.iter().copied().collect();
    while let Some(p) = queue.pop_front() {
        let empty = BTreeSet::new();
        let dev = if builds { &empty } else { &rev.dev[p] };
        for &q in rev.normal[p].iter().chain(dev) {
            if seen.insert(q) {
                queue.push_back(q);
            }
        }
    }
    if builds {
        let dev: Vec<usize> = seen
            .iter()
            .flat_map(|&p| rev.dev[p].iter().copied())
            .collect();
        seen.extend(dev);
    }
    seen
}

/// A Cargo workspace: its root, and its packages with their workspace dependencies.
struct Workspace {
    root: PathBuf,
    packages: Vec<Package>,
    /// `default-members`, as package indexes; `None` when unset.
    default_members: Option<Vec<usize>>,
    /// The root manifest is a package too (a non-virtual workspace).
    root_package: Option<usize>,
}

struct Package {
    dir: PathBuf,
    name: String,
    /// Workspace packages it depends on through normal or build dependencies, by index.
    depends_on: BTreeSet<usize>,
    /// Workspace packages it depends on only for its own tests (dev-dependencies).
    dev_depends_on: BTreeSet<usize>,
}

impl Workspace {
    /// The workspace `start` is in: the nearest manifest above it with `[workspace]`, else
    /// the nearest package (a workspace of one). A `..` through a link is read as the kernel
    /// reads it.
    fn find(start: &Path) -> Option<Workspace> {
        let start = crate::history::resolved(start);
        let start = normalise(&std::path::absolute(start).ok()?);
        let manifest = |d: &Path| -> Option<Value> {
            toml::from_str(&std::fs::read_to_string(d.join("Cargo.toml")).ok()?).ok()
        };
        let mut single = None;
        for dir in start.ancestors() {
            let Some(m) = manifest(dir) else {
                continue;
            };
            if m.get("workspace").is_some() {
                return Some(Workspace::read(dir, &m));
            }
            if single.is_none() && m.get("package").is_some() {
                single = Some((dir.to_path_buf(), m));
            }
        }
        single.map(|(dir, m)| Workspace::read(&dir, &m))
    }

    fn read(root: &Path, manifest: &Value) -> Workspace {
        let ws = manifest.get("workspace");
        let mut dirs: Vec<PathBuf> = Vec::new();
        if manifest.get("package").is_some() {
            dirs.push(root.to_path_buf());
        }
        let exclude: Vec<PathBuf> = strings(ws.and_then(|w| w.get("exclude")))
            .iter()
            .map(|e| normalise(&root.join(e)))
            .collect();
        for member in strings(ws.and_then(|w| w.get("members"))) {
            for dir in expand(root, &member) {
                if !exclude.iter().any(|e| dir.starts_with(e))
                    && dir.join("Cargo.toml").is_file()
                    && !dirs.contains(&dir)
                {
                    dirs.push(dir);
                }
            }
        }
        let workspace_deps = ws.and_then(|w| w.get("dependencies"));
        let manifests: Vec<Value> = dirs
            .iter()
            .map(|d| {
                std::fs::read_to_string(d.join("Cargo.toml"))
                    .ok()
                    .and_then(|t| toml::from_str(&t).ok())
                    .unwrap_or(Value::Table(Default::default()))
            })
            .collect();
        let mut packages: Vec<Package> = dirs
            .iter()
            .zip(&manifests)
            .map(|(dir, m)| Package {
                dir: dir.clone(),
                name: m
                    .get("package")
                    .and_then(|p| p.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                depends_on: BTreeSet::new(),
                dev_depends_on: BTreeSet::new(),
            })
            .collect();
        let by_dir: HashMap<PathBuf, usize> = dirs
            .iter()
            .enumerate()
            .map(|(i, d)| (d.clone(), i))
            .collect();
        for (i, m) in manifests.iter().enumerate() {
            for (key, spec, dev) in dependency_entries(m) {
                let path = match spec.get("path").and_then(Value::as_str) {
                    Some(p) => Some(normalise(&dirs[i].join(p))),
                    None if spec.get("workspace").and_then(Value::as_bool) == Some(true) => {
                        workspace_deps
                            .and_then(|d| d.get(&key))
                            .and_then(|d| d.get("path"))
                            .and_then(Value::as_str)
                            .map(|p| normalise(&root.join(p)))
                    }
                    None => None,
                };
                if let Some(&j) = path.as_ref().and_then(|p| by_dir.get(p))
                    && j != i
                {
                    if dev {
                        packages[i].dev_depends_on.insert(j);
                    } else {
                        packages[i].depends_on.insert(j);
                    }
                }
            }
        }
        let default_members = ws.and_then(|w| w.get("default-members")).map(|d| {
            strings(Some(d))
                .iter()
                .flat_map(|m| expand(root, m))
                .filter_map(|dir| by_dir.get(&dir).copied())
                .collect()
        });
        let root_package = by_dir.get(root).copied();
        Workspace {
            root: root.to_path_buf(),
            packages,
            default_members,
            root_package,
        }
    }

    /// The package whose directory holds `path`: the deepest.
    fn package_of(&self, path: &Path) -> Option<usize> {
        self.packages
            .iter()
            .enumerate()
            .filter(|(_, p)| path.starts_with(&p.dir))
            .max_by_key(|(_, p)| p.dir.components().count())
            .map(|(i, _)| i)
    }

    /// What `cargo test` at the root runs: `default-members`, else every member of a virtual
    /// workspace, else the root package.
    fn default_members(&self) -> BTreeSet<usize> {
        match (&self.default_members, self.root_package) {
            (Some(d), _) => d.iter().copied().collect(),
            (None, Some(root)) => BTreeSet::from([root]),
            (None, None) => (0..self.packages.len()).collect(),
        }
    }

    /// For each package, the packages depending on it: through normal or build dependencies,
    /// and through dev-dependencies.
    fn reverse_dependencies(&self) -> Reverse {
        let n = self.packages.len();
        let mut rev = Reverse {
            normal: vec![BTreeSet::new(); n],
            dev: vec![BTreeSet::new(); n],
        };
        for (i, p) in self.packages.iter().enumerate() {
            for &d in &p.depends_on {
                rev.normal[d].insert(i);
            }
            for &d in &p.dev_depends_on {
                rev.dev[d].insert(i);
            }
        }
        rev
    }
}

/// Every dependency entry of a manifest, as (key, spec): `[dependencies]`,
/// `[dev-dependencies]`, `[build-dependencies]`, and the same under `[target.*]`; true for a
/// dev-dependency.
fn dependency_entries(manifest: &Value) -> Vec<(String, Value, bool)> {
    let mut tables = vec![manifest];
    if let Some(targets) = manifest.get("target").and_then(Value::as_table) {
        tables.extend(targets.values());
    }
    let mut out = Vec::new();
    for t in tables {
        for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(deps) = t.get(kind).and_then(Value::as_table) {
                let dev = kind == "dev-dependencies";
                out.extend(deps.iter().map(|(k, v)| (k.clone(), v.clone(), dev)));
            }
        }
    }
    out
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// A member entry (`crates/*`, `tools/x`) as directories.
fn expand(root: &Path, member: &str) -> Vec<PathBuf> {
    if !member.contains(['*', '?', '[']) {
        return vec![normalise(&root.join(member))];
    }
    let Ok(glob) = Glob::new(member) else {
        return Vec::new();
    };
    let matcher = glob.compile_matcher();
    // Member globs match directories; walk as deep as the pattern has segments.
    let depth = member.split('/').count();
    let mut out = Vec::new();
    let mut frontier = vec![root.to_path_buf()];
    for _ in 0..depth {
        let mut next = Vec::new();
        for dir in frontier {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                next.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            }
        }
        frontier = next;
    }
    for dir in frontier {
        if let Ok(rel) = dir.strip_prefix(root)
            && matcher.is_match(rel)
        {
            out.push(normalise(&dir));
        }
    }
    out.sort();
    out
}

/// The determinator's path rules: the first rule a path matches decides what it marks, then
/// stops (`skip`), also marks the package it is in (`skip-rules`), or goes on
/// (`fallthrough`). A path no rule stops at marks its package, or everything when it is in
/// none (https://docs.rs/determinator/latest/determinator/rules/).
struct Rules {
    rules: Vec<Rule>,
}

struct Rule {
    globs: GlobSet,
    /// `None`: everything.
    marks: Option<Vec<String>>,
    post: Post,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Post {
    Skip,
    SkipRules,
    Fallthrough,
}

impl Rules {
    fn read(path: &Path) -> Option<Rules> {
        let doc: Value = toml::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        let mut rules = Vec::new();
        for r in doc.get("path-rule")?.as_array()? {
            let mut builder = GlobSetBuilder::new();
            for g in strings(r.get("globs")) {
                builder.add(Glob::new(&g).ok()?);
            }
            let marks = match r.get("mark-changed") {
                Some(Value::String(s)) if s == "all" => None,
                other => Some(strings(other)),
            };
            let post = match r.get("post-rule").and_then(Value::as_str) {
                Some("skip-rules") => Post::SkipRules,
                Some("fallthrough") => Post::Fallthrough,
                _ => Post::Skip,
            };
            rules.push(Rule {
                globs: builder.build().ok()?,
                marks,
                post,
            });
        }
        Some(Rules { rules })
    }

    /// What a changed `path` (relative to the workspace root), in `package`, marks.
    fn mark(&self, path: &Path, package: Option<usize>, ws: &Workspace) -> Marked {
        let mut marked = BTreeSet::new();
        for rule in &self.rules {
            if !rule.globs.is_match(path) {
                continue;
            }
            match &rule.marks {
                None => return Marked::All,
                Some(names) => marked.extend(
                    names
                        .iter()
                        .filter_map(|n| ws.packages.iter().position(|p| &p.name == n)),
                ),
            }
            match rule.post {
                Post::Skip => return Marked::Packages(marked),
                Post::SkipRules => {
                    marked.extend(package);
                    return Marked::Packages(marked);
                }
                Post::Fallthrough => {}
            }
        }
        match package {
            Some(p) => {
                marked.insert(p);
                Marked::Packages(marked)
            }
            None => Marked::All,
        }
    }
}

/// Seconds per package from a JUnit report (nextest's `junit.xml`): each `<testcase>`'s
/// `time`, by the package its `classname` names (a nextest binary id, `package` or
/// `package::binary`).
pub fn junit_seconds(text: &str) -> HashMap<String, f64> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let key = format!(" {name}=\"");
        let i = tag.find(&key)? + key.len();
        let j = tag[i..].find('"')? + i;
        Some(
            tag[i..j]
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">"),
        )
    };
    let mut out: HashMap<String, f64> = HashMap::new();
    let mut rest = text;
    while let Some(i) = rest.find("<testcase") {
        rest = &rest[i..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        if let (Some(class), Some(time)) = (attr(tag, "classname"), attr(tag, "time"))
            && let Ok(t) = time.parse::<f64>()
        {
            let package = class.split("::").next().unwrap_or(&class).to_owned();
            *out.entry(package).or_default() += t;
        }
        rest = &rest[end.min(rest.len())..];
        if rest.is_empty() {
            break;
        }
        rest = &rest[1..];
    }
    out
}

#[cfg(test)]
mod timing_tests {
    use super::*;

    #[test]
    fn seconds_per_package_from_junit() {
        let junit = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="3">
  <testsuite name="wicket-core" tests="2">
    <testcase name="store::opens" classname="wicket-core" time="0.250">
    </testcase>
    <testcase name="store::closes" classname="wicket-core" time="0.750"/>
  </testsuite>
  <testsuite name="wicket-cli::cli" tests="1">
    <testcase name="runs" classname="wicket-cli::cli" time="2.000"/>
  </testsuite>
</testsuites>"#;
        let s = junit_seconds(junit);
        assert_eq!(s.len(), 2);
        assert!((s["wicket-core"] - 1.0).abs() < 1e-9);
        assert!((s["wicket-cli"] - 2.0).abs() < 1e-9);
    }
}

#[cfg(test)]
mod confine_tests {
    use super::*;

    #[test]
    fn configured_selection_paths_outside_the_repository_are_not_read() {
        let tmp = std::env::temp_dir().join(format!("fp-sel-confine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        std::fs::create_dir_all(repo.join("ci")).unwrap();
        std::fs::create_dir_all(tmp.join("out")).unwrap();
        std::fs::write(tmp.join("out/ci.sh"), "cargo nextest run -E 'rdeps(x)'").unwrap();
        std::fs::write(repo.join("ci/in.sh"), "echo hi").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(tmp.join("out/ci.sh"), repo.join("ci/link.sh")).unwrap();
        let extra = vec![
            tmp.join("out").to_string_lossy().into_owned(),
            "../out".to_owned(),
            "ci/../../out/ci.sh".to_owned(),
        ];
        let found = ci_files(&repo, &extra);
        assert_eq!(found, vec![repo.join("ci/in.sh")]);
        let config = crate::config::Selection {
            rules: Some("../out/rules.toml".into()),
            ..Default::default()
        };
        assert_eq!(detect(&repo, &config), ("cargo-test", None));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
