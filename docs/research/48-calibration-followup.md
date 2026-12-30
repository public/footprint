# Calibration under conditional shuffles: follow-up

This is research on the six usable historical dumps from [note 44](44-calibration-placebo.md), not a measurement of wrong advice in real use. The [plan](../../scripts/calibration-placebo/followup-plan.md) was committed before this follow-up's numerical results were examined. Three incomplete attempts were stopped after progress messages and before writing result JSON; the plan was amended before the completed run to reject equal-value swaps and allow a candidate in sparse mixed-outcome strata. No fp threshold, metric, advice or verdict changes here.

The study uses the verified `github-outcomes` 2026-12-19 package, the same exclusions and quarter × size-rank strata as note 44, and the research-only runner `examples/calibration-followup.rs`. It draws 2,000 outer shuffles and 9,999 independent reference shuffles with fixed seeds per repository. The permutation remedy compares each statistic to its empirical conditional reference; wide change uses the maximum eligible band statistic. The 95% Wilson intervals describe outer-shuffle uncertainty conditional on the observed data and strata. For the permutation remedy they also condition on the one shared reference sample; they do not include variation from drawing another reference. This is not a general guarantee.

For sensitivity, each outer shuffle is also planted separately for each metric by swapping positive and negative outcomes within a stratum from lower to strictly higher metric values. The number attempted is the smaller outcome count divided by five, rounded down, with at least one in mixed strata. Equal-value candidates are not swapped; a replicate with no strict swap is unavailable. This preserves each stratum's outcome count but produces unequal synthetic effect sizes across repositories and metrics. Stronger relative perturbations are possible in sparse strata. The planted fraction is not a forecast of real-world power.

The ordinal-tie comparison breaks ties in findings, controls and the binary outcome with independent fixed seeded orders; it tests a sensitivity to arbitrary tie resolution, not a proposal to randomize actual outcomes. The period-and-size comparison adds quarter indicators and within-quarter patch-size rank to existing controls; ties in that rank use a fixed seeded order. The runner reports the period-and-size variant unavailable if the ranked design with the raw metric is singular. It does not separately check the derived binary design for each wide-change band; a singular band could be silently handled by fp's partial-correlation routine. The minimum-fixed variant also reports unavailability rather than treating suppression as a negative. Precise counts, Wilson intervals, strata, bands, achieved swaps and diagnostics are in the [result JSON](48-calibration-followup.json). Percentages below are conditional-shuffle alarms / planted detections; each planted denominator includes only replicates with at least one strict swap. NA means unavailable, not a zero.

## What the comparisons show

* **Wide-change bands:** the existing threshold moves in 7.6%–26.0% of shuffles, against the nominal 5% comparison. Cutoffs contain many ties, and the substantial change under the ordinal experiment is compatible with several interacting explanations, but does not isolate a single cause. A maximum can have a positive mean even when its individual band statistics are centred, so the maximum's mean alone does not demonstrate shifted bands. The conditional permutation bar gives 4.5%–6.2%. Under the plan's strict criterion (the 95% Wilson interval includes 5% and at least 80% of baseline planted detections remain), it qualifies in four of six repositories. Prefect's interval is 5.22%–7.34%; VectorCraft's rate is 4.9% but its planted detection falls from 88.5% to 54.5%. This is a material trade-off, not a detector-wide calibration claim.
* **Paired state:** the shuffled standardized statistic has standard deviation 1.319 in VectorCraft and 1.110 in PhotoCraft, with means 0.151 and 0.375; a unit-spread, zero-centred approximation does not describe these two experiments. The source of the extra spread is not isolated. The permutation bar qualifies under the planned criterion in five of six; Prefect's shuffled rate is 8.1% (interval 6.94%–9.32%), below the specified 10% interval criterion. Requiring 30 later-fixed changes leaves VectorCraft unavailable, not successfully calibrated. Splitting ties in several variables at once substantially changes rates and sometimes destroys planted detection; it does not establish which tie treatment caused the excess.
* **Beads:** for the five local findings highlighted in note 44, the shuffled standardized means range from 0.742 to 1.148 with spreads 0.943–1.013. Adding the quarter and within-quarter size-rank controls together moves those means to −0.197–0.180 and the corresponding alarm rates from 27.5%–43.8% to 7.3%–14.7%. This supports a retained period/size association under the coarse shuffle and existing controls, but does not separate the contribution of date from finer size or establish a real-use error rate. Wide-change local still clears at 14.7% (interval 13.2%–16.3%). The extra controls do not improve every other repository.

