# 32: Clone detection for fp: what the literature says, and a first trial

*Design note, 2026-12-24, for fp's duplication metrics (fp-78w). The literature review was
requested for this study. Its findings reached this note as a summary: **nobody has yet checked the citations or
the figures below marked (review) against the papers**, which could not be reached from where the
note was written. The trial figures are footprint's own.*

**Question.** Which clone detector should fp build, to find code that agents copy and then
adjust, and to notice a change that edits one copy and leaves out the others?

## Summary

- **Main detector: NIL-style.** An n-gram index proposes pairs of functions, and the longest common
  subsequence (LCS) of their tokens confirms them. It finds copies with edits inside them (gapped,
  "Type-3" clones), which methods that need an unbroken shared run mostly miss.
- **One condition, from our trial: don't blank every name.** With all names blanked, short
  functions look alike, and the detector paired 20% of all function pairs in a clean 13,500-line
  app. Keeping called names and fields cut that to 0.6%, with 99 to 100% of injected copies still
  found.
- **Short repeated rules need a second detector**, subtree hashing.
- **A missed copy is a hypothesis, not a known fault.** The studies disagree, and one puts it behind
  only 1.4% of the bug fixes in cloned code (review).

## Clone types

Type-1: the same text. Type-2: the same with other names and literals. Type-3: also with statements
added, removed or changed. Type-4: the same behaviour written differently.

## What the literature says (review)

**Detectors**

- **NIL** (Nakagawa, Higo, Kusumoto, ESEC/FSE 2021; code: github.com/kusumotolab/NIL). Token
  sequences, an inverted index of n-grams for candidates, LCS to verify. Aimed at large-variance
  clones. The authors report 87% precision and 100% recall on those, and shorter running times
  than SourcererCC, CCAligner, LVMapper and NiCad. SourcererCC loses precision when its threshold
  is lowered to catch them. fp would implement the algorithm itself, not copy the code.
- **Winnowing** (Schleimer, Wilkerson, Aiken, SIGMOD 2003, the method of MOSS) finds every shared
  run over a set length, but an edit inside a copy breaks the run.
- **Index-based detection** (Hummel et al., ICSM 2010) updates its index as files change. 73 million
  lines in 36 minutes; the system is distributed, so check on how many machines before comparing.
  Type-1 and Type-2 only: for fp it is a way to keep an index up to date, not a detector.
- **Subtree hashing** (Baxter et al., ICSM 1998) compares syntax trees and works on fragments too
  short for the others.
- **Neural detectors: not now.** A 2026 benchmark (arXiv 2604.13783) found NiCad ahead of deep
  learning detectors used without tuning. Embeddings matter for Type-4 clones, a possible later
  stage.

**Following clones over time.** Clone genealogies link clone groups from version to version: Kim et
al. (ESEC/FSE 2005); gCad, for near-miss clones, Saha, Roy, Schneider (ICSM 2011).

**Do inconsistent changes to clones cause faults?**

| Study | Finding |
|---|---|
| Juergens et al., ICSE 2009 | Inconsistent changes to clones lead to faults |
| Wagner et al., 2016 (arXiv 1611.08005) | Most inconsistent clones simply diverge |
| Barbour et al., JSME | Late propagation, a copy brought into line only later, is the riskiest pattern |
| Mondal, Roy, Schneider, JSS 2018 | Only 1.4% of the bug fixes in clones involve it |

**Evaluation.** BigCloneBench should not be used for a score: 139 of 179 papers misused it, and it
is valid for Type-1 to Type-3 only (arXiv 2505.04311). NIL's authors measured recall by injecting
mutated copies, which can be done on any code.

**Context.** GitClear's 2025 report finds more copied blocks since AI assistants. Its multipliers are
disputed, it covers completion rather than agents, and it is not peer-reviewed. It is no evidence
about agents.

## Trial

Data: the large invoicing app of the `clean-vs-messy` package (2026-12-17), Python, functions with a
body of 50 tokens or more: 316 in the clean variant, 311 in the messy one. The messy variant holds
one rule in four long copies (`_calc_inv`, `_credit_inv`, `Order.totals`, `preview_renewal`), 6
pairs.

Recall: 120 functions of the clean variant were copied and changed, then compared with the original.
*Block*: one foreign block inserted, 30% or 100% of the function's length. *Scattered*: 1 to 6
tokens replaced about every 40 or every 20 tokens. Pairs reported in the original code show the
noise: the clean variant has 49,770 possible pairs, and few of them should be copies.

"Blanked": every identifier becomes one symbol. "Names kept": called names, public fields, classes
and constants stay, everything else is blanked. LCS similarity is the LCS length over the shorter
(`min`) or the longer (`max`) function; candidates share 10% of their 5-grams.

