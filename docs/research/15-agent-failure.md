# 15: What makes agents fail, in two benchmarks

*Research note, 2026-12-10. Command: `fp mine tokens`, with `failed` (a run's `resolved` is
false) beside the cost outcomes (fp-2bz.1). Data: the packages `swe-rebench-trajectories`
2026-12-06 (243 tasks, 27,588 runs, 58 agent configurations) and `swe-bench-verified`
2026-12-10 (500 tasks, 87,441 results of 175 submissions; API calls as turns where published).
fp at main e3f1e72.*

**Question.** Notes 08 and 13 tested fp's metrics against what changes cost agents. Do any
predict whether agents fail?

**Method.** Per task, each outcome is a percentile within each agent configuration, averaged
over the configurations that ran it (so a strong agent's and a weak one's failures count
alike). Each metric is the largest over the code files the reference patch changes (functions:
the functions it touches), held beyond the task's size (patch lines and files), the
repository's size and the changed files' size. About 70 metrics: three or four per outcome
cross noise by chance.

## Results

| Metric (beyond size) | Failed, SWE-bench (n 500, noise 0.09) | Failed, SWE-rebench (243, 0.13) | Turns, SWE-bench | Turns, SWE-rebench |
|---|---|---|---|---|
| Changed files' size (raw, not held) | +0.11 | +0.05 | **+0.34** | **+0.22** |
| Guarded state pairs | **+0.11** | −0.06 | **+0.16** | +0.05 |
| Sequential pairs | +0.08 | +0.02 | +0.12 | +0.03 |
| Mutating methods | +0.06 | +0.04 | +0.12 | +0.00 |
| Imported names per function | +0.05 | **+0.14** | | |
| Rebuild radius | **−0.15** | −0.03 | | |
| Name ambiguity | **−0.13** | −0.04 | | |
| Clock and randomness calls | **−0.12** | −0.01 | **−0.15** | **−0.21** |
| Branches (changed function) | | | −0.09 | +0.17 |

- **Size predicts turns in both** (+0.34, +0.22): longer files, more steps. It predicts failure
  only weakly (+0.11 and +0.05).
- **Nothing predicts failure in both.** Guarded state pairs on SWE-bench (+0.11, with +0.16 on
  turns) and imported names on SWE-rebench (+0.14) each hold in one benchmark only.
- **Clock and randomness calls go with fewer turns in both** (−0.15, −0.21): as in note 13, a
  mark of a kind of code (scientific and numerical libraries here), not a cause.
- **Branches flip**: +0.17 on SWE-rebench's turns, −0.09 on SWE-bench's.

## What it changes

- No finding changes: nothing replicates for failure.
- State metrics get their first independent signal (guarded pairs, sequential pairs and
  mutating methods on SWE-bench's turns), weak and in one benchmark; kept, measured.
- Both benchmarks are mostly one-file Python fixes in a dozen libraries, the least stateful kind
  of change; agent pull requests on real repositories (AIDev, fp-2bz.4) are the next test.
