# 31: Which partners does `fp plan` have to name? Those that changed with the file in 70% of its changes

*Research note for fp-ui9, 2026-12-23. Driver: `scripts/partner-backtest/backtest.py`.
Repositories (forge clones at these heads): footprint 79f1332 (230 commits), wicket 6b519197
(2,978), microforge 3a899fd (575), ducat d68194d (325), pen 947eec2 (361), ma 8e001dd (100).*

**Question.** `fp plan` named a file's top three partners (changed with it in at least 4 of its
8 or more changes), whatever their share of its changes. fp-k19.6 (note 30) found telling agents
to run `fp plan` cost +80% tokens, mostly turns, and agents followed low-share partners that the
change didn't need. At what share is a partner more likely than not to be changed with the file?

## Method

Commits oldest first (merges, commits of over 50 files skipped). For each commit C and each code
file F it changed, F's partners are computed **from the commits before C only**, as
`history.rs` does: code files (not tests) changed with F in at least 2 commits, top 5 by count;
`fp plan`'s gate then keeps those with F changed at least 8 times and together at least 4, top 3.
The share is together / F's changes before C. The outcome is whether C also changed the partner.
A case is one (commit, file, partner).

Approximations: renames aren't followed; only files present at HEAD count; bots aren't dropped;
"code" is by extension, "test" by path; a file's changes count its tests' commits, as fp does.
Cases from one commit are not independent (one commit gives a case for each file in it and each
of its partners), and a file's partners repeat over commits: the figures are less certain than
n suggests, and no interval is given.

## Results: precision by share band (today's gate, top 3)

Pooled over the repositories, 12,396 cases:

| share | cases | partner changed in the same commit |
|---|---|---|
| 0-10% | 21 | 0.14 |
| 10-20% | 642 | 0.11 |
| 20-30% | 2,629 | 0.22 |
| 30-40% | 2,548 | 0.26 |
| 40-50% | 2,043 | 0.32 |
| 50-60% | 2,168 | 0.42 |
| 60-70% | 1,176 | 0.47 |
| 70-80% | 560 | 0.55 |
| 80-90% | 349 | 0.65 |
| 90-100% | 260 | 0.82 |
| **all shown today** | 12,396 | **0.34** |
| **share >= 70%** | 1,169 | **0.64** |

The share overstates the hit rate by 10-20 points in every band. The first band above one half is
70-80%.

Per repository, share >= 70% (cases / precision), against all shown today:

| repository | gate cases | precision today | >= 70%: cases | precision | of the touched partners shown before, still shown |
|---|---|---|---|---|---|
| footprint | 970 | 0.40 | 111 | 0.58 | 64 of 390 (16%) |
| wicket | 8,125 | 0.30 | 521 | 0.65 | 339 of 2,443 (14%) |
| microforge | 2,942 | 0.42 | 463 | 0.63 | 290 of 1,239 (23%) |
| ducat | 280 | 0.33 | 67 | 0.78 | 52 of 93 (56%) |
| pen | 79 | 0.18 | 7 | 0.57 | 4 of 14 |
| ma | 0 | | 0 | | |

pen's 7 and ma's none say nothing; the three large repositories agree.

## Chosen out of sample

Cut-off chosen on each repository's older half of commits (3,448 cases), scored on the newer half
(8,948). Older half: 60-70% 0.42 (n=416), 70-80% 0.51 (215), >= 70% 0.61 (459). Newer half:
60-70% 0.50 (760), 70-80% 0.57 (345), >= 70% **0.66 (710)**. So 70% is the first band above one
half on the older half, and holds on the newer. By repository, >= 70% older / newer half:
footprint 0.58 (43) / 0.57 (68); wicket 0.42 (97) / 0.70 (424); microforge 0.65 (283) / 0.59 (180);
ducat 0.94 (33) / 0.62 (34); pen none / 0.57 (7). wicket's older half alone is below one half.

## What it costs (of the partners fp plan named before)

Of the partners a change really touched that today's output named (top 3, within the gate; touched partners outside that are not counted), the cut-off still names **18%**
(749 of 4,179): it drops four in five of the partners that were right, to raise precision from
0.34 to 0.64. The rest stay behind `fp plan --all`.

## What this doesn't say

- That naming a partner helps an agent: only that a named partner is more often than not touched.
  Whether it saves turns is for an A/B (note 30).
- Dependencies, not history: a partner the change must follow because it imports the file shows
  in `fp show`, not here.
- `fp review` (src/review.rs, partners a change left out, share >= 0.5) and `fp couple`'s
  `co_change` signal (src/couple.rs) read `plan::partners_of` and keep today's behaviour. At
  0.5 the data above gives precision 0.49 pooled (0.42 for the 50-60% band): they'd need the same
  cut-off or their own measurement (a separate bead).

## Reproduce

`python3 -I scripts/partner-backtest/backtest.py REPO_GIT_DIR...` (bare clones work).

# Part 2 (fp-kz3): is a partner a change leaves out changed soon after?

