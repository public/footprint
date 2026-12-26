//! Which changes later needed fixing: SZZ (Śliwerski, Zimmermann and Zeller, 2005) over a
//! repository's history. `fp mine szz`.
//!
//! For each fix (a commit whose conventional type is `fix`, or whose subject says so; see
//! `git::message`), the lines it removed or changed in each code file are blamed at its
//! parent: the commits that last touched those lines are the ones that induced the fix.
//! Blank lines, comment-only lines, whitespace changes (`-w`), test files and files fp
//! doesn't read are left out, and blame follows moved and copied lines (`-M -C`). Lines of a
//! file that a fix deletes aren't blamed: a file may go because its code moved or was replaced.
//! In our three repositories this concerned 1 of 742 fixes (December 2026). Each
//! (fix, file) pair's most recent inducing commit is marked: keeping only those (R-SZZ) is
//! the variant evaluations find most precise (docs/research/05-szz-rework.md). Fixes that
//! only add lines blame nothing.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::git::CommitRecord;
use crate::lang::Language;

/// A commit that induced a fix in one file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inducing {
    pub kind: String,
    pub fix: String,
    pub fix_time: i64,
    /// The file, as the fix's parent has it.
    pub path: String,
    pub inducing: String,
    pub inducing_time: i64,
    /// Lines of the fix that blame it.
    pub lines: usize,
    /// It is the latest of the commits the fix blames in this file.
    pub most_recent: bool,
}

/// What [`mine`] found.
#[derive(Debug, Default)]
pub struct Found {
    pub inducing: Vec<Inducing>,
    /// The files of fix commits git couldn't diff or blame, whose lines therefore blame
    /// nothing, and what it said of the first.
    pub failed: usize,
    pub first_error: String,
}

impl Found {
    fn fail(&mut self, error: anyhow::Error) {
        if self.failed == 0 {
            self.first_error = format!("{error:#}");
        }
        self.failed += 1;
    }

    /// What to tell the user when git failed on some files.
    pub fn warning(&self) -> Option<String> {
        (self.failed > 0).then(|| {
            format!(
                "fp: git failed on {} changed file(s) of fix commits, whose lines blame nothing; \
                 the first: {}",
                self.failed, self.first_error
            )
        })
    }
}

/// Every inducing commit of every fix in `commits` (as `git::mine` gives them). `repo` may be any
/// directory of the repository: history's paths are from its root, so git runs there and its
/// `footprint.toml` is read.
pub fn mine(
    repo: &Path,
    commits: &[CommitRecord],
    mut progress: impl FnMut(usize, usize),
) -> Result<Found> {
    let repo = &crate::history::whole_repo(repo);
    // Test files by the repository's own rules (`[tests]` in its `footprint.toml`).
    let rules = crate::testcode::TestRules::new(&crate::config::Config::load(repo, None)?.tests)?;
    let fixes: Vec<&CommitRecord> = commits
        .iter()
        .filter(|c| c.message.fix.is_some() && c.skipped.is_none() && !c.parent.is_empty())
        .collect();
    let mut found = Found::default();
    for (n, fix) in fixes.iter().enumerate() {
        for file in &fix.files {
            let Some(language) = file.language else {
                continue;
            };
            let old = file.renamed_from.as_deref().unwrap_or(&file.path);
            if rules.is_test_file(language, Path::new(old)) || file.deleted.unwrap_or(0) == 0 {
                continue;
            }
            let blamed = removed_lines(repo, fix, old, &file.path, language).and_then(|lines| {
                if lines.is_empty() {
                    return Ok(BTreeMap::new());
                }
                blame(repo, &fix.parent, old, &lines)
            });
            let blamed = match blamed {
                Ok(blamed) => blamed,
                Err(error) => {
                    // A file the fix deleted has no second side to diff: not a failure.
                    if in_tree(repo, &fix.commit, &file.path)? {
                        found.fail(error);
                    }
                    continue;
                }
            };
            let latest = blamed.values().map(|b| b.1).max().unwrap_or(0);
            for (inducing, (count, time)) in blamed {
                found.inducing.push(Inducing {
                    kind: "inducing".into(),
                    fix: fix.commit.clone(),
                    fix_time: fix.time,
                    path: old.to_owned(),
                    most_recent: time == latest,
                    inducing,
                    inducing_time: time,
                    lines: count,
                });
            }
        }
        progress(n + 1, fixes.len());
    }
    Ok(found)
}

