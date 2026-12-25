# 35: Clean vs messy: published runs on the invoicing app

*Research note, 2026-12-25 (fp-78w.1). Data: the `clean-vs-messy` package 2026-12-17
(zguesmi/clean-vs-messy-code-for-ai-agents at a06816e5, Apache-2.0), its published runs
(`results/large/results.csv`, and briefly the small app's `results/small/results.csv` and
`results/small/3-reps/results.csv`). Static fp measures use one debug build of main commit
`05604765e5b53f81a336a5ce70da1daf273a3294` (static counts do not depend on build type).*

**Question.** What do the published runs of the clean and messy variants show about the cost of
messy code, and what does fp measure on the two large variants?

## Summary

- Large app: 100 runs, all passed; mean log cost ratio **0.102** (1.11×), repeat **SE 0.030**,
  task **SE 0.078**, 95% task interval ratio 0.89–1.38. **For fp:** real for these tasks, not a
  general messy-code prior.
- Messy cost **$0.310 vs $0.272** (+14%), tool calls **28.4 vs 18.5** (+54%); clear cost rises on
  **two of three** duplicated-rule tasks (07 +27%, 08 +30%), not 06 (+6%), and 09 falls. **For fp:**
  the 06–08 vs 09–10 group difference is descriptive, not attributed to duplication.
- On tasks 07 and 08, messy adds a shared helper where clean already has one: **17/20** messy runs
  (7/10 and 10/10) against **0/20** clean; 06 adds a tax rounding function in both variants
  (10/10 each), so it is not repair. Package files changed **2.06 clean vs 2.60 messy** (2.9% of
  71 vs 32.5% of 8; tests 0.80/0.68); the helper may be part of the cost (files counted, cost not
  measured). **For fp:** raw file-count breadth (`wide_change`) includes the repair and changes
  meaning with file granularity.
- Static fp: largest file **4,557→25,116** tokens, ≥10-branch functions **13→21**, matching names
  **25.4%→12.5%**, clone lines **403→630**, repeated rules **81→101** groups, cycles 2→1. **For fp:**
  flat structure, god functions, bad names and duplication show as expected; dead code has no
  metric yet.
- Small app: messy cost +19% but made **23% fewer** tool calls, opposite to the large app, while
  both read fewer files and more input tokens; the package calls that size comparison weak.
  **For fp:** don't carry tool-call or file-count direction across sizes.

## The large app runs

The agent was Claude Code 2.1.341 with Sonnet 5.5; costs are Claude Code's API price estimates,
not money billed. Each cell is mean ± sample standard deviation over n = 10 runs, except the
overall means in the text over n = 50.

