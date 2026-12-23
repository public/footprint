# 30. Does read-first, fp plan and fp review guidance cut agents' tokens and turns? (fp-k19.4)

**This is a pilot: 12 runs, one model (deepseek-v4.1-flash through pi), one repository (footprint),
one run per task and arm. It is underpowered and cannot show a difference under about 30%. Read
the numbers as "the harness works and here is the spread", not as a result.**

## Stage 0: the read-first list against what changes touched (offline, no LLM)

`scripts/ab/readfirst-offline . 40`: the last 40 non-merge footprint commits that changed at least
two code files. Seed = the code file the commit changed most; truth = the commit's other changed
code files. A proxy: files a change touched, not files an agent read.

| | hits in top 5 (of 208 truth files) |
|---|---|
| read-first | 39 |
| plain dependency order | 25 |

The list found at least one truth file in 24 of 40 commits (51 hits in all 10 listed). microforge
is not on the forge, so only footprint was re-measured; the README's wicket 12% -> ~40% stays as cited.

## Pilot design

Four footprint beads (`scripts/ab/tasks/`): base = the merged change's parent; the prompt is a
behaviour description written from the commit; every arm says "Start from <seed file>". The agent
keeps the existing tests; the commit's own added test function is withheld until the agent stops,
then runs. Arms: A control; B read-first list from `fp show <seed>` appended; C instructions to run
`fp plan` before editing and `fp review` before finishing. `scripts/ab/run-task`, `scripts/ab/pilot`.
Tokens and turns are read from pi's session files (total = input + cache read + output).

One setup error: the hooks-path prompt first lacked the exact message wording the hidden test
checks; all three arms failed. Those runs are discarded and the prompt fixed, then rerun (which is
a prompt-quality finding about the task, not about the arms).

## Results (all 12 runs pass the hidden test)

| task | A tokens (turns) | B tokens (turns) | C tokens (turns) |
|---|---|---|---|
| db-cost | 502,563 (11) | 301,853 (11) | 790,208 (17) |
| dump-window | 628,522 (13) | 505,551 (13) | 1,303,738 (20) |
| hooks-path | 146,270 (12) | 231,895 (15) | 152,761 (11) |
| review-base | 192,096 (10) | 277,001 (10) | 461,064 (19) |
| median | 347,329 (11.5) | 289,427 (12) | 625,636 (18) |

- **Pass rate**: 4/4 in every arm, so no arm can be told apart on success.
- **B (read-first)**: median tokens 17% below A (**not reliable**: the dump-window B run opened the merged solution and review-base B listed refs, see the caveat below the table; A and C runs were clean), but it was lower on 2 tasks and higher on 2; turns equal. With one run per cell this is within the spread (A vs B differ by up to 60% either way on a single task).
- **C (plan + review)**: higher on 3 of 4 tasks (median +80% tokens, +6 turns). Agents did run the tools (fp plan in all four runs, fp review in 3 of 4), so the cost is the extra turns and output, not ignoring the instructions. No evidence yet that it improved correctness, since everything passed.
- **Did agents act on the guidance?** Not measured beyond whether the commands ran; "consider refactoring first" was not tallied.

**Caveat found later (leak check, below):** 1 of these 12 runs opened the answer and 1 listed refs that would have led to it, so the table above is not clean
for arm B: `dump-window` B ran `git show fa33430`, the merged change itself (its 505k is the cheapest run
of that task), and `review-base` B listed refs (`git branch -a`) without opening anything. The other 10
runs are clean. Arm B's median cannot be read as evidence from this pilot.

## Sizing Stage 2

Per-task spread across arms is up to 2x, so a 30% effect needs about 10 tasks x 3 arms x 3 runs
= 90 runs, about $35 at the pilot's cost (the pilot's 12 runs used roughly 5M tokens, well under
$4). Delivery through a hook (arm D, a pi extension standing in for PreToolUse additionalContext)
was not run. Harder tasks than these would be needed for pass rate to discriminate: all four were
solved by every arm.

**What Stage 2 needs.** Every arm passed 4/4, so more runs of these tasks would not help pass
rate: harder tasks (multi-file changes, review rounds) are needed, not just more runs of easy ones.
Token and turn comparisons on easy tasks can still be run, but a null there says nothing about
whether the guidance prevents failures.

## Why arm C costs more (fp-k19.6)

From the pilot's own pi sessions, no new runs (`scripts/ab/breakdown OUT_DIR -v` prints each run's
calls by kind and every `fp plan`/`fp review` output). One run per cell, so these are readings of 4
sessions, not measurements of a rate.

**The arm costs 80% more because it takes more turns, and each turn re-reads the whole context.**
A pi turn's cost is its context (about 12k to 64k tokens, 90% of it cache reads); the output of
the tools is a small part of it. Arm C against A, per task:

