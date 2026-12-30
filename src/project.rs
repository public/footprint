//! A project, loaded once: its files measured, their dependency graph, and, when available,
//! git history and what agents did. Every command starts here, so each sees the same picture.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};

use crate::db::RepoActivity;
use crate::graph::{self, Graph};
use crate::history::{self, FileHistory};
use crate::measure::FileMetrics;
use crate::mine::git;
use crate::overview::{self, Finding, Overview};
use crate::walk::Skipped;

/// What to load.
#[derive(Clone, Debug)]
pub struct Options {
    /// Globs of paths to leave out (gitignore syntax).
    pub exclude: Vec<String>,
    /// How many dependency edges reach follows.
    pub hops: usize,
    /// Read git history, when the project is in a git repository.
    pub history: bool,
    /// Allow an unborn branch and report its history as unavailable rather than failing.
    pub allow_unborn: bool,
    /// Read agent activity from this database, when it has records for the repository.
    /// `None`: don't.
    pub agents_db: Option<PathBuf>,
    /// Measure vendored and generated code too (see `walk::vendored`).
    pub vendored: bool,
    /// Read only this many days of history (`None`: all of it). Recent history says how a
    /// file behaves now, so a refactor shows in it.
    pub history_days: Option<u32>,
    /// The configuration file; `None`: `footprint.toml` at the first path's root, if any.
    pub config: Option<PathBuf>,
    /// A JUnit report with test durations (nextest's junit.xml), to state test selection in
    /// time as well as test files.
    pub test_timings: Option<PathBuf>,
    /// Measurements of unchanged files to reuse, and fill, when loading many versions of one
    /// project (`fp mine tokens`).
    pub cache: Option<std::sync::Arc<crate::walk::Cache>>,
    /// Read each file's split points from its git history (see `crate::splits`). Off for
    /// commands that don't show the overview: it is slow on a cold cache.
    pub splits: bool,
    /// Find duplicated functions (`crate::clones`). Off for commands that don't read the
    /// result: the comparison covers the whole project.
    pub clones: bool,
    /// Measure the clone tokens even when `clones` is off (what `fp review --json` reads the
    /// change measures from, so the tree is measured once). The files then carry them.
    pub clone_tokens: bool,
    /// Don't say on standard error what couldn't be read (`Project::unreadable`): for a caller
    /// that says it itself, or nothing at all.
    pub quiet_unreadable: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            exclude: Vec::new(),
            hops: 2,
            history: true,
            allow_unborn: false,
            agents_db: crate::db::default_path(),
            vendored: false,
            history_days: None,
            config: None,
            test_timings: None,
            cache: None,
            splits: true,
            clones: true,
            clone_tokens: false,
            quiet_unreadable: false,
        }
    }
}

/// Commits touching more files than this aren't one change.
const MAX_FILES_PER_CHANGE: usize = 50;

pub struct Project {
    /// The project's name: its repository's directory name, else the measured directory's.
    pub name: String,
    /// The git repository the first path is in, if any.
    pub repo: Option<PathBuf>,
    /// What paths are reported relative to for matching agent records: the repository root,
    /// else the first path measured.
    pub base: PathBuf,
    pub files: Vec<FileMetrics>,
    pub skipped: Vec<Skipped>,
    /// What is under the paths measured and may not be read, as reported, in order: nothing of
    /// it is in `files`, so no count over them is of the whole.
    pub unreadable: Vec<String>,
    pub graph: Graph,
    /// The copies among its functions, and their groups.
    pub clones: crate::clones::Clones,
    /// The small repeated rules (`crate::repeats`), found whenever the clones are.
    pub repeats: crate::repeats::Repeats,
    /// Whether the detector ran (the clones were asked for), even if it had no file to look at.
    pub repeats_ran: bool,
    /// Per file, same order; `None` when not read.
    pub history: Option<Vec<FileHistory>>,
    /// This branch has no commit, so history could not be read.
    pub history_unborn: bool,
    /// Commits of history read.
    pub commits: Option<usize>,
    pub agents: Option<RepoActivity>,
    /// Models compared per area, from the database's `outcomes` table, when it has rows for
    /// this repository.
    pub models: Option<crate::model_report::ModelReport>,
    /// Modules that change together (see `history::module_pairs`); `None` without history.
    pub module_pairs: Option<Vec<history::ModulePair>>,
    /// Per file, same order: where its functions change in separate groups (large, often
    /// changed files only); `None` when history wasn't read.
    pub splits: Option<Vec<Option<crate::splits::Split>>>,
    /// The tests a change to each file makes the repository's test selection run.
    pub selection: Option<crate::selection::Selection>,
    /// The repository's `footprint.toml`, as defaults where it omits a key.
    pub config: crate::config::Config,
    /// Whether the project runs strict type checking, from its configuration at the root
    /// (`crate::typing::Strictness`).
    pub strictness: crate::typing::Strictness,
    /// The files without an extension the walk met (maybe scripts).
    pub bare: Vec<PathBuf>,
    /// The globs the walk left out from each path measured (the command's and the vendored
    /// directories), and what the project says to leave out.
    pub exclude: Vec<String>,
    pub left_out: Arc<crate::walk::LeftOut>,
    /// Whether the files carry their clone tokens (`clones` or `clone_tokens` was on).
    pub clone_tokens: bool,
    /// The project's triggered guidance blocks, compiled from its configuration.
    pub guidance: crate::guidance::Rules,
}

