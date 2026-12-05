# Attributing Bash-based reads and edits in footprint: heuristics research

Date: 2026-12-05. Scope: ideas for attributing reads and edits that agents make through Bash
(paths, line ranges, bytes, read vs edit), measured on local Claude Code transcripts. The measuring scripts
printed counts only and are not kept here: they read local transcripts.

## Corpus and its limits

- 179 transcript files: 27 sessions and 152 subagent transcripts. Only 14 of 22,701
  `tool_use` ids repeat, so resumed or forked history does not inflate the counts.
- **One project (wicket), one harness version (2.1.332), auto mode, which steers agents
  towards Bash.** There were 20,241 Bash calls against 246 Read, 234 Write and 78 Edit calls,
  and no Grep or Glob calls at all. The prevalences below are therefore an upper bound for
  "Bash as the main file tool". Other repositories and modes will show fewer Bash reads, but
  the same patterns.
- Agents here work in git worktrees under `~/work/…`, which are deleted after merge. This
  matters a lot for the miner (see H0).
- **Subagent transcripts carry no structured `toolUseResult`.** All 10,247 Bash results in
  subagent files are plain tool-result content, against 9,846 of 10,097 in main sessions that
  are structured. Fields such as `bashEditDiff` can only appear in main-session results.
  Output statistics below fall back to the tool-result content where there is no `stdout`.
- The Bash total is 20,241 tool calls. The scripts pair 20,250 to 20,290 results; the small
  differences come from regex segmenting and resumed results.
- Byte figures are output bytes (stdout, or stdout plus stderr where noted). They are not
  tokens. A rough rule is about 4 bytes per token for code.

### What `fp mine sessions` attributes today (same corpus)

| kind | events | bytes |
|---|---|---|
| read | 3,519 (sed 2,662, cat 547, head 121, tail 94, awk 58, Read 37) | 9.0 MB |
| search | 5,245 (grep 4,280, ls 776, git grep 91, find 69) | 4.7 MB |
| edit | 844 (sed -i 305, `cat >` 254, `printf >` 52, Write 53, Edit 30, other redirects) | n/a |
| run | 71,936 | 13.4 MB (git 3.3 MB, bd 1.3 MB, python3 0.84 MB, WebFetch 3.6 MB) |

- **Unresolved shell variables.** Paths still holding `$`, a glob or backticks account for 292
  reads (8%, 0.22 MB), 885 searches (17%) and **332 edits (39%)**.
- **Grep searches carry no per-file detail.** 4,209 of the 4,280 grep searches record only a
  directory, so the files they hit are never attributed.

## Ranked heuristics

The ranking weighs blind-spot size, then precision, then cost. "Miner" means the transcript
miner (`src/mine/claude.rs`, `src/mine/shell.rs`). "Hook" means `fp hook` (`src/mine/hook.rs`).

### H0 (precondition). Keep paths whose checkout has since been deleted (miner)

- **What it captures:** reads and edits in worktrees removed after merge. `locate()` needs a
  `.git` on disk at mining time, so these events are dropped today.
- **Prevalence:**
  - Of the absolute, literal `cd` targets, 8,820 no longer exist and 8,106 do (52% gone).
    Only 94 `cd` targets are variables.
  - **Confirmed drop:** 6,460 literal `sed -n` file operands appear in commands, but fp
    emits 2,662 `sed` reads, so 59% are lost. Some of these are scratch files outside git,
    which fp drops by design; most are in deleted worktrees.
  - Of 5,398 calls containing `sed -n`, counted by the call's leading `cd` (approximate):
  - base directory gone: 2,699
  - resolvable in git now: 1,715
  - pipe filter: 793
  - variable path: 53
  - not git or gone: 267

  Python write targets resolved to 3,107 paths. Only 997 of them are inside a git checkout
  today, and 2,053 no longer exist.
- **Heuristic:** when no ancestor exists, look up a cache of worktree roots learned from
  earlier in the same transcript. Sources for the cache:
  - commands of the form `git worktree add <dir>`
  - `cwd` and `gitBranch` record fields
  - any earlier path that did resolve under the same prefix

  Map the deleted worktree to its repository, and keep the relative path.
