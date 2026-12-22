//! Reading file names out of git output, whatever characters they hold.
//!
//! Without `-z`, git C-quotes paths that aren't plain ASCII (and paths holding tabs, quotes and
//! so on), and lists them one per line; a path with a newline can't be read that way at all.
//! Calls that list paths pass `-z` and split on NUL. Calls whose output is a patch pass
//! `-c core.quotePath=false`, and the few names still quoted there are unquoted here.

/// The paths in NUL-terminated output (`git ... -z`).
pub(crate) fn nul_paths(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

/// The same, from text already read as UTF-8.
pub(crate) fn nul_text(text: &str) -> Vec<String> {
    text.split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Decode a C-quoted git path, or an unquoted header path (stopping at the tab git adds after a
/// name with spaces).
pub(crate) fn unquote_path(raw: &str) -> String {
    let raw = raw.strip_suffix('\r').unwrap_or(raw);
    if let Some((path, _)) = quoted_prefix(raw) {
        return path;
    }
    raw.split('\t').next().unwrap_or(raw).to_owned()
}

/// A C escape's byte, if `c` names one.
fn escape(c: u8) -> Option<u8> {
    Some(match c {
        b'a' => 7,
        b'b' => 8,
        b'f' => 12,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'v' => 11,
        b'\\' => b'\\',
        b'"' => b'"',
        _ => return None,
    })
}

/// A C-quoted string starting at the beginning of `s`, decoded, and the byte just past its
/// closing quote.
fn quoted_prefix(s: &str) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'"') {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 1;
    while i < b.len() {
        let c = b[i];
        if c == b'"' {
            return Some((String::from_utf8_lossy(&out).into_owned(), i + 1));
        }
        if c != b'\\' || i + 1 >= b.len() {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        let c = b[i];
        if let Some(e) = escape(c) {
            out.push(e);
            i += 1;
            continue;
        }
        if !(b'0'..=b'7').contains(&c) {
            out.push(c);
            i += 1;
            continue;
        }
        let mut v = u32::from(c - b'0');
        let mut digits = 1;
        i += 1;
        while digits < 3 && i < b.len() && (b'0'..=b'7').contains(&b[i]) {
            v = v * 8 + u32::from(b[i] - b'0');
            digits += 1;
            i += 1;
        }
        out.push(v as u8);
    }
    Some((String::from_utf8_lossy(&out).into_owned(), i))
}

/// The path after a patch header prefix (`--- ` with 'a', `+++ ` with 'b'), or `None` for
/// `/dev/null` or a line without the prefix.
pub(crate) fn header_path(rest: &str, side: char) -> Option<String> {
    let path = unquote_path(rest);
    let path = match side {
        'a' => path.strip_prefix("a/"),
        'b' => path.strip_prefix("b/"),
        _ => None,
    }?;
    (!path.is_empty()).then(|| path.to_owned())
}

/// The new-side path of a `diff --git a/OLD b/NEW` header (the text after `diff --git `).
pub(crate) fn diff_git_path(rest: &str) -> Option<String> {
    if let Some((_, end)) = quoted_prefix(rest) {
        let after = rest[end..].strip_prefix(' ')?;
        let second = if after.starts_with('"') {
            quoted_prefix(after)?.0
        } else {
            after.split('\t').next().unwrap_or(after).to_owned()
        };
        return second
            .strip_prefix("b/")
            .or_else(|| second.strip_prefix("a/"))
            .map(str::to_owned);
    }
    let mut fallback = None;
    if rest.starts_with("a/") {
        for (i, _) in rest.match_indices(" b/") {
            let old = &rest[2..i];
            let new = &rest[i + 3..];
            if old == new {
                return Some(new.to_owned());
            }
            if fallback.is_none() {
                fallback = Some(new.to_owned());
            }
        }
    }
    fallback
}

/// One entry of `git diff --numstat -z` (or `git log -z --numstat`'s entries).
pub(crate) struct Numstat {
    pub added: Option<u64>,
    pub deleted: Option<u64>,
    pub path: String,
}

/// Parse `git diff --numstat -z` output: `added\tdeleted\tpath\0`, or for a rename
/// `added\tdeleted\t\0old\0new\0`.
pub(crate) fn numstat_z(text: &str) -> Vec<Numstat> {
    let mut out = Vec::new();
    let mut tokens = text.split('\0');
    while let Some(raw) = tokens.next() {
        let token = raw.trim_start_matches('\n');
        if token.is_empty() {
            continue;
        }
        let mut parts = token.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let path = if path.is_empty() {
            let _old = tokens.next();
            tokens.next().unwrap_or("").to_owned()
        } else {
            path.to_owned()
        };
        if path.is_empty() {
            continue;
        }
        out.push(Numstat {
            added: added.parse().ok(),
            deleted: deleted.parse().ok(),
            path,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nul_lists_keep_non_ascii_and_spaces() {
        let raw = b"a b.py\0caf\xc3\xa9.py\0";
        assert_eq!(nul_paths(raw), ["a b.py", "caf\u{e9}.py"]);
        assert_eq!(nul_text("a b\0x\0"), ["a b", "x"]);
    }

    #[test]
    fn quoted_paths_decode() {
        assert_eq!(unquote_path("\"caf\\303\\251.py\""), "caf\u{e9}.py");
        assert_eq!(unquote_path("\"tab\\tname\""), "tab\tname");
        assert_eq!(unquote_path("a b.py\t"), "a b.py");
        assert_eq!(
            header_path("\"a/caf\\303\\251.py\"", 'a').as_deref(),
            Some("caf\u{e9}.py")
        );
        assert_eq!(
            header_path("a/with space.py\t", 'a').as_deref(),
            Some("with space.py")
        );
        assert_eq!(header_path("/dev/null", 'b'), None);
        assert_eq!(
            diff_git_path("\"a/caf\\303\\251.py\" \"b/caf\\303\\251.py\"\n").as_deref(),
            Some("caf\u{e9}.py")
        );
        assert_eq!(
            diff_git_path("a/with space.py b/with space.py").as_deref(),
            Some("with space.py")
        );
    }

    #[test]
    fn numstat_reads_renames_and_odd_names() {
        let text = "1\t2\tcaf\u{e9}.py\0 0\t0\t\0old.py\0new.py\0";
        let entries = numstat_z(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "caf\u{e9}.py");
        assert_eq!(entries[0].added, Some(1));
        assert_eq!(entries[1].path, "new.py");
    }
}