/// A tree measured as `Project::load` measures it up to the dead-code and clone searches: the
/// files with their clone tokens and dead facts, and what the searches need besides.
pub struct TreeFiles {
    pub files: Vec<FileMetrics>,
    /// The files without an extension the walk met (maybe scripts).
    pub bare: Vec<PathBuf>,
    pub config: crate::config::Config,
    pub rules: crate::testcode::TestRules,
    /// What the walk left out, as `Project` has it.
    pub exclude: Vec<String>,
    pub left_out: Arc<crate::walk::LeftOut>,
}

/// Measure the tree at `root` with clone tokens on, the way `Project::load` does with the same
/// `options` (what to exclude, the configuration file, looked for at `config_root`: the
/// snapshot's own root, never a repository above a scratch directory), without the searches. An exported
/// snapshot has no repository: its configuration is the one in the tree.
pub fn measure_tree(
    root: &Path,
    cache: Option<&crate::walk::Cache>,
    options: &Options,
    config_root: &Path,
) -> Result<TreeFiles> {
    let roots = [root.to_path_buf()];
    let config = crate::config::Config::load(config_root, options.config.as_deref())?;
    config.dead.check()?;
    let anchor = crate::globs::Base::new(Some(config_root), &roots);
    let rules = crate::testcode::TestRules::new(&config.tests)?
        .with_base(anchor.clone())
        .with_roots(Some(config_root), &roots)
        .with_typing(&config.typing)?
        .with_clone_tokens(true);
    let (exclude, left_out) = exclusions(options, &config, anchor)?;
    if let Some(cache) = cache {
        cache.scope(&format!(
            "{:?} {:?} clones={}",
            config.tests, config.typing, true
        ));
    }
    let crate::walk::Measured { files, bare, .. } =
        crate::walk::measure_all_and_bare_without(&roots, &exclude, &left_out, &rules, cache)?;
    Ok(TreeFiles {
        files,
        bare,
        config,
        rules,
        exclude,
        left_out,
    })
}

/// The walk's answer for `root` under `options` and `config` (for commands that read a
/// change's files without measuring the whole tree). Uses the walk's own rules, not a list of
/// its own.
pub(crate) fn visible(
    root: &Path,
    config: &crate::config::Config,
    options: &Options,
) -> Result<crate::walk::Visible> {
    let roots = [root.to_path_buf()];
    let anchor = crate::globs::Base::new(Some(root), &roots);
    let (exclude, left_out) = exclusions(options, config, anchor)?;
    crate::walk::Visible::new(root, &exclude, left_out)
}

/// What a measurement leaves out: the globs that count from each path measured (`--exclude`
/// and the vendored directories), and what the project says, which counts from `anchor`.
fn exclusions(
    options: &Options,
    config: &crate::config::Config,
    anchor: crate::globs::Base,
) -> Result<(Vec<String>, Arc<crate::walk::LeftOut>)> {
    let mut exclude = options.exclude.clone();
    if !options.vendored {
        exclude.extend(crate::walk::VENDORED.map(str::to_owned));
    }
    let what = "[paths] exclude";
    let left_out = crate::walk::LeftOut {
        base: anchor,
        lists: vec![(what, crate::globs::compile(&config.paths.exclude, what)?)],
        attributes: (!options.vendored).then(Default::default),
        keep_generated: options.vendored,
    };
    Ok((exclude, Arc::new(left_out)))
}

