# Compare models: repeat fp's agent tests with another model

fp's guidance rests on measurements of what agents do: where they read, how much of it is
near the change, which neighbours they open, what spreading a change costs. Those were
measured mostly on Claude Opus 5.5 (Claude Code sessions) and GPT-4o (published OpenHands
runs). This page repeats the same measurements with any model (Sonnet, Haiku, DeepSeek, a
local model) on the same tasks, through the same harness, so differences come from the
model.

## What you need

- `fp` (this repository, built and on `PATH`), `git`, Python 3, and Claude Code (`claude`).
- An API key for the model, in the environment. The runner uses Claude Code's `--bare`
  mode, which authenticates with `ANTHROPIC_API_KEY` only (and talks to
  `ANTHROPIC_BASE_URL` when set), skips your hooks, memory and `CLAUDE.md`, and so neither
  reads nor writes your own sessions' data.
- Disk for the task repositories (about 2 GB for SWE-Gym's 11) and time: a task takes a few
  minutes; 20 tasks per repository over 11 repositories is a few hours per model.

The runner lets the model read, search and edit only. Pass `--allow-run` to let it run code
(tests, builds): do that only in a sandbox (a container, a VM or a wicket box), never on a
machine you care about, since the model runs whatever it decides to.

## 1. Fetch the tasks (once)

```sh
scripts/compare-models/fetch-tasks ~/fp-models/tasks.jsonl
```

2,438 SWE-Gym tasks over 11 Python repositories: each with its repository, base commit,
problem statement and reference patch (the fix, used to tell what a change touched,
independently of what the model did).

## 2. Run a model

```sh
# Claude models, with an Anthropic API key
ANTHROPIC_API_KEY=… scripts/compare-models/run --model sonnet \
    --tasks ~/fp-models/tasks.jsonl --repos ~/fp-models/repos --out ~/fp-models

# Another Anthropic-compatible endpoint: DeepSeek (check its docs for the current URL)
ANTHROPIC_BASE_URL=https://api.deepseek.com/anthropic ANTHROPIC_API_KEY=… \
    scripts/compare-models/run --model deepseek-chat --label deepseek \
    --tasks ~/fp-models/tasks.jsonl --repos ~/fp-models/repos --out ~/fp-models
```

Every model gets the same tasks: `--per-repo N` (20 by default) picks them by a hash of the
task id, and `--repo owner/name` (repeatable) narrows to some repositories. Repositories are
cloned into `--repos` on first use. Each task runs in its own worktree at the task's base
commit; its session stream goes to `OUT/transcripts/LABEL/`, its records into `OUT/LABEL.db`.
A run that stops resumes where it left off. `--dry-run` prints the tasks without running.

Models that only speak the OpenAI API need a proxy that offers the Anthropic one (LiteLLM
does), or OpenHands: `fp mine trajectories --format openhands --repos DIR --checkout-alias /testbed FILES…` reads
its trajectories.

## 3. Measure

Run each command on each model's database (`R` is the repositories directory):

```sh
DB=~/fp-models/sonnet.db; R=~/fp-models/repos
fp mine reads   $R/* --db $DB        # where reads fall; how fp's reading list ranks them
fp mine context $R/* --db $DB --ranged-only --gold ~/fp-models/tasks.jsonl
                                     # reading around the reference change, and file size
fp mine loops   $R/* --db $DB        # turns: orientation, fix loops, spreading across modules
```

Existing data, by model: `fp db export --model PATTERN` writes one model's sessions, and
`fp db import --db NEW.db` loads them into a database of their own, for example your own
Claude Code sessions (`--model sonnet`) or published runs (`--model gpt-4o`).

## 4. Compare

The numbers fp's findings rest on, per model:

| Measurement | Command, line | Backs |
|---|---|---|
| Share of code reads on the dependency list, and lift over random | `reads`: median per task | `wide_reach` |
| Two-way neighbours' read rate against one-way dependencies | `reads`: `relation` rates | `two_way` |
| Fixed rule's precision at 5 against `fp show` order | `reads`: orderings | (navigation, research) |
| Share of lines read before the first edit in the changed functions, the rest of the file, other files | `context`: where read lines fell | `unfocused_reads` |
| Total, rest-of-file and other-file reading against file size, beyond target size | `context`: beyond target size | `large` (a split moves reading unless the total grows) |
| Turns and later reading against modules edited, beyond files and edits | `loops`: spreading a change (needs `--allow-run` for checks) | `co_change`, `module_co_change` |

A correlation inside ±2/√n (n tasks) is noise; compare signs and sizes across models, not
single values. A model that reads whole files (`cat`, whole-file views) shows little of the
file-size effect in ranged reads only; report how much of its reading was ranged
(`context` counts placed and unplaced reads).

Record what you find in a research note (`docs/research/NN-*.md`) with the model, its
version, the date and the task sample, and update the support of the findings in
`src/overview/model.rs` and the table in findings.md if a result changes.