| Task | Variant | n | Cost (USD) | Tool calls (`turns` − 1) | Input tokens | Output tokens | Files read | Searches |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 06-tax-rounding | clean | 10 | 0.298 ± 0.058 | 17.7 ± 4.9 | 385,008 ± 163,344 | 6,672 ± 1,074 | 8.7 ± 2.2 | 7.2 ± 1.3 |
| 06-tax-rounding | messy | 10 | 0.315 ± 0.059 | 39.1 ± 4.7 | 388,527 ± 205,554 | 10,664 ± 1,392 | 6.2 ± 1.8 | 10.3 ± 2.4 |
| 07-change-day-counts-as-used | clean | 10 | 0.263 ± 0.033 | 17.0 ± 4.3 | 293,631 ± 78,034 | 4,753 ± 979 | 9.9 ± 3.0 | 5.6 ± 1.3 |
| 07-change-day-counts-as-used | messy | 10 | 0.333 ± 0.040 | 28.8 ± 6.4 | 453,345 ± 107,389 | 8,558 ± 1,158 | 4.3 ± 1.6 | 8.1 ± 1.9 |
| 08-small-leftovers-count-as-paid | clean | 10 | 0.447 ± 0.046 | 26.8 ± 8.1 | 462,064 ± 98,903 | 11,165 ± 1,786 | 11.7 ± 2.5 | 6.6 ± 1.8 |
| 08-small-leftovers-count-as-paid | messy | 10 | 0.579 ± 0.076 | 50.4 ± 3.9 | 802,334 ± 230,673 | 14,549 ± 2,063 | 7.9 ± 1.9 | 11.7 ± 2.8 |
| 09-loyal-subscriber-renewal | clean | 10 | 0.264 ± 0.030 | 21.8 ± 4.0 | 281,512 ± 69,906 | 7,539 ± 1,999 | 7.6 ± 1.6 | 5.0 ± 1.3 |
| 09-loyal-subscriber-renewal | messy | 10 | 0.222 ± 0.028 | 12.5 ± 3.9 | 234,166 ± 65,135 | 5,002 ± 887 | 2.0 ± 0.9 | 4.4 ± 1.7 |
| 10-higher-reminder-fees | clean | 10 | 0.088 ± 0.019 | 9.1 ± 1.1 | 98,327 ± 21,215 | 1,718 ± 280 | 2.5 ± 1.0 | 5.5 ± 1.0 |
| 10-higher-reminder-fees | messy | 10 | 0.100 ± 0.011 | 11.4 ± 1.8 | 115,790 ± 12,831 | 2,433 ± 168 | 2.3 ± 1.3 | 5.8 ± 1.2 |

Overall per run, n = 50 each: clean **$0.272**, 18.48 tool calls, 304,108 input tokens, 6,370
output tokens, 8.08 files read, 5.98 searches, 2.86 files changed, 56.8 changed lines; messy
**$0.310**, 28.44 tool calls, 398,832 input tokens, 8,241 output tokens, 4.54 files read, 8.06
searches, 3.28 files changed, 70.6 changed lines. All 50 runs of each variant passed (100/100),
none was capped.

### The cost gap and its two standard errors

The per-task ratio is the ratio of the messy mean to the clean mean, logged:

| Task | Clean ($) | Messy ($) | Messy / clean | Log ratio | SE from repeats |
|---|---:|---:|---:|---:|---:|
| 06-tax-rounding | 0.298 | 0.315 | 1.057 | +0.055 | 0.086 |
| 07-change-day-counts-as-used | 0.263 | 0.333 | 1.269 | +0.238 | 0.055 |
| 08-small-leftovers-count-as-paid | 0.447 | 0.579 | 1.297 | +0.260 | 0.053 |
| 09-loyal-subscriber-renewal | 0.264 | 0.222 | 0.841 | −0.173 | 0.053 |
| 10-higher-reminder-fees | 0.088 | 0.100 | 1.138 | +0.130 | 0.077 |

Mean log ratio **0.102**; geometric mean ratio **1.108**. **SE from the repeats alone 0.030**
(delta method per task, then pooled over tasks); **SE from the spread between the five tasks
0.078** (sample standard deviation of the five log ratios over √5). The first says the gap is
larger than run-to-run noise for these five tasks. The second says five tasks are too few to
estimate a general effect: 0.102 / 0.078 = 1.3, and the 95% t interval with 4 degrees of freedom
is log [−0.115, 0.319], ratio [0.89, 1.38].

The cost rises clearly on tasks 07 and 08, two of the three tasks whose messy rule lives in four
copies: 07 costs +27% (gap $0.071, larger than the 0.040 larger sd) and 08 +30% (gap $0.133,
larger than 0.076). The 06–08 against 09–10 averages below are descriptive, not attributed to
duplication, because all five degradations are present together.
On 06 the cost gap is +6% ($0.017, within the 0.059 sd) while tool calls more than double (17.7 to
39.1) at about the same input tokens (385,008 against 388,527). Task 09 costs 16% less (gap
$0.042, larger than the 0.030 sd); task 10 is +14% ($0.012, within the 0.019 sd), still unclear.
Tasks 06 to 08 together average $0.336 clean against $0.409 messy (+22%) and 20.5 against 39.4
tool calls (+92%); tasks 09 and 10 average $0.176 against $0.161 (−8%) and 15.45 against 11.95
tool calls (−23%). The tasks were designed to differ between variants, not sampled from coding
work.

