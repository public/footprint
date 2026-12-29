# Preregistered placebo check

Inputs are the published `github-outcomes` 2026-12-19 calibration dumps for
Prefect, MLflow and Bun, selected before inspecting their outcome rows. Each
repository is analyzed separately. The dump is historical, and the current
calibration decision will be applied to its retained rows; this is not a replay
of prior predictions or of the full `fp validate` walk.

Keep only rows with observed Boolean `fixed_later`, finite UTC Unix `time` and
finite nonnegative `values.patch_lines`. Count and report all excluded rows by
reason. Apply fp's default of zero for missing measured metric/control values;
report missing counts. If fewer than 30 rows remain, no calibration is
estimable and the repository is reported unavailable, not a zero alarm.

Within each repository form calendar-quarter × patch-lines quartile strata.
Determine quartiles by sorting retained rows by `(patch_lines, time, change)`
and assigning rank `floor(4*rank/n)`; ties can span neighbouring bands. The
quarter derives from UTC change time. Shuffle `fixed_later` only within each
stratum, retaining singleton strata unchanged. Report the share of rows in
strata that cannot move. Use a seeded deterministic Fisher–Yates shuffle,
2,000 independent replicates per repository, with the exact generator and seed
20261229 recorded in the script. Do not choose strata, seed, repositories or
replicate count using results.

For the six calibration metrics with later-fix priors (swallowed errors,
complex functions, configuration gates, paired state, external I/O and wide
change), apply fp's current metric definitions and controls, including its
`partial` function and standard error `1/sqrt(n)`, with no date covariate (the
default windowed calibration); compare to fp's calibration-only `here_confident`
decision. Report each finding's fraction of shuffles that clears the same
one-sided 1.28-standard-error bar and its binomial 95% Wilson interval, plus
the fraction where at least one finding clears it. The latter is a familywise
empirical rate; fp makes no 10% overall-family guarantee. Also call fp's actual
combined default-rework `decides_in` using the shuffled calibration and compare
with the research-only decision for each finding. Those are decision rates,
not local-null false-alarm rates, because prior evidence remains fixed. Count
a constant or missing-all metric as non-estimable and report it separately,
not a false-alarm zero. The unshuffled decisions are descriptive controls and
are not used to select tests. As a second prespecified outcome, call fp's `band_threshold` and
report the frequency of a non-default threshold per metric; compare to the
nominal one-sided 5% Bonferroni-within-four-bands target, not to a familywide
finding guarantee.

Treat the per-finding calibration-only false-alarm rate as exceeding its
nominal 10% one-sided target only when its 95% Wilson lower bound is above
10%; likewise compare the threshold rate with 5%. These intervals quantify
Monte Carlo uncertainty conditional on these fixed dumps, not variation across
repositories, temporal dependence, or validity of the later-fix labels. A
conditional shuffle can leave associations due to residual size/time structure;
a result above nominal is a finding to investigate, not proof that all of fp's
real-world decisions have that false-alarm rate. Combined decisions retain
research priors, so a positive decision there is not in itself a local false
alarm and is not compared with the 10% local nominal rate.

## Input-availability amendment

After running the three preregistered inputs, MLflow and Bun each had zero
observed `fixed_later` rows and therefore could not estimate this study. Prefect
had eligible rows, and its placebo results were seen. To meet the requirement
for at least three repositories without selecting others by their results, add
**all eight** remaining repositories in the same published package: Beads,
VS Code, Orca, Filmcraft, Lightcraft, PhotoCraft, VectorCraft and SolidCraft.
This extension was fixed before inspecting those eight repositories' outcome
rows. Apply the identical exclusions, strata, seeds, decisions and reporting
rules separately to every one; report unavailable repositories too. Label the
extension as chosen after the first three-input run, not as part of the original
three-repository preregistration. Results remain conditional randomization
measurements, not independent replications of a preselected project sample.
