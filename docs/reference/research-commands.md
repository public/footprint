# Research commands

The mining commands (`fp mine`, `fp report`) read any repository and any agent transcripts. The
pinned datasets are kept on footprint's own forge and can't be downloaded from outside it.

## Checking the metrics against real changes

```sh
fp mine git REPO > commits.jsonl        # what each commit changed
fp mine join REPO --sample 100 > repo.jsonl   # edited files, metrics from before
fp mine report a.jsonl b.jsonl c.jsonl  # which metrics predict spread beyond size
fp mine sessions TRANSCRIPTS > events.jsonl   # what agents read and edited
fp mine sessions --harness pi ~/.pi/agent/sessions > events.jsonl   # pi's own sessions
fp mine sessions --into-db TRANSCRIPTS        # the same, into the database
fp mine sessions --harness pi --into-db --source box RUNS/*/state/pi/sessions   # each session once, however many copies
fp activity export --repo . --name NAME -o DIR   # a per-file summary of agents' work, counts only, for boxes with no database
fp mine trajectories --format openhands --repos CLONES --instances INSTANCES.jsonl \
    --checkout-alias /testbed --checkout-alias /repo \
    --into-db swe-gym TRAJECTORIES.jsonl      # published benchmark runs (SWE-bench's paths)
fp mine reads CLONES/owner__repo              # does fp's reading list hold what tasks read
fp mine shell-eval --tasks TASKS.jsonl --repos CLONES --checkout-alias /testbed TRAJS/*
                                              # is fp reading shell commands right
fp mine tokens --runs RUNS.jsonl --tasks TASKS.jsonl --repos CLONES   # do metrics predict tokens per task
fp mine waste REPO --bugs BUGS.json [--costs]   # changes redone: failed-on-code CI runs, send-backs, later fixes;
                                              # --costs: the agent tokens and calls each change's branch took
fp mine outcomes REPO --issues ISSUES.json [--since DATE]
                                              # one JSON line per branch that reached main: its issue,
                                              # what agents spent on it by model, how it went (failures on
                                              # the code vs box-ended CI runs, merge-queue drops, breaking
                                              # main within 7 days, claim-to-merge time, fp's metrics at its
                                              # base; --into-db keeps them in the db's `outcomes` table,
                                              # replaced per --since/--until)
```

## Options of the mining commands

The options below change what a run counts; each is for the command named. Every option's
one-line help is in `fp mine COMMAND --help`.

- **`--max-files N`** (`mine git`, `join`, `szz`; 50): a commit that changes more files than this is
  a sweeping change (a reformat, an import, a mass rename). `git` still prints it, marked skipped
  (`too many files`); `join` doesn't sample it and `szz` doesn't take it as a fix.
- **`--include-bots`** (`mine join`; off): sample commits by bots too. A bot is an author whose
  address looks like one (`dependabot[bot]@…`, `renovate-bot@…`); by default their commits are
  skipped.
- **`--szz FILE`** (`mine join`): mark each row with whether a later fix blamed it, from the output
  of `fp mine szz` on the same repository. **`--rework-days N`** (7) is how soon a fix must follow
  the change to count as its rework; changes made less than N days before the repository's
  newest commit are left unmarked, as a fix may yet come. **`--all-candidates`** counts every commit a fix blames, not only the most recent
  one per file.
- **`--min-changes N`** (`mine waste`; 3): a file is ranked in the per-file table, and
  counted in the per-file correlations of fp's metrics with the outcomes, only with at least this many
  changes: a higher number changes those figures and the number of files they rest on.
