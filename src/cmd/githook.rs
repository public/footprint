//! `fp install-hooks`: fp's advice in a repository's git hooks. A post-checkout section says
//! to run `fp plan` when a branch for an issue starts (`fp plan --pickup`), and a pre-commit
//! section gives `fp review`'s advice on what is about to be committed. Each is kept apart from
//! anything else in its hook by marker lines, so installing again replaces fp's sections and
//! `--uninstall` leaves the rest; neither changes whether git's command succeeds.
//!
//! A hook that isn't a shell script is not added to: one with another interpreter (a Python
//! hook) is moved to `<hook>.fp-chained` and run first by fp's wrapper, so it still runs and
//! still decides the hook's status; `--uninstall` moves it back. A compiled hook is left
//! alone, and fp says so.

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
    let dir = hooks_dir(&start)?;
    if not_a_directory(&dir) {
        let what = if args.uninstall {
            "removing nothing"
        } else {
            "installing nothing"
        };
        writeln!(
            out,
            "fp: hooks are disabled by core.hooksPath ({} is not a directory); {what}",
            dir.display()
        )?;
        return Ok(());
    }
    for (name, begin, end, body) in sections() {
        let file = dir.join(name);
        if is_binary(&file) {
            if args.uninstall {
                // Nothing of fp's is in it.
                continue;
            }
            writeln!(
                out,
                "fp: {} is a compiled hook; leaving it alone. To get fp's advice, run \
                 `fp review --staged --hint` (or `fp plan --pickup`) from it, or from a shell \
                 hook that runs it",
                file.display()
            )?;
            continue;
        }
        let file = set(
            &dir,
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
         \x20 if command -v timeout >/dev/null 2>&1; then\n\
         \x20 \x20 timeout {seconds} {command} 2>/dev/null\n\
         \x20 \x20 if [ $? -eq 124 ]; then echo \"fp: timed out after {seconds}s; advice skipped\"; fi\n\
         \x20 else {command} 2>/dev/null; fi\n\
         fi\n\
         (exit $fp_hook_status)\n"
    )
}

/// The directory git looks for hooks in: core.hooksPath when set (shared by worktrees),
/// else the repository's own hooks directory.
fn hooks_dir(start: &Path) -> anyhow::Result<PathBuf> {
    let git_path = std::process::Command::new("git")
        .arg("-C")
        .arg(start)
        .args(["rev-parse", "--path-format=absolute", "--git-path", "hooks"])
        .output()?;
    anyhow::ensure!(git_path.status.success(), "not in a git repository");
    Ok(PathBuf::from(
        String::from_utf8_lossy(&git_path.stdout).trim(),
    ))
}

/// Whether `path` is not a directory, so git ignores hooks there: an existing non-directory
/// (a file, `/dev/null`), or a path whose parent is not a directory.
fn not_a_directory(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) => !meta.is_dir(),
        Err(e) => e.kind() == std::io::ErrorKind::NotADirectory,
    }
}

/// Put `body` between `begin` and `end` in the git hook `name` in `dir` (where git looks for
/// hooks), or with `None` take the section out. Returns the hook's path.
fn set(
    dir: &Path,
    name: &str,
    begin: &str,
    end: &str,
    body: Option<&str>,
) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let file = dir.join(name);
    let chained = dir.join(format!("{name}.fp-chained"));
    let mut old = std::fs::read_to_string(&file).unwrap_or_default();
    let mut body = body.map(str::to_owned);
    if let Some(b) = &mut body {
        if !old.contains(begin) && !is_shell(&old) {
            // Another interpreter's hook: keep it as it is, and run it first from the wrapper.
            std::fs::rename(&file, &chained)?;
            old = String::new();
        }
        if chained.exists() {
            *b = format!("\"$(dirname \"$0\")/{name}.fp-chained\" \"$@\"\n{b}");
        }
    }
    let body = body.as_deref();
    if body.is_none() && chained.exists() && old.contains(begin) {
        // Take the wrapper away and put the hook it chained to back.
        std::fs::remove_file(&file)?;
        std::fs::rename(&chained, &file)?;
        return Ok(file);
    }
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

/// Whether a hook's text is for a POSIX shell: no shebang (git runs it with `sh`), or one that
/// names a shell.
fn is_shell(text: &str) -> bool {
    let Some(line) = text.strip_prefix("#!") else {
        return true;
    };
    let mut words = line.lines().next().unwrap_or("").split_whitespace();
    let mut program = words.next().unwrap_or("");
    if program.rsplit('/').next() == Some("env") {
        program = words.find(|w| !w.starts_with('-')).unwrap_or("");
    }
    matches!(
        program.rsplit('/').next().unwrap_or(""),
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "ash" | "busybox" | ""
    )
}

