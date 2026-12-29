# 37 · Advice on copies: which kinds are right about 8 times in 10, by the first reader (fp-3mz)

Question: of the copies and repeated rules fp finds, which kind is right often enough to be shown as advice ("whoever changes this one should look at the other"), and what cut finds it? fp's output is unchanged by this work.

## Result

- **Copies above one cut are right about 8 times in 10 by the first reader, on pairs never seen when the cut was chosen** (33 of 40 on the fresh draw; the next bullets give 31 with a second reader's verdicts, and 27 of 34 with one pair per group). The cut: the shared run is at least 80% of the shorter function's tokens (`run / tokens >= 0.8`; one condition).
- Fresh draw on our three repositories: **33 of 40 right = 82% (Wilson 95%: 68–91%)**. The bar was 32 of 40, so **the margin is one pair**, and the lower bound of the interval is 68%.
- **With the second reader's verdicts on the 16 pairs it read, the same draw is 31 of 40**, below the bar (see "Second reader"). 33 of 40 stays the result because the draw and the reader were fixed before the second reader answered; 31 is a mixed figure (24 of the 40 had one reader only), not a second measurement.
- Pairs from one group are not independent. With one pair per group (the first drawn): **27 of 34 = 79% (63–90%)**.
- Per repository: wicket 16 of 19 (84%, 62–94), microforge 11 of 14 (79%, 52–92), footprint 6 of 7 (86%, 49–97).
- The stricter cut `run / tokens >= 0.9` lies inside the first; on the same draw: 23 of 26 = 88% (71–96%). Information only; the decision was on `>= 0.8`.
- **Outside our repositories the figure is not 8 in 10: 7 of 20 = 35% (Wilson 18–57%; 5 of 20 with the second reader's verdicts on helix h2 and h3)**: helix 7 of 10 and streamlink 0 of 10. 8 of the 13 wrong pairs are generated files that fp should leave out (see below). The figure is given as it is, not corrected; Oval decides about the default for strangers.
- **Two new outside projects after fp-4ml: 12 of 20 = 60% (39–78%)**, under the bar of 14 (see "Two new outside projects"): axum 10 of 10, pytest 2 of 10, all eight wrong ones tests. The advice stays off by default.
- **Repeated rules: not shown.** No cut keeps enough groups to say 8 in 10: the only ones at 8 in 10 on the reading set keep 10 of 140 groups (nodes >= 15: 8 of 10) and 3 of 140 (nodes >= 20: 3 of 3), with intervals from .49 and .44, so no fresh draw was made (table below).
- The cost of the cut: it loses 58% of the right pairs (30 of 52 on the reading set).

## How it was done

1. **Projects.** wicket (454bcab2), microforge (2f092da3), footprint (ea8cfaa9), `fp --json --no-history --no-agents` of release build ea8cfaa. Examples, benches, fixtures, testdata (and wicket's `experiments/`) are left out. Pairs after leaving them out and removing doubles: wicket 713 (285 groups), microforge 239 (111), footprint 99 (40). Rule groups with at least 2 places outside those directories: wicket 1061 of 1391, microforge 177 of 177, footprint 112 of 112.
2. **Reading set and fresh set.** The groups of clones (connected pairs) were split half and half, seed 1225, before any reading (`split-ids.json`, committed first): wicket 143/142, microforge 56/55, footprint 20/20. The cut was found on the reading set and tested only on the fresh set, so no function of the fresh draw is a copy of one that had been read.
3. **Reading, one reader.** I read the pairs myself; no script gave a verdict. Verdicts: RIGHT = whoever changes the shown part of one should look at the other and would be glad to be told; WRONG = same shape by chance or meant to differ; U (cannot tell) counts as wrong. The rule as it stands is `docs/research/37-reading/rule.txt`. It was written down after the first round and not changed afterwards.
4. **Reading set:** 109 copy pairs (wicket 40, microforge 40, footprint 29; the footprint half has only 20 groups) and 150 rule groups (50 per repository, the groups of note 33). First round, original rule in the head: 52% right for both. Re-reading 5 of the first 40 verdicts changed 2 of 5, twice, which was too unsteady to learn a cut from. So the rule was written down, and footprint copies (29), microforge copies (40) and footprint rules (50) were read again without looking at the first verdict: **17 of 119 verdicts changed (14%)**: footprint copies 6 of 29 (f5 wrong to right; f6, f7, f23 right to wrong; f15 and f29 from U to wrong), microforge copies 3 of 40 (m6, m9, m28 right to wrong), footprint rules 8 of 50 (all right to wrong: field-test idioms I had been too lenient on). That is 15 flips between right and wrong in 119 (13%), plus the two U to wrong. Both rounds are in the repository (`verdicts-*`, `round2-*`); the tables use the second round for those three sets and the first for wicket (not re-read). The five early re-reads in `rechecks.txt` changed m22 to wrong, but the blind second round has m22 right, and the tables use the second round. After the 109 copy pairs, 52 are right (48%).

## The cut for copies

Properties that fp works out itself, on the 109 (precision of what a condition keeps):

| condition | kept right/wrong | precision |
|---|---|---|
| size of the shorter function, tokens >= 60 / 100 / 150 | 39/41, 16/13, 6/6 | .49 / .55 / .50 (size does not help) |
| similarity = 1 / < 1 | 26/10, 26/47 | .72 / .36 |
| same function name / other name | 18/5, 34/52 | .78 / .40 |
| same file / not | 29/29, 23/28 | .50 / .45 |
| group of at least 3 functions / 2 | 33/32, 19/25 | .51 / .43 |
| run (shared tokens) >= 60 | 20/5 | .80 |
| **run / tokens >= 0.5 / 0.8 / 0.9** | 38/19, **22/2**, 20/1 | .67 / **.92** / .95 |

"Kind of code" (row mapper, printer, wrapper...) is only my reason for a verdict; fp cannot see it, so it is not a condition.

Candidate cuts (kept right / kept wrong / lost right, per repository; pairs of the whole repository left):

| cut | wicket | microforge | footprint | all |
|---|---|---|---|---|
| **run/tokens >= 0.8** | 14/0/13, 235 of 713 | 5/1/8, 43 of 239 | 3/1/9, 13 of 99 | 22 R, 2 W, lost 30; .92 (.74–.98) |
| run/tokens >= 0.9 | 13/0/14, 194 | 4/0/9, 30 | 3/1/9, 10 | 20/1, .95 (.77–.99) |
| run >= 60 and run/tokens >= 0.5 | 11/0/16, 202 | 4/0/9, 44 | 3/0/9, 12 | 18/0, 1.00 (.82–1.00) |
| similarity 1 and same name | 7/0/20, 129 | 2/0/11, 14 | 6/0/6, 19 | 15/0, 1.00 (.80–1.00) |

The cut was chosen after looking at these tables, so its 22 of 24 on the reading set is optimistic (22 of 24 came from the very pairs the cut was found on). The fresh draw above is the figure.

What the cut loses: 30 of the 52 right pairs of the reading set, mostly near copies where the function differs around a shared core (row mappers of one struct, the arms of a match) and short functions. In footprint's own repository, 3 of 12 right pairs are above the cut. What it keeps is mostly identical or near identical bodies: test stubs repeated in browser tests, a seconds-to-words ladder written in three crates, `median`, a civil-date conversion, the same mapper of one struct, two cache puts.

### The fresh draw

- Pool: pairs of the fresh half above the cut, outside the left-out directories, none with a function from the 109: wicket 36 pairs in 29 groups, microforge 22 in 12, footprint 7 in 7.
- Draw: seed 1226, at most 2 pairs per group, 14 wicket / 13 microforge / 13 footprint. Footprint has 7, so its 6 missing went 3 and 3 to the others; microforge has only 14 drawable pairs at two per group (12 groups), so its 2 missing went to wicket (committed before reading): **19 wicket, 14 microforge, 7 footprint = 40 pairs from 34 groups**. A kind is shown only if 32 of 40 are right.
- 33 right, 7 wrong. The wrong ones: two different digests over different JSON (w5); two notifiers sending different notices (w16); two state-marking functions for different events (w19); two thin client commands that share only the call shape (m1); two responders with different content types (m6); two list queries of different tables (m11); two XDG lookups for different directories (f1). No U.
- **Borderline.** Four right verdicts are the kind where I could have said wrong: w1 (OpenAI chat and responses usage: same cached-token logic, different field names), w8 (signing a prefix grant and a standing grant: same flow, different generated code), m4 (two state files written to a temp file and renamed), m13 (two git runners in one file with the same failure message). They are counted right because a fix in the shown part would be looked for in the other. With two of them wrong the count would be 31 of 40 and below the bar. The figure stays the one read first; the second reader (below) saw these four mixed in, unmarked.
- Within one file or across files (information only, from the verdicts already given; cut and verdicts unchanged): **pairs within one file 18 of 23 right (78%), across files 15 of 17 (88%)**. By repository, same file / across: wicket 6 of 8 / 10 of 11, microforge 10 of 13 / 1 of 1, footprint 2 of 2 / 4 of 5. The difference is 3 pairs in 40 and says nothing sure either way. Among all pairs above the cut outside the left-out directories, 124 of 291 lie within one file (wicket 88 of 235, microforge 34 of 43, footprint 2 of 13).
- Re-check after the 60 verdicts: 5 early ones (w1 w8 m4 m13 h2) were re-read blind: 0 changed.

## Outside our repositories

Applications from a list written from memory and committed before cloning (scripts: `step4-plan.txt`); criteria: runnable target, at least 15k code lines, 10 commits in 60 days, 3 authors in the last year, not used in notes 32–34 or `idiom-sources.json`, not nvbn/thefuck. Clone with `--shallow-since 1y`. Ten pairs above the cut, at most 2 per group, seed 1226, ids committed before reading.

| project | commit | pairs above the cut | right |
|---|---|---|---|
| helix-editor/helix (Rust, 109k lines, 102 commits/60 d, 188 authors) | ffcec2edeb99 | 37 in 25 groups of 292 pairs | 7 of 10 (40–89%); one per group 6 of 8 |
| mitmproxy (Python, TypeScript) | 484d8a5b4f13 | 14 in 8 groups of 124 | 7 of 10 (40–89%): **not counted**, it was one of the projects of the dead-code draw (note 34) |
| beetbox/beets | c7422d1933b2 | 5 in 5 groups of 101 | not read: fewer than 10 |
| streamlink/streamlink (Python, 95k lines, 54 commits/60 d, 27 authors) | 56327577d619 | 100 in 10 groups of 784 | 0 of 10 (0–28%) |

Counted: helix + streamlink = **7 of 20 (35%, 18–57%)**.
- Streamlink: 8 of the 10 drawn are in `src/streamlink/webbrowser/cdp/devtools/`, generated from the Chrome protocol specification (`# DO NOT EDIT THIS FILE! This file is generated`); 92 of the 100 pool pairs are there. The other two are the same page-scrape idiom with another key in two site plugins. Nobody edits a generated file, so a change to one says nothing about the other: wrong.
- mitmproxy had 3 wrong pairs from generated code too (a kaitai parser, `web/src/js/filt/command.js` made by a parser generator).
- Why the generated files stayed in: `walk::machine_written` recognises only "Code generated ... DO NOT EDIT" on one line and "@generated". Filed as fp-4ml. A corrected figure is not given as the result; helix alone is 7 of 10, the three wrong ones being two loops that log different messages and two pickers for different roots.
- So for strangers: on the 20 counted, 7 of 20 is well under 8 in 10 and the interval is wide; with the generated files out the figure would be better, but that is a different measure.

## Repeated rules: no cut

Of the 150 note-33 groups, 10 fall away (all wicket: they have fewer than 2 places outside the left-out directories); 140 are left, 64 right (46%): wicket 20 of 40, microforge 29 of 50, footprint 15 of 50. 17 of the 150 could not be matched to a current pattern (counted as nodes 0). Nodes come from the group (`subtrees`) and are not in fp's output; they were taken from a throwaway build that printed them (not committed).

| condition | kept right/wrong | precision (95%) | whole repository: groups left (wicket / microforge / footprint) |
|---|---|---|---|
| all 140 | 64/76 | .46 (.38–.54) | 1061 / 177 / 112 |
| nodes >= 10 | 25/11 | .69 (.53–.82) | 356 / 64 / 32 |
| nodes >= 12 | 14/8 | .64 (.43–.80) | 244 / 45 / 21 |
| nodes >= 15 | 8/2 | .80 (.49–.94) | 142 / 23 / 12 |
| nodes >= 20 | 3/0 | 1.00 (.44–1.00) | 46 / 10 / 2 |
| nodes >= 10, no literal (text heuristic) | 10/4 | .71 (.45–.88) | – |
| literal / no literal (of all 150) | 39/45 / 31/35 | .46 / .47 | – |
| 3 or more functions / 2 (of all 150) | 29/38 / 41/42 | .43 / .49 | – |
| all places in one file (of all 150) | 21/26 | .45 | – |

The rows marked "of all 150" count all 150 read groups, the others the 140 left.

The best of these cuts (nodes >= 15) is only just at .80 on the groups it was picked from and keeps 8 of the 64 right ones; no fresh draw was made. **A kind under 8 in 10 is not shown**: repeated rules are not shown. A rule is right when it states a decision (what counts as X) written 2 to 5 times in one repository; it is wrong when it is a field test or an idiom (`x.state == ..`, `!is_test`, a NotFound arm), and fp cannot tell the two apart from the expression alone.

## Consequence (Oval's decision)

Because of the 7 of 20: the advice on copies (`run/tokens >= 0.8`) is intended for wicket, microforge and footprint, and **off by default for everybody else**, until two new outside projects reach 14 of 20 after fp-4ml (bead fp-iwa). They did not: 12 of 20 (see "Two new outside projects"). It is conditional: the bar of 32 of 40 was met by one pair with the first reader (33) and missed with the mixed count (31), so nothing is switched on for our three before fp-jga's trial. The switch in `footprint.toml` belongs to fp-ydx; nothing is built for it in fp-3mz. Our three repositories get the line only after fp-jga's trial on the last merged changes (the trial's examples decide). Rules: not shown.

Pairs with one side in a left-out directory were not read: wicket has 178 of them (120 above the cut), microforge and footprint none; fp-ydx leaves such a pair out when either side lies in a skipped directory. Wicket's `experiments/` was left out of the reading, so **wicket's 16 of 19 holds only with `experiments/` in the skip list** (the default list does not have it: a project that wants the advice there lists it).

## Second reader

A second reader judged 23 pairs blind: the pairs were mixed, with code and paths only, no verdict, no cut, no mark for the borderline ones. It had the rule (`rule.txt`) and no repository. **Both readers are the same model (claude-sonnet-5-5), so the agreement is a weaker check than two different models would give.** The 23: 16 from the fresh draw of our repositories, **among them all four borderline pairs (w1 w8 m4 m13), so they are not a random part of the 40**; 4 from helix and 3 from streamlink.

- **Agreement: 17 of 23 (74%).** The four borderline pairs: 2 of 4 (m4 and m13 stayed right, w1 and w8 went to wrong). The other 19: 15 of 19. On the 16 from the fresh draw: 12 of 16; helix 2 of 4; streamlink 3 of 3.
- **The six differences** (mine / second reader's; what each saw, no ruling on who is right):
  - w19 W/R: I saw two state-marking functions for different events; the reader saw near-identical state-note plus audit logic for the agent fence that a fix in one would mirror.
  - m9 R/W: I saw collecting all lines under the lock written twice; the reader saw two snapshots of LINES that then call a different method on each line, a thin shared idiom.
  - w1 R/W (borderline): I saw the same cached-subtract logic in OpenAI chat and responses usage; the reader saw parsers of two different response formats with different field names, different on purpose.
  - w8 R/W (borderline): I saw the same sign-and-add flow for prefix and standing grants; the reader saw thin wrappers that differ in the code generator they call (and was unsure: the signing logic is duplicated, the generators differ).
  - h2 R/W (helix): I saw the modifier mapping for termina and for crossterm, where a new modifier belongs in both; the reader saw conversions from two libraries' modifier types, which differ by design.
  - h3 R/W (helix): I saw the table of line endings in `from_char` and `from_str`, where a new ending belongs in both; the reader saw two matchers over different input types in one table (`from_str` adds Crlf), shapes dictated by the types.
- **What the reader's verdicts would give.** On the fresh draw, with the reader's verdicts for those 16 pairs and mine for the other 24: **31 of 40, below the bar of 32** (w19 +1, m9 -1, w1 -1, w8 -1). It is a mixed figure, not a second measurement: 24 of the 40 had one reader only, and the 16 contain all four borderline pairs. **Outside:** with the reader's verdicts on h2 and h3, helix + streamlink is **5 of 20**, not 7.
- The result of note 37 stays the figure read first (33 of 40), fixed before the second reader answered: no new draw, no changed cut, no verdict changed after seeing the reader's. The margin of one pair lies inside the disagreement of two readers. Whether the advice is turned on for our three repositories is decided by the trial's examples (fp-jga); it is off by default until then.
- **Who, which model, which pairs.** The plan committed before the fresh pairs were read (`step4-plan.txt`, line 7) named a DeepSeek child and 20 of the 60 pairs drawn. The reader that ran was `reader-3mz` on claude-sonnet-5-5: the DeepSeek key was over its limit when the reader was started (HTTP 429), and the coordinator moved both readers of this work to Sonnet. The 23 pairs were chosen by me after all verdicts were read: 20 at random from the 60 that count (seed 1226) and the four borderline pairs I had named in advance (one was already among the 20), so they are not a random part of the 40. The model that wrote the first verdicts and the second reader's model are the same.
- The reader's answer (ids r1..r23, shuffled) is in `37-reading/reader-answer-ids.txt`; the pack and the key are on the data branch.

## Two new outside projects (fp-iwa)

Question: is the advice right often enough in projects that aren't ours to be on by default? The bar, set beforehand: 14 of 20 on two projects not used before, after fp-4ml.

**No: 12 of 20 = 60% (Wilson 95%: 39–78%). axum 10 of 10, pytest 2 of 10.** The default stays off.

| project | commit | lines in its language | advised pairs | right |
|---|---|---|---|---|
| tokio-rs/axum (Rust) | 216d1aebdd00 | 49,418 | 13 in 11 groups | 10 of 10 (72–100%) |
| pytest-dev/pytest (Python) | f0b067d1921a | 119,222 | 16 in 11 groups | 2 of 10 (6–51%) |

- **Passed over** for fewer than 10 pairs: celery/celery (5c67264064e1, 136,161 lines, 3 pairs) and python-poetry/poetry (3cc663a73852, 82,181 lines, none).
- With one pair per group (the first drawn): 11 of 17 (axum 9 of 9, pytest 2 of 8).
- All 8 wrong pairs are in pytest. No generated file is among the 20.

**How.** The projects, their order, the criteria, the rule that picks the commit, how pairs are taken and drawn (seed 1227, 10 a project, at most 2 a group) and how they are read were committed before any clone (`37-reading/iwa/plan.txt`); the drawn ids before any pair was read; the verdicts, one pair at a time, before the second reader. The question and the rule are `rule.txt` as above. The pairs are what a user sees: fp of 8f8d96cf, `[copies] advice = true` and the default skip list, every pair `fp plan --json` names over all measured files. **The draws above were made before pairs were joined to one per finding**, and grouped over all of the detector's pairs, below the cut too; a group here is advised pairs joined where they share a function or one encloses another.

**The two projects are far apart, 10 of 10 and 2 of 10, so 12 of 20 describes neither**, and two projects say little about others.

**Second reader.** 10 of the 20, the last 10 of the seeded shuffle, blind: `rule.txt` and the pairs with their code in a new directory, no verdicts, reasons or figure (answer in `37-reading/iwa/second-reader.txt`). **9 of 10 agree.** On those 10 it says 6 right, the first reader 7; the difference is r1 (the `Debug` impls of two sibling middleware types: it took them for the printer idiom the rule names). With its 10 verdicts and the first reader's other 10 the total is 11 of 20, a mixed figure. It is of the same model as the first reader (claude-sonnet-5-6), a session started without tools in the first reader's box: told not to look elsewhere, and given nothing to look with, but not another box.

**An observation made after the reading, not a rule.** All 10 pairs drawn from pytest are two test functions in one file. In the 8 wrong ones the two share the steps around their subject (write files, run them, compare the output) and differ in the program they write and the result they expect. fp counts every literal as one symbol, so a whole test program in a string is one token and the shared steps reach 80%.

Counted afterwards, from the verdicts already given (no new reading), over all 90 pairs read at cut `>= 0.8` (`iwa_count.py`): pairs with both ends in test code against the rest.

| project | both ends in test code: right | the rest: right |
|---|---|---|
| wicket | 6 of 6 | 10 of 13 |
| microforge | – | 11 of 14 |
| footprint | – | 6 of 7 |
| helix | – | 7 of 10 |
| streamlink | – | 0 of 10 |
| mitmproxy | – | 7 of 10 |
| axum | – | 10 of 10 |
| pytest | 2 of 10 | – |
| all | 8 of 16 = 50% | 51 of 74 = 69% |

- **It does not hold for test code as such:** wicket's 6 test pairs are all right (near-identical stubs). What was wrong is pytest's kind, and one project cannot say how common that is.
- The rest includes 9 pairs with a side in a generated file that fp of 8f8d96cf leaves out (streamlink 8, mitmproxy 1), so the two columns are not a like comparison.
- fp itself calls none of the 16 pairs tests: pytest's suite is under `testing/` in files such as `fixtures.py`, wicket's browser and acceptance tests under `ci/`. "Test code" here is fp's notion or one of those two directories, a rule set on seeing the paths. `testing` is not made a default test directory: in other projects a directory of that name holds helpers that ship, and a project can set `[tests] dirs`.

**What else to know.**

- **This is a quick reading.** From the session log: 20 separate calls, one pair each, no two pairs shown together. Each showed both functions whole (the longest is 45 lines). A verdict was written by the command that opened the next pair, so it was composed before that pair was seen. The first pair was shown at 20:03:12, by the command that committed the draw, and the last verdict written at 20:04:11; the verdicts' commit is 69 seconds after the draw's. That is 1.6 to 8.5 seconds from a pair shown to its verdict sent, and before 6 of the 20 verdicts the log has no thinking step. They are quick judgements by one reader; the second reader's 9 of 10 is the only check on them.
- The re-read of 5 changed none, but it was not blind: the list of first verdicts had been printed just before it. It counts for nothing as a check.
- Borderline, as the first reader judged: r1 and r4 (the two `Debug` pairs) and p3 (one test scenario with `autouse` changed, where the rule names tests with different aims) are counted right and could be wrong; p8 (two overrides in opposite directions) is counted wrong and could be right. All of them one way or the other gives 9 to 13 of 20: under the bar either way.

## What to check and what is not known

- The figure for our repositories rests on one reader (me) and on 40 pairs; the second reader's agreement is above, in "Second reader". The margin over the bar is one pair.
- The three repositories are ours and written with agents; the two outside projects do not support the same figure (35%), and mitmproxy (counted separately) 7 of 10. 20 pairs from two projects say little about strangers in general.
- The reading set was used to choose the rule and the cut; only the fresh draw is a test, once, with no second attempt at the cut.
- Not done: a corrected figure without generated files, cuts for rules on a fresh draw, languages other than Rust, TypeScript, JavaScript and Python among the outside projects.

## Where the data is

`docs/research/37-reading/` (the section on review and hook: `review/`, the verdicts, keys and lists of both kinds): `rule.txt`, `split.txt` and `split-ids.json` (the split before the draws), the draws as ids (`draw-reading.json`, `draw-fresh.json`, `draw-outside*.json`), `step4-plan.txt` (everything fixed before the fresh pairs were read), all verdicts with one-line reasons (`verdicts-*`, `round2-*`, `rechecks.txt`, `fresh/`), `rules-props.json`. Scripts: `scripts/advice-reading/`, the record of what was run: they have fixed paths of the box they ran in and `rules2.py` needs the output of the throwaway build, so they don't run as they are. The code of the sampled pairs of other projects and the pack given to the second reader are on the data branch `agent/data-fp-3mz-reading`. The reading of axum and pytest is in `37-reading/iwa/` (plan, projects passed over, draws as ids, verdicts, re-read); its scripts, `scripts/advice-reading/iwa.py`, `iwa_show.py` and `iwa_count.py` (the count of pairs in test code), run as they are.

## Copies in `fp review` and the hook (fp-07z)

**Result: neither kind is shown.** `fp review` and the hook give no advice on copies. Two kinds were tried
against the bar of 8 right in 10 (the bar of this note), with the cut `run / tokens >= 0.8` of the first part.

- **Copy added** ("the new function repeats an older one"): 38 of 67 rows right at 0.8 = 57%. Below the bar.
- **Copy left out** ("a copy of the function you edited was not edited"): 4 of 22 places as read. The reading mostly used another meaning of "right" than the one set before it (see
  Method), so 18% is not a clean measurement; by the rule that was set it is at most 15 of 22 (68%). Below
  the bar of 18 either way.
- **These figures are for this wording and this cut on our three repositories** (wicket, microforge, footprint),
  read by one reader. It is not a figure for copies in general, and says nothing about the advice `fp plan`
  gives (`[copies] advice`), which was decided on pairs and not on changes.

### Method

fp's measures of fp-78w.11 (`pairs_added`, `copies_left_out` and `orphaned_defs` of a change, build 848fcfb;
one `fp calibrate --dump` per repository, a row per change) were run over the newest 300 changes of each repository (first-parent, pinned commits). The dump has a row
per change; 24 (wicket, of 300) and 21 (microforge) rows are missing without a log line; for
footprint, of the 300 requested, 81 rows are missing: 35 don't exist, since it had only 265
first-parent changes, and 46 are unexplained. The kind `orphaned_defs`
found 0 places in all three. Probe dumps from a build with the places printed (commit ec438513)
were equal to the 848fcfb ones (footprint byte for byte; microforge newest 279 and wicket 276 rows equal as JSON).
Seed 20261225 for every draw.

- **Added.** Every finding at 0.8 or above was read (67 rows: wicket 23, microforge 30, footprint 14) with the
  run and the token count in view; RIGHT = whoever wrote the new function would be glad to be told, calling or
  sharing the older one is reasonable; undecided = WRONG. Verdicts: `37-reading/review/verdicts-added-*.txt`.
  Wicket 13 of 23 (9 of 19 distinct functions), microforge 15 of 30 (11 of 24), footprint 10 of 14.
- **Strict cut.** Because 57% is low I looked for a cut that keeps the right ones: `run >= 80` and
  `run * 10 >= tokens * 9`. It was fixed on 22:01Z 25 Dec (mine; the coordinator tried `>= 0.9` alone at
  22:03Z and went back). It was chosen after reading wicket and fits wicket (6 of 6). On the rest it
  needed 20 places outside wicket's first 23 to be tested, and had 18 (microforge 6, footprint 1, microforge
  older 3, wicket older 8): too few, so the added kind was not shown. Of the 18, microforge's 6 and footprint's
  1 had been read with the numbers in view, among the 67 rows, and **all 7 were right** (wicket's 6 of 6 is the
  part the cut was fitted on); only the 11 older ones were never opened. 7 is too few to show that the cut
  holds. The 18 were counted before the check for a pair counted twice.
- **Left out.** Places counted at 0.8: at line level 23 (footprint 5, microforge 9, wicket 9); by finding
  18, one place per change and function (closures merged into their function; the same place in several rows
  once). The merging was decided after both numbers were known and before any place was opened. Under 20 would
  have added older changes (rule of 22:15Z: microforge, footprint, wicket in that order); 18 < 20, so
  microforge's older 4 joined (2 of them ambiguous, decided by the commit): **22 places** (newest 18:
  footprint 5, microforge 4, wicket 9; older 4, microforge).
- **Reading, blind.** I read the 22 with a viewer that shows the subject of the change, the new function after
  the change, the diff lines that touch it, and the copy as it stood, with no run, tokens, similarity or part.
  undecided = WRONG. The rule set before the reading: RIGHT = someone who knows the code would want, or have to
  decide, the edit in the copy too. While reading I mostly had the rule of the added kind in mind
  instead (the new function does the same job as the copy, and sharing or calling it is reasonable). Places 1,
  12 and 13 follow the rule that was set, 17 (RIGHT) and 9 (WRONG) the other, 3 and 14 probably the other.
  No verdict was changed for it. The result does not hang on it: take the 11 doubtful WRONG places (2, 3, 5, 6,
  8, 9, 11, 14, 15, 16, 18) as all RIGHT and it is 15 of 22 (68%), still under the 18 needed. The reasons of
  the other 7 WRONG places (4, 7, 10, 19, 20, 21, 22) are about the edit itself, so they hold under the rule
  that was set; place 5's reason is half about the job ("a different job from the session loop"), so it is
  among the doubtful. This check was made after the count. The verdict file (sha256 f08743a8...) was sent to the coordinator before the count and
  the key (which place is which part and change) after.
  Verdicts and reasons: `left-out-verdicts.txt`; the key `left-out-key.txt` and `.json`, the list
  `left-out-list.json` (`37-reading/review/`).
- As read: 4 of 22 right (places 1, 12, 13, 17) = 18%: footprint 2 of 5, wicket 1 of 9, microforge 1 of 8;
  newest 4 of 18, older 0 of 4; **by distinct new function 3 of 19** (1 and 13 are one change);
  15 changes carry the 22 places and 3 of them have a right place (2 + 1 + 1), so no large change carries it.
  The bar was 18 of 22.

### Sequence of decisions (25 Dec UTC, minutes of the coordinator's comments in the bead; "not recorded" where it has none)

1. Plan, seed and rules sent to the coordinator before any dump; go received (time not recorded).
2. Dumps at 848fcfb (newest 300 per repository); added rows read, all 67 with run and tokens in view
   (time not recorded).
3. 22:01 my strict cut fixed. 22:03 the coordinator's mistaken change to `>= 0.9` alone, taken back about
   22:04, before any test row. 22:15 the rule for older changes. 22:16 run plan and probe build settled.
4. 22:38 probe accepted; first counts of both kinds. Probe dumps (places printed) equal to the 848fcfb ones;
   wicket's newest-300 probe ran 1726 s and overlapped a deploy of 23:01-23:20, but ended complete (exit 0).
   Wicket's older 300 (checkout of the parent of the oldest row): 284 rows (16 dropped), 1671 s, 345 MiB, dump
   sha256 04a01ab88de4...
5. 23:24 left out stated as 23 to 25 places. 23:45 added final = not shown (18 of the 20 needed), reading of
   the left-out places ordered. 23:51 the count corrected to 18 findings, so the older rows join.
   23:55 the final set of 22 places.
6. 23:59 verdict sha256 recorded (f08743a8...), the key after it. 26 Dec 00:00 result 4 of 22. The
   coordinator ruled: not shown, no second reader, no other cut, no code in `fp review` or the hook.

**Checksums.** Recorded before the count: verdicts f08743a861603eec... (full:
`f08743a861603eecb05458eea7e10e4238bb44446c9b9995b4ed9982c46b1ecb`), list `31b270ca...`, key
`02a5a464...`. `left-out-list.json` and `left-out-key.json` are the recorded files byte for byte
(`left-out-key.json` has the recorded sum). `left-out-verdicts.txt` is **not**: afterwards, for this
publication, I replaced a private path in its first line (the viewer's script name) and one phrase on place 18's
cause; lines 2 to 23, the verdicts and reasons, are unchanged. The committed file's sha256 is
`eb09139189d944c27b60e7f9e906b775ca33cccee2af03491fdd5ee6c31dbf88`. `left-out-key.txt` is the same key as
text, made afterwards from the list and the key (sha256 `c035d5f4...`), with no recorded sum.

### Limits

- One reader (me); no second reader for either kind. The added kind was read with run and tokens in view, so
  knowing them may have influenced the verdicts.
  No left-out place was opened before 23:55 (the footprint rows read before the older-changes rule was fixed
  were its added rows).
- The strict cut was fitted on wicket and the other repositories had too few places to test it.
- **The viewer chooses the change for each place** (the first candidate change whose edit changes the new
  function's body); a row names the copy (path, function) and not the edited function.
  - Place 9 (microforge `Client.whoami` ~ `Client.approve`): the list's first change 1cc28765f0 does not change
    whoami's body (`git diff 1cc28765f0^ 1cc28765f0 -- src/client.rs` has nothing on `api/whoami`; it adds
    `heartbeat` calls); 256000ee28 does, so I read that one. No fault in the measure.
  - Place 18 (microforge `load` ~ `approval`): the new function is the row-mapper closure in
    `merge_queue.rs` `load` (hunks `@@ -85` and `@@ -89` of 401af2693b); my viewer took the path from the copy
    and looked at `load` in other files first. The viewer's fault, not the measure's: the row names the copy
    (`src/passkeys.rs`, `approval.<anonymous>`), correctly. Verdict WRONG (an `Entry` mapper and an `Approval`
    mapper, different tables). Places 9 and 18 I treated so while reading, before counting; the coordinator
    confirmed it without having seen the result.
  - Places 6 and 11 (footprint `Graph.all_affected_tests`, `Graph.affected_tests` ~ `Graph.reach`) are a
    judgement: WRONG because the edit says the new links are not reading dependencies; another reader may
    say RIGHT. Places 2 and 16 (copies of regexes in `experiments/` prototypes) are undecided = WRONG.
- Not checked: wicket's build.rs change (row 148, 663395cd7) was not looked at; the 24/21/81 dropped rows
  could hold other findings.
- Three repositories of one author; these figures say nothing about other projects.