fn in_tree(repo: &Path, commit: &str, path: &str) -> Result<bool> {
    let args = ["--literal-pathspecs", "ls-tree", commit, "--", path];
    // `<mode> <type> <id>\t<path>`: a directory now at the path is not the file.
    Ok(git(repo, &args)?.split_whitespace().nth(1) == Some("blob"))
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        // It overrides `-U0`, and context lines are not counted.
        .env_remove("GIT_DIFF_OPTS")
        .output()
        .context("running git")?;
    if !out.status.success() {
        // The first line: git follows some errors with its whole usage text.
        let stderr = String::from_utf8_lossy(&out.stderr);
        let said = stderr.trim().lines().next().unwrap_or_default();
        anyhow::bail!("git {}: {said}", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The line numbers (at the parent) of the lines `fix` removed or changed in a file, without
/// whitespace-only changes, blank lines and comment-only lines.
fn removed_lines(
    repo: &Path,
    fix: &CommitRecord,
    old: &str,
    new: &str,
    language: Language,
) -> Result<Vec<usize>> {
    let diff = git(
        repo,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-U0",
            // Nor by the user's `diff.interHunkContext`.
            "--inter-hunk-context=0",
            "-w",
            &format!("{}:{old}", fix.parent),
            &format!("{}:{new}", fix.commit),
        ],
    )?;
    Ok(removed_from_diff(&diff, language))
}

/// The parent's line numbers of the `-` lines in a `-U0` diff, cosmetic ones left out. A hunk
/// holds as many as its `@@` line says, right after it: what begins with `-` elsewhere is a
/// file's header, which a removed line `--x` looks the same as.
fn removed_from_diff(diff: &str, language: Language) -> Vec<usize> {
    let mut out = Vec::new();
    // The number of the hunk's next removed line, and how many are still to come.
    let (mut line, mut left) = (0usize, 0usize);
    for l in diff.lines() {
        if let Some(rest) = l.strip_prefix("@@ -") {
            // `@@ -a[,b] +c[,d] @@`
            let range = rest.split_whitespace().next().unwrap_or("");
            let (start, count) = range.split_once(',').unwrap_or((range, "1"));
            line = start.parse().unwrap_or(0);
            left = count.parse().unwrap_or(0);
        } else if left > 0
            && let Some(text) = l.strip_prefix('-')
        {
            if !cosmetic(text, language) {
                out.push(line);
            }
            line += 1;
            left -= 1;
        }
    }
    out
}

/// A blank or comment-only line.
fn cosmetic(text: &str, language: Language) -> bool {
    text.trim().is_empty() || language.comment_only(text)
}

/// The commits `lines` of `path` at `revision` blame, with how many lines each and its time.
fn blame(
    repo: &Path,
    revision: &str,
    path: &str,
    lines: &[usize],
) -> Result<BTreeMap<String, (usize, i64)>> {
    let mut args: Vec<String> = ["blame", "-w", "-M", "-C", "--porcelain"]
        .map(str::to_owned)
        .to_vec();
    for (start, end) in ranges(lines) {
        args.push("-L".into());
        args.push(format!("{start},{end}"));
    }
    args.push(revision.to_owned());
    args.push("--".into());
    args.push(path.to_owned());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    Ok(parse_porcelain(&git(repo, &refs)?))
}

/// Consecutive line numbers as ranges.
fn ranges(lines: &[usize]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &l in lines {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == l => *end = l,
            _ => out.push((l, l)),
        }
    }
    out
}

/// Commits and their line counts and author times from `git blame --porcelain`.
fn parse_porcelain(text: &str) -> BTreeMap<String, (usize, i64)> {
    let mut out: BTreeMap<String, (usize, i64)> = BTreeMap::new();
    let mut current = String::new();
    for l in text.lines() {
        let mut words = l.split_whitespace();
        let first = words.next().unwrap_or("");
        if first.len() == 40 && first.chars().all(|c| c.is_ascii_hexdigit()) && words.count() >= 2 {
            current = first.to_owned();
            out.entry(current.clone()).or_default().0 += 1;
        } else if let Some(t) = l.strip_prefix("author-time ")
            && let Some(e) = out.get_mut(&current)
        {
            e.1 = t.trim().parse().unwrap_or(0);
        }
    }
    out
}

/// Mark each row reworked when a fix within `window` seconds of it blamed its change to its
/// file (only the most recent candidates with `most_recent_only`), unmarked when the change
/// is less than `window` older than the newest commit, which a later fix could still blame.
pub fn attach(
    rows: &mut [super::join::Row],
    inducing: &[Inducing],
    commits: &[CommitRecord],
    window: i64,
    most_recent_only: bool,
) {
    let time: std::collections::HashMap<&str, i64> = commits
        .iter()
        .map(|c| (c.commit.as_str(), c.time))
        .collect();
    let now = commits.iter().map(|c| c.time).max().unwrap_or(0);
    let fixed: std::collections::HashSet<(&str, &str)> = inducing
        .iter()
        .filter(|i| !most_recent_only || i.most_recent)
        .filter(|i| i.fix_time - i.inducing_time <= window)
        .map(|i| (i.inducing.as_str(), i.path.as_str()))
        .collect();
    for row in rows {
        let Some(&t) = time.get(row.commit.as_str()) else {
            continue;
        };
        row.reworked =
            (now - t >= window).then(|| fixed.contains(&(row.commit.as_str(), row.path.as_str())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removed_lines_skip_comments_and_blanks() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,3 +3,1 @@\n-    let a = 1;\n-    // why\n-\n+    let a = 2;\n@@ -10 +8,2 @@\n-    call(a);\n+    call(a, b);\n+    more();\n@@ -20,0 +21 @@\n+    added();\n";
        assert_eq!(removed_from_diff(diff, Language::Rust), [3, 10]);
        assert!(cosmetic("  # note", Language::Python));
        assert!(!cosmetic("  x = 1  # note", Language::Python));
    }

    #[test]
    fn ranges_of_lines() {
        assert_eq!(ranges(&[3, 4, 5, 9, 11, 12]), [(3, 5), (9, 9), (11, 12)]);
    }

    #[test]
    fn porcelain() {
        let sha_a = "a".repeat(40);
        let sha_b = "b".repeat(40);
        let text = format!(
            "{sha_a} 3 3 2\nauthor x\nauthor-time 100\n\tline\n{sha_a} 4 4\n\tline\n{sha_b} 10 10 1\nauthor-time 200\n\tline\n"
        );
        let got = parse_porcelain(&text);
        assert_eq!(got[&sha_a], (2, 100));
        assert_eq!(got[&sha_b], (1, 200));
    }
}
