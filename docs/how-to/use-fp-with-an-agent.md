# Use fp with an agent

Ask the agent to run `fp plan` on the files it expects to change before editing, then
read its reasons, suggested tests and what else the change will likely need. `--where` gives
the lines behind each reason; `--why` shows the evidence. `fp show` can help it choose what to
read first.
After staging the change, ask it to run `fp review --staged` and consider the advice.
The [tutorial](../tutorial/first-review.md) walks through a concrete plan and review.

For a repeatable reminder, `fp install-hooks` adds advice to git hooks. The hooks do not
change git's result. For a gate before pushing, choose limits and use
[`fp check`](set-limits-in-ci.md).

What each command does, and how `fp show` orders what to read: [commands](../reference/commands.md).
