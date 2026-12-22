# 29: Agent motifs: which working patterns go with failure, and on which code (design)

*Design note, 2026-12-22. No measurements yet. It proposes a study, says which data and which
parts of fp it builds on, and where LLMs and learned models help and where they don't. For
review before it becomes beads.*

**Question (Alex).** Agents fall into habits: search, read, search again, an edit that fails
to apply, a test loop. Which of these go with a task failing, or costing more, once the task's
difficulty is allowed for? Do they happen more on some kinds of code? And can a run that has
started on a failing pattern be spotted early enough to help?

## What exists, and what it lacks

Four open tools mine agent transcripts for "skills", and all four were read as code:

- **agent-procedural-skill-miner** counts runs of 2–4 consecutive tool names in successful runs
  only. Failed runs are never looked at.
- **skill-optimizer** runs keyword regexes over user messages and counts tool names.
- **skillers** has an LLM name themes from 20 sampled sessions, ranked by frequency, recency
  and spread.
- **skill-extractor** has the `claude` CLI propose skills, rated partly on a guessed outcome:
  the tool-error rate and praise or complaint in the user's next message.

None tests whether a pattern goes with success or failure.

Three papers come closer:

- **Bouzenia and Pradel, arXiv 2506.18824.** 120 runs of three agents. Each step is hand-labelled
  into one of 8 roles, taking one annotator five months. Frequent 4-step patterns are compared
  between passing and failing runs, with no significance test, no control for task difficulty
  or run length, and no correction for testing many patterns. Main finding: failing runs are
  longer and use more tokens.
- **PASTE, arXiv 2603.18897.** Mines tool sequences with PrefixSpan to start the next call
  early. Its patterns are measured against speed only (task time down about half). It gives
  two useful rates: 55% of successful edits are followed by a test run, and 38% of greps by an
  edit.
- **AgentTrails, arXiv 2607.18816.** Links steps into dependency graphs by the paths and
  identifiers they share. A prototype on two traces, with no results.

None of them looks at the code the agent was working on. That is what fp can add.

fp already has some of the parts:

- `fp mine shell` reads shell commands as reads, searches and edits, with files and line
  ranges.
- `fp mine loops` splits a run into finding its way around (before the first edit), editing,
  and fix loops: after an edit a check fails, and the files edited until a check passes are
  fixed again.
- `fp mine openhands`, `reads` and `tokens` read the SWE-Gym and SWE-rebench runs.
- fp's decision model (docs/decision-model.md) gives each finding a support label from
  outcomes. Motifs that hold would enter the same table.

## Data

- **`swe-rebench-trajectories`** (27,348 runs). Every tool call, token totals, and pass or
  fail. 221 tasks: each Python task attempted by 36 model and harness configurations and each
  multilingual one by 16, mostly 5 runs each (about 124 runs per task). So passing and failing
  runs of the *same task* can be compared. That comparison is what removes task
  difficulty.
- **`swe-gym-openhands`** (2,251 OpenHands runs, every read and edit). A second harness, to
  check that motifs found on the first one hold on it.
- **`mini-swe-agent-verified`** (240 runs). Per-turn tokens, for cost per step.
- **wicket's own transcripts.** Real work with tokens and timestamps, but no test-based outcome.
  The outcome there is whether the change was fixed later, or an LLM judge's verdict (biased; a
  secondary source only).

## The study

### 1. Label each step: rules first, an LLM for the rest

A step is labelled with three parts: what it does, what it acts on, and how it ended.

- **Role:** read, search, list, edit, write, run tests, build, run other, plan, guess.
- **Target, relative to earlier steps:** the same file as the last step, a file seen before, a
  new file, a test file, outside the repository.
- **Result:** succeeded, errored, empty search, edit did not apply, tests failed, tests passed.

`Edit(src/x.rs)` failing right after `Read(src/x.rs)` becomes `edit·same·failed`, which reads
the same across harnesses and repositories.

Known tools are labelled by rule, and so are shell commands `fp mine shell` already reads.
**An LLM labels the rest:** shell commands the rules don't know, and the agent's reasoning
(planning, guessing a cause, checking). Three conditions:

- **Once per distinct text.** Each distinct command or thought pattern is labelled once and
  cached. Commands repeat heavily, so a cheap model is enough.
- **Validated first.** About 300 steps are hand-labelled, and the LLM's agreement with them is
  reported before its labels are used.
- **Blind to the outcome.** The LLM never sees whether the run passed.