*2026-12-23. Driver: `scripts/partner-backtest/review_backtest.py`, run on the clones of
footprint (main at 341247e), wicket, microforge, ducat, pen and ma; ma has no case.*

`fp review` named partners a change left out at a share of 0.5 or more. Part 1 asked `fp plan`'s
question (one file, before the change). Review's is: of the files a change has, was a partner
missing that belonged in it? A case is a partner of a changed code file (changed with it in at
least 4 of its at least 8 earlier changes, from the history before the commit, as `fp plan`'s
gate) that the commit did not change, at its highest share over the changed files that have it as a
partner. Cases from one commit are not independent: intervals below resample whole commits (1,000
times); nothing else is adjusted.

## First run, and why its controls lean

The partner changes in the next 10 commits (W fixed before the run; 3 and 30 as checks). Controls:
the partner changed in the 10 commits before (*before*), and the share of all earlier 10-commit
windows with a change of it (*rate*). Pooled, about 9,600 cases, W=10 (soon after / before / rate): 30-40%
.41/.46/.37; 40-50% .42/.47/.41; 50-60% .52/.58/.48; 60-70% .58/.64/.54; 70-80% .60/.69/.59; 80-90%
.65/.73/.62; 90-100% .68/.64/.57. Both controls lean: *before* is high because a high-share partner
was picked for having changed with the file, often lately; *rate* averages all history, so it lags when
a file heats up or cools down (older half 0.05 to 0.16 below it, newer half 0.09 to 0.19 above). Not
used for the decision.

## Second run: local control and the same issue

Rule, fixed before the results: keep the finding only from the lowest share at which the excess over
its control is at least +0.10 with its 95% interval above zero, pooled and in wicket and microforge,
on outcome 1 or outcome 2 (outcome 1 where outcome 2 has under 100 left-out partners at 50% or
more); otherwise it goes behind `--all`.

1. **Local.** The partner changes in the next 10 commits, against the same after commits within 100
   either side that touch neither the file nor the partner, whose windows don't overlap: file and
   period held fixed.
2. **Same issue.** A later commit carrying an issue id the commit carries (fp-, wk-, mf-, ma-: found
   in at least a quarter of a repository's commits; ducat and pen have none) changes the partner.
   Control: a code file that isn't in the commit, isn't a partner (two together) of its files and
   wasn't changed by an earlier commit of the issue, nearest the partner in how often it changed.
   A partner already changed by an earlier commit of the issue is a false alarm and is left out
   (6% of left-out partners at 50% or more in footprint, 8% wicket, 16% microforge).

Excess = hit minus control, share cumulative (n; excess [95% interval]):

| share | outcome 1, pooled | outcome 1, wicket | outcome 1, microforge | outcome 2, pooled | outcome 2, wicket | outcome 2, microforge |
|---|---|---|---|---|---|---|
| >= 50% | 1,996; +0.04 [+0.02, +0.06] | 1,061; +0.05 [+0.02, +0.08] | 604; +0.02 [-0.02, +0.06] | 1,150; +0.04 [+0.02, +0.06] | 424; +0.03 [0.00, +0.05] | 485; +0.07 [+0.04, +0.10] |
| >= 70% | 386; +0.03 [-0.02, +0.08] | 172; +0.03 [-0.02, +0.10] | 157; +0.01 [-0.07, +0.08] | 229; +0.05 [+0.02, +0.09] | 72; +0.04 [0.00, +0.10] | 122; +0.07 [+0.02, +0.14] |
| >= 90% | 47; +0.07 [-0.07, +0.22] | 23; +0.09 [-0.14, +0.31] | 19; -0.01 [-0.20, +0.17] | 25; +0.12 [0.00, +0.26] | 11; +0.18 [0.00, +0.45] | 12; +0.08 [0.00, +0.30] |

Footprint at 50% or more: outcome 1 +0.02 [-0.05, +0.09] (261), outcome 2 +0.00 [-0.04, +0.03] (241).
At 50% or more, pooled, the partner changes in a later commit of its issue 5% of the time against
1% for the matched file; in the next 10 commits 56% against 52%. Older / newer half, outcome 1 at
50% or more: +0.03 / +0.04; outcome 2: +0.04 / +0.04. Checks: W=3 +0.02, W=30 +0.02 at 50% or
more (only 90% or more at W=30 reaches +0.11, 45 cases). Of left-out partners at 50% or more, a
later commit of the issue exists for .18 (footprint, which squashes an issue into one commit), .47
(wicket), .49 (microforge).

**Result: no share passes the rule.** At W=10 the excess is small and mostly above zero, but never 0.10
except at 90% or more (25 to 47 cases), where the interval includes zero or reaches it. Partners left out
are therefore named only with `fp review --all` and no longer keep a clean change from reading as
clean (README, "Partners left out"); the 0.5 in `missing_partners` stays as the share those lines
use. What this doesn't say: that a left-out partner never matters (one in twenty is changed in a
later commit of the same issue, five times a matched file), only that no share separates the ones
that do.
