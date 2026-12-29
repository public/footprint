# 33: Small repeated rules (fp-78w.10)

*2026-12-25. Detector 2 of 2 beside the function clones (note 32). Subtree hashing, as Baxter et al.
(ICSM 1998) describe it, because NIL is weak on very short code. Measured only: fp reports counts and
places, and no advice, until a study shows what a repeated rule costs.*

## What it does

`src/repeats` hashes every expression bottom-up in each function (not tests) and reports an
expression found in two or more functions as a **group**. A group that stands only inside one larger
repeated group is not reported as well; one that also occurs elsewhere, or inside two different
larger groups, is kept (it is a rule that the larger ones share).

Normalisation (set on the clean/messy pairs, not on the repositories read below):

- Kept: operators (comparisons and boolean ones too), called names, named constants and class members
  (`CustomerTier.GOLD`), and a public last field (`N.percent_off`).
- Blanked: locals, parameters, literals.
- A path of names is collapsed to its end (`self._cp.percent_off` and `self.percent_off` are the same
  value reached two ways). The setting `field` keeps a public last field, `path` makes the whole path
  one symbol. fp uses `field`; `FP_REPEATS_PATHS=path` switches it for trials.
- A candidate has at least 5 nodes (a name, a literal or an operator 1, a member access or a call 2,
  counted on the tree as written), an operator, and a public field or a named constant. Statements
  are not candidates, which keeps `if not x: raise ValueError(...)` out. `&x`, `x?`, `x.await` and
  `(x)` are part of the expression inside. In TypeScript a path `x?.price` (x, a.b, this) is the same as `x.price` (on a call or index result, `f(x)?.price` is not compared while `f(x).price` is): the
  same rule, allowing for a missing value. Known limit: `x!.price` (a non-null assertion) is not
  an expression fp compares, so a rule written with it is not found.

It is on wherever the clones are, off where they are off (check, couple, plan, review, validate,
reads, context), and a file measured without it is never served to a load that wants it.

Output: each file's `repeats` (rule, function, lines, functions in the group, idiom weight),
`repeated_rules` and `rule_lines` (absent when the detector did not run, 0 when it ran and found
nothing, also when it had no file to look at); `overall.repeat_groups` and `overall.rule_lines`; a line in `fp show`; the columns
`repeated_rules` and `rule_lines` in the mining reports. Function clones stay in their own fields.
Each group lists every place (the reading samples show the first 12), so the change-level bead (fp-78w.11) can read membership.

## The clean/messy pairs

Groups, clean then messy, and the ten (small) and fourteen (large) rules of `docs/degradations.md`,
counted strictly: a group counts for a rule only when its expression is the rule or a part found
in no function outside the rule's places. Whole and part are kept apart.

| | small clean | small messy | large clean | large messy | rules found, small | rules found, large |
|---|---|---|---|---|---|---|
| `field` (used) | 3 | 16 | 81 | 101 | 6 whole + 1 part of 10 | 9 whole + 2 parts of 14 |
| `path` | 7 | 18 | 73 | 89 | 6 of 10 | 5 of 14 |

`path` is not used: it has 7 groups in small clean (the bar is 5), and on large it collapses
`(N - N).days` into one group of 21 functions and `N / N.f` into 31 to 44, so those groups are
not rules. The small clean groups of `field` are `customer.tier if customer else STANDARD`,
`invoice.customer is not None` and `self.percent_off is not None`: real, and trivial.

Missed, and expected to stay missed: payment terms days (S3: an if chain in one place, a dict in
the other; L5 in large), SKU normalisation (S8, L8: `.strip().upper()` has no operator; the
weights are meant to drop it), the tier discount rates in small (S2: its test `tier == GOLD` is
also in the payment terms rule, so it isn't peculiar), and the reminder fee table (L11, no
operator). Part only: the late fee in small (S6: the days late `(day - N).days - 30`; the full
formula differs by `self.total` against a local), and in large the tier rates (L2) and the rate per
tax category (L7), where the group is the category test inside the four long copies, not the rates.
The check script (`scripts/clean-messy/check`) shows messy above clean on both sizes: groups
3 against 16 and 81 against 101, lines 6 against 39 and 210 against 304.

## Reading 50 random groups in three repositories

