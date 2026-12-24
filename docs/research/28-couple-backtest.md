# 28: Does `fp couple` rank the branch pairs that interfere? The data a dev box reaches can't say

*Research note for fp-h72.1, 2026-12-21. Driver: `scripts/couple-backtest/backtest.py`. Run with
`fp couple` as merged (b10394d; the first run used 0cf5933, the same code before a rebase) on
footprint's own history, audit snapshot of 2026-12-21 05:44 UTC, up to the merge of
agent/fp-a8u-tsconfig-outdir (783ff01) and later.*

**Question.** `fp couple A B` scores how likely two branches are to interfere from five signals
(shared files, directory tree and tests, co-change, import edges, symbols one removes that the
other uses) and combines them (README, "fp couple"). Do the score and each signal rank the pairs
that interfere above those that don't?

## Summary

- **Not answerable from this data.** The fresh forge audit (GET /api/repos/footprint/audit,
  2026-12-24, 211 merges) holds 10 merge-queue drops (a candidate whose CI failed) and 4
  `main_broken_by`, and no batch records: which branches a queue tried together, and which a
  failed batch was split on. The outcome fp couple is for, a combined build failing when two
  branches that merge alone are tried together, is not in it.
- **What footprint's own history gives instead:** 202 pairs of branches in progress together; for
  142 of them B's real patch applies on A's base. Of those, **141 merge cleanly and 1 conflicts
  textually** (the first run, on the 2026-12-21 audit, scored 122: 121 clean and 1 conflict). One
  positive gives no AUC (the script prints a rank, 0.96 combined, which is one pair's position
  among 141; it is not an estimate and nothing here relies on it). No claim is made about how
  well the score ranks interfering pairs.
- **What the data does support is how often each signal fires** on pairs that merge cleanly
  (below). `tree` fired on every pair before fp-dg2, when in footprint's flat `src/` it carried no
  information; see "After fp-dg2".
- **What would settle it:** mf's queue records of batches with each member branch, the combined
  build's result and the split that found the culprit. A few hundred failed batches would give
  each signal an interval a few points wide.

## Method

Main is linear: each branch was rebased before it merged, so its original base is gone. The
merged heads are in `refs/mf/*` and the audit names each merge's `previous_main`.

**Pairs.** B was in progress when A merged if B's first commit (author date, which a rebase
keeps) is older than A's merge and B merged after A: 182 pairs (A, B) among 153 merged branches.

**Scoring, with nothing from the future.** For each A the project is checked out at the commit
before A merged. `fp couple --queue` scores A against every B at once, with `--base` that
commit; its history signal reads only commits up to it. B is its real patch (its diff from its own
`previous_main` to its merged head), applied to that commit.

**Outcome.** On that commit: `clean` (the patch applies and `git merge-tree` finds no conflict),
`conflict` (it applies and the merge conflicts), or not scored: the patch doesn't apply on A's
base. Those are `needs_a` (it applies on A's head, 19 pairs) and `needs_other` (it applies on
neither: B needs another change merged between the two bases, 41 pairs). They were first used
as positives with B's merged files written over the base; a review found that this puts A's own
lines into B's diff, so shared files, imports and tree fire on them by construction, and that
most of them depend on other merges, not on A. They are dropped from the scoring.

## Results

122 scored pairs: 121 `clean`, 1 `conflict`.

| signal | fired (of 122) | in the 1 conflict |
|---|---|---|
| `tree` | 122 | 0.30 |
| `imports` | 44 | 0.97 |
| `shared_files` | 21 | 0.95 |
| `co_change` | 10 | not fired |
| `symbols` | 4 | 0.70 |

The conflict is agent/fp-ewd.7-per-path-repo × agent/fp-7zs-overview: combined score 1.00.
`shared_files`, `imports` and `symbols` all fired on it, and on 20, 43 and 3 clean pairs.

## After fp-dg2

fp-dg2 makes the tree signal count a shared directory only when it holds at most half of the
project's files, and weights it by the share it doesn't hold. Rerun with a release build
of this change before its rebase onto main (main e641ca8 plus the backtest commits; the rebase
touched nothing in src/couple.rs), the command under Reproduce, on the same audit snapshot and the
same 122 pairs. The script's summary: `scored_pairs` 122, `outcomes` clean 121 / conflict 1,
`not_scored` needs_a 19 / needs_other 41, `fired` shared_files 21, tree 97, co_change 10, imports 44,
symbols 4. `tree` fires on **97 of 122** (it was 122 of 122), 0.17 on the conflict (was 0.30);
the other signals and the conflict's combined score (1.00) are unchanged. Where it still fires
is under subdirectories of `src/` and `tests/` that are small parts of the project. With one
conflict, whether it now ranks better can't be said; only that it no longer fires on every pair.

## After fp-c3n

