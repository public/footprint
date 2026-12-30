# Calibrate on your history

Run calibration in the repository whose findings you want to tune. It reads past changes
and later fixes; use a full clone with enough history. The normal command is `fp calibrate`.
It writes `footprint.calibration.json` at the repository root; review and commit that file
so everyone uses the same calibration. It may take minutes on a long history.

For a small, reproducible example, use the disposable Click clone and fixed commit in the
[tutorial](../tutorial/first-review.md), then run:

```sh
fp calibrate --max-changes 40 --window none
```

This deliberately uses a small sample and no time window, not the defaults. The output
below is shortened; `...` marks omitted progress and rows:

```text
...
40 changes measured, 35 used, from 2026-07-02 to 2026-12-26; 3 of them fixed later
fix delays: 214 pairs, median 209.7 days, 75th 900.0, 90th 1478.1
left out: 5 with no code file left to measure (only tests or files fp leaves out, or code moved to one of those)
date held as a control
only 35 changes remain after the window: the research weighs more than here
finding                  research           here       combined  decides
complex_function     +0.09 ±0.04    -0.02 ±0.17    +0.08 ±0.04   yes
...
```

Remove `footprint.calibration.json` from the disposable clone when finished; leaving it in place
changes later results there.

For your project, start with the default window: recent changes need time to be fixed.
If too few eligible changes remain, fp reports that and does not write a calibration.
See the [`fp calibrate` reference](../reference/commands.md) for sampling, windows,
output and limits.
