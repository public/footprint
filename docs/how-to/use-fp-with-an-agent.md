# Use fp with an agent

Before changing files, `fp plan FILE...` says whether to consider refactoring them first,
what else the change will likely need and where to test it, in a few lines; `--where` and
`--why` drill down. Then `fp show <files>` says what to read first. `fp check` with the project's limits is a cheap gate
before pushing.

What each command does, and how `fp show` orders what to read: [commands](../reference/commands.md).