The planted alternative is deliberately artificial: most baseline planted detections saturate at or near 100%, while VectorCraft is based on 14 later-fixed changes and roughly four strict swaps per replicate. Therefore these figures cannot establish power for realistic or smaller effects. All six retained datasets have at least one strict swap in all 2,000 planted replicates for these metrics; the JSON reports the achieved and tied-candidate counts. The predefined criterion is a diagnostic, not an automatic decision to alter fp.

## Reproduction

Obtain `github-outcomes` 2026-12-19 as data: the archive SHA-256 is `df4de2a06a47b2d8ac82776ffc70005be0ace10abe1ab77397bab30758fa5f58`, and the manifest SHA-256 is `ba2c4490313880bbc4d925f8237183fe6387a954a5872888bd13418ad3666bfc`. The preparation script verifies the manifest and selected dump hashes. With the package unpacked as `DATA`, from the repository root:

```sh
python3 -I scripts/calibration-placebo/prepare.py DATA > prepared.json
CALIBRATION_FOLLOWUP_OUTPUT=followup.json cargo run --release --locked -j2 --example calibration-followup < prepared.json
sha256sum followup.json
```

The completed run used the research runner at commit `50e335b` with seeds recorded in the JSON; the result JSON's SHA-256 is `bf34dcc9368134269127160504859c31b6de87cc387fe687661c1a5557039dd5`. The displayed tables round percentages to one decimal; the JSON retains counts and 95% Wilson intervals. The minimum-30 comparison is shown for every finding for completeness, although it was motivated by paired state. The separate local wide-change outcome is included because it is one of the five Beads findings; its nominal comparison is 10%, not the band threshold's 5%.

## Rates by repository

Each cell is shuffled alarm percentage / planted detection percentage. All planted denominators are 2,000 here except where the whole method is unavailable. Baseline and remedies use the same outcome shuffles and planted outcomes within a finding and repository.


### wide_change

| Repository | Baseline | Permutation | Minimum 30 fixed | Ordinal ties | Period and size |
|---|---:|---:|---:|---:|---:|
| Prefect | 7.6/100.0 | 6.2/100.0 | 7.6/100.0 | 0.1/39.9 | 8.0/100.0 |
| Beads | 17.5/100.0 | 4.5/100.0 | 17.5/100.0 | 8.8/100.0 | 8.9/100.0 |
| Filmcraft | 19.4/100.0 | 5.5/100.0 | 19.4/100.0 | 0.1/35.9 | 22.4/100.0 |
| Lightcraft | 18.4/98.7 | 5.4/92.5 | 18.4/98.7 | 0.0/5.6 | 18.8/98.8 |
| PhotoCraft | 26.0/100.0 | 5.1/100.0 | 26.0/100.0 | 0.2/59.6 | 26.1/100.0 |
| VectorCraft | 22.2/88.5 | 4.9/54.5 | NA | 0.0/0.0 | 22.2/88.5 |

### wide_change_local

| Repository | Baseline | Permutation | Minimum 30 fixed | Ordinal ties | Period and size |
|---|---:|---:|---:|---:|---:|
| Prefect | 10.9/100.0 | 11.8/100.0 | 10.9/100.0 | 0.5/98.5 | 11.1/100.0 |
| Beads | 34.8/100.0 | 10.3/100.0 | 34.8/100.0 | 67.2/100.0 | 14.7/100.0 |
| Filmcraft | 12.5/99.8 | 10.9/99.8 | 12.5/99.8 | 0.0/38.8 | 13.5/99.9 |
| Lightcraft | 5.2/94.5 | 9.2/97.4 | 5.2/94.5 | 0.4/38.6 | 5.9/96.2 |
| PhotoCraft | 15.0/100.0 | 10.2/100.0 | 15.0/100.0 | 0.1/100.0 | 15.0/100.0 |
| VectorCraft | 12.8/83.9 | 9.2/78.3 | NA | 0.0/0.0 | 12.6/83.8 |

### paired_state

| Repository | Baseline | Permutation | Minimum 30 fixed | Ordinal ties | Period and size |
|---|---:|---:|---:|---:|---:|
| Prefect | 5.1/100.0 | 8.1/100.0 | 5.1/100.0 | 4.7/99.4 | 5.1/100.0 |
| Beads | 12.3/100.0 | 10.0/100.0 | 12.3/100.0 | 5.1/100.0 | 11.4/100.0 |
| Filmcraft | 11.5/100.0 | 10.0/100.0 | 11.5/100.0 | 0.2/79.4 | 15.0/100.0 |
| Lightcraft | 11.1/99.1 | 9.9/98.9 | 11.1/99.1 | 0.5/45.3 | 11.2/99.1 |
| PhotoCraft | 20.4/100.0 | 9.8/100.0 | 20.4/100.0 | 0.4/99.7 | 20.5/100.0 |
| VectorCraft | 21.4/100.0 | 9.6/100.0 | NA | 0.0/0.0 | 21.4/100.0 |

