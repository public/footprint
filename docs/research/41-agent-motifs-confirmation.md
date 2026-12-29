# 41: Agent motifs: no candidate confirmed

The preregistered question was whether recurring sequences of labelled agent
steps are associated with task success after controlling for task and run
length, and whether they hold across harnesses. **None of the 143 candidates
advanced from discovery.** No candidate reached the held-out or external
significance tests. This is not proof that no such association exists; the
sample is small and the checks are often sparse. No causal claim follows.

## Data and locked design

`step-labels` 2026-12-23 supplies 300 runs, 33,436 labelled steps, 17 tasks
and 52 configurations. Five whole tasks (98 runs) were held out by the SHA-256
rule in `scripts/motifs/confirmation-plan.md`; discovery used the other 12
(202 runs). The split, thresholds and synthetic known-answer tests were fixed
before outcomes were inspected. Candidate discovery used no outcome: its
result was committed by hash before confirmation (`frozen-candidates-lock.json`).
No new agent or language-model calls were made in this study; previously
cached outcome-blind step labels were reused.

Discovery mined gapped whole-run and exact-path per-file sequences of length
2–5, with at most four intervening steps and support in at least four distinct
discovery tasks and 20% of them. It retained the 64 most task-supported in
each family, breaking support ties lexically, three fixed 10-step order-free
patterns, and 12 binary state or transition patterns from a three-state
categorical HMM: 143 in total. Ties dominated selection: 4,079 whole-run
patterns occurred in all 12 discovery tasks, and all 64 retained whole-run
patterns start with a `check` step. For file patterns, 33 had support in all
12 tasks and the remaining 31 were the lexical first among 71 at support 11.
The null result concerns this selected, strongly tie-dependent set, not all
common run motifs. The HMM
used the pinned external implementation and reached its tolerance in 68
iterations. States have numeric labels, not inferred human meanings. The raw
support-qualified stream and HMM parameters are retained, not just the winners.

Each candidate was tested with conditional logistic regression of pass on
presence, length and squared length, stratified by task. Length was standardized
within the fitted sample. The library's conditional result omits its optimizer
flag, so a finite, small per-run score is a convergence **proxy**, not a
guaranteed convergence flag. Convergence or Hessian warnings make a fit
unestimable; other warnings were not retained, a departure from the plan to
report warnings. We also report Mantel–Haenszel
checks by task and task × configuration, and within-configuration fits where
estimable. Each of the 202 discovery task × configuration cells held only one
run, so no task × configuration stratum was informative and no
within-configuration fit was estimable for any candidate. Unestimable
hypotheses counted as p=1 in Benjamini–Hochberg across all 143. The preregistered gate was q <= 0.05 and at least four informative
task strata. There were 141 fits passing the numerical proxy, two unestimable,
and the smallest adjusted q was **0.684**. Thus zero advanced.

For scale only, the candidate with the smallest *unadjusted* discovery p was
selected after looking at the results: an exact-path read followed by a passing
check. Its conditional odds ratio was 3.38 (95% Wald interval 1.39–8.25,
p=0.0073, q=0.684; 10 informative tasks, 186 fitted runs). Task-stratified
Mantel–Haenszel was 3.15 (1.30–7.65); task × configuration had zero informative
strata and was unestimable, as were all 51 within-configuration fits for this
candidate. This post-selection example is not a confirmed result. Among
passing runs only, its equal-task-weighted difference in model calls was -4.45
(bootstrap interval -42.63 to 39.83; 9 tasks, 71 runs), and in available total
tokens -173,256 (-4,479,312 to 4,279,901; 9 tasks, 75 runs). Model calls are an
available proxy for turns. Both cost comparisons are descriptive and highly
uncertain, not evidence that the motif saves anything.

## Prediction and held-out tests

A gradient-boosted classifier was evaluated on intersections of held-out task
and held-out configuration folds **within the 12 discovery tasks**; rows on
just one held-out side were omitted. The five separately locked holdout tasks
were in none of these AUCs. Each fold mined its own candidate motifs and HMM
and chose its role vocabulary using its training rows only. The minimum support
of four tasks means that one task fold, with five training tasks in each of
its three configuration folds, required four of those five. The HMM and predictor use the external `hmmlearn` and
`scikit-learn` implementations, not custom substitutes. Attributions are permutation changes
in test-fold ROC AUC, ten repeats; all per-fold candidates and importances are
in the results package. They are exploratory, not effect estimates.

| task fold | configuration fold | train runs | test runs | train pass share | test pass share | ROC AUC |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 0 | 86 | 25 | .372 | .400 | .367 |
| 0 | 1 | 81 | 26 | .358 | .500 | .692 |
| 0 | 2 | 75 | 30 | .333 | .500 | .569 |
| 1 | 0 | 68 | 31 | .412 | .355 | .845 |
| 1 | 1 | 65 | 34 | .385 | .412 | .386 |
| 1 | 2 | 61 | 40 | .377 | .450 | .558 |
| 2 | 0 | 130 | 4 | .462 | .000 | unestimable |
| 2 | 1 | 126 | 6 | .429 | .000 | unestimable |
| 2 | 2 | 116 | 6 | .414 | .000 | unestimable |