- **Precision risk:** low if the mapping only comes from evidence in the same transcript.
  A wrong guess files a path under the wrong repo.
- **Cost:** small (miner only).
- **Fit:** miner. The hook already sees live checkouts.
- **Why first:** every other heuristic below loses about half of its yield on this corpus
  without it.

### H1. File reads and writes inside embedded scripts (Python heredoc, `python -c`)

- **What it captures:** the dominant edit channel here, read-modify-write scripts (open or
  `Path.read_text`, then `str.replace` or `re.sub`, then `write_text` or `open(…,'w')`).
- **Prevalence:**
  - 3,506 Bash calls (17%) run Python: 2,772 heredocs, 456 `-c`, 266 `.py` files.
  - 2,582 calls write a file from the script body, and 2,580 match a replace-and-write pattern.
  - Today these are a `run python3` event with no edit, which is **about 3 times all edit
    events fp records now**.
  - Write targets: 3,107 resolved (88%), 404 unresolved, 5 f-strings.
  - Extensions of resolved targets: `.rs` 1,982, `.md` 521, `.js` 122, `.sh` 112,
    `.toml` 79, others small.
- **How the paths resolve:**
  - All `open()` arguments: 283 string literals, 5,728 names bound by a simple
    `name = '…'` or `name = Path('…')` in the same body, 782 unbound names (728 look like
    loop variables), 335 expressions.
  - Tree walks (`os.walk`, `glob`, `rglob`) appear in only 20 bodies, so a flow-insensitive
    "literal or single-assignment" resolver covers most cases.
- **Heuristic:** extract heredoc and `-c` bodies, which the shell lexer already skips.
  1. Collect `open(X, mode)`, `Path(X).read_*/write_*` and `X.read_*/write_*`.
  2. Resolve X against literals and same-body assignments, including `Path(a) / 'b'`
     joins and lists of literals iterated by `for`.
  3. Record a write mode, `write_*`, `unlink` or `touch` as an edit with via `python`, and
     anything else as a read with no range and the call's bytes unassigned.
  4. Apply the same treatment, with small per-language tables, to `perl -e`/`-pi`, `node -e`,
     `ruby -e` and `awk -i inplace`. They are rare here (`perl -i` 5 calls), but the rule is
     language-agnostic in shape.
- **Precision risks:**
  - False positives: dry-run branches, writes to scratch or output files (71 resolved targets
    were in scratch or cache dirs, which the outside-git filter drops anyway), and a read that
    is really a `json.load` of a tool's output (319 bodies read stdin or JSON).
  - False negatives: computed paths, `subprocess` calls (24), and writes through libraries.
  - Edits are "intended". A later H4 snapshot can confirm them.
- **Cost:** moderate. It needs a regex-level scanner per language, not a parser.
- **Fit:** both, the same code in `shell::classify`.

### H2. `path:line:` hits in grep, rg and git-grep output as partial reads

- **What it captures:** which files and lines a search showed the model. Today a recursive
  grep is one `search` event charged to a directory.
- **Prevalence:**
  - 2,653 Bash calls (13%) produce output lines of the form `path:N:` or `path-N-`: 24,504
    hit lines naming 8,670 path occurrences. The hit lines themselves are 3.0 MB, out of
    6.0 MB of total output in those calls.
  - Single-file `grep -n` prints bare `N:` lines. 3,922 calls do this, and the path comes
    from the command.
  - `grep -l` or `files-with-matches` output (paths without line numbers) is rarer: about
    60 calls.
- **Precision:**
  - Where the base directory still exists, 998 of 1,092 hit paths (91%) exist on disk
    (stdout-only sample). Treat
    this as a lower bound, since files are renamed later.
  - False positives: binary-file notices, matched text that itself contains `x.rs:12:`, and
    output of non-search programs (filter only when the producing segment is a search).
  - False negatives: `--no-filename`, `-c` counts, `--heading` mode in rg (path on its own
    line, then `N:` lines; handle that layout explicitly), and output truncated by `| head`.
- **Heuristic:** for a search act, parse its output into per-path groups. Emit one partial
  read per path carrying:
  - the set of hit lines (min and max, or a compact list)
  - the bytes of that path's lines, including context lines `path-N-`
  - via `grep-hit`

  Keep the `search` event for the query. Use a distinct via so hits never count as a full
  read.
