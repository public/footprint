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
