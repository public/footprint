# 09: The reading evidence, re-measured

*Research note, 2026-12-09. Commands: `fp mine reads`, `fp mine context --ranged-only`,
`fp mine loops`, fp at main eab6315.*

**Why.** Since the claims behind fp's reading findings were measured, fp's records changed under
them: the shell classifier reads scripts, copies, patches, diffs and one-file greps (note 06),
two-way pairs no longer include a Rust module and the modules it declares, and the resolvers
were fixed in every language. Did the claims survive?

**Data.**

- SWE-Gym's OpenHands runs (2,251, 11 repositories), re-mined: the same runs, so differences are
  fp's. Reads rose 7% (10,221 to 10,898); edits are the same.
- Claude Code sessions on home1, re-mined from their transcripts into a copy of the database:
  reads 2,035 to 14,624, edits 591 to 3,524, and 1,526 checks recorded for the first time. Some
  transcripts were rewritten since the first mining, so these numbers mix fp's changes with the
  data's.

## Results

**Two-way neighbours are read more than direct dependencies** (`fp mine reads`, the share of
each kind of listed file the task read):

| Repository | Two-way neighbours | Direct dependencies | Ratio |
|---|---|---|---|
| bokeh | 7% of 15 | 1% of 138 | 7 |
| pandas | 4% of 1,537 | 1% of 4,781 | 4 |
| mypy | 9% of 206 | 3% of 1,390 | 3 |
| modin | 5% of 93 | 2% of 403 | 2.5 |
| moto | 7% of 90 | 3% of 1,550 | 2.3 |
| dask | 4% of 704 | 2% of 1,316 | 2 |
| dvc | 6% of 114 | 3% of 810 | 2 |
| pydantic | 10% of 177 | 6% of 539 | 1.7 |
| hydra | 6% of 32 | 5% of 178 | 1.2 |
| conan | 0% of 16 | 5% of 259 | 0 |
| MONAI | 0% of 20 | 2% of 1,329 | 0 |
| **wicket** | **37% of 398** | **10% of 377** | **3.7** |

Higher in 9 of 11 SWE-Gym repositories, typically 2 to 4 times; the two exceptions have 16 and 20
two-way pairs. On wicket, without parent and child modules, 3.7 times. `two_way` keeps moderate
support.

**The reading list holds most of what agents read.** The changed files, their dependencies
within two hops and their direct dependents hold 44–92% of code reads per SWE-Gym repository
(unchanged) and 95% on wicket. Direct dependencies alone hold about half (note 07): `wide_reach`'s
basis now says the reading list, not the dependencies.

**Larger files move reading rather than add it** (beyond the target functions' size: total
lines read / the rest of the file / other files): moto +0.09 / +0.38 / −0.29 (unchanged), dask
+0.02 / +0.41 / −0.23, pydantic +0.17 / +0.36 / −0.14, modin −0.16 / +0.08 / −0.51; MONAI and
pandas near zero throughout. Holds.

**Where reading before the first edit lands** (median share per task): mostly in the rest of the
changed files (moto 57%, bokeh 69%, MONAI 38%), the target functions taking 0–52%; pydantic's goes
to other files (65%). `unfocused_reads` holds.

**Changes spanning modules cost more on wicket** (`fp mine loops`, 94 tasks, noise under 0.21):
turns against modules edited, beyond files and edits, +0.26 (was +0.30); reads after the first
edit +0.22 (was +0.35), at the noise threshold. The turns claim holds; the reading one is weaker.

**Fix loops per file are not evidence yet.** Of 94 wicket tasks, 21 ran checks and 9 went round a
fix loop. Every structural metric now correlates +0.4 to +0.7 with a file's share of looping
tasks, because each of those 9 tasks marks all the files it edited: the files aren't independent.
`large` no longer cites fix loops; its basis is where reading goes and tokens (note 08).

## What it changes

- `two_way`: basis updated to these numbers; moderate.
- `wide_reach`: "dependencies and dependents (fp's reading list)", per repository.
- `large`: the fix-loop claim is dropped.
- `co_change`: hop cost +0.26 turns, +0.22 reading.