/// Load the repository's config and compile its guidance blocks from the same root.
fn load_config(
    repo: Option<&Path>,
    root: &Path,
    explicit: Option<&Path>,
) -> Result<(crate::config::Config, crate::guidance::Rules)> {
    let config_root = repo.unwrap_or(root);
    if let Some(repo) = repo {
        crate::calibrate::require_readable(repo)?;
    }
    let config = crate::config::Config::load(config_root, explicit)?;
    let guidance = crate::guidance::Rules::load(&config.guidance, config_root)?;
    Ok((config, guidance))
}

/// The repository's configuration as `Project::load` reads it, for a command that must know a
/// setting (`[copies] advice`) before it chooses what to measure.
pub fn config_of(root: &Path, explicit: Option<&Path>) -> Result<crate::config::Config> {
    let repo = history::repo_of(root);
    crate::config::Config::load(repo.as_deref().unwrap_or(root), explicit)
}

impl Project {
    /// Measure `paths` (the current directory when empty) and load what `options` asks for.
    pub fn load(paths: &[PathBuf], options: &Options) -> Result<Project> {
        Self::load_in(paths, None, options)
    }

    /// `load`, for a caller that knows the repository where the first path's text misleads.
    pub fn load_in(
        paths: &[PathBuf],
        repository: Option<&Path>,
        options: &Options,
    ) -> Result<Project> {
        Self::load_in_with_root(paths, repository, None, options)
    }

