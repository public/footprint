//! Which copies fp advises on: the one place that knows the switch, the cut and the skipped
//! paths. plan, review, the hook and the overview ask `Advice::advised`; none decides itself.
//! Basis: docs/research/37-advice-on-copies.md.

use std::path::Path;

use anyhow::Result;
use ignore::gitignore::Gitignore;

use crate::clones::{Clones, FnRef};
use crate::config::Copies;
use crate::measure::FileMetrics;

/// A pair is advised when the shared run is at least this share (4/5) of the shorter
/// function's tokens (note 37: 33 of 40 right on a fresh draw). Compared in integers.
pub const MIN_SHARE_NUM: u64 = 8;
pub const MIN_SHARE_DEN: u64 = 10;

/// An advised pair of functions, with the numbers the advice was judged on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvisedPair {
    pub a: FnRef,
    pub b: FnRef,
    /// The longest run of shared tokens.
    pub run: u32,
    /// Tokens of the shorter function, and of the longer.
    pub tokens: u32,
    pub longer: u32,
}

pub struct Advice {
    on: bool,
    skip: Gitignore,
}

impl Advice {
    pub fn new(cfg: &Copies) -> Result<Advice> {
        Ok(Advice {
            on: cfg.is_on(),
            skip: crate::globs::compile(&cfg.skip, "[copies] skip")?,
        })
    }

