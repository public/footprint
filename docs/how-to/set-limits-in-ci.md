# Set limits in CI

Install fp in the CI job and run `fp check` from the checkout. Choose limits for your
project; a failed check exits 1, so the job can stop before a merge. `fp check` is a
gate; `fp review` is advice and does not fail the job for findings.

For example, in the disposable Click clone from the [tutorial](../tutorial/first-review.md),
with fp installed:

```sh
fp check --no-agents --max-cognitive 50
```

At the tutorial's fixed commit this exits 1 and prints:

```text
src/click/core.py:1449 Command._build_opt_tables: cognitive 57 > 50
src/click/core.py:1550 Command._scan_tokens: cognitive 102 > 50
2 past limits
```

Pick a threshold after looking at your own baseline and agree how to handle existing
violations. Use the same command in your CI system's job steps, after installing fp and
checking out the project. Avoid hiding the exit status in a pipeline.

For the available limits, test inclusion and finding kinds, see [`fp check` in the command
reference](../reference/commands.md).
