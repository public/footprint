# 08: Does the code a task changes predict the tokens agents spend on it?

*Research note for fp-ul4, 2026-12-06. Command: `fp mine tokens`. Data in local scratch: run
totals, step counts and output sizes, command shapes; no source text.*

**Reruns.** The `fp mine tokens` figures here and in notes
[13](13-every-metric.md) and [18](18-change-size.md) were made before fp-src8, when changed lines
whose diff line begins `---` or `+++` (a removed `-- x`, say) were skipped, so a rerun can differ
slightly.

**Question.** fp's findings were checked against what agents read (notes 01, 06, 07), their
turns and fix loops. Tokens are what an agent's work costs, and code can cost tokens without
costing reading: through turns (every turn carries the context so far), tool output (test runs,
large search results, which stay in context) and writing. Do fp's metrics of the code a task
changes predict the tokens agents spend on it, beyond the task's own size?

## Method

**Runs.** Published runs with their token counts, converted to one format (`runs.jsonl`: per
run, input tokens with cache reads and writes, output tokens, turns or tool calls, and per step
the tool output's size):

- SWE-rebench's leaderboard trajectories (CC-BY-4.0): 27,348 runs, 52 agent configurations
  (30 models in their own scaffold, Claude Code, Codex, Cursor or Junie), 221 tasks, usually
  5 runs per task and configuration: 110 Python tasks and 111 in other languages (Go, Rust,
  TypeScript, JavaScript, Java and others; those in languages fp doesn't read drop out).
- mini-swe-agent's SWE-bench Verified runs: 6 models × 40 tasks (44 distinct).

**Outcomes per task.** Total tokens (input, cache included, plus output), turns, output tokens,
and tool output carried forward (each step's output bytes times the steps left after it: what
stays in context). For each agent configuration, the median of its runs on the task, as a
percentile among that configuration's tasks; averaged over the configurations that ran the task.
Model scale and habits drop out; what's left is how costly a task is relative to the others.

**Predictors.** The code files the reference patch changes, measured by fp at the task's base
commit: size (code tokens, summed and largest), reach (code within two dependency hops), most
dependents, two-way neighbours, largest cycle, affected tests, directories and modules spanned.

**Controls.** First the task's size (the patch's changed lines and files). Then, harder, also the
repository's size in code tokens, and for predictors other than size the changed files' size:
reach grows with the repository, and a large repository may cost more to explore whatever the
code's shape.

Spearman correlations; |ρ| within 2/√n is noise.

## Results

All tasks (n = 243 with code fp reads; noise |ρ| < 0.13):

| Predictor | Tokens | Turns | Output | Carried output |
|---|---|---|---|---|
| Changed files' size, beyond task | +0.24 | +0.29 | +0.17 | +0.26 |
| … beyond task, repository size | +0.18 | +0.22 | (+0.12) | +0.21 |
| Reach, beyond task | +0.31 | +0.37 | +0.27 | +0.27 |
| … beyond task, repository and file size | +0.14 | +0.18 | +0.15 | (+0.09) |
| Most dependents, hard controls | −0.16 | −0.14 | (−0.11) | −0.21 |
| Two-way neighbours, hard controls | (+0.01) | (+0.06) | (+0.04) | (−0.05) |
| Cycle, hard controls | (+0.04) | (+0.08) | (+0.07) | (−0.01) |
| Modules or directories spanned | (≤ 0.1 either way) | | | |

By subset, hard controls (bold where beyond noise):

| Predictor → tokens / turns / carried | Python, n = 110 (< 0.19) | Other languages, n = 89 (< 0.21) | mini-swe-agent, n = 44 (< 0.30) |
|---|---|---|---|
| Changed files' size | **+0.30 / +0.36 / +0.29** | +0.08 / +0.13 / +0.19 | +0.10 / +0.14 / +0.13 |
| Reach | +0.09 / +0.18 / +0.02 | +0.15 / +0.11 / +0.09 | +0.19 / +0.22 / +0.09 |
| Most dependents | **−0.22** / −0.17 / **−0.25** | −0.06 / −0.05 / −0.14 | **−0.32 / −0.33 / −0.40** |
| Two-way, cycle | ≈ 0 | ≈ 0 | ≈ 0 (two-way −0.24 to −0.32 on carried output) |

**What holds.**

- **Larger changed files cost more tokens and turns**, beyond the task's size and the
  repository's, strongly in the Python tasks (tokens +0.30, turns +0.36, carried output +0.29)
  and in the same direction, within noise, elsewhere. Note 01 found larger files don't raise
  total *reading*; here they raise *turns* and the output carried in context. A large file costs
  through more round trips, not through more bytes read.
- **Reach** predicts tokens and turns strongly before the repository's size is held (+0.31,
  +0.37) and weakly after (+0.14, +0.18): much of reach's signal is repository size. It stays
  positive in every subset, never beyond noise within one.