### swallowed_errors

| Repository | Baseline | Permutation | Minimum 30 fixed | Ordinal ties | Period and size |
|---|---:|---:|---:|---:|---:|
| Prefect | 6.6/100.0 | 8.1/100.0 | 6.6/100.0 | 1.3/96.0 | 6.7/100.0 |
| Beads | 38.2/100.0 | 10.1/100.0 | 38.2/100.0 | 58.6/100.0 | 9.8/100.0 |
| Filmcraft | 8.2/100.0 | 10.1/100.0 | 8.2/100.0 | 0.0/26.2 | 8.5/100.0 |
| Lightcraft | 6.5/99.9 | 10.0/100.0 | 6.5/99.9 | 1.2/97.8 | 7.2/99.9 |
| PhotoCraft | 10.2/100.0 | 9.7/100.0 | 10.2/100.0 | 0.1/100.0 | 10.2/100.0 |
| VectorCraft | 9.9/86.1 | 10.3/87.2 | NA | 0.0/0.0 | 9.9/86.1 |

### complex_function

| Repository | Baseline | Permutation | Minimum 30 fixed | Ordinal ties | Period and size |
|---|---:|---:|---:|---:|---:|
| Prefect | 4.0/100.0 | 10.6/100.0 | 4.0/100.0 | 17.2/100.0 | 4.0/100.0 |
| Beads | 27.5/100.0 | 10.3/100.0 | 27.5/100.0 | 62.0/100.0 | 7.3/100.0 |
| Filmcraft | 2.3/100.0 | 10.0/100.0 | 2.3/100.0 | 0.1/98.2 | 4.2/100.0 |
| Lightcraft | 8.6/100.0 | 10.0/100.0 | 8.6/100.0 | 0.1/71.5 | 8.9/100.0 |
| PhotoCraft | 6.3/100.0 | 10.4/100.0 | 6.3/100.0 | 12.4/100.0 | 6.5/100.0 |
| VectorCraft | 11.6/97.5 | 9.6/96.9 | NA | 0.0/0.0 | 11.5/97.5 |

### config_gates

| Repository | Baseline | Permutation | Minimum 30 fixed | Ordinal ties | Period and size |
|---|---:|---:|---:|---:|---:|
| Prefect | 6.0/100.0 | 9.2/100.0 | 6.0/100.0 | 0.8/94.5 | 6.2/100.0 |
| Beads | 36.9/100.0 | 9.1/100.0 | 36.9/100.0 | 24.4/100.0 | 10.7/100.0 |
| Filmcraft | 5.6/100.0 | 11.7/100.0 | 5.6/100.0 | 0.1/94.5 | 10.6/100.0 |
| Lightcraft | 9.6/100.0 | 9.6/100.0 | 9.6/100.0 | 2.1/99.0 | 10.2/100.0 |
| PhotoCraft | 16.2/100.0 | 10.2/100.0 | 16.2/100.0 | 1.8/100.0 | 16.3/100.0 |
| VectorCraft | 9.6/90.2 | 10.1/90.7 | NA | 0.0/0.0 | 9.6/90.2 |

### external_io

| Repository | Baseline | Permutation | Minimum 30 fixed | Ordinal ties | Period and size |
|---|---:|---:|---:|---:|---:|
| Prefect | 6.9/100.0 | 8.6/100.0 | 6.9/100.0 | 0.2/92.6 | 6.9/100.0 |
| Beads | 43.8/100.0 | 9.8/100.0 | 43.8/100.0 | 48.4/100.0 | 8.2/100.0 |
| Filmcraft | 7.0/100.0 | 10.2/100.0 | 7.0/100.0 | 0.0/0.1 | 7.5/100.0 |
| Lightcraft | 8.8/100.0 | 8.9/100.0 | 8.8/100.0 | 24.7/100.0 | 10.2/100.0 |
| PhotoCraft | 15.8/100.0 | 9.4/100.0 | 15.8/100.0 | 5.6/100.0 | 15.7/100.0 |
| VectorCraft | 14.8/94.5 | 9.7/90.8 | NA | 0.0/0.0 | 14.8/94.4 |