    /// The pairs advice would name, whether or not the project asked for advice: for the
    /// lines shown while the measure is being studied. The same cut and skipped paths.
    pub fn studied(cfg: &Copies) -> Result<Advice> {
        Ok(Advice {
            on: true,
            ..Advice::new(cfg)?
        })
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// `run`: shared tokens; `tokens`: tokens of the shorter function; both repository-relative
    /// paths with `/`.
    pub fn advised(&self, run: u64, tokens: u64, path_a: &str, path_b: &str) -> bool {
        self.on
            && run * MIN_SHARE_DEN >= tokens * MIN_SHARE_NUM
            && !crate::globs::matches(&self.skip, path_a)
            && !crate::globs::matches(&self.skip, path_b)
    }
}

impl Advice {
    /// Every advised pair of the project, each finding once.
    ///
    /// Two advised pairs are the same finding when at both ends one function is, or encloses,
    /// the other (a closure and the function around it say the same thing). The pair with the
    /// most tokens in its shorter function is kept, then the one with the smaller functions in
    /// total, then the first by path and line. The pairs come from the detector's full list, not
    /// from each function's capped list of copies.
    pub fn pairs(&self, files: &[FileMetrics], clones: &Clones, base: &Path) -> Vec<AdvisedPair> {
        if !self.on {
            return Vec::new();
        }
        let rel = |f: u32| crate::guidance::relative_path(base, Path::new(&files[f as usize].path));
        let mut all: Vec<AdvisedPair> = clones
            .pairs
            .iter()
            .filter(|p| {
                let run = p.shared.iter().map(|r| u64::from(r.2)).max().unwrap_or(0);
                self.advised(run, u64::from(p.tokens), &rel(p.a.file), &rel(p.b.file))
            })
            .map(|p| AdvisedPair {
                a: p.a,
                b: p.b,
                run: p.shared.iter().map(|r| r.2).max().unwrap_or(0),
                tokens: p.tokens,
                longer: p.longer,
            })
            .collect();
        let at = |r: FnRef| {
            let f = &files[r.file as usize];
            (f.path.as_str(), f.functions[r.function as usize].start_line)
        };
        all.sort_by(|x, y| {
            y.tokens
                .cmp(&x.tokens)
                .then((x.tokens + x.longer).cmp(&(y.tokens + y.longer)))
                .then_with(|| (at(x.a), at(x.b)).cmp(&(at(y.a), at(y.b))))
        });
        let within = |p: FnRef, q: FnRef| nested(files, p, q);
        one_finding_each(all, within)
    }
}

/// Whether one of two functions is, or encloses, the other: the same file, and one's lines lie
/// within the other's.
pub fn nested(files: &[FileMetrics], p: FnRef, q: FnRef) -> bool {
    if p.file != q.file {
        return false;
    }
    let fs = &files[p.file as usize].functions;
    let (g, h) = (&fs[p.function as usize], &fs[q.function as usize]);
    let (gs, ge, hs, he) = (g.start_line, g.end_line, h.start_line, h.end_line);
    (gs <= hs && he <= ge) || (hs <= gs && ge <= he)
}

/// Drops each pair that is the same finding as one kept before it, going through `sorted` in
/// order. The ends of a pair may come in either order: the detector orders them by file and
/// function, but a pair built from a change has the edited function first wherever it stands,
/// so a pair and one of the same finding can meet with their ends crossed.
fn one_finding_each(
    sorted: Vec<AdvisedPair>,
    within: impl Fn(FnRef, FnRef) -> bool,
) -> Vec<AdvisedPair> {
    let mut kept: Vec<AdvisedPair> = Vec::new();
    for p in sorted {
        let same = kept.iter().any(|q| {
            (within(p.a, q.a) && within(p.b, q.b)) || (within(p.a, q.b) && within(p.b, q.a))
        });
        if !same {
            kept.push(p);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> Advice {
        Advice::new(&Copies {
            advice: true,
            ..Copies::default()
        })
        .unwrap()
    }

    #[test]
    fn off_by_default() {
        let a = Advice::new(&Copies::default()).unwrap();
        assert!(!a.is_on());
        assert!(!a.advised(100, 100, "src/a.rs", "src/b.rs"));
    }

    #[test]
    fn cut_is_eighty_percent_of_the_shorter() {
        let a = on();
        assert!(a.advised(80, 100, "src/a.rs", "src/b.rs"));
        assert!(!a.advised(79, 100, "src/a.rs", "src/b.rs"));
        assert!(a.advised(40, 50, "src/a.rs", "src/b.rs"));
        assert!(!a.advised(39, 50, "src/a.rs", "src/b.rs"));
    }

    #[test]
    fn default_skip_names_count_at_any_depth_and_experiments_stay() {
        let a = on();
        for d in [
            "example", "examples", "bench", "benches", "fixture", "fixtures", "testdata",
        ] {
            assert!(
                !a.advised(100, 100, &format!("{d}/x.rs"), "src/b.rs"),
                "{d}"
            );
            assert!(
                !a.advised(100, 100, "src/a.rs", &format!("crates/c/{d}/deep/x.rs")),
                "{d}"
            );
        }
        assert!(a.advised(100, 100, "experiments/x.rs", "src/b.rs"));
        assert!(a.advised(100, 100, "src/a.rs", "src/b.rs"));
    }

    #[test]
    fn one_side_is_enough() {
        let a = on();
        assert!(!a.advised(100, 100, "src/a.rs", "examples/b.rs"));
        assert!(!a.advised(100, 100, "examples/a.rs", "src/b.rs"));
        assert!(!a.advised(100, 100, "examples/a.rs", "benches/b.rs"));
    }

    #[test]
    fn a_given_list_replaces_the_default_and_bang_brings_back() {
        let only = |skip: &[&str]| {
            Advice::new(&Copies {
                advice: true,
                skip: skip.iter().map(|s| s.to_string()).collect(),
            })
            .unwrap()
        };
        let a = only(&["experiments/"]);
        assert!(a.advised(100, 100, "examples/a.rs", "src/b.rs"));
        assert!(!a.advised(100, 100, "experiments/a.rs", "src/b.rs"));
        let none = only(&[]);
        assert!(none.advised(100, 100, "examples/a.rs", "testdata/b.rs"));
        let b = only(&["examples/", "!examples/shared/"]);
        assert!(b.advised(100, 100, "examples/shared/a.rs", "src/b.rs"));
        assert!(!b.advised(100, 100, "examples/other/a.rs", "src/b.rs"));
    }

    #[test]
    fn same_compile_as_guidance_globs() {
        let set = crate::globs::compile(&["src/*.rs"], "t").unwrap();
        assert!(crate::globs::matches(&set, "src/a.rs"));
        assert!(!crate::globs::matches(&set, "src/a/b.rs"));
    }

    fn at(file: u32, function: u32) -> FnRef {
        FnRef { file, function }
    }

    fn pair(a: FnRef, b: FnRef) -> AdvisedPair {
        AdvisedPair {
            a,
            b,
            run: 90,
            tokens: 100,
            longer: 100,
        }
    }

    // Functions 10 and 11 are one place (11 inside 10), 20 and 21 another.
    fn same_place(x: FnRef, y: FnRef) -> bool {
        x.file == y.file && x.function / 10 == y.function / 10
    }

    #[test]
    fn pairs_with_the_ends_in_either_order_are_one_finding() {
        let kept = one_finding_each(
            vec![pair(at(0, 10), at(1, 20)), pair(at(1, 21), at(0, 11))],
            same_place,
        );
        assert_eq!(kept, [pair(at(0, 10), at(1, 20))]);
        // The same way round too.
        let kept = one_finding_each(
            vec![pair(at(0, 10), at(1, 20)), pair(at(0, 11), at(1, 21))],
            same_place,
        );
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn a_pair_that_shares_only_one_end_is_another_finding() {
        let kept = one_finding_each(
            vec![pair(at(0, 10), at(1, 20)), pair(at(0, 11), at(2, 30))],
            same_place,
        );
        assert_eq!(kept.len(), 2);
    }
}
