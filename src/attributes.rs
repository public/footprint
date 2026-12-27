//! What a tree's `.gitattributes` files mark `linguist-vendored` or `linguist-generated`, read as
//! git reads them: every file from the base down to the file's own directory, the deeper file and
//! the later line winning, each attribute on its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::globs::ANY_NAME;

/// The `.gitattributes` files met so far: each is read once.
#[derive(Default)]
pub struct Attributes {
    read: Mutex<HashMap<PathBuf, Vec<Rule>>>,
}

/// A line that says something about either attribute.
struct Rule {
    /// The pattern as written, and compiled.
    line: String,
    pattern: Gitignore,
    vendored: Option<bool>,
    generated: Option<bool>,
}

impl Attributes {
    /// Whether `path`, from `base` with `/` separators, is marked vendored or generated.
    pub fn marks(&self, base: &Path, path: &str) -> bool {
        let (mut vendored, mut generated) = (None, None);
        let mut read = self
            .read
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut end = path.len();
        // From the file's own directory up: the first word on an attribute is the last one.
        loop {
            let slash = path[..end].rfind('/');
            let (dir, under) = slash.map_or(("", path), |i| (&path[..i], &path[i + 1..]));
            let dir = base.join(dir);
            for rule in read
                .entry(dir)
                .or_insert_with_key(|d| rules(d))
                .iter()
                .rev()
            {
                // The file itself only: in git a pattern naming a directory says nothing of
                // what is in it.
                if rule.pattern.matched(under, false).is_ignore() {
                    vendored = vendored.or(rule.vendored);
                    generated = generated.or(rule.generated);
                }
            }
            match slash {
                Some(i) => end = i,
                None => break,
            }
        }
        vendored == Some(true) || generated == Some(true)
    }

    /// Whether every file that could be in the directory `dir`, from `base` with `/`
    /// separators, is marked: a line marks them all, as `dir/**` does, and no line that wins
    /// over it could take the mark off one. For a directory that can't be listed. Where only
    /// lines taken together would mark them all, this says no.
    pub fn marks_all(&self, base: &Path, dir: &str) -> bool {
        self.all_by(base, dir, |rule| rule.vendored)
            || self.all_by(base, dir, |rule| rule.generated)
    }

    /// `marks_all`, for one of the two attributes: `says` is what a line says of it.
    fn all_by(&self, base: &Path, dir: &str, says: fn(&Rule) -> Option<bool>) -> bool {
        let mut read = self
            .read
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // From the directory's own `.gitattributes` up, the line that wins first.
        let mut at = dir;
        loop {
            // The directory as this file's patterns see it.
            let inside = dir[at.len()..].trim_start_matches('/');
            for rule in read
                .entry(base.join(at))
                .or_insert_with_key(|d| rules(d))
                .iter()
                .rev()
            {
                let Some(on) = says(rule) else { continue };
                // Of a file in it and of one further down.
                let file = Path::new(inside).join(ANY_NAME);
                let all = [file.clone(), file.join(ANY_NAME)]
                    .iter()
                    .all(|file| rule.pattern.matched(file, false).is_ignore());
                if all {
                    return on;
                }
                if !on && reaches_into(&rule.line, inside) {
                    return false;
                }
            }
            if at.is_empty() {
                return false;
            }
            at = at.rfind('/').map_or("", |i| &at[..i]);
        }
    }
}

/// Whether the pattern `line` could match a file somewhere in `dir`, both as its
/// `.gitattributes` sees them.
fn reaches_into(line: &str, dir: &str) -> bool {
    // A directory's pattern says nothing of files.
    if line.ends_with('/') {
        return false;
    }
    // Without a `/` it is a file's name, at any depth.
    if !line.contains('/') {
        return true;
    }
    let mut parts = line.trim_start_matches('/').split('/');
    for name in dir.split('/').filter(|name| !name.is_empty()) {
        match parts.next() {
            None => return false,
            Some("**") => return true,
            Some(part) => {
                let mut one = GitignoreBuilder::new(".");
                let matches = one.add_line(None, &format!("/{part}")).is_ok()
                    && one
                        .build()
                        .is_ok_and(|one| one.matched(name, false).is_ignore());
                if !matches {
                    return false;
                }
            }
        }
    }
    parts.next().is_some()
}

/// The rules of `dir`'s `.gitattributes`, in its order.
fn rules(dir: &Path) -> Vec<Rule> {
    let file = dir.join(".gitattributes");
    // Git doesn't follow a link here.
    if !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Vec::new();
    }
    std::fs::read(file)
        .map(|bytes| {
            // Git skips a byte order mark at the start of the file.
            let text = String::from_utf8_lossy(&bytes);
            text.strip_prefix('\u{feff}')
                .unwrap_or(&text)
                .lines()
                .filter_map(rule)
                .collect()
        })
        .unwrap_or_default()
}

fn rule(line: &str) -> Option<Rule> {
    let mut words = line.split_whitespace();
    let pattern = words.next()?;
    // A comment; a negative pattern, which git ignores here; a macro's definition.
    if pattern.starts_with(['#', '!']) || pattern.starts_with("[attr]") {
        return None;
    }
    let (mut vendored, mut generated) = (None, None);
    for word in words {
        // `-name` switches it off and `!name` unsays it: either way it isn't marked. Of the
        // values, linguist takes `true` alone to mean yes.
        let (name, on) = match word.strip_prefix(['-', '!']) {
            Some(name) => (name, false),
            None => word
                .split_once('=')
                .map_or((word, true), |(name, value)| (name, value == "true")),
        };
        match name {
            "linguist-vendored" => vendored = Some(on),
            "linguist-generated" => generated = Some(on),
            _ => {}
        }
    }
    if vendored.is_none() && generated.is_none() {
        return None;
    }
    let mut builder = GitignoreBuilder::new(".");
    builder.add_line(None, pattern).ok()?;
    Some(Rule {
        line: pattern.to_owned(),
        pattern: builder.build().ok()?,
        vendored,
        generated,
    })
}
