# How fp decides, and how it should

fp tells an agent which code to refactor before changing it (`fp plan`) and which changes want
refactoring before they are committed (`fp review`). This note says how those decisions are made
today, where that falls short, and the model they should move to. Fixes are tracked under epic
fp-7ow.

## The parts

**Outcomes** are what a change cost or how it went:

| Outcome | What it measures | Where it comes from |
|---|---|---|
| tokens, turns, tool calls, time | an agent's effort on the change | fp's records of agent sessions; benchmark trajectories |
| failed | a benchmark task's tests didn't pass | SWE-bench, SWE-rebench |
| later fixed | a later fix commit blames the change (SZZ) | any git history (`fp mine szz`) |
| sent back, changes requested, review findings | reviewers, people or bots, objected | mf reviews; GitHub reviews and comments |
| CI failed | the change broke a check | mf CI |
| not merged | it was rejected or abandoned | GitHub; a poor signal (research notes 18, 21) |

**Inputs** are metrics of the code a change touches, per file or per change: size, complexity,
the dependency graph (reach, dependents, cycles), history (churn, co-change), hazards (discarded
errors, I/O, configuration gates, paired operations), names, and breadth (code files, packages,
hunks, symbols changed). About 80 in all; fp keeps measuring metrics whatever their evidence
("measure everything", Alex 2026-12-10 and 2026-12-12).

**Controls** keep a metric from standing in for size: the change's code files and lines always,
its date where outcomes accumulate over time (a later change has had less time to be fixed),
and comparisons within one repository (percentiles).

**A strength** is a metric's partial correlation with an outcome beyond the controls: the
"+0.12" in the research notes.

## Today

Three layers, built at different times, turn strengths into what fp says:

1. **Findings** flag a file when a metric passes a threshold: mostly the repository's top 5%,
   with a floor. Each kind has a *purpose* (reading, spread, rework, testing, health) written by
   hand in `src/overview/model.rs`, and a *support* (observed, strong, moderate, weak, not
   shown) derived from the priors where the research measured the kind's purpose, by the rules
   in "Support comes from the table" below. Kinds that report what happened here (observed), the
   plain fact, the purposes no outcome measures yet, and kinds whose notes give no number keep a
   written label, and a test names them.
2. **Priors** (`priors.toml`) hold each study's strength and sample size for every finding and
   outcome the notes measured. fp pools them (random effects) per purpose, and a finding decides
   `fp plan`'s and `fp review`'s verdicts when its pooled strength for a deciding purpose is
   above zero with 90% confidence (`[decide] purposes`, rework by default).
3. **Calibration** (`fp calibrate`, `footprint.calibration.json`) measures the same strengths on
   the repository's own history, for later fixes, and combines them with the priors by
   certainty.

What falls short:

- **The outcomes of a purpose, not all of them.** A rework verdict pools later fixes,
  send-backs, changes requested, CI failures, review findings and failures, but a finding that
  costs agents turns and tokens without ever being redone still can't decide anything; it
  advises instead, and tokens and turns are most of what the research measured (notes 08-10, 13).
- **Support by purpose only in part.** A reading or rework finding's label is its pooled
  strength, but nothing in fp's studies measures a *spread* or *testing* finding's claim, so
  those (`hub`, `cycle`, `over_selection`) still carry a written label.
- **Thresholds are conventions.** Top 5% says nothing about where a metric starts to matter.
- **No single cost.** Nothing adds "+X% chance of a later fix" and "+Y turns".

## The model

**One table of strengths, per finding and outcome.** Each cell holds:

- the research's evidence: every study's strength and sample size (`priors.toml`, extended from
  six findings and one outcome to every finding and every outcome the notes measured, including
  "measured, no effect" results, which narrow a prior as much as effects do);
- the repository's own strength, where its history gives that outcome (`fp calibrate`, extended
  from later fixes to review outcomes and agent cost where the data exists: mf reviews, fp's
  records);
- the two combined by certainty, as now.

**Outcomes answer a purpose.** Rework: later fixed, sent back, changes requested, CI failed,
review findings. Cost: tokens, turns, time. Reading: what agents read. A finding's strength for
a purpose pools its outcomes for that purpose.

