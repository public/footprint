# 27: What each outcome costs an agent, in turns

*Research note, 2026-12-20 (fp-7ow.11). Numbers from notes 10 and 18, and footprint's own
forge records (`fp mine waste`, 2026-12-20). No new agent records were read: see Limits.*

*These figures predate fp-2ffl: CI failure counts and rates here included runs whose box ended
without a status, and the runs' minutes came from `duration_s`, whereas fp now counts box-ended
runs apart and times failed runs from `ran_s`, so the CI failed rates and counts here are not
comparable and are not rewritten.*

**Question.** fp reports a finding's chance of a later fix in one place and its cost in turns in
another (decision-model.md). To add them, each outcome needs a price in the same unit: agent
turns. A later fix costs the fixing change's turns; a change sent back costs the extra round's;
a CI failure costs the turns until the branch passed.

## What the data can say, and what it can't

| Outcome | Turns (judged range) | Base rate | Source | Kind |
|---|---|---|---|---|
| Later fixed | 82 (16 to 125) | 19% (wicket, 203 changes; footprint's own is measured by `fp calibrate`) | Model calls of a wicket change: median 82 for changes *not* later fixed (note 10; the later-fixed ones' 113 are the original change's calls, not the fix's), 16 to 125 the medians of the smallest and largest size quarters (note 18) | proxy |
| Sent back | 16 (4 to 82) | 10% (wicket, 203) | No record of an extra round. A small change's calls (16, note 18) up to a whole change's (82, note 10); the lower bound 4 is chosen, not read from any note | proxy |
| CI failed | 16 (4 to 44) | 13% (wicket 13%, microforge 16%, footprint 9%; 530 changes) | No record of the turns to a passing branch. A small change's calls (16, note 18) up to SWE-rebench's smallest quarter's turns (44, note 18); the lower bound 4 is chosen, not read from any note | proxy |

All three are **proxies**: related numbers read from the notes, with ranges judged wide enough
to hold what each outcome plausibly costs. None is a measurement of the outcome's own turns, and
the ranges are not confidence intervals: they are the spread of the medians read, or chosen.
`expected_cost` treats each as if it were a 95% interval (standard error = range / 3.92), an
assumption, so its uncertainty is a judgement too.
What was missing, and what would replace each proxy:

- **A later fix's turns.** The fixing change's session, found by its branch (`fp mine waste
  --costs` ties changes to sessions by the `checkout` records). Wicket's records of this exist
  in a private store; they were not in the environment used for this study, and footprint's own
  agents' sessions were not recorded here. The proxy takes a typical change's calls. Fixes may
  well be smaller, which would make it
  high; that is a guess, not measured, and the lower end of the range allows for it.
- **A send-back's extra round and a CI failure's repair turns.** Both need the turns between the
  failing verdict or run and the next passing push on the same branch: the fix loops of
  `fp mine loops` (9 of wicket's 94 tasks went round one, note 09, too few to price). Until then
  they are one small change's calls, wide.
- **Base rates** are measured: wicket and microforge in note 10, footprint in this run: 139
  changes reached main, 9% had a CI run fail on the code (26 runs), none was sent back in
  review, and `fp mine waste` found no change whose lines a bug issue's fix later changed
  (footprint's history is short and its bugs are not all filed as issues). That is a different
  test from the SZZ blame `fp calibrate` uses, which finds 21 of 121. `fp calibrate` replaces the
  later-fix base rate with the repository's own (21 of 121 here, window applied) and leaves the
  others as the research's.

## Expected cost of a finding

Strength x base rate x turns per outcome, summed (`priors::expected_cost`); the standard error
combines the strengths' (pooled across the research, note 23's method) and the costs' ranges
(read as 95% intervals by assumption).
Findings with no strength for an outcome contribute nothing for it. Pooled research strengths:

| Finding | Later fixed | Sent back | CI failed | Expected cost (turns) |
|---|---|---|---|---|
| `large` | +0.12 ±0.06 | +0.17 ±0.08 | +0.02 ±0.06 | +2.2 ± 1.2 |
| `cycle` | +0.13 ±0.06 | +0.02 ±0.08 | −0.07 ±0.07 | +1.9 ± 1.2 |
| `complex_function` | +0.09 ±0.04 | +0.16 ±0.08 | −0.06 ±0.06 | +1.5 ± 0.9 |
| `swallowed_errors` | +0.09 ±0.04 | | | +1.5 ± 0.7 |
| `wide_change` | +0.09 ±0.04 | +0.03 ±0.07 | +0.00 ±0.07 | +1.5 ± 0.8 |
| `config_gates` | +0.08 ±0.05 | | | +1.2 ± 0.9 |
| `over_selection` | +0.08 ±0.06 | +0.00 ±0.08 | −0.11 ±0.11 | +1.0 ± 1.1 |
| `external_io` | +0.05 ±0.05 | | | +0.8 ± 0.8 |
| `paired_state` | +0.05 ±0.04 | | | +0.8 ± 0.7 |
| `wide_reach` | +0.04 ±0.08 | +0.00 ±0.08 | +0.00 ±0.08 | +0.6 ± 1.4 |
| `hub` | +0.01 ±0.06 | +0.00 ±0.08 | +0.00 ±0.08 | +0.1 ± 0.9 |
| `two_way` | +0.00 ±0.08 | +0.00 ±0.08 | +0.00 ±0.08 | +0.0 ± 1.3 |

- **Read the unit with care.** A strength is a partial correlation in percentiles, not a change
  in probability, so the figure is turns per unit of strength at the outcome's base rate: it
  ranks findings and shows how far each is from nothing, and is not a forecast of turns saved.
- **Later fixes carry it**, as they dominate base rate times turns (0.19 x 82 = 16 turns per
  change, against 1.6 for a send-back and 2.1 for a CI failure).
- **Five findings are 1.6 or more standard errors above zero**: `swallowed_errors` (2.1),
  `wide_change` (1.9), `large` (1.8), `complex_function` (1.7) and `cycle` (1.6). `config_gates`
  is at 1.3 and the rest below 1.3, which the intervals can't tell from nothing. The line is a ranking aid; the
  verdicts stay as they were.

## Limits

- No agent records were read: the box this ran in holds none and reaches only footprint's forge.
  Wicket's mf history (sent-back rounds, CI repair) is not reachable from a developer zone;
  footprint's own is short. Hence three proxies, labelled so in `priors.toml` and in the
  calibration file's `costs`.
- Turns are model calls where published (note 18), "turns" in SWE-rebench; the two are close
  but not identical.
- Costs are not split by finding: a later fix after a `large` change costs the same as after
  a `swallowed_errors` one.