The six corrected estimable AUCs ranged .367–.845; the three last test folds
had only failures. After outcome inspection, independent review found that an
unseen symbol had zero HMM emission in every state, so decoding such sequences
had negative-infinite likelihood. The correction gives the unknown symbol equal
`1e-12` emission in each state for decoding, normalizing the rows without
changing the frozen fit. The first two AUCs were originally .380 and .722;
four remained unchanged. Five of nine fold result rows changed: the two AUCs
above and other fields in three more folds, including three importances in one.
Of 186 test rows in the six scored folds, 27 contained unseen symbols; of 98
separately held-out rows, two did, and one feature row changed. All discovery
estimates and the zero-advanced result remained identical. This correction was
made after observing outcomes, not as a fresh preregistered analysis; original
and corrected feature and fold outputs are retained. The fold prevalence
accounting was generated after the main run to
make those unavailable folds explicit; it did not refit the models. Small test
sets and overlapping training sets make the spread descriptive, not a precise
generalization estimate. The held-out outcome tests were not run, because no
candidate met the discovery gate.

## Second harness and limits

The locked plan tests SWE-Gym only for candidates that first confirm on held-out
tasks. Since none advanced, **there is no external motif test or cross-harness
confirmation**. As a post-analysis descriptive coverage comparison, the pinned
SWE-Gym archive converted to 5,037 trajectory rows, 4,840 distinct run IDs,
2,251 distinct task IDs and 124,905 rule-labelled steps. Thus 197 rows reuse a
run ID; this must be resolved before any future run-level confirmation, rather
than silently treating them as independent. Its package description's 2,251
runs does not match the converted row count. Existing rule labels marked 41,432
steps for further labelling and none had cached labels. Across all 300 runs in
the first sample, 13,315 steps needed cached labels and all 13,315 had them.
As planned, the analysis used cached labels only for thought steps, not the 242
cached labels on run or other commands. For example, the rule labelled 2,064/33,436 steps as tests in the first sample and 77/124,905 in
SWE-Gym. This difference can reflect harness and parsing differences, not just
behavior; without equivalent cached labels the two mappings are not fully
comparable. No new labels were generated to fill the gap.

Exact-path chains use literal relative paths only, not executed commands or
shell expansion. The conservative parser omits absolute, parent-traversal,
dynamic or malformed references and can also mistake literal command arguments
for paths. Across all 300 runs it recorded 1,240 rejected explicit references,
9,472 rejected shell candidates and 201 malformed commands; these are parser
events, not counts of distinct missing files. Punctuation-suffixed shell tokens
such as `a.py;` or `x.py::test_name` can be rejected by the preliminary filter
without appearing in those counters. Of explicit read/edit/write tool paths,
989 were absolute and 39 relative; most such editor steps therefore cannot
contribute exact-path chains. These exclusions were not changed after seeing
outcomes. The path restriction, label
uncertainty, small task/configuration overlap, observational design and
post-selection all limit interpretation. A post-outcome synthetic brute-force
gapped-subsequence cross-check verified the mining implementation; it did not
alter candidates or thresholds.

The original `agent-motifs-2` 2026-12-29 package has archive SHA-256
`dac9378e46d6b26b77b01f0f9eaedf34d7ee1c02ee80d54d7d74629efccf0d73`.
The pinned 2026-12-29-corrected package retains the original
and corrected features and folds, the unchanged frozen candidates and raw
stream, all estimates, fold accounting and descriptive harness profile; its
archive SHA-256 is
`5550a583b4ce9d43f85106eb35046149da148f40f5c1aa8df57be6a0c3412542`.
Both carry their source datasets' terms and are not for publication. Inputs are separately
pinned as `step-labels` 2026-12-23 and `swe-gym-openhands` 2026-12-05;
`research-wheels` 20261229 supplies the analysis libraries. For the corrected
analysis, unpack the wheels per that package's instructions and set
`RESEARCH_WHEELS` to the unpacked import directory, with `STEP_LABELS` and
`MOTIF_PACKAGE` naming the unpacked pinned directories. Run:

```sh
python3 -I scripts/motifs/analyze_motifs.py "$STEP_LABELS" \
  scripts/motifs/held-out-tasks.json "$MOTIF_PACKAGE/frozen.json" \
  scripts/motifs/frozen-candidates-lock.json NEW_OUTPUT_DIR
python3 -I scripts/motifs/fold_summary.py "$MOTIF_PACKAGE/frozen.json" \
  NEW_OUTPUT_DIR/features.jsonl NEW_OUTPUT_DIR/fold-summary.json
```

The output directory must not already exist. This checks input and frozen
hashes; it does not remake the locked candidates. To audit the original
outcome-blind lock separately, `freeze_motifs.py` accepts the labels directory,
the committed split and a new output filename; its result must match the locked
hash. The descriptive profile additionally requires converting the SWE-Gym
trajectories with `convert-gym`, applying `fp mine steps` to the converted
steps, and running `harness_profile.py` on the two label directories. The
focused motif tests require the pinned wheels and are not run by CI. The locked
candidate file must not be regenerated with outcome-guided choices.
