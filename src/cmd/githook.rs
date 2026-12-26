//! `fp install-hooks`: fp's advice in a repository's git hooks. A post-checkout section says
//! to run `fp plan` when a branch for an issue starts (`fp plan --pickup`), and a pre-commit
//! section gives `fp review`'s advice on what is about to be committed. Each is kept apart from
//! anything else in its hook by marker lines, so installing again replaces fp's sections and
//! `--uninstall` leaves the rest; neither changes whether git's command succeeds.
//!
//! A hook that isn't a shell script is not added to: one with another interpreter (a Python
//! hook) is moved to `<hook>.fp-chained` and run first by fp's wrapper, so it still runs, and
//! its failure still fails the hook unless you add lines after fp's block; `--uninstall` moves
//! it back when the wrapper holds nothing of the user's. When the hook also has lines outside
//! fp's markers, `--uninstall` leaves those lines and `<hook>.fp-chained`, puts the call to it
//! where fp's section was with `|| exit $?` (so a failing chained hook stops the hook, as it did
//! before fp was installed), and says so; installing again folds that call back into fp's
//! section so it runs once. Because lines after fp's block decide the status, a re-install
//! keeps the block where it was. A compiled hook is left alone, and fp says so. Before writing
//! either hook fp checks both: when a non-shell hook would overwrite an existing
//! `<hook>.fp-chained`, or fp's markers don't pair up, fp changes nothing and refuses with what
//! to do.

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
    super::require_existing(&args.root)?;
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
    // Check every hook before writing any, so a refusal changes nothing.
    for (name, begin, end, _) in sections() {
        let file = dir.join(name);
        if is_binary(&file) {
            continue;
        }
        let old = std::fs::read_to_string(&file).unwrap_or_default();
        let chained = dir.join(format!("{name}.fp-chained"));
        inspect(&file, &chained, &old, begin, end, !args.uninstall)?;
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
        let (file, chained_left) = set(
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
        if chained_left {
            let chained = dir.join(format!("{name}.fp-chained"));
            writeln!(
                out,
                "fp: left your lines in {} and kept the call to {} where fp's block was, \
                 because {} still has lines outside fp's block; that call stops the hook if {} \
                 fails",
                file.display(),
                chained.display(),
                file.display(),
                chained.display()
            )?;
        }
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

/// The parts of a hook text outside fp's marked section.
struct Section {
    before: String,
    after: String,
    found: bool,
}

impl Section {
    fn kept(&self) -> String {
        format!("{}{}", self.before, self.after)
    }
}

/// The line that runs the hook fp chained to inside its section.
fn chained_line(name: &str) -> String {
    format!("\"$(dirname \"$0\")/{name}.fp-chained\" \"$@\"")
}

/// The line fp leaves outside its markers on `--uninstall` when the hook has user lines too:
/// it runs the hook fp chained to and stops the hook if it fails, as the original hook did
/// before fp wrapped it.
fn chained_call(name: &str) -> String {
    format!("{} || exit $?\n", chained_line(name))
}

/// Whether fp can work with this hook at all, without changing it. Refuses a hook whose
/// markers don't pair up, one that holds markers but isn't a shell script, and a new non-shell
/// hook that would overwrite an existing `.fp-chained`.
fn inspect(
    file: &Path,
    chained: &Path,
    old: &str,
    begin: &str,
    end: &str,
    install: bool,
) -> anyhow::Result<Section> {
    let section = split_section(old, begin, end, file)?;
    if section.found && !is_shell(old) {
        anyhow::bail!(
            "{} isn't a shell script but holds fp's markers, so fp can't tell what is its own; \
             restore the shell wrapper (or remove the markers and their lines) and run \
             `fp install-hooks` again",
            file.display()
        );
    }
    if install && !section.found && !is_shell(old) && chained.exists() {
        anyhow::bail!(
            "{} is a non-shell hook and {} already exists; refusing to overwrite the hook fp \
             chained to. Merge the two hooks into {}, remove {}, then run `fp install-hooks` \
             again",
            file.display(),
            chained.display(),
            file.display(),
            chained.display()
        );
    }
    Ok(section)
}

/// Remove the exact line `line` (without its newline) wherever it appears outside a section.
fn without_line(text: &str, line: &str) -> String {
    let mut kept = String::new();
    for raw in text.split_inclusive('\n') {
        let bare = raw.strip_suffix('\n').unwrap_or(raw);
        let bare = bare.strip_suffix('\r').unwrap_or(bare);
        if bare != line {
            kept.push_str(raw);
        }
    }
    kept
}

/// Replace the first line exactly equal to `line` (without its newline) in `text` with
/// `replacement`, dropping any later copies of that line. None when `text` has no such line.
fn replace_line(text: &str, line: &str, replacement: &str) -> Option<String> {
    let mut out = String::new();
    let mut replaced = false;
    for raw in text.split_inclusive('\n') {
        let bare = raw.strip_suffix('\n').unwrap_or(raw);
        let bare = bare.strip_suffix('\r').unwrap_or(bare);
        if bare == line {
            if !replaced {
                out.push_str(replacement);
                replaced = true;
            }
            continue;
        }
        out.push_str(raw);
    }
    replaced.then_some(out)
}

/// Put `body` between `begin` and `end` in the git hook `name` in `dir` (where git looks for
/// hooks), or with `None` take the section out. Returns the hook's path and whether uninstall
/// left the chained hook's call in place for the user's lines. Whatever is outside fp's
/// markers stays as it is; a state fp can't sort out is refused without changing anything.
fn set(
    dir: &Path,
    name: &str,
    begin: &str,
    end: &str,
    body: Option<&str>,
) -> anyhow::Result<(PathBuf, bool)> {
    std::fs::create_dir_all(dir)?;
    let file = dir.join(name);
    let chained = dir.join(format!("{name}.fp-chained"));
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let section = inspect(&file, &chained, &old, begin, end, body.is_some())?;
    let has_section = section.found;
    let mut kept = section.kept();
    if body.is_none() && !has_section {
        // Nothing of fp's was in it: leave the file and its mode alone.
        return Ok((file, false));
    }
    let mut body = body.map(str::to_owned);
    if let Some(b) = &mut body {
        if !has_section && !is_shell(&old) {
            // Another interpreter's hook: keep it as it is, and run it first from the wrapper.
            std::fs::rename(&file, &chained)?;
            kept.clear();
        }
        if chained.exists() {
            *b = format!("{}\n{b}", chained_line(name));
        }
    }
    let body = body.as_deref();
    let only_fp = kept.trim().is_empty() || kept.trim() == "#!/bin/sh";
    if body.is_none() && chained.exists() && has_section && only_fp {
        // Take the wrapper away and put the hook it chained to back.
        std::fs::remove_file(&file)?;
        std::fs::rename(&chained, &file)?;
        return Ok((file, false));
    }
    // Whatever else the hook holds stays as it is.
    let mut chained_left = false;
    let new = match body {
        // A hook that held only fp's section goes with it.
        None if only_fp => {
            if file.exists() {
                std::fs::remove_file(&file)?;
            }
            return Ok((file, false));
        }
        None if has_section && chained.exists() => {
            // Keep the user's lines where they are and run the chained hook where fp's block
            // was, without fp's markers or advice.
            chained_left = true;
            format!("{}{}{}", section.before, chained_call(name), section.after)
        }
        None => kept,
        Some(body) => {
            let block = format!("{begin}\n{body}{end}\n");
            let call = chained_call(name);
            let call_line = call.trim_end_matches('\n');
            if has_section {
                // Keep fp's block where it was, so lines the user put after it still decide
                // the hook's status.
                let before = if chained.exists() {
                    without_line(&section.before, call_line)
                } else {
                    section.before.clone()
                };
                let after = if chained.exists() {
                    without_line(&section.after, call_line)
                } else {
                    section.after.clone()
                };
                format!("{before}{block}{after}")
            } else {
                let mut head = if kept.trim().is_empty() {
                    "#!/bin/sh\n".to_owned()
                } else {
                    if !kept.ends_with('\n') {
                        kept.push('\n');
                    }
                    kept
                };
                if chained.exists() {
                    if let Some(folded) = replace_line(&head, call_line, &block) {
                        head = folded;
                    } else {
                        head.push_str(&block);
                    }
                    head
                } else {
                    head.push_str(&block);
                    head
                }
            }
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
    Ok((file, chained_left))
}

/// Split `text` into the parts before and after fp's marked section. Refuses when the markers
/// don't pair up, because then fp can't tell what is its own.
fn split_section(text: &str, begin: &str, end: &str, file: &Path) -> anyhow::Result<Section> {
    let mut before = String::new();
    let mut after = String::new();
    let mut found = false;
    let mut inside = false;
    for raw in text.split_inclusive('\n') {
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line == begin {
            anyhow::ensure!(
                !inside && !found,
                "{}: fp's section markers are repeated or nested; remove everything between \
                 \"{begin}\" and \"{end}\" yourself, then run `fp install-hooks` again",
                file.display()
            );
            inside = true;
            found = true;
        } else if line == end {
            anyhow::ensure!(
                inside,
                "{}: fp's end marker \"{end}\" has no start marker; remove that line (or \
                 restore the start marker) and run `fp install-hooks` again",
                file.display()
            );
            inside = false;
        } else if inside {
            continue;
        } else if found {
            after.push_str(raw);
        } else {
            before.push_str(raw);
        }
    }
    anyhow::ensure!(
        !inside,
        "{}: fp's start marker \"{begin}\" has no end marker; add the end marker after fp's \
         section (or remove the section) and run `fp install-hooks` again",
        file.display()
    );
    Ok(Section {
        before,
        after,
        found,
    })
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
#[path = "../../tests/common/runnable.rs"]
mod runnable;

#[cfg(all(test, unix))]
mod tests {
    use super::runnable::{executable, fresh_copy};
    use super::*;

    #[test]
    fn a_timed_out_hook_command_says_so_and_keeps_the_hooks_status() {
        let dir = std::env::temp_dir().join(format!("fp-githook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake = bin.join("fp");
        executable(&fake, "#!/bin/sh\nsleep 5\n");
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
        // fp wrote the hook in this process, and the test may run it.
        let hook = root.join(".git/hooks/pre-commit");
        if hook.exists() {
            fresh_copy(&hook);
        }
        String::from_utf8(out).unwrap()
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
    fn a_non_shell_hook_does_not_overwrite_the_hook_fp_chained() {
        let root = repo("chain-clash");
        let hook = root.join(".git/hooks/pre-commit");
        let chained = root.join(".git/hooks/pre-commit.fp-chained");
        let post = root.join(".git/hooks/post-checkout");
        let first = b"#!/usr/bin/env python3\nprint('first')\n";
        let second = b"#!/usr/bin/env python3\nprint('second')\n";
        executable(&hook, first);
        install(&root, false);
        assert_eq!(std::fs::read(&chained).unwrap(), first);
        // A new non-shell hook written over fp's wrapper must not replace the chained hook.
        executable(&hook, second);
        // The other hook is not fp's either: a refusal must leave it alone too.
        let post_bytes = b"#!/bin/sh\necho my post-checkout\n";
        executable(&post, post_bytes);
        for _ in 0..2 {
            let mut out = Vec::new();
            let err = run(
                InstallHooksArgs {
                    root: Some(root.clone()),
                    uninstall: false,
                },
                &mut out,
            )
            .unwrap_err();
            let said = format!("{err:#}");
            assert!(said.contains("refusing"), "{said}");
            assert!(said.contains("pre-commit.fp-chained"), "{said}");
            assert!(said.contains("install-hooks"), "{said}");
            assert_eq!(std::fs::read(&hook).unwrap(), second);
            assert_eq!(std::fs::read(&chained).unwrap(), first);
            assert_eq!(std::fs::read(&post).unwrap(), post_bytes);
        }
        // Uninstalling doesn't guess which non-shell hook is the user's either.
        install(&root, true);
        assert_eq!(std::fs::read(&hook).unwrap(), second);
        assert_eq!(std::fs::read(&chained).unwrap(), first);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstall_keeps_user_lines_in_a_chained_wrapper() {
        let root = repo("wrapper-lines");
        let hook = root.join(".git/hooks/pre-commit");
        let chained = root.join(".git/hooks/pre-commit.fp-chained");
        let python = b"#!/usr/bin/env python3\nprint('chained')\n";
        executable(&hook, python);
        install(&root, false);
        // The user adds a line to the wrapper outside fp's markers.
        let mut wrapper = std::fs::read_to_string(&hook).unwrap();
        wrapper.push_str("echo user-line\n");
        std::fs::write(&hook, &wrapper).unwrap();
        let said = install(&root, true);
        assert!(said.contains("left your lines"), "{said}");
        assert!(said.contains("pre-commit.fp-chained"), "{said}");
        assert!(said.contains("stops the hook"), "{said}");
        let left = std::fs::read_to_string(&hook).unwrap();
        assert!(left.contains("echo user-line\n"), "{left}");
        assert_eq!(left.matches("pre-commit.fp-chained").count(), 1, "{left}");
        assert!(!left.contains("fp review"), "{left}");
        assert!(!left.contains("# >>>"), "{left}");
        assert!(left.starts_with("#!/bin/sh\n"), "{left}");
        assert_eq!(std::fs::read(&chained).unwrap(), python);
        // Installing again folds the chained call into fp's block and keeps the user's line.
        install(&root, false);
        let once = std::fs::read_to_string(&hook).unwrap();
        assert!(once.contains("echo user-line\n"), "{once}");
        assert_eq!(once.matches("pre-commit.fp-chained").count(), 1, "{once}");
        assert_eq!(once.matches("# >>>").count(), 1, "{once}");
        install(&root, false);
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), once);
        assert_eq!(std::fs::read(&chained).unwrap(), python);
        // Uninstalling twice leaves the user's line and the chained hook alone.
        install(&root, true);
        let twice = std::fs::read_to_string(&hook).unwrap();
        assert!(twice.contains("echo user-line\n"), "{twice}");
        assert_eq!(twice.matches("pre-commit.fp-chained").count(), 1, "{twice}");
        assert!(!twice.contains("fp review"), "{twice}");
        install(&root, true);
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), twice);
        assert_eq!(std::fs::read(&chained).unwrap(), python);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_wrapped_hook_with_user_lines_runs_after_uninstall_and_once_after_reinstall() {
        let root = repo("chain-run");
        let hook = root.join(".git/hooks/pre-commit");
        let chained = root.join(".git/hooks/pre-commit.fp-chained");
        let ran = root.join("chained-ran");
        let user_ran = root.join("user-ran");
        let python = format!(
            "#!/usr/bin/env python3\nopen({:?}, 'a').write('x\\n')\n",
            ran.display().to_string()
        );
        executable(&hook, python.as_bytes());
        install(&root, false);
        let mut wrapper = std::fs::read_to_string(&hook).unwrap();
        wrapper.push_str(&format!("echo x >> '{}'\n", user_ran.display()));
        std::fs::write(&hook, &wrapper).unwrap();
        fresh_copy(&hook);
        // A fake fp so the reinstalled advice step stays quick.
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        executable(&bin.join("fp"), b"#!/bin/sh\nexit 0\n");
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );

        install(&root, true);
        let left = std::fs::read_to_string(&hook).unwrap();
        assert_eq!(left.matches("pre-commit.fp-chained").count(), 1, "{left}");
        assert!(left.contains("|| exit $?"), "{left}");
        assert!(!left.contains("fp review"), "{left}");
        // Running the uninstalled hook runs the original and the user's line.
        let status = std::process::Command::new(&hook)
            .env("PATH", &path)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read_to_string(&ran).unwrap(), "x\n");
        assert_eq!(std::fs::read_to_string(&user_ran).unwrap(), "x\n");
        // Its failure still fails the hook.
        executable(&chained, b"#!/usr/bin/env python3\nraise SystemExit(3)\n");
        let status = std::process::Command::new(&hook)
            .env("PATH", &path)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(3));
        // Restore it, install again, and run: the original runs once, not twice.
        executable(&chained, python.as_bytes());
        let _ = std::fs::remove_file(&ran);
        let _ = std::fs::remove_file(&user_ran);
        install(&root, false);
        let again = std::fs::read_to_string(&hook).unwrap();
        assert_eq!(again.matches("pre-commit.fp-chained").count(), 1, "{again}");
        assert!(!again.contains("|| exit $?"), "{again}");
        let status = std::process::Command::new(&hook)
            .env("PATH", &path)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read_to_string(&ran).unwrap(), "x\n");
        assert_eq!(std::fs::read_to_string(&user_ran).unwrap(), "x\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reinstalling_keeps_fps_block_above_a_check_the_user_put_after_it() {
        let root = repo("block-order");
        let hook = root.join(".git/hooks/pre-commit");
        let chained = root.join(".git/hooks/pre-commit.fp-chained");
        let ran = root.join("chained-ran");
        let python = format!(
            "#!/usr/bin/env python3\nopen({:?}, 'a').write('x\\n')\n",
            ran.display().to_string()
        );
        executable(&hook, python.as_bytes());
        install(&root, false);
        // The user's check sits after fp's block and fails.
        let mut wrapper = std::fs::read_to_string(&hook).unwrap();
        wrapper.push_str("false\n");
        std::fs::write(&hook, &wrapper).unwrap();
        fresh_copy(&hook);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        executable(&bin.join("fp"), b"#!/bin/sh\nexit 0\n");
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let run_fails_once = || {
            let _ = std::fs::remove_file(&ran);
            let status = std::process::Command::new(&hook)
                .env("PATH", &path)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(1));
            assert_eq!(std::fs::read_to_string(&ran).unwrap(), "x\n");
        };
        let installed = std::fs::read_to_string(&hook).unwrap();
        run_fails_once();
        // Installing again leaves the file byte-identical and the block in place.
        install(&root, false);
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), installed);
        run_fails_once();
        install(&root, false);
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), installed);
        run_fails_once();
        // Uninstall puts the chained call where the block was, still before the check.
        install(&root, true);
        let left = std::fs::read_to_string(&hook).unwrap();
        assert!(!left.contains("# >>>"), "{left}");
        run_fails_once();
        // Installing once more folds the call back where it was; the check still fails.
        install(&root, false);
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), installed);
        run_fails_once();
        assert_eq!(std::fs::read(&chained).unwrap(), python.as_bytes());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_blank_line_after_the_shebang_still_restores_a_chained_hook() {
        let root = repo("blank-line");
        let hook = root.join(".git/hooks/pre-commit");
        let chained = root.join(".git/hooks/pre-commit.fp-chained");
        let python = b"#!/usr/bin/env python3\nprint('chained')\n";
        executable(&hook, python);
        install(&root, false);
        let wrapper = std::fs::read_to_string(&hook).unwrap();
        std::fs::write(&hook, format!("{wrapper}\n")).unwrap();
        install(&root, true);
        assert_eq!(std::fs::read(&hook).unwrap(), python);
        assert!(!chained.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn user_lines_outside_fps_section_survive_install_and_uninstall() {
        let root = repo("shell-lines");
        let hook = root.join(".git/hooks/pre-commit");
        let before = b"#!/bin/sh\necho before\n";
        executable(&hook, before);
        install(&root, false);
        let mut with_after = std::fs::read_to_string(&hook).unwrap();
        with_after.push_str("echo after\n");
        std::fs::write(&hook, &with_after).unwrap();
        install(&root, false);
        let twice = std::fs::read_to_string(&hook).unwrap();
        assert!(twice.contains("echo before\n"), "{twice}");
        assert!(twice.contains("echo after\n"), "{twice}");
        assert_eq!(twice.matches("# >>>").count(), 1, "{twice}");
        install(&root, true);
        let left = std::fs::read_to_string(&hook).unwrap();
        assert_eq!(left, "#!/bin/sh\necho before\necho after\n");
        install(&root, true);
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), left);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unpaired_fp_markers_are_refused_without_changing_the_hook() {
        let root = repo("bad-markers");
        let hook = root.join(".git/hooks/pre-commit");
        let post = root.join(".git/hooks/post-checkout");
        let text = format!("#!/bin/sh\necho mine\n{}\necho keep-me\n", sections()[1].1);
        executable(&hook, text.as_bytes());
        let post_bytes = b"#!/bin/sh\necho my post-checkout\n";
        executable(&post, post_bytes);
        for uninstall in [false, true] {
            let mut out = Vec::new();
            let err = run(
                InstallHooksArgs {
                    root: Some(root.clone()),
                    uninstall,
                },
                &mut out,
            )
            .unwrap_err();
            let said = format!("{err:#}");
            assert!(said.contains("no end marker"), "{said}");
            assert!(said.contains("install-hooks"), "{said}");
            assert_eq!(std::fs::read_to_string(&hook).unwrap(), text);
            assert_eq!(std::fs::read(&post).unwrap(), post_bytes);
        }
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