Seed 20261224 (the samples show the first 12 places of a group: wicket's group 8 has 20), `scripts/repeats/sample`; the verdict on each group is in `docs/research/33-reading/verdicts.txt`. The groups with their code are on the branch `agent/data-fp-78w.10-reading` (never merged); `33-reading/README.md` says how to draw them again (fp at d7c1df2, seed 20261224, footprint e8688f0, microforge 5c3f4962, wicket 78ffef1f). A group is *real* when it
is one rule that should live in one place, *coincidence* when it is a common idiom or the same
shape by chance, *unclear* when I couldn't tell from the code.

| repository (commit) | groups | read | real | unclear | coincidence |
|---|---|---|---|---|---|
| footprint (e8688f0) | 92 | 50 | 20 (40%) | 5 | 25 |
| microforge (5c3f4962) | 169 | 50 | 25 (50%) | 5 | 20 |
| wicket (78ffef1f) | 1371 | 50 | 30 (60%) | 4 | 16 |

A second reader judged 30 of the 150 groups (numbers 3, 8, ..., 48 of each sample) and agreed on 28:
footprint 8 of 10 (they read #18 as coincidence where the verdict is real, and #43 as real where it is
coincidence), microforge 10 of 10, wicket 10 of 10. It was not strictly blind: `verdicts.txt` was in the
diff the second reader had open before it read the samples. No repository has more than 3 of 10
disagreements.

Wicket's share is flattered: many of its groups are the same function copied between the
`experiments/` directories (console frameworks, biscuit variants), which are real copies and
perhaps not code anyone should merge. What the coincidences have in common: `x.kind == y.kind`,
`!v.is_empty()`, `Instant::now() < until`, `Err(e) if e.kind() == NotFound`, `role == Owner`: an
operator and a field with nothing else, because literals are blanked (`"type" == "tool_use"` and
`"role" == "user"` are one pattern). The limits (5 nodes, 2 functions, `field`) stay as they were
set on the pairs; the reading doesn't give a better cut-off by itself, and no limit was tuned to it.

## Step 1 trial: keeping compared string literals (fp-wz3)

Before the change measures of fp-wz3, one trial asked whether the groups would be more often one
rule that should live in one place if a string literal that is compared (`==`, `!=`, `<`, `<=`,
`>`, `>=`, `===`, `!==` or the language's equivalent) kept its text in the pattern, instead of
being blanked. Other literals stayed blanked; names, paths and all else were unchanged. It was run
on the same three checkouts (footprint e8688f0, microforge 5c3f4962, wicket 78ffef1f), drawing 50
groups per repository with the same seed and sample script, and reading the same way as above (one
reader, dev-metrics3).

| repository | groups before | groups after | real of 50 before | real of 50 after | rule lines before | rule lines after |
|---|---|---|---|---|---|---|
| footprint | 92 | 97 | 20 | 25 | 317 | 291 |
| microforge | 169 | 185 | 25 | 26 | 1,268 | 1,252 |
| wicket | 1,371 | 1,437 | 30 | 27 | 5,341 | 5,163 |
| all | 1,632 | 1,719 | 75 (50%) | 78 (52%) | 6,926 | 6,706 |

The share did not rise consistently: one repository rose by 5 groups, one by 1, and the largest
fell by 3; the pooled share moved from 50% to 52%, inside what one reading of 50 groups a
repository leaves unsure and against a fall in every repository's rule lines. On the clean/messy
pairs the groups found were the same (3 and 16 small, 81 and 101 large; the same 6 whole and 1
part of 10 small rules and 9 whole and 2 parts of 14 large ones), with one compared pattern in the
large variants changing from 3 places to 2 and rule lines moving from 210 to 209 and 304 to 303.
Keeping compared literals was therefore not adopted: the pattern stays as it is, and the figures
are recorded here for fp-wz3. A broader trial that kept every string literal gave 97, 183 and 1,396
groups and 291, 615 and 4,979 rule lines; it was not read.

## Idiom weights rank next to nothing

Each group's pattern is looked up in a table of how many of a language's projects have it
(`src/repeats/idioms/<language>.txt`, built by `scripts/repeats/idioms` from the pinned projects of
`scripts/repeats/idiom-sources.json`: six Python projects, seven TypeScript, seven Go and 24 Rust
crates; none of fp's own, nor the clean/messy apps). A language without a table reports "not weighted",
not 0; all four have one.

Groups with a weight above 0: wicket 32 of 1366 (before the last fix; 1371 now), microforge 3 of 169,
footprint 1 of 92, none in the four clean/messy variants. Two reasons. `field` keeps a project's
own field names, so a pattern hardly recurs in another project. And the weight is the one of the
group's own pattern, the largest expression that repeats here: a part of it may be common, and
the group is still not weighted. The table is correct (a test uses `cookie.name == name`, in 5 of
6 Python projects), and it is not tuned to give more. Groups are sorted by weight, so a weighted one
comes last, and that is all it does today. "Close to none in clean" holds for the small app only
(3 groups); large clean has 81.

## Cost

Release builds of main (e8688f0) and this branch, side by side on wicket-n2 (a shared node, so noisy),
user CPU seconds, three runs each, alternating:

| load | main | this branch |
|---|---|---|
| `fp --json --no-history --no-agents` on wicket (1,371 groups) | 20.5, 23.8, 27.4 s; 256 to 274 MB | 23.5, 24.4, 26.9 s; 258 to 266 MB |
| `fp calibrate --window 30 --date-control` on footprint | 65.7, 67.0, 69.7 s; 114 to 120 MB | 59.9, 60.9, 69.0 s; 110 to 121 MB |

The ranges overlap in both rows: with three runs on a noisy node the branch's cost is below what
this can tell apart (the subtrees are hashed in the walk that tokenises each function already).
Wall time on wicket: 4.4 to 5.1 s on main, 4.1 to 4.8 s on the branch.

## Limits and known faults

- TypeScript `x!.price` (non-null assertion) is not compared; a path `x?.price` is the same as `x.price`, but `f(x)?.price` on a call or index result is not compared (`f(x).price` is).

- `local.CONST` keeps the local's name in the hash (`y.PRICE` and `q.PRICE` are two patterns). Not
  changed; it hides some groups.
- A group shows each place's first line; a place can span more.
- The groups of a repository are only as good as the 40 to 60% read as real above; no cost of a repeated
  rule is measured here.

## Reproduce

```sh
scripts/datasets/get clean-vs-messy 2026-12-17 data/clean-vs-messy
python3 -I scripts/clean-messy/check data/clean-vs-messy --fp target/release/fp
python3 -I scripts/repeats/sample --fp target/release/fp --repo DIR --out FILE
python3 -I scripts/repeats/idioms --fp target/release/fp --work DIR   # rebuilds the tables
```
