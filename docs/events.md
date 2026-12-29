# Agent activity records

footprint turns what a coding agent did into one record format, whatever the agent: Claude
Code and pi transcripts, live hooks and published trajectories all write it. The records are
JSON lines; [tests/fixtures/events/sample.jsonl](../tests/fixtures/events/sample.jsonl) is an
example session.

Each record has a `kind` and a `session`. Records about one prompt also carry `task`, the
prompt's number in the session from 0.

| kind | what it records |
|---|---|
| `session` | The session began: harness, repository root, commit and dirty state if known, model, time. Carries `version` (currently 3). |
| `task` | The user gave a prompt; optionally the commit at that moment (a hook's checkout, a benchmark's base commit), which `fp mine reads` measures the repository at. |
| `tokens` | One model call: uncached input, cache reads, cache writes, output; the `model` that served it (it can differ from the session's: a subagent on another model, a switch mid-session; pi qualifies it with the provider, `opencode-go/deepseek-v4.1-flash`), and the `agent` that made it. `cost` is what the call cost in USD when the harness reports a positive amount (pi's `usage.cost.total`), and `cost_from_provider` says whether the provider reported that amount itself rather than the harness estimating it (pi's `cost.totalFromProvider`); both are absent otherwise. Messages the harness made up (`<synthetic>`) aren't calls and aren't recorded. A message whose usage is missing, null or lacks any of its four counts gives no `tokens` record, never zeros. `purpose` is absent on the agent's replies; pi sets it to `compaction` for its summary of its conversation, `branch_summary` for its summary of a branch it left, and `cache_warm` for a cache-warming usage entry. Token and cost sums include all of them, and so do counts of model calls (`fp db branches`, `fp db models`, `fp mine outcomes`' spend, `fp mine waste --costs`); counts of the agent's steps exclude every record with a purpose (`fp mine loops`' turns, the `turns` of a task in `fp mine reads`, `fp db models`' attribution of reads and edits to the model of the agent's latest call, and the fallback model it takes for an agent's reads and edits before its first call). |
| `read` | A file or part of one was read: path, line range, bytes returned, and how (`Read`, `cat`, `sed`). |
| `search` | A search: tool or program, pattern, where, bytes returned. |
| `edit` | A file was changed, or an edit attempt failed: path, and how (`Edit`, `sed -i`, `cat >`). A failed attempt has `failed: true` and `error`, the kind of error (`not unique`, `old_string not found`, `overlapping edits`, `file not read`, `empty old_string`, `no change`, or `other`), never its text; it changed nothing and isn't counted as an edit in changed-file and edited-file counts, branch and model activity, or mining analyses (`fp db stats` counts records by kind, so it lists failed edit records under `edit`; the `edits` view has `failed` and `error`). Claude Code transcripts record it from an `Edit`/`MultiEdit`/`Write`/`NotebookEdit` result with `is_error`, pi sessions from an `edit` tool result with `isError`, and the hook from `PostToolUseFailure`. |
| `run` | Any other command: the program name only (the basename of the command's first word, after environment assignments and the wrappers `sudo`, `env`, `timeout`, `nice`, `nohup`, `time`, `command`, `exec` and `xargs` with their options and those options' values; never arguments, paths or assignments), and bytes returned. When which word is the program can't be told (a wrapper option fp doesn't know, `env -S`, `sudo -e`, a quoted or `$(…)` value whose end can't be found), it is `unknown`. What stands in `${…}`, or in a pattern `@(…)`, `?(…)`, `*(…)`, `+(…)` or `!(…)`, is read as text: what a `|`, `&` or `;` there seems to start is `unknown`, not a program, while a `$(…)` or backticks in `${…}` are read for commands as elsewhere. Patterns are read as after `shopt -s extglob`, so without it the commands of `!(a && b)` are `unknown` too. |
| `check` | A check the agent ran: `check` is `test`, `build` or `lint`, `program` the bare program name (cargo, pytest, npm…), never its arguments, `passed` whether it passed: it failed when the tool reported an error (a non-zero exit) or its output shows a failure (a failed test summary, a compiler error), since agents often pipe a check and hide its exit status. Only the label is kept, never the output. The hook needs `PostToolUseFailure` as well as `PostToolUse` to see failures that exit non-zero. A tool error (`is_error`/`isError`) isn't recorded as a read, search, edit or run; a failed edit stays as a failed edit record and a failed check as a check with `passed: false`, matching the hook's `PostToolUseFailure`. |
| `task_end` | The agent finished answering a prompt: the commit then, and the files changed since the task began, if known (hooks record it): those that differ from the checkout as the task found it, so files already uncommitted then and left as they were aren't the task's (the hook keeps each such file's blob hash between calls, never its content). Sessions of version 1 named the whole uncommitted diff; fp counts a file they name for a task only when the task edited it, or the session's previous task end didn't name it and it isn't named by most of the task ends from the first that did. A task end names every changed file that has changed lines, and at most 100 of the others (untracked, deleted, binary: the first in path order); `omitted` counts the rest, so a build's thousands of output files don't fill the database. One per checkout the task touched, each with `repo` when it isn't the session's. `lines` gives each changed tracked file's changed blocks (not for a file that was already uncommitted when the task began, whose diff would hold earlier changes too) as `git diff -U0` numbers them, `{path, old: [[start, count]…], new: […]}`: line numbers only, never text. |
| `checkout` | A task's edits moved to a checkout: its root, `repo` when it isn't the session's, and the branch (from the `git worktree add -b` or `git switch -c` that made it, else its `HEAD`) and commit if known. One each time a task's edits move to another checkout, so the records between belong to that branch (no branch when it isn't known: a repository's own checkout read back from a transcript, where its branch then is lost; the hook reads every checkout's branch as it goes). The hook also writes one per checkout at each task's end, with its commit. `fp db branches` and `fp mine waste --costs` charge model calls and edits by them. |
| `end` | The session ended: final commit, and the files changed since it began, if known. |

`tokens`, `read`, `search` and `edit` records name the subagent that made them in `agent` (its id: the hook's `agent_id`, a subagent transcript's `agentId`), absent for the session's main agent. `fp db models` says what each model did as main agent and as subagents: calls and tokens it served, and its agents' reads and edits (a hook's records take the agent's model from the session's transcript).

`tokens`, `read`, `search`, `edit`, `run`, `check` and `checkout` records carry `at`, when they happened (RFC 3339, compared as text, so one precision and offset, as Claude Code writes them; a transcript line without a time takes the one before it), and `checkout` records name the `agent` too. A subagent's transcript is read after its session's, so analyses order a task's records by `at`, then by id; records without an `at` (an older fp's, or a source that has none) come after those with one, in the order written. A subagent's calls and edits are charged to its own latest checkout (the main agent's, until it has one).

A Claude Code transcript's compaction entry (`compact_boundary`) carries the session's token count
before it and may carry the one after, but no `usage`, so its cost isn't in the sums.

A shell command that runs an inline Python script (`python3 - <<'EOF'`, `python3 -c '…'`) is
a `run`, and also a `read` or `edit` with via `python` for each file the script plainly opens
(a literal path, or a name bound once to one): a read there has no line range and no bytes,
since the script's output, which stays the run's, isn't the file.

A text search in a shell command (grep, rg, git grep) is a `search`, and also a `read` with
via the search's program for each file its output shows: `path:N:` match lines and `path-N-`
context lines give the read's `start_line` and `end_line` (the first and last line shown, not
every line between), `-l` lists give a read with no range. Such a read's `bytes` are that
file's output lines, and the search keeps the rest of the call's bytes, so a call's bytes are
still counted once. Only the first 2,000 output lines are looked at, only when the command
line holds one search, and only when it numbered lines (`-n`) or listed files (`-l`).

## pi sessions

`fp mine sessions --harness pi` reads pi's version 3 session files
(`~/.pi/agent/sessions/<cwd>/<session>.jsonl`), recursively when given a directory. A `user`
message is a prompt, so it starts a task; pi writes a tool's result as a `toolResult` message, not
a user one. Each assistant message is one model call: its `usage.input`, `usage.cacheRead`,
`usage.cacheWrite` and `usage.output` are counted once, and its model (else the latest
`model_change`) is the call's model, qualified by its provider (`opencode-go/deepseek-v4.1-flash`
from `model_change.provider` and `modelId`, or the message's `provider` and `model`). Its
`usage.cost.total`, when above zero, is recorded as `cost` with `usage.cost.totalFromProvider` as
`cost_from_provider` (whether the provider reported it rather than pi estimating it). A message
whose usage is missing, null or lacks any of the four counts gives no `tokens` record, never
zeros; a failed or aborted answer with all four counts is still a call.

A `compaction` or `branch_summary` entry, or a `usage` entry of kind `cache_warm`, with all
four usage counts (`input`, `cacheRead`, `cacheWrite`, `output`, whole numbers) is a `tokens`
record of its own with `purpose` `compaction`, `branch_summary` or `cache_warm`, under the task
it happened in and counted once per entry id; an entry whose usage is missing, null or partial
gives no record. A compaction's or branch summary's model is recorded only when it is
confirmed: the entry wasn't provided by an extension (`fromHook: true`), and the latest
`model_change` and the latest successful assistant message (one whose `stopReason` isn't
`error` or `aborted`) name the same provider and model (the message's own, not
`responseModel`). Otherwise no model is recorded: a selection can be a virtual model that pi
routes to another one, and a summary before the first answer or right after a model switch has
no answer to confirm it. A `cache_warm` usage entry names its own `provider` and `model`, so
those are its model. Other `usage` kinds (such as `subagent`) and a tool result's `usage` are
left out: a subagent's usage entry and a tool result's usage can include calls fp already reads
(the subagent's own session, or nested calls in the same session), so counting them could
count tokens twice. A session mined before fp read these entries keeps its sums without them
until it is mined again (with `--source NAME`, `--remine` mines a session again whatever was
mined before).

`read`, `write`, `edit` and `bash` map as Claude Code's tools do;
`grep`, `find` and `ls` are searches; `bash` goes through the same shell reading, checks included.
Paths and checkouts are read as for Claude Code, and a directory given to `--harness pi` is searched
recursively because pi keeps each working directory's sessions under its own directory.

## Published trajectories

`fp mine trajectories --format openhands` reads OpenHands runs as SWE-Gym and SWE-rebench
publish them (one JSON object per line: `instance_id`, `messages` or `trajectory`, and
optionally `run_id`, `resolved`, `repo`, `base_commit`, `git_patch`). Each run is a session
with harness `openhands` and one task, whose `repo` is a local clone `<--repos>/<owner>__<repo>`
and whose `commit` is the instance's base commit (from the row, or `--instances`, the
benchmark's instance table). Paths are made relative to the checkout the prompt names
(`/workspace/<name>`), else the first `--checkout-alias` a call names a path under, and
paths under any alias are placed in the checkout too: pass SWE-bench's
`--checkout-alias /testbed --checkout-alias /repo` for its runs. Anything outside is dropped.
`str_replace_editor view` is a `read` (with `view_range`) or, on a directory, a `search`;
`create`, `str_replace`, `insert` and `undo_edit` are edits; an editor call whose result is an
error is a `run`. `execute_bash` goes through the same shell reading as a Claude Code `Bash`
call, with `cd` carried from one call to the next. The run's patch gives the `task_end`'s
changed files. Trajectories have no token counts or times. By default one run per instance is
kept (a resolved one when there is one); `--all-runs` keeps them all.

## What is never stored

No source text, no command output, no full command lines (they can carry secrets). The one
free-text field is a search's `pattern`, which is the agent's query. Paths are relative to the
git checkout they are in. When that isn't the session's repository, a `read`, `search` or
`edit` carries `repo`, the other repository's root (a worktree counts as the repository it
belongs to), so a session started in one repository and working in another loses nothing.
A worktree the transcript added (`git worktree add`) and that has since been deleted still
counts as the repository the command ran in. Paths outside every git checkout are dropped.

## Where records are kept

`fp hook` writes to a SQLite database, `~/.local/share/footprint/footprint.db`
(`$XDG_DATA_HOME/footprint/footprint.db` when that is set). It has one table, `events`, a
column per field and a row per record in arrival order, with views per kind: `reads`,
`searches`, `edits`, `runs`, `tokens`, `tasks`. Each row's `source` says where it came from:
`hook`, `transcript` (from `fp mine sessions --into-db`, which replaces a session's earlier
mining), or an import's name. If the database is busy for more than 200 ms, or can't be
written, a hook appends to `spill.jsonl` beside it instead, and the next hook that reaches the
database moves those records in. The `tokens` table rows and `tokens` view keep `cost` and
`cost_from_provider` (NULL when the source reports neither), and `fp db export` writes them
back out.

```sh
fp db stats                                   # what is stored
fp db export --session ID > session.jsonl     # back out as JSON lines
fp db import trajectories.jsonl --source swe-bench
fp db import --replace --source transcript again.jsonl   # records of the same sessions, in place of the old
sqlite3 ~/.local/share/footprint/footprint.db \
  "SELECT path, SUM(bytes) FROM reads GROUP BY path ORDER BY 2 DESC LIMIT 10"
```

`fp db import` adds the file's records under `--source` (default `import`). With `--replace`, what that
source already has for each session in the file is deleted first and the file's records go in, in
one transaction: for mining the same transcripts again. With `--source transcript` it also
deletes the records the hook wrote of what transcripts hold (reads, searches, edits, checks and
runs) for those sessions; its other records (sessions, task ends, checkouts, tokens) stay. `fp hook --dir DIR` writes the database
and the spill file in `DIR` instead of the default data directory (`$XDG_DATA_HOME/footprint`,
else `~/.local/share/footprint`).

## Transcripts from boxes and cloud sessions

An agent in a box or a cloud session works in a path that doesn't exist here
(`/workspace/app`). `fp mine sessions --map-path /workspace/app=/home/me/src/app`
(repeatable) reads the transcripts' paths under the first as under the second. When
a session's working directory is in no checkout (a box's `/workspace`, above its
checkout), its repository is the mapped one its records name most. A harness's
stream (`claude -p --output-format stream-json`) has no prompt record: such a session
is one task, from its first record.

### For agents

Before changing files, `fp plan FILE...` says whether to consider refactoring them first,
what else the change will likely need and where to test it, in a few lines; `--where` and
`--why` drill down. Then `fp show <files>` says what to read first. The list is
the files the changed ones depend on and the files that depend on them,
ordered by what agents actually read when making changes (measured with `fp
mine reads` on agent sessions): files linked to several of the changed files,
files that both use and are used by one, files in the same package or
directory, and large files come first; files only two edges away are left
out, since agents seldom read them. In those sessions the order put about 40%
of the files agents went on to read in the top five, against 12% for plain
dependency order: top-5 precision on wicket's sessions, as `fp mine reads` prints
it in its comparison of orderings; the same comparison on footprint's and
microforge's sessions gave a larger gain, whose numbers were not recorded. For each file,
"depends on" is what its code calls into, "used by" is what a change can break,
and the reach is the upper bound. Its functions table points
at the ones most entangled with other files (high imported/local) or hardest
to follow (cognitive). `fp check` with the project's limits is a cheap gate
before pushing.


### Recording agent sessions as they happen

`fp hook` turns Claude Code hook calls into the same records, adding what
transcripts lack: the commit and dirty state when each task began, and the
files each task changed. It prints nothing, always exits 0, and takes about
20 ms. Records go to a SQLite database, `~/.local/share/footprint/footprint.db`
(the records are described above; `fp db stats`, `fp db export`, or plain SQL). `fp db branches
[--by-issue]` says what agents spent on each branch, or each issue (`[beads] branch` in [configuration.md](configuration.md)):
model calls, tokens and edits, each charged to the branch its task was editing then. `fp db
models` says the same per model, as main agent and as subagents. To turn it on
for every session, add to `~/.claude/settings.json`:

```json
{
  "hooks": {
    "SessionStart":     [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "PostToolUse":      [{ "matcher": "*", "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "Stop":             [{ "hooks": [{ "type": "command", "command": "fp hook" }] }],
    "SessionEnd":       [{ "hooks": [{ "type": "command", "command": "fp hook" }] }]
  }
}
```