| Detector | Renamed | Block 30% | Block 100% | Scattered /40 | Scattered /20 | Pairs, clean | Pairs, messy | Tax copies (of 6) |
|---|---|---|---|---|---|---|---|---|
| Shared run of 60, blanked | 90% | 53% | 54% | 7% | 0% | 12 | 18 | 6 |
| Shared run of 40, blanked | 100% | 91% | 91% | 10% | 2% | 51 | 53 | 6 |
| Shared run of 30, names kept | 100% | 100% | 100% | 97% | 7% | 70 | 64 | 6 |
| LCS 0.7 `min`, blanked | 100% | 100% | 100% | 100% | 100% | 10,192 | 10,507 | 6 |
| LCS 0.7 `max`, blanked | 100% | 100% | 0% | 100% | 100% | 178 | 161 | 3 |
| LCS 0.7 `min`, names kept | 100% | 100% | 100% | 100% | 100% | 997 | 1,270 | 6 |
| **LCS 0.8 `min`, names kept** | 100% | 100% | 100% | 100% | 99% | 301 | 463 | 6 |
| LCS 0.7 `max`, names kept | 100% | 100% | 0% | 100% | 100% | 68 | 64 | 3 |

- **Unbroken runs fail on edited copies.** Runs of 60 tokens find 7% or none of the copies with
  scattered edits, as the review says.
- **Names kept help the cheap method too.** A shared run of 30 with names kept finds 97% of the copies
  with an edit every 40 tokens, on 70 pairs in clean code, but only 7% at every 20. Runs of 60 miss
  10% of plain renamed copies because those functions are shorter than 60 tokens.
- **Blanked names are unusable with LCS.** At 0.7 over the shorter function, 10,192 pairs, 20% of all
  pairs in clean code. Over the longer one the noise falls, but copies that grew are lost: no copy
  with a 100% block, and 3 of the 6 real pairs.
- **Names kept, 0.8, over the shorter function** is the best start: 99% or more of every kind, all 6
  real pairs, 301 pairs in clean code. Many of those look like functions of the same shape
  rather than copies, such as two report renderers. Nobody has read them systematically.
- **The clean/messy pair can't rank these detectors by itself.** It has one rule in long copies,
  edited lightly.

Limits: one Python app, the coordinator's quick script with Python's own tokeniser, one random
seed. The injected edits never change a called name, which favours the variants that keep names. The
candidate and similarity settings are the trial's, not checked against the paper's.

## What fp should build

1. **Duplicated functions (fp-78w.3):** NIL-style over tree-sitter tokens, names kept, starting at
   0.8 over the shorter function. Set the limits by recall on injected copies, including
   copies whose called names change, and by reading reported pairs in real repositories.
2. **Small repeated rules (fp-78w.10):** subtree hashing, with patterns common to many projects
   ranked down as idioms.
3. **Up-to-date index and clone history (fp-78w.14):** after the detector, for dumps over thousands
   of commits and for following a copy after the change that left it out.
4. **Missed copies (fp-78w.11):** similar pairs don't chain. If A resembles B and B resembles C, A and
   C may share nothing. So a missed copy is counted from the edited function's own pairs, and
   only when the edit falls in the part the two share.
5. **The study (fp-78w.12):** later fixes (`fixed_later`), and late propagation as an outcome of its
   own, because `fixed_later` blames only the lines the change wrote and can't see a fix made in the
   other copy. If the 1.4% holds here, hits will be rare: work out what the data can detect
   before running it.

## Reproduce

```sh
scripts/datasets/get clean-vs-messy 2026-12-17 data/clean-vs-messy
python3 -I scripts/clean-messy/clone-trial data/clean-vs-messy
```

It only reads, needs Python 3 and nothing else, takes under two minutes, and prints the table's rows. The seed is fixed.

## Built (fp-78w.3)

`src/clones` implements the design above: per-function token sequences (called names, fields,
constants and class names kept; locals, parameters and literals blanked), an n-gram inverted
index kept apart from the comparison (`index.rs`), a bit-parallel LCS to confirm (`lcs.rs`,
divided by the shorter function), pairs with their shared token runs, and groups that join
only where each member resembles more than half of the others (`groups.rs`). Functions under
50 tokens, tests and tables (over 80% of data tokens) are left out.

Limits (`Params::default`), chosen on mutation recall and on reading 50 random pairs in each
of three repositories:

| limit | value | why |
| --- | --- | --- |
| LCS / shorter function | 0.93 | at 0.8 a small repo of same-shape validators reported clones |
| shorter / longer tokens | 0.25 | a short function is a subsequence of a long one by chance |
| rare n-gram share | 0.02, or n-gram share 0.9 | rare = in 8 functions or fewer; pasted into many places has none |