*2026-12-24. Driver: `scripts/couple-backtest/backtest.py`, now also reporting `co_change` with
share cut-offs at 0.5 and 0.7 and off beside today's behaviour, from the same run and pairs. A
release build of current main (`e4a609d6`), fresh audit fetched 2026-12-24 08:34 UTC, `refs/mf/*`
fetched, command under Reproduce.*

The fresh audit and history score **142 pairs: 141 clean, 1 conflict** (202 concurrent pairs among
210 merged branches; not scored: `needs_a` 19, `needs_other` 41). The conflict is the same one:
agent/fp-ewd.7-per-path-repo × agent/fp-7zs-overview, combined score 1.00. `co_change` fires on
**18 clean pairs and 0 conflicts**; its shares run from 0.31 to 0.78, with **6** at 0.5 or more and
**1** at 0.7 or more.

On the same 142 pairs, deriving share as `strength / 0.8` from the strengths fp reports (no second
fp run; fp itself rounds every strength to two decimals), and combining the reported strengths the
same way for every variant. `conflict_combined` is rounded once as fp prints a score (today it
matches fp's printed score on every pair); `conflict_rank` uses the unrounded combination, because
at fp's two decimals ties at 1.00 are rounding, not ranking:

| `co_change` | fired on clean (of 141) | fired on conflict (of 1) | conflict combined | conflict rank |
|---|---|---|---|---|
| as today (any share) | 18 | 0 | 1.00 | 0.96 |
| share >= 0.5 | 6 | 0 | 1.00 | 0.96 |
| share >= 0.7 | 1 | 0 | 1.00 | 0.96 |
| off | 0 | 0 | 1.00 | 0.96 |

The conflict rank is `conflict_rank` in the script's summary: with one conflict, the AUC-like share
of clean pairs it outranks (pairs scored lower plus half those tied), from 0 to 1. On the
unrounded combination it is the same in every variant: 0.957 (135/141), with 6 clean pairs scoring
above the conflict and none tied. At fp's printed two decimals those clean pairs and the conflict
sit at 1.00: today 10 clean pairs tie it (131 lower, 136/141 = 0.9645), and the variants leave 8
tied (133 lower, 137/141 = 0.9716). That 0.9645 to 0.9716 move is two clean pairs leaving a rounded
1.00 tie after losing a low-share `co_change`: rounding, not better ranking.

**Null.** With one conflict, on which `co_change` does not fire at all, no share cut-off can be
shown to rank interfering pairs better or worse than today: every variant leaves the conflict's
combined score at 1.00 and, on the unrounded combination, its rank is the same (0.957); the
changes at two decimals are ties from rounding. There is no second conflict to order, so the
question stays unanswered.

**Why the signal stays as it is.** A cut-off in `src/couple.rs` would need evidence that it ranks
interfering pairs better; one conflict gives none, and here the cut-off only removes fires on clean
pairs (18 to 6 to 1 to 0) while the conflict's score stays 1.00. Note 31 measured whether a partner
is touched with a change (precision for `fp plan` and `fp review`), not whether two branches
conflict. `co_change` therefore keeps 0.8 × share at any share, and this bead changes no `src/`.

**How much the conflicts would have to grow.** The question needs enough conflicts for a rank over
conflicting pairs to mean something, not one pair's position: tens of conflicts, at least, rather
than one. At today's rate of 1 in 142 scored pairs, 30 conflicts would need about 4,300 scored
pairs, roughly 30 times this history (which has 210 merged branches and 202 concurrent pairs). If
the rate stays this low, the useful data is mf's batch records of failed combined builds (Summary),
not more of footprint's own merges.

## What this says, and what it doesn't

- Every signal that should fire on a textual conflict did, on the one there is. That is a
  consistency check, not evidence of ranking.
- `shared_files` and `imports` fire on 17% and 36% of pairs that merge cleanly; a shared file
  whose lines differ and an import edge that doesn't break are interference only some of the
  time. Whether the fires rank the failing pairs higher can't be said from one failing pair.
- Nothing here measures a failed combined build, the case `symbols` and `imports` are for. The
  clean pairs hold none that is known: each merged in turn on top of the other and passed CI.
- The weights in the README are judged, not fitted, and nothing in fp couple changes with this
  note.
- Before fp-dg2, `tree` fired on all 122 pairs: every pair has files at most 4 directories apart
  in a repository whose source is one directory.

## Reproduce

```sh
git clone https://<forge>/git/footprint.git clone && cd clone
git fetch origin '+refs/mf/*:refs/mf/*'
curl -s https://<forge>/api/repos/footprint/audit > audit.json
cargo build --release
python3 -I scripts/couple-backtest/backtest.py --repo . --fp target/release/fp \
    --audit audit.json --out pairs.json
```

Takes about 10 minutes (one `fp couple --queue` per base commit, 72 of them on 2026-12-24). The
script reads the clone and writes only a temporary bare copy; it prints the summary as JSON
(including `co_change_cutoffs`) and, with `--out`, every pair's score, signals and outcome.
