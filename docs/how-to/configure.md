# Configure paths and tests

Put `footprint.toml` at the repository root to add project-specific rules. For example,
in the disposable Click clone at the [tutorial's fixed commit](../tutorial/first-review.md),
create this file:

```toml
[paths]
exclude = ["examples/"]
```

`[paths] exclude` leaves the named paths out. To see its effect on this clone, run:

```sh
fp --no-agents --no-history --top 1
```

The first lines are below; `...` marks omitted output. Without the configuration the
same command also includes the example files.

```text
dev-docs3-click: 131 files (python 131)

Needs attention
  src/click/_termui_impl.py
    rework   4 errors discarded without being handled [strong]
             → handle or return the errors it drops, so a change that breaks something fails where it breaks
    rework   5 configuration or feature gates: a change has to hold under each [strong]
             → fold gates together or move gated code behind one interface, and test each gated path
    rework   14 calls to the outside world (processes, files) [weak]
             → keep the I/O at the edges, apart from the logic, so a change can be checked without the outside world
    spread   Starts a dependency cycle of 9 files [not shown]
             → break the cycle: these files can't be understood one at a time
...
```

For your own project, `[tests] dirs` names test directories and replaces the default list,
so include any default names you still need. See the [configuration reference](../reference/configuration.md)
for path matching, default test directories and the other settings. Remove the example file when finished
with the disposable clone.