- **Cost:** small. Output is already in `toolUseResult.stdout` (miner) and in
  `tool_response.stdout` (hook). Paths and line numbers only, so the privacy rule holds.
- **Fit:** both.

### H3. Split one call's bytes per path (fix the single-carrier rule)

- **What it captures:** the true bytes per file when one call reads several files.
  `claude.rs` currently charges a call's whole output to its first read or search.
- **Prevalence:** 1,362 calls hold more than one `sed -n` file read or a loop over reads.
  Their 6.9 MB of output is all charged to the first path. In total, 1,245 commands loop over
  `sed`, `cat` or `head`.
- **Heuristic:** split the output by any of these markers, in order of reliability:
  1. `diff --git a/X b/Y` and `+++ b/X` headers
  2. head and tail `==> X <==` headers
  3. grep path prefixes (H2)
  4. an `echo`/`printf` header line that equals one of the command's path operands, or a
     common separator (`--- X`, `== X`)

  Otherwise, split by the requested line counts: for `sed -n a,bp`, bytes ≈ (b−a+1) ×
  the call's mean bytes per line. As a last resort, split evenly and flag the split as
  estimated.
- **Precision risk:** low with markers. The ratio fallback is an estimate and should be
  marked as such.
- **Cost:** small.
- **Fit:** both.

### H4. Before/after snapshot per Bash call in the hook (ground truth for edits)

- **What it captures:** every file changed by a command, whatever the language or tool
  (python, perl, formatters, code generators, `git checkout`).
- **Heuristic:**
  1. At `PreToolUse(Bash)`, record `git status --porcelain=v2 -z` plus mtime and size of
     dirty files.
  2. At `PostToolUse`, matched by `tool_use_id`, diff the two.
  3. Do this in every repository or worktree the session has touched so far, known from
     earlier events' `repo` and from `cd` targets, not only the session's root.
  4. Optionally `git diff --numstat` per changed file for line counts.
- **Measured cost:** `git status --porcelain` on wicket (2,128 tracked files) took 0.07 s.
  Two per Bash call is acceptable but not free. Limit it to repos touched in the last N
  calls.
- **Precision risks:**
  - It also sees changes by builds, formatters, `git merge` or `git pull`, and concurrent
    sessions in the same checkout. Label those as `via: observed`, and attribute them as
    edits only when H1 or the shell classifier predicted that path, or when the command is
    not a git or build command.
  - Ignored files are invisible.
- **Existing hook gap:** `task_end`'s `changed_since` only diffs the session's own
  repository.
  - In the hook DB, 35 `task_end` records over 4 sessions: 31 list only an untracked
    IDE workspace file at the repo root, and 3 are empty.
  - Meanwhile three of those sessions have 52 to 407 transcript edit events each, mostly
    with paths outside the session root (by path shape).
  - So hook `task_end` currently gives no usable ground truth. Fixing it to cover all
    touched checkouts looks small (`changed_since` called per checkout) and gives a per-task
    ground truth to score H1, H2 and H5 against.
- **Fit:** hook only.

### H5. git show, diff and log -p output as reads of ranges

- **What it captures:** files and hunks the model saw through git.
- **Prevalence:** 1,090 calls (`show`, `diff`, `log -p`, `blame`) with 2.7 MB output. The git
  `run` carrier holds 3.3 MB, the largest attributable `run` program. 178 outputs contain
  `diff --git` headers: 374 file sections and 945 hunks.
- **Heuristic:**
  - Parse `diff --git` and `@@ -a,b +c,d @@` into per-file reads covering the new-side
    ranges, with bytes per section (H3).
  - `git show REV:path` is a full read of `path` at REV. Take it from the command text, as
    shell.rs does for `cat`.
  - Use via `git diff` or `git show`. The commit is not the working tree; record the
    revision if useful.
- **Precision risk:** low for headers. Diffs of deleted files and renames need care.
- **Cost:** small.
- **Fit:** both.

### H6. Resolve simple shell variables and literal loops

- **What it captures:** the 39% of edits and 8% of reads with `$var` paths.
- **Prevalence:** 4,547 read-like commands contain variables, but only 564 of them also assign
  a variable in the same command line.