**Support comes from the table,** not from hand-written labels:

| Support | Rule |
|---|---|
| observed | it reports what happened here (history, agents' reads), not a prediction; unchanged |
| strong | confidently above zero for its purpose, from two or more sources that agree |
| moderate | confidently above zero, from one source or from sources that disagree |
| weak | above zero, not confidently |
| not shown | measured, and its interval holds zero with no more than a small effect either side |

The evidence text stays hand-written: it says what the numbers mean. The label and the verdict
follow from the numbers.

**Verdicts by purpose.** A finding whose strength for a deciding purpose is confident decides
`fp plan`'s and `fp review`'s verdict (*consider refactoring first*). A finding whose strength
is confident for a purpose that doesn't decide says what it costs instead ("changes here took
more turns and tokens: +0.24"), as one line, so the agent can weigh it; that line never changes
the verdict. Which purposes decide is configuration, not code: `[decide] purposes` in
`footprint.toml`, rework by default (later fixes, send-backs, changes requested, CI failures,
review findings, failures), and an unknown purpose is an error naming the ones fp knows.

A purpose with no measured outcome (`spread`, `testing` for now) can't decide or advise; a
finding whose own purpose doesn't decide is the one that advises, so `large` or `two_way` say
what the code costs while `swallowed_errors` decides. The repository's own history is folded in
where fp calibrates that outcome (later fixes only, step 4 below); the rest is the research.

**Thresholds from where the strength starts** (fp-7ow.8): `fp calibrate` reports, for each finding it
measures, its strength by percentile band of the metric: the partial correlation (beyond the same
controls) of having the metric at or above the 50th, 75th, 90th and 95th percentile with being fixed
later. The flag threshold is the lowest band whose interval clears zero with at least 10 changes at
or above its start. Four bands are tried, so the bar is 2.24 standard errors (the one-sided 5% shared
four ways, `BAND_CONFIDENT`), not the single test's 1.28: at 1.28 a threshold moved in about 19-25% of
simulated runs with no real effect, at 2.24 in under 5% (a seeded test). The band's cutoff, a value of
the metric, replaces the fixed top 5% for the findings measured per file (swallowed errors, configuration gates, I/O, paired state),
and the overview's floors still apply. Where every band is too thin, or none clears, the finding keeps
the top 5% and the calibration says which. A change's metric is its worst changed file's, so the
cutoff (`Threshold.cutoff`) is a value a file must reach, applied as it was measured; it is no longer
a percentile of the repository's files (a calibration file without `cutoff` still reads as that share). footprint's own 121 changes leave most bands thin.

**One expected cost, in turns (fp-7ow.11; printing it is fp-7ow.15).** Outcomes add up once
each is in agent turns: a later fix costs the fixing change's turns, a send-back an extra
round's, a CI failure the turns until the branch passed. `priors.toml`'s `[[cost]]` holds each
with its judged range, base rate and source, and `fp calibrate` copies them into the calibration
file with the later-fix base rate measured in the repository. A finding's expected cost is the
sum over outcomes of strength x base rate x turns (`priors::expected_cost`), its uncertainty
from the strengths' intervals and the costs' ranges. Where records are thin the turns are proxies with
wide intervals, and say so (docs/research/27). Verdicts are unchanged.

## Steps (epic fp-7ow)

1. (fp-7ow.5) `priors.toml` covers every finding and outcome the research notes measured, effects and
   null results, each with its source and sample size.
2. (fp-7ow.6) Support labels derived from the table; `src/overview/model.rs` keeps only purposes and
   evidence text. Done: `overview::support` pools a finding's outcomes for its purpose and
   labels it, and the findings table in findings.md is tested against it.
3. (fp-7ow.7) Verdicts by purpose: rework decides, cost advises; configurable. Done:
   `[decide] purposes` in `footprint.toml`, and `fp plan` and `fp review` add a confident
   non-deciding purpose's cost as one line.
4. (fp-7ow.3) Calibration for more outcomes (parked until the priors and calibration have been
   used for a while).
5. (fp-7ow.8) Thresholds from where each strength starts. Done: `Local.bands` and `Local.threshold`
   in the calibration file, printed by `fp calibrate`, read by the overview's thresholds.
