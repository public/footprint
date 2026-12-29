# 44: Calibration under shuffled outcomes

*Research note, 2026-12-29 (fp-3u5d). Research only; no change to fp.*

**Result.** In six usable historical dumps, the fraction of within-period,
within-size outcome shuffles in which at least one calibration-only finding
cleared fp's bar was **30.3%–81.5%**. Several individual findings exceeded the
nominal one-sided 10% bar by the preregistered Monte Carlo criterion, and
several band thresholds moved more often than their nominal 5% target. This
warrants investigation. It does **not** establish the rate of false advice in
real use: the shuffle preserves coarse time/size effects, can preserve residual
associations and is not a draw from a known global null. Even if six findings
each had a 10% alarm rate and were independent, the chance of at least one
would be about 47%; the overall rate alone therefore does not establish a fault.
The overall rate is a familywise measurement, not something fp promised to keep
below 10%.

## Design and availability

The [plan](../../scripts/calibration-placebo/plan.md) fixes the inputs, period ×
size strata, 2,000 shuffles per repository, decisions and uncertainty before
inspecting the three initially selected inputs. MLflow and Bun had **zero
observed outcomes**, so after the initial run the plan was amended to include
*all eight* other published dumps before inspecting their outcomes. Five of
those eight supplied enough observations; this extension was not an original
selection of independent repositories. Unobserved outcomes are excluded, not
called unfixed. None of the retained rows lacked a needed metric or control;
none of the six metrics was constant. No date covariate is added, matching the
default windowed calibration; quarter and patch-size quartile are kept in the
shuffle, but fp's actual controls are code files, modules and patch lines
(modules and patch lines for wide change).

The script calls fp's public `partial`, `here_confident`, `decides_in` and
`band_threshold` functions. A local finding clears when its partial correlation
is more than 1.28 standard errors above zero. A band threshold moves when the
first adequate band clears its four-band 2.24-standard-error bar. The study
applies current code to old `fp calibrate --dump` rows; it is not a replay of
`fp validate`, a walk-forward prediction, or a test of whether a particular
change would be flagged. [JSON results](44-calibration-placebo.json) retain
counts, 95% Wilson intervals, research-only and combined decisions, the
unshuffled controls and all exclusions. The seed is 20261229.

| Repository | Observed / total | Later fixed / observed | At least one local finding: shuffles / 2,000 | Rate [95% Wilson] | Rows in homogeneous-outcome strata |
|---|---:|---:|---:|---:|---:|
| Prefect (original) | 556 / 1,746 | 99 / 556 | 606 | 30.3% [28.3, 32.4] | 0 |
| Beads (extension) | 1,720 / 1,746 | 474 / 1,720 | 1,630 | 81.5% [79.7, 83.1] | 0 |
| Filmcraft (extension) | 1,204 / 1,540 | 104 / 1,204 | 670 | 33.5% [31.5, 35.6] | 5 |
| Lightcraft (extension) | 335 / 609 | 61 / 335 | 770 | 38.5% [36.4, 40.7] | 3 |
| PhotoCraft (extension) | 1,721 / 1,898 | 205 / 1,721 | 1,110 | 55.5% [53.3, 57.7] | 0 |
| VectorCraft (extension) | 885 / 1,901 | 14 / 885 | 1,099 | 55.0% [52.8, 57.1] | 221 |

The homogeneous rows cannot change their outcome under this shuffle. The only
singleton strata are Lightcraft's three rows. The time stratum contributes
little separation for several short histories: PhotoCraft and VectorCraft each
have only one UTC quarter, while Lightcraft has three rows and Filmcraft 27
outside their dominant quarter. MLflow (0/1,686), Bun (0/872),
VS Code (0/929), Orca (0/294) and SolidCraft (0/1,554) were unavailable; none
is included as a zero alarm.

## Per finding

Rates below are percentages of 2,000 shuffles. **Bold** local cells have a
95% Wilson lower bound above the preregistered 10% nominal comparison. Precise
counts and intervals are in the JSON; rounding can hide a boundary (Filmcraft
wide change's lower bound is 9.986%, so it is not bold).

| Local finding | Prefect | Beads | Filmcraft | Lightcraft | PhotoCraft | VectorCraft |
|---|---:|---:|---:|---:|---:|---:|
| complex function | 4.0 | **28.1** | 1.5 | 9.5 | 6.6 | **12.2** |
| config gates | 6.3 | **38.4** | 5.5 | 10.2 | **16.6** | 9.5 |
| external I/O | 6.9 | **44.1** | 7.4 | 8.8 | **17.8** | **16.3** |
| paired state | 6.4 | **12.8** | **12.4** | 11.1 | **19.9** | **22.1** |
| swallowed errors | 7.4 | **40.3** | 8.2 | 6.7 | 9.5 | 8.4 |
| wide change | 9.7 | **35.8** | 11.3 | 5.4 | **14.2** | **11.7** |

The separate band-threshold outcome (percentage with a non-default threshold;
**bold** means Wilson lower bound above the 5% nominal within-finding target):

| Band threshold | Prefect | Beads | Filmcraft | Lightcraft | PhotoCraft | VectorCraft |
|---|---:|---:|---:|---:|---:|---:|
| complex function | 1.8 | **17.7** | 4.1 | **14.7** | 5.8 | **15.5** |
| config gates | 0.7 | **16.8** | **6.6** | 5.9 | **9.5** | **7.2** |
| external I/O | 2.3 | **22.0** | 4.8 | **15.7** | **9.2** | **12.8** |
| paired state | 1.6 | 2.1 | 2.9 | 2.3 | 4.3 | **8.8** |
| swallowed errors | 2.4 | **16.3** | **6.0** | **13.0** | **6.5** | **8.1** |
| wide change | **6.9** | **19.3** | **17.8** | **17.6** | **26.0** | **22.7** |

Research priors are deliberately retained in the separately reported combined
decisions. A positive combined decision can come from prior evidence rather
than this shuffled repository, so those frequencies are **not** local-null
false-alarm rates and must not be compared to 10%. For example, research-only
swallowed errors decides in all six; the combined decision does so in
1,865–2,000 of 2,000 shuffles, depending on repository.

## Limits and reproduction

A within-stratum permutation destroys the direct row pairing conditional on a
coarse quarter × rank-quartile, but it retains each stratum's outcome rate and
can retain association between findings and outcomes across strata. A post-hoc
independent check with 2,000 additional stratified shuffles (seed 20261229)
found that, in Beads, the shuffled estimates for
five findings are centered roughly 0.7–1.2 reported standard errors above zero,
with spreads about 0.95–1.02 standard errors. The elevated Beads local rates
therefore reflect association retained between strata, rather than an overly
small reported standard error. This diagnosis is conditional on these data and
strata; it does not generalize to the other findings or repositories. Changes
cluster in time and by file; rank ties can span size bands; historical sampling,
SZZ outcome error and projects' correlated histories are not represented by
Wilson intervals. Those intervals describe only simulation error conditional on
the fixed dumps. The 10% comparison is one-sided and per local finding; the 5%
comparison corrects four bands **within** a finding, not all findings and
repositories. No new model calls or product changes were made.

Reproduce with the pinned dataset and the commands in
[scripts/calibration-placebo](../../scripts/calibration-placebo/README.md).
