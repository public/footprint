# Covariates of each change, before outcomes

What [note 51](../../docs/research/51-copies-study-plan.md)'s tests H1–H4 hold about a change
apart from its exposure: its size, who seems to have made it and whether it is itself a fix. It
reads no commit after a change, so it can be run before outcomes are opened. It computes no
exposure or outcome, matches nothing and fetches nothing.

```sh
python3 -I -B scripts/copy-covariates/covariates.py DUMP PRS CLONE HEAD OUT --project NAME [--fp FP]
```

- `DUMP`: the blinded copy of `fp calibrate --dump` (step 2 of the plan): each line has `change`
  and may have `time`, `values` and `change_measures`. A line with any other key is refused, so
  the dump itself can't be given. This script does not make the copy.
- `PRS`: the project's `prs.jsonl.gz` from its text package. Reviews and review comments are not
  read, though they sit beside it.
- `CLONE`: a full (not shallow) clone; `HEAD` the full id of the pinned head. Every change must be
  on its first-parent history.
- `FP`: the pinned fp build (default: `fp` on `PATH`).

`OUT` must not exist yet, and is written only if every input is accepted: give each run a new
path (or a new directory), and take `OUT` as this run's only if the command exited 0. A size that
is neither a number nor null, `values` that is not an object and a malformed pull request author
are refused. `OUT` has one JSON line per line of `DUMP`, in
order, with exactly these keys:

| key | value |
|---|---|
| `project` | `NAME` |
| `change` | full commit id |
| `patch_lines`, `code_files_changed`, `modules_spanned` | from the dump's `values`; `null` if it lacks one |
| `pr_join` | `merge_commit`, `second_parent` or `unjoined` |
| `agent_rule` | the first agent marker found (`co-author`, `commit-author`, `pr-author-bot`, `pr-author-agent`, `head-branch`, `pr-body`), or `null` |
| `commit_bot` | whether fp calls the commit's author address a bot's |
| `pr_bot` | whether the pull request's author is a bot; `null` when `unjoined`, or when the joined pull request's author is unknown (no login and not marked a bot, as for a deleted account) |
| `fix` | what fp makes of the commit's own message: `type`, `keyword` or `none` |

A `null` `agent_rule` means no marker was found, not that a person wrote the change. With
`unjoined`, the pull request's markers could not be looked for at all.

The join and the agent rules are those of [`scripts/github-prs/join`](../github-prs/README.md);
`fix` and `commit_bot` come from `fp mine git`. Nothing is classified here.

**Bots are not yet a group of their own.** The plan counts dependency and release bots apart, but
`join`'s rules also call any account with `[bot]` or `agent` in its name an agent, and coding
agents have bot accounts too. So `agent_rule`, `commit_bot` and `pr_bot` are all given, and the
analysis must say which changes are the third group before outcomes are opened.

The check builds a synthetic repository and pull requests; it needs `git` and `fp`.
`cargo test --test g2 copy_covariates` runs it with the `fp` it builds:

```sh
FP=/path/to/fp python3 -I -B scripts/copy-covariates/test_covariates.py
```
