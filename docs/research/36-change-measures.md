# 36. What a change did to duplication and dead code (change measures)

*2026-12-25. fp-78w.11. Python and Rust. Measured only: no finding, no advice. The numbers are in
`fp review --json` and in each row of `fp calibrate --dump` (key `change_measures`); the text output
is unchanged byte for byte.*

What is counted, and when a number is `null`, is in [docs/reference/json.md](../reference/json.md#the-rows-of-fp-calibrate---dump) (the review
and calibrate paragraphs). Short: per change, `clones_added`, `clone_pairs_added` (with the pairs
named), `edited_any_clone_group`, `clone_groups_edited` and `clone_groups_with_member_left_out`,
`copies_missed` (with the places), and `dead` (`added`, `orphaned`, `became_test_only`, the `_low`
counts, the definitions named). Lists are cut at 20 each; the counts are whole.

## Small repeated rules (fp-wz3)

Beside the clone and dead numbers, `change_measures` has the small repeated rules
([note 33](33-repeated-rules.md)) in their own fields:

- `repeats_added`: places of a repeated rule in the result that were not in the same matched
  function at the parent. A copied rule adds one place, a moved function or rule adds none, and a
  rule edited to another repeated rule adds its places; literals are blanked in the rule, so
  editing one place's literal adds none. `repeat_places_added` lists at most 20 places.
- `repeats_missed`: groups of a repeated rule at the parent that the change edited in some places
  and not in others; `repeat_places_left_out` lists at most 20 of the places left out. A place is
  edited when its rule expression is gone from the matched result function or has another literal
  text there; a group with no unchanged place left, or changed only by deleting the function, is
  not missed. Functions are matched as for clones, with the same file and name for functions the
  clone search does not carry; the parent side is built the same way as for dead code.

The step-1 trial before these fields asked whether keeping compared string literals in the
pattern raised the share of real rules: it did not consistently (footprint 20 to 25 of 50,
microforge 25 to 26, wicket 30 to 27; groups 92 to 97, 169 to 185, 1,371 to 1,437; rule lines
fell in all three; planted rules found unchanged), so the pattern stays as it was and the figures
are in note 33. The work is measured only: no finding, no advice, and `fp review`'s text output
does not change.

## Cost (D)

Release builds on wicket-n2, one box (dbox4), other projects' boxes using the machine beside it.
Main 516493e (sha256 22bd7cab…5462), branch 1c494052 (sha256 dcd6c161…372b, rebuilt from that
commit). CPU is user + sys of the command; peak is `ru_maxrss` in MiB; wall in seconds.
Ratios are branch over main. Raw lines: `36-reading/timings-25-changes.txt`.

**`calibrate --dump`, the newest 25 changes of wicket (e196a82), which measure as 23 rows.** The
command exits 2 on both binaries ("only 23 changes with code to calibrate from"), after the work and
with the dump written; the 23 rows of every dump are equal between the binaries apart from
`change_measures` (checked for the six pairs on the dump files: `36-reading/counts-dumps.txt`). Pairs alternate which binary goes first.

| pair | start (UTC) | main CPU / peak / wall | branch CPU / peak / wall | CPU | peak | wall |
|---|---|---|---|---|---|---|
| 1 | 16:19 | 512 / 360 / 471 | 932 / 557 / 775 | 1.82 | 1.55 | 1.65 |
| 3 | 17:35 | 420 / 367 / 391 | 528 / 549 / 429 | 1.26 | 1.49 | 1.10 |
| 4 | 17:49 | 289 / 396 / 258 | 413 / 556 / 323 | 1.43 | 1.40 | 1.25 |
| 5 | 17:59 | 452 / 439 / 362 | 696 / 571 / 554 | 1.54 | 1.30 | 1.53 |
| 6 | 19:03 | 409 / 402 / 374 | 555 / 580 / 408 | 1.36 | 1.44 | 1.09 |