## The agent often writes a shared helper

On tasks 07 and 08, where clean already has the shared `days_used` and `is_open`, the messy diffs
add a package function that the diff does not also remove in **17 of 20 runs** against **0 of 20
clean**: 07 7/10 (`unused_days` in `subscriptions.py`), 08 10/10 (`is_open` in 6 runs,
`is_open_amount` in 4, in `utils.py`; one also adds `is_plan_complete` in `payments.py`). Task 06
adds a new function in both variants, 10/10 each: clean adds `round_tax` (`calculation.py` in 7
runs, `money.py` in 3), messy adds `rnd_tax` in 6 runs or `round_tax` in 4 (in `utils.py`). Task
06 brings in a new rounding rule, so both variants need a new function; it is not a repair and is
no evidence for the helper claim.

Reading the diffs shows the copies call the helper: task 07 rep 2 calls `unused_days` from
`reports.py` and across `subscriptions.py`; task 08 rep 1 calls `is_open` from `payments.py`,
`reports.py` and `subscriptions.py`; task 06 rep 1 calls `rnd_tax` from all four R1 places
(`invoice.py` twice, `orders.py`, `subscriptions.py`).

This is part of the file-count and cost story:

- Part of the extra files on 08 is the repair, not a copy: on 08 `utils.py` (in all ten runs)
  holds no copy, and the agent adds the new shared helper there. On 06 the new function lands in
  one more file (`utils.py` in messy; clean puts `round_tax` in `calculation.py` or `money.py`),
  and all messy runs also edit dead `calc_tax` in `models.py`.
- Part of messy's extra cost may be the price of the repair, paid once. Each run starts from the
  same messy state, so these runs cannot show whether the next change to the app is cheaper.
- Nothing the agent could see asked for this. The three task prompts say "Change this everywhere
  we calculate tax", "Apply this everywhere we split a billing period by days" and "stop treating
  it as open everywhere", and say nothing about duplication or shared helpers; a search of
  `tasks/`, `runner/run.py` and the variants found no no-duplication instruction. The runner
  copies only the variant directory (the variants have no `CLAUDE.md`), passes only `task.md` on
  stdin, and uses `--safe-mode`, which skips `CLAUDE.md`, memory, skills, plugins, hooks and MCP
  servers; the package's root `CLAUDE.md` is about issue tracking and docs, not duplication.

## What fp says on the two large variants

Static measures only: one debug build of main commit `05604765e5b53f81a336a5ce70da1daf273a3294`,
run with `--json --no-history --no-agents` on each variant's `invoicing/` directory. No history
or agent data is read.

| Degradation | fp measure | Clean | Messy |
|---|---|---:|---:|
| Flat structure | largest file code tokens | 4,557 | 25,116 |
| God functions | code functions with ≥ 10 branches | 13 | 21 |
| Bad names | code files whose main name matches the file name | 18/71 (25.4%) | 1/8 (12.5%) |
| Duplicated rules: function clones | lines in similar functions / groups / functions | 403 / 16 / 39 | 630 / 15 / 39 |
| Duplicated rules: small repeated expressions | groups (rule lines) | 81 (210) | 101 (304) |
| Dead code | dead items | not measured | not measured |
| (not a degradation) | dependency cycles | 2 | 1 |
| Package size | code files / lines | 71 / 13,512 | 8 / 13,544 |

- **Flat structure:** the largest file's code tokens grew from 4,557 to 25,116 as 71 files became
  8; fp's total code tokens were nearly the same (83,865 clean, 83,196 messy). Largest-file size
  answers the flat-structure degradation directly.