- **Heuristic:**
  - substitute `X=lit` and `export X=lit` within the command
  - expand `for f in a b c; do … "$f" …` into one act per item
  - expand `$HOME` and `~`, and `$TMPDIR` to a known value
  - drop the act if it stays unresolved
- **Precision risk:** low. Cross-call state (a variable set in an earlier Bash call) is lost
  on purpose.
- **Cost:** small (shell.rs).
- **Fit:** both.

### H7. Use `bashEditDiff` when present (validation signal, not coverage)

- **What it is:** best-effort, documented for hooks too (Claude Code v2.1.269+).
- **Shape:** `toolUseResult.bashEditDiff` holds:
  - `changedFiles[]`
  - `files[]`, each with `filePath`, optional `created` and `deleted`, and `hunks[]` with
    `oldStart`, `oldLines`, `newStart`, `newLines`, `lines`
  - `moreFiles` (overflow count)
  - `shared`, `unavailable`
- **Prevalence:**
  - 125 results, 72 with files: 0.7% of the 9,846 structured (main-session) Bash results.
    They hold 316 files, 554 hunks, 135 created, 28 deleted, and `moreFiles` totalling
    2,519.
  - Present in only 5 of 25 mined main sessions.
- **What gates it (consistent with cwd scoping, not proven):**
  - All 316 files lie under the session's `cwd`. Edit commands that `cd` elsewhere had it
    7 times out of 4,642, but edit commands with no `cd` also had it only 2 times out of 899.
    Many of those wrote absolute paths in other worktrees, so the gate is not fully
    explained.
  - 43 of 72 non-empty diffs came from git commands (merges, checkouts), which are not
    agent edits.
  - It co-occurred with only 1 of 337 `sed -i` calls that had structured results.
- **Expected coverage elsewhere:** likely much better in repos where agents edit inside the
  launch directory, but this was not verified here.
- **Use:**
  - take `files[].filePath` and hunk ranges as `edit` with via `bash-diff`
  - de-duplicate against H1 and the shell classifier
  - use it as labelled data to score H1
  - ignore entries when the command is a git tree operation
- **Hook availability:** the docs say `tool_response` may include it. The fp DB stores no
  `tool_response`, so this was not checked here.
- **Cost:** trivial.
- **Fit:** both.

### H8. Generic `path:N` anywhere in output, as "referenced" (low precision)

- **Prevalence:** 3,597 calls. 71% of the paths exist (a lower bound). 242 calls contain rustc
  `-->` diagnostics.
- **Precision risk:** these are compiler, test and log references, not reads. The model saw
  a location, not the code.
- **Use:** if used at all, add a separate `ref` signal, never `read`. Snippets under rustc
  `-->` lines show a few source lines; at most count those as a tiny partial read.
- **Fit:** both, low priority.

### H9. `staleReadFileStateHint` (minor)

- **What it is:** a string in 115 results.
- **Correlation:** nearly every occurrence co-occurs with a write command (`sed -i`, Python
  write, redirect) or a formatter.
- **Use:** an extra confirmation that the call modified a file the harness had read. It is
  free text, so parse only a path, if at all. Low value.

### H10. OS-level file tracing (last resort)

- **Measured on this host:**
  - `ptrace_scope=1` lets strace trace its own children.
  - `unprivileged_bpf_disabled=2` and `perf_event_paranoid=4` mean eBPF needs root or
    CAP_BPF.
  - fanotify: per `fanotify_init(2)`, since Linux 5.13 an unprivileged group is allowed, but
    with limited functionality. Mount and filesystem-wide marks and permission events need
    CAP_SYS_ADMIN, so watching a whole tree unprivileged is impractical. From the man page,
    not tested.
  - `strace --seccomp-bpf -f -e trace=openat,…` overhead was negligible on a recursive grep.
    On a cached `cargo check` it went from 0.07 s to 0.21 s. These are single runs with
    cache effects, indicative only.
- **How it would hook in:** PostToolUse runs after the command, so tracing needs a
  `PreToolUse` hook that returns `hookSpecificOutput.updatedInput` with the command wrapped
  in `strace … -- bash -c '…'`.
