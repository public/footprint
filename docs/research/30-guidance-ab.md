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
- **B (read-first)**: median tokens 17% below A, but it was lower on 2 tasks and higher on 2; turns equal. With one run per cell this is within the spread (A vs B differ by up to 60% either way on a single task).
- **C (plan + review)**: higher on 3 of 4 tasks (median +80% tokens, +6 turns). Agents did run the tools (fp plan in all four runs, fp review in 3 of 4), so the cost is the extra turns and output, not ignoring the instructions. No evidence yet that it improved correctness, since everything passed.
- **Did agents act on the guidance?** Not measured beyond whether the commands ran; "consider refactoring first" was not tallied.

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
