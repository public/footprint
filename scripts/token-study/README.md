# scripts/token-study: per-run token use from published coding-agent benchmark runs

The builders of the `token-study` package (`scripts/datasets/get token-study 2026-12-06`), which
`fp mine tokens` and research notes 08, 12 and 24 read. They were run once, on 2026-12-06, in a
working directory holding the two source packages unpacked (`swe-rebench-trajectories` as
`data/rebench`, `mini-swe-agent-verified` as the mini trajectories and reports); paths below are
that directory's. Everything was read as JSON: nothing from the downloads was executed. Run the
Python with `-I`. The rest of this page is the study's original notes.

## Files

| file | what |
|---|---|
| `runs.jsonl` (450 MB, 27,588 lines) | one line per run, both sources |
| `tasks.jsonl` (1.3 MB, 265 lines) | `{instance_id, repo, base_commit, patch, task_source}` for every instance in `runs.jsonl` |
| `scripts/token-study/convert_rebench.py` | parquet -> `data/runs-rebench.jsonl` (`venv/bin/python -I scripts/token-study/convert_rebench.py data/rebench data/runs-rebench.jsonl`) |
| `scripts/token-study/convert_mini.py` | mini-swe-agent trajs -> `data/runs-mini.jsonl` (`python3 -I scripts/token-study/convert_mini.py ~/scratch/fp-shell/trajs ~/scratch/fp-shell/entries.jsonl data/verified/reports data/runs-mini.jsonl`) |
| `scripts/token-study/build_tasks_and_merge.py` | merges into `runs.jsonl`, writes `tasks.jsonl`, prints the count table below (`venv/bin/python -I scripts/token-study/build_tasks_and_merge.py`) |
| `scripts/token-study/survey_*.py`, `scripts/token-study/peek_*.py`, `scripts/token-study/check_misc.py`, `scripts/token-study/task_coverage.py` | the read-only checks behind the semantics below |
| `data/` | raw downloads (parquet, Harbor task configs, SWE-bench reports) and converter logs; the 446 MB intermediate `data/runs-rebench.jsonl` was deleted, so rerun convert_rebench.py before merging |
| `venv/` | python3.14 venv with pyarrow 26 (needed `apt install python3.14-venv` for ensurepip) |

## Sources and licences

1. **SWE-rebench leaderboard trajectories**: `nebius/SWE-rebench-leaderboard-trajectories` on Hugging Face, CC-BY-4.0
   (contains third-party model outputs; see its LEGAL.md). 46 parquet files from the datasets-server `/parquet` endpoint, 642 MB.
   Two subsets: `python_spring2026` (110 Python tasks, 25 models, 36 configs) and `multilingual_2026_07` (111 Go/Java/Python/Rust/TS tasks, 16 configs).
   Cite Badertdinov & Golubev 2026 (arXiv 2611.17440) and SWE-rebench (arXiv 2505.20411).
   - Python task set: `nebius/SWE-rebench-leaderboard` (split `2026_03` = the 110 tasks, also in `test`), CC-BY-4.0.
   - Multilingual task set: **not on Hugging Face**. The leaderboard card points to Harbor Hub
     `ibragim-badertdinov/swe-rebench-07-2026` (111 tasks, v4.0.0). `tasks.jsonl` takes repo/base_commit/patch from each task's
     `tests/config.json` via `https://hub.harborframework.com/api/tasks/ibragim-badertdinov/<id>/latest/files/tests/config.json`.
     No licence is stated on the Harbor page; treat as the SWE-rebench licence by provenance, unverified. Repos match the trajectories' `repo` for all 111.
