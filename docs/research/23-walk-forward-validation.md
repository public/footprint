# 23: Walk-forward validation

*Research note, 2026-12-18 (fp-7ow.10), corrected 2026-12-22 (fp-erh). `fp validate --period week` over eleven projects'
histories, run 2026-12-16 (each project's 1,000 most recent changes on main). Five validated:
wicket, Beads, Filmcraft, Lightcraft and PhotoCraft. Six validated nothing (see Limits).*

**Correction (fp-erh, from a review of 61be0f8).** The results below are **not out of sample
for four of the five projects**: Filmcraft, Lightcraft and PhotoCraft are three of the five
workspaces of note 19, and Beads is note 20; `priors.toml`'s later-fix priors (and so the
research and combined verdicts) are pooled from those notes, with Bun's (note 21). Only **wicket**
is independent of the later-fix priors (678 of the 1,892 changes, 36%). Even wicket is not
wholly independent: its merged changes (note 10) gave the `complex_function` prior's sent-back
(+0.16, n = 157) and CI-failed (−0.01, n = 157) strengths, which the verdict pools with the
later-fix ones. Two more leaks, both in the run reported here:

- the complexity threshold of "complex function" (top 1% of branches) was taken from the code
  as of the run, 2026-12-16, not from before each week;
- dates were author times, so a fix written before a week's start but merged after it counted
  as known to that week's calibration.

Note 23's eleven are wicket plus ten of the eleven GitHub projects of note 24 (orca is not among
them), so "six validated nothing" below is not note 24's six (which judged later fixes for Prefect
and VectorCraft with longer dumps).

Both are fixed in fp-erh (landing times; the threshold measured from the tree before each
period), and `fp validate --exclude-source "note 19" --exclude-source "note 20"` leaves the
studies a project supplied out of the priors it is judged by. The numbers below were not rerun;
read them as an in-sample result for Beads, Filmcraft, Lightcraft and PhotoCraft, and as
the only out-of-sample one for wicket (ratio 2.4 research, 1.8 calibration alone, 2.4
combined, with the threshold and date leaks above). The rerun, excluding each project's own
priors, is fp-7ow.14's.