- **`--ci-notes REF`**, **`--reviews REF`**, **`--review-notes REF`**, **`--audit REF`**
  (`mine waste`; defaults `refs/notes/ci`, `refs/mf/reviews`, `refs/notes/review`, `refs/mf/audit`,
  microforge's): where the forge keeps what `waste` reads: CI results as notes on commits,
  reviews (one ref each, with their threads), the older review notes (read only when there are no
  reviews), and the log of merges
  (`audit.jsonl` in the audit ref, also read for queue drops and breakages of main; `waste` fails
  without it, and `--reviews` is a prefix: one ref per review beneath it). Fetch them into your clone first, then name another ref only
  if your forge keeps them elsewhere.
- **`--no-metrics`** (`mine outcomes`): leave fp's metrics at each branch's base out: `base_metrics` and
  `base_files` are left empty (`no_base_metrics` says so) and the other fields are the same. They
  measure the repository once for each commit main was at before a merge, which takes a while.
- **`fp activity export`** also takes **`-o`/`--output DIR`** (required), the directory that gets
  `activity.json` and `activity.manifest.json` (nothing is written when there was no activity), and
  **`--today YYYY-MM-DD`**, the day the window ends before (default: today, UTC): the summary covers
  the `--days` (90) days up to yesterday, so a rerun with the same `--today` gives the same window.
  See [activity summaries](activity.md) for the format, publishing and reading rules.

**CI counts and minutes** (`mine waste`, `mine outcomes`). A failed CI run (`fail`) counts as
failed on the code unless every failed job of it ended because its box ended without a status (out
of memory, stopped, or its timeout: from the job's `cause`, or when an older note has no cause,
from a summary beginning `its box ended without a status`; the run's `cause.kind` only when it
has no jobs). Such a run is counted apart as `ci_box_ended_runs`/`ci_box_ended_minutes` (with
`ci_box_ended_untimed_runs`), blamed on no file, and not part of `first_pass`, the priors or the
`ci_failed` outcome (nor of the regressions using it), like CI errors (`ci_error_runs`,
`ci_error_minutes`, `ci_error_untimed_runs`); whether a box-ended run was the code's fault (a hang,
too much memory) is unknown. Minutes come only from a run's `ran_s` (the time CI ran, not the queue
wait in `duration_s`), saved as `ci_failed_minutes`, `ci_error_minutes` and
`ci_box_ended_minutes`; a run without `ran_s` still counts in its runs and untimed count
(`ci_failed_untimed_runs`, `ci_error_untimed_runs`, `ci_box_ended_untimed_runs`), but its minutes
are left out, and a change with no timed run in a category has `null` minutes, never `duration_s`
or 0. The nine fields are in each `mine waste` change, `WasteReport` totals and each `mine
outcomes` row; `FileWaste` has `ci_failed`, its `ci_failed_minutes` and `ci_failed_untimed` (its
failed changes with an untimed run). The `outcomes` table has no `ci_*` columns: the fields are in
each row's JSON, and rows written by an earlier version of fp keep their old `ci_failed_runs` and
`first_pass` (old meaning) until `fp mine outcomes --into-db` runs again over their window. Each
minutes field covers only the runs of its category that have a `ran_s`: when a category has both
timed and untimed runs, its minutes are the timed runs' alone and its untimed count says how many
runs were left out. `fp report models` does not read the minutes and shows a missing count as
unknown, not 0.

`fp report models [--lane NAME] [--min-beads N] [--json]` compares models per area from the outcomes
ledger (`fp mine outcomes --into-db`'s table, or `--rows FILE` of its JSON lines; a row written
by an earlier version of fp still reads, with its old `ci_failed_runs` and `first_pass` meaning
until rewritten by `--into-db`, and fields it lacks are unknown rather than 0). A bead's area is
its files' package or top directory (one in several counts in each); its model is the one with most
tokens in its row, else its `model:*` label. Per area and model: beads, first-pass rate, mean
changes rounds and CI failures, escalated / main-broken / reverted rates, and median tokens, each
rate with its 95% Wilson interval. A group's mean or rate is shown as unknown (`null` in `--json`)
when any of its rows lacks that count or flag; a missing value is never counted as 0. Models are
compared only within an area, and a difference is called only when each has at least
`--min-beads` and their first-pass intervals don't overlap;
an area without two such models says "not enough beads". Each area also says how many of its beads
carry the label `assigned:split` (given to them by a split rule) rather than being chosen. Quota
isn't in the ledger, so tokens stand in for it.

`fp mine sessions` reads Claude Code transcripts by default, and pi's version 3 sessions with
`--harness pi` (`~/.pi/agent/sessions/<cwd>/<session>.jsonl`): each response's provider-qualified
model (`opencode-go/deepseek-v4.1-flash`) and usage (with the provider-reported cost when there is
one), and what its tools read, edited, searched and ran, in the same records.

`fp mine shell-eval` scores how fp reads agents' shell commands against bash-only agents'
published runs: classified reads checked against what each command printed, reads missed,
and edits against the run's final patch, with the commonest misses by command shape
(`scripts/shell-eval/fetch` gets runs; results in `docs/research/06-shell-classifier.md`).

`fp mine report` gives each metric's correlation with file size, the pairs of
metrics that are near-duplicates, and its correlation with how many other code
files the change edited, raw and with the change's and the file's size
controlled. That last column is the signal beyond size; the `failed` column
correlates the metric with each file's failed edits from the activity database
(`--db`, or the usual one if it exists), with the file's lines controlled. Pass
`--repo ROOT` (once per report file; one applies to all) to scope those counts to
a repository, or name each report file after its repository directory.
