//! `fp install-hooks`: fp's advice in a repository's git hooks. A post-checkout section says
//! to run `fp plan` when a branch for an issue starts (`fp plan --pickup`), and a pre-commit
//! section gives `fp review`'s advice on what is about to be committed. Each is kept apart from
//! anything else in its hook by marker lines, so installing again replaces fp's sections and
//! `--uninstall` leaves the rest; neither changes whether git's command succeeds.

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::Args;

#[derive(Args)]
pub struct InstallHooksArgs {
    /// The repository (default: the one the current directory is in).
    #[arg(long)]
    root: Option<PathBuf>,
    /// Take fp's sections out of the hooks instead.
    #[arg(long)]
    uninstall: bool,
}

/// The hooks fp adds to, the marker lines of its section in each, and what it runs.
fn sections() -> [(&'static str, &'static str, &'static str, String); 2] {
    [
        (
            "post-checkout",
            "# >>> fp plan: a hint when a branch for an issue starts (footprint) >>>",
            "# <<< fp plan <<<",
            // post-checkout's third argument is 1 for a branch checkout, 0 for a file checkout.
            quiet("fp plan --pickup", 10, "[ \"$3\" = 1 ]"),
        ),
        (
            "pre-commit",
            "# >>> fp review: advice before each commit (footprint) >>>",
            "# <<< fp review <<<",
            quiet("fp review --staged --hint", 20, "true"),
        ),
    ]
}

pub fn run(args: InstallHooksArgs, out: &mut impl Write) -> anyhow::Result<()> {
    let start = args.root.unwrap_or_else(|| PathBuf::from("."));
    for (name, begin, end, body) in sections() {
        let file = set(
            &start,
            name,
            begin,
            end,
            (!args.uninstall).then_some(body.as_str()),
        )?;
        let did = if args.uninstall {
            "removed fp from"
        } else {
            "fp advises in"
        };
        writeln!(out, "{did} {}", file.display())?;
    }
    Ok(())
}

/// A section's body that runs `command` (an fp command line) as advice when the shell test
/// `when` holds: under a `timeout` of `seconds` where there is one, silent when fp is missing
/// or fails, and leaving the hook's exit status as the lines before it set it, so a check
/// those lines make still counts.
fn quiet(command: &str, seconds: u32, when: &str) -> String {
    format!(
        "fp_hook_status=$?\n\
         if {when} && command -v fp >/dev/null 2>&1; then\n\
         \x20 if command -v timeout >/dev/null 2>&1; then timeout {seconds} {command} 2>/dev/null\n\
         \x20 else {command} 2>/dev/null; fi\n\
         fi\n\
         (exit $fp_hook_status)\n"
    )
}

/// Put `body` between `begin` and `end` in the git hook `name` for the repository at `start`
/// (where git looks for hooks: core.hooksPath, shared by worktrees), or with `None` take the
/// section out. Returns the hook's path.
fn set(
    start: &Path,
    name: &str,
    begin: &str,
    end: &str,
    body: Option<&str>,
) -> anyhow::Result<PathBuf> {
    let git_path = std::process::Command::new("git")
        .arg("-C")
        .arg(start)
        .args(["rev-parse", "--path-format=absolute", "--git-path", "hooks"])
        .output()?;
    anyhow::ensure!(git_path.status.success(), "not in a git repository");
    let dir = PathBuf::from(String::from_utf8_lossy(&git_path.stdout).trim());
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(name);
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    // Whatever else the hook holds stays as it is.
    let mut kept = String::new();
    let mut inside = false;
    for line in old.lines() {
        if line == begin {
            inside = true;
        } else if line == end {
            inside = false;
        } else if !inside {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    let new = match body {
        // A hook that held only fp's section goes with it.
        None if kept.trim().is_empty() || kept.trim() == "#!/bin/sh" => {
            if file.exists() {
                std::fs::remove_file(&file)?;
            }
            return Ok(file);
        }
        None => kept,
        Some(body) => {
            let head = if kept.trim().is_empty() {
                "#!/bin/sh\n".to_owned()
            } else {
                kept
            };
            format!("{head}{begin}\n{body}{end}\n")
        }
    };
    std::fs::write(&file, &new)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&file)?.permissions();
        p.set_mode(p.mode() | 0o755);
        std::fs::set_permissions(&file, p)?;
    }
    Ok(file)
}
