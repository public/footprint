# 24: Comments

*Research note, 2026-12-17 (fp-8sv.18). Two sources: wicket's history (282 changes measured,
nearly all by agents, 80 tied to the agent tasks' token costs; `fp mine waste --json --costs`)
and the token study (243 tasks with published agent runs; `fp mine tokens --json`, inputs as in
note 08). Correlations beyond size (wicket) and beyond repository and size (token study).
Noise lines: ±0.12 for wicket's outcomes, ±0.22 for its costs, ±0.13 for the token study.
Exploratory: about 110 cells, so five or six cross the noise line by chance. Added 2026-12-19:
the eleven GitHub projects of the `*-text` packages (14,775 changes on main, 12,141 joined to
their pull requests; `fp calibrate --dump` and `scripts/github-prs/join`), agent and human
changes apart.*

*These figures predate fp-2ffl: its CI-failed figures were made before box-ended runs were
counted apart, so the CI-failed column here is not comparable and is not rewritten.*

**Correction (fp-erh).** "Eleven projects" holds for the review outcomes, not for later fixes.
A later fix is judged only for a change older than the project's fix window (`fp calibrate`
leaves the younger ones unjudged), so a dump of a busy project's newest changes can have none
old enough. As reported by the 2026-12-22 code review from the `github-outcomes` 2026-12-19 row
files (not rechecked here: the package could not be unpacked in this box), **later fixes are
judged for six projects only: Beads, Filmcraft, Lightcraft, PhotoCraft, VectorCraft and Prefect
(6,421 of the 14,775 changes; Prefect 556)**. MLflow, VS Code, Bun, orca and SolidCraft have
no judged later-fix outcome: each dump ended with "only 0 changes with code to calibrate from",
because its newest 300 to 2,000 changes were all younger than the fix window. Note 23 found the
same for Bun, VS Code, MLflow (windows of months: VS Code 191 days, Prefect 217, Bun 177 against
1,000 changes spanning weeks); this note's longer dumps did judge Prefect and VectorCraft. Of the
six, five also supplied priors (notes 19 and 20), so the later-fix cells are in sample for them:
Prefect is the only one the priors never used. There the reviewed numbers show no effect beyond
size for swallowed errors, config gates, branches, database calls or restating comments (all
within about 0.08 of zero), so the pooled restating-comments row below is not out-of-sample
support. Read the later-fix cells as six projects (Prefect alone independent), not eleven. The
per-project counts judged come with the rerun, fp-7ow.14. Wicket's later-fix cells are one
project (282 changes).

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

## The eleven GitHub projects

(Later fixes: six projects only; see the correction above.)

Each project's recent changes on main (2,000; Bun and VS Code 1,000, orca 300), measured by
`fp calibrate --dump` (changes still inside the fix window kept, with their later fixes unjudged)
and joined to their pull requests, reviews and review comments (`scripts/github-prs/join`).
Agent changes: a co-author trailer or author naming an agent, an agent's branch name or PR body
(8,961 changes); human: none of those (5,814). VS Code's agent changes are almost all
`Co-authored-by: Copilot` (a suggestion accepted), so agent-assisted; leaving VS Code out changes
no row below. Partial rank correlations beyond patch lines and code files, within each project
and pooled with the project held:

| Metric | Later fixes: agent / human | Change requests | Reviewers' comments | Bot findings | The author's own replies |
|---|---|---|---|---|---|
| Comment density | −0.03 / +0.01 | 0.00 / +0.03 | +0.01 / +0.04* | +0.04* / +0.03 | +0.04* / +0.05* |
| Doc comment density | −0.02 / −0.04 | −0.01 / +0.02 | +0.01 / +0.06* | +0.07* / +0.04* | +0.05* / +0.06* |
| Restating comments | **+0.07* / +0.08*** | −0.01 / +0.01 | 0.00 / +0.01 | +0.02 / +0.01 | 0.00 / +0.03 |
| Stale comments | −0.02 / +0.05* | −0.01 / +0.03 | −0.01 / −0.01 | +0.04* / +0.07* | +0.02 / +0.07* |
| Comments added | +0.01 / +0.04 | 0.00 / +0.02 | −0.01 / +0.01 | **+0.11* / +0.14*** | **+0.11* / +0.16*** |
| Comment share of added lines | **−0.07*** / −0.02 | 0.00 / +0.02 | +0.02 / +0.01 | +0.07* / +0.06* | +0.10* / +0.09* |