**Question.** Does fp's verdict predict what happens to a change, judged only with what was known
before it? Each week's changes are judged by a calibration as of the week's start (no fix later
than that is seen), and then checked against whether a fix later touched their lines (SZZ,
within the calibration's window). Three modes: the research priors alone, the project's own
calibration alone, and the two combined, as fp uses them.

## Results

Changes fixed later, by verdict, with 95% Wilson intervals:

| Project (out of sample?) | Weeks | Changes | Research: consider | Research: fine | Ratio | Calibration ratio | Combined ratio |
|---|---|---|---|---|---|---|---|
| wicket (yes, bar note 10's rework prior) | 5 (Nov 16 to Dec 14) | 678 | 97/284, 34% (29–40) | 55/394, 14% (11–18) | 2.4 | 1.8 | 2.4 |
| Beads (no: note 20) | 18 (Jul 6 to Nov 2) | 718 | 70/194, 36% (30–43) | 59/524, 11% (9–14) | 3.2 | 3.0 | 3.3 |
| Filmcraft (no: note 19) | 8 (Oct 26 to Dec 14) | 382 | 9/108, 8% (4–15) | 4/274, 1.5% (1–4) | 5.7 | 10.7 | 5.3 |
| Lightcraft (no: note 19) | 10 (Oct 12 to Dec 14) | 62 | 10/29, 34% (20–53) | 0/33, 0% (0–10) | – | 3.4 | – |
| PhotoCraft (no: note 19) | 4 (Nov 23 to Dec 14) | 52 | 13/29, 45% (28–62) | 3/23, 13% (5–32) | 3.4 | 2.3 | 2.6 |

- **The verdict holds in every project that could be checked** (in sample, bar wicket). Changes fp would have flagged
  ("consider") were fixed later 2.4 to 5.7 times as often as changes it called fine, and the
  intervals don't overlap except in PhotoCraft's small sample.
- **Size explains part of it, not most.** Flagged changes are bigger, and bigger changes are
  fixed more. Within size quartiles (lines changed) of each project, flagged changes were still
  fixed about twice as often: Mantel-Haenszel risk ratio **1.97** over project × quartile strata.
  Pooled by quartile: 11% vs 3% (smallest), 18% vs 10%, 28% vs 17%, 40% vs 14% (largest).
- **The research priors carry it; the project's own calibration adds little so far.** The
  calibration alone flags few changes (20 on wicket, 88 on Beads) with wide intervals, and the
  combined verdict is the research verdict on wicket, Beads and Lightcraft. Per-project tuning
  needs longer histories than the ones measured here.
- **By finding**, changes with it against changes of the same size quartile in the same project
  without it: how many times as often they were fixed later (Mantel-Haenszel risk ratio; 1.0 is
  no difference; ∞ where no unflagged change was fixed):

| Finding | Pooled (flagged changes) | wicket | Beads | Filmcraft | Lightcraft | PhotoCraft |
|---|---|---|---|---|---|---|
| swallowed_errors | **1.79** (332) | 1.5 | 2.1 | 4.9 | 4.5 | 1.7 |
| complex_function | **1.75** (474) | 1.4 | 2.3 | 4.3 | ∞ | 0.7 |
| external_io | **1.64** (516) | 1.2 | 2.0 | 2.5 | ∞ | 2.3 |
| paired_state | 1.43 (29) | 1.0 | 1.5 | 2.9 | – | 2.2 |
| config_gates | 1.27 (140) | 0.8 | 2.0 | 2.8 | 0.7 | 0.6 |

  Swallowed errors, complex functions and external I/O hold beyond size, in four or five of the
  projects each. Paired state is too rare to say; configuration gates are mixed (strong in Beads
  and Filmcraft, none or reversed elsewhere). The findings come together in the same files, so
  these are not independent effects. External I/O doesn't decide fp's verdicts today (mixed in
  notes 19-21); this is not out-of-sample support: only wicket's column is, and it is the
  weakest (1.2). Weigh it once the busy projects are validated excluding their own priors.

## Limits

- **Samples before the walk's visibility rules do not compare change by change**: older
  `fp validate` and `fp calibrate` runs picked changed files by code language alone, so a commit
  touching only files the walk leaves out (`vendor/`, `[paths] exclude`, `.gitattributes` marks
  or generated headers) could be sampled, and those files could count in its findings. Those
  files and commits are now left out; a rerun can sample fewer changes, so compare how each
  sample was drawn rather than comparing old and new rows one for one.
- **Six projects validated nothing**: Prefect, MLflow, Bun, VS Code, VectorCraft and SolidCraft.
  Their 1,000 most recent changes span weeks (VS Code: 3), while the fix window is months (VS Code
  191 days, Prefect 217, Bun 177), so no week had changes old enough to judge. fp-7ow.13 makes
  validate sample changes per week over a long enough span.
- **The size control is lines changed only**, done outside fp (`git show --numstat` per change,
  quartiles within each project);
  files touched and change kind are not held. Findings correlate with each other, so the per-
  finding rows are not independent effects.
- **Later fixes are SZZ's**: a fix touching a change's lines within the window. It misses fixes
  elsewhere and counts refactors that touch the lines; notes 05 and 09 measure how much.
- **Short histories**: wicket's five weeks and PhotoCraft's four are few periods; Beads' eighteen
  are the most.

## What it changes

What the data support: the verdict predicts later fixes **in sample** on four projects, and
**out of sample on one, wicket** (2.4 times as often, 97/284 against 55/394, with the leaks above
unrepaired). That is one project's five weeks, not five projects of different kinds. It stays as
fp's deciding signal until the rerun with each project's own studies excluded. The
calibration needs more history before it decides on its own. After fp-7ow.13, rerun the six
busy projects; a second size control (files, kind) goes with it.

Reproduce:

```sh
fp validate --period week --json OUT.json   # in each clone; the text table goes to stdout
```