An LLM also labels *stretches* of steps by intent: locating the bug, reproducing it, fixing
it, going in circles. This is validated the same way. `fp mine loops`' phases are the
rule-based baseline it has to beat.

### 2. Link steps by what they share

Steps that touch the same file are linked into a chain per file. "Read A, grep, read B, edit A"
holds the chain `read → edit` on A, whatever happened in between. This is AgentTrails' idea,
done with exact path matches only. It deals with most of the "A then B is the same as B then
A" problem without general graph matching, which is expensive.

### 3. Find candidate motifs three ways

- **Gapped sequence mining.** PrefixSpan over the step labels, in the whole run and per file
  chain: length up to 5, a maximum gap, support counted over *tasks* rather than runs (so one
  looping run can't make a pattern common). Order-free windows too, such as "three searches and
  no read".
- **A predictive model.** Gradient-boosted trees predict a run's failure from motif counts,
  step-kind counts and run length. Feature attributions show which motifs carry the
  prediction. Cross-validation holds out whole tasks *and* whole model configurations, or the
  model learns which models are good instead of which habits are.
- **Unnamed phases.** A hidden-state sequence model (an HMM or similar) over the step labels
  finds recurring states nobody named, for example a "stuck" state of search, read and failed
  edit. Each state found becomes a motif to test.

The model and the HMM only *propose* motifs. Step 4 decides.

### 4. Confirm: same task, length controlled, many tests corrected

For each candidate motif:

- **Same task.** Conditional logistic regression of pass on "run contains the motif", stratified
  by task, with run length (and its square) as covariates. Mantel-Haenszel over task strata as
  a check. Longer runs contain more of every pattern and fail more often, so without the length
  control everything looks like a failure motif.
- **Cost.** For tokens and turns: the motif's effect within task, among passing runs only, so
  cost isn't confounded with failure.
- **Many tests.** Benjamini-Hochberg over all candidates.
- **Held out.** Confirmed on tasks held back from discovery, then on SWE-Gym's OpenHands runs.
  A motif that holds on one harness only is reported as that harness's.

### 5. Join motifs to the code

For each motif occurrence, fp measures the files its steps touched at the task's base commit,
with the clones in ~/src/third-party and ~/src/third-party/corpora/token-study. The question
becomes whether a motif is a habit, or a symptom of particular code. For example, are search
loops concentrated in complex, poorly documented or widely depended-on files, beyond their size?
This is fp's contribution. It also gives a check on fp's own metrics: a metric that predicts
later fixes should also predict where agents get stuck.

### 6. Explain, and advise

An LLM names each confirmed motif, picks typical examples and drafts the advice text, after the
statistics have decided. A person reviews it. Advice follows fp's existing form: short and
concrete, with its support label.

## Early warning (second stage)

The same motifs, used during a run. A model that sees only a run's first k steps (k = 10, 20,
40) predicts failure. It is judged on held-out tasks by how early it reaches a useful precision,
and checked for calibration. If it is good enough, wicket could nudge an agent once a failing
motif starts, for example "you have searched 6 times without reading; read X". fp-k19's
interactive guidance is the delivery route.

The final evidence is an experiment, not a correlation: give the advice or the nudge to some
wicket agents and not others, and compare outcomes and cost.

## Risks

- **Labels absorbing the outcome.** The LLM labeller is blind to pass or fail, and the hand
  labels used to validate it are made blind too.
- **Models confounding.** A motif can predict failure because weaker models produce it. The
  same-task comparison doesn't remove this, because the model varies within a task. So model
  configuration is a stratum or a covariate, and motifs are reported within model as well.
- **Benchmarks are not real work.** SWE-rebench tasks are single issues with tests. wicket's
  transcripts are the check on whether a motif matters in real work.
- **Cost.** LLM labelling of distinct commands and thoughts: estimate it on a 1% sample before
  running it all. Everything else runs locally.

## Proposed beads

1. **Step labelling.** Rules plus an LLM labeller with its cache, the 300-step hand-labelled
   set, and the agreement report. Over SWE-rebench, SWE-Gym and wicket transcripts.
2. **Motif discovery and confirmation** (steps 2–4) as a script under scripts/, results pinned
   as a package. A research note with the confirmed motifs, within task and within model.
3. **Motifs against code** (step 5), using fp's metrics at each task's base commit.
4. **Early warning** (second stage), once 2 has confirmed motifs.
5. **The experiment in wicket,** once 2 or 4 gives advice worth testing.
