# 13: Every metric against every outcome

*Research note, 2026-12-10. Commands: `fp mine agents` (wicket, footprint, microforge, ma),
`fp mine waste --costs` (wicket, microforge) and `fp mine tokens` (27,588 published runs by 58
agent configurations over 243 tasks), each now scoring every file metric fp measures (`mine::agents`'
list; a change or task takes a metric's largest value over its code files). fp at main e90cf8c.*
A rerun of `fp mine tokens` can differ slightly ([why](08-tokens.md)).

**Why.** Notes 08 to 12 and the beads of fp-8sv added about thirty metrics, each first checked
against wicket's agent records alone. Which hold across datasets?

## Data and caveats

| Dataset | Unit | n | Noise (2/√n) |
|---|---|---|---|
| Agent reads and re-reads, wicket | changed file | 282 | 0.12 |
| ... footprint, ma, microforge | changed file | 69, 32, 15 | 0.24 to 0.52 |
| Waste per change, wicket | merged change | 175 (80 with cost) | 0.15 (0.22) |
| Waste per change, microforge | merged change | 151 (11 with cost) | 0.16 |
| Token study | published task | 243 | 0.13 |

- Everything is beyond size: the file's size for reads, the change's code files and lines for
  waste, the task's and repository's size and the changed files' size for tokens.
- About fifty metrics per outcome means two or three cross the noise line by chance in every
  column. One significant cell is not evidence; agreement across independent datasets is.
- Wicket's reads, re-reads and per-change cost come from the same home1 sessions: they are one
  source, not three. The independent sources are wicket, microforge and the token study's
  repositories. Per-file rows aren't independent either (files share tasks).
- footprint's, ma's and microforge's per-file samples and microforge's costs are too small to
  say anything; they are left out below.

## Results

Signs of the correlations beyond size, * past noise (full table: `fp mine waste --json`,
`fp mine tokens --json`, `fp mine agents --json`).

| Metric | wicket reads / re-reads | wicket tokens per change | wicket later fixes | microforge later fixes | tokens / turns per task |
|---|---|---|---|---|---|
| Branches (max in a function) | +0.10 / +0.08 | +0.16 | **+0.16*** | +0.07 | **+0.17* / +0.13*** |
| Reach (code within two hops) | **+0.27* / +0.23*** | +0.19 | +0.12 | −0.05 | +0.12 / **+0.17*** |
| Affected / selected tests | **+0.27* / +0.25*** | **+0.28*** | +0.02 | +0.14 | −0.08 / −0.05 |
| Dependents | **+0.17* / +0.40*** | **+0.26*** | +0.03 | −0.02 | **−0.16* / −0.13*** |
| Definition span | **+0.13* / +0.27*** | **+0.34*** | +0.13 | +0.16 | −0.02 / +0.01 |
| Exported items | **+0.30* / +0.30*** | **+0.25*** | +0.14 | +0.07 | −0.09 / −0.07 |
| Documented exports | +0.05 / +0.07 | +0.11 | −0.07 | **+0.25*** | **+0.17* / +0.15*** |
| Concurrency | **−0.22*** / −0.07 | +0.18 | +0.10 | **+0.18*** | **−0.18* / −0.22*** |
| Shared numbers | **−0.26* / −0.17*** | +0.12 | +0.01 | −0.04 | **−0.15* / −0.16*** |
| Long lines | **−0.38*** / −0.12 | +0.16 | −0.02 | +0.04 | −0.11 / **−0.13*** |
| Nesting depth | −0.05 / +0.04 | **+0.26*** | +0.04 | −0.10 | +0.04 / +0.02 |
| Cohesion (LCOM4) | **+0.25*** / +0.10 | +0.20 | −0.02 | +0.13 | +0.07 / +0.08 |

- **Two hold in independent data, both already findings.** Branches predict cost per task
  across the token study's repositories and later fixes on wicket (`complex_function`); reach
  predicts what agents read on wicket and turns across the token study (`wide_reach`).
- **Tests a change reaches** (affected tests, selected tests, rebuild radius) predict reading
  and per-change cost on wicket strongly and consistently, and nothing in the token study,
  whose repositories' tests fp links less well. One repository's evidence.
- **Dependents point opposite ways**: more reading and cost on wicket, less cost in the token
  study (as note 01 found: `hub` stays not shown).
- **Definition span, interface size and cohesion**: wicket only, consistent across its three
  views, nothing elsewhere. Kept, as candidates.
- **Concurrency, shared numbers and long lines go with less cost** in both wicket's reads and
  the token study. Likely not causes: they mark kinds of file (concurrency-heavy Rust and Go,
  test fixtures and console scripts, data tables) whose changes are routine. A per-language
  and per-kind split would tell.
- **Nothing else agrees across datasets**, including nesting depth, swallowed errors, panics,
  loose types, rule comments, configuration gates, repeated lines, name ambiguity, test
  distance, hidden co-change and authors: each has a cell or two past noise, about what chance
  gives.

## What it changes

- No finding changes support: the two that replicate already rest on this evidence, and the
  rest are one repository or chance.
- All metrics stay measured (none is dropped for lack of evidence); the studies now score each
  new one everywhere automatically.
- Next: split the token study by language and by kind of file before reading the negative
  correlations; more repositories with agent records (cloud sessions' transcripts) to test the
  wicket-only ones.
