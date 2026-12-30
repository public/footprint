# 45: Test changes and later fixes

In four selected repositories, we compared later-fix rates for production-code
changes with and without a detected test change, within size bands. Only **one
of four** informative repositories met the preregistered criterion: a
size-stratified no-test/with-test risk ratio above 1 with its 95% bootstrap
interval entirely above 1. The strict-majority criterion was **not met**. This
is an observational comparison, not evidence that adding tests would cause a
change in later fixes, and is not a reason to add a product measure here.

## Inputs and exclusions

The [plan](../../scripts/tests-later-fixes/plan.md) fixed repositories, input,
definitions, uncertainty and criterion before examining this comparison. The
exclusion ordering was clarified during the original run, before inspecting
this comparison's outcomes. The input is `github-outcomes` 2026-12-19 (manifest SHA-256
`ba2c4490313880bbc4d925f8237183fe6387a954a5872888bd13418ad3666bfc`),
joined to public Git histories by full commit ID. We use observed Boolean
`fixed_later`, not `fixed_ever`; missing or immature outcomes are not treated
as no fix. The histories read for this run had these HEADs and were not shallow:

| Repository | History HEAD |
|---|---|
| Beads | `0c7c59330f4d47d492923af2575eee1e7051941f` |
| Filmcraft | `df6f86f4bbcee1177942ffbb1f375d3328f4da70` |
| PhotoCraft | `e3a4bb543616db0502c7d27d2476c4e9409cf175` |
| Prefect | `138d001dfb386b5a157c48e4d7e23cefbbf0eb2e` |

The mutually exclusive exclusions use the order in the plan. In the corrected
run, a history exclusion includes a confirmed unavailable commit or parent;
Git command failures abort rather than being counted as missing history, as
explained below. Unparseable includes a binary patch or a Rust syntax-tree error. In a
post-hoc rerun of only those excluded rows, all 18 Filmcraft exclusions were
binary patches; PhotoCraft had 12 binary patches and 17 Rust syntax-tree errors.
Beads and Prefect had none. A binary file anywhere in the patch causes a row
to be excluded, even if that file would otherwise be ignored.

| Repository | Total | Outcome missing | History | Mechanical | No production code | Unparseable | Analyzed |
|---|---:|---:|---:|---:|---:|---:|---:|
| Beads | 1,746 | 26 | 0 | 9 | 0 | 0 | 1,711 |
| Filmcraft | 1,540 | 336 | 0 | 1 | 16 | 18 | 1,169 |
| PhotoCraft | 1,898 | 177 | 0 | 4 | 20 | 29 | 1,668 |
| Prefect | 1,746 | 1,190 | 0 | 6 | 0 | 0 | 550 |

## Results

Bands are within-repository rank quartiles of added plus removed production
lines, ordered from smallest to largest; equal sizes may be split by commit ID.
Each cell gives later-fixed / changes (rate). Every band contained both groups,
so all analyzed rows contributed to each repository's stratified ratio.

| Repository | Band | Without test | With test |
|---|---:|---:|---:|
| Beads | 1 | 30/205 (14.6%) | 20/223 (9.0%) |
| Beads | 2 | 19/106 (17.9%) | 64/322 (19.9%) |
| Beads | 3 | 23/62 (37.1%) | 97/366 (26.5%) |
| Beads | 4 | 20/31 (64.5%) | 199/396 (50.3%) |
| Filmcraft | 1 | 1/51 (2.0%) | 6/242 (2.5%) |
| Filmcraft | 2 | 0/28 (0.0%) | 11/264 (4.2%) |
| Filmcraft | 3 | 3/23 (13.0%) | 21/269 (7.8%) |
| Filmcraft | 4 | 1/15 (6.7%) | 52/277 (18.8%) |
| PhotoCraft | 1 | 1/34 (2.9%) | 18/383 (4.7%) |
| PhotoCraft | 2 | 0/16 (0.0%) | 28/401 (7.0%) |
| PhotoCraft | 3 | 1/9 (11.1%) | 51/408 (12.5%) |
| PhotoCraft | 4 | 1/6 (16.7%) | 92/411 (22.4%) |
| Prefect | 1 | 2/65 (3.1%) | 1/73 (1.4%) |
| Prefect | 2 | 8/41 (19.5%) | 3/96 (3.1%) |
| Prefect | 3 | 1/27 (3.7%) | 32/111 (28.8%) |
| Prefect | 4 | 12/23 (52.2%) | 40/114 (35.1%) |

| Repository | Overall without test | Overall with test | Stratified ratio | 95% bootstrap interval | Finite / draws | Meets criterion |
|---|---:|---:|---:|---:|---:|---|
| Beads | 92/404 (22.8%) | 380/1,307 (29.1%) | 1.264 | 1.025–1.528 | 2,000/2,000 | yes |
| Filmcraft | 5/117 (4.3%) | 90/1,052 (8.6%) | 0.706 | 0.155–1.425 | 2,000/2,000 | no |
| PhotoCraft | 3/65 (4.6%) | 189/1,603 (11.8%) | 0.580 | 0.000–1.336 | 2,000/2,000 | no |
| Prefect | 23/156 (14.7%) | 76/394 (19.3%) | 1.217 | 0.793–1.814 | 2,000/2,000 | no |