- **Files many others depend on are cheaper to change**, against expectation, in Python and in
  mini-swe-agent's runs (−0.22, −0.32), within noise in other languages. One reading: code
  everything uses has a stable, well-trodden interface, and a task in it is more often local.
  It is an observation, not yet advice.
- **Two-way neighbours, cycles, modules spanned** show nothing beyond the controls. On
  wicket, changes spanning modules cost more turns (hop cost, `fp mine loops`); benchmark tasks
  rarely span modules, so this data can't test that.

**Limits.** Observational: task difficulty is controlled only through the patch's size, and the
reference patch is one way to fix the task, not what each agent changed. Repositories differ in
many ways the repository-size control doesn't capture. One task appears in many runs, but
tasks, not runs, are the sample: n is 243, and each subset is around a hundred.

## The functions a task changes

Does it cost more to change a function with more conditionals or exit points? The same runs,
with predictors from the functions the reference patch changes (the innermost function holding
each changed line, at the base commit): cyclomatic complexity (branches), cognitive complexity
(branches weighted by nesting), exit points (returns, `?`, throws), parameters, length in lines,
names it imports; and reasoning tokens as a further outcome, where the source reports them
(23,346 of 27,588 runs). The hard control for a function metric is the changed functions' length
in tokens (plus the task's and repository's size), so a complex function isn't just a long one.

Hard controls, bold where beyond noise:

| Changed functions' … → tokens / turns / carried output | All, n = 243 (< 0.13) | Python, n = 110 (< 0.19) | Other languages, n = 89 (< 0.21) |
|---|---|---|---|
| Branches (cyclomatic) | **+0.18 / +0.17 / +0.16** | +0.11 / +0.11 / +0.03 | **+0.29 / +0.28 / +0.36** |
| Cognitive complexity | +0.11 / +0.12 / +0.08 | +0.08 / +0.08 / −0.04 | +0.12 / +0.16 / +0.17 |
| Exit points | −0.07 / −0.07 / −0.08 | −0.09 / −0.09 / −0.08 | −0.02 / −0.05 / −0.01 |
| Parameters | +0.03 / +0.03 / +0.03 | +0.03 / +0.04 / −0.01 | −0.06 / −0.04 / −0.06 |
| Length (lines, beyond file size) | **+0.18** / +0.10 / **+0.20** | **+0.21** / +0.11 / **+0.24** | +0.15 / +0.15 / **+0.22** |

Reasoning tokens ("does it think more"): in the Python tasks they rose with the changed
functions' length (+0.21) and, within noise, with branches (+0.13) and parameters (+0.14); in
other languages nothing predicted them. Output tokens in Python followed length (+0.25).

- **Branches, not nesting or exits.** A function's branch count predicts tokens and turns
  beyond its length, strongly outside Python and within noise in it. Cognitive complexity,
  which adds nesting weight, mostly measures length: held to length, it is within noise. Exit
  points predict nothing.
- **Long functions cost output and reasoning** (Python), on top of the files' size.

This turns `complex_function` from a health note (cognitive complexity, not shown) into a
reading finding at weak support: functions with many branches for their length (branches in
the repository's top 1%, at least 10, and more branches per line than its median). On wicket it
flags 141 functions (the cognitive rule flagged 145); on microforge 13; on eslint 37.
`complex_test` (tests by cognitive complexity, which is mostly length) is removed, and exit
points, measured for this study only, aren't kept among fp's metrics: neither predicted anything
beyond length.

## What it changes

- `large` (reading, weak): tokens and turns rose with the changed files' size beyond the task's
  and repository's size (SWE-rebench Python, n = 110); not shown in other languages. Its basis
  now says so. A split's case is fewer round trips, not less reading; still a split where the
  parts change separately.
- `wide_reach` (strong, for reading): reach's link to tokens is mostly the repository's size;
  the finding rests on reading, as before.
- `two_way`, `cycle`: no token effect; their support stays with reading (two-way) or not shown
  (cycle).
- Hubs (`hub`, not shown): the negative link to tokens is worth a second look before any advice.
- `complex_function`: now functions with many branches for their length, reading, weak (see
  above).

Reproduce:

```sh
fp mine tokens --runs runs.jsonl --tasks tasks.jsonl --repos CLONES
```

`runs.jsonl` and `tasks.jsonl` come from converting the published runs (fields in
`src/mine/tokens.rs`'s `Run` and `Task`).
