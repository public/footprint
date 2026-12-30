# Configuration

fp's code holds only language and tool conventions, and those as defaults. A repository's
own rules go in `footprint.toml` at its root (or a file `--config` names); every key is
optional, and these are the defaults or examples:

```toml
[paths]
exclude = ["tests/fixtures/", "docs/assets/vendor/"]   # on top of --exclude; from the repository's root

[tests]
dirs = ["tests", "test", "__tests__", "testdata"]   # files under these are tests
files = ["**/*.stories.ts"]                         # and files matching these (path patterns, below)
mirror_dirs = ["unit", "integration", "functional", "e2e"]
generic_names = ["mod", "lib", "main", "common", "tests", "test", "__init__", "conftest"]
max_steps = 3              # how far a test named for a file may sit from it
wrapper_max_tokens = 150   # a thin wrapper's size, in tokens of code
wrapper_max_functions = 1

[couple]
global = ["Cargo.lock", "package.json", "/.github/"]  # files every build reads (fp couple; path patterns, below); this replaces the default list

# dead_definitions and dead_density count high and medium items; dead_low is its own number (note 34)
# unused_api is a measure of its own for public API items of Rust and Python libraries that nothing uses, never in dead_definitions (note 34)
# precision: about 6 in 10 reported Python items (high+medium) were dead in both readings (24 of 40, then 23 of 38, on other projects); it varied from 6 of 18 to 17 of 20 between projects (note 34)
[dead]
kind = "library"                 # library | application: instead of what fp infers (note 34)
roots = ["src/plugins/*.py", "src/hooks.py::on_start"]   # more roots: path patterns (below; every definition of the files), or pattern::name

[selection]
tool = "determinator"                  # determinator | nextest-rdeps | cargo-test
rules = "ci/determinator/rules.toml"   # the determinator's rules file
# CI's commands are read already from files directly in ci/, scripts/ and each
# .<forge>/workflows, and from the usual files at the root; this adds more files
# or directories.
ci = ["scripts/ci"]

[beads]
branch = "agent/{id}-"   # where a branch names its issue; {id} is a Beads id (abc-123)

[decide]
purposes = ["rework"]    # what decides fp plan's and fp review's verdicts: reading, spread,
                         # rework, testing or health; a purpose not listed only advises

[typing.typescript]      # also python, rust, go (JavaScript reads as typescript); each key replaces the language's default
escape_types = ["any", "Function", "Object", "{}"]   # types that give checking up
param_escape_types = []                # types that do only as a parameter's (Python: ["object"])
escape_calls = []                      # a dotted path ("typing.cast"), or ".name" for a method (".downcast_ref")
assertion_types = []                   # Rust: the types an `as` cast counts toward (the numeric ones)
suppressions = ['@ts-(ignore|expect-error|nocheck)\b']   # regexes over a comment (Rust: an attribute)

[copies]
advice = false                       # advice on copies: off unless true (note 37)
# fp review and the hook give no copies advice: neither kind was right 8 times in 10 on our repositories (note 37)
skip = ["example/", "examples/", "bench/", "benches/", "fixture/", "fixtures/", "testdata/"]   # the default

[studying]
show = true                          # the lines being studied in fp plan; false turns them off

[guidance]
files = ["docs/defect-shapes.md"]   # markdown blocks guarded by <!-- trigger: {json} -->

[[guidance.block]]
title = "Path keys"                  # inline block: title, text, and what fires it
text = "Key maps by relative path, not by resolved path."
paths = ["clients/path-*.ts"]        # path patterns (below)
diff = 'PathKeyedMap|path\.resolve\('   # regex over added lines
# always = true                      # fires for every file list or change
```

The default `[beads] branch` pattern is `agent/{id}-`, so a different branch naming
convention needs its own pattern. For example, set `branch = "feature/{id}/"` under
`[beads]` to match a branch such as `feature/abc-123/fix`. The issue id must still use
the Beads format.

## Test directories

A file under a directory that `[tests] dirs` names is test code. The directories are counted from
the project the measured path is in: the nearest directory, at or above the one measured (for a
file named by itself, from its directory), that has a `Cargo.toml`, `package.json`, `go.mod`,
`pyproject.toml`, `setup.py` or `setup.cfg`, looking no higher than the repository's root, or
else that root. So:

