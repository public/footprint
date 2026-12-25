//! Groups of copies for the overview (fp-gnk): the advised pairs (`clones::advice::Advice`),
//! joined where they share a function, ordered by how often their files change. A fact about the
//! code: no outcome measured says a copy costs anything. Never among the findings, so it can't
//! take a place from one that rests on measured strength.

use std::collections::BTreeMap;
use std::path::Path;

use crate::clones::advice::Advice;
use crate::clones::{Clones, FnRef};
use crate::history::FileHistory;
use crate::measure::FileMetrics;

/// Groups named in the overview text.
pub const SHOWN: usize = 3;
/// Places named for one group.
pub const PLACES: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub path: String,
    pub line: usize,
    pub function: String,
}

/// Functions joined by advised pairs, at least two.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyGroup {
    pub places: Vec<Place>,
    pub files: usize,
    /// The sum over the group's distinct files of the commits that changed each (a commit that
    /// changed two of them counts twice).
    pub changes: u64,
}

/// Whether `outer` is larger than `inner` (or the same size and the earlier function).
fn encloses(files: &[FileMetrics], outer: FnRef, inner: FnRef) -> bool {
    let size = |r: FnRef| {
        let g = &files[r.file as usize].functions[r.function as usize];
        (g.end_line - g.start_line, std::cmp::Reverse(r.function))
    };
    size(outer) > size(inner)
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// The groups of advised pairs, most changed first (then more functions, then the first path).
/// A group none of whose files ever changed is left out. `shown` turns a measured path into the
/// one printed.
pub fn groups(
    files: &[FileMetrics],
    clones: &Clones,
    history: &[FileHistory],
    advice: &Advice,
    base: &Path,
    shown: &dyn Fn(&str) -> String,
) -> Vec<CopyGroup> {
    if !advice.is_on() {
        return Vec::new();
    }
    let mut ids: BTreeMap<FnRef, usize> = BTreeMap::new();
    let mut refs: Vec<FnRef> = Vec::new();
    let mut parent: Vec<usize> = Vec::new();
    let mut node = |r: FnRef, parent: &mut Vec<usize>| -> usize {
        *ids.entry(r).or_insert_with(|| {
            refs.push(r);
            parent.push(parent.len());
            parent.len() - 1
        })
    };
    for p in advice.pairs(files, clones, base) {
        let a = node(p.a, &mut parent);
        let b = node(p.b, &mut parent);
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        parent[ra] = rb;
    }
    // A function and the closure inside it are one place: their groups are one, and the
    // outer one is named.
    for i in 0..refs.len() {
        for j in i + 1..refs.len() {
            if crate::clones::advice::nested(files, refs[i], refs[j]) {
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                parent[ri] = rj;
            }
        }
    }
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for n in 0..parent.len() {
        let r = find(&mut parent, n);
        by_root.entry(r).or_default().push(n);
    }
    let mut out = Vec::new();
    for mut members in by_root.into_values() {
        // The outer function stands for the closures inside it.
        let all = members.clone();
        members.retain(|&m| {
            !all.iter().any(|&o| {
                o != m
                    && crate::clones::advice::nested(files, refs[o], refs[m])
                    && encloses(files, refs[o], refs[m])
            })
        });
        let mut distinct: Vec<usize> = members.iter().map(|&n| refs[n].file as usize).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let changes: u64 = distinct
            .iter()
            .map(|&i| history.get(i).map_or(0, |h| u64::from(h.changes)))
            .sum();
        if changes == 0 {
            continue;
        }
        let mut places: Vec<Place> = members
            .iter()
            .map(|&n| {
                let f = &files[refs[n].file as usize];
                let g = &f.functions[refs[n].function as usize];
                Place {
                    path: shown(&f.path),
                    line: g.start_line,
                    function: g.name.clone(),
                }
            })
            .collect();
        places.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
        out.push(CopyGroup {
            places,
            files: distinct.len(),
            changes,
        });
    }
    out.sort_by(|a, b| {
        b.changes
            .cmp(&a.changes)
            .then(b.places.len().cmp(&a.places.len()))
            .then_with(|| a.places[0].path.cmp(&b.places[0].path))
            .then(a.places[0].line.cmp(&b.places[0].line))
    });
    out
}

/// The section for the overview text: empty when there is no group.
pub fn text(groups: &[CopyGroup]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if groups.is_empty() {
        return out;
    }
    let _ = writeln!(out, "\nCopies  [fact: what a copy costs isn't measured]");
    for g in groups.iter().take(SHOWN) {
        let n = g.places.len();
        let cut = PLACES.min(n);
        let mut listed: Vec<String> = g.places[..cut]
            .iter()
            .map(|p| format!("{}:{} {}", p.path, p.line, p.function))
            .collect();
        if n > cut {
            let last = listed.pop().unwrap_or_default();
            listed.push(format!("{last} and {} more", n - cut));
        }
        let (like, other) = if n >= 3 {
            (" (each of at least one other)", "the others")
        } else {
            ("", "the other")
        };
        let _ = writeln!(
            out,
            "  {n} functions in {} are near copies{like}; {} to their files: {}; check whether a change to one belongs in {other}",
            if g.files == 1 {
                "1 file".to_owned()
            } else {
                format!("{} files", g.files)
            },
            if g.changes == 1 {
                "1 change".to_owned()
            } else {
                format!("{} changes", g.changes)
            },
            listed.join(", ")
        );
    }
    if groups.len() > SHOWN {
        let more = groups.len() - SHOWN;
        let _ = writeln!(
            out,
            "  … {more} more {} (fp plan FILE names the copies of what you change)",
            if more == 1 { "group" } else { "groups" }
        );
    }
    out
}
