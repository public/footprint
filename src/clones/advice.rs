//! Which copies fp advises on: the one place that knows the switch, the cut and the skipped
//! paths. plan, review, the hook and the overview ask `Advice::advised`; none decides itself.
//! Basis: docs/research/37-advice-on-copies.md.

use anyhow::Result;
use ignore::gitignore::Gitignore;

use crate::config::Copies;

/// A pair is advised when the shared run is at least this share (4/5) of the shorter
/// function's tokens (note 37: 33 of 40 right on a fresh draw). Compared in integers.
pub const MIN_SHARE_NUM: u64 = 8;
pub const MIN_SHARE_DEN: u64 = 10;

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
}
