# footprint

footprint is an evidence based linter and static analysis tool to help agents write better code.

Its command is `fp`. It reads Python, TypeScript (and JavaScript), Rust and Go, and reports
size and complexity per file and per function, each file's place in the dependency graph
(coupling, cycles, how much code it reaches, so how much context a change asks of whoever makes
it), its git history, and, when you have them, records of what coding agents did there. Its JSON
also counts duplicated code and, for Python, TypeScript (including JavaScript), Rust and Go, definitions nothing reaches.

It lists the files that need attention. Each comes with *findings*: a statement, the numbers
behind it, and a suggested action; `fp` never changes your code, and `fp check` fails (exit 1) when
you set limits and the code goes past them. A finding is tagged with its *purpose* (the question about
agents' work it answers, for instance "how much does an agent read to change this file") and
with how well that is supported (this is what "evidence based" means here): *observed* (it happened in this repository), *weak*, *not shown*
(studied, and the effect was not found) and so on. [docs/reference/findings.md](docs/reference/findings.md) explains
every one.

It honours `.gitignore`, reads files in parallel, and parses each file once
(tree-sitter, through [big-code-analysis](https://crates.io/crates/big-code-analysis)).
Its design follows [ast-metrics](https://github.com/Halleck45/ast-metrics):
per-language import extraction and resolvers feeding one graph.

## Install

You need a Rust toolchain, a C compiler and git. `Cargo.toml` declares Rust 1.94 as the oldest
it builds with; we build with 1.99.1. A build takes a few minutes and downloads the crates it
uses from crates.io.

```sh
git clone https://github.com/public/footprint && cd footprint
cargo install --path . --locked      # puts `fp` in ~/.cargo/bin: put it on your PATH
fp --help
```

(Or `cargo install --git https://github.com/public/footprint --locked footprint`.) There are no
public prebuilt builds: build it from source as above.

## Quick start

Run these in a git repository you know (it needs at least one commit). None of the three changes your files.

```sh
fp                       # the overview: what needs attention in this project
fp plan FILE             # before changing a file of yours: fine, or refactor first?
fp review --staged       # before committing: advice on what you staged
```

The output below is fp measuring its own repository at commit 76b50d7, in a clone called
`footprint`, with `--no-agents` (leave out what agents did, which a stranger has none of).
It is as printed; `...` marks what was shortened.

**The overview** (`fp`):

```
footprint: 518 files (rust 263, python 119, typescript 88, go 36, javascript 12), 260 commits

Needs attention
  src/db.rs
    rework   Changed in 25 commits, among the most in the repository [observed]
             → a hotspot: worth keeping simple and well tested
    spread   When it changes, files that depend on it change too (84% of 25 changes) [observed]
             → its interface keeps moving: stabilise it, or merge it with what always changes with it
    rework   43 calls to the outside world (database, files) [weak]
             → keep the I/O at the edges, apart from the logic, so a change can be checked without the outside world
    reading  Depends on and is depended on by src/activity_fetch.rs [weak]
...
```

The first line counts what it read. Under `Needs attention` each file has findings, the
strongest first. The tag at the end of a finding says how well it is supported, and the line
after the arrow is what to do about it. `--top N` shows more files and `--json` prints every
number for programs.

**Before changing files** (`fp plan FILE...`; `src/db.rs` below stands for a file of yours)
gives a verdict, short, with the reasons:

```
src/db.rs  FINE TO CHANGE
  turns     changes like this cost about +2.3 turns (±14.3), most of it later fixes; a ranking, not a forecast
  reference 1 note: external_io  (fp plan src/db.rs --all lists them)
  test      its inline tests

...
```

`FINE TO CHANGE` means nothing in the numbers says to refactor first; the other verdict is
`CONSIDER REFACTORING FIRST`. A `turns` line is the expected extra cost of changes like this one
in agent turns (a turn is one round of an agent's work: a model reply and the tool calls it
asked for), a ranking and not a forecast. `--where` shows the lines behind each reason and
`--why` every finding.

**Before committing** (`fp review`) measures each changed file before and after the change.
With a change that adds something to act on (here a discarded error, staged in a copy of
`src/db.rs`):

```
fp review: CONSIDER REFACTORING FIRST  (1 code file changed)
act on this
  src/db.rs:2040  discards an error: let _ = std::fs::remove_file(path);
for reference  (fp review --staged --all lists them)
  turns    changes like this cost about +2.1 turns (±1.0), most of it later fixes; a ranking, not a forecast
  src/db.rs  1 note: external_io
```

With nothing staged it prints one line and no more:

```
fp review: no code files fp reads changed
```

`fp review` is advice only: it exits 0 whatever it finds, also on a runtime error (the error goes
to stderr).
`fp check` is the command that fails: `fp check --max-cognitive 50` exits 1 when anything is
past the limit or has a finding you named.

`COMMIT AS IS` means the change adds nothing fp would ask you to fix first. It can still come
with `not vouched for` (in `fp plan`, `unvouched`): fp can't stand behind a clean result for a
file with a line fp's parser couldn't make sense of (findings past it may be missing), or, until
`fp calibrate` has measured your repository, for Python and TypeScript files, because the
research behind the deciding findings is of Rust and Go. fp then says so: the repository isn't
calibrated, and to "run fp calibrate before trusting a clean result here"; when this clone's
first-parent history has fewer changes than the 30 `fp calibrate` needs, it says the repository
"can't be calibrated for it yet", how many changes its history has at most (which may be none),
and "don't take a clean result here as an all-clear".

`fp calibrate` tunes the research's numbers to your repository from its own history. It needs
at least 30 changes with code that are old enough to have been fixed later (`--window`, `--window none`
leaves that out); with fewer it stops with `only N changes with code to calibrate
from: too few` (exit 2). It writes `footprint.calibration.json` at the repository root, for you
to commit. On a long history it takes minutes (1,000 changes on psf/requests took 6m38s on one
machine) and can be left running.

Other commands: `fp show FILE` (a file's neighbours and functions), `fp couple A B` (how likely
two branches are to interfere), `fp validate`. All of them: [docs/reference/commands.md](docs/reference/commands.md).

## Git hooks

`fp install-hooks` adds fp to the repository's `pre-commit` and `post-checkout` hooks (and
`fp install-hooks --uninstall` takes it out). Before each commit the hook prints `fp review`'s
advice; it never changes git's result. The post-checkout hook acts only on a new branch whose
name matches the `[beads]` branch setting in `footprint.toml`, and then says to run `fp plan`.
Details: [docs/reference/events.md](docs/reference/events.md).

## What fp reads, writes and connects to

- **Reads** the files under the paths you give (honouring `.gitignore`) and the repository's git
  history. It reads agents' records from its database when there is one.
- **Writes** nothing in your working tree unless you ask. On request: `fp calibrate` writes
  `footprint.calibration.json` at the repository root (and `--dump FILE`), `fp validate` its
  `--json FILE`, `fp install-hooks` the hooks `.git/hooks/pre-commit` and `post-checkout` (an
  existing hook with another interpreter is moved to `<hook>.fp-chained`; `--uninstall` puts it
  back). On its own, in the repository's git directory: `fp/commits-v3.jsonl`, a cache of what
  `git log` said, and, from `fp plan --pickup` (which the post-checkout hook runs; you never type it), the file `fp-pickup-hinted`, the branches it has
  already hinted about. Under `$XDG_CACHE_HOME/footprint` (else `~/.cache/footprint`): the spans
  of functions per file version (`spans/`) and, with a forge, its summary of what agents did.
  `fp calibrate` and `fp validate` check out past changes in scratch directories under
  `$TMPDIR`, which they remove. The agents' database is
  `$XDG_DATA_HOME/footprint/footprint.db` (else `~/.local/share/footprint/`), with the hook's
  state and spill files next to it; only `fp hook`, `fp mine` and `fp db import` write it, and `fp plan`
  and the overview only read it.
- **Network:** fp itself opens no connection. It runs `git` (in a partial clone git may fetch
  missing objects), and it runs `mf` only when `MF_URL` is set and `origin` is that server; that
  is for a forge's summary of what agents did. `--no-agents` or `FP_ACTIVITY=off` turns it off.
  `fp mine shell-eval` clones from github.com.

## Configuration

Defaults need none. A `footprint.toml` at the repository root can leave paths out (`[paths]`),
say where the tests are (`[tests]`), which purposes decide a verdict (`[decide]`), the branch
naming for hooks (`[beads]`), typing conventions per language, the advice on copies (off unless
you turn it on) and your own guidance blocks: [docs/reference/configuration.md](docs/reference/configuration.md).
Vendored and generated code is left out by default: by path (`vendor/`, `third_party/`), by
`.gitattributes` (`linguist-vendored`, `linguist-generated`), and by a generated-file header in the
file itself. `--include-vendored` brings all three back, and a file named on the command line is
measured all the same.

## Learn more

[docs/README.md](docs/README.md) lists every page.

- [Commands](docs/reference/commands.md): every command and its options
- [Configuration](docs/reference/configuration.md)
- [Findings](docs/reference/findings.md): what each finding is for and how well it is supported
- [How verdicts come about](docs/explanation/decision-model.md)
- [What fp measures](docs/reference/metrics.md), and the
  [limits of the numbers](docs/explanation/limits.md)
- [Agents and hooks](docs/reference/events.md): the record format, `fp hook`, `fp mine`
- [Research commands](docs/reference/research-commands.md): `fp mine` and `fp report` read any
  repository and transcripts
- [Our own setup](docs/our-setup.md): for the people who run footprint's own forge; nobody needs
  it to use fp

## Build, test, licence

```sh
cargo build --release   # binary at target/release/fp
cargo test
```

Integration tests are four programs, `tests/g1` to `tests/g4`, with one module per file:
`cargo test --test g1 attributes::` runs one file. Add a new test file to one of the groups and name
it in that group's `main.rs`.

MIT licensed ([LICENSE](LICENSE)). big-code-analysis, a dependency, is MPL-2.0. The code and tests
that follow other projects, and the licences of every crate in the binary, are in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md); `fp license` prints them.