The overall rates are unadjusted; the stratified ratio divides no-test by
with-test rates while weighting within bands, so it need not match the ratio of
the overall rates.

The ratios are Mantel–Haenszel risk ratios, not odds ratios. The stratified
percentile bootstrap resamples changes within each band (2,000 draws, seed
20261229); these intervals describe that resampling, not all uncertainty in
history or outcome labels. The [aggregate JSON](45-test-changes-later-fixes.json)
retains group counts, exclusions, finite-draw counts and full precision. All
four repositories had at least 30 changes in each group across contributing
bands, as required to be informative; some individual cells are much smaller.

## Post-outcome corrections

An independent review found that the initial script treated every failed Git
command as a missing-history exclusion, without retaining its error. Of the
48 rows initially excluded for history (9 Beads, 35 Filmcraft, 4 PhotoCraft),
a later check could classify all 48: 47 entered the analysis and one Filmcraft
row had no production lines. The cause of the original Git failures is unknown;
the histories were partial clones and availability can change. The corrected
run above uses the objects then available and stops on Git command failures
instead of silently excluding them. Confirmed absent commits or parents remain
history exclusions; a failed Git operation needed for a blob aborts the run,
rather than treating that error as missing history. This fail-closed change was
made after the initial outcomes were seen.

The reviewer also found that splitting a Git patch on non-LF characters and
failing to reset at a new file section could miscount changed lines. Both were
fixed after outcomes were seen, with a numstat consistency check. The reviewer
found neither trigger in the observed input. An intermediate consistency check
compared Git's default-context counts with zero-context patches, incorrectly
excluding 39 more rows. The check now uses zero-context counts when needed.
The corrected results combine the fail-fast full run with a final-script
reclassification of all 86 rows it called unparseable; all other rows were
retained, and the final script recomputed the aggregate. The reviewer independently
ran the earlier script over all rows: its sorted row-classification digest
(project, commit, status, production-line count and test flag) matched the
corrected rows, and its aggregate matched byte-for-byte. The final script also
corrects the mechanical-prefix and informative-group definitions to match the
plan; the reviewer found neither difference affected these input rows.

The original [aggregate](45-test-changes-later-fixes-original.json) is retained: its stratified ratios and 95% intervals were Beads 1.260
[1.035, 1.520], Filmcraft 0.715 [0.156, 1.423], PhotoCraft 0.594 [0.000,
1.305] and Prefect 1.217 [0.793, 1.814]. One of four met the criterion then,
as in the corrected run. These post-outcome corrections do not turn the
comparison into an independent confirmation.

## Classification, reproduction and limitations

A detected test change means an added or removed line in a default fp test
path, or a Rust inline-test region parsed separately in each old and new blob
with `testcode::inline_tests`. Other languages' inline tests can be missed.
Production-line counts include whitespace and comments, not just statements;
tests changed in unsupported file types can be missed. Generated/vendor paths
and lockfiles are ignored, and mechanical subjects are excluded by the fixed
heuristic in the plan, but neither rule catches every mechanical change.
Renames are treated as deletions and additions. A parsed test-only or docs-only
change has no production lines and is excluded. Different test conventions,
change types, and risk can confound the groups; size stratification does not
control them. SZZ-style later-fix labels can miss or misattribute fixes,
commits are not independent, and missing histories or outcomes need not be
random. Prefect has 68.2% outcome-missing rows; its newest observed row is
2026-01-28, so its analyzed cohort comes from an earlier period. The Beads
association and intervals including 1 for the other three repositories are not
causal estimates or proof that tests do or do not help.

The Rust regions have boundaries inherited from fp: attributes before the first
test marker count as production, `cfg(any(test, ...))` counts as a test region,
and `cfg(all(..., test))` does not. These are limitations of this comparison,
not a comprehensive definition of Rust tests.

To reproduce, unpack the named dataset and obtain the four Git histories as
Git data (do not execute code from them), placing their bare repositories at
`HISTORIES/{beads,filmcraft,photocraft,prefect}.git`. From this repository run:

```sh
cargo build --locked --example testfix-classify
python3 -I scripts/tests-later-fixes/testfix.py DATASET HISTORIES \
  target/debug/examples/testfix-classify NEW_ROWS.jsonl > aggregate.json
python3 -I scripts/tests-later-fixes/diagnose_unparseable.py HISTORIES \
  target/debug/examples/testfix-classify NEW_ROWS.jsonl
```

Use the actual Cargo target directory if it differs from `target`. The script
refuses an existing raw-row file, checks the dataset manifest and project file
hashes, prints progress to stderr and writes the aggregate to stdout. A history
with different available objects can change exclusions even at the same HEAD.
The script does not itself verify the recorded history HEADs; check them separately.
The raw rows contain commit IDs and classifications and are not included in
this aggregate; no repository code is executed by the study.
