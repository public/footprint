# Commands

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
([data-loop.md](data-loop.md), section 5). In the overview, `plan`, `review`, `show`,
`couple` and `check`, fp itself opens no connection: it runs `git`, and it runs `mf`, for that
summary, only when `MF_URL` is set and `origin` is a repository on that forge (`$MF_URL/git/NAME`).
With `MF_URL` set and `origin` elsewhere, one line on stderr says that the summary is left out;
with no `MF_URL` or no `origin` it is left out silently. `--no-agents` or `FP_ACTIVITY=off` turns
it off.

It lists the files that need attention, each with *findings*: a statement,
the numbers behind it, and a suggested action. Each finding is tagged with its
*purpose*, the question about agents' work it answers, and how well that is
supported (see [What each finding is for](findings.md)). Files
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
Which purposes decide is configuration (`[decide] purposes` in [configuration.md](configuration.md)), rework by default: later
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

**Copies.** With `[copies] advice = true` (off by default, see [configuration.md](configuration.md)), `fp plan` names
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
[Research note 31](research/31-partner-cutoff.md).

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

How well the score ranks interfering pairs is in [research note 28](research/28-couple-backtest.md): footprint's own history holds one textual conflict and no failed combined build, too little to say, and the note names the data that would.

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
microforge too. No share did, so none is a cut-off. [Research note 31](research/31-partner-cutoff.md).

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
