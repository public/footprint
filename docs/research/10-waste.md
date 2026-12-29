# 10: Effort that didn't stick, and where it lands

*Research note, 2026-12-09. Command: `fp mine waste`. Data: microforge's records for wicket and
microforge (CI and review notes on commits, the audit log of merges) and each repository's bug
issues in Beads; counts, paths and verdicts, no source text beyond review comments' file names.*

**Question.** fp measures what a change costs agents (notes 01, 06, 08, 09). Some of that cost is
wasted: a change whose CI failed on the code, that review sent back, or that a bug fix later
had to change. Which code do changes get redone in, and does fp's structure predict it?

## Method

For each change that reached main (a merge in the audit log, with the files it changed and its
lines):

- **CI failed**: a run of its branch that failed on the code (`fail`), with its minutes. Runs
  that *errored* (the infrastructure: a node's egress, a broken link) are counted apart and
  blamed on no file.
- **Sent back**: a review verdict asking for changes on its branch (a review note sits on a
  commit; the CI note on the same commit names the branch). The files the comments cite
  (`path:line`, a file name), outside sections headed as already resolved (`Fixed:`, `Sound:`),
  when exactly one of the change's files has that name.
- **Fixed later**: lines it introduced that a bug fix later changed, by SZZ over main, a fix
  being a commit that names a bug issue (Beads, `issue_type = bug`); and reverts.

**The unit is the change.** A change touching fifteen files marks all fifteen, so per-file rates
aren't independent samples: per file they are a map of where waste lands, not evidence of what
causes it. Evidence is per change: whether it went each way, against the structure of the code
files it touched (largest function's branches, size, reach, dependents, dependencies, two-way
neighbours, cycle, affected tests), with the change's code files and lines held. |ρ| within
2/√n is noise.

## Results

*These figures predate fp-2ffl: CI minutes then came from `duration_s` (wait plus run) and
box-ended failed runs counted as failing on the code, whereas fp now uses `ran_s` and counts
box-ended runs apart, so the counts and minutes here are not comparable and are not rewritten.*

| | wicket | microforge |
|---|---|---|
| Changes that reached main | 203 | 188 |
| CI failed on the code | 13% (33 runs, 905 min) | 16% (42 runs, 896 min) |
| Sent back in review | 10% | 0% (it merges its own code) |
| Lines a bug fix later changed | 19% (132 bug issues) | 9% (32) |
| Reverted | 0 | 1 |
| CI errored on the infrastructure | 24 runs, 42 min | 15 runs, 14 min |

**Per change, beyond the change's size** (wicket n = 157, noise < 0.16; microforge n = 129,
< 0.18):

| The code it touched | CI failed (w / m) | Sent back (w) | Fixed later (w / m) |
|---|---|---|---|
| Most branches in a function | −0.01 / −0.12 | +0.16 | **+0.21** / +0.06 |
| Files' size | +0.07 / −0.04 | **+0.17** | +0.15 / +0.09 |
| Largest cycle | −0.14 / +0.01 | +0.02 | +0.14 / +0.11 |
| Reach, dependents, two-way | ≈ 0 | ≈ 0 | ≈ 0 |
| Dependencies, affected tests | ≈ 0 / **−0.22** | ≈ 0 | ≈ 0 / +0.14 |

- **Branchy code gets redone on wicket**: changes touching functions with many branches were
  later fixed more often (+0.21) and sent back more (+0.16, at the edge), as they cost more
  tokens and turns (note 08). Not replicated on microforge (+0.06), where only about a dozen
  changes were later fixed: too few to show it either way.
- **Graph structure doesn't predict waste once each change counts once.** Per file, reach,
  cycles, dependents and two-way neighbours seemed to predict later fixes and send-backs
  (+0.2 to +0.3); per change, beyond its size, they vanish. Large changes touching central files
  carried them.
- **CI failures follow the change, not the code's shape** on wicket; on microforge, changes
  touching files with more dependencies or affected tests failed CI *less* (−0.22), perhaps
  because those changes ran the tests locally first.

**Where it lands.** wicket: `wicket-chan/src/chan.rs` (15 changes; a quarter each failed CI,
were sent back, were fixed later), `wicket-control/src/nodecall.rs` (half later fixed),
`wicket-store/src/agents.rs` (44% sent back), `reconcile/sidepasses.rs` (half sent back),
`wicket-sandbox/src/lib.rs` (43% failed CI). microforge: `src/ci_spawn.rs` (25 changes, 28%
failed CI, 24% later fixed; mf-3s4 proposes cutting its dependency on `ci.rs`),
`src/merge_queue.rs` (31% failed CI).

**What the changes cost agents** (`fp mine waste --costs`). Claude Code transcripts on home1
record where each edit landed; a worktree's branch comes from the `git worktree add -b` or
`git switch -c` that made it, else its `HEAD`. Each model call is charged to the branch the task
was last editing (calls before its first edit, to the branch it then edits), so a coordinator
that moves between branches splits its cost by where each call happened. That ties 90 of
wicket's 203 changes to local sessions (changes made by cloud sessions have no transcript here,
so almost no sent-back change is among them).

| Changes that... | n | Median tokens | Median model calls |
|---|---|---|---|
| a bug fix later changed | 22 | 22.2M (others 11.6M) | 113 (others 82) |
| failed CI on the code | 9 | 11.6M (others 13.6M) | 83 (others 89) |

Tokens are mostly cache reads: a call's whole context, so they grow with both calls and context.
Changes later fixed cost about twice as much, though they are larger: per change, beyond its code
files and lines (n = 80, noise < 0.22):

| The code it touched | Tokens | Model calls |
|---|---|---|
| Dependencies | **+0.29** | +0.19 |
| Two-way neighbours | **+0.28** | +0.21 |
| Affected tests | **+0.27** | **+0.28** |
| Dependents | **+0.26** | **+0.22** |
| Files' size, reach | +0.20 | ≈ 0 to +0.11 |
| Most branches in a function | +0.16 | +0.04 |
| Largest cycle | +0.13 | +0.06 |

Where waste didn't follow graph structure, cost does: a change of the same size costs more
tokens when the code it touches has more dependencies, dependents, two-way neighbours and
affected tests, which agrees with note 09 (agents read the reading list, two-way neighbours
most). Tests weigh on calls too: more affected tests, more turns. Branchy code shows up as rework,
not as the first pass's cost.

**Limits.** Review findings are read from comment text. Since 2026-12-09 microforge keeps
each review as a ref with threads on file lines (fp-d5f reads them; none of wicket's reviews
had one yet), which gives exact files and lines and whether a point was dismissed; severity and
kind would need more (fp-whn). Costs cover local sessions only, one repository; a task's calls
include its waiting on CI and its merging.

## What it changes

- `complex_function` (weak): its basis adds the rework evidence (wicket only).
- Graph-structure findings: no waste evidence; their support stays with reading (note 09).
- `two_way`, `wide_reach`, `hub`: their basis adds the cost per change (+0.26 to +0.29 tokens
  beyond the change's size, wicket only); support unchanged until another repository shows it.
- Next: cloud sessions' transcripts, to tie the rest of the changes (and the sent-back ones);
  structured review findings (fp-whn).
