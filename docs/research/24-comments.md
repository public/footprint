# 24: Comments

*Research note, 2026-12-17 (fp-8sv.18). Two sources: wicket's history (282 changes measured,
nearly all by agents, 80 tied to the agent tasks' token costs; `fp mine waste --json --costs`)
and the token study (243 tasks with published agent runs; `fp mine tokens --json`, inputs as in
note 08). Correlations beyond size (wicket) and beyond repository and size (token study).
Noise lines: ±0.12 for wicket's outcomes, ±0.22 for its costs, ±0.13 for the token study.
Exploratory: about 110 cells, so five or six cross the noise line by chance.*

**Question (Alex).** People claim agents' comments make code worse ("slop"). Does commented
code cost agents more or go wrong more, and do changes that add comments?

## Metrics

All measured only, with no finding or advice (fp-8sv.18):

- `comment_density`: comment-only lines per non-blank line, per file and per function, inline
  tests left out.
- `doc_comment_lines`, `doc_comment_density`: the same for doc comments (`///`, `//!`, `/** */`,
  docstrings), so documented and chatty files can be told apart.
- `restating_comments`: comments of at least 2 content words of which at least 60% appear in
  the code they sit beside or above (`// increment counter` above `counter += 1`). Doc comments
  on exported items are left out.
- `stale_comments`: comments naming an identifier the file no longer has.
- `comments_added`, `comment_share_added`: comment lines a change adds, and their share of its
  added code lines.

## Results

| Metric | wicket: CI failed / sent back / fixed later | wicket: tokens / calls | token study: total tokens / turns / failed |
|---|---|---|---|
| Comment density | 0.00 / −0.07 / −0.04 | +0.07 / +0.08 | +0.02 / +0.04 / −0.12 |
| Doc comment density | −0.05 / **−0.14*** / +0.02 | +0.16 / +0.11 | +0.06 / +0.09 / −0.07 |
| Restating comments | +0.06 / +0.01 / +0.08 | **+0.30*** / **+0.23*** | −0.03 / −0.02 / −0.10 |
| Stale comments | −0.02 / −0.01 / +0.06 | +0.17 / +0.09 | −0.02 / 0.00 / **−0.15*** |
| Comments added | **−0.17*** / +0.04 / **+0.14*** | +0.02 / −0.03 | **+0.15*** / +0.12 / +0.11 |
| Comment share of added lines | −0.07 / +0.08 / +0.01 | +0.09 / +0.10 | **+0.18*** / **+0.16*** / +0.09 |
| Rule comments (before) | +0.11 / +0.06 / +0.09 | +0.21 / +0.11 | +0.05 / +0.06 / +0.03 |
| Documented exports (before) | −0.04 / −0.01 / −0.04 | +0.11 / +0.16 | **+0.17*** / **+0.15*** / −0.06 |

\* past noise. In the token study the change is the task's reference fix, written by people,
not the agent's patch; output and reasoning tokens follow total tokens (comments added +0.22
and +0.21, comment share +0.24 and +0.25).

- **How commented code is predicts nothing.** Comment density is inside noise everywhere: no
  sign that commented files cost agents more or go wrong more.
- **Doc comments, if anything, help review.** Wicket's changes to files with more doc comments
  were sent back less (−0.14). One cell, one dataset.
- **Restating comments go with cost on wicket only.** Files with comments that repeat the code
  cost wicket's agents more tokens and calls (+0.30, +0.23), and nothing in the token study.
  The closest thing here to "slop comments are bad", but 80 changes and no replication.
- **Changes that add comments are mixed.** On wicket, agent changes adding more comment lines
  failed CI less (−0.17) and were fixed later more (+0.14). In the token study, tasks whose
  human fix adds comments cost agents more: a fix that needs explaining is a harder task,
  which says the comment marks difficulty, not that it causes it.
- **Stale comments** go with fewer failed tasks in the token study (−0.15): likely chance or
  a marker of older, larger repositories.

## What it changes

Nothing in fp's advice. None of the comment metrics holds across both datasets, so none
becomes a finding; all stay measured for the next datasets (the eleven `*-text` packages'
repositories, note 13's method). Two to retest: restating comments against cost, and comments
added against CI failures and later fixes, split by agent and human authors once those
repositories' changes are measured.

Reproduce (fp at or after fp-8sv.18):

```sh
fp mine waste --json --costs --bugs BUGS.json ~/src/wicket   # file_metric_correlations, change_correlations, cost_correlations
fp mine tokens --json --runs runs.jsonl --tasks tasks.jsonl --repos CLONES
```
