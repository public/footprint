//! A diff's text: how its hunks are read.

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
        pub(crate) fn new(name: &str) -> Repo {
            let dir = std::env::temp_dir().join(format!("fp-diff-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let repo = Repo(dir);
            repo.git(&["init", "-q"]);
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
        let text = repo.git(&["diff", "-U0", "HEAD~", "HEAD"]);
        let without_index: String = text
            .lines()
            .filter(|l| !l.starts_with("index "))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_eq!(without_index, scratch::DIFF);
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
