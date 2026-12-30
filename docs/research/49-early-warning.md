# 49: Early warning from a run's first steps: null result

**The first 10, 20 or 40 steps of a run did not predict its failure better than what
is known when it starts.** The preregistered rule said stop, at all three values of k.
**Recommendation: do not deliver an early warning or a nudge from this.** Nothing
larger was built. 300 runs over 17 tasks are too few to show that no early signal
exists.

## What was done

The plan is [`scripts/early-warning/plan.md`](../../scripts/early-warning/plan.md),
committed before any outcome was read for this question; note 41's published figures
were already known. Before outcomes were read it gained one condition, a Brier gain of
at least 0.01 over the configuration.

The input is `step-labels` 2026-12-23: 300 SWE-rebench runs (two of its 46 parquet
files), 17 tasks, 52 model and harness configurations, 177 runs failed. It is the input
of note 41's corrected package, whose per-run features count whole runs and so cannot
be used at step k; the two agree on every run's outcome and length. No model was called.

At each k only runs longer than k steps count. Each task is left out in turn, and all
fitting uses the other 16. The candidate is an L2 logistic regression on the
configuration and, from steps 1 to k, counts of roles, results, targets, test files and
the cached labels of the agent's thoughts. It is compared with the majority, the
configuration alone, the role counts alone (length up to k is k for every run kept), and
configuration with role counts. `trace`, the steps without the configuration, is shown
but is not part of the rule.

| k | runs | failure share | left out (of them failed) |
|---:|---:|---:|---:|
| 10 | 300 | 0.59 | 0 (0) |
| 20 | 289 | 0.60 | 11 (5) |
| 40 | 243 | 0.64 | 57 (22) |

## Results by k

A warning is useful at precision 0.80 or more, at least 0.10 above the failure share,
with recall 0.20 or more. Each fold's warning threshold is the lowest one reaching
precision 0.80 on its training tasks; where none does, the fold warns about nothing.

| k | model | Brier | log loss | AUC | AUC within task | ECE | P at 0.5 | R at 0.5 | warned | P warned | R warned |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 10 | majority | 0.256 | 0.706 | 0.16 | 0.50 | 0.29 | 0.59 | 1.00 | 0 | – | 0.00 |
| 10 | config | 0.268 | 0.738 | 0.49 | 0.67 | 0.13 | 0.59 | 0.71 | 15 | 0.33 | 0.03 |
| 10 | counts | 0.253 | 0.705 | 0.54 | 0.58 | 0.07 | 0.58 | 0.75 | 9 | 0.56 | 0.03 |
| 10 | config+counts | 0.268 | 0.739 | 0.53 | 0.64 | 0.12 | 0.61 | 0.67 | 5 | 0.60 | 0.02 |
| 10 | trace | 0.275 | 0.765 | 0.50 | 0.54 | 0.13 | 0.58 | 0.72 | 0 | – | 0.00 |
| 10 | candidate | 0.288 | 0.807 | 0.51 | 0.64 | 0.18 | 0.59 | 0.63 | 6 | 0.50 | 0.02 |
| 20 | majority | 0.255 | 0.703 | 0.16 | 0.50 | 0.30 | 0.60 | 1.00 | 0 | – | 0.00 |
| 20 | config | 0.270 | 0.742 | 0.48 | 0.64 | 0.13 | 0.58 | 0.70 | 14 | 0.29 | 0.02 |
| 20 | counts | 0.259 | 0.746 | 0.52 | 0.59 | 0.08 | 0.61 | 0.84 | 0 | – | 0.00 |
| 20 | config+counts | 0.277 | 0.794 | 0.53 | 0.64 | 0.15 | 0.61 | 0.70 | 0 | – | 0.00 |
| 20 | trace | 0.259 | 0.764 | 0.59 | 0.60 | 0.11 | 0.63 | 0.70 | 0 | – | 0.00 |
| 20 | candidate | 0.272 | 0.795 | 0.58 | 0.64 | 0.16 | 0.64 | 0.69 | 7 | 0.43 | 0.02 |
| 40 | majority | 0.241 | 0.677 | 0.18 | 0.50 | 0.07 | 0.64 | 1.00 | 0 | – | 0.00 |
| 40 | config | 0.253 | 0.704 | 0.50 | 0.65 | 0.10 | 0.65 | 0.81 | 5 | 0.20 | 0.01 |
| 40 | counts | 0.245 | 0.746 | 0.48 | 0.54 | 0.07 | 0.66 | 0.92 | 3 | 0.33 | 0.01 |
| 40 | config+counts | 0.260 | 0.787 | 0.54 | 0.66 | 0.14 | 0.64 | 0.77 | 2 | 0.00 | 0.00 |
| 40 | trace | 0.253 | 0.773 | 0.59 | 0.59 | 0.11 | 0.67 | 0.75 | 18 | 0.39 | 0.05 |
| 40 | candidate | 0.259 | 0.804 | 0.59 | 0.63 | 0.12 | 0.69 | 0.77 | 11 | 0.18 | 0.01 |

