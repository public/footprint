# scripts/github-prs

Fetch GitHub pull request text into research packages (`text.yaml`, `text/text.py`), and read
them: `join` tests fp's metrics against review outcomes on those packages; `sample`,
`later-fixed` and `analyse` are the older PR-sample pipeline (notes 19–21).

## All projects at once

`outcomes OUT_DIR` runs steps 1, 3 and 4 below over every project in its list, from the full
clones in `~/src/third-party` and the unpacked `*-text` packages: the files of the
`github-outcomes` package (docs/datasets.md). `text/run-all.sh` fetches the text packages
themselves, one wicket box per repository, and waits for room on a busy node.

## Testing metrics against review outcomes

`join` joins a `fp calibrate --dump` of a clone with the repository's unpacked `*-text` package
(the JSON lines version, not `-parquet`) and, with `git log` of the clone for commit messages and
authors, writes per-change rows and correlations.

```sh
# 1. A clone of the project, and its metrics per change on the default branch:
#    (--dry-run leaves the clone's footprint.calibration.json alone)
fp calibrate --dry-run --root CLONE --dump DUMP.jsonl

# 2. The repository's text package, unpacked (prs/reviews/review_comments .jsonl.gz):
scripts/datasets/get bun-text 2026-12-13.3 data/bun-text

# 3. Join and correlate. --out writes one JSON row per change; --json writes the full table
#    instead of the text summary; the text summary lists the comment metrics first, then any
#    metric past noise in both agent and human changes.
scripts/github-prs/join DUMP.jsonl data/bun-text CLONE --out ROWS.jsonl
scripts/github-prs/join DUMP.jsonl data/bun-text CLONE --json > correlations.json

# 4. Pool the --out rows of several runs (each row carries its repo), repository as a control:
#    prints one line per repository (changes, matched, agent share) and the same table.
scripts/github-prs/join --pool runs/bun/ROWS.jsonl runs/prefect/ROWS.jsonl --json > pooled.json

# Self-tests (Python 3 standard library only; no data needed):
python3 scripts/github-prs/join --self-test
```

`TEXT_DIR` may be the flat package directory (`prs.jsonl.gz` directly inside it) or a directory
of `OWNER__NAME/` package directories; skip-marker rows (`{"skipped": true, ...}`) are ignored.

**Join.** A change joins the PR whose `merge_commit` is its commit (squash and rebase merges),
or, when the change is a merge commit, the PR whose `head` is its second parent. Unmatched
changes are reported by repository, dropped from the review outcomes, and kept for
`fixed_later`.

**Agent or human.** `join` reads `AGENTS` and `TRAILER` from
`scripts/screen-repos/program/agent_rules.py` (shared with `screen.py`). An agent change is one
where a rule fires, and the row's `rule` names it: `co-author` (a Co-authored-by trailer naming
an agent), `commit-author` (a commit author name or email naming one), `pr-author-bot`,
`pr-author-agent`, `head-branch` (branch starting `claude/`, `codex/`, `copilot/`, `cursor/` or
`devin/`), or `pr-body` (body says "Generated with"). A merge commit's message and author are
checked with the commits of its second-parent branch.

**Rows (`--out`).** One JSON line per dump row: `repo`, `change`, `time`, `pr`, `join`
(`merge_commit`, `second_parent` or null), `author` (`agent` or `human`), `rule`, `fixed_later`,
`changes_requested`, `review_rounds`, `human_review_comments`, `hours_to_merge`, `bot_findings`,
`values` (the dump's metrics). Outcomes are null where they are not known (unmatched changes for
review outcomes; review-based outcomes when the package has no reviews or review_comments file).

- `changes_requested`: any non-bot review asked for changes.
- `review_rounds`: non-bot reviews submitted at or before merge.
- `human_review_comments` / `bot_findings`: inline review comments by non-bots / bots.
- `hours_to_merge`: PR created to merged, in hours (`null` if unmerged).

Bots are authors flagged `bot` or named `*[bot]`.

**Correlations (`--json`, and the text summary).** For every metric in the dump except the two
size controls (`patch_lines`, `code_files_changed`) against every outcome, for all changes,
agent changes only and human changes only:

- ranks are average-rank percentiles within each repository (as `analyse` does), so a
  repository's level doesn't count as a link; a single run and `--pool` share this code;
- `raw` is the correlation of the within-repository percentiles, pooled over repositories;
- `beyond_size` is the partial correlation holding the within-repository percentiles of
  `patch_lines` and `code_files_changed` and repository indicators (so repositories are pooled
  with repository as a control);
- each cell carries `n` and its noise line `1.96/sqrt(n)`; cells with fewer than 3 rows or no
  variance are null.

`--pool` reads the `--out` rows of one or more runs, pools them by the `repo` each row carries,
and prints one line per repository (changes, matched, agent share) before the table. The JSON
table adds `files` (the row files read) to the same fields a single run writes.

## Older pipeline

- `program/prs.py` and `manifest.yaml`: fetch pull requests, issues and comment counts through
  wicket's GitHub proxy.
- `sample`: turn fetched pull requests into `fp mine tokens` input with outcomes.
- `later-fixed`: mark sampled PRs whose lines a later fix changed (`fp mine szz`).
- `analyse`: files against crates against lines, and every metric beyond them, in
  within-repository percentiles.
- `text/text.py`, `text.yaml`, `text/run-all.sh`: fetch every PR, issue, comment and review with
  their text into `*-text` packages (see `docs/datasets.md`).