- **Risks:**
  - It changes what the agent ran: exit codes, tty, timing.
  - Setuid programs lose privilege under ptrace, which should break `sudo` and `sg`. This is
    known ptrace behaviour, not tested here. This corpus has 1,175 `sg` calls.
  - Programs that ptrace themselves fail.
  - Auto mode may deny rewritten calls without an explicit permission decision.
  - It records *opened*, not *seen by the model*. `grep -r` opens every file, and builds
    open thousands.
- **Where it helps:** it gives ground truth for writes (`O_WRONLY`, `O_RDWR`, renames).
  For reads it gives only an upper bound.
- **eBPF:** a session-wide daemon (as in AgentSight) avoids rewriting commands but needs root.
- **Verdict:** use offline for evaluation datasets, not in default hooks.

## Prior art

- **[TRAJEVAL (arXiv 2603.24631)](https://arxiv.org/abs/2603.24631):** splits SWE-agent,
  OpenHands and LiveSWE-Agent trajectories into search, read and edit stages. It uses a
  files-viewed set per trajectory and scores precision and recall against the gold patch.
  This is the same read/edit decomposition fp makes. Its evaluation reference is the patch,
  not output parsing. From search snippets only; not opened.
- **[Understanding Code Agent Behaviour (arXiv 2511.00197)](https://arxiv.org/abs/2511.00197):**
  file, function and hunk localisation across OpenHands, SWE-agent and Prometheus
  trajectories. From search snippets only; not opened.
- **SWE-ZERO/SWE-HERO ([arXiv 2604.01496](https://arxiv.org/pdf/2604.01496)):** detects
  viewing commands by parsing Bash with `bashlex` and whitelisting `cat`, `sed`, `head`,
  `tail` and `grep`. That is command-text classification like shell.rs, with nothing from
  output. From search snippets only; not opened.
- **OpenHands prompts** recommend combining `sed` and `grep` to view several files in one
  call ([arXiv 2605.11556](https://arxiv.org/pdf/2605.11556)). This supports H3: one file per
  call undercounts. From search snippets only; not opened.
- **[AgentSight (arXiv 2508.02736)](https://arxiv.org/html/2508.02736v2)** and
  **[repo](https://github.com/eunomia-bpf/agentsight)** (repo not opened): eBPF kprobes on
  `openat2`, `execve` and `connect`, plus TLS interception, to link agent intent to effects.
  The paper reports 0.4 to 4.9% overhead; the README says it runs with `sudo`. This is the
  OS-level reference design for H10. Paper opened.
- **[Claude Code hooks reference](https://code.claude.com/docs/en/hooks):** PreToolUse
  `updatedInput` replaces the whole tool input. PostToolUse Bash `tool_response` holds
  `stdout`, `stderr`, `interrupted`, `isImage`, and a best-effort `bashEditDiff`. Command
  hooks time out after 600 s by default. Opened.
- No surveyed tool parses Bash *output* for file attribution. Those whose methods were
  checked use command text, a gold patch, or syscalls. Not checked: SWE-agent's and
  OpenHands' own repositories, and Aider.

## Recommended first increment

1. **H0:** remember worktree roots from the transcript, so that deleted checkouts still map to
   their repo. Without this, about half of the literal-path reads are dropped on this
   corpus.
2. **H1, restricted:** Python heredoc and `-c` bodies only. Handle literal paths and
   single-assignment names. Treat write modes and `write_text`/`write_bytes` as `edit`
   (via `python`), and `read_text` or read-mode `open` as `read` without bytes. Put it in
   `shell::classify`, so the miner and the hook both get it.
3. **H2:** parse grep, rg and git-grep output into per-path partial reads with line sets and
   per-path bytes. This also gives H3's splitting for searches.
4. **Hook `task_end` fix (part of H4):** diff every checkout touched in the task, not just the
   session root. Use the result to score steps 2 and 3 per task before widening to H3, H5
   and H6.

Done when the following hold on a held-out set of sessions:

- Python-edit paths have ≥0.9 precision against the fixed `task_end` lists.
- Recursive greps carry per-file hits.
- The share of Bash output bytes charged to `run` falls measurably. Today Bash `run` events carry 8.8 MB
  (excluding non-Bash tools), against 13.7 MB for read plus search.
