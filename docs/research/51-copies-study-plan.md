# 51: Plan for the study of duplication, dead code and missed copies

*Preregistration, 2026-12-31 (fp-78w.19), for the study fp-78w.12. Written before the study's
exposures were joined to any outcome. Nothing here has been run on study data: there are no
results, and no behaviour, advice or threshold of fp changes. The study itself waits for
fp-2bz.16.*

The questions, in the order they are worked:

1. **Missed copies.** When a change edits a function and leaves a copy of it unedited, is that copy
   fixed later more often than a comparable function that is no copy?
2. **Ordinary later fixes.** Are changes that leave a copy out, add a copy, or add or orphan dead
   code fixed later more often than other changes of the same size?
3. **Agent cost.** Do changes that meet copies or dead code cost an agent more tokens?

All are observational. None can show that removing a copy or dead code would change an outcome.

## What has already been seen

This is not a study of untouched data, and its report says so.

- Ordinary `fixed_later` of the `github-outcomes` projects has been read, against other measures
  ([13](13-every-metric.md), [24](24-comments.md), [44](44-calibration-placebo.md),
  [45](45-test-changes-later-fixes.md), [48](48-calibration-followup.md)). Base rates below come
  from those notes.
- [Note 36](36-change-measures.md) counted the change measures on 100 changes of wicket and 100 of
  thefuck, read every `copies_missed` place, and searched wicket's later commits for the same edit.
  [Note 37](37-advice-on-copies.md) read copy pairs and left-out places of our three repositories.
  Those rows are **development data**: they are excluded from every confirmatory estimate.
- No published note joins a change measure for copies or dead code with a later-fix or cost
  outcome. Whether anyone has looked without publishing is not known.

## Inputs, and what is unknown

