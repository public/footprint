# footprint

`fp` measures how much context code asks of an agent that has to change it. It
reads Python, TypeScript, Rust and Go, and reports size and complexity per file
and per function, and each file's place in the dependency graph: coupling,
cycles and how much code it reaches.

## Use

```sh
fp                       # the overview of the current directory's project
fp plan src/store.rs src/api.rs:120-180   # before changing them: refactor first, or fine?
fp review --staged       # before committing: refactor first, or a clean COMMIT AS IS in one line
fp install-hooks         # both, as advice in this repository's git hooks
fp calibrate             # tune fp's research priors to this repository's history
fp validate              # walk history a week at a time: do the verdicts predict later fixes?
fp show src/store.rs     # one file: what it depends on, what uses it, its reach
fp couple A B            # how likely two branches are to interfere (a merge queue's input)
fp show src/store.rs src/api.rs   # what to read first to change them, then each one
fp check --max-cognitive 50 --findings cycle   # exit 1 past limits or on findings
fp --json > overview.json # the same overview, and every metric, for programs
fp --exclude third_party/ --exclude 'experiments/**'   # leave vendored code out
fp license               # footprint's licence and the third-party notices
```

**`fp`** gives one overview of a project, from everything it has:

- the code: size and complexity, imports and dependencies, with tests as code
  of their own role (sized separately, linked to what they test);
- git history, whenever the project is in a git repository: what changes
  often, what changes together, whose dependents change with it;
- what agents did, whenever the database (see `fp hook`) has records for the
  repository: what they read, how much, and what they changed.

With no database, what agents did can come from a summary that the repository's forge publishes
([docs/data-loop.md](docs/data-loop.md), section 5). In the overview, `plan`, `review`, `show`,
`couple` and `check`, fp itself opens no connection: it runs `git`, and it runs `mf`, for that
summary, only when `MF_URL` is set and `origin` is a repository on that forge (`$MF_URL/git/NAME`).
With `MF_URL` set and `origin` elsewhere, one line on stderr says that the summary is left out;
with no `MF_URL` or no `origin` it is left out silently. `--no-agents` or `FP_ACTIVITY=off` turns
it off.

