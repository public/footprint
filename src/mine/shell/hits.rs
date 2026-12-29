//! The files and lines a search's output shows: `path:N:text` match lines and `path-N-text`
//! context lines (grep, rg, git grep), or bare paths with `-l`.
//!
//! Only paths, line numbers and byte counts come out, never the matched text.

use crate::diff_text::{Line, Reader};

/// One file in a search's output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHits {
    /// As the output gives it.
    pub path: String,
    /// The lines shown, match and context, in output order; empty with `-l`.
    pub lines: Vec<usize>,
    /// Bytes of the output's lines about this file, with their line ends.
    pub bytes: u64,
}

/// How many lines of output are read at most.
pub const MAX_LINES: usize = 2_000;

/// The lines a search of one file showed, which carry no path: `N:text` match lines and
/// `N-text` context lines (`grep -n x a.py`, `grep -n -A 5 x a.py`). Other lines (the echoed
/// command, `--` between groups) are skipped; with none numbered, nothing.
pub fn parse_one(output: &str, path: &str) -> Vec<FileHits> {
    let mut hit = FileHits {
        path: path.to_owned(),
        lines: Vec::new(),
        bytes: 0,
    };
    for raw in output.split_inclusive('\n').take(MAX_LINES) {
        let line = raw.trim_end_matches(['\n', '\r']);
        let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0
            && digits < 8
            && matches!(line.as_bytes().get(digits), Some(b':' | b'-'))
            && let Ok(n) = line[..digits].parse::<usize>()
            && n > 0
        {
            hit.lines.push(n);
            hit.bytes += raw.len() as u64;
        }
    }
    if hit.lines.is_empty() {
        Vec::new()
    } else {
        vec![hit]
    }
}

/// The files a unified diff shows and the new-side lines of its hunks (`+++ b/p`, then
/// `@@ -a,b +c,d @@`: lines c to c+d-1). A deleted file shows none.
pub fn parse_diff(output: &str) -> Vec<FileHits> {
    let mut files: Vec<FileHits> = Vec::new();
    let mut current: Option<usize> = None;
    let mut reader = Reader::default();
    for raw in output.split_inclusive('\n').take(MAX_LINES * 5) {
        let read = reader.read(raw.trim_end_matches(['\n', '\r']));
        if let Line::Other(line) = read
            && let Some(p) = line.strip_prefix("+++ ")
        {
            current = None;
            if p.starts_with("/dev/null") {
                continue;
            }
            let p = p.strip_prefix("b/").unwrap_or(p);
            let p = p.split('\t').next().unwrap_or(p).trim();
            files.push(FileHits {
                path: p.to_owned(),
                lines: Vec::new(),
                bytes: 0,
            });
            current = Some(files.len() - 1);
        } else if let Some(i) = current {
            if let Line::Hunk(hunk) = read
                && hunk.new_start > 0
                && hunk.new_len > 0
            {
                files[i].lines.push(hunk.new_start);
                files[i]
                    .lines
                    .push(hunk.new_start.saturating_add(hunk.new_len - 1));
            }
            files[i].bytes += raw.len() as u64;
        }
    }
    files.retain(|f| !f.lines.is_empty());
    files
}

/// The files in `output`, in the order they first appear. With `files_only` (`-l`), each line
/// is a path (none count unless all are); otherwise match lines name files, and a context line
/// counts only when its path is one a match line named (`a-1-b.md` is otherwise ambiguous).
/// Lines that parse as neither are skipped.
pub fn parse(output: &str, files_only: bool) -> Vec<FileHits> {
    let raw: Vec<&str> = output.split_inclusive('\n').take(MAX_LINES).collect();
    let lines: Vec<&str> = raw
        .iter()
        .map(|l| l.trim_end_matches(['\n', '\r']))
        .collect();
    let mut files: Vec<FileHits> = Vec::new();
    let add = |files: &mut Vec<FileHits>, path: &str, n: Option<usize>, len: usize| {
        let i = match files.iter().position(|f| f.path == path) {
            Some(i) => i,
            None => {
                files.push(FileHits {
                    path: path.to_owned(),
                    lines: Vec::new(),
                    bytes: 0,
                });
                files.len() - 1
            }
        };
        files[i].lines.extend(n);
        files[i].bytes += len as u64;
    };
    if files_only {
        // Every line must be a path: anything else means other output is mixed in (a loop
        // over the files printing them), and none of it can be trusted.
        let paths = |l: &&str| plausible_path(l) && !l.contains([':', ' ']);
        if lines.iter().all(paths) {
            for (line, raw) in lines.iter().zip(&raw) {
                add(&mut files, line, None, raw.len());
            }
        }
        return files;
    }
    // Match lines first, so context lines before a file's first match are recognised.
    let matched: Vec<Option<(&str, usize)>> = lines.iter().map(|l| match_line(l)).collect();
    let known: std::collections::HashSet<&str> = matched.iter().flatten().map(|m| m.0).collect();
    for ((line, raw), m) in lines.iter().zip(&raw).zip(&matched) {
        if let Some((path, n)) = m {
            add(&mut files, path, Some(*n), raw.len());
        } else if let Some((path, n)) = context_line(line, &known) {
            add(&mut files, path, Some(n), raw.len());
        }
    }
    files
}