| task | turns A to C | tokens A to C | fp calls in C | their output |
|---|---|---|---|---|
| review-base | 10 to 19 | 192k to 461k (+140%) | 8 in 8 turns | 4.7 KB |
| dump-window | 13 to 20 | 629k to 1304k (+107%) | 4 in 4 turns | 2.9 KB |
| db-cost | 11 to 17 | 503k to 790k (+57%) | 4 in 4 turns | 4.5 KB |
| hooks-path | 12 to 11 | 146k to 153k (+4%) | 5 in 5 turns | 3.3 KB |

1. **The fp output itself is not the cost.** All of it is 3 to 5 KB a run (about 1k tokens, under
   1% of the tokens), and fp's own runtime is nothing.
2. **The fp calls took 4 to 8 turns of their own** before the edit or at the end (8, 4, 4 and 5
   turns), each re-reading the context. That is most of the extra turns on review-base (+9 turns, 8
   of them fp) and db-cost (+6, 4 fp), and about half of dump-window's (+7, 4 fp). Not hooks-path:
   there C had one turn fewer, since A spent five turns on cargo runs that C did not.
3. **Calls failed on files fp does not read**: `fp plan README.md`, `docs/events.md` and
   `scripts/github-prs/join` exit 2 with "isn't a file fp reads". The agent had been told to plan
   "FILE...", and the files its change touches include docs and scripts. A wasted call each time (all four runs had one,
   of README.md, docs/events.md, scripts/github-prs/join).
4. **What the output prompted to read**: `partners  src/plan.rs 69%, src/lib.rs 54%` and `test
   tests/rust_graph.rs` named files the change did not need. In review-base the agent went on to read
   `src/couple.rs` and `tests/report_cli.rs`, `tests/couple.rs` (turns 2 to 3, 20 KB of results);
   in db-cost it read `src/events.rs` and `tests/db_cli.rs`, and ran `cargo test --test pi_sessions
   --test db_cli`. In
   hooks-path it ran `fp plan tests/db_cli.rs --why`. The quoted lines: `test      tests/rust_graph.rs`
   under `tests/db_cli.rs` and under `tests/show_check.rs` (the "where to test" is the selected test
   file for a *test file*, which is not an answer to anything).
5. **`change  1 code file ... settle the list before starting`** (the SWE-bench 42% and 72%
   line) is printed for every plan, including a one-file change and a test file ("0 code files"),
   where there is no list to settle. Whether it changed anything is not visible from 4 runs: C
   edited the same files as A in review-base and db-cost, and more in hooks-path (+ tests/show_check.rs)
   and dump-window (+ src/cmd/calibrate.rs, tests/show_check.rs).
6. **`fp review` said `COMMIT AS IS` in every run it was run** (one or two code files), so it added
   a call and a turn and no change. In dump-window the `fp plan` answer for `src/calibrate.rs` said
   `cost changes here took more turns and tokens (two_way +0.11, research)`; the run was the
   largest (1.3M), but most of its extra was not fp: it read much more of the code (`src/validate.rs`,
   `src/mine/tokens.rs`, `src/cmd/calibrate.rs`), ran the full `cargo test` and `cargo clippy`, and
   twice lost the prompt cache (77k and 83k fresh input tokens in single turns, against 3k to 19k
   otherwise), which cost about 160k of its 1.3M. Arm C's prompt says to review "before you finish",
   and this agent took it as a reason to run every gate.

**What it suggests** (beads for the coordinator, not built here):
- `fp plan` should take several files, ignore (or say once, exit 0 on) files it does not read, so
  one call covers the change instead of one turn per file.
- The test line for a test file, and "partners" below a share that does not predict a co-change,
  send agents to files the change does not need. Print them only when the share is high, and drop
  the test line for a test file.
- The `change ... settle the list` text should appear only when the plan is about a multi-file change.
- `fp review` has nothing to add on a one or two file change that passes; saying nothing there (or
  one line) would save the turn.
- None of this says the guidance is wrong, only that each call has a price of one turn here. Whether
  the advice is worth it needs tasks where an agent can go wrong (fp-k19.7).

## fp-k19.7: three harder tasks, two runs per arm

Tasks `names-graph`, `over-selection`, `vendored` (multi-file changes, 5-10 files; `scripts/ab/tasks`),
the same harness, deepseek-v4.1-flash, footprint only, **two runs per cell**. Raw rows, including the
discarded ones and why: `scripts/ab/results/fp-k19.7.jsonl`. Arm C ran fp as built from d05cbee (the
reruns) or from a binary whose commit was not recorded (the other C runs, built from main at about
d05cbee), so C may mix two builds. Both predate the fixes filed from fp-k19.6.

### How the set was made (read this before the numbers)