- `fp tests/` is test code, as those files are in `fp .`.
- A project kept under a test directory (a fixture with a manifest of its own) is measured as a
  project when measured by itself (`fp tests/fixtures/app`), and is test code when measured with
  the repository.
- A known limit: a test directory with a manifest of its own (`tests/package.json`) is a project
  too, so what is measured at or under it (`fp tests`, `fp tests/unit`, a file there) counts as
  production code.

A link to a directory of the repository counts where it leads; a link to a file counts by its own
name. Outside a repository, and for a path outside the repository measured (one that a link leads
out to, too), they are counted from the directory measured. With several repositories in one
call, the first path's repository gives the settings and is the one test directories are looked up
in, so `fp a/tests b/tests` reads `b/tests` as production code: measure each of the others by
itself.

A path with `..` is read the way the system reads it: `link/..` is the directory above where the
link leads, and a link into another repository makes that repository the one measured, with its
settings. The build script of a Rust crate is looked for from a file up to the top of its tree:
the repository's root, or a plain directory named as a path. A repository inside a directory
measured has its own top only when it is named as a path too: `fp crate crate/sub` reads
`crate/sub` as a tree of its own, `fp crate` alone as part of `crate`.

## Path patterns

`[tests] files`, `[couple] global`, `[dead] roots`, `[copies] skip` and guidance `paths` are
lists of paths in gitignore syntax, read one way:

- They count from the repository's root, whatever directory fp is started in. A link to a
  directory of the repository counts where it leads; a link to a file counts by its own name.
- A name with no slash matches at any depth (`gen.py`). A slash at the start or in the middle
  anchors the pattern at the root (`/gen.py`, `plugins/*.py`).
- A directory pattern matches the files under it (`docs/`, or `docs`).
- `*` and `?` stop at `/`; `**` spans directories (`src/**/*.py`). Braces are alternatives
  (`*.{ts,tsx}`).
- `!` takes back: of the lines that match a file, the last wins, and a line that matches the
  file itself counts over one that matches a directory above it. So unlike git, `!` can bring
  back a file under a matched directory.

A pattern that doesn't parse is an error naming the setting. A list of only `!` lines matches
nothing. (A guidance block is different: with no other trigger, such `paths` would never fire,
so it is an error.)

For `[tests] files`, `[couple] global` and `[dead] roots`, a file outside the repository matches
nothing; outside any repository, paths count from the directory measured (for a file named by
itself, from its directory).

`!` in `[tests] files` takes a file out of that list only: `dirs` and the language's naming
conventions still make it a test. A `[dead] roots` entry may name one definition,
`pattern::name`: the name is exact, not a pattern, and the entries that apply to a definition
are read as above, so `!src/hooks.py::on_stop` takes one back.

Use `roots` for what a host calls by the name of an event, which no code in the project names:
a mitmproxy addon's `request(self, flow)` or `response(...)` is called because of its name, so
`roots = ["examples/addons/*.py"]` (or `pattern::request`) keeps those definitions. fp has no
rule for any one project's hooks; the project says which files they are in.

A Python class derived from a class with an `__init_subclass__` hook that is reached counts as
reached. A subclass whose base fp can't follow to a class of the project (a base outside the
project, a name from `import *`, or a base written as a call) isn't seen: list it under `roots`.

## Vendored and generated files