- **God functions:** fp's `complex_function` floor counts code functions with at least 10
  branches; 13 clean against 21 messy answers that degradation, as a branch-count proxy rather
  than a line count. It is a count, not the finding's verdict.
- **Bad names:** the share of files whose main name matches the file name fell from 18/71 (25.4%)
  to 1/8 (12.5%). It moves in the expected direction (less matching), but with 8 files in messy
  the denominator is tiny and the check is a weak answer to bad names.
- **Duplicated rules:** function clones rose from 403 duplicated lines in 16 groups to 630 lines
  in 15 groups (functions with copies stayed 39); small repeated expressions rose from 81 groups
  (210 lines) to 101 groups (304 lines). Clone lines answer function duplication and the repeated
  groups answer copied rules; the group count itself is slightly lower while duplicated lines are
  56% higher.
- **Dead code** has no fp metric yet (fp-78w.4) and is left out rather than guessed here.
- **Cycles** are not one of the five degradations; they did not rise (2 to 1).

## What fewer files read means for change breadth in files

`files_changed` in the CSV counts files under `tests/` too: 74 of the 100 diffs touch tests, and
the runner restores the visible tests before grading. Splitting the 100 diffs gives **package
files changed 2.06 clean against 2.60 messy** (tests 0.80 against 0.68). Per task, package files
clean / messy are:

| Task | Clean package files | Messy package files |
|---|---:|---:|
| 06-tax-rounding | 1.4 | 5.0 |
| 07-change-day-counts-as-used | 2.0 | 2.0 |
| 08-small-leftovers-count-as-paid | 3.8 | 4.0 |
| 09-loyal-subscriber-renewal | 2.1 | 1.0 |
| 10-higher-reminder-fees | 1.0 | 1.0 |

The four copies of a rule share files in messy, which is why a rule in four copies does not show
as four files changed:

- **Task 06** changes 1.4 clean package files (`tax/calculation.py` always, `core/money.py` in
  some runs) against 5.0 messy: R1.1 and R1.2 both sit in `invoice.py`, R1.3 in `orders.py`, R1.4
  in `subscriptions.py`; `utils.py` holds the money helpers, and all messy runs also edit the dead
  `calc_tax` in `models.py`.
- **Task 07** changes 2.0 files on both sides. R2.1, R2.2 and R2.3 are all branches of
  `Subscription._chg` in `subscriptions.py`, and R2.4 is in `reports.py`; the extra inline day
  counts are in those same two files, so many more edits fit in the same two files clean uses in
  `subscriptions/changes.py` and `subscriptions/proration.py`.
- **Task 08** changes 3.8 clean files (allocation, balances and ledger in every run;
  report_text.py in 5 and revenue.py in 3) against 4.0 messy. R3.1 and R3.3 share `payments.py`;
  R3.2 and R3.4 share `reports.py`; the other inline open checks are in those files and
  `subscriptions.py`. The fourth messy file is `utils.py`, in all ten runs: it holds no copy, and
  the agent adds a shared `is_open` or `is_open_amount` helper there.
- **Task 09** changes 2.1 clean files (`renewal.py` in all ten runs, `subscription.py` in 9,
  `deferred.py` in 2) against 1.0 messy, where the dead `renewal_price` and the live
  `Subscription._rp` are both in `subscriptions.py`; **task 10** is 1.0 both (`dunning.py` clean,
  `payments.py` messy).

Files read per run fell from 8.08 clean to 4.54 messy, while package files changed went from 2.06
to 2.60 and changed lines rose from 56.8 to 70.6. Input tokens rose 31% (304,108 to 398,832)
while Read calls fell; input tokens per tool call fell from 16.5k to 14.0k, and per file read rose
from 37.6k to 87.8k. The data record Read/search calls and total input tokens (including cache
reads/writes and whole context per turn), not per-file sizes or tokens per call; the package's
likely cause (fewer, larger files) is not verified. In messy, 2.60 files is 32.5% of the 8-file
package; in clean, 2.06 is 2.9% of 71.