\* past noise: ±0.03 (agent) and ±0.04 (human) for later fixes, ±0.02 and ±0.03 for the review
outcomes.

- **Human reviewers barely react to comments.** Changes that add comments draw no more change
  requests or reviewers' comments, agent or human; commented code draws slightly more reviewers'
  comments on human changes only (+0.04, doc comments +0.06), and no change requests. Of the
  reviewers' inline comments, 6.8% land on a comment line (80,209 over the eleven projects), and
  their count on comment lines, on code lines, worded as prose nits (typo, wording, `nit`) or as
  replies doesn't follow comments added (all within ±0.03; `scripts/github-prs/comments/comment-lines`).
- **Review bots do.** 16.6% of bots' inline comments land on a comment line (327,058; mostly
  `github-actions[bot]`, then `claude[bot]`, CodeRabbit and Copilot), and changes adding comments
  draw more bot findings (+0.11 agent, +0.14 human), which their authors then answer (+0.11,
  +0.16). The join first counted those replies as reviewers' comments (15,787 of them against
  about 3,900 by reviewers) and GitHub stores each as a COMMENTED review; reviewer outcomes now
  leave the PR's author out, and `author_replies` is its own outcome.
- **Restating comments go with later fixes, for humans as much as agents** (on the projects judged) (+0.07, +0.08): the one
  comment measure with a cost, and not an AI one. On wicket they went with agents' cost instead.
- **Comment-heavy agent changes were fixed later less** (−0.07), the opposite of the claim.
- **Uncommented code shows no cost** (`scripts/github-prs/comments/uncommented`; Mantel-Haenszel
  risk ratios against commented code of the same size quartile in the same project). Only 2% of
  changes touch code files with no comments: later fixes 0.69 (0.44–1.09), change requests 1.09
  (0.79–1.50). Without doc comments (16%): later fixes 1.13 (0.85–1.50); change requests 1.43
  (1.10–1.85) for agent changes and 1.00 (0.46–2.16) for human ones, the one clear cell of 18,
  and files without doc comments are often another kind of file (scripts, glue). A hint, not a
  finding. Files that never had comments aren't files whose comments were removed: a before and
  after on a project that stripped its comments would test that.

## What it changes

Nothing in fp's advice. Comments, their density and the comments a change adds cost nothing
measurable, agent-written or not; the claim that agents' comments make worse code finds no
support. The one cost is restating comments, which go with later fixes on the eleven projects
(agent and human alike) and with agents' cost on wicket, but not with cost in the token study:
a candidate finding (`restating_comments`, rework) to weigh with the next validation (note 23's
method), not yet one. Doc comments' absence and agents' change requests: retest on the next
datasets.

Reproduce (fp at or after fp-8sv.18; the GitHub projects need fp and `join` at or after
fp-2bz.13's fixes: the dump keeps changes inside the window, reviewer outcomes leave the PR's
author out):

```sh
fp calibrate --dry-run --max-changes 2000 --dump DUMP.jsonl          # in each clone
scripts/github-prs/join DUMP.jsonl TEXT_DIR CLONE --out ROWS/NAME.rows.jsonl
scripts/github-prs/join --pool ROWS/*.rows.jsonl --json > POOL.json
scripts/github-prs/comments/comment-lines ROWS PARQUET_DIR
scripts/github-prs/comments/uncommented ROWS
fp mine waste --json --costs --bugs BUGS.json ~/src/wicket   # file_metric_correlations, change_correlations, cost_correlations
fp mine tokens --json --runs runs.jsonl --tasks tasks.jsonl --repos CLONES
```