| input | state at writing |
|---|---|
| `change_measures` per change (`fp calibrate --dump`, [fields](../reference/json.md#the-rows-of-fp-calibrate---dump)) | the instrument exists. `github-outcomes` 2026-12-19 is older than the measures (note 36, 2026-12-25), so a new dump at pinned commits is needed |
| Project histories | the candidates are the projects of `scripts/github-prs/outcomes`; the HEADs to use, and whether each old base commit can still be fetched, are **unknown** until the freeze |
| Which of them the clone and dead-code measures can read | **unknown** until the pinned build runs; a project with no covered language leaves, and is listed |
| Pull request text and reviews | the `*-text` packages of [datasets](../datasets.md); used for authorship only |
| Members of a clone group that *were* co-edited; dead definitions already present in an edited file; copies removed by a change | **not in the dump**. A research extractor is needed |
| Function-level follow-up of a chosen function across every later commit | **no instrument yet**. `clone_history` follows only pairs a change left out, not comparators, and only over consecutive rows: a change with no code stops it. It is not used for outcomes |
| Agent sessions linked to the commits they produced | **no general instrument** in this repository (`fp mine tokens` reads published runs, `fp mine join` reads no sessions); sessions are private or absent for most projects, availability **unknown** |

The extractor and the follower are written under `scripts/`, with tests on synthetic repositories
(a moved, renamed, split, deleted and deduplicated function; a merge; a code-less commit between
two changes), and are merged before the freeze. They reuse fp's function matching; they do not
change what fp reports.

## Freeze and order of work

1. **Freeze**, committed before any study row is read: fp build commit; each project's HEAD and
   snapshot time `T`; dataset versions and hashes; extractor and follower commit; seeds (20261231
   for matching and bootstrap, 20270101 for readings); and the dump command,
   `fp calibrate --dry-run --window 60 --max-changes N --dump FILE`, with `N` per project the number
   of first-parent commits in the 425 days before `T` (counted with git), so the row cap does not cut
   the exposure period.
2. **Extract exposures blind.** A dump row holds `fixed_later` and `fixed_ever` beside the
   measures, and `clone_history` records what happened later. A script writes a new file keeping
   only `change`, `time`, `values` and `change_measures`; only that file is read. The command's
   own output, which may report outcomes, is saved unread.
3. Count the attrition known from each change and what came before it, match, check balance, work
   out detectable effects, and do reading 1. **The follower is not run on study rows**, and no
   commit after a change is used to say anything about it.
4. Commit those counts, the matched pairs (commit ids and places) and the decisions about which
   tests can run.
5. **Open outcomes**, once. Run the analysis as written, then reading 2.

A change to this plan after step 1 is listed in the report under deviations with what had been seen
when it was made. A change after step 5 is labelled post-outcome and confirms nothing.

## Units, periods and joins

- **Change:** a first-parent commit on the default branch with code, against its first parent, by
  full commit id. A squash merge is one change; a merge commit is one change.
- **Exposure period:** changes that landed in the 365 days ending 60 days before `T`. Where a
  project's history gives less, the shorter span is used and stated.
- **Follow-up:** `H` = 60 days from landing, by commit time, for every change (fp's fallback
  window). Every change in the period has had all of `H`. Sensitivity: 30 and 180 days, the
  latter on the changes old enough. The calibration's own window is not used: it differs between
  projects and is taken from fix delays.
- **Ordinary `fixed_later`:** SZZ as fp does it ([05](05-szz-rework.md)) with `--window 60`: a fix
  within `H` blames lines the change wrote. It **cannot see** a fix made only in a copy the change
  left alone.
- **Fix:** a commit that fp's `mine::git::message` calls a fix (type `fix`, or the keyword rule),
  at the pinned build. Labels are not checked except in reading 2.
- **Joins:** dump row → commit (author, message) by full id; → pull request by merge commit or
  second parent, as `scripts/github-prs/join` does; → agent session where one is recorded. Failure
  to join a pull request only removes the authorship evidence it carries.

### Three populations, never pooled

| name | who | outcome |
|---|---|---|
| **Touching a clone group** | changes with `edited_any_clone_group`. *Missed*: `copies_missed` > 0. *Not missed*: the rest | ordinary `fixed_later` of the change |
| **Late fix in a member left out** | (change, omitted member) for each place in `copies_left_out`, and its matched comparators | a later fix edits that function |
| **Ordinary later fixes** | all code changes, exposed or not by each measure | ordinary `fixed_later` |

A change with `copies_missed` = 0 and `literal_cases_unread` > 0 is *unknown*, not *not missed*: it
is left out of H2 and counted. *Not missed* holds two kinds, told apart by `clone_groups_edited`,
which counts only groups with an edit in a shared part that a copy either lacks or was given too
(`src/change.rs`): at 0 the edit asked nothing of a copy by the measure's rules (for example, it
lies outside the shared part); above 0 with nothing missed, the copies were edited too. A
sensitivity compares *missed* with that second kind alone.

### Late fix in a member left out

- **Exposed:** an omitted member `m` of change `c`, as the measure defines it
  (`src/change.rs`); `copies_left_out` lists every such place. If a member with the same path and
  name is left out again within `H` of an earlier exposure, only the first is kept.
- **Comparators:** up to 3 functions from the same parent snapshot, drawn without replacement
  within a project, with the seed. Each is not edited by `c`, is in **no clone pair or group at all**
  at the parent (the extractor says which), and matches `m` on: language; test or not; where it lies relative to the
  edited function (same file, same directory, elsewhere); token count within a factor of √2;
  number of changes that edited it in the 180 days before `c` (0, 1, 2–3, 4 or more); and whether
  one of them was a fix. Only information from before `c` is used.
- **Outcome:** within `H`, a fix edits the function's tokens anywhere in it, in both arms. The
  follower traces it through moves and renames over every commit. A fix that edits only the shared
  part of `m` is reported too, for description (comparators have no shared part).
- **Removal is a competing event.** A function deleted, or merged into a shared helper, before a
  fix edits it cannot have one. The estimate is the cumulative incidence of a late fix within `H`
  (Aalen–Johansen); removal rates are reported per arm. Sensitivities: removal as censoring, and
  removal counted as the event.
- **Secondary comparator:** a copy whose group no change edited at `c`, matched the same way. It
  separates "a copy is often fixed" from "a copy left out of an edit is fixed". Descriptive only.

### Intended divergence and removing duplication

- The primary analysis keeps every omitted member the measure names, as a user would see it. No
  hand label removes a row from it.
- Fixed exclusions for both arms, by path only and before outcomes: generated files and fp's
  default skipped directories. Test code stays, and is also reported apart.
- Intended divergence is labelled in reading 1. The estimate without it is shown as descriptive,
  with the number removed; readers cannot label comparators, so it is not a like comparison.
- **A change that removes duplication** (a clone pair of the parent is gone because a member was
  deleted, or both now call a shared function) is its own category, found by the extractor and the
  same for every project. It is left out of *missed* and *not missed*, and of the omitted members,
  and its own counts and later-fix rate are reported. It is not evidence of harm or benefit.
  A change that moves or renames copies is not a removal.

## Duplication and dead-code arms

| test | exposed | against |
|---|---|---|
| H1 | omitted member | matched comparators (late fix in the function) |
| H2 | missed | not missed, among changes touching a clone group |
| H3 | `clone_pairs_added` > 0 | changes with none |
| H4 | `dead.added` or `dead.orphaned` count > 0 (high and medium confidence) | changes with none, among those where `dead` is not null |

H2–H4 use ordinary `fixed_later`. `repeats_missed`, `repeats_added`, `became_test_only`, the low
confidence dead counts and similarity or size of the pair are exploratory: reported as such, with
no decision. Dead-code exposure carries the known fault of note 36 (definitions used only by
generated code or a build script count as dead), and `copies_missed` was right in 2 of 9 places
there. Both measures are tested as they are.

## Agent-cost arms

Agent changes and runs only. Outcome: log of total tokens; turns as a description.

| test | exposed | source |
|---|---|---|
| C1 | a function the change edits has a copy at the parent (`edited_any_clone_group`) | |
| C2 | a file the change edits holds dead code at the parent (needs the extractor) | |

- From project histories: a session linked to the change it produced. Nothing here does that for an
  arbitrary project. It needs a linker, written, tested on synthetic data and merged before the
  freeze, over sessions that can be read. Without both, this source is **unavailable**, not null.
- From the `token-study` package ([08](08-tokens.md), read by `fp mine tokens`): 265 public tasks with base commit and
  patch. The exposure is computed by the extractor at the base commit for the reference patch,
  not for what each agent edited. The unit is the task (its mean log tokens over runs, with agent
  configuration held), not the run. No published note joins it with clone or dead-code exposure.
  The two sources are reported apart and not pooled; the confirmatory test uses the source with the
  smaller detectable effect, chosen at step 4.
- A session's tokens include its CI and review work, and its task decides both what it edits and
  what it costs.

### What the clean-versus-messy fixture cannot answer

[Note 35](35-clean-vs-messy-runs.md) has published runs of clean and messy copies of one
app, and [note 40](40-single-degradations.md) has single-degradation trees but no agent runs.
Neither can say:

- anything about later fixes, late propagation or co-change: there is no history;
- what duplication or dead code costs alone: the messy app has five degradations at once, and no
  runs exist on the single ones;
- anything about failure: all 100 large and 100 small runs passed;
- anything beyond one app, one agent and model, and five tasks, three of them picked for a rule
  held in four copies;
- what detected copies cost: fp's detector misses two of the three planted rules as function
  copies ([46](46-duplication-trace.md));
- whether a cleaner tree makes *later* changes cheaper: every run starts from the same state.

It is used for none of the tests.

## Size controls, and agent against human

- H2–H4: Mantel–Haenszel risk difference and ratio within project × quartile of `patch_lines`
  (quartiles within project). Sensitivity: add quartile of code files and modules changed; for H2
  also, in the sensitivity against co-edited changes, `clone_groups_edited` (1, 2–3, 4 or more),
  since more groups give more chances to miss one.
- H1: matching holds function size and history; the change is the same for both arms. Report the
  estimate also by change-size quartile.
- C1, C2: regression of log tokens on exposure with log `patch_lines`, log files changed, project
  and, for public runs, configuration.
- **Authorship** follows the rules of `scripts/github-prs/join` (trailers, commit and pull request
  authors, branch names, body). Dependency and release bots are a third group, reported as counts
  only. *Human* means no agent marker was found, and may include unmarked agent work. Agent and
  human estimates are always separate. No test compares them.
- Fix changes: H1–H3 are also reported without changes that are themselves fixes.

## Attrition

Report, per project and arm, the count at each step, in this order.

- **Before outcomes (step 3):** first-parent commits in the period; without code; dump failed or
  over the file cap; `change_measures` null; `dead` null (H4, C2); unread literal cases (H2); bot;
  authorship; pull request not joined; no comparator found.
- **Only once outcomes are open (step 5),** because they need commits after the change: omitted
  member or comparator not followable; removed before a fix; follow-up incomplete.

Exposed members without a comparator are compared with the matched ones on size and history. A Git
failure stops the run; it is never counted as "no fix". Missing exposure or outcome is never set to
zero.

## Balance and detectable effects, before outcomes

- **Balance** (H1): standardized mean differences of the matched variables below 0.1. If one is
  not, the calipers may be tightened once, before outcomes, and the change reported.
- **Counts:** exposed rows, comparators, changes, and the sizes of the clusters, per project and
  authorship, all from the blinded file.
- **Detectable difference.** For exposed count `n1`, comparison count `n0`, base rate `p0`, design
  effect `D`, the smallest `d` with
  `d >= (z(1 - 0.05/20) + z(0.80)) * sqrt(D * (p0(1-p0)/n0 + p1(1-p1)/n1))`, `p1 = p0 + d`.
  The first z is two-sided at 0.05/10, the strictest step of the family below. No base rate is
  known for this window and these arms (notes 44 and 45 use each project's own window and cover only
  some candidates), and none is taken from study rows: `d` is tabulated at `p0` = 0.02, 0.10 and
  0.20, and **the gate below uses `p0` = 0.10 for H1 and 0.20 for H2–H4**. For C1 and C2 use the published spread of log tokens of the
  source, or 1.0 where none is, on the log scale. `D = 1 + (m - 1) * rho` with `m` the mean rows
  per change, for `rho` of 0, 0.05 and 0.2.

Illustration of the formula only (three comparators per exposed row; percentage points, `D` = 1 /
`D` = 2):

| exposed rows | `p0` = 0.02 | `p0` = 0.10 | `p0` = 0.20 |
|---:|---:|---:|---:|
| 50 | 22.6 / 35.9 | 26.4 / 38.6 | 28.4 / 39.6 |
| 200 | 8.0 / 13.6 | 11.5 / 17.5 | 13.6 / 19.7 |
| 1,000 | 2.6 / 4.1 | 4.5 / 6.7 | 5.7 / 8.3 |

For scale only: note 36 saw `copies_missed` in 5 of 94 and 2 of 89 changes. At such a rate, and
with precision as low as it was there, a small effect will not be detectable. If a share `q` of
omitted members really are missed copies (reading 1), a measured difference `d` corresponds to
about `d / q` among the real ones, assuming the others behave like comparators; report both.

**Gate, fixed now.** A test is run as confirmatory only if, at `D` for `rho` = 0.05, its detectable
difference is at most 5 points (H1), 10 points (H2–H4) or 20% in tokens (C1, C2). Otherwise it is
reported as *underpowered*, with its estimate and interval, and no claim either way.

## Intervals and the family of tests

- **Family, ten tests:** H1, H2, H3, H4 for agent changes; the same four for human changes; C1 and
  C2 for agents. Holm's method at two-sided 0.05 over all ten. A test that is unavailable or
  underpowered still counts in the ten: the family does not shrink.
- **Primary scale:** risk difference (log-token ratio for C1, C2), pooled over projects with
  Mantel–Haenszel weights (H1: the difference of the cumulative incidences, each comparator
  weighted by one over the number in its set, projects weighted by matched sets); each project is
  shown too, and each leave-one-project-out estimate.
- **95% intervals** from a bootstrap that resamples clusters within project, 10,000 draws, the
  seed above, with whole matched sets kept together. The cluster is the set of changes linked by
  sharing an edited or omitted function (same path and name) (so a repeatedly edited copy is one cluster). Sensitivity:
  resample calendar weeks. The test's p-value is from the same draws. With fewer than 10 clusters
  in an arm, no interval is claimed.
- Exploratory comparisons carry intervals and no p-values or "significant".
- A confirmatory association is claimed only if it passes Holm, keeps its sign in every
  leave-one-project-out estimate, and at least two projects contribute 30 or more exposed rows.
  A null is published the same way, with the detectable difference beside it.

## Reading the hits

Two readings, by the rule of [`37-reading/rule.txt`](37-reading/rule.txt); can't tell counts as
wrong. One reader, and a second, blind to the first, on at least 10 of each; agreement is
reported, and the models or people named by kind.

**Reading 1, before outcomes: is a hit a missed copy?** At least 30 omitted members, drawn with
the seed, spread over projects and agent and human changes (at most 2 per clone group, 1 per
change). The reader sees the edit and the copy as it stood, not later history, similarity or
size. The question: would someone who knows the code want, or have to decide, this edit in the copy
too? Labels: *should have been edited*; *meant to differ*; *not copies*; *can't tell*. Report the
counts, the share right (all but the first are wrong) with a Wilson interval, and the causes.
Decide the question's wording now, as here: note 37 found how easily a reader slides into "do
these look alike".

**Reading 2, after outcomes: is a late fix the missed edit?** At least 30 late fixes: those in
omitted members and those in comparators, mixed, with the arm, the change and the measure not
shown (the reader may still infer the arm, since only an omitted member resembles the other
function: the reading is not blind to it),
beside the earlier edit of the other function (for a comparator, that of its set). Labels: *the
fix carries over the earlier edit*; *a fix of something else*; *not a fix*; *can't tell*. It
checks the fix labels and says how many late fixes are late propagation. It does not change the
primary estimate.

With fewer than 30 available, read all, give counts and claim no precision. A reader that wrote
fp's measure is said to have.

## Report

The note gives every test of the family, run or not; attrition and balance; both readings;
sensitivities; deviations; and a reproduction command with hashes. Row files that carry project
code or private sessions stay unpublished, and the note says which figures a stranger cannot
reproduce. Whatever the result, a change of fp's advice or thresholds is a separate decision.
