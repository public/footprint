//! `fp review`: before committing, whether the change wants refactoring first. Advice only:
//! it always exits 0, so a hook running it never stops a commit.

use std::io::Write;
use std::path::PathBuf;

use clap::Args;
use footprint::project::Project;
use footprint::review::{self, Against};

use super::Load;

#[derive(Args)]
pub struct ReviewArgs {
    /// Review what `git commit` would record (the index against HEAD), not the working tree.
    #[arg(long, conflicts_with = "base")]
    staged: bool,
    /// Review the working tree against this commit (a branch's base, say `origin/main`).
    #[arg(long, default_value = "HEAD")]
    base: String,
    /// For a git hook: print nothing when there is nothing to say, and never an error.
    #[arg(long)]
    hint: bool,
    /// The repository (default: the one the current directory is in).
    #[arg(long)]
    root: Option<PathBuf>,
    /// Print as JSON.
    #[arg(long)]
    json: bool,
    /// Add `fp review --staged --hint` to the repository's pre-commit hook (a marked section,
    /// kept apart from anything else in the hook) and exit.
    #[arg(long, conflicts_with = "uninstall_hook")]
    install_hook: bool,
    /// Take that section out of the pre-commit hook and exit.
    #[arg(long)]
    uninstall_hook: bool,
    #[command(flatten)]
    load: Load,
}

pub fn run(args: ReviewArgs, out: &mut impl Write) {
    if args.install_hook || args.uninstall_hook {
        if let Err(e) = hook(&args, out) {
            eprintln!("fp review: {e:#}");
        }
        return;
    }
    if let Err(e) = review(&args, out)
        && !args.hint
    {
        eprintln!("fp review: {e:#}");
    }
}

fn review(args: &ReviewArgs, out: &mut impl Write) -> anyhow::Result<()> {
    let start = args.root.clone().unwrap_or_else(|| PathBuf::from("."));
    let top = std::process::Command::new("git")
        .arg("-C")
        .arg(&start)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    anyhow::ensure!(top.status.success(), "not in a git repository");
    let repo = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    let project = Project::load(std::slice::from_ref(&repo), &args.load.options(true))?;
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
    let r = review::review(&project, &repo, &against, &shown)?;
    if args.json {
        serde_json::to_writer(&mut *out, &r)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", review::text(&r, args.hint))?;
    }
    Ok(())
}

const BEGIN: &str = "# >>> fp review: advice before each commit (footprint) >>>";
const END: &str = "# <<< fp review <<<";

/// The hook's section: advice only, bounded in time, silent when fp is missing or fails. It
/// leaves the hook's exit status as the lines before it set it, so a check those lines make
/// still stops the commit.
fn section() -> String {
    format!(
        "{BEGIN}\n\
         fp_review_status=$?\n\
         if command -v fp >/dev/null 2>&1; then\n\
         \x20 if command -v timeout >/dev/null 2>&1; then timeout 20 fp review --staged --hint 2>/dev/null\n\
         \x20 else fp review --staged --hint 2>/dev/null; fi\n\
         fi\n\
         (exit $fp_review_status)\n\
         {END}\n"
    )
}

/// Add the section to (or take it out of) the pre-commit hook git runs for this repository.
fn hook(args: &ReviewArgs, out: &mut impl Write) -> anyhow::Result<()> {
    let start = args.root.clone().unwrap_or_else(|| PathBuf::from("."));
    let git_path = std::process::Command::new("git")
        .arg("-C")
        .arg(&start)
        .args(["rev-parse", "--path-format=absolute", "--git-path", "hooks"])
        .output()?;
    anyhow::ensure!(git_path.status.success(), "not in a git repository");
    let dir = PathBuf::from(String::from_utf8_lossy(&git_path.stdout).trim());
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("pre-commit");
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    // Whatever else the hook holds stays as it is.
    let mut kept = String::new();
    let mut inside = false;
    for line in old.lines() {
        if line == BEGIN {
            inside = true;
        } else if line == END {
            inside = false;
        } else if !inside {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    let new = if args.uninstall_hook {
        kept
    } else {
        let head = if kept.trim().is_empty() {
            "#!/bin/sh\n".to_owned()
        } else {
            kept
        };
        format!("{head}{}", section())
    };
    std::fs::write(&file, &new)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&file)?.permissions();
        p.set_mode(p.mode() | 0o755);
        std::fs::set_permissions(&file, p)?;
    }
    let did = if args.uninstall_hook {
        "removed fp review from"
    } else {
        "fp review runs before each commit:"
    };
    writeln!(out, "{did} {}", file.display())?;
    Ok(())
}
