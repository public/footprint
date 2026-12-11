# 21: bun: an agent's pull requests, and what its rejections mean

*Research note, 2026-12-11 (fp-2bz.10). 2,000 closed pull requests at random from bun
(`oven-sh/bun`) opened from 1 June 2026, when bun moved from Zig to Rust (11 Rust files in
April 2026, 1,422 in June, no Zig by August). Data: package `bun-prs` 2026-12-11; scripts:
`scripts/github-prs` (`sample … 2000 2026-06-01`, `later-fixed`, `analyse`). Exploratory.*

**Why bun.** The screen (note 17) found bun's pull requests reviewed and mostly rejected: the
outcome fp has least of. Since June 2026, 12,712 of its 15,725 pull requests come from
`robobun`, bun's agent (branches `farm/…`, `robobun/…`, `claude/…`), and only 18% of those
were merged, against 59% of people's.

## Outcomes

- **Bot findings:** inline comments by review bots (`claude[bot]`, CodeRabbit) on the 1,273 pull
  requests a bot reviewed (of 1,554 touching code).
- **Not merged:** 79% of the sample, 81% of `robobun`'s.
- **Later fixed:** 14 of 489 merged (3%), too few to use.
- **Comments by people:** rare (most pull requests get none).

**The agent's rejections aren't verdicts.** Rejected `robobun` pull requests were open a median
of 54 days (quarter of them under 26 days, a quarter over 82) before closing: they are swept up
when stale, not turned down on review. Within `robobun`'s pull requests, no fp metric predicts
rejection beyond size and time (the strongest, opaque_types, +0.09 against noise ±0.05), and
neither do size or breadth. Across all authors, rejection follows who wrote the pull request
(81% of the agent's against about 40% of people's in the sample), so metrics that differ
between their changes look protective (I/O metrics −0.09 to −0.11); the sample can't separate
code from author there.

## Breadth (time held throughout)

| Code files | Bot findings: 1 crate | 2+ crates |
|---|---|---|
| 1 | 6.1 (441) | |
| 2–3 | 9.6 (179) | 9.9 (206) |
| 4–9 | 12.1 (57) | 14.7 (259) |
| 10+ | 10.9 (13) | 19.1 (118) |

| Outcome | n | noise | Files, crates held | Crates, files held | Files, crates and lines held | Lines, files and crates held |
|---|---|---|---|---|---|---|
| Bot findings | 1,273 | ±0.06 | **+0.25** | 0.00 | +0.05 | **+0.40** |
| Bot findings, `robobun` only | 1,093 | ±0.06 | **+0.27** | 0.00 | +0.08 | **+0.43** |
| Not merged | 1,554 | ±0.05 | −0.04 | −0.06 | −0.07 | +0.08 |

- **Crates add nothing once files are held** (0.00), the fifth source after SWE-bench, AIDev,
  the craft workspaces and Beads.
- **Lines carry most of the bot findings**, as in the craft workspaces: bots comment on code,
  so more code draws more comments.

## Other metrics, beyond files, crates, lines and time

| Outcome | Strongest |
|---|---|
| Bot findings (n 1,273, noise ±0.06) | rule_comments +0.12, swallowed +0.10, io_process −0.10, max_lcom4 +0.09, cycle_max +0.08, config_gates +0.07, global_state +0.07 |
| Later fixed (n 379, noise ±0.10) | shared_numbers +0.15, io_database +0.13, max_state_flow +0.12, fn_cyclomatic_max +0.11 |

Swallowed errors and configuration gates draw bot findings here as they predicted later fixes
in Beads (note 20). Later fixes are too few to rest on.

## For fp

bun confirms the breadth finding should count code files. Its rejections are the
outcome fp most lacks but measure staleness, not judgement; outcome data on rejections needs
projects where a person closes a pull request after reading it.
