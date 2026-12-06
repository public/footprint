# 06: How well fp reads agents' shell commands

**Question.** Agents read and edit much of their code through the shell (`cat`, `sed -n`,
`grep`, Python heredocs, `sed -i`). fp's shell classifier (`src/mine/shell.rs`) turns each
command line into reads, searches and edits, and every reading measurement (two-way
neighbours, unfocused reads, read-heavy files, hop cost) rests on it. How often is it right,
and what does it miss?

**Method.** `fp mine shell-eval` scores the classifier against ground truth that published
runs of bash-only agents keep:

- each command's **output** shows which file lines the agent saw: a classified read of a
  repository file is *confirmed* when the output holds that file's lines (lines that occur once
  in the file, at the task's base commit); the lines shown give the range actually read;
- a **missed read** is a command that names a repository file (by path, file name or dotted
  module) whose output holds a run of 5 or more of its lines, with no read recorded;
- the run's **final patch** names the files the agent changed: each should have an edit
  recorded somewhere in the run.

Source text is read only to compare, never kept. Data: mini-swe-agent's SWE-bench Verified
submissions (bash only), 40 runs each of Claude Opus 4.6, GPT-5.2, DeepSeek V3.2, Kimi K2.5,
Gemini 3.5 Flash and Qwen3-Coder 480B (36 instances shared by all six; 8 repositories, django
most); and SWE-Gym's OpenHands runs (GPT-4o, Claude 3.5 Sonnet; 2,251 trajectories, 11
repositories), whose agents read mostly through an editor tool, so only their shell commands
count here. Fetch with `scripts/shell-eval/fetch`.

**Gaps found and closed** (each from the commonest misses by command shape):

| Gap | Seen in | Now |
|---|---|---|
| A script written from a heredoc (`cat > fix.py <<'EOF' … open(p, 'w')`) and run by a later command | Claude, DeepSeek, Kimi: their main way to edit | the script's writes count where it is written (agents run what they write); its reads don't, since a script opening a file isn't the agent reading it |
| `cp backup file`, `mv` | DeepSeek (restoring backups) | an edit of the destination file |
| `perl -i`, `perl -0pi -e` | GPT-5.2 | edits of its files |
| `apply_patch <<'PATCH'`, `git apply`, `patch` with a heredoc | GPT-5.2 | edits of the files the patch names |
| `git diff -- f`, `git show`, `diff -u` | every model, checking its change | reads of each hunk's new-side lines |
| `cat f \| grep -n x` | Qwen, DeepSeek | a search of `f` whose hits are reads of their lines, not a whole-file read |
| `grep -n x f`, `grep -n -A 5 x f` on one file (no path in the output) | every model, the commonest miss | reads of the lines shown |

**Results** (before → after, all six mini-swe-agent models):

| Model | Confirmed reads | Missed reads | Patched files with an edit |
|---|---|---|---|
| Claude Opus 4.6 | 240 → 334 | 4% → 1% | 45% → 100% |
| GPT-5.2 | 746 → 880 | 2% → 0% | 63% → 84% |
| DeepSeek V3.2 | 773 → 1,275 | 16% → 2% | 56% → 98% |
| Kimi K2.5 | 484 → 723 | 7% → 2% | 54% → 100% |
| Gemini 3.5 Flash | 1,134 → 1,334 | 5% → 1% | 100% → 100% |
| Qwen3-Coder 480B | 620 → 802 | 8% → 5% | 78% → 78% |
| **All** | **3,997 → 5,348** | **7% → 2%** | **66% → 92%** |

Of confirmed ranged reads, 84–98% showed lines within the classified range (by model). On
SWE-Gym's shell commands, missed reads fell from 5% to 2%; edits there are mostly editor-tool
calls (93% detected, unchanged).

**What remains.**

- *Not shown* reads (13% overall): mostly searches run after the agent had edited the file
  (the base-commit text no longer matches, a limit of this ground truth, not necessarily a
  classifier error), and Python scripts that open a file without printing it.
- GPT-5.2's missed edits: one was a Python heredoc looping over a list of paths (`for f in
  ['a.py', 'b.py']: Path(f).write_text(…)`), which the script reader now follows (fp-w0v; 59 →
  60 of 70). The other ten are all one run's, which edited them with
  `perl -i -pe … $(grep -R -l …)`: only the command substitution's output names the files.
- Qwen's missed edits are files its environment changed (`setup.py`, `tox.ini` in its
  patches), not the agent.
- `grep -A 10 x f` without `-n` shows file text with no line numbers: still unplaced.

**What it changes.** Before this, reading measurements undercounted DeepSeek-, Kimi- and
Claude-style agents' edits by about half (scripts written then run), and missed most
single-file greps, the agents' commonest partial read. Findings built on reads and edits
(`unfocused_reads`, `two_way`, fix loops) now rest on records that agree with what the agents
saw, across six model families rather than one.

Reproduce:

```sh
scripts/shell-eval/fetch --entries <six entries> --per-entry 40 --out DIR
fp mine shell-eval --tasks DIR/tasks.jsonl --repos DIR/repos --checkout-alias /testbed DIR/trajs/*
fp mine shell-eval --format openhands --tasks instances.jsonl --repos REPOS \
    --checkout-alias /testbed --checkout-alias /repo trajectories.jsonl
```
