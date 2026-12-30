# From an overview to a review

In this tutorial you will inspect a public Python project, plan a change, and review a
small staged change. Install fp first using the [README](../../README.md#install).
The example uses Click at a fixed commit; use a disposable clone, not your work.

```sh
git clone https://github.com/pallets/click.git dev-docs3-click
cd dev-docs3-click
git checkout fb0a8e1a6283e5267478120a6cc0a01909fff3b0
unset MF_URL
```

The clone's transfer messages are omitted; checkout ends with `HEAD is now at fb0a8e1a
Organize tests 1 (#3942)`. Unsetting `MF_URL` avoids a forge activity lookup for this example.

## Look at the overview

```sh
fp --no-agents --top 1
```

The first lines of the output below are from that commit; `...` marks omitted output.
The directory name in the first line comes from the clone's name.

```text
dev-docs3-click: 145 files (python 145), 3460 commits

Needs attention
  examples/imagepipe
    spread   Module examples/imagepipe changed together with examples/aliases in 8 of its 11 commits [observed]
             → merge them, or move what they share into a module of its own with an explicit contract, so a change stays in one
    spread   Module examples/imagepipe changed together with examples/repo in 8 of its 11 commits [observed]
             → merge them, or move what they share into a module of its own with an explicit contract, so a change stays in one
  … 30 more files (--top N to see more, --json for all)

Overall
  code 54k tokens, tests 112k (67%, 0% inline in code files)
...
```

Each finding states a measurement, its evidence label, and a suggested action. It is a
starting point for reading, not a command to restructure the project. The
[findings reference](../reference/findings.md) explains the labels and kinds.

## Plan a change

Suppose the change will touch `src/click/core.py`. The following output is from a fresh clone
without local agent records; existing records for the repository can add activity lines:

```sh
fp plan src/click/core.py
```

```text
src/click/core.py  CONSIDER REFACTORING FIRST
  act on    3 configuration gates: a change must hold under each
  cost      changes here took more turns and tokens (large +0.28, research)
  turns     changes like this cost about +4.9 turns (±2.1), most of it later fixes; a ranking, not a forecast
  unvouched fp's research on swallowed_errors and paired_state measured no python code, and this repository isn't calibrated for them: run fp calibrate before trusting a clean result here
  test      tests/unit/test_shell_completion/test_FishComplete.py

more      fp plan FILE --where (the lines behind each reason), --all (the notes in full, weaker partners), --why
          (every finding and its evidence); fp show FILE (dependencies, dependents, functions)
```

The estimated turns rank work rather than forecast its duration. The unvouched line
says why a clean result would need care; see [calibration](../how-to/calibrate-on-your-history.md).

## Stage and review a change

Append a harmless comment, then stage it:

```sh
printf '\n# Example change for fp review.\n' >> src/click/core.py
git add src/click/core.py
fp review --staged
```

```text
fp review: COMMIT AS IS  (1 code file changed)
not vouched for
  src/click/core.py  fp's research on swallowed_errors, complex_function and paired_state measured no python code, and this repository isn't calibrated for them: run fp calibrate before trusting a clean result here
```

The verdict is advice, not an all-clear. Discard this example with `git reset` and
`git checkout -- src/click/core.py` in the disposable clone. For command details and
other options, see the [command reference](../reference/commands.md).
