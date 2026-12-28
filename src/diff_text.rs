//! A diff's text: how git is asked for it, and how its hunks are read.
//!
//! What fp counts from git mustn't depend on the user's settings. Every `git diff`, `log` and
//! `blame` a figure comes from starts with [`command`]; one that makes a diff's text or counts
//! its lines takes [`AS_GIT_MAKES_IT`] as well. A past commit is exported with
//! [`archive_command`].

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};

/// The user's settings that would change what fp reads, each held at git's own default: `-c`
/// stands over every configuration file.
const DEFAULTS: [&str; 15] = [
    "core.quotePath=false",
    // Colour codes, around the lines a diff is read by.
    "color.diff=false",
    // Which lines a change adds and removes, and how they fall into hunks.
    "diff.indentHeuristic=true",
    "diff.interHunkContext=0",
    "diff.suppressBlankEmpty=false",
    // Which files it lists, in which order.
    "diff.renames=true",
    "diff.renameLimit=1000",
    // Below the root of the work tree it would leave out every path outside that directory,
    // and name the rest from there.
    "diff.relative=false",
    "diff.orderFile=/dev/null",
    "diff.submodule=short",
    "diff.ignoreSubmodules=none",
    "diff.autoRefreshIndex=true",
    // What `git log` shows of a commit.
    "log.showSignature=false",
    "log.showRoot=true",
    "log.follow=false",
];

/// What `-c` can't hold: a diff driver is named by the repository's attributes, so its
/// `textconv` and `command` can't be set from here, and its `algorithm` stands over
/// `diff.algorithm`. For every `diff` and `log` that makes a diff's text or counts its lines.
/// `myers` is git's default.
pub(crate) const AS_GIT_MAKES_IT: [&str; 3] =
    ["--no-ext-diff", "--no-textconv", "--diff-algorithm=myers"];

/// git in `repo`, the user's settings held to [`DEFAULTS`].
pub(crate) fn command(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo);
    for setting in DEFAULTS {
        cmd.args(["-c", setting]);
    }
    // It overrides `-U`.
    cmd.env_remove("GIT_DIFF_OPTS");
    cmd
}

/// The settings that change the bytes `git archive` writes for a commit, at git's own defaults
/// on Unix. Not in [`DEFAULTS`]: a diff of the work tree needs the user's, to read the files on
/// disk as they were checked out.
const AS_COMMITTED: [&str; 2] = ["core.autocrlf=false", "core.eol=lf"];

/// git in `repo` for `archive`: line ends as the commit and its `.gitattributes` have them.
pub(crate) fn archive_command(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo);
    for setting in AS_COMMITTED {
        cmd.args(["-c", setting]);
    }
    cmd
}

/// `git diff` in `repo` as fp's reader takes it, paths under `a/` and `b/`, taking no
/// optional locks (the hooks run it).
fn diff_command(repo: &Path) -> Command {
    let mut cmd = command(repo);
    cmd.arg("diff")
        .args(AS_GIT_MAKES_IT)
        .args(["--src-prefix=a/", "--dst-prefix=b/"])
        .env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}

