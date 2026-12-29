# 43: Does adding lift improve named partners?

*Research note, 2026-12-29 (fp-os7h). Research only; no change to fp.*

**Result.** On the newer half of each of three histories, the fixed share-plus-
lift ranking did **not** improve precision by five percentage points at equal
numbers named. It was 1.9 points lower in footprint, 11.5 points lower in
microforge and 16.0 points lower in wicket. This is a negative result for the
specified ranking, not for every possible use of lift. No change to the partner
gate follows from it.

## Question and method

A partner that changes very often may have high co-change share with many
files. Does discounting that background frequency produce better named partners?
The [preregistered plan](../../scripts/partner-lift/plan.md) fixes the three
repository heads, score, split and missing-case treatment before outcome
inspection. It follows [note 31](31-partner-cutoff.md)'s earlier-commits-only
method, candidate gate and >=70% share baseline. For each commit and changed
source file, the alternative names the **same number** as the baseline from the
same eligible top-five historical candidates, ranked by `share * lift`, where
`lift = share / (partner's earlier changes / earlier eligible commits)`. The
alternative may name a candidate with share below 70%; its higher lift must
compete with the share factor. Ties use path order. A hit means the named
partner is changed in that commit. Both methods' counts are equal within each
query, not merely across the pooled data.

The primary set is each repository's newer half of non-merge commits; all
history before each scored commit is available. The snapshots are newer than
note 31's, not independent histories. Intervals resample scored **commits**
2,000 times (seed 20261229); they do not remove dependence across commits or
files. Raw aggregate results, heads and splits are in
[43-partner-lift.json](43-partner-lift.json).

## Primary results

| Repository | Names each | Share hits / precision | Share × lift hits / precision | Difference, percentage points | Paired 95% bootstrap interval, points | Same names |
|---|---:|---:|---:|---:|---:|---:|
| footprint | 105 | 67 / 63.8% | 65 / 61.9% | -1.9 | [-5.8, 1.5] | 97 |
| microforge | 269 | 171 / 63.6% | 140 / 52.0% | -11.5 | [-16.0, -7.0] | 174 |
| wicket | 569 | 407 / 71.5% | 316 / 55.5% | -16.0 | [-19.7, -12.2] | 369 |

None of the three reaches the preregistered +5-point criterion. The footprint
interval includes zero and its two methods mostly name the same partners. The
other two intervals are below zero under this commit bootstrap. Results for the
older halves are respectively +1.4, -5.6 and -14.9 points (74, 306 and 101 names
per method); full-history differences are -0.6, -8.3 and -15.8 points.

## Limits and reproduction

This is one fixed, untuned way to combine share and lift, on three related
software histories; a different score, candidate pool, size gate or validation
period could give another result. The baseline applies a 70% share gate; the
alternative has equal volume but may choose lower-share candidates, so this is
a ranking comparison, not an isolated causal effect of background frequency.
The older-half check was not used to tune the score. Renames aren't followed;
only paths present at the fixed snapshot count; tests are identified by path,
code by extension; bots are retained; merges and commits changing more than 50
files are skipped. A commit can yield several correlated queries. A future
co-change is a proxy for a useful recommendation, not evidence that an agent
benefits from following it.

```sh
python3 -I scripts/partner-lift/test_partner.py
python3 -I scripts/partner-lift/partner.py FOOTPRINT_REPO WICKET_REPO MICROFORGE_REPO
```

Use full, non-shallow clones containing the exact commits listed in the plan;
the script does not reject incomplete history. It reads git history and trees,
not repository code.
