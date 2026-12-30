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

/// An unborn branch is a symbolic HEAD whose target ref does not exist. Other git failures
/// must remain errors, not be mistaken for an empty repository.
fn unborn_head(repo: &std::path::Path, head: &std::process::Output) -> anyhow::Result<bool> {
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
    };
    if head.status.success() {
        return Ok(false);
    }
    if head.status.code() == Some(1) {
        let symbolic = run(&["symbolic-ref", "-q", "HEAD"])?;
        if symbolic.status.success() {
            let name = String::from_utf8(symbolic.stdout)?;
            let target = run(&["show-ref", "--verify", "--quiet", name.trim()])?;
            if target.status.code() == Some(1) {
                return Ok(true);
            }
        }
    }
    let error = String::from_utf8_lossy(&head.stderr);
    let error = error.trim();
    anyhow::bail!(
        "git rev-parse HEAD failed: {}",
        if error.is_empty() {
            "the branch reference is invalid or unreadable"
        } else {
            error
        }
    )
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
    let initial = unborn_head(&repo, &top)?;
    if initial && !args.staged {
        anyhow::bail!("this branch has no commits yet; use --staged to review files in the index");
    }
    let mut options = args.load.options(true);
    if initial {
        options.history = false;
    }
    options.splits = false;
    options.clones = false;
    // The one measurement of the tree serves the change measures too.
    options.clone_tokens = args.json;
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
    let answers = review::ChangeAnswers::gather_initial(&repo, &against, args.json, initial)?;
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
    if args.json {
        // Only here: the text output doesn't pay for it.
        match review::change_measures_with_answers(&repo, &answers, &project) {
            Ok(m) => r.change_measures = Some(m),
            // `--hint` promises no errors.
            Err(e) if !args.hint => {
                footprint::sanitize::eprintln(format_args!("fp review: change measures: {e:#}"))
            }
            Err(_) => {}
        }
        if initial {
            let mut value = serde_json::to_value(&r)?;
            value["missing_partners"] = serde_json::Value::Null;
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
            review::text_with_repo(&r, how, project.repo.as_deref())
        )?;
        if initial && !args.hint {
            writeln!(out, "history unavailable: this branch has no commits yet")?;
        }
    }
    Ok(())
}