/// Whether the file at `path` is a compiled hook (not text).
fn is_binary(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|b| std::str::from_utf8(&b).is_err() || b.contains(&0))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_timed_out_hook_command_says_so_and_keeps_the_hooks_status() {
        let dir = std::env::temp_dir().join(format!("fp-githook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake = bin.join("fp");
        std::fs::write(&fake, "#!/bin/sh\nsleep 5\n").unwrap();
        let mut perms = std::fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake, perms).unwrap();
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        // A check earlier in the hook fails, then the advice section times out.
        let script = format!("false\n{}", quiet("fp review --staged --hint", 1, "true"));
        let out = std::process::Command::new("sh")
            .args(["-c", &script])
            .env("PATH", path)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "the earlier check still fails");
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            said.lines().collect::<Vec<_>>(),
            ["fp: timed out after 1s; advice skipped"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn repo(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("fp-githook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success();
        assert!(ok);
        // Whatever core.hooksPath the machine sets (CI sets /dev/null), hooks go here.
        let hooks = root.join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["config", "core.hooksPath"])
            .arg(&hooks)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        root
    }

    fn install(root: &Path, uninstall: bool) -> String {
        let mut out = Vec::new();
        run(
            InstallHooksArgs {
                root: Some(root.to_owned()),
                uninstall,
            },
            &mut out,
        )
        .unwrap();
        String::from_utf8(out).unwrap()
    }

    fn executable(path: &Path, content: &[u8]) {
        std::fs::write(path, content).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_python_hook_still_runs_and_fp_runs_after_it() {
        let root = repo("py");
        let hook = root.join(".git/hooks/pre-commit");
        let marker = root.join("python-ran");
        let python = format!(
            "#!/usr/bin/env python3\nopen({:?}, 'w').write('x')\nraise SystemExit(0)\n",
            marker.display().to_string()
        );
        executable(&hook, python.as_bytes());
        // A fake fp on the path records that it ran.
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fp_ran = root.join("fp-ran");
        executable(
            &bin.join("fp"),
            format!("#!/bin/sh\ntouch {}\n", fp_ran.display()).as_bytes(),
        );
        install(&root, false);
        // Installing again changes nothing more.
        let first = std::fs::read_to_string(&hook).unwrap();
        install(&root, false);
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), first);
        assert!(first.starts_with("#!/bin/sh"));
        assert_eq!(
            std::fs::read_to_string(root.join(".git/hooks/pre-commit.fp-chained")).unwrap(),
            python
        );
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let status = std::process::Command::new(&hook)
            .env("PATH", path)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(marker.exists(), "the python hook ran");
        assert!(fp_ran.exists(), "fp's step ran");
        // Its failure still fails the hook.
        executable(
            &root.join(".git/hooks/pre-commit.fp-chained"),
            b"#!/usr/bin/env python3\nraise SystemExit(3)\n",
        );
        let status = std::process::Command::new(&hook).status().unwrap();
        assert_eq!(status.code(), Some(3));
        // Uninstalling puts the python hook back.
        install(&root, true);
        assert!(
            std::fs::read_to_string(&hook)
                .unwrap()
                .starts_with("#!/usr/bin/env python3")
        );
        assert!(!root.join(".git/hooks/pre-commit.fp-chained").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_compiled_hook_is_left_alone_and_fp_says_what_to_do() {
        let root = repo("bin");
        std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
        let hook = root.join(".git/hooks/pre-commit");
        let elf: Vec<u8> = vec![0x7f, b'E', b'L', b'F', 0, 1, 2, 0xff, 0xfe];
        executable(&hook, &elf);
        let said = install(&root, false);
        assert_eq!(std::fs::read(&hook).unwrap(), elf);
        assert!(said.contains("compiled hook"), "{said}");
        assert!(said.contains("fp review --staged --hint"), "{said}");
        // The other hook is still installed.
        assert!(root.join(".git/hooks/post-checkout").exists());
        install(&root, true);
        assert_eq!(std::fs::read(&hook).unwrap(), elf);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shells_are_told_from_other_interpreters() {
        for yes in [
            "",
            "echo x\n",
            "#!/bin/sh\n",
            "#!/usr/bin/env bash\n",
            "#!/bin/bash -e\n",
        ] {
            assert!(is_shell(yes), "{yes:?}");
        }
        for no in [
            "#!/usr/bin/env python3\n",
            "#!/usr/bin/python\n",
            "#!/usr/bin/env -S node\n",
        ] {
            assert!(!is_shell(no), "{no:?}");
        }
    }
}