/// `path:N:…`: the path before the first `:`, then digits and `:`.
fn match_line(line: &str) -> Option<(&str, usize)> {
    let (path, rest) = line.split_once(':')?;
    let digits = rest.find(|c: char| !c.is_ascii_digit())?;
    if digits == 0 || !rest[digits..].starts_with(':') || !plausible_path(path) {
        return None;
    }
    Some((path, rest[..digits].parse().ok()?))
}

/// `path-N-…` for a path in `known`.
fn context_line<'a>(
    line: &'a str,
    known: &std::collections::HashSet<&str>,
) -> Option<(&'a str, usize)> {
    for (k, _) in line.match_indices('-') {
        let path = &line[..k];
        if !known.contains(path) {
            continue;
        }
        let rest = &line[k + 1..];
        let Some(digits) = rest.find(|c: char| !c.is_ascii_digit()) else {
            continue;
        };
        if digits > 0 && rest[digits..].starts_with('-') {
            return Some((path, rest[..digits].parse().ok()?));
        }
    }
    None
}

/// Something a search could print as a file name: not empty, no whitespace or quotes (rare in
/// code paths, common in log lines that look like matches), not `<stdin>`, with a letter or
/// digit, not only digits (`12:…` is a line number with `-h`), and not a message.
fn plausible_path(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(char::is_whitespace)
        && !s.contains(['\'', '"', '\0'])
        && !s.bytes().all(|b| b.is_ascii_digit())
        && !s.starts_with('<')
        && s.contains(char::is_alphanumeric)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(path: &str, lines: &[usize], bytes: u64) -> FileHits {
        FileHits {
            path: path.into(),
            lines: lines.to_vec(),
            bytes,
        }
    }

    #[test]
    fn match_and_context_lines() {
        let out = "src/a-1-b.rs-3-ctx\nsrc/a-1-b.rs:4:m\n--\nsrc/c.rs:10:x:12:y\n\
                   README.md-2-z\nBinary file x.bin matches\n12:nope\nsrc/c.rs-11-w\n\
                   thread 'main' panicked at src/x.rs:3:5:\n<stdin>:1:x\n";
        assert_eq!(
            parse(out, false),
            [
                hits("src/a-1-b.rs", &[3, 4], 19 + 17),
                hits("src/c.rs", &[10, 11], 19 + 14)
            ]
        );
    }

    #[test]
    fn files_only() {
        assert_eq!(
            parse("src/a.rs\nsrc/b.rs\n", true),
            [hits("src/a.rs", &[], 9), hits("src/b.rs", &[], 9)]
        );
        assert!(parse("src/a.rs\n[package]\nname = \"x\"\n", true).is_empty());
        // Counts (`-c`) aren't hits.
        assert!(parse("src/a.rs:3\n", false).is_empty());
    }

    #[test]
    fn capped() {
        let out = "a.rs:1:x\n".repeat(MAX_LINES + 10);
        assert_eq!(parse(&out, false)[0].lines.len(), MAX_LINES);
    }

    #[test]
    fn one_file_searches_number_lines_without_a_path() {
        let out = "grep -n -A 1 x a.py\r\n12:def x():\r\n13-    pass\r\n--\r\n40:x = 1\r\n";
        let got = parse_one(out, "a.py");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].lines, [12, 13, 40]);
        assert!(parse_one("no numbers here\n", "a.py").is_empty());
    }

    #[test]
    fn a_hunk_near_the_top_of_the_number_range_does_not_overflow() {
        let big = usize::MAX;
        let diff = format!("--- a/x\n+++ b/x\n@@ -1 +{big},1 @@\n-a\n+b\n");
        let got = parse_diff(&diff);
        assert_eq!(got[0].lines, [big, big]);
    }

    #[test]
    fn an_added_line_that_looks_like_a_header_names_no_file() {
        let got = parse_diff(crate::diff_text::scratch::DIFF);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(
            (got[0].path.as_str(), got[1].path.as_str()),
            ("a.py", "b.py")
        );
        assert_eq!(got[0].lines, [2, 2, 8, 9]);
    }
}
