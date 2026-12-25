# Research commands and datasets

The mining commands (`fp mine`, `fp report`) read any repository and any agent transcripts. The pinned datasets, mf packages and Beads parts hold only on footprint's own setup.

## Checking the metrics against real changes

```sh
fp mine git REPO > commits.jsonl        # what each commit changed
fp mine join REPO --sample 100 > repo.jsonl   # edited files, metrics from before
fp mine report a.jsonl b.jsonl c.jsonl  # which metrics predict spread beyond size
fp mine sessions TRANSCRIPTS > events.jsonl   # what agents read and edited
fp mine sessions --harness pi ~/.pi/agent/sessions > events.jsonl   # pi's own sessions
fp mine sessions --into-db TRANSCRIPTS        # the same, into the database
fp mine sessions --harness pi --into-db --source box RUNS/*/state/pi/sessions   # each session once, however many copies ([data-loop.md](data-loop.md))
fp activity export --repo . --name NAME -o DIR   # a per-file summary of agents' work, counts only, for boxes with no database
fp mine trajectories --format openhands --repos CLONES --instances INSTANCES.jsonl \
    --checkout-alias /testbed --checkout-alias /repo \
    --into-db swe-gym TRAJECTORIES.jsonl      # published benchmark runs (SWE-bench's paths)
fp mine reads CLONES/owner__repo              # does fp's reading list hold what tasks read
fp mine shell-eval --tasks TASKS.jsonl --repos CLONES --checkout-alias /testbed TRAJS/*
                                              # is fp reading shell commands right
fp mine tokens --runs RUNS.jsonl --tasks TASKS.jsonl --repos CLONES   # do metrics predict tokens per task
fp mine waste REPO --bugs BUGS.json [--costs]   # changes redone: CI failures, send-backs, later fixes;
                                              # --costs: the agent tokens and calls each change's branch took
fp mine outcomes REPO --issues ISSUES.json [--since DATE]
                                              # one JSON line per branch that reached main: its issue,
                                              # what agents spent on it by model, how it went (merge-queue
                                              # drops, breaking main within 7 days, claim-to-merge time,
                                              # fp's metrics at its base; --into-db keeps them in the
                                              # db's `outcomes` table, replaced per --since/--until)
```

`fp report models [--lane NAME] [--min-beads N] [--json]` compares models per area from the outcomes
ledger (`fp mine outcomes --into-db`'s table, or `--rows FILE` of its JSON lines). A bead's area is
its files' package or top directory (one in several counts in each); its model is the one with most
tokens in its row, else its `model:*` label. Per area and model: beads, first-pass rate, mean
changes rounds and CI failures, escalated / main-broken / reverted rates, and median tokens, each
rate with its 95% Wilson interval. Models are compared only within an area, and a difference is
called only when each has at least `--min-beads` and their first-pass intervals don't overlap;
an area without two such models says "not enough beads". Each area also says how many of its beads
carry `assigned:split` (the experiment's split rule) rather than being chosen. Quota isn't in the
ledger, so tokens stand in for it.

`fp mine sessions` reads Claude Code transcripts by default, and pi's version 3 sessions with
`--harness pi` (`~/.pi/agent/sessions/<cwd>/<session>.jsonl`, or a wicket run's
`runs/<run>/state/pi/sessions/`): each response's provider-qualified model
(`opencode-go/deepseek-v4.1-flash`) and usage (with the provider-reported cost when there is one),
and what its tools read, edited, searched and ran, in the same records.

`fp mine shell-eval` scores how fp reads agents' shell commands against bash-only agents'
published runs: classified reads checked against what each command printed, reads missed,
and edits against the run's final patch, with the commonest misses by command shape
(`scripts/shell-eval/fetch` gets runs; results in `docs/research/06-shell-classifier.md`).

The external datasets these commands read are kept as pinned mf packages on footprint's forge;
[datasets.md](datasets.md) lists them and `scripts/datasets/get` fetches one.

`fp mine report` gives each metric's correlation with file size, the pairs of
metrics that are near-duplicates, and its correlation with how many other code
files the change edited, raw and with the change's and the file's size
controlled. That last column is the signal beyond size; the `failed` column
correlates the metric with each file's failed edits from the activity database
(`--db`, or the usual one if it exists), with the file's lines controlled. Pass
`--repo ROOT` (once per report file; one applies to all) to scope those counts to
a repository, or name each report file after its repository directory.