It lists the files that need attention, each with *findings*: a statement,
the numbers behind it, and a suggested action. Each finding is tagged with its
*purpose*, the question about agents' work it answers, and how well that is
supported (see [What each finding is for](#what-each-finding-is-for)). Files
with evidence of what agents actually did come first, then history, then
structure alone; within a file, the best-supported findings come first. A file is flagged against the
rest of its own repository (its worst few percent, with a floor so a tidy
project isn't flagged for its least-bad file). Then come the project's totals,
the history as a whole (how concentrated change is, the most changed files, how
often dependents and other modules change with them), and what wasn't measured. `--top N` lists more files, `--no-history` and
`--no-agents` leave sources out. Paths are printed relative to the working directory (as git
prints them). Every command takes `--exclude GLOB` (gitignore syntax,
repeatable) on top of the `.gitignore` files it already honours, and leaves
out vendored and generated code (`vendor/`, `third_party/`, `third-party/`,
Python's `_vendor/`, and what `.gitattributes` marks `linguist-vendored` or
`linguist-generated`) unless given `--include-vendored`.

**The history cache.** Reading history is most of a warm run, so fp keeps what `git log` said about
each commit in `fp/commits-v1.jsonl` inside the repository's git directory (shared by worktrees,
never committed), and asks git only for commits not in it. Commits are keyed by id, which is a hash
of their content, and fp's own rules (modules, excludes, skipped and bot commits) are applied after
loading, so the cache never goes stale. It is safe to delete at any time; a damaged file is ignored.
`FP_CACHE_DIR=DIR` puts it elsewhere and `FP_CACHE_DIR=off` turns it off.

**`fp plan FILE...`** is for an agent about to change files: for each, a verdict,
*consider refactoring first* or *fine to change*, the reasons in a few words, the files that
changed with it in at least 70% of its changes (its likely partners, with their share; the rest
with `--all`) and its narrowest test (none for a test file), then how many code files the change spans. `FILE:START-END` or
`FILE#function` judges only the part being changed. The verdict comes from the findings fp's
research supports: `priors.toml` holds what each study measured for each finding and outcome
(its strength beyond a change's size and date, and how many changes it rests on), fp pools them
(sources that disagree widen the uncertainty; several outcomes measured on the same or
overlapping changes, one sample as bun's later fixes and review findings are, are one study:
their estimates averaged by the changes they rest on, and resting on the most changes any of
them did), a finding's strength for a purpose pools that
purpose's outcomes, and it decides when that strength is above zero with 90% confidence.
Which purposes decide is configuration (`[decide] purposes` below), rework by default: later
fixes, send-backs, changes requested, CI failures, review findings and agents' failures. With
that default only `swallowed_errors`, `complex_function` (in the part being changed),
`config_gates` and `paired_state` decide here (`paired_state` only just: +0.05 ±0.03, above zero by
0.001, because its studies disagree); `external_io`, mixed across studies, shows as a
note, as do a few places in a narrowed part. A finding whose purpose doesn't decide still says
what the code costs when its strength is confident — `cost  changes here took more turns and
tokens (large +0.24, research)` — and that line never changes the verdict.
A `turns` line, in the reference tier and `--json`, adds the findings' strengths x outcome base rates x
turns (note 27) as `changes like this cost about +4.0 turns (±2.0), most of it later fixes`: a ranking,
not a forecast, and never the verdict.
`--why` shows each finding's strength for the purpose that decided or advised it — the studies
and outcomes it pools, and the research and here parts of later fixes where this repository's
calibration entered them (`rework +0.07 ±0.04, 3 studies of 2 outcomes; later fixes: research
+0.08 ±0.05, here -0.02 ±0.10`). `--where` gives the lines behind each reason, `--why` every
finding about the file with its evidence and suggested action, `--json` the same for programs.
The text comes in two tiers (research note 25): *act on* names the reasons that decide the
verdict, beside the cost line;
the notes are *for reference*, one count per file (`reference 2 notes: external_io,
config_gates`), and `--all` lists them. A file fp can't vouch for says so (`unvouched`): one
whose parser found a syntax error (findings past it may be missing), and one in a language no
later-fix study of a deciding finding measured (Python and TypeScript, for now: the studies
are of Rust and Go, `language` in `priors.toml`) when `fp calibrate` hasn't measured it here.
Paths fp doesn't read (docs, scripts, data) are named once on a `not measured` line instead of
failing the plan; the rest are planned as usual. It is advice and always exits 0.

**Copies.** With `[copies] advice = true` (off by default, see the config below), `fp plan` names
the near copies of what is about to change, up to 3 functions per file and 3 places each:
`copies    normalise_path (line 40) has 2 near copies: src/a.rs:88, src/b.rs:120; check whether the
change belongs there too`. Only copies the advice lets through (the shared run is at least 80%
of the shorter function, neither side in a skipped directory). It never moves the verdict and is
silent when there is nothing. `FILE#function` or `FILE:START-END` narrows it to the functions
there, and leaves out copies inside a part you named; a file listed whole shows the pairs inside
it once. `--all` lists every function and place; `--json` has them in full. With the advice off
`fp plan` doesn't search for copies at all.

**Partners.** `fp plan` names a partner when the file has changed at least 8 times, they changed
together in at least 4, and they were in at least 70% of its changes (`PARTNER_MIN_SHARE`);
lower shares are behind `--all`. Measured out of sample (partners from the history before a
commit, scored on whether it touched them) on five repositories, 12,396 cases (a sixth had
none): a partner at 70% or more was changed with the file 64% of the time, 66% on the newer
half of each history with the cut-off chosen on the older, against 34% for every partner shown
before; pooled, no lower band reached one half. It still names 18% of the touched partners that fp plan named before (top 3, within the gate); touched partners outside that were not counted.
Cases from one commit aren't independent, so the figures are less sure than their counts.
[Research note 31](docs/research/31-partner-cutoff.md).

**`fp couple A B`** says how likely two branches are to interfere, for a merge queue deciding
what to batch, how far to speculate and where to split a failed batch. `fp couple --queue BR1
BR2 ...` scores every pair, likeliest first. A branch's change is what it changes since the
commit it shares with the base branch (`--base REV`: main, else origin/main, master or
origin/master); `--root` names the repository. Five signals, cheapest first, each reported with
its reasons:

| signal | fires when | strength |
|---|---|---|
| `shared_files` | both change a file (a global file is the `tree` signal's) | 1 − 0.4ⁿ for n files; at least 0.95 when they change the same lines |
| `tree` | the files they change are in nearby directories, under a directory that holds at most half of the project's files; one's test and the code the other changes; either changes a global file | 0.3 × 0.6ᵈ × (1 − share) for the strongest pair of files d directories apart (none past 4) whose shared directory holds `share` of the project's files (none past 0.5), its reason ending ", in <dir>, N% of the project's files"; 0.4 for a test and its code; 0.5 for a global file both change, 0.2 for one |
| `co_change` | git history says a file one changes changes with a file the other changes (`fp plan`'s partners) | 0.8 × its share of that file's changes |
| `imports` | a file one changes imports a file the other changes | 1 − 0.5ⁿ for n edges |
| `symbols` | one removes or renames an exported top-level name that a file the other changes uses: a merge that is clean and fails to build | 1 − 0.3ⁿ for n names |

The score is 1 − Π(1 − strength) over the signals that fired, to two decimals: each raises it and
none lowers it. A score of 0 means no signal fired and never claims safety: the combined build
still runs. Signals 2 to 4 read the project as checked out, so a file a branch adds has no
imports or history; methods and fields a branch removes are not names (`symbols` reads top-level
items). The global files are configuration, not code: `[couple] global` in `footprint.toml`
(gitignore-style globs from the root; it replaces the default list of manifests, lockfiles and
lint, build and CI configuration).

`--json` prints, with `schema_version` 1 (fields are added within a version, never changed or
removed):

```json
{"schema_version": 1, "base": "main",
 "branches": [{"name": "BR1", "files": ["src/a.rs"]}, ...],
 "pairs": [{"a": "BR1", "b": "BR2", "score": 0.84,
            "signals": [{"kind": "shared_files", "strength": 0.84,
                         "reasons": ["both change src/a.rs (different lines)"]}]}]}
```

`pairs` has one entry for each pair of branches, in the order given (`a` before `b`);
`signals` lists the ones that fired, strongest first, and is empty at score 0.

How well the score ranks interfering pairs is in [research note 28](docs/research/28-couple-backtest.md): footprint's own history holds one textual conflict and no failed combined build, too little to say, and the note names the data that would.

**`fp review`** is for an agent about to commit: it measures each changed file before and
after and says *consider refactoring first* or *commit as is*, from what the change added.
Discarded errors (with their line and code), functions taken past the repository's top 1% of
branches or grown by 5 or more past it, and new paired operations decide it; new I/O calls,
new configuration gates, files that usually change with a changed file but aren't in this
change, how many code files it spans, and a change bringing in more names its files didn't use
than the repository's changes usually do for their size (the 75th percentile per changed line
from `fp calibrate`, else wicket's; research note 22) are notes. `--staged` reviews what `git commit`
would record; otherwise the working tree, new files included, against its merge base with
`--base` (default `HEAD`; `origin/main` for a whole branch). Its text comes in two tiers, as `fp plan`'s: *act on
this*, what decides the verdict and the cost lines; *for reference*, the notes as counts per
file and the change's code files in one line, with the command that lists them in full
(`--all`, which also names the partners it left out). Then *not vouched for*: a changed file fp couldn't parse (a
syntax error: its checks may miss what the change adds past it) or measure, and changed files
in a language no later-fix study of a deciding check measured, in a repository not calibrated
for it, where finding nothing rests on other languages' research. A clean change — *commit as
is* with no findings, notes, guidance, unvouched or not-measured files —
prints one line (`fp review: COMMIT AS IS  (1 code file changed)`); anything to act on or for
reference prints the tiers below in full. `--json` has the same as
`unvouched`. Changed paths fp doesn't read (docs, scripts, data) are named once on a
`not measured` line instead of being dropped. `--hint` is for a git hook: nothing when there is
nothing to say (a file fp couldn't parse is something to say), and no errors. It is advice and
always exits 0.

**Partners left out.** `--all` names the usual partners (at least half of a changed file's changes,
the rest as for `fp plan`) the change left out; by default they are not printed and don't keep a
clean change from reading as clean. Measured out of sample on five repositories (about 9,600 left-out
partners: partners from the history before each commit, scored on whether the partner changed in the
next 10 commits, and on whether a later commit of the same issue changed it), against the partner's
own rate of change in nearby commits that touched neither file, and against a file of the same
change count: a left-out partner is changed soon after only 2 to 5 points more often than that
control at 50% or more and at 70% or more (at 50% or more: +0.04, 95% interval +0.02 to +0.06; later
in the same issue 5% against 1%), and more only at 90% or more (+0.07 and +0.12, 47 and 25 cases,
too few to tell), where the rule fixed beforehand asked for 10 and an interval above zero in wicket and
microforge too. No share did, so none is a cut-off. [Research note 31](docs/research/31-partner-cutoff.md).

**`fp install-hooks`** puts both into the repository's git hooks, where git looks for them
(`core.hooksPath` included, shared by every worktree), as marked sections beside anything else
in the hooks; `--uninstall` takes them out. Post-checkout: when an agent starts a branch for
an issue (a new branch whose name matches `[beads] branch`, by `git checkout -b` or
`git worktree add -b`), it says once to run `fp plan`, and names the code files earlier commits
for the issue's family (the id before its first `.`) changed most. When `core.hooksPath` names a
non-directory (such as `/dev/null`), where git ignores hooks, `fp install-hooks` says the hooks
are disabled there, installs nothing and exits 0. Pre-commit: `fp review
--staged --hint`. Each runs under a `timeout` where there is one, says nothing when fp is
missing or fails, and leaves the hook's exit status as the lines before it set it, so it never
decides whether git's command succeeds.

A hook with another interpreter (a Python hook, say) is moved to `<hook>.fp-chained` and run
first from fp's shell wrapper, so it still runs, and its failure still fails the hook unless
you add lines after fp's block. `--uninstall` moves it back if the wrapper holds nothing else;
if the hook has lines of the user's outside fp's markers, those stay, `<hook>.fp-chained`
stays, and the call to it stays where fp's block was with `|| exit $?`, so a failing chained
hook stops the hook as it did before fp was installed. The next install folds that call back
into fp's section so it runs once, and keeps fp's block in its place because lines after it
decide the status. Anything outside fp's markers is left as it is. A compiled
hook is left alone, and fp says what to do. If a non-shell hook would overwrite an existing
`<hook>.fp-chained`, or fp's markers don't pair up, fp refuses with what to do and changes
neither hook.

**`fp calibrate`** tunes those priors to the repository: it runs the research's study on the
repository's own history (the most recent 1,000 changes on its default branch, each against its
first parent, so a merged or squashed pull request is one change; the changed files measured at
the change's own commit, with the functions it changed found by the patch's new-side lines (so a
change that only adds files counts, and an edit is scored by the code it leaves, as `fp review`
scores it), or at the parent when none of its code files exist there, as when it only deletes
them; later fixes from `fp mine szz`; each finding's metric against being fixed later,
beyond the change's code files, packages and lines) and writes `footprint.calibration.json` at
the repository's root, to be committed so everyone working on it shares it. By default it
measures the newest `--max-changes` (1,000) changes; on a long history `--since YYYY-MM-DD` and
`--per-week N` sample the span from that day to HEAD instead, measuring at most N changes per
calendar week (25 by default; `--per-week` alone samples all of history), chosen evenly by
commit order within the week. SZZ's fix pairs still come from every commit, so each measured
change's later-fix outcome is unchanged. `--dump FILE` writes every measured change's measures,
date and outcome as JSON lines for research on metrics the priors don't cover (changes still
inside the window are kept with `fixed_later` null and `observed` false); a dump with zero
judged changes fails with a non-zero exit and says so.

A change needs time to be fixed, so each gets the same window of it: `--window` (default
`auto`) is the 75th percentile of the history's own fix delays in days (the median would drop
half of all fixes as too late), or 60 days with fewer than 20 fix pairs (and it says so).
A change younger than the window is left out of the outcome rather than counted as unfixed, and
a fix counts only if it came within the window of the change it blamed. The window replaces the
date control, which stays behind `--date-control` (on by default with `--window none`). Fewer
than 100 changes left after the window and fp says so, in `fp calibrate` and in `fp plan
--why`; the precision weighting already leans on the research then. The calibration file
records `window_days`, how it was chosen (`auto`, `given` or `fallback`), the fix delays (count,
median, 75th and 90th percentile in days) and how many changes the window left out.

For the findings measured per file (swallowed errors, configuration gates, I/O, paired state),
`fp calibrate` also moves the flag threshold off the top 5% when a percentile band of the metric
(50th, 75th, 90th, 95th) is fixed later more often, beyond the controls. Four bands are tried,
so a band must clear zero by 2.24 standard errors (the 5% level shared four ways), not 1.28: on
simulated repositories with no real effect the threshold moved in under 5% of runs, not about a
quarter. The threshold is the band's cutoff, a value of the metric as measured over changes (a
change's worst file), and a file is flagged at that value or more, not at a share of the files.

`fp plan` and `fp review` combine the calibration with the research, each weighted by its
certainty for the later-fix part of a purpose: a repository with little history follows the
research, one with much follows itself; `fp plan --why` shows both. `--dry-run` prints the
table without writing. When the calibration's commit is gone from the history, or 100 changes
(or 30% as many as it measured) have landed since, `fp plan` and `fp review` say once to run
`fp calibrate` again.

**`fp validate`** asks whether the verdicts predict outcomes: on changes fp hasn't seen, do
the ones it says *consider refactoring first* get fixed later more often than the ones it says
are fine? It walks the default branch's first-parent history a period at a time: a week by
default (`--period week`, Monday 00:00 UTC to the next Monday, labelled by its Monday,
`YYYY-MM-DD`), or a calendar month (`--period month`, labelled `YYYY-MM`). `--from` and `--to`
give the first and last periods to validate as a date (`YYYY-MM-DD`, or `YYYY-MM` for that
month's first day; the period that date falls in). It samples the span from `--since YYYY-MM-DD`
to HEAD, measuring at most `--per-week N` changes per calendar week (default 25), chosen evenly
by commit order within the week, deterministically: a busy repository is covered by time instead
of by its newest thousand changes. Without `--since`, the span starts far enough back that the
earliest validated period has its window and its calibration's 30 changes behind it, estimated
from the fix delays (for `--from` that period, and otherwise from the start of history).
`--max-changes N` keeps the old bound: measure only the newest N changes, with no per-week
sampling. SZZ's fix pairs still come from every commit, so sampling leaves each measured
change's `fixed_later` unchanged. For each period it calibrates
on what was known before the period started — only changes made before it and only fixes
committed before it, the window chosen as `fp calibrate` chooses it (`auto`) — so a fix made in
or after the period never reaches the calibration that predicts it; every measured change in the period
gets the verdict `fp review --base <parent>` would give it with that calibration and the default
`[decide]` purposes; and its outcome is whether a fix within the period's window blamed one of
its commits, judged with the whole history (the fixes after the period are the label, never an
input). A change younger than the window is left out, as in `fp calibrate`. The report gives the
span's dates, how many changes it had and how many were measured, and a skipped period says
which flag would help (for example `history covers 21 days, window 191: use --since 2026-01-01`).
Each period runs
three ways: the research priors alone, the calibration alone, and the two combined (the verdict
fp gives today). The report gives the total first, for each mode: the
change count, CONSIDER's and FINE's later-fix rates with Wilson 95% intervals and their ratio;
then one line per period for the combined verdict (research and calibration per period are in
`--json`), and per finding over the total its later-fix rate with and without it and the AUC of
its strength as a score (a change scores that period's strength where the finding fired and 0
where it didn't). Periods with fewer than 20 changes are pooled into the total and flagged.
`--json FILE` writes the span, every validated change (its period, its verdict in each mode, the
findings that fired with their strengths, whether it was fixed later) and every period's
statistics under each mode.

Dates are when a change *landed*, not when it was written: a change's time is its first-parent
commit's committer time (the merge's, for a merged branch), and a fix's is the time of the
first-parent commit that brought it in, so a fix written before a period but merged after it is
not known at the period's start. The "complex function" threshold (the top 1% of branches, at
least 10) each period's verdicts use is measured from the code as of the last commit that had
landed before the period, never from today's. `fp calibrate` dates its changes and fixes the
same way.

`--exclude-source SOURCE` (repeatable) leaves prior studies out of the research and combined
verdicts (not out of the calibration, which is the repository's own): any source in `priors.toml`
whose name contains the text, ignoring case (`--exclude-source "note 19"`, `--exclude-source
beads`). Use it to validate on a project that supplied priors, so its changes are not judged by
priors fitted to them; a name that matches no source is an error, and the report lists what
was left out. It is slow on big histories: each measured change is
checked out and measured once, one tree per period is measured for the threshold, and SZZ runs once (both serve every period); use `--per-week` and
`--since` to bound a large repository, as stepping by week only repeats the filtering and the
correlations.

**`fp show <file>...`** measures the repository around the files a change will
touch (the nearest directory with `.git`, or `--root`) and starts with **read
these first**: the files to read before the change, best first, with why
(`--read-first N`, 10 by default). Then for each file it prints the overview's
findings about it, its size, complexity, coupling and git history, the files it depends on and the files that depend on it, every
other file within reach, and its functions with their cognitive and
cyclomatic complexity, tokens, imported/local names and definition span.
`--json` gives the same for a program.

**`fp check`** takes limits and prints each file or function past one, then
exits 1 (0 when all are within, 2 on an error). Limits: `--max-file-tokens`,
`--max-function-tokens`, `--max-cognitive`, `--max-branches`, `--max-reach-tokens`,
`--max-cycle-size` (1 forbids cycles), `--max-imported-names`.
`--findings KIND,...` also fails on the overview's findings of those kinds
(`cycle,undeclared`, or `all`); it reads git history and agent activity like
`fp` does. At least one limit or `--findings` is required. `--json` prints
`{"violations": [...], "findings": [...]}`.

### Configuration

fp's code holds only language and tool conventions, and those as defaults. A repository's
own rules go in `footprint.toml` at its root (or a file `--config` names); every key is
optional, and these are the defaults or examples:

```toml
[paths]
exclude = ["tests/fixtures/", "docs/assets/vendor/"]   # on top of --exclude

[tests]
dirs = ["tests", "test", "__tests__", "testdata"]   # files under these are tests
files = ["**/*.stories.ts"]                         # and files matching these (globs)
mirror_dirs = ["unit", "integration", "functional", "e2e"]
generic_names = ["mod", "lib", "main", "common", "tests", "test", "__init__", "conftest"]
max_steps = 3              # how far a test named for a file may sit from it
wrapper_max_tokens = 150   # a thin wrapper's size, in tokens of code
wrapper_max_functions = 1

[couple]
global = ["Cargo.lock", "package.json", ".github/"]   # files every build reads (fp couple); this replaces the default list

# dead_definitions and dead_density count high and medium items; dead_low is its own number (note 34)
# precision: about 6 in 10 reported Python items (high+medium) were dead, 4 of 5 high in Rust clap; a name reached through a registry or a string is the usual wrong one (note 34)
[dead]
kind = "library"                 # library | application: instead of what fp infers (note 34)
roots = ["src/plugins/*.py", "src/hooks.py::on_start"]   # more roots: a glob (every definition of the files) or glob::name

[selection]
tool = "determinator"                  # determinator | nextest-rdeps | cargo-test
rules = "ci/determinator/rules.toml"   # the determinator's rules file
ci = [".mf/workflows", "ci"]           # more files or directories CI's commands are in

[beads]
branch = "agent/{id}-"   # where a branch names its issue; {id} is a Beads id (wk-6ynry.12)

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
skip = ["example/", "examples/", "bench/", "benches/", "fixture/", "fixtures/", "testdata/"]   # the default

[guidance]
files = ["docs/defect-shapes.md"]   # markdown blocks guarded by <!-- trigger: {json} -->

[[guidance.block]]
title = "Path keys"                  # inline block: title, text, and what fires it
text = "Key maps by relative path, not by resolved path."
paths = ["clients/path-*.ts"]        # gitignore-style globs from the repository root
diff = 'PathKeyedMap|path\.resolve\('   # regex over added lines
# always = true                      # fires for every file list or change
```

`[copies]` sets the advice on copies ("whoever changes this function should look at that one
too"). It is **off by default**: on our own three repositories the first reader found 33 of 40
pairs right (31 with a second reader's verdicts on 16 of them), on two other projects 7 of 20
(5); see docs/research/37-advice-on-copies.md. With `advice =
true` a pair is advised when the shared run is at least 80% of the shorter function's tokens
(one cut, in `src/clones/advice.rs`). The reading counted pairs before the next rule existed: a
closure and the function around it that say the same thing are one finding, and the plan names
the pair with more tokens in its shorter function, so the 33 of 40 was not measured after it.
`skip` lists gitignore-style paths whose copies are never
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

`[guidance]` holds triggered guidance blocks: project-specific text shown when a file list
or a change matches it. Inline blocks are `[[guidance.block]]` tables with `title`, `text`, and
at least one trigger: `paths` (gitignore-style globs from the repository root: a bare name
matches at any depth, a leading `/` anchors it at the root, a directory pattern matches the
files under it, and `!` negates; brace alternatives such as `src/*.{ts,tsx}` also work (our one
addition to gitignore), and unlike git a `!` pattern can bring back a file under an ignored
directory), `diff`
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

Without `[selection]`, fp finds a determinator rules file by what it holds (`[[path-rule]]`
tables) and CI's commands in every forge's workflow directory (`.<forge>/workflows`), `ci/`,
`scripts/` and the usual root files. Paths a benchmark's images give the agent's checkout
(SWE-bench's `/testbed`) are passed to the commands that read those runs:
`--checkout-alias`.

### For agents

Before changing files, `fp plan FILE...` says whether to consider refactoring them first,
what else the change will likely need and where to test it, in a few lines; `--where` and
`--why` drill down. Then `fp show <files>` says what to read first. The list is
the files the changed ones depend on and the files that depend on them,
ordered by what agents actually read when making changes (measured with `fp
mine reads` on agent sessions): files linked to several of the changed files,
files that both use and are used by one, files in the same package or
directory, and large files come first; files only two edges away are left
out, since agents seldom read them. In those sessions the order put about 40%
of the files agents went on to read in the top five, against 12% for plain
dependency order: top-5 precision on wicket's sessions, as `fp mine reads` prints
it in its comparison of orderings (the rule is `reading::rule`); the same
comparison on footprint's and microforge's sessions gave a larger gain, whose
numbers the fp-k19 study did not record. For each file,
"depends on" is what its code calls into, "used by" is what a change can break,
and the reach is the upper bound. Its functions table points
at the ones most entangled with other files (high imported/local) or hardest
to follow (cognitive). `fp check` with the project's limits is a cheap gate
before pushing: it reads a 900-file repository in about half a second.

### Limits of the numbers

- The graph is built from the paths given. `fp crates/foo` sees its sibling
  crates as libraries, and undercounts reach and cycles; measure the whole
  repository and narrow with `--exclude`.
- Reach follows every dependency edge. In Rust a crate root that re-exports its
  modules is not a hub: `use crate::Item` is an edge to the file defining
  `Item`, followed through `pub use` (plain, aliased, grouped or glob) in
  `lib.rs`, `main.rs` and `mod.rs`, so cycles and reach don't run through the
  root. Items the root defines itself (`Ledger` in `lib.rs`) keep their edge to
  it, and two modules that really use each other are still a cycle. A
  TypeScript `index.ts` that re-exports its modules still puts the whole
  package within two hops of anything that imports from it.
- A Go import is an edge to every file of the package, and files of one
  package have no edges between them, so Go's coupling and reach aren't
  comparable with the other languages'.
- Locality counts names used directly. Calls through `self.`/`this.` and Go
  names from sibling files of the same package aren't counted, so Go's
  external ratio understates.

## What each finding is for

fp's goal is guidance for making a project cheaper for coding agents to work on:
fewer tokens read and fewer turns per change. Each finding answers one of four
questions, and says how well its answer is supported by fp's own measurements
on agent sessions and git histories (`fp mine reads`, `fp mine agents`,
`fp mine szz` + `fp mine report`; notes in [docs/research/](docs/research/)):

| Purpose | Question |
|---|---|
| `reading` | How much code does an agent read to change it? |
| `spread` | How far does a change to it spread to other files? |
| `rework` | How likely is a change to it to need fixing later? |
| `testing` | How many tests does a change to it make CI run that it can't affect? |
| `health` | Is it hard to work on, whatever agents do? Not shown to affect agents' cost. |

| Finding | Purpose | Support | Why |
|---|---|---|---|
| `read_heavy` | reading | observed | What agents read in this repository. |
| `model_outcomes` | rework | observed | This repository's merged beads in the file's area (its package, else its top directory), by the model that did most of the work (`fp report models`, from the `outcomes` table that `fp mine outcomes --into-db` fills): shown only where one model's first-pass rate (merged with no changes round and no CI failure) is above another's with their 95% intervals apart, each with at least 5 beads. It gives the counts and rates, and says how many of the area's beads were assigned by the split rule (`assigned:split`) rather than chosen: beads sent to the stronger model because they looked hard make it look worse, so a difference among chosen beads may be selection. Route beads touching the area to the model that passes first time, or leave the choice open. It is about routing, not about the file needing attention: `fp show` prints it for each code file in the area, the overview once per area under "Models by area" (`area_findings` in `--json`), and it never moves a file in the overview's ranking. |
| `unfocused_reads` | reading | observed | When agents change the file, the share of what they read in it that lies outside the code they change (from 3 tasks with recorded lines; the hook records changed lines). It describes where reading goes; splitting only helps where the parts read apart also change apart. |
| `wide_reach` | reading | strong | Agents read within a change's dependencies and dependents (fp's reading list): 44–92% of code reads per SWE-Gym repository (OpenHands runs), 95% on wicket. Direct dependencies alone hold about half (research note 07), so the reading list, not the dependencies, is what agents follow; reach also predicts how far changes spread (wicket history). On wicket a change cost more tokens the more dependencies its files had (+0.19 beyond its size; research note 13). |
| `large` | reading | strong | In larger files agents read more of the file before editing but not more in total: they read correspondingly less of other files (10 SWE-Gym repositories, `fp mine context --ranged-only`), so a split moves reading rather than removing it unless the parts change separately. Tasks changing larger files took more turns (+0.36) and tokens (+0.30) beyond the task's and the repository's size in SWE-rebench's Python tasks (n = 110, 36 agent configurations), not beyond noise in its other languages (`fp mine tokens`, research note 08): a large file costs round trips more than reading. |
| `inline_tests` | reading | not shown | Inline test size didn't predict agents' cost; test code went with less rework. |
| `imports_function` | reading | not shown | Imported names didn't predict agents' cost. |
| `co_change`, `ripple` | spread | observed | This repository's history. `co_change` names the code files it changes with most often (tests aren't partners) and whether they are in another module. On wicket, tasks whose edits spanned more modules took more turns (+0.26) and more reading after the first edit (+0.22, at the noise threshold; research note 09), beyond files and edits; more files within one module didn't (`fp mine loops`). |
| `over_selection` | testing | moderate | The repository's test selection as fp models it from its CI (`fp show` says which: determinator, nextest `rdeps`, `cargo test`; it agreed with wicket's own on 150 of 150 files), against the tests a change can affect by fp's static graph: imports (`#[path]` modules through their names), `include_str!`/`include_bytes!`/`include!` of a literal path, a child module's `impl` blocks through the module declaring it, a crate root through every use of its crate (re-exports resolve past it), and a package's `build.rs` through its crate roots. `#[cfg(test)]` modules are test code and aren't flagged. Packages the selection's own rules mark for a path (a determinator path rule naming the crates that read it) count as affected. When a package that can't be affected lists the file's package as a dependency but imports none of its code, the finding names it: remove the dependency. A binary gets its own advice: a package of its own. Only Rust files are flagged: what reads a script or a page inside a crate is out of the graph's sight. An example or benchmark, a target of its own, affects no test: the move is a path rule. It names the selected packages none of whose tests reach the file, and their test files. A file compiled only under a `cfg` no test build sets (`#[cfg(kani)] mod proofs;`) can affect no test, its own package's included: the move there is a path rule in the selection, not a restructure. The graph doesn't see files read at run time or other packages' binaries a test runs, hence moderate, not observed: check before moving code. At most 2 files per package and 10 in all, most changed first. With `--test-timings junit.xml` (nextest's JUnit report) it also says how many of the selected tests' seconds the unneeded packages take. |
| `module_co_change` | spread | observed | This repository's history: modules (manifest directories) whose code changed together in 5 or more commits covering at least half of the less changed one's; on its directory, naming the other. On wicket, changes spanning more modules took more turns and more reading after the first edit. Merge, or move what they share into a module of its own. |
| `split_point` | reading | observed | This repository's history at function level: for large, often changed files (the 10 most changed), the groups of functions that never changed in the same commit, each changed in 3 or more; split between them. Sweeping commits (more than half the functions) are left out. Function spans per file version are cached in `~/.cache/footprint/spans`. |
| `two_way` | reading | weak | Agents read the two-way neighbours of a changed file (it depends on them and they on it) more often than its direct dependencies: in 9 of 11 SWE-Gym repositories (typically 2–4 times), and 3.7 times on wicket (37% against 10%, research note 09). Names the other files; cut one direction or merge. A Rust module and the modules it declares are not two-way neighbours, and neither are files that import each other only in `#[cfg(test)]` code. On wicket a change cost more tokens the more two-way neighbours its files had (+0.28 beyond its size; research note 10). |
| `hub` | spread | not shown | Dependents didn't predict change spread or SWE-Gym agents' cost; on wicket alone, a change cost more tokens the more dependents its files had (+0.26 beyond its size; research note 10). |
| `cycle` | spread | not shown | Cycle size didn't predict agents' cost consistently. |
| `churn` | rework | observed | This repository's history. |
| `untested` | rework | weak | Files with more test code were fixed later less often (wicket). |
| `complex_function` | reading | not shown | A function with many branches for its length: branches (cyclomatic) in the repository's top 1% (at least 10), and more branches per line than the repository's median. Tasks changing such functions took more turns and tokens beyond the functions' length and the task's and repository's size (SWE-rebench, 243 tasks, +0.17; +0.28 outside Python, within noise in Python; `fp mine tokens`, research note 08). On wicket, changes touching such functions were also more often fixed later by a bug fix (+0.21 beyond the change's size; not shown on microforge, with few fixes; `fp mine waste`, research note 10). Cognitive complexity and exit points predicted nothing once length was held, and complexity didn't predict reading or rework, except in Beads, where the changed functions' cognitive complexity predicted later fixes (+0.14 beyond the change's size and date; research note 20; barely in the craft workspaces, note 19). |
| `paired_state` | rework | moderate | Paired operations (open and close, lock and unlock, begin and end on one object) in the repository's top 5% (at least 2). In five agent-built Rust workspaces, changes to such files were fixed later more often (+0.12 beyond the change's code files, lines and date; 2,220 merged pull requests, research note 19) and closed unmerged more often (+0.06); on SWE-bench guarded pairs went with agents failing (note 14); +0.04 in Beads and −0.04 in bun (notes 20, 21): pooled over those five studies it is +0.05 ±0.03, confidently above zero by a hair (0.001 at 90%), so it decides verdicts, though weakly (`priors.toml`). Outcomes measured on the same or overlapping changes (one sample) count as one study. Keep each pair in one function or behind a guard. |
| `swallowed_errors` | rework | strong | Errors discarded unhandled (Rust `let _ =` other than `write!`/`writeln!`, `.ok();`; Python `except: pass`; empty TS/JS `catch`; Go `_ =`) in the repository's top 5% (at least 3). Changes to such files were fixed later more often: Beads +0.16 beyond the change's size and date (835 merged pull requests, note 20), the craft workspaces +0.06 (note 19); in bun they drew more review-bot findings (+0.10, note 21). |
| `config_gates` | rework | strong | Configuration or feature gates in the repository's top 5% (at least 3): a change has to hold under each. Beads +0.18 for later fixes beyond the change's size and date (note 20), the craft workspaces +0.05 (note 19); bun +0.07 for review-bot findings (note 21). |
| `external_io` | rework | weak | Calls to databases, processes, the network or files in the repository's top 5% (at least 5). Changes to such files were fixed later more often in Beads (+0.14 beyond the change's size and date; note 20) but not in the craft workspaces or bun (+0.01 each; notes 19, 21). Pooled, the research is too mixed for it to decide `fp plan`'s or `fp review`'s verdicts (`priors.toml`); it shows as a note. Keep the I/O at the edges, apart from the logic. |
| `wide_change` | rework | strong | A change (not a file; for `fp review`) touching more code files fails and is fixed more often: SWE-bench agents fail 42% of one-file fixes, 72% of two-file and 85% of three-or-more, also with lines held (note 18); later fixes and review findings follow code files in the craft workspaces, Beads and bun, and review rounds in AIDev (notes 18–21). The packages a change spans add nothing once its files are held. Per line, larger changes cost less (note 18): know the files a change needs before starting rather than splitting it. |
| `undeclared` | health | fact | A fact about the code. |

*Observed* findings report what happened rather than predict it, and *fact* is a fact about the
code. The other labels come from the numbers: a finding's studies of its purpose's outcomes
(tokens and turns for a reading finding; later fixes, send-backs, changes requested, CI
failures, review findings and failures for a rework finding) are pooled into one strength, and
*strong* is confidently above zero from two or more studies that agree, *moderate* confidently
above zero otherwise, *weak* above +0.05 without confidence, and *not shown* measured with no
effect. The labels are revised as fp measures more: `priors.toml` holds the studies, and
[docs/decision-model.md](docs/decision-model.md) says how supports and verdicts are decided.

## Checking the metrics against real changes

```sh
fp mine git REPO > commits.jsonl        # what each commit changed
fp mine join REPO --sample 100 > repo.jsonl   # edited files, metrics from before
fp mine report a.jsonl b.jsonl c.jsonl  # which metrics predict spread beyond size
fp mine sessions TRANSCRIPTS > events.jsonl   # what agents read and edited
fp mine sessions --harness pi ~/.pi/agent/sessions > events.jsonl   # pi's own sessions
fp mine sessions --into-db TRANSCRIPTS        # the same, into the database
fp mine sessions --harness pi --into-db --source box RUNS/*/state/pi/sessions   # each session once, however many copies (docs/data-loop.md)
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
[docs/datasets.md](docs/datasets.md) lists them and `scripts/datasets/get` fetches one.

`fp mine report` gives each metric's correlation with file size, the pairs of
metrics that are near-duplicates, and its correlation with how many other code
files the change edited, raw and with the change's and the file's size
controlled. That last column is the signal beyond size; the `failed` column
correlates the metric with each file's failed edits from the activity database
(`--db`, or the usual one if it exists), with the file's lines controlled. Pass
`--repo ROOT` (once per report file; one applies to all) to scope those counts to
a repository, or name each report file after its repository directory.

### Recording agent sessions as they happen

`fp hook` turns Claude Code hook calls into the same records, adding what
transcripts lack: the commit and dirty state when each task began, and the
files each task changed. It prints nothing, always exits 0, and takes about
20 ms. Records go to a SQLite database, `~/.local/share/footprint/footprint.db`
(see docs/events.md; `fp db stats`, `fp db export`, or plain SQL). `fp db branches
[--by-issue]` says what agents spent on each branch, or each issue (`[beads] branch` above):
model calls, tokens and edits, each charged to the branch its task was editing then. `fp db
models` says the same per model, as main agent and as subagents. To turn it on
for every session, add to `~/.claude/settings.json`:

```json
{
  "hooks": {
    "SessionStart":     [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "PostToolUse":      [{ "matcher": "*", "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "Stop":             [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "SessionEnd":       [{ "hooks": [{ "type": "command", "command": "fp hook" }] }]
  }
}
```

## Install

Each commit on main is built by CI (`.mf/workflows/build.yml`) and published on mf as version
`<commit>` of the package `fp-main` (`fp`, `fp.sha256`, and `fp.sig` for signed builds), linked
against the glibc of wicket's agent image. Because a publishing job on main runs as main's
workflow had it before that merge, the merge that added signing still published an unsigned
package; the next commit merged to main is the first published with `fp.sig`. Download and verify
a build:

```sh
commit=<commit on main>
mf package download fp-main "$commit" fp -o fp
mf package download fp-main "$commit" fp.sig -o fp.sig
python3 scripts/ci/verify-release fp fp.sig --commit "$commit"
```

`scripts/ci/verify-release` works offline (Python 3 standard library only) against the pinned key
`release-signing.pub`, a copy of microforge's `deploy/release-signing.pub`; it checks the
signature, the file's sha256 and name `fp`, and the claims repo `footprint`, ref
`refs/heads/main`, environment `mf-ci` and commit. The script's docstring covers pin rotation
and why `mf release verify` alone is not enough (it prints repo, ref and environment but does not
refuse another repo's signature made with the same key). CI runs `scripts/ci/test-verify-release`
in the format step to check the verifier.


```sh
cargo install --path .   # or: cargo build --release; cp target/release/fp ~/bin/
```

It honours `.gitignore`, reads files in parallel, and parses each file once
(tree-sitter, through [big-code-analysis](https://crates.io/crates/big-code-analysis)).
Its design follows [ast-metrics](https://github.com/Halleck45/ast-metrics):
per-language import extraction and resolvers feeding one graph.

## What it measures today

Per file: bytes, source lines, lexical tokens, and the highest cognitive
complexity of any of its functions. Metrics that only restate size or other
fields were dropped: line breakdowns, summed complexity, instability (see
docs/research/01-agent-cost-of-code.md); bytes and lexical tokens both stay
until mined agent data decides which tracks reading cost better.

Tests are code with their own job, measured alongside it rather than mixed in.
Every file and function is code or test: test files by their language's
conventions (judged within the project measured), and Rust's inline tests
(`#[cfg(test)]` and `#[test]` items) by the lines they span. Each file's size is
code plus tests; rankings and `fp check` look at code unless given
`--include-tests`. Tests are linked to the code they test: inline tests to
their file, a test file to what it imports, a Go package's `_test.go` files to
the package, and a test named for a file (`test_x.py`, `x.test.ts`, `x_test.ts`,
a Rust `tests/x.rs` or `src/tests/x.rs`) to the nearest code file of that name:
fewest directory steps apart (counting a `tests/` tree that mirrors the code's
as beside it), at most 3, with no tie; Python and TypeScript also take the only
file of that name in the repository. A test of a thin TypeScript wrapper, a
small file that imports a name and exports or extends it again
(`define('x-card', Card); export { Card }`), tests what it wraps too. Each file
then says which tests test it, which a change can affect at any distance, how
many code and test files depend on it, and its reach counted in code alone.

Per type with two or more methods that take the instance (a Rust `struct` or `enum` with its
`impl` blocks in the same file, a Python or TypeScript class, a Go type with its methods):
cohesion, LCOM4, how many groups its methods fall into when two methods are joined by a member
they both use (`self.x`, `this.x`) or by one calling the other. Methods that use no member are
counted apart. A type of two groups sharing nothing is two types in one.

Per file, counts from its syntax tree (inline tests left out): calls that can abort (`unwrap`,
`panic!`, `assert`, `throw`), errors dropped (`let _ =`, a bare or empty `except`/`catch`, Go's
`_ =`), concurrency (awaits, spawns, locks, channels, `go`), clock and randomness calls, loose
types (`any`, `interface{}`, `serde_json::Value`, unannotated Python parameters), comments
stating a rule (`must`, `never`, `before calling`), the share of its exports with a doc
comment, whether its name matches an item it declares, and names looked up at run time
(`getattr`, `import_module`, reflection, `eval`). Its line noise too: lines over 200 characters, embedded data blobs
(long base64 or hex strings), and whether it uses generated code (`include!` of a build
script's output, generated protobuf modules). And the distinct build or run configurations its code depends on: Rust
`cfg` predicates, Go build constraints, environment variables read (`os.getenv`,
`process.env`), `sys.platform`. And the share of its lines (trimmed, eight characters or more) that occur
more than once in it, where an exact-string edit's old text may not be unique. Per file from its literals: key-like strings
it shares with code files no import path links it to (a config key, an event name, an API
field both sides spell out), and particular numbers it shares with other files. Measured only, as candidates
(research note 12).

Comments too, measured only, inline tests left out: their lines per code line (`comment_density`,
a trailing comment counting as code and a doc comment's lines here too, and per function in
`fp --json`), doc-comment lines (`doc_comment_lines`: Rust `///`, `//!` and `/** */`, JSDoc, and
Python docstrings) and their share of its non-blank lines (`doc_comment_density`), how many say
the code they sit beside or below again — at least `RESTATING_MIN_WORDS` (2) content words, at
least `RESTATING_SHARE` (60%) of them on that statement, doc comments directly above an exported
item left out (`restating_comments`) — and how many name a code identifier (in backticks,
`snake_case`, `camelCase`, or with a `(`) the file's code and imports don't mention
(`stale_comments`). What a change adds in comment-only lines (`comments_added`, the same comment
test SZZ leaves out of the lines it blames) and their share of the code lines it adds
(`comment_share_added`, absent from a change adding none) are change-level measures like the
names it brings in, scored by `fp mine tokens` and `fp mine waste` and in `fp calibrate --dump`.

Type escapes, assertions and suppressions (fp-8sv.21.1), measured only and kept apart because
they mean different things, inline tests left out. **`type_escapes`** are types and calls that
give checking up: TypeScript's `any` (annotations, `as any`, `<any>`, `any[]`, generic arguments),
`Function`, `Object`, `{}` and `x as unknown as T`; Python's `Any` in an annotation, `object` as a
parameter's type and `typing.cast(...)`; Go's `interface{}`, `any` and `unsafe.Pointer`; Rust's
`unsafe` blocks, `transmute`, `dyn Any` and `downcast`, `downcast_ref`, `downcast_mut`.
**`type_assertions`** are the programmer saying what the checker can't see: TypeScript's `x as T`
(not `as const`) and non-null `x!`; Go's `x.(T)` without the ok form (`v, ok := x.(T)` and a type
switch can't panic); Rust's numeric `as` casts (`unwrap` and `expect` stay in `panics`). `x as any`
is both an escape and an assertion; `x as unknown as T` is one escape and no assertion.
**`type_suppressions`** are the checker told to be quiet: TypeScript's `@ts-ignore`,
`@ts-expect-error`, `@ts-nocheck` and `eslint-disable` of `no-explicit-any` or `no-unsafe-*`;
Python's `# type: ignore`, `# pyright: ignore` and `# mypy: ignore-errors`; Go's `//nolint`;
Rust's `#[allow(...)]`; one per comment or attribute. Each is counted per file and per function in
`fp --json` (`type_escapes`, `type_assertions`, `type_suppressions`), with a density per 100 code
lines (`type_escapes_density`, …; absent without code lines), and is a file metric in `fp mine
agents`, `loops`, `waste` and `tokens` (a change's worst file). What a change adds
(`type_escapes_added`, `type_assertions_added`, `type_suppressions_added`) is counted from its
added lines read as source (inside a class, impl, function or `if` when they don't parse alone), so a construct a hunk cuts in two may be missed; it is scored by `fp
mine tokens` and `fp mine waste` and in `fp calibrate --dump`. The defaults are each language's
conventions; `[typing.<language>]` in `footprint.toml` replaces any of them (see Configuration),
and a project's own rules never live in fp's code. Whether the project runs strict checking is
a project-level value, `strict_typing` in `fp --json`, for each of TypeScript (a `tsconfig*.json`
at the root, or one it extends, with `strict` or `noImplicitAny`) and Python (mypy `strict` or a
`disallow_any_*` flag in `pyproject.toml`, `mypy.ini`, `setup.cfg` or `tox.ini`; pyright's strict
mode in `pyproject.toml` or `pyrightconfig.json`) it has code in, with the settings that make it so
(`by`). Kotlin and Java aren't read by fp, so aren't measured. Nothing here says a count is bad
(research note fp-8sv.21.2 decides that).

Interface degrees of freedom (fp-8sv.19), measured only: how many independent choices a caller
must make, or can get wrong, to use an exported function or method, and to construct an exported
struct or class. Per parameter, by looseness: a precise type (a domain type, an enum, a newtype)
`DOF_PRECISE_PARAM` = 1; `bool` `DOF_BOOL_PARAM` = 2 (a hidden mode); a free string (`&str`,
`str`, `string`), `any`, `interface{}`, `object` or an untyped Python/JavaScript parameter
`DOF_LOOSE_PARAM` = 2; `Option`/`Optional`/`T | None`/`?` or a nullable TypeScript union adds
`DOF_OPTIONAL_PARAM` = 1 and a default value adds `DOF_DEFAULTED_PARAM` = 1; `*args`,
`**kwargs`, a rest or variadic parameter `DOF_REST_PARAM` = 3. An order rule adds
`DOF_ORDER_RULE` = 2: the function is part of a paired operation (`paired_operations`), a
sequential pair (`sequential_pairs`), or has a rule comment directly above it naming another
of the file's functions. An exported type's construction surface is one more interface item:
the public fields of a Rust struct or Go struct type (struct or composite literal), or the
public fields of a Python or TypeScript class not already named by its constructor's
parameters; constructors (`new`, `NewX`, `__init__`, `constructor`) and builder setters
returning `Self`/`this` are exported methods too. Per file: `interface_dof_sum` (all exported
interface items summed), `interface_dof_max` (the largest), `bool_params` (boolean parameters
of exported functions and methods, counted apart) and `dof_per_export` (sum per exported
interface item; `None` without one); per function its own `interface_dof` (0 when not
exported), listed by `fp show FILE`.

Statefulness (research note 14), per type and file: methods that change the instance outside
its constructor; sequential coupling, the (writer, reader, member) pairs where one method writes
a member outside the constructor and another reads it, and those whose reader branches on it
(`if self.ready`, `match self.state`, `self.conn.is_none()`); the most state flowing through one
method (members read times members written); pairs of functions named for paired operations
(`open_x`/`close_x`, `start`/`stop`, `lock`/`unlock`); global mutable state, where defined
(`static mut`, lock, cell and lazy statics, `thread_local!`, Python `global`, module-level
`let`/`var`, Go package `var`s) and where used: globals defined in other files that its code
uses, and the files it shares one with (common coupling); and external state, calls that
touch files, sockets and the network, databases, or other processes, each counted apart.

Per function, named with the classes, impls or modules around it: its line
span, source lines, lexical tokens, parameters, cyclomatic and cognitive complexity, and
nesting depth: the most control blocks (conditionals, loops, `match`, `try`, `with`) open around
any point in it, an `else if` chain counting as one level and a closure starting again. Branches
count the ways through, depth how far decisions enclose one another: a flat `match` of twenty
arms has depth 1.

Per file, from git history (whenever the path is in a git repository, in
`fp --json` and `fp show`): how many commits changed it, how many files changed with it in at
least two commits (and how many of those are in other modules), and when it
changed, how often a file depending on it changed too. Also its distinct authors (by
email, bots left out: where agents commit under one person's name this says nothing), the days
since its first and last change, and how scattered its co-change partners are (the entropy, in
bits, of its co-changes over them: 0 for one partner). And the code files it changes with
(in at least two commits) that no path in the dependency graph links it to, either way:
coupling an agent can't find by following imports. Merges, commits of more
than 50 files, bots, lockfiles and vendored paths are left out; renames are
followed. `fp mine git` prints the commits themselves.

Per function, from the names it uses (no studied tool measures these):

- imported names: distinct names it uses that an import brings into the file;
- local names: distinct names it uses that the file declares at top level;
- external ratio: imported / (imported + local), how much of what it uses an
  agent has to look up in other files;
- definition span: the mean distance in lines from the function to the
  top-level definitions it uses.

A use is an identifier in an expression or type: not a member (`x.attr`), not
the end of a path (`a::b`), not a definition's own name, not an import. There
is no scope analysis, so a local that shadows a file-level name counts as it.

Per file, from the dependency graph:

- the files it depends on, and afferent and efferent coupling (how many files
  depend on it, how many it depends on);
- third-party libraries it imports, and imports that name no analysed file;
- test-only imports kept apart: a Rust `use` or path inside `#[cfg(test)]` code or a `#[test]`
  function (in a file that isn't itself a test file) is a *test edge*, not a dependency: it is
  left out of the file's dependencies, afferent and efferent coupling, cycles, reach, two-way
  neighbours and rebuild radius. It still counts for the other file's test dependents, and a
  change to the imported file still affects the importing file's inline tests (it goes on only
  through test edges and test files, since tests use helpers in other files' test code, never through
  production edges: the tests of files that use the importer's code aren't affected through it). An import written
  in code as well as in tests is a dependency. Test files' own imports were always test edges;
  Python, TypeScript and Go have test code only in test files, so they need nothing more;
- the size of the dependency cycle it is in;
- reach: the lexical tokens in the files within `--hops` edges (`fp show`
  lists the files);
- whether nothing declares it (a Rust file no `mod` names isn't compiled,
  unless a build script or `include!` brings it in).
- its rebuild radius: the packages (nearest directory with a package manifest) holding it or a
  code file depending on it at any distance, which a change makes rebuild;
- its tests' reach: how far its nearest test is (0 inline or in the same directory, else
  directory steps, a mirrored `tests/` tree counting as beside it), the tokens of its smallest
  test, and how many of its tests assert against stored output (snapshots, golden files);
- name ambiguity: the names its code uses that two or more other files declare at top level,
  and how many files declare each name it uses on average (a grep for a definition finds that
  many);
- its interface: the items it exports (Rust's `pub` items, not `pub mod`; TypeScript's and
  JavaScript's exports; Python's top-level names without a leading `_`; Go's capitalised
  names), and how many of those other files import by name. A whole-module import names no
  item, so that count is a lower bound.

Rust imports are resolved without running cargo: crates by each package's
`Cargo.toml` (its dependencies, renamed, inherited from the workspace or
patched, and its `[lib]` and `[[bin]]` paths; a crate name no dependency
declares is the only analysed crate of that name), modules by path or
`#[path]` (the modules under a `#[path]` file follow it), a path starting
with a module or type declared in its scope (an inline `mod x {}`) as that
item, `use` paths by longest module prefix, re-exports (named,
aliased, grouped and glob) followed to the defining file, also for an item
named inside a longer path (`crate::Kind::A`). `mod` declarations count only for finding
undeclared files, not as dependencies. Known gaps: fully qualified paths
with no `use` make no edge.

Python modules are named from the packages (`__init__.py`) above a file and
the project root (`pyproject.toml`, `setup.py`, `setup.cfg`; a leading `src/`
is dropped). `from m import n` is the submodule `m.n` if there is one, else
`m`, with re-exports in `__init__.py` followed. Relative imports are found by
directory, so they reach through namespace packages. Imports that don't resolve
are the standard library (CPython's own list), a library, or, under one of the
project's own top-level packages or a namespace package the importer is in,
unresolved. Imports done through `importlib` aren't seen.

TypeScript specifiers resolve as the compiler does for relative paths
(`./x.js` may be `x.ts`; a directory is its `index` file), through the nearest
`tsconfig.json`'s `paths` and `baseUrl` (following `extends`), `package.json`
`imports` (`#x`), build output a tsconfig's `outDir` names that isn't in the
repository (`../out/gen/src/x.js` is the file `src/x.ts` under its `rootDir`;
the tsconfig's own directory when it sets none), and by the `package.json` name of the workspace's own packages
(their `exports`, `types` or `main`, with `dist/` read as `src/` when nothing is
built). A named import goes through re-exports to the file defining the name,
renames included; `export *` never passes on `default`. `require()`
and `import()` with a literal module count. Node's built-ins are the standard
library; an import of an existing file footprint doesn't read (a stylesheet,
a `.vue` file) is neither an edge nor unresolved. `.js` files aren't read yet.

A Go import names a package, which is a directory: the edge goes to each of
its non-test files. Packages are named by the nearest `go.mod`, so the
modules of one repository resolve to each other. Otherwise a path under the
file's own module is unresolved, one whose first element has no dot is the
standard library, and a library is named by the module `go.mod` requires.
Files a build constraint keeps out of every build (`//go:build ignore`) are no
package's. Files of one package use each other without imports, so
there are no edges between them.

"Lexical tokens" are the parser's tokens, not an LLM tokenizer's: they track
size, but are not a context-window cost.

## Build

```sh
cargo build --release   # binary at target/release/fp
cargo test
```

MIT licensed. big-code-analysis, a dependency, is MPL-2.0. The code and tests that follow other projects, and the licences of every crate in the binary, are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md); `fp license` prints them.