Vendored directories, what `.gitattributes` marks and files whose header says they are generated
are left out without any setting; no key in `footprint.toml` brings them back. `--include-vendored` does, and a
file named on the command line is measured all the same ([commands](commands.md#use)).

## Copies

`[copies]` sets the advice on copies ("whoever changes this function should look at that one
too"). It is **off by default**: on our own three repositories the first reader found 33 of 40
pairs right (31 with a second reader's verdicts on 16 of them), on other projects 7 of 20 (5)
and later, on two more, 12 of 20; see [research note 37](../research/37-advice-on-copies.md).
With `advice = true` a pair is advised when the shared run is at least 80% of the shorter
function's tokens (one cut, in fp's copy advice). The reading counted pairs before the next rule
existed: a closure and the function around it that say the same thing are one finding, and the
plan names the pair with more tokens in its shorter function, so the 33 of 40 was not measured
after it.
`skip` lists [paths](#path-patterns) whose copies are never
advised; a pair with either side there is left out. The default names count at any depth
(`examples/` also skips `crates/a/examples/b.rs`). A list you give replaces the default whole,
so repeat the names you want kept; `!examples/shared/` brings a path back. `fp --json` and
`fp show --json` list each function's copies, advised or not, the 20 most alike, with
`copy_count` for how many it has; `fp show` as text only counts the functions that have copies.

With the advice on and a git history, the overview adds a `Copies` block after the files that need
attention: at most 3 groups of advised copies (functions joined by advised pairs only), the ones
whose files changed most often first. The number is the sum over the group's files of the commits
that changed each file, so a commit that touched two of them counts twice. It is labelled
`[fact]`: what a copy costs is not measured. It is a block of its own, so it never
takes a place from a finding, with any `--top`; without a history it is not printed; `--json` is
unchanged.

## Measures being studied

`fp plan` shows a few measures before anyone has studied what they are worth: near copies,
small repeated rules and code that looks unused ([commands](commands.md#use),
[evidence levels](../explanation/evidence-levels.md#being-studied)). They are on by default.
To turn them off:

```toml
[studying]
show = false
```

This also saves the time the searches behind them take when `[copies] advice` is off;
copy advice still needs those searches. `[copies] skip` leaves out the near copies here as it
does for the advice.

fp rejects a whole `footprint.toml` that has a setting it does not know, so an fp from before
this one stops on a file with `[studying]` in it: update every fp that reads the file before
adding it.

## Guidance

`[guidance]` holds triggered guidance blocks: project-specific text shown when a file list
or a change matches it. Inline blocks are `[[guidance.block]]` tables with `title`, `text`, and
at least one trigger: `paths` ([path patterns](#path-patterns)), `diff`
(a regex over added lines, from `git diff -U0`, untracked files included), or `always`. `files`
names markdown files (from the repository root) whose blocks are guarded by pi-lens's
`<!-- trigger: {json} -->` lines, each with the nearest heading above as its title and text up
to the next trigger or heading; pi-lens's `docs/defect-shapes.md` loads without edits, its
`paths` read as gitignore (so a bare `index.ts` fires at any depth). A block with no trigger, or
a bad regex or glob, is an error naming it; a `paths` list with no positive pattern (only
comments, blanks or `!` negations) counts as no trigger. Configured paths stay inside the
repository: a guidance file or `[selection]` path that is absolute, leaves the root by `..` or
resolves through a symlink to outside it is skipped with a warning and never read, and a `paths`
glob with such a `..` (after any leading `!`) is dropped the same way, as is a glob starting
with a backslash (`\!foo`, `\#foo`); a leading `/` anchors a glob at the root.
`fp plan FILE...` shows the blocks the file list fires; `fp review` shows those fired by
changed paths or added lines; both in full (and under `guidance` in `--json`). The pre-commit hint prints only the titles of
change-triggered blocks (never always blocks), pointing at `fp review --staged`; the pickup hint
prints the blocks fired by the issue family's files in full.

`fp calibrate` reports each configured block's outcome ratio: the changes in the repository's
history that fire it (as `fp review` would, from the paths they touch and the lines they add)
against the others, how many of each were fixed later, and the Mantel-Haenszel risk ratio over
quartiles of lines changed with its 95% interval, so a block that fires on changes no more
fixed than others of their size shows it. Always-on blocks are listed without a ratio, and blocks
are told apart by title. The calibration file keeps the table under `guidance`.

## Selection

Without `[selection]`, fp finds a determinator rules file by what it holds (`[[path-rule]]`
tables) and CI's commands in every forge's workflow directory (`.<forge>/workflows`), `ci/`,
`scripts/` and the usual root files. Paths a benchmark's images give the agent's checkout
(SWE-bench's `/testbed`) are passed to the commands that read those runs:
`--checkout-alias`.