    /// `load_in`, with the work tree's root already known (`root`): history does not ask git
    /// for the root a second time.
    pub fn load_in_with_root(
        paths: &[PathBuf],
        repository: Option<&Path>,
        root: Option<&Path>,
        options: &Options,
    ) -> Result<Project> {
        let roots: Vec<PathBuf> = if paths.is_empty() {
            vec![PathBuf::from(".")]
        } else {
            // A root with a `..` the kernel reads differently from the text is held at the
            // place it names, so that its settings and its files are of one place.
            paths.iter().map(|p| history::resolved(p)).collect()
        };
        let repo = repository
            .map(Path::to_path_buf)
            .or_else(|| history::repo_of(&roots[0]));
        let (config, guidance) =
            load_config(repo.as_deref(), &roots[0], options.config.as_deref())?;
        config.dead.check()?;
        // What the settings' paths count from.
        let anchor = crate::globs::Base::new(repo.as_deref(), &roots);
        let rules = crate::testcode::TestRules::new(&config.tests)?
            .with_base(anchor.clone())
            .with_roots(repo.as_deref(), &roots)
            .with_typing(&config.typing)?
            .with_clone_tokens(options.clones || options.clone_tokens);
        let (exclude, left_out) = exclusions(options, &config, anchor.clone())?;
        if let Some(cache) = &options.cache {
            cache.scope(&format!(
                "{:?} {:?} clones={}",
                config.tests,
                config.typing,
                options.clones || options.clone_tokens
            ));
        }
        // File measurements, including the facts needed by project-wide searches, depend on
        // the file's bytes and measurement rules and can be kept between runs.
        let on_disk = options
            .cache
            .is_none()
            .then(|| repo.as_deref().and_then(crate::filecache::open_for))
            .flatten()
            .map(crate::walk::Cache::on_disk);
        let crate::walk::Measured {
            mut files,
            skipped,
            bare,
            mut unreadable,
        } = crate::walk::measure_all_and_bare_without(
            &roots,
            &exclude,
            &left_out,
            &rules,
            options.cache.as_deref().or(on_disk.as_ref()),
        )?;
        // Where dead code is read from these files (here, or by the change measures from their
        // tokens), a script that can't be read may be what uses a definition.
        if options.clones || options.clone_tokens {
            let scripts = crate::dead::scripts::unreadable(&bare);
            unreadable.extend(scripts.map(|p| crate::walk::tidy(p).display().to_string()));
            unreadable.sort();
            unreadable.dedup();
        }
        if !options.quiet_unreadable
            && let Some(text) = crate::walk::unreadable_text(&unreadable)
        {
            crate::sanitize::eprintln(format_args!("fp: not measured: {text}"));
        }
        if let Some(c) = &on_disk {
            c.flush_disk();
        }
        // Before the clones: the facts are given back before that search holds its tokens.
        if options.clones {
            crate::dead::find(&mut files, &config.dead, &{
                let mut p = crate::dead::sweep::Packaging::read(&roots[0]);
                p.scripts = crate::dead::scripts::read(&bare);
                // Each root has a top of its own, as the first has: its repository's, else the
                // directory itself. The nearest top of a file decides, whichever root is first.
                p.other_roots = roots[1..]
                    .iter()
                    .map(|r| history::repo_of(r).unwrap_or_else(|| history::spelled(r)))
                    .collect();
                p.base = anchor;
                p
            });
        }
        let clones = if options.clones {
            crate::clones::find(&mut files, &crate::clones::Params::default())
        } else {
            crate::clones::Clones::default()
        };
        let repeats = if options.clones {
            crate::repeats::find(&mut files, &crate::repeats::Params::default())
        } else {
            crate::repeats::Repeats::default()
        };
        let graph = graph::build(&files, options.hops, &config.tests);
        let base = match &repo {
            Some(r) => crate::resolve::normalise(&std::path::absolute(r)?),
            None => crate::resolve::normalise(&std::path::absolute(&roots[0])?),
        };
        let name = base
            .file_name()
            .map_or_else(|| ".".to_owned(), |n| n.to_string_lossy().into_owned());

        let mut module_pairs = None;
        let log_args: Vec<String> = options
            .history_days
            .map(|d| vec![format!("--since={d}.days")])
            .unwrap_or_default();
        let mut history_unborn = false;
        let (history, commits) = match &repo {
            Some(repo) if options.history => {
                let mined = git::mine_cached_in(
                    repo,
                    root,
                    &git::Options {
                        max_files: MAX_FILES_PER_CHANGE,
                        exclude: Vec::new(),
                        log_args: log_args.clone(),
                    },
                    git::cache_dir(repo).as_deref(),
                );
                match mined {
                    Ok(commits) => {
                        let n = commits.len();
                        module_pairs = Some(history::module_pairs(&commits, 5, 5));
                        (
                            Some(history::analyse(&files, &graph, repo, &commits)),
                            Some(n),
                        )
                    }
                    Err(error) => {
                        // Only git's no-commits error is eligible: another log failure must not
                        // be hidden just because HEAD happens to be unborn as well.
                        let no_commits =
                            error.to_string().contains("does not have any commits yet");
                        if no_commits && history::probe_unborn_head(repo)? {
                            if !options.allow_unborn {
                                anyhow::bail!(
                                    "this branch has no commits yet, so there is no history to read"
                                );
                            }
                            history_unborn = true;
                            (None, None)
                        } else {
                            return Err(error);
                        }
                    }
                }
            }
            _ => (None, None),
        };
        let splits = match (&repo, &history) {
            (Some(repo), Some(h)) if options.splits => {
                let root = crate::resolve::normalise(&std::path::absolute(repo)?);
                let rel = crate::overview::relative_to(&root);
                let changes: Vec<u32> = h.iter().map(|x| x.changes).collect();
                Some(crate::splits::splits(
                    repo, &files, &changes, &rel, &log_args, 3000, 5, 10,
                ))
            }
            _ => None,
        };
        let agents = match (&repo, &options.agents_db) {
            (Some(repo), Some(db)) if db.is_file() => agent_activity(db, repo),
            // No database here (a box): the repository's published summary, if there is one.
            (Some(repo), Some(_)) => summary_activity(repo),
            _ => None,
        };
        let models = options
            .agents_db
            .as_deref()
            .zip(repo.as_deref())
            .and_then(|(db, repo)| crate::model_report::load(db, repo));
        let timings = match &options.test_timings {
            Some(path) => Some(crate::selection::junit_seconds(
                &std::fs::read_to_string(path)
                    .with_context(|| format!("reading test timings {}", path.display()))?,
            )),
            None => None,
        };
        let selection = crate::selection::select(
            &roots[0],
            &files,
            &graph,
            &config.selection,
            timings.as_ref(),
        );
        let present: std::collections::BTreeSet<crate::lang::Language> =
            files.iter().map(|f| f.language).collect();
        let present: Vec<_> = present.into_iter().collect();
        let mut strict_roots: Vec<&Path> = vec![repo.as_deref().unwrap_or(&roots[0])];
        if roots[0].is_dir() && !strict_roots.contains(&roots[0].as_path()) {
            strict_roots.push(&roots[0]);
        }
        let strictness = crate::typing::Strictness::detect(&strict_roots, &present);
        Ok(Project {
            history_unborn,
            bare,
            exclude,
            left_out,
            clone_tokens: options.clones || options.clone_tokens,
            strictness,
            config,
            guidance,
            module_pairs,
            splits,
            selection,
            models,
            name,
            repo,
            base,
            files,
            skipped,
            unreadable,
            graph,
            clones,
            repeats,
            repeats_ran: options.clones,
            history,
            commits,
            agents,
        })
    }