/// The text of `git diff` in `repo` with `args`: the revisions, and `-U` and rename detection
/// where the reader depends on them.
pub(crate) fn git_diff(repo: &Path, args: &[&str]) -> Result<String> {
    let out = diff_command(repo)
        .args(args)
        .output()
        .context("running git")?;
    if !out.status.success() {
        anyhow::bail!(
            "git diff {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `git diff-tree --stdin` in `repo` for the names of changed files, as
/// `git diff --name-only -z` reads them: one long-lived process answers one change per
/// request. Rename detection is explicit (`-M`) and uses [`DEFAULTS`]'s limit.
pub(crate) fn names_stdin_command(repo: &Path) -> Command {
    let mut cmd = command(repo);
    cmd.args(["diff-tree", "--stdin", "-r", "--name-only", "-z", "-M"])
        .args(AS_GIT_MAKES_IT)
        .args(["--src-prefix=a/", "--dst-prefix=b/"])
        .env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}

/// `git diff-tree --stdin` in `repo` for one change's patch, as
/// `git diff --unified=3 -M` reads it.
pub(crate) fn patches_stdin_command(repo: &Path) -> Command {
    let mut cmd = command(repo);
    cmd.args(["diff-tree", "--stdin", "-r", "-p", "--unified=3", "-M"])
        .args(AS_GIT_MAKES_IT)
        .args(["--src-prefix=a/", "--dst-prefix=b/"])
        .env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}

/// A hunk's two sides, from its `@@ -a[,b] +c[,d] @@` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hunk {
    pub old_start: usize,
    pub old_len: usize,
    pub new_start: usize,
    pub new_len: usize,
}

impl Hunk {
    fn parse(line: &str) -> Option<Hunk> {
        let side = |s: &str| -> Option<(usize, usize)> {
            let (start, len) = s.split_once(',').unwrap_or((s, "1"));
            Some((start.parse().ok()?, len.parse().ok()?))
        };
        let mut words = line.strip_prefix("@@ -")?.split(' ');
        let (old_start, old_len) = side(words.next()?)?;
        let (new_start, new_len) = side(words.next()?.strip_prefix('+')?)?;
        Some(Hunk {
            old_start,
            old_len,
            new_start,
            new_len,
        })
    }
}

/// What one line of a diff is.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Line<'a> {
    Hunk(Hunk),
    /// A hunk's removed or added line, without its `-` or `+`.
    Removed(&'a str),
    Added(&'a str),
    Context,
    /// Not a hunk's content: a file's header, or anything else.
    Other(&'a str),
}

/// Reads a unified diff line by line, counting each hunk's lines off against its `@@` line.
/// Until they are all read a line is content, whatever it begins with: a removed `-- x` prints
/// as `--- x` and an added `++ x` as `+++ x`, which elsewhere are a file's header. A line
/// that can't be content ends its hunk early, so a cut diff is picked up at its next header.
#[derive(Debug, Default)]
pub(crate) struct Reader {
    old_left: usize,
    new_left: usize,
}

impl Reader {
    pub(crate) fn read<'a>(&mut self, line: &'a str) -> Line<'a> {
        if self.old_left > 0 || self.new_left > 0 {
            match line.as_bytes().first() {
                Some(b'-') if self.old_left > 0 => {
                    self.old_left -= 1;
                    return Line::Removed(&line[1..]);
                }
                Some(b'+') if self.new_left > 0 => {
                    self.new_left -= 1;
                    return Line::Added(&line[1..]);
                }
                // An empty line is a blank one under `diff.suppressBlankEmpty`.
                Some(b' ') | None if self.old_left > 0 && self.new_left > 0 => {
                    self.old_left -= 1;
                    self.new_left -= 1;
                    return Line::Context;
                }
                // `\ No newline at end of file`: no line of either side.
                Some(b'\\') => return Line::Other(line),
                _ => *self = Reader::default(),
            }
        }
        match Hunk::parse(line) {
            Some(hunk) => {
                self.old_left = hunk.old_len;
                self.new_left = hunk.new_len;
                Line::Hunk(hunk)
            }
            None => Line::Other(line),
        }
    }
}

/// For the tests of what reads diffs: a diff with lines that look like headers, and a
/// repository that makes it.
#[cfg(test)]
pub(crate) mod scratch {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// `git diff -U0 HEAD~ HEAD` of a [`Repo`].
    pub(crate) const DIFF: &str = "diff --git a/a.py b/a.py
--- a/a.py
+++ b/a.py
@@ -2 +2 @@ x1 = 1
--- old dash
+++ new plus
@@ -8 +8,2 @@ x7 = 7
-x8 = 8
+# note
+x8 = 80
diff --git a/b.py b/b.py
--- a/b.py
+++ b/b.py
@@ -2 +2 @@ k = 1
-m = 2
+m = 3
";

    /// Two commits in a directory of its own, removed when dropped: the second turns a line
    /// that begins `-- ` into one that begins `++ `, and changes a later line and a second file.
    pub(crate) struct Repo(PathBuf);

    impl Repo {
        /// A repository with no commit yet.
        pub(crate) fn empty(name: &str) -> Repo {
            let dir = std::env::temp_dir().join(format!("fp-diff-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let repo = Repo(dir);
            repo.git(&["init", "-q"]);
            repo
        }

        pub(crate) fn new(name: &str) -> Repo {
            let repo = Repo::empty(name);
            let write = |name: &str, text: &str| std::fs::write(repo.0.join(name), text).unwrap();
            let a = "x1 = 1\n-- old dash\nx3 = 3\nx4 = 4\nx5 = 5\nx6 = 6\nx7 = 7\nx8 = 8\nx9 = 9\n";
            write("a.py", a);
            write("b.py", "k = 1\nm = 2\n");
            repo.git(&["add", "."]);
            repo.git(&["commit", "-q", "-m", "one"]);
            let a = a.replace("-- old dash", "++ new plus");
            write("a.py", &a.replace("x8 = 8\n", "# note\nx8 = 80\n"));
            write("b.py", "k = 1\nm = 3\n");
            repo.git(&["commit", "-q", "-a", "-m", "two"]);
            repo
        }

        pub(crate) fn path(&self) -> &Path {
            &self.0
        }

        pub(crate) fn git(&self, args: &[&str]) -> String {
            let out = Command::new("git")
                .arg("-C")
                .arg(&self.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        }

        /// Give the repository every setting that changes the text `git diff` prints.
        pub(crate) fn unusual_settings(&self) {
            for (name, value) in [
                ("color.ui", "always"),
                ("color.diff", "always"),
                ("diff.context", "9"),
                ("diff.external", "true"),
                ("diff.interHunkContext", "20"),
                ("diff.mnemonicPrefix", "true"),
                ("diff.noprefix", "true"),
                ("diff.renames", "false"),
                ("diff.submodule", "log"),
                ("diff.suppressBlankEmpty", "true"),
            ] {
                self.git(&["config", name, value]);
            }
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(diff: &str) -> Vec<Line<'_>> {
        let mut reader = Reader::default();
        diff.lines().map(|l| reader.read(l)).collect()
    }

    fn hunk(old_start: usize, old_len: usize, new_start: usize, new_len: usize) -> Line<'static> {
        Line::Hunk(Hunk {
            old_start,
            old_len,
            new_start,
            new_len,
        })
    }

    #[test]
    fn the_scratch_repository_makes_the_scratch_diff() {
        let repo = scratch::Repo::new("own");
        repo.unusual_settings();
        let text = git_diff(repo.path(), &["-U0", "HEAD~", "HEAD"]).unwrap();
        let without_index: String = text
            .lines()
            .filter(|l| !l.starts_with("index "))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_eq!(without_index, scratch::DIFF);
    }

    #[test]
    fn git_diff_takes_no_options_from_the_environment_and_no_optional_locks() {
        let cmd = diff_command(Path::new("."));
        let env: Vec<_> = cmd.get_envs().collect();
        let var = std::ffi::OsStr::new;
        assert!(env.contains(&(var("GIT_DIFF_OPTS"), None)));
        assert!(env.contains(&(var("GIT_OPTIONAL_LOCKS"), Some(var("0")))));
    }

    #[test]
    fn a_hunk_holds_the_lines_its_header_counts() {
        use Line::{Added, Context, Other, Removed};
        let diff = "--- a/x\n+++ b/x\n@@ -2,3 +2,3 @@ fn a\n--- gone\n+++ new\n\n\\ No newline at end of file\n z\n--- a/y\n+++ b/y\n@@ -1 +0,0 @@\n-b\n";
        assert_eq!(
            read(diff),
            [
                Other("--- a/x"),
                Other("+++ b/x"),
                hunk(2, 3, 2, 3),
                Removed("-- gone"),
                Added("++ new"),
                Context,
                Other("\\ No newline at end of file"),
                Context,
                Other("--- a/y"),
                Other("+++ b/y"),
                hunk(1, 1, 0, 0),
                Removed("b"),
            ]
        );
    }

    #[test]
    fn a_cut_hunk_ends_where_its_content_does() {
        use Line::{Added, Other};
        let diff = "@@ -1,9 +1,9 @@\n+a\ndiff --git a/y b/y\n--- a/y\n@@ -0,0 +1 @@\n+b\n+c\n";
        assert_eq!(
            read(diff),
            [
                hunk(1, 9, 1, 9),
                Added("a"),
                Other("diff --git a/y b/y"),
                Other("--- a/y"),
                hunk(0, 0, 1, 1),
                Added("b"),
                Other("+c"),
            ]
        );
    }
}
