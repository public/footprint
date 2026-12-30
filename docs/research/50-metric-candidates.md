# 50: Five candidates for new metrics: none is worth building now

*Desk study for fp-6v1.6. It only reads the notes already here; nothing new was measured
and no code changed. Figures are correlations beyond size unless a note says otherwise;
each note gives its noise level and limits.*

The rule was to file a metric only when the measurements already show a signal for the
part of a change it would measure. None of the five has one that a metric of its own
would add to. Duplication, also on the original list, is settled elsewhere
([33](33-repeated-rules.md), [36](36-change-measures.md)).

| Candidate | What exists | Verdict |
|---|---|---|
| Concept scatter | Breadth of a change predicts trouble; no concept was ever measured | Not worth building |
| Exhaustive matches | Nothing | Not worth building |
| Locate cost | Where reading goes; a name proxy that did not hold | No metric; one measurement could be tried |
| Closure (interface against body) | Evidence against its premise | Not worth building |
| Indirection depth | Reach, already a finding; depth itself unmeasured | Not worth building |

## Concept scatter

How many places one idea is spread over. No note identifies concepts or measures their
spread, so there is only evidence about neighbouring things:

- **Changes that touch more code files go wrong more.** SWE-bench agents failed 42% of
  one-file fixes, 72% of two-file and 85% of three-or-more
  ([18](18-change-size.md)); files, not packages, carried later fixes in the craft
  workspaces and Beads ([19](19-craft-breadth.md), [20](20-beads.md)). fp has this as
  `wide_change`, and names the partner files through `co_change`.
- **Changes with more distinct names go wrong more**, weakly: +0.11 (SWE-bench failure),
  +0.03 (AIDev review rounds), +0.10 (wicket later fixes); a file's vocabulary predicted
  nothing ([22](22-placement-and-symbols.md)).
- Numbers shared between files went with *less* reading (−0.26, re-reads −0.17 on wicket)
  and fewer tokens and turns (−0.15, −0.16), probably marking kinds of file
  ([13](13-every-metric.md)).

The cost that scatter would explain is already reported from the change and the history. A
measure of concepts would first need a way to find them, and nothing here says that would
add to the file count.

## Exhaustive matches

Sites that must all change when a variant is added. No note measures matches, enum
variants or wildcard arms, against any outcome. Breadth (above) is not evidence for this
in particular. Not worth building without a sign that missed or numerous sites cost
something, for instance later fixes that add a forgotten arm.

## Locate cost

What it takes to find the place to edit ([01](01-agent-cost-of-code.md)).

- Agents' reading is found by the dependency graph: fp's reading list held 94% and 87% of
  reads in other files before the first edit (pydantic, moto), against 6% and 1% for the
  definitions the changed functions use. In the one run inspected the agent walked from
  the issue's entry point to the change, paging through files
  ([07](07-symbol-resolution.md)).
- **Name ambiguity**, the measure nearest to search noise, agreed with nothing across
  datasets ([13](13-every-metric.md)). With failure it was −0.13 on SWE-bench, the opposite
  of the expected direction, and −0.04 on SWE-rebench ([15](15-agent-failure.md)).
- On the constructed invoicing app, agents on the messy variant made more searches (8.06
  against 5.98 a run) and read fewer files (4.54 against 8.08). Many things differ between
  the variants, so nothing is attributed to findability ([35](35-clean-vs-messy-runs.md)).
- A lexical short-name share separates the two constructed pairs, in sample, and has not
  been tried against any agent outcome ([38](38-name-quality.md)).

No metric is worth adding on this. What has **not** been done is to use the locate phase
itself as the outcome: notes 13 and 15 scored name ambiguity against reads, cost and
failure, not against searches and what they returned before the first edit
([12](12-candidate-metrics.md) suggests the latter). That test would use measures fp
already has and published runs, with no model call. It is the one thing here that could
change a verdict, and it may well find nothing.

## Closure: interfaces against bodies

The idea is to count a dependency's interface where it can be trusted and its body where
it cannot ([01](01-agent-cost-of-code.md)). Its premise is that what gets read follows the
definitions a unit uses.

- It did not: the definitions the changed functions use, bodies included, held 6% and 1%
  of reads in other files, and agents read in windows of 21 to 41 lines, often continuing
  the last one ([07](07-symbol-resolution.md)). Interfaces alone are smaller still.
  That was two Python repositories and 2024-era agents, and it measured reading, not
  whether a closure predicts cost, which was never tested.
- Interface size held on wicket only, across its three views
  ([13](13-every-metric.md)).

Not worth building. fp's reach, over whole files, is what the reading follows.

## Indirection depth

How many layers a reader passes through. No note measures depth, dispatch fan-out or
registration indirection ([12](12-candidate-metrics.md) lists the last two).

- Reach, code within two hops, predicts reads on wicket (+0.27, re-reads +0.23) and turns
  across published tasks (+0.17) ([13](13-every-metric.md)); fp has it as `wide_reach`.
  It measures how much is within reach, not how deep.
- Following the used definitions a second hop left the share of reads covered unchanged
  to the percent: 6% on pydantic, 1% on moto ([07](07-symbol-resolution.md)).

Not worth building.
