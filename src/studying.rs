//! Measures shown while they are still being studied: the level "being studied", and the one
//! table of how often each was right when a reader checked it.
//!
//! Nothing here decides anything: these lines are for reference only, never to act on, never
//! part of a verdict or a failure. A new reading of a measure changes one row of [`READINGS`].

use serde::Serialize;

use crate::lang::Language;

/// The kinds shown at this level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A function that shares most of its code with another.
    NearCopy,
    /// An expression written in two or more functions.
    RepeatedRule,
    /// A definition nothing seems to use.
    Unused,
    /// A new function repeats an older one in a change.
    CopyAdded,
    /// A copy of an edited function was left unchanged.
    CopyLeftOut,
    /// A rule was added by a change.
    RuleAdded,
    /// A rule was edited in one place but not another.
    RuleLeftOut,
    /// A change left a previously reached definition unused.
    Orphaned,
}

/// The name of the level in JSON.
pub const LEVEL: &str = "being_studied";

/// How many lines of this level one answer prints without `--all`.
pub const LINES: usize = 3;

/// One set of answers: how often a reader found the measure right, and where.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Figure {
    pub right: u32,
    pub of: u32,
    /// Where it was checked; empty when the reading does not set it apart.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub on: &'static str,
}

/// One row of the table: what a kind scored, for the languages and confidences read.
#[derive(Debug, Serialize)]
pub struct Reading {
    #[serde(skip)]
    pub kind: Kind,
    /// The languages whose code was among what was read.
    #[serde(skip)]
    pub languages: &'static [Language],
    /// For unused code, the confidences read; empty for the other kinds.
    #[serde(skip)]
    pub confidences: &'static [crate::dead::Confidence],
    pub readings: &'static [Figure],
    /// Where the reading is written down.
    pub note: &'static str,
}

const fn figure(right: u32, of: u32, on: &'static str) -> Figure {
    Figure { right, of, on }
}

/// What has been checked. A kind, language or confidence with no row is "not checked yet":
/// no figure is ever carried over from another.
// Note 37's added-copy draw included edited functions; the narrower new-function line
// has no row. A left-out copy has none either: its reading mostly asked another question.
pub const READINGS: &[Reading] = &[
    Reading {
        kind: Kind::NearCopy,
        languages: &[Language::Python],
        confidences: &[],
        readings: &[
            figure(1, 1, "pairs in the projects the cut was made for"),
            figure(2, 20, "pairs in other projects"),
        ],
        note: "docs/research/37-advice-on-copies.md",
    },
    Reading {
        kind: Kind::NearCopy,
        languages: &[Language::Rust],
        confidences: &[],
        readings: &[
            figure(27, 34, "pairs in the projects the cut was made for"),
            figure(17, 20, "pairs in other projects"),
        ],
        note: "docs/research/37-advice-on-copies.md",
    },
    Reading {
        kind: Kind::NearCopy,
        languages: &[Language::JavaScript],
        confidences: &[],
        readings: &[
            figure(5, 5, "pairs in the projects the cut was made for"),
            figure(
                0,
                2,
                "pairs in an outside project excluded from the counted result",
            ),
        ],
        note: "docs/research/37-advice-on-copies.md",
    },
    Reading {
        kind: Kind::NearCopy,
        languages: &[Language::TypeScript],
        confidences: &[],
        readings: &[figure(
            2,
            2,
            "pairs in an outside project excluded from the counted result",
        )],
        note: "docs/research/37-advice-on-copies.md",
    },
    Reading {
        kind: Kind::Unused,
        languages: &[Language::Python],
        confidences: &[
            crate::dead::Confidence::High,
            crate::dead::Confidence::Medium,
        ],
        readings: &[figure(23, 38, "")],
        note: "docs/research/34-dead-code.md",
    },
    Reading {
        kind: Kind::Unused,
        languages: &[Language::Rust],
        confidences: &[crate::dead::Confidence::High],
        readings: &[figure(3, 3, ""), figure(4, 5, "")],
        note: "docs/research/34-dead-code.md",
    },
];

/// The row for a kind in a language, at a confidence for unused code.
pub fn reading(
    kind: Kind,
    language: Language,
    confidence: Option<crate::dead::Confidence>,
) -> Option<&'static Reading> {
    READINGS.iter().find(|r| {
        r.kind == kind
            && r.languages.contains(&language)
            && confidence.is_none_or(|c| r.confidences.contains(&c))
    })
}

/// The rate as a line ends: "right 1 of 1 times when we checked ...", or "not checked yet".
pub fn rate_text(reading: Option<&Reading>) -> String {
    let Some(reading) = reading else {
        return "not checked yet".to_owned();
    };
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for f in reading.readings {
        let count = format!("{} of {}", f.right, f.of);
        match groups.last_mut() {
            Some((on, counts)) if *on == f.on => counts.push(count),
            _ => groups.push((f.on, vec![count])),
        }
    }
    let mut text = String::from("right ");
    for (i, (on, counts)) in groups.iter().enumerate() {
        if i > 0 {
            text.push_str(", ");
        }
        text.push_str(&counts.join(" and "));
        if i == 0 {
            text.push_str(" times when we checked");
        }
        if !on.is_empty() {
            text.push(' ');
            text.push_str(on);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dead::Confidence;

    #[test]
    fn the_rates_are_the_notes() {
        let said = |k, l, c| rate_text(reading(k, l, c));
        assert_eq!(
            said(Kind::NearCopy, Language::Rust, None),
            "right 27 of 34 times when we checked pairs in the projects the cut was made for, 17 of 20 pairs in other projects"
        );
        assert_eq!(
            said(Kind::NearCopy, Language::Python, None),
            "right 1 of 1 times when we checked pairs in the projects the cut was made for, 2 of 20 pairs in other projects"
        );
        assert_eq!(
            said(Kind::NearCopy, Language::JavaScript, None),
            "right 5 of 5 times when we checked pairs in the projects the cut was made for, 0 of 2 pairs in an outside project excluded from the counted result"
        );
        assert_eq!(
            said(Kind::NearCopy, Language::TypeScript, None),
            "right 2 of 2 times when we checked pairs in an outside project excluded from the counted result"
        );
        assert_eq!(
            said(Kind::Unused, Language::Python, Some(Confidence::Medium)),
            "right 23 of 38 times when we checked"
        );
        assert_eq!(
            said(Kind::Unused, Language::Rust, Some(Confidence::High)),
            "right 3 of 3 and 4 of 5 times when we checked"
        );
    }

    #[test]
    fn nothing_is_borrowed() {
        for (kind, language, confidence) in [
            (Kind::NearCopy, Language::Go, None),
            (Kind::RepeatedRule, Language::Rust, None),
            (Kind::Unused, Language::Rust, Some(Confidence::Medium)),
            (Kind::Unused, Language::Go, Some(Confidence::High)),
            (Kind::Unused, Language::TypeScript, Some(Confidence::High)),
            (Kind::Unused, Language::Python, Some(Confidence::Low)),
        ] {
            assert_eq!(
                rate_text(reading(kind, language, confidence)),
                "not checked yet",
                "{kind:?} {language:?} {confidence:?}"
            );
        }
    }
}
