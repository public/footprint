# footprint

footprint is an evidence based linter and static analysis tool to help agents write better code.
Better means higher quality and less rework, as well as fewer turns and tokens.
Its command, `fp`, reports findings about code, dependencies, history and, when available, agent activity.

## Install

You need Rust 1.94 or newer, a C compiler and git. Build from source:

```sh
git clone https://github.com/public/footprint && cd footprint
cargo install --path . --locked
```

(Or `cargo install --git https://github.com/public/footprint --locked footprint`.)
Put `~/.cargo/bin` on your PATH. There are no public prebuilt binaries. The first build
downloads crates from crates.io; one fresh installation took about four minutes on a fast machine.
A small machine can take half an hour or more.

## One result

In a repository with at least one commit, run:

```sh
fp --no-agents --top 1
```

This is part of the output for footprint itself at commit `3c426dc`; `...` marks omitted output:

```text
...
Needs attention
  src/calibrate.rs
    rework   Changed in 31 commits, among the most in the repository [observed]
             → a hotspot: worth keeping simple and well tested
    spread   When it changes, files that depend on it change too (90% of 31 changes) [observed]
             → its interface keeps moving: stabilise it, or merge it with what always changes with it
    reading  Large: 12995 lexical tokens of code (parser, not LLM tokens) [strong]
             → split it only where its parts change separately: in larger files agents read more of the file, not more in total
...
```

The tag says how well a finding is supported. The arrow suggests an action.
[Findings](docs/reference/findings.md) explains the tags and their evidence.

## In an agent's loop

Before a change, use `fp plan` with the files you intend to change. Before committing,
use `fp review --staged` for advice on the staged change. Use `fp check` with limits you
choose as a gate: it exits 1 when code exceeds a limit or has a finding you named, for example:

```sh
fp check --max-cognitive 50
```

`fp install-hooks` adds advice to the repository's git hooks; it does not change git's result.
See [commands](docs/reference/commands.md) for options and [hooks](docs/reference/events.md) for details.

For example, these instructions can go in `AGENTS.md`:

```text
Before changing code, run fp plan on the files you intend to change.
Before committing, run fp review --staged and consider its advice.
```

## Limits

fp never changes your code. It opens no connection itself, though it can run other programs
that do. It reads Rust, Go, Python, TypeScript and JavaScript. `fp plan`'s estimate of extra agent
turns (one model reply and its tool calls) is a ranking, not a forecast. A clean result is not an all-clear: fp may not be able to vouch for it,
especially before calibration. See [commands](docs/reference/commands.md) for what fp reads and writes,
connections, calibration and unvouched results, and [metrics](docs/reference/metrics.md) for measurement limits.

## More

[Documentation index](docs/README.md): tutorial, how-tos, reference and explanation.

- [Configuration](docs/reference/configuration.md), [verdicts](docs/explanation/decision-model.md),
  [agents and hooks](docs/reference/events.md), and [research commands](docs/reference/research-commands.md)

## Build, test, licence

```sh
cargo build --release
cargo test
```

[CONTRIBUTING.md](CONTRIBUTING.md) explains issues, builds and tests. The licence is [MIT](LICENSE).
big-code-analysis, a dependency, is MPL-2.0; all notices are in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), and `fp license` prints them.
