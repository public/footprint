//! `fp review`: before committing, whether the change wants refactoring first. Advice only:
//! it always exits 0, so a hook running it never stops a commit.

use std::io::Write;
use std::path::PathBuf;

use clap::Args;
use footprint::project::Project;
use footprint::review::{self, Against};

use super::{Load, require_existing};

#[derive(Args)]
pub struct ReviewArgs {
    /// Review what `git commit` would record (the index against HEAD), not the working tree.
    #[arg(long, conflicts_with = "base")]
    staged: bool,
    /// Review the working tree against the commit it shares with this one (its merge base
    /// with HEAD; a branch's base, say `origin/main`).
    #[arg(long, default_value = "HEAD")]
    base: String,
    /// For a git hook: print nothing when there is nothing to say, and never an error.
    #[arg(long)]
    hint: bool,
    /// List the reference tier in full (every note and the files spanned), not as counts, and
    /// name the partners the change left out.
    #[arg(long)]
    all: bool,
    /// The repository (default: the one the current directory is in).
    #[arg(long)]
    root: Option<PathBuf>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    load: Load,
}

pub fn run(args: ReviewArgs, out: &mut impl Write) {
    if let Err(e) = review(&args, out)
        && !args.hint
    {
        footprint::sanitize::eprintln(format_args!("fp review: {e:#}"));
    }
}

fn review(args: &ReviewArgs, out: &mut impl Write) -> anyhow::Result<()> {
    require_existing(&args.root)?;
    let start = args.root.clone().unwrap_or_else(|| PathBuf::from("."));
    let top = std::process::Command::new("git")
        .arg("-C")
        .arg(&start)
        .args(["rev-parse", "--show-toplevel", "--verify", "-q", "HEAD"])
        .output()?;
    anyhow::ensure!(
        top.status.success() || top.status.code() == Some(1),
        "not in a git repository"
    );
    let text = String::from_utf8_lossy(&top.stdout);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let root = if top.status.success() {
        text.rsplit_once('\n').map_or(text, |(root, _)| root)
    } else {
        text
    };
    let repo = PathBuf::from(root);
    let initial = footprint::history::unborn_head(&repo, &top)?;
    if initial && !args.staged {
        anyhow::bail!("this branch has no commits yet; use --staged to review files in the index");
    }
    let mut options = args.load.options(true);
    if initial {
        options.history = false;
    }
    options.splits = false;
    options.clones = false;
    // The hook stays on the fast path; other reviews need tokens when the level is on.
    let config = footprint::project::config_of(&repo, options.config.as_deref())?;
    // The staged measurement combines the index with other working-tree files, so it cannot
    // support reference claims about the index as a whole.
    let study = config.studying.show && !args.hint && !args.staged;
    let measures = !args.hint && (args.json || study);
    let excluded = !options.exclude.is_empty() || !config.paths.exclude.is_empty();
    options.clone_tokens = measures;
    // The commit hook's one line stays one.
    options.quiet_unreadable = args.hint;
    let project = Project::load_in_with_root(
        std::slice::from_ref(&repo),
        None,
        Some(repo.as_path()),
        &options,
    )?;
    let against = if args.staged {
        Against::Staged
    } else {
        Against::WorkingTree(args.base.clone())
    };
    let cwd = std::env::current_dir()?;
    let shown = |p: &str| -> String {
        let abs = std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p));
        abs.strip_prefix(&cwd)
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|_| p.to_owned())
    };
    // The same answers serve the review and its change measures (`--json`).
    let answers = review::ChangeAnswers::gather_initial(&repo, &against, measures, initial)?;
    let mut r = review::review_with_answers(&project, &repo, &answers, &shown)?;
    // A changed file that can't be read and that loading didn't name (no code, say).
    let left: Vec<String> = r
        .unreadable
        .iter()
        .map(|n| footprint::walk::tidy(&repo.join(n)).display().to_string())
        .filter(|p| !project.unreadable.contains(p))
        .collect();
    if let Some(text) = footprint::walk::unreadable_text(&left)
        && !args.hint
    {
        footprint::sanitize::eprintln(format_args!("fp review: left out of the change: {text}"));
    }
    if measures {
        match review::change_measures_with_answers(&repo, &answers, &project, study && !args.json) {
            Ok(mut m) => {
                // JSON retains its existing change measures, but never presents the hybrid
                // staged snapshot as reference findings.
                if args.staged {
                    m.studying_pairs.clear();
                    m.studying_missed.clear();
                    m.studying_rules_added.clear();
                    m.studying_rules_missed.clear();
                    m.studying_orphaned.clear();
                }
                // Absence cannot be trusted when part of the tree was not read.
                if excluded
                    || !project.unreadable.is_empty()
                    || !project.skipped.is_empty()
                    || project.files.iter().any(|f| f.parse_error.is_some())
                {
                    m.studying_orphaned.clear();
                }
                r.change_measures = Some(m);
            }
            // `--hint` promises no errors.
            Err(e) if !args.hint => {
                footprint::sanitize::eprintln(format_args!("fp review: change measures: {e:#}"))
            }
            Err(_) => {}
        }
    }
    if args.json {
        if initial {
            let mut value = serde_json::to_value(&r)?;
            value["missing_partners"] = serde_json::Value::Null;
            value["stale_calibration"] = serde_json::Value::Null;
            serde_json::to_writer(&mut *out, &value)?;
        } else {
            serde_json::to_writer(&mut *out, &r)?;
        }
        writeln!(out)?;
    } else {
        // The command that lists the rest: this one, as given.
        let command = if args.staged {
            "fp review --staged".to_owned()
        } else if args.base == "HEAD" {
            "fp review".to_owned()
        } else {
            format!("fp review --base {}", args.base)
        };
        let how = review::Shown {
            hint: args.hint,
            all: args.all,
            command: &command,
        };
        write!(
            out,
            "{}",
            review::text_with_unborn(&r, how, project.repo.as_deref(), initial)
        )?;
        if initial && !args.hint {
            writeln!(out, "history unavailable: this branch has no commits yet")?;
        }
    }
    Ok(())
}