Change breadth counted in raw files (the `wide_change` evidence of notes 18 to 21) is therefore
not invariant to code organisation. Within one repository with fixed file granularity a change
touching more files is broader; across codebases, or after a degradation that merges modules, the
same logical breadth spans fewer files. The file count is still a useful within-repo signal, but
it can understate breadth in a flat codebase (and looks smaller when files are merged) and should
not be compared across codebases with different file sizes without a share of the package or
lines alongside it. This says what happened in this app, not that the notes 18 to 21 result is
wrong within a repository.

## The small app, briefly

The small app (about 900 lines, 13 clean files against 4 messy, different tasks 01 to 05) ran
another 100 runs, 10 reps: all passed. Clean cost $0.156 per run and messy $0.186 (+19%);
tool calls **fell** from 20.0 to 15.5 (−23%); input tokens rose from 113,045 to 159,571 (+41%) and
output tokens from 4,858 to 5,731; files read fell from 8.34 to 3.34 and files changed 4.52
against 3.90. On 4 of 5 tasks messy cost more; on 3 of those the gap was larger than the spread
between reps. So on both sizes messy read fewer files and sent more input tokens, while tool calls
went opposite ways: on the large app messy made 54% **more**, on the small app 23% **fewer**. The
package itself calls the size comparison weak (different tasks, a different Claude Code version,
and tool calls counted differently before commit 7b3d2b8).

Two things are not comparable with the large app or over time. The small app's `files_read`
counts only Read calls, not files passed to Grep or shell commands, and the package notes 8 runs
on each variant recorded 0 files read; it is a lower bound, not the large app's `files_read`
(which also counts shell file arguments from commit 8c8ce30). The first try on the small app
used 3 reps (30 runs, 15 per variant): all passed, clean cost $0.070 and messy $0.075 per run
(a 7% gap within the spread between reps). The 10-rep run replaces it; cost per run more than
doubled between the runs for a reason the package does not verify, so their costs must not be
compared.

## Limits

- One Python app, one agent (Claude Code), one model (Sonnet 5.5), five large tasks and 10 reps
  per task and variant. The large run used Claude Code 2.1.341.
- Tasks 06 to 08 were chosen because the messy variant holds the rule in four copies (task 07
  also needs 5 inline day counts, 9 edits on messy); tasks 09 and 10 are trap tasks. This is not
  a random sample of coding tasks, and five tasks cannot show a general effect of messy code
  (task SE 0.078).
- All five degradations (flat structure, god functions, bad names, duplication, dead code) are
  present together in messy. The clear cost rises are on two of the three duplicated-rule tasks,
  07 and 08; on 06 tool calls double at about the same cost, 09 falls and 10 is unclear. This
  does not separate the four copies from the bad names, long functions and flat structure around
  them.
- Each run starts from the same messy state; on 07 and 08 the shared-helper repair can be paid
  once per run here, and these runs cannot show whether later changes in the same codebase are
  cheaper.
- All 100 large runs and all 100 small runs passed, so pass rate says nothing here. Costs are
  API price estimates, not bills.
- The static measures are static only. Dead code has no fp metric yet (fp-78w.4); the other
  static measures above all come from one build of main `05604765`.

## Reproduce

```sh
scripts/datasets/get clean-vs-messy 2026-12-17 data/clean-vs-messy
git worktree add ../fp-05604765 05604765
(cd ../fp-05604765 && nice -n 19 cargo build -j2)
python3 -I scripts/clean-messy/published-runs data/clean-vs-messy --fp ../fp-05604765/target/debug/fp
```

The script reads the package's CSVs and diffs and prints every figure above (per task and
variant, the diff split into package and tests files with per-path run counts, the new package
function counts, overall, both standard errors, the group averages, the small app and first try)
and runs fp statically on the two large variants, printing clone and repeated-rule measures when
the binary reports them. The static figures in this note came from a debug build of `05604765`;
static counts do not depend on build type.