Precision on reading (real copy vs. the same shape). The first 50 random pairs per repository
were read before the n-gram share rule (0.9, for code pasted into many places) was added:
footprint 52%, microforge 38% and 48% (two seeds), wicket 60%; real copies held 57%, 36%, 70% of
the shorter functions' tokens in those pairs. The rule adds 22, 15 and 1,198 pairs (footprint,
microforge, wicket: 93, 229 and 2,203 in all, from 71, 214 and 1,005). Read: 20 of the added pairs
in footprint 55% real, all 15 in microforge 0% (list printers and post-and-print wrappers of one
shape), 20 of the 1,198 in wicket 100% (the same console helpers copied across the framework
experiments). Weighted by pair counts that is about 53%, 40% and 82% real over the pairs fp
now reports. The rest is row mappers, accessors and wrappers of one shape. One round on
length-dependent limits and a minimum shared run removed some of it, but cost scatter-20 recall
below 95%, so the limits stay. `duplicated_lines` counts lines that share tokens with a similar
function, not whole functions.

Recall per kind and repository (`scripts/clones/mutation-test --count 100 REPO`; each copy is a
function planted in a new file with one kind of edit, see the script's header: renamed locals
and literals; statements from another function inserted, 30% or 100% of its lines; 1 to 6
tokens replaced about every 40th or 20th token; a third or all of the called names changed.
The kinds with a 95% bar are renamed, block and scattered; `n` is the copies that parse):

| repository | n | exact | renamed | block30 | block100 | scatter40 | scatter20 | called30 | called100 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| footprint | 89 | 100% | 97% | 100% | 100% | 100% | 96% | 97% | 31% |
| microforge | 91 | 100% | 100% | 100% | 100% | 100% | 99% | 96% | 11% |
| wicket | 94 | 100% | 100% | 100% | 100% | 99% | 96% | 94% | 31% |
| invoicing, large clean | 100 | 100% | 100% | 100% | 100% | 99% | 91% | 98% | 56% |
| invoicing, large messy | 100 | 100% | 100% | 100% | 100% | 100% | 93% | 99% | 54% |
| invoicing, small clean | 12 | 100% | 100% | 100% | 100% | 100% | 100% | 92% | 33% |
| invoicing, small messy | 10 | 100% | 100% | 100% | 100% | 100% | 100% | 90% | 40% |

Below 95%: scatter20 on large invoicing (91%, 93%), and called100, where every called name is
changed, so few tokens are left to share: not a copy by this normalisation (called names are
kept), no bar. Scatter20 is the harshest edit (a few tokens changed in every 20, in a 50 to 300
token function); the limits that keep it above 95% on the large app let more of the same-shape
pairs in.

Edited copies in more than 8 places: the rare n-gram rule drops pairs whose n-grams are in
more than 8 functions, unless they share 90% of them, and one changed token breaks up to 5
n-grams, so it depends on the length. Planted copies each with edits of their own at places
that differ per copy (tests/clones.rs, `edited_copies`), entries found of n * (n - 1):

| function | copies | edits each | found | groups |
| --- | --- | --- | --- | --- |
| 130 tokens | 6 and 8 | 3 | all | 1 |
| 130 tokens | 12 | 1 | all | 1 |
| 130 tokens | 20 | 1 | all | 1 |
| 130 tokens | 12 | 2 | 112 of 132 (85%) | 1 |
| 130 tokens | 20 | 2 | 4 of 380 (1%) | 2 |
| 57 tokens | 12 | 1 | 100 of 132 (76%) | 1 |

Raising the 8 to 16 found all the copies in an earlier trial (20 copies, up to 3 edits), and
adds pairs (footprint 93 to 108, microforge 229 to 352, wicket 2,203 to 2,529). I read 20 of the
123 added pairs in microforge (1 real) and 20 of the 326 added in wicket (9 real), 5% and 45%
against 40% and 82% now, so the rows stay at 8. The test pins
the table.

Cost on wicket (7,700 functions; main built the same way, side by side, three runs each; CPU
seconds and peak memory):

| load | main | this branch |
| --- | --- | --- |
| `fp --json --no-history --no-agents` (detection on) | 20.7 to 23.0 s, 204 to 231 MB | 26.1 to 27.3 s, 238 to 268 MB |
| `fp check --max-file-tokens N` (detection off: no tokenising, no comparison) | 22.6 to 23.6 s, 201 to 229 MB | 22.6 to 23.5 s, 209 to 218 MB |

Wall time for the first: 5.0 to 5.7 s before, 5.4 to 6.5 s after. Index and comparison take
0.2 to 0.4 s of the added time; the rest is tokenising every function. The loaders that read
no duplication result (check, couple, plan, review, mine tokens, validate, reads, context)
switch both off (`project::Options::clones`), and the walk cache's scope holds the setting, so
an entry measured without tokens is never served to a load that wants them. `mine join` is the
one per-commit loader with detection on, and costs as the first row per snapshot.
