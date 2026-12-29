# 18: Change size and breadth against agents' cost and outcomes

*Research note, 2026-12-10 (fp-2bz.4). Sources: wicket's and microforge's merged changes
(`fp mine outcomes`, with spend from fp's agent records), SWE-rebench and SWE-bench Verified
(packages `swe-rebench-trajectories` 2026-12-06 and `swe-bench-verified` 2026-12-10), and a
sample of AIDev's agent pull requests (package `aidev` 2026-10-21, `scripts/aidev/fetch`).
Exploratory: no result here is fp advice yet.*

**Question.** Small pull requests are expected to have fewer problems. Does that hold for
agents' changes, per change and per line, and which kind of size matters: lines, files,
functions, directories or packages?

## Per change, bigger is worse; per line, it is better

Every cost rises with a change's size, much more slowly than size does: each change pays a
large fixed overhead (finding its way in, reading, running checks) before any line is written.

| Source | Size quarter | Lines | Tokens | Calls or turns | Failing | Tokens per 1,000 lines |
|---|---|---|---|---|---|---|
| wicket (93 changes with spend) | smallest | 3–63 | 3.4M | 16 calls | | 151M |
| | largest | 740–11,504 | 23M | 125 calls | | 15M |
| SWE-rebench (265 tasks) | smallest | 1–18 | 0.9M | 44 turns | 33% | 122M |
| | largest | 75–320 | 2.4M | 63 turns | 60% | 19M |
| SWE-bench Verified (500 tasks) | smallest | 1–3 | | 29 calls | 33% | |
| | largest | 13–232 | | 41 calls | 67% | |

Benchmark sizes are the reference fix's: how big the problem was, not a choice anyone made.

*These figures predate fp-2ffl: CI failure counts then included runs whose box ended without a
status, whereas fp now counts box-ended runs apart and times failed runs from `ran_s`, so the
failure counts and rates here are not comparable and are not rewritten.*

Problems per 1,000 lines changed also fall with size. On wicket, review send-backs are flat at
about 0.6 per 1,000 lines over the first three quarters and 0.07 in the largest; CI failures
fall from 4.6 to 0.09 per 1,000 lines (microforge: 9.4 to 0.35), since a small change still
carries a fixed chance of a missed format check or a flaky gate. Splitting 700 lines of work
into ten changes would likely keep review objections about the same and multiply the overhead.

## Breadth matters more than lines

**SWE-bench Verified**, agents failing (share of 175 submissions):

| Reference fix | 1 code file | 2 | 3+ |
|---|---|---|---|
| Failing | 42% | 72% | 85% |

Files matter beyond lines. With lines held in a band, multi-file tasks still fail far more:
≤10 lines, 37% (1 file, 317 tasks) against 69% (2+, 13); 11–30 lines, 53% against 72%; 31+
lines, 70% against 81%. Directories add little once files are held: two-file tasks fail 70%
in one directory and 74% across two. SWE-bench's tasks almost never span two top-level Python
packages, so it can't test packages.

**wicket** (233 merged changes; code files and code packages only, docs and changelog
fragments not counted):

| Code packages | 0 | 1 | 2 | 3–4 | 5+ |
|---|---|---|---|---|---|
| Changes | 52 | 62 | 42 | 48 | 29 |
| Tokens (median) | 5.1M | 8.5M | 11.3M | 15.3M | 29.2M |
| Sent back | 4% | **5%** | **21%** | 23% | 21% |
| Fixed later | 0% | **5%** | **24%** | 31% | 38% |

CI failures don't follow breadth (12–21% at every breadth). Files and packages move together
too closely on wicket to separate: only 8 changes touch 4 or more code files inside one
package. Same file count, one package against several:

| Code files | One package | Two or more |
|---|---|---|
| 2–3 | 18 changes: sent back 6%, fixed later 0% | 26: 12%, 8% |
| 4+ | 8 changes: 0%, 25% | 93: 25%, 37% |

Partial correlations over the 181 changes touching code (noise about 0.15): send-backs keep
+0.11 for packages with files held, +0.03 for files with packages held; later fixes keep +0.22
for files with packages held, +0.02 the other way, and both fade once lines are held too.

**AIDev** (368 agent pull requests touching code, in 6 agents' work on other people's
repositories; sampled as equal numbers merged and not, so only comparisons between rows mean
anything). **Caveat:** the sample kept 211 of 360 merged pull requests but 295 of 360 unmerged.
`scripts/aidev/fetch` takes a pull request's base as the merge base of its head with the
default branch; for one merged with a merge commit (or fast-forwarded) that is the head
itself, the diff is empty and the pull request is dropped. So merged pull requests from
projects that merge that way are missing, and those projects' merge habits are mixed into the
comparison; fp-2bz.11 fixes the base and reruns:

| Code files changed | 1 | 2 | 3–5 | 6+ |
|---|---|---|---|---|
| Not merged | 62% | 56% | 64% | 52% |

| Patch lines | ≤20 | 21–100 | 101–500 | 500+ |
|---|---|---|---|---|
| Not merged | 56% | 61% | 61% | 60% |

Whether a project merges an agent's pull request doesn't follow its size or breadth (files,
directories, packages: −0.03 to −0.07 raw, about −0.1 with repository and size held). What
gets those pull requests closed is mostly something else: the project's policy, duplicates,
abandoned work. Review rounds asking for changes do follow files: +0.20 raw, +0.13 with
repository and size held; directories +0.07, packages −0.02.

## What it adds up to

- **Breadth, not lines, predicts trouble getting a change right**: SWE-bench failure, wicket
  send-backs and later fixes, AIDev review rounds. Line count adds little once breadth is held.
- **Which breadth is not settled.** Two sources with enough data (SWE-bench, AIDev) point at
  files, not directories or packages; wicket hints at packages, on too few changes to separate
  them. Mining agent-built multi-crate projects (fp-2bz.5, PhotoCraft and SolidCraft) can.
- **Acceptance is a different question.** Size and breadth don't predict whether a stranger's
  project merges an agent's pull request.
- **Splitting work has a price.** Per line, big changes cost far less and fail less; each extra
  change pays the fixed overhead again.

So a change-size finding in fp would say "this change spans N code files (and packages): agents
fail and get sent back more often past one", not "make smaller pull requests". It waits for
the mining results to settle files against packages.

## Other metrics in the AIDev run

`fp mine tokens` scored every file metric against not-merged (368 pull requests, 74 metrics;
about 4 would pass |r| 0.10 by chance; a [rerun can differ slightly](08-tokens.md)).
Strongest, with repository and size held:
dynamic_names +0.18, max_lcom4 +0.15, test_distance +0.15, max_state_flow +0.13,
mutating_methods +0.10. The state metrics (note 14) point the same way here as on SWE-bench,
weakly. selected_tests −0.43 rests on 29 pull requests.
