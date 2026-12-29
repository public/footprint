# Motif study: locked analysis plan

This plan was written before reading outcomes or running discovery on the labelled
sample. The input is `step-labels` 2026-12-23. Its run metadata contains 300 runs,
17 tasks and 52 configurations; these counts were inspected without outcomes.
The sample is small for task-held-out inference. An unestimable test is reported
as such, not treated as a negative finding.

## Split and candidates

- Sort task IDs by SHA-256 of UTF-8 `fp-6v1.9/holdout/` followed by the ID;
  hold out the first `ceil(0.25 * n_tasks)` complete tasks. Do not use their
  outcomes or sequences for discovery. Publish the IDs before reading outcomes.
- Label a step by `(role, target, result)`, with the cached `llm_label` replacing
  `thought` only when present. Per-file chains use exact normalized repository
  paths present in the input, without executing or expanding commands. A step
  mentioning several paths belongs to each of those chains. Ambiguous, absolute,
  parent-traversal and dynamically constructed paths are omitted and counted.
- Mine gapped subsequences of length 2–5 with at most four intervening steps per
  gap, separately for full runs and per-file chains. Presence is counted once
  per task for support. Retain candidates in at least four discovery tasks and
  at least 20% of discovery tasks. Rank by descending task support then stable
  lexical order, and retain at most 64 per family. Add order-free 10-step window
  candidates `>=3 searches and no reads`, `>=2 failed edits`, and `>=2 failed
  checks`; only complete windows count. An edit is `edit` or `write` with
  `not_applied`; a check is `test` or `build` with `failed`. Thresholds and
  labels are fixed here, not selected by outcome.
- Fit a three-state categorical HMM with a fixed seed 619 on discovery sequences;
  state names remain numeric. A binary occupancy candidate is present if a
  state occupies at least half the run; a transition candidate is present if
  the decoded run contains that adjacent transition at least once. Propose all
  three occupancy and nine ordered transition candidates regardless of outcome.
  Unseen labels use one unknown symbol. Report convergence and failures; if
  the fit fails or fails to converge by its tolerance, do not test its states.
  Do not substitute a home-made HMM.
- A gradient-boosted classifier proposes features using candidate presence,
  step-role counts and run length. For each of three task folds and three
  configuration folds assigned by stable hashes, test the intersection of the
  held-out task fold and held-out configuration fold and train only on rows
  outside both folds; omit mixed-side rows. Mine each fold's candidate motifs,
  fit its HMM, and select its role-count vocabulary on its training rows only;
  the final discovery candidates are frozen separately. Use sklearn
  GradientBoostingClassifier with its defaults and seed 619;
  permutation importance uses ten repeats and ROC AUC with seed 619. Report
  fold sizes, unavailable folds, ROC AUC and class prevalence; compute
  permutation attributions on test rows only. This is exploratory, not an
  effect estimate. Candidate tests are not selected by attribution.

## Confirmation

- For each proposed binary motif, use conditional logistic regression of pass
  on motif presence, run length and its square, stratified by task. Standardize
  length within the fitted sample, not globally. Report odds ratio, 95% Wald
  interval, number of estimable task strata, runs and convergence. Because
  statsmodels ConditionalResults omits the optimizer flag, report its warnings
  and require finite estimates and maximum absolute score per fitted run <=
  1e-5 as a convergence proxy. Apply
  Benjamini–Hochberg at 0.05 across all proposed discovery hypotheses; include
  unestimable candidates as p=1, rather than reducing the family after fitting.
- Independently report Mantel–Haenszel odds ratios stratified by task, then by
  task × configuration; use only strata with both motif states and both outcomes.
  Report the count and interval, not a pooled value from empty strata. Also
  report conditional associations within configurations with at least two
  informative task strata; the rest are unestimable.
- A discovery candidate advances only with adjusted p <= 0.05 and at least four
  informative task strata. Test the same locked candidate on held-out tasks,
  with the same model and BH adjustment across advanced candidates. A held-out
  association requires adjusted p <= 0.05, the same effect direction and at
  least two informative task strata. Sparse or singular fits are `unestimable`.
- Among passing runs only, report within-task motif-versus-no-motif differences
  in model-call count (the available turns proxy) and available total tokens,
  including sample sizes and bootstrap
  intervals resampled by task (1,000 bootstrap draws, seed 619), with an equal
  weight per task having passing runs in both groups. These are descriptive,
  not causal.
- Apply the held-out-confirmed locked motifs to SWE-Gym OpenHands using the
  same rule label mapping, then repeat task-stratified confirmation where data
  permit. No new model is called: thought steps without cached labels retain
  `thought`, an explicit cross-harness comparability limitation. Apply BH over
  those tested motifs, including unestimable ones as p=1. A cross-harness claim
  additionally requires same direction, BH-adjusted p <= 0.05, and two
  informative task strata in that harness. Otherwise report the limitation or
  a harness-specific association. No association is described as a cause.

No model is called to label data in this study. Existing cached labels are used;
no agent or model runs are performed. Empty discoveries and `no motif holds`
are complete results.