2. **mini-swe-agent on SWE-bench Verified** (bash-only leaderboard submissions): trajectories from `~/scratch/fp-shell/trajs` (6 entries x 40 runs, 44 distinct tasks: 36 shared by all six entries; Gemini 3.5 Flash swapped 4 of the others' tasks (matplotlib-24026, matplotlib-24570, pylint-7080, scikit-learn-25747) for django-13121, django-14373, django-15280 and sphinx-10323).
   `resolved` from each instance's `report.json`: S3 `swe-bench-submissions/bash-only/<entry>/logs/<id>/report.json` for 5 entries;
   for Gemini 3.5 Flash from the submission repo `john-b-yang/20260901_mini-v2.4.2_gemini-3-5-flash` (commit 2f6637a) `logs/<id>/report.json`.
   Tasks (repo, base_commit, gold `patch`) from `princeton-nlp/SWE-bench_Verified` test split (no licence stated on the HF card; the SWE-bench project is MIT; repos keep their own licences). No licence is stated for the mini-swe-agent submission trajectories (S3 bucket or the Gemini submission repo).
   Base commits agree with `~/scratch/fp-shell/tasks.jsonl` for all 44.

## Record format

Common fields (null when the source lacks them):
`source, model, instance_id, run, resolved, turns, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, cost_usd, wall_s, steps[]`.
Step fields: `input_tokens, cache_read_tokens, output_tokens, tool_output_bytes, command_or_tool (<=300 chars), tool_name` (mini steps also carry `cache_write_tokens`, `reasoning_tokens`).
Tool outputs are never stored, only their byte counts.

Extra fields: swe-rebench rows add `subset, agent_config_id, scaffold, reasoning_effort, model_raw, trajectory_id, exit_status,
reasoning_tokens, tool_calls, raw_usage` (the dataset's own usage counters, untouched, for audit). mini rows add
`entry, exit_status, reasoning_tokens, calls_with_usage, tool_calls`.
**`model` is not a unique key**: e.g. claude-opus-4.8 appears under swelike-py (two efforts), Claude Code (four efforts) and Junie.
Group by `agent_config_id` (rebench) or `run`/`entry` (mini). `(source, agent_config_id or entry, instance_id, run)` is unique (asserted).

## Field semantics (checked against the files, every row)

**Normalised convention in both sources: `input_tokens` = all prompt tokens the model processed, INCLUDING cache reads and cache writes.**
`cache_read_tokens` and `cache_write_tokens` are subsets of it. Uncached input = input - cache_read - (cache_write or 0).
Run-level numbers are totals over all model calls in the run (sum of per-call counts), not peak context.

### swe-rebench (from `trajectory.usage`; no per-call token counts exist in the events)
The raw `usage.tokens.input` means different things per scaffold; established from identities that hold on every row with usage:

| scaffold | raw identity | raw `input` | conversion |
|---|---|---|---|
| swelike, swelike-py (common scaffold), codex | `total = input + output`, `cached_input <= input` | includes cache reads | `input_tokens = input` |
| claude-code, cursor, junie | `total = input + cached_input + cache_creation + output` | excludes cache (Claude Code input is ~40-100 tokens) | `input_tokens = input + cached_input + cache_creation` |

- `cache_read_tokens = cached_input`; `cache_write_tokens = cache_creation`, which is **only reported for multilingual Claude Code** (Fable 5).
  It is null for all common-scaffold runs (including Claude models), codex, python Claude Code (Opus 4.7/4.8: writes are missing, not folded into input) and Junie; 0 for multilingual cursor.
  For common-scaffold Claude runs, whether cache writes are inside `input` cannot be checked (likely yes, as with litellm's prompt_tokens).
- Three configs report no caching at all (`cached_input` = 0 on every run): swelike-py deepseek-v32, deepseek-v4-pro-tools-no-demo, qwen35-397b.
- `output_tokens = output`. `reasoning_tokens` (raw `tokens.reasoning`) is reported separately where present; since `total = input + output`
  in the inclusive scaffolds, reasoning appears to be inside `output` there.
- `turns`: common scaffold = `usage.model_calls` (equals `usage.steps`). Python Claude Code = sum of `attempt_end.num_turns`
  (the dataset's own `model_calls` there is ~1.7x num_turns, apparently counting streamed assistant messages; kept in `raw_usage`).
  Multilingual cursor = `model_calls` (semantics undocumented). **Null** for multilingual Claude Code (model_calls is 1 per run), codex (1 or null), python cursor and Junie. Use `tool_calls` as the fallback activity count.
- `steps`: one per `tool_call` event; token fields are null. `tool_output_bytes` = `content_bytes_original` when the dataset truncated the
  result (>64 KB), else the UTF-8 length of `content` (cursor's dict results: compact JSON length; null content = 0).
  Calls and results are paired by `tool_call_id`, which is unique per run for every real id. In the common scaffold a call has no result
  (`tool_output_bytes` null) when it is the run's last call (about one per run) or when the model issued several calls at once: the harness
  then rejects them with one error result whose `tool_call_id` is null (41,636 such results, all with empty content; not attached to any step). Junie has no tool calls, only
  `agent_step` events: `command_or_tool` = the step name (command or "Opened file"), `tool_output_bytes` null (its content is a summary, not output).
  `command_or_tool`: the shell command for shell tools; for other tools short descriptors (`file_path=...`, `pattern=...`) and never edit/write bodies;
  for swelike's one-string tools (edit/open/replace) only the first line.
- `cost_usd = usage.cost_usd`; `wall_s = usage.wall_time_seconds`. `resolved` = dataset `resolved` (0/1 -> bool). `run` = `run_index`.

### mini-swe-agent (per-message usage, per call; not cumulative)
- Each model call reports its own prompt, which already contains the whole conversation so far; step `input_tokens` therefore grows each turn.
  Run totals are sums over calls with usage.
- Chat-style entries (litellm): `input = prompt_tokens`, which **includes** cache reads and writes (Claude: prompt = uncached + `cache_read_input_tokens` + `cache_creation_input_tokens`, on all 1,155 calls the remainder prompt - read - write is >= 1, median 1).
  `cache_read = prompt_tokens_details.cached_tokens`; `cache_write = cache_creation_input_tokens` (Claude only).
- GPT-5.2 (Responses API, usage at message top level): `input = input_tokens` (includes `cached_tokens`), `output = output_tokens` (includes reasoning; total = input + output on all calls).
- **Gemini 3.5 Flash: `completion_tokens` excludes reasoning** (total = prompt + completion + reasoning on all 1,794 calls); `output_tokens` here = completion + reasoning so it means the same as elsewhere.
- `turns = info.model_stats.api_calls`. `cost_usd = info.model_stats.instance_cost` (equals the sum of per-message costs).
  `wall_s` = last minus first message timestamp (excludes container start-up); null for the v1.0.0 Qwen entry (no timestamps).
- `steps`: one per model call. A call can issue several commands (Claude parallel tool calls): `command_or_tool` joins them with newlines,
  `tool_output_bytes` sums the observations that follow (what the model was shown, after mini's own truncation). Harness format-error messages are not counted as output,
  nor is the final submission diff (v2 stores it as an `exit` message; in v1 it is the last `user` message), so the submitting step has null bytes.

## Counts

27,348 swe-rebench runs (30 models, 52 configs, 221 tasks) and 240 mini-swe-agent runs (6 models, 44 tasks). 265 tasks in all. Columns count runs with a null value.

| source | subset | scaffold | config/entry | model | runs | tasks | resolved | input null | cost null | turns null | wall null | steps |
| mini-swe-agent | swe-bench-verified | mini-swe-agent | 20250802_mini-v1.0.0_qwen3-coder-480b-a35b-instruct | Qwen3-Coder-480B-A35B-Instruct | 40 | 40 | 23 | 40 | 0 | 0 | 40 | 2293 |
| mini-swe-agent | swe-bench-verified | mini-swe-agent | 20260217_mini-v2.0.0_claude-4-6-opus | claude-opus-4-6 | 40 | 40 | 27 | 0 | 0 | 0 | 0 | 1155 |
| mini-swe-agent | swe-bench-verified | mini-swe-agent | 20260217_mini-v2.0.0_deepseek-3-2-high | deepseek-v3.2 | 40 | 40 | 24 | 0 | 0 | 0 | 0 | 3868 |
| mini-swe-agent | swe-bench-verified | mini-swe-agent | 20260217_mini-v2.0.0_gpt-5-2-high | gpt-5-2 | 40 | 40 | 26 | 0 | 0 | 0 | 0 | 1701 |
| mini-swe-agent | swe-bench-verified | mini-swe-agent | 20260217_mini-v2.0.0_kimi-k2-5-high | kimi-k2.5 | 40 | 40 | 24 | 0 | 0 | 0 | 0 | 2050 |
| mini-swe-agent | swe-bench-verified | mini-swe-agent | 20260901_mini-v2.4.2_gemini-3-5-flash | gemini-3-5-flash | 40 | 40 | 30 | 0 | 40 | 0 | 0 | 1794 |
| swe-rebench | multilingual_2026_07 | claude-code | claude-code | claude-fable-5 | 555 | 111 | 335 | 5 | 5 | 555 | 5 | 31200 |
| swe-rebench | multilingual_2026_07 | codex | codex | gpt-5.6-sol | 555 | 111 | 322 | 0 | 555 | 555 | 555 | 11262 |
| swe-rebench | multilingual_2026_07 | cursor | cursor | composer-2.5 | 555 | 111 | 287 | 0 | 555 | 0 | 0 | 36436 |
| swe-rebench | multilingual_2026_07 | swelike | deepseek-v4-pro | deepseek-v4-pro | 555 | 111 | 223 | 0 | 555 | 0 | 0 | 39977 |
| swe-rebench | multilingual_2026_07 | swelike | fable-5 | claude-fable-5 | 555 | 111 | 358 | 0 | 555 | 0 | 0 | 28628 |
| swe-rebench | multilingual_2026_07 | swelike | glm-5.2 | glm-5.2 | 555 | 111 | 349 | 0 | 555 | 0 | 0 | 52863 |
| swe-rebench | multilingual_2026_07 | swelike | gpt-5.6-luna | gpt-5.6-luna | 555 | 111 | 242 | 0 | 555 | 0 | 0 | 9279 |
| swe-rebench | multilingual_2026_07 | swelike | gpt-5.6-sol | gpt-5.6-sol | 555 | 111 | 346 | 0 | 555 | 0 | 0 | 10214 |
| swe-rebench | multilingual_2026_07 | swelike | grok-4.5 | grok-4.5 | 555 | 111 | 354 | 0 | 555 | 0 | 0 | 26293 |
| swe-rebench | multilingual_2026_07 | swelike | mimo-v2.5-pro | mimo-v2.5-pro | 555 | 111 | 258 | 0 | 555 | 0 | 0 | 44236 |
| swe-rebench | multilingual_2026_07 | swelike | minimax-m3 | minimax-m3 | 555 | 111 | 262 | 0 | 555 | 0 | 0 | 100235 |
| swe-rebench | multilingual_2026_07 | swelike | opus-5 | claude-opus-5 | 555 | 111 | 352 | 0 | 555 | 0 | 0 | 35919 |
| swe-rebench | multilingual_2026_07 | swelike | qwen3.5-35b-a3b | qwen3.5-35b-a3b | 555 | 111 | 95 | 0 | 555 | 0 | 0 | 49191 |
| swe-rebench | multilingual_2026_07 | swelike | qwen3.6-27b | qwen3.6-27b | 555 | 111 | 173 | 0 | 555 | 0 | 0 | 41055 |
| swe-rebench | multilingual_2026_07 | swelike | qwen3.6-35b-a3b | qwen3.6-35b-a3b | 555 | 111 | 137 | 0 | 555 | 0 | 0 | 40432 |
| swe-rebench | multilingual_2026_07 | swelike | sonnet-5 | claude-sonnet-5 | 555 | 111 | 315 | 0 | 555 | 0 | 0 | 40928 |
| swe-rebench | python_spring2026 | claude-code | claude-code-cli/claude-opus-4-7 | claude-opus-4.7 | 550 | 110 | 328 | 27 | 27 | 0 | 27 | 24263 |
| swe-rebench | python_spring2026 | claude-code | claude-code-cli/claude-opus-4-8/effort-high | claude-opus-4.8 | 220 | 110 | 129 | 2 | 2 | 2 | 2 | 8765 |
| swe-rebench | python_spring2026 | claude-code | claude-code-cli/claude-opus-4-8/effort-low | claude-opus-4.8 | 220 | 110 | 118 | 1 | 1 | 1 | 1 | 6891 |
| swe-rebench | python_spring2026 | claude-code | claude-code-cli/claude-opus-4-8/effort-medium | claude-opus-4.8 | 220 | 110 | 123 | 2 | 2 | 2 | 2 | 7801 |
| swe-rebench | python_spring2026 | claude-code | claude-code-cli/claude-opus-4-8/effort-xhigh | claude-opus-4.8 | 220 | 110 | 139 | 0 | 0 | 0 | 0 | 11960 |
| swe-rebench | python_spring2026 | codex | codex-cli/gpt-5.5 | gpt-5.5 | 550 | 110 | 332 | 0 | 550 | 550 | 550 | 17145 |
| swe-rebench | python_spring2026 | cursor | cursor-cli/composer-2.5 | composer-2.5 | 550 | 110 | 291 | 0 | 550 | 550 | 0 | 28753 |
| swe-rebench | python_spring2026 | junie | junie/claude-opus-4-8 | claude-opus-4.8 | 550 | 110 | 331 | 0 | 0 | 550 | 550 | 17480 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/claude-opus-4-6-tools-2026 | claude-opus-4.6 | 550 | 110 | 263 | 0 | 0 | 0 | 0 | 26479 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/claude-opus-4-7-tools-2026 | claude-opus-4.7 | 550 | 110 | 292 | 0 | 0 | 0 | 0 | 24057 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/claude-opus-4-8-tools-2026 | claude-opus-4.8 | 550 | 110 | 288 | 0 | 0 | 0 | 0 | 18831 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/claude-opus-4-8-xhigh-tools-2026 | claude-opus-4.8 | 550 | 110 | 311 | 0 | 0 | 0 | 0 | 30856 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/claude-opus-5-high-tools-2026 | claude-opus-5 | 550 | 110 | 341 | 0 | 550 | 0 | 0 | 26739 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/claude-sonnet-4-6-tools-2026 | claude-sonnet-4.6 | 550 | 110 | 282 | 0 | 0 | 0 | 0 | 34371 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/deepseek-v32-tools-no-demo | deepseek-v3.2 | 546 | 110 | 4 | 0 | 0 | 0 | 0 | 13342 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/deepseek-v4-flash | deepseek-v4-flash | 550 | 110 | 211 | 0 | 550 | 0 | 0 | 41211 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/deepseek-v4-pro-tools-no-demo | deepseek-v4-pro | 550 | 110 | 225 | 0 | 0 | 0 | 0 | 36119 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/ds-v4-pro-or | deepseek-v4-pro | 550 | 110 | 234 | 0 | 550 | 0 | 0 | 30879 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/gemini-3-5-flash-tools | gemini-3.5-flash | 550 | 110 | 272 | 0 | 0 | 0 | 0 | 26063 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/gemini-31-pro-preview-tools | gemini-3.1-pro-preview | 550 | 110 | 281 | 0 | 0 | 0 | 0 | 27958 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/gemma-4-31B | gemma-4-31b-it | 547 | 110 | 91 | 0 | 0 | 0 | 0 | 29956 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/glm-47-tools-no-demo | glm-4.7 | 550 | 110 | 210 | 12 | 12 | 0 | 0 | 40424 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/glm-51-tools-no-demo | glm-5.1 | 550 | 110 | 279 | 0 | 0 | 0 | 0 | 34742 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/glm-52 | mimo-v2.5-pro | 549 | 110 | 232 | 0 | 549 | 0 | 0 | 32813 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/glm-52-fix | glm-5.2 | 550 | 110 | 281 | 0 | 550 | 0 | 0 | 39565 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/gpt-54-2026-03-05-medium-tools-2026 | gpt-5.4 | 550 | 110 | 302 | 0 | 0 | 0 | 0 | 13962 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/gpt-55-2026-04-23-medium-tools-2026 | gpt-5.5 | 550 | 110 | 324 | 0 | 0 | 0 | 0 | 13879 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/gpt-55-2026-04-23-xhigh-tools-2026 | gpt-5.5 | 550 | 110 | 345 | 0 | 0 | 0 | 0 | 24398 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/gpt-56-sol-medium-tools-2026 | gpt-5.6-sol | 550 | 110 | 273 | 0 | 550 | 0 | 0 | 7609 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/kimi-k26-tools-no-demo | kimi-k2.6 | 550 | 110 | 256 | 0 | 0 | 0 | 0 | 32972 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/laguna-m1-tools-no-demo | laguna-m.1 | 546 | 110 | 202 | 0 | 546 | 0 | 0 | 65396 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/mimo-v2.5-pro | mimo-v2.5-pro | 550 | 110 | 233 | 0 | 550 | 0 | 0 | 33820 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/minimax-m3-tools-2026 | minimax-m3 | 550 | 110 | 251 | 0 | 0 | 0 | 0 | 71207 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/qwen-36-27b | qwen3.6-27b | 550 | 110 | 201 | 0 | 550 | 0 | 0 | 31618 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/qwen-36-moe-35b | qwen3.6-35b-a3b | 550 | 110 | 186 | 0 | 550 | 0 | 0 | 31558 |
| swe-rebench | python_spring2026 | swelike-py | swelike-py/qwen35-397b-a17b-tools-no-demo | qwen3.5-397b-a17b | 550 | 110 | 204 | 0 | 0 | 0 | 0 | 38447 |

## Surprises and gaps

- **No per-call token data in swe-rebench.** Only run totals; step token fields are null for all 27,348 runs. Per-step tokens exist only for 200 mini runs.
- **mini Qwen3-Coder (v1.0.0) has no usage at all**: tokens null for all 40 runs; only cost and api_calls.
- **mini calls without usage**: DeepSeek V3.2 (51 calls over 26 runs) and Kimi K2.5 (75 calls over 23 runs) have fewer usage records than `api_calls`;
  in every one of those runs the gap equals the number of FormatError messages, i.e. responses rejected for format errors whose usage was not stored. Token totals for those runs undercount; `calls_with_usage` vs `turns` shows by how much.
  Kimi also reports `reasoning_tokens > completion_tokens` on 32 calls.
- **Zero cost = unpriced, not free**: 10 swelike-py configs (Opus 5, DeepSeek V4 Flash, ds-v4-pro-or, glm-52, glm-52-fix, GPT-5.6 Sol, Laguna M.1, MiMo V2.5 Pro, Qwen3.6 27B and 35B) and mini Gemini 3.5 Flash have cost 0 on every run; set to null.
  Cost is also null (absent) for every multilingual common-scaffold run, codex and cursor.
- **Runs with no usage**: 37 Claude Code runs (5 Fable 5, 27 Opus 4.7, 5 Opus 4.8) and 12 swelike-py glm-4.7 runs have all-null tokens (glm's cost 0 also nulled).
- **Python Claude Code reports no cache writes** (cache_creation null), so its input undercounts by the write volume; multilingual Claude Code does report them.
- **Mislabelled config?** `swelike-py/glm-52` is labelled model `xiaomi/mimo-v2.5-pro` / canonical `mimo-v2.5-pro` in the dataset itself (549 runs), while `glm-52-fix` is GLM 5.2. Kept as labelled.
- `swelike-py/deepseek-v32-tools-no-demo` resolves 4 of 546 runs.
- Claude Code effort panel (Opus 4.8 low/medium/high/xhigh) has 2 runs per task, not 5; four python configs miss 1-4 runs.
- 15 runs have no steps at all.
- Multilingual tasks come from Harbor Hub, not Hugging Face (see Sources).
- Model names do not match across sources: rebench uses `claude-opus-4.6`, `deepseek-v3.2`, mini uses `claude-opus-4-6`, `gpt-5-2`, `gemini-3-5-flash`. Normalise before joining.
- mini's 6 entries do not all cover the same 40 tasks (see Sources), so cross-model pairing there has 36 common tasks.
