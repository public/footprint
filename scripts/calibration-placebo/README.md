# Calibration placebo

The design and stopping criteria were fixed in [plan.md](plan.md). Obtain the
published `github-outcomes` package version `2026-12-19` with
`scripts/datasets/get`, then, from the repository root:

```sh
python3 -I scripts/calibration-placebo/prepare.py DATASET_DIRECTORY |
  cargo run --locked -j2 --example calibration-placebo --quiet > placebo.json
```

The preparation step verifies the pinned manifest and each selected input hash,
excludes in the plan's stated order, and supplies period/size strata. The
research-only Rust example uses fp's actual public partial-correlation,
calibration-only and combined decisions and band-threshold functions. Its
metric mapping and controls mirror `calibrate::metric_of` and must be checked
against that code when fp changes. It prints per-repository progress to stderr
and results (including all exclusion counts and simulation uncertainty) as JSON
on stdout. It does not modify a calibration or a repository.

```sh
python3 -I scripts/calibration-placebo/test_prepare.py
cargo test --locked -j2 --example calibration-placebo
```