The candidate's Brier score is worse than the majority's at every k. Its warnings were
right 3 times in 6, 3 in 7 and 2 in 11, with recall under 0.02. At probability 0.5 its
precision is 0.59, 0.64 and 0.69, against failure shares of 0.59, 0.60 and 0.64: at
most 0.05 better than warning about every run.

AUC within task compares a failed and a passed run of the same task. There the
configuration alone reaches 0.67, 0.64 and 0.65 and the candidate 0.64, 0.64 and 0.63.
The pooled AUC is pulled down by leaving a whole task out: leaving out a task that mostly
fails lowers the training failure share for exactly those runs. The majority's 0.16 to
0.18 shows how strong that is.

| k | Brier(config) − Brier(candidate) | 98.3% interval over tasks |
|---:|---:|---:|
| 10 | −0.020 | −0.052 to 0.014 |
| 20 | −0.002 | −0.054 to 0.053 |
| 40 | −0.006 | −0.061 to 0.049 |

## Calibration of the candidate

| k | predicted failure | runs | mean predicted | observed |
|---:|---|---:|---:|---:|
| 10 | 0.0–0.2 | 15 | 0.11 | 0.67 |
| 10 | 0.2–0.4 | 52 | 0.32 | 0.56 |
| 10 | 0.4–0.6 | 94 | 0.50 | 0.60 |
| 10 | 0.6–0.8 | 88 | 0.71 | 0.56 |
| 10 | 0.8–1.0 | 51 | 0.86 | 0.65 |
| 20 | 0.0–0.2 | 29 | 0.12 | 0.55 |
| 20 | 0.2–0.4 | 47 | 0.31 | 0.47 |
| 20 | 0.4–0.6 | 63 | 0.51 | 0.59 |
| 20 | 0.6–0.8 | 78 | 0.69 | 0.62 |
| 20 | 0.8–1.0 | 72 | 0.87 | 0.68 |
| 40 | 0.0–0.2 | 23 | 0.11 | 0.57 |
| 40 | 0.2–0.4 | 29 | 0.31 | 0.48 |
| 40 | 0.4–0.6 | 42 | 0.50 | 0.57 |
| 40 | 0.6–0.8 | 83 | 0.69 | 0.67 |
| 40 | 0.8–1.0 | 66 | 0.88 | 0.73 |

It is badly calibrated at the low end: runs given under a 0.2 chance of failing failed
55% to 67% of the time.

## Limits

- 17 tasks, and about six runs per configuration: neither the configuration's rate nor a
  step pattern is estimated well. The intervals allow gains or losses of about 0.05.
- One simple model and counted features only. The order of steps is not used.
- The thought labels need a model call each, so a delivered version of this candidate
  would cost more than counting.
- Benchmark runs on single issues, not work on a real repository.
- The SWE-rebench trajectories hold 27,348 runs, of which this used 300. Labelling more
  of them by rule alone would take no model and would give a much stronger test. That
  would be a new, separately planned study.

## Reproducing

Unpack `step-labels` 2026-12-23 and install `research-wheels` 20261229 into an isolated
directory, then:

```sh
RESEARCH_WHEELS=SITE python3 -I -B scripts/early-warning/test_early_warning.py
RESEARCH_WHEELS=SITE python3 -I -B scripts/early-warning/early_warning.py STEP_LABELS_DIR NEW.json
```

The tests need the wheels and are not run by CI. The script writes aggregates only. The
data carries its source's terms and no rows are published here.