Median of the five ratios: **CPU 1.43** (limit 1.5: holds; range 1.26 to 1.82), **peak 1.44
(limit 1.25: missed**; range 1.30 to 1.55; branch 549 to 580 MiB against main's 360 to 439), wall
1.25. Main's own CPU for the same work runs from 289 to 512 s (a spread of 78%): the machine was
disturbed, and the CPU ratios say no more than their range. Pair 2 (17:15 to 17:35) overlapped a deploy of wicket on the node (17:28:23 to 17:33:32; the times are from the
operator's announcement and are not recorded in `36-reading`) and is
dropped by a rule fixed before any ratio was seen; pair 6 is its replacement, run after the rest.
Pair 2's figures, for the record: CPU 846 / 557, peak 580 / 376 MiB, ratios 1.52 and 1.54. They
would have changed the result: beside the five others (six pairs) the medians are CPU 1.475 and
peak 1.465, and in pair 6's place the CPU median is **1.52, over the limit of 1.5**. So 1.43 stays
the result by the rule, and the limit holds only narrowly. Pair 1 ran the other commands of the table
below between its two dumps, the others only the dumps; pair 1 counts as one pair.

The peak miss is accepted for a command run by hand. The branch's peak hardly grows with the
number of changes (549 to 580 MiB at 25; 580 to 606 MiB at 100, below), so the ratio is high where
main is low. *A guess, not measured:* main's own peak is lower at 25 changes (360 to 439 MiB against
470 to 479 at 100) while the branch's is nearly the same. The cause of the higher ratio at 25
than at 100 changes is not known; no run separates a fixed cost from a dearer build.

**100 changes (the 100 newest of wicket e196a82), kept apart and never pooled.** The first pair
(main 22bd7cab, branch 5120b012 = commit 0800728, before the round that follows;
`36-reading/timings-100-changes.txt`) gave CPU 1.33, peak 1.435 (470 to 674 MiB), wall 1.35. The
memory work (the sweep without copies of every file, one cache of snapshots) brought the dump of
the pushed code to 580 MiB against main's 479 (1.21) and 587 against 466 (1.26), the two runs with a
main run beside them. Of these only the branch peaks (594 and 601 MB of the working notes), main's 490
MB of the first pair and the two ratios are recorded (`36-reading/notes-100-changes.txt`); main's
466 MiB of the second is derived from its ratio, and the raw time lines of these runs were not
kept. Four more runs of this code, and of the same code with `KEEP_SNAPSHOTS` 2, gave 606 and 600
(3) and 598 and 607 (2) (the working notes again): the cache size changes the peak by 0.7 MiB on
average, far less than the spread of the runs (580 to 606), and the four dumps are byte-identical
(sha256 d01c71ea9232… for each, `36-reading/counts-dumps.txt`), so it stays 3.

**The commands without the dump, 3 rounds, alternating (round 1 is pair 1's commands).** Ratios
branch over main, with main's own spread of the three rounds. Single rounds are noisy; no
difference below is called a speed-up or slow-down.

| command | CPU ratios (median) | main's CPU | peak ratios (median) | main's peak MiB | wall ratios (median) |
|---|---|---|---|---|---|
| `calibrate` (no dump) | 0.74, 1.02, 0.93 (0.93) | 398 to 577 | 1.04, 1.09, 1.03 (**1.04**) | 387 to 438 | 0.79, 1.09, 0.98 (0.98) |
| `validate` | 1.29, 0.92, 0.64 (0.92) | 419 to 446 | 0.92, 1.05, 1.11 (**1.05**) | 399 to 445 | 1.30, 0.92, 0.73 (0.92) |
| `review` (text) | 1.42, 0.91, 0.48 (0.91) | 43 to 68 | 1.08, 0.93, 0.99 (0.99) | 255 to 286 | 1.47, 1.02, 0.55 (1.02) |

The limit is 3% over main or inside main's own spread. CPU and wall: within it (the medians are
below 1 or the rounds scatter far more than 3%). Peak of `calibrate` and `validate`: the medians
are over 3% (1.04, 1.05), **inside main's own spread** of 387 to 438 and 399 to 445 MiB (the branch's values:
420, 420, 449 and 409, 421, 444; one value, 449 in round 3 of `calibrate`, is above main's highest
438 but 2.5% over main's own run of that round). The branch's `calibrate` peak was above main's in all three rounds (+4%, +9%, +3%), so a small rise of a few per cent is possible and three rounds cannot settle it: this is not "no cost". Three rounds because of the node's time (a round of
the three commands takes about 27 minutes for both binaries); the text of `review` is byte-equal to main's (`cmp` of the three rounds' outputs; those
outputs are not kept in `36-reading`). `calibrate` ran with `--dry-run`, which writes no calibration
file, and prints nothing on either build, so a calibration file was not compared; the
`validate --json` outputs of the three rounds are byte-equal between the builds (`cmp`, not kept).

**`fp review --json` on wicket (HEAD~5), wall, after one unrecorded run of each binary,
alternating** (`36-reading/timings-review-json.txt`). Branch 22.8, 22.7, 21.8, 36.5, 33.2 s, main's
own `review --json` 16.0, 15.7, 15.5, 19.8, 16.3 s. Medians 22.8 and 16.0 s: the branch takes 6.8 s
more. The goal of under 15 s **is missed**: the branch's fastest run is 21.8 s, and main's own
`review --json` takes 15.5 to 19.8 s on this machine. Runs 4 and 5 of the branch (36.5 and 33.2 s)
are far above the others; main's run 4 was also slower (19.8 s); no cause is known. The branch's
`review --json` in pair 1 took 57.3 s wall and 143.7 s CPU, with main's 16.3 s beside it
(`36-reading/timings-25-changes.txt`); it was the same binary (dcd6c161, the only branch binary
the box had), and the cause is not known. The tree is measured once for the JSON (twice before
this round: 37 to 44 s on the first build), and a phase table on an earlier build had the second
half of the work (the clone search and the parent side) as what remained; this build was not timed
by phase. Reported, not repaired.

## What the numbers say on two projects (E)

