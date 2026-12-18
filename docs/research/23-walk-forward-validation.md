# 23: Walk-forward validation

*Research note, 2026-12-18 (fp-7ow.10). `fp validate --period week` over eleven projects'
histories, run 2026-12-16 (each project's 1,000 most recent changes on main). Five validated:
wicket, Beads, Filmcraft, Lightcraft and PhotoCraft. Six validated nothing (see Limits).*

**Question.** Does fp's verdict predict what happens to a change, judged only with what was known
before it? Each week's changes are judged by a calibration as of the week's start (no fix later
than that is seen), and then checked against whether a fix later touched their lines (SZZ,
within the calibration's window). Three modes: the research priors alone, the project's own
calibration alone, and the two combined, as fp uses them.

## Results

Changes fixed later, by verdict, with 95% Wilson intervals:

| Project | Weeks | Changes | Research: consider | Research: fine | Ratio | Calibration ratio | Combined ratio |
|---|---|---|---|---|---|---|---|
| wicket | 5 (Nov 16 to Dec 14) | 678 | 97/284, 34% (29–40) | 55/394, 14% (11–18) | 2.4 | 1.8 | 2.4 |
| Beads | 18 (Jul 6 to Nov 2) | 718 | 70/194, 36% (30–43) | 59/524, 11% (9–14) | 3.2 | 3.0 | 3.3 |
| Filmcraft | 8 (Oct 26 to Dec 14) | 382 | 9/108, 8% (4–15) | 4/274, 1.5% (1–4) | 5.7 | 10.7 | 5.3 |
| Lightcraft | 10 (Oct 12 to Dec 14) | 62 | 10/29, 34% (20–53) | 0/33, 0% (0–10) | – | 3.4 | – |
| PhotoCraft | 4 (Nov 23 to Dec 14) | 52 | 13/29, 45% (28–62) | 3/23, 13% (5–32) | 3.4 | 2.3 | 2.6 |

- **The verdict holds in every project that could be checked.** Changes fp would have flagged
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
- **By finding**, flagged against unflagged changes, research mode (AUC: how well the finding
  alone ranks fixed changes above unfixed ones, 0.5 is chance):

| Finding | wicket | Beads | Filmcraft | Lightcraft | PhotoCraft |
|---|---|---|---|---|---|
| complex_function | 35% vs 17%, 0.61 | 41% vs 13%, 0.64 | 9% vs 1%, 0.73 | 38% vs 0%, 0.85 | 41% vs 23%, 0.60 |
| external_io | 30% vs 16%, 0.60 | 40% vs 13%, 0.64 | 10% vs 2%, 0.63 | 45% vs 0%, 0.88 | 67% vs 20%, 0.69 |
| swallowed_errors | 37% vs 17%, 0.61 | 42% vs 14%, 0.61 | 19% vs 2%, 0.66 | 43% vs 2%, 0.83 | 54% vs 23%, 0.64 |
| config_gates | 26% vs 22%, 0.51 | 41% vs 16%, 0.56 | 15% vs 3%, 0.59 | 31% vs 11%, 0.64 | – |
| paired_state | 36% vs 22%, 0.51 (n 11) | 45% vs 18%, 0.51 (n 11) | – | – | – |

  Complex functions, external I/O and swallowed errors hold in all five. Configuration gates and
  paired state are weak or too rare to say.

## Limits

- **Six projects validated nothing**: Prefect, MLflow, Bun, VS Code, VectorCraft and SolidCraft.
  Their 1,000 most recent changes span weeks (VS Code: 3), while the fix window is months (VS Code
  191 days, Prefect 217, Bun 177), so no week had changes old enough to judge. fp-7ow.13 makes
  validate sample changes per week over a long enough span.
- **The size control is lines changed only**, done outside fp (`git show --numstat` per change);
  files touched and change kind are not held. Findings correlate with each other, so the per-
  finding rows are not independent effects.
- **Later fixes are SZZ's**: a fix touching a change's lines within the window. It misses fixes
  elsewhere and counts refactors that touch the lines; notes 05 and 09 measure how much.
- **Short histories**: wicket's five weeks and PhotoCraft's four are few periods; Beads' eighteen
  are the most.

## What it changes

The research priors' verdict predicts later fixes out of sample, and beyond size, on five
projects of different kinds (agent-heavy and not). It stays as fp's deciding signal. The
calibration needs more history before it decides on its own. After fp-7ow.13, rerun the six
busy projects; a second size control (files, kind) goes with it.

Reproduce:

```sh
fp validate --period week --json OUT.json   # in each clone; the text table goes to stdout
```