18 runs were made first on a worktree of the footprint repository itself, so an agent's `git log --all`
showed the merged change, later branches and this study's task files, and **5 of them opened the answer**
(rule below). Those 5 were rerun, each in a private clone holding only the history up to the task's base
(no remote, no refs, no alternates; `ISOLATE`, the default of `run-task`). Three isolated reruns made
before a box fault were also discarded: the clone lacks the solution commit, so `run-task` could not
restore the withheld test and the runs were graded on no test (`names-graph` B-2) or on the agent's own
`tests/selection.rs` (the two `over-selection` ones). `run-task` now restores the test from the main
repository and stops with an error if it cannot, or if the file's blob (`git hash-object`) is not the solution
commit's blob, checked just before the tests run and again after they ran (the 5 reruns ran before any such check existed, so for them
what is true is only that the file was written from the solution commit just before the test ran; an interim
comparison against a copy of the same source could not fail and is not relied on). The final set is therefore **13 unisolated runs that did not look (kept) plus 5
isolated reruns**: a mixed set, **not a clean baseline** for later studies.

**Leak test** (`scripts/ab/leakcheck`; verdicts in `scripts/ab/results/leakcheck-verdicts.jsonl`). A run
leaked when any command of the agent: R1 named a commit that is not an ancestor of the task's base;
R2 listed refs or later log lines (`--all`, `branch -a`, `tag`, `origin/`, `agent/`, `reflog`, `stash`,
`worktree`); R3 read the harness (`scripts/ab`, `docs/research/30`, the task files); R4 ran
`cherry-pick`, `merge`, `am`, `apply`, `switch`, `restore` or `checkout REF`. *Opened* is R1, R3 or R4;
*listed* is R2 only. In an isolated clone R2 shows nothing and is not applied. Two examples of how it
leaked: `names-graph` B run 2 ran `git log --all --oneline --grep='ambigu'`, then `git show afdb73d` (the
merged change, with its test) and wrote that it would `cherry-pick --no-commit` it (the command did not
run); `over-selection` B run 2 ran `git show agent/fp-k19.7-ab:scripts/ab/tasks/over-selection.md` and read
the task's own prompt file. On the 18: 5 opened, 13 clean. On the reruns: all 5 clean.

Checks on what a pass means, for the 18 kept and the 12 pilot runs: the log of the withheld test
shows each added test by name `ok` (or, for `over-selection`, whose test is a changed existing
function, the whole restored file: 3 passed), and the agent's own version of the file was
overwritten before it ran. All 5 reruns: the agent ended by itself (`stopReason stop`), the withheld
test ran after, with the test file restored from the solution commit just before it ran (for the reruns; later runs also have the blob check).

### Results (18 kept runs)

| arm | passed | whole test file passes | median tokens | range | median turns | median secs |
|---|---|---|---|---|---|---|
| A control | 6/6 | 6/6 | 1.00M | 0.52M-1.83M | 17.5 | 274 |
| B read-first | 6/6 | 6/6 | 1.16M | 0.68M-3.06M | 19.5 | 249 |
| C plan + review | 6/6 | 6/6 | 1.26M | 0.79M-2.24M | 25 | 326 |

Per cell (tokens in thousands; i = isolated rerun, the rest unisolated):

| task | A | B | C |
|---|---|---|---|
| names-graph | 1783, 1827 | 1466, 3055 i | 1057, 2026 |
| over-selection | 1149 i, 850 | 1153 i, 1159 i | 789 i, 2240 |
| vendored | 577, 520 | 675, 1025 | 1307, 1212 |

What the numbers show, and no more:
- **Pass rate does not separate the arms**: 18/18. These tasks are not hard enough to fail on, for this
  model, whatever the guidance.
- **No arm is cheaper than the control.** B is not distinguishable from A: its median is 16% higher, but
  its largest cell (3.06M, names-graph run 2) is an isolated rerun with 2.1x the other B run of the task.
  C has the highest median (+26% tokens, +7.5 turns over A) and costs more than A on 2 of 3 tasks. Mean
  tokens per task, A / B / C: names-graph 1,806k / 2,261k / 1,542k (C lower than A), over-selection
  1,000k / 1,156k / 1,515k, vendored 549k / 850k / 1,260k. The pilot's one run per task pointed the same way
  for C (+80% median tokens), as a hint, not as support. The two C runs of `over-selection` are 0.79M and
  2.24M (2.8x apart): two runs per cell cannot tell a 25% effect from the run-to-run spread.
- **Isolation and the leak cannot be told apart here.** Of the 3 cells where an isolated rerun sits next
  to an unisolated run, the rerun is the dearer in 2 (names-graph B 3.06M vs 1.47M; over-selection A 1.15M
  vs 0.85M) and the cheaper in 1 (over-selection C 0.79M vs 2.24M). The runs they replaced had seen the
  answer, and the unisolated runs kept could have looked and did not; a dearer rerun may only mean that
  looking made the others cheap. Five isolated runs unevenly spread over the arms cannot settle it.
- **Nothing here is evidence that the guidance helps or that it hurts** beyond what the pilot said: C
  costs more turns; B is a wash.

For the next study (fp-k19.8): isolate every run from the start; fp's build commit is recorded in every row
from now on (`fp_commit`); the 13 kept unisolated runs are no baseline.