wicket (the 94 changes of the 100 that fp measures as code) and thefuck at c7e7e1d (89 changes of
its last 100; seed 78 fixed before the draw, the project chosen before it was dumped). How often
each number is more than 0:
(The wicket column recounted from the dump itself, thefuck's too: `36-reading/counts-dumps.txt`.)

| | wicket (94) | thefuck (89) |
|---|---|---|
| `clones_added` / `clone_pairs_added` (changes with > 0, totals) | 16 (31) / 16 (44) | 3 (3) / 3 (3) |
| `edited_any_clone_group` | 17 | 2 |
| `copies_missed` (changes, places) | 5 (7) | 2 (2) |
| `dead.added` (all high or medium) | 4 | 0 |
| `dead.orphaned` | 0 | 0 |
| `dead.became_test_only` (changes, definitions) | 1 (2) | 0 |
| `literal_cases_unread` | 0 | 0 |
| `change_measures` null | 0 (`dead` null in 1: docs and scripts only) | 0 |

The lists are shorter than 20, so no draw was made: **every** place was read, not a sample. One
reader, the agent that wrote the code (dev-metrics3); no second reader, so the verdicts are one
person's judgement of each place. `36-reading/places.txt` was written first, from the dumps, without
verdicts; `36-reading/verdicts.txt` (a line of reason, the commit and the path each) was written
after reading each place and before I looked for a later commit with the same edit (none of the 15
later commits of wicket makes it in a listed place: no verdict changes by it; that look at
wicket's git log is not recorded in `36-reading`). The
`became_test_only` two were read afterwards (added after the plan).

| list | project | places (changes) | right | wrong | undecided |
|---|---|---|---|---|---|
| `copies_missed` | wicket | 7 (5) | 2 | 5 | 0 |
| `copies_missed` | thefuck | 2 (2) | 0 | 2 | 0 |
| `dead.added`, high or medium | wicket | 4 (4) | 0 | 4 | 0 |
| `dead.added` | thefuck | none | – | – | – |
| `dead.orphaned` | both | none: **unverified** | – | – | – |
| `dead.became_test_only` | wicket | 2 (1) | 2 | 0 | 0 |

Looked up afterwards, changing no verdict (the columns are in `places.txt`): for the 9 `copies_missed`
places the shared run over the shorter function's tokens is 0.25 to 0.61. The highest, 0.61 (52/85,
`refuse_uncovered`), is a wrong one; the two right ones have 0.25 (46/181, `own_widening`) and 0.49
(68/138, `exited_boxes`). So **none passes** the cut of `src/clones/advice.rs` (run * 10 >= tokens * 8),
and in these nine places a higher ratio does not go with being right; with so few places nothing
more is claimed from it.

These are 9, 4 and 2 places: too few for a precision, so none is claimed; they are counts. The
`dead.added` kind was seen on wicket alone, and no project had an orphaned definition. The one
wicket row with `dead` null (21edccb) changes only docs, a script and a JavaScript file: no Python
or Rust file, so the measure is null, not 0.

What the wrong ones are:

- `copies_missed`, wicket: the two "copies" of an edit that adds a `manifest_digest` key to one JSON
  builder are two other JSON builders (`receipts_json`, `row_with`), alike in the skeleton only;
  the edit in `hosts.rs` that moves one 403 message into helpers is "missed" by two other
  refusals that have their own text; `warmdir::sweep` is set against a cleanup that depends on a
  process id in the directory's name. thefuck: a stderr fallback and a `strip()` in the docker
  command parser, "missed" by the go parser, which already reads stderr and strips; a branch-name
  parser, "missed" by the gem command list. So 7 of 9 are functions that look alike over a generic
  skeleton (open a process, read lines, build a response) and are not copies of the edited code.
  The two right ones are what the measure is for: `own_widening` checks the same memory, cpus and
  pids limits as the check the edit added reserves to, and `exited_boxes` is the same `docker ps`
  call over ssh as the one the edit put under a time limit.
- `dead.added`: all four are `const STEP` of a migration file (0062 to 0065), used by a table that
  `crates/wicket-store/build.rs` generates and includes (`m{file}::STEP`). That is a use fp's
  by-name sweep does not see (generated code); every migration file has the same constant, so it
  is one cause, and it recurs for any code a build script names. It is a fault of the dead-code measure on main, not of the change measures: main's own build (c9e288b) gives 60 high-confidence dead items on wicket 807959fd, all these constants (a bead is filed; note 34 says so beside wicket's row).

So on these two projects most of what `copies_missed` and `dead.added` list is wrong, and the lists
are not advice. What this reading does not say: whether another history gives other places, the
quality of `clones_added` and the pairs (not read here), or any Python application besides thefuck.

## Known limits

- `dead.added` and `dead.orphaned` use fp's by-name sweep (note 34): a definition used only from
  generated code, a build script or macro output counts as dead.
- `copies_missed` counts copies by the clone detector's pairs; two functions with the same shape
  and different data are a pair. Edits are token edits with the literals' text kept.
- Numbers only in `fp review --json` and `fp calibrate --dump`.
- A file renamed and edited at once is a deleted and a new file, matched only by identical
  definition text: a dead function in it counts as `dead.added` (found by the review of the code,
  not by the reading above; `docs/commands.md` says so beside the other limits).
- A syntax error on either side is not marked in `change_measures` (see `docs/commands.md`).
- The review text path (fp-07z) can use the same single measurement later; it does not now.
