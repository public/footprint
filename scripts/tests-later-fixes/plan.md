# Preregistered test-change and later-fix comparison

Use the published `github-outcomes` 2026-12-19 calibration dumps and git
histories of Beads, Filmcraft, PhotoCraft and Prefect, selected before inspecting
these dumps for this comparison. These are the public histories underlying the
dumps, read as git data; do not execute repository code. Match by the full
commit id and its first parent. Input rows use only Boolean, observed
`fixed_later`, not `fixed_ever`: immature outcomes are missing, not negative.
The pinned manifest and file hashes are checked. If a commit, parent, patch or
needed blob is unavailable, or the patch is binary or cannot be parsed, exclude
the row and count the reason. Never replace missing outcomes or test status
with zero. Report total, outcome-missing, history-missing, mechanical,
no-production-code, unparseable and analyzed counts per repository. First
exclude missing outcomes, then a missing commit, parent or subject, then an
explicitly mechanical subject. For the remaining rows, an unavailable patch or
needed blob is history-missing, a binary or unparseable patch is unparseable,
and a fully parsed patch with no production lines is no-production-code. This
operational ordering was clarified after the run started but before examining
this study's results. The histories and labels are observational, not an
experiment.

Read each first-parent patch, with rename detection off. Exclude commits whose
subject, case-insensitively, starts with `format`, `formatting`, `reformat`,
`lint`, `bump`, `update dependencies`, `update deps`, `update lockfile`,
`regenerate` or `generated`, optionally preceded by a conventional
`chore`/`chore(scope):` prefix. Exclude recognized generated/vendor and
lockfile paths from classification: any path component named `vendor`,
`node_modules`, `dist`, `build`, `target`, `generated` or `__generated__`,
and basenames `Cargo.lock`, `package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`,
`uv.lock` or `poetry.lock`. A commit with no remaining changed production-code
lines is excluded. These conservative mechanical rules cannot
identify every mechanical change; report them as an approximation, not a
complete guarantee. Documentation-only and test-only commits thus leave the
analysis. Count changed production-code lines from additions and deletions,
not all lines in the patch.

A test change is at least one added or removed line in a conventional test
file, or a Rust inline-test region. Test files use fp's default test-path
rules. Code files use fp's supported Python, TypeScript/JavaScript, Go and Rust
extensions; other paths, documentation and config alone do not count as code.
For Rust non-test files, parse both parent and child blobs using fp's
`testcode::inline_tests` syntax-tree regions. Classify removed and added lines
against the old and new trees respectively, including test attributes. A
changed line outside those regions is production; a changed line inside is
test. This deliberately detects inline tests from syntax, not path guesses.
Report Rust parser failures and do not silently treat them as no tests. Tests
in other languages are path-based, so non-Rust inline tests can be missed.

Within each repository, order retained changes by `(production-line count,
commit id)` and assign four rank quartiles `floor(4*rank/n)`. Report, by size
band and repository, fixed/total with and without a detected test change, the
unadjusted rates, and the size-stratified Mantel–Haenszel risk ratio (no-test
rate divided by with-test rate). Use only bands containing both groups for that
ratio and report how many rows and bands contribute; an empty group or zero
denominator is unavailable/infinite, not a zero ratio. Give a stratified
2,000-replicate percentile bootstrap interval, resampling changes within each
band with replacement, seed 20261229, discarding undefined replicates and
reporting their number. If fewer than 95% of replicates are finite, call the
interval unavailable. A repository is informative only with at least 30
changes in each group across contributing bands. The follow-up criterion is a
ratio above 1.0 with lower 95% interval above 1.0 in a strict majority of the
informative repositories, provided at least three repositories are informative.
No tuning, product change or causal claim follows from observing the outcomes.

SZZ can miss and misattribute fixes, tests can change outside conventional paths,
mechanical filters are incomplete, grouping by changed production lines does not
control all differences in change type or risk, and commits from a repository
are not independent. Bootstrap intervals are descriptive and do not capture
all these sources of uncertainty.