    /// The overview of everything loaded.
    pub fn overview(&self) -> Overview {
        let calibration = self.repo.as_deref().and_then(crate::calibrate::load);
        let mut o = overview::build_calibrated(
            &self.name,
            &self.files,
            &self.graph,
            self.history.as_deref(),
            self.commits,
            self.agents.as_ref(),
            &overview::relative_to(&self.base),
            calibration.as_ref(),
        );
        o.overall.clone_groups = self.clones.groups.len();
        // Only with the advice on and a history to order by; no other output changes.
        if let (Ok(advice), Some(history)) = (
            crate::clones::advice::Advice::new(&self.config.copies),
            &self.history,
        ) {
            let shown = overview::relative_to(&self.base);
            o.copy_groups = overview::copies::groups(
                &self.files,
                &self.clones,
                history,
                &advice,
                &self.base,
                &|p| shown(p).unwrap_or_else(|| p.to_owned()),
            );
        }
        if self.repeats_ran {
            o.overall.repeat_groups = Some(self.repeats.groups.len());
            o.overall.rule_lines = Some(
                self.files
                    .iter()
                    .filter(|f| !f.is_test)
                    .map(|f| f.rule_lines.unwrap_or(0))
                    .sum(),
            );
        }
        if self.files.iter().any(|f| f.dead_run) {
            let sum = |get: fn(&crate::measure::FileMetrics) -> Option<u64>| -> Option<u64> {
                Some(
                    self.files
                        .iter()
                        .filter(|f| !f.is_test)
                        .map(|f| get(f).unwrap_or(0))
                        .sum(),
                )
            };
            o.overall.dead_definitions = sum(|f| f.dead_definitions);
            let (dead, code) = self.files.iter().filter(|f| !f.is_test && f.dead_run).fold(
                (0u64, 0u64),
                |(d, c), f| {
                    (
                        d + u64::from(f.dead_code_lines.0),
                        c + u64::from(f.dead_code_lines.1),
                    )
                },
            );
            o.overall.dead_density = Some(if code == 0 {
                0.0
            } else {
                dead as f64 / code as f64
            });
            o.overall.dead_high = sum(|f| f.dead_high);
            o.overall.dead_medium = sum(|f| f.dead_medium);
            o.overall.dead_low = sum(|f| f.dead_low);
            o.overall.test_only_definitions = sum(|f| f.test_only_definitions);
            let api: Vec<u64> = self
                .files
                .iter()
                .filter(|f| !f.is_test)
                .filter_map(|f| f.unused_api)
                .collect();
            o.overall.unused_api = (!api.is_empty()).then(|| api.iter().sum());
        }
        if let Some(selection) = &self.selection {
            overview::add_over_selection(&mut o, &self.files, selection, self.history.as_deref());
        }
        if let Some(pairs) = &self.module_pairs {
            overview::add_module_pairs(&mut o, pairs);
        }
        if let Some(splits) = &self.splits {
            overview::add_splits(&mut o, &self.files, splits);
        }
        if let Some(models) = &self.models {
            let rel = overview::relative_to(&self.base);
            overview::add_model_outcomes(&mut o, &self.files, models, &self.base, &rel);
        }
        o
    }

    /// The index of `file` among the measured files.
    pub fn find(&self, file: &Path) -> Option<usize> {
        crate::show::find(&self.files, file)
    }

    /// `overview`'s findings about the file at `id`.
    pub fn findings_for<'o>(&self, overview: &'o Overview, id: usize) -> Vec<&'o Finding> {
        let path = &self.files[id].path;
        overview
            .findings
            .iter()
            .chain(&overview.model_by_file)
            .filter(|f| &f.path == path)
            .collect()
    }
}

/// What the published summary says agents did in `repo`, when there is a fresh one.
fn summary_activity(repo: &Path) -> Option<RepoActivity> {
    let repo = crate::mine::checkouts::repository(&crate::resolve::normalise(
        &std::path::absolute(repo).ok()?,
    ));
    crate::activity_fetch::load(&repo).map(|(activity, _)| activity)
}

/// What agents did in `repo` (the repository a worktree belongs to, for a worktree), if the
/// database exists and has anything for it.
fn agent_activity(db: &Path, repo: &Path) -> Option<RepoActivity> {
    if !db.is_file() {
        return None;
    }
    let conn = crate::db::open_read(db, Duration::from_secs(2)).ok()?;
    // Agents' records name the repository, not the worktree they worked in.
    let repo = crate::mine::checkouts::repository(&crate::resolve::normalise(
        &std::path::absolute(repo).ok()?,
    ));
    crate::db::repo_activity(&conn, &repo.to_string_lossy()).ok()
}
