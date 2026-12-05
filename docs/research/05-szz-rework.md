# Rework as an outcome for footprint: SZZ, fix commits, and a probe on wicket

*Research note for fp-sjo and fp-jek, 2026-12-05. Scripts and raw output: local scratch.*

The literature was read through two research subagents that fetched every page cited here.
Each source is marked **full** (text read), **abstract** (abstract or summary only), or
**cited** (seen second-hand). Every number comes from a fetched page. Numbers about wicket come
from the probe scripts in this directory.

## Summary

- **SZZ is cheap and noisy, and it is cheap enough to run on all of wicket.**
  - The developer-informed oracle (Rosa et al. 2021) puts plain blame-based SZZ (B-SZZ) at
    recall 0.69 and precision 0.39.
  - Keeping only the most recent candidate per fix (R-SZZ) gives precision 0.66, and 0.73 with
    a date filter.
  - The biggest error in the literature is not on the blame side. It is the "fix" label itself:
    27–43% of linked "bug" issues are not bugs (Herzig 2013; Herbold 2022).
- **On wicket, the fix label is good and keyword fallback is poor.**
  - 1,794 of 1,799 non-merge commits carry a conventional prefix, and 1,740 use the standard
    type whitelist. (The "66%" figure counts the 815 merges.) 473 commits are `fix`.
  - Keywords in the subject, with the prefix removed, find only 30 of the 473 (6%).
  - Keywords in subject plus body find 128 of the 473 (27%). They also fire on 161 non-fix
    commits, which is 44% precision.
  - Of the `fix` commits that reference a Beads issue, 72 of 107 (67%) reference a `bug` issue.
- **Running blame-based SZZ over all 473 wicket fix commits takes 55 seconds.**
  - 342 fixes blame at least one production code line (test files and inline Rust test
    modules excluded), from 413 distinct inducing commits: 789 distinct (inducing commit,
    production file) pairs.
  - The median time from inducing commit to fix is 50 h. Within one merge it is 0.95 h;
    otherwise 81 h. The R-SZZ pick has a median of 3.8 h.
  - In a seeded random sample of 24 pairs judged by hand: 8 are clearly the inducing change,
    6 are plausible, and 10 are noise. That is about 33–58% precision, consistent with B-SZZ in
    the literature.
  - The dominant noise is fix commits that also extend behaviour. They change a signature or a
    call site, and blame then points at whoever last wrote that line.
- **Rework rate is a usable outcome, with a large enough sample.**
  - 3,517 (commit, production file modified) changes are old enough for a 7-day window.
    11.6% of them are blamed by a fix within 7 days.
  - That covers 374 production files, 170 of which changed 5 or more times.
  - Noise for a Spearman correlation is about ±0.15 per file at n=170, and about ±0.06 per
    change at roughly 1,050 commits (still clustered by commit).
  - Microforge (5 fix commits) and footprint (2) give essentially no sample.
- **Recommendation.** Implement B-SZZ with the cheap filters in fp:
  - ignore whitespace and comment/blank lines, and production code only;
  - follow renames and copies (`-M -C`); skip merges and huge commits;
  - cap the candidates per fix;
  - keep R-SZZ as a column.
  - Store the result as JSON lines in the same way `fp mine git` does.
  - Join at the inducing commit's parent, reusing `fp mine join`. Add a fixed follow-up window
    and a "same landing" flag.
  - Then test the metrics against rework beyond size, as `fp mine report` already does for
    spread.

## SZZ and variants

**The original algorithm.** Original SZZ (Śliwerski, Zimmermann, Zeller, MSR 2005; **full**)
works in two steps:

- link fix commits to Bugzilla reports;
- then, for the lines a fix deletes or changes, take the earlier change that last touched them
  *before the bug was reported*.

It linked 47% of fixed Eclipse bugs and 55% of fixed Mozilla bugs. Fix-inducing transactions
were about three times larger than others, which is the first warning about size confounding.

**Variants.** They differ in which lines they blame and which candidate they keep:

| Variant | Idea | Evidence |
|---|---|---|
| B-SZZ | `git blame` of deleted/changed lines at the fix's parent | Rosa: R 0.69, P 0.39, F1 0.50 |
| AG-SZZ (Kim et al., ASE 2006; **full**) | Annotation graph; ignore comment/blank and format changes; ignore outlier revisions | Comment/blank filter removes 14–20% of false positives (FP); format 18–25% of FP and 13–14% of false negatives (FN); outlier revisions 7–16% of FP. All automatic steps together remove 36–48% of FP. Rosa: R 0.60, P 0.45 |
| L-SZZ / R-SZZ (Davies et al., JSEP 2014; **abstract**) | Keep only the largest (L) or most recent (R) candidate | Rosa: L-SZZ P 0.52, R-SZZ R 0.57, P 0.66, F1 0.61 (best); 0.73 precision with the issue-date filter |
| MA-SZZ (da Costa et al., TSE 2017; **abstract**) | Skip meta-changes such as merges | Rosa: P 0.36, below B-SZZ. The paper shows that one change can be blamed for hundreds of bugs |
| RA-SZZ (Neto et al., SANER 2018; **full**); RA-SZZ* (2019; not fetched, numbers via Rosa) | Ignore refactoring lines (Java) | 6.5% of blamed lines and 19.9% of fix-removed lines are refactorings. 47.95% of RA-SZZ output still wrong in a manual sample. Rosa: RA-SZZ* F1 0.39 |
| V-SZZ (Bao et al., ICSE 2022; **full**) | For vulnerabilities, blame the *earliest* commit touching the lines | C/C++ F1 0.736 vs B-SZZ 0.617 |
| SZZ Unleashed (Borg et al. 2019; **abstract**) | Open Jira-based implementation | Rosa: P 0.09, because a few fixes blamed dozens of commits. Capping at 20 or 10 candidates gives 0.18 or 0.24 |
| OpenSZZ (**cited**), PyDriller's SZZ | Plain B-SZZ | Rosa: OpenSZZ F1 0.24; PyDriller R 0.67, P 0.39 |
| Neural SZZ (Tang et al., ASE 2023; **full**) | Rank deleted lines with a graph network, blame the top-k | F1 36–41% above the best baseline |
| LLM4SZZ (Tang et al., ISSTA 2025; **full**) | LLM picks the relevant lines and candidates | F1 0.48–0.66 across 4 datasets, vs 0.44–0.62 for the best baselines |
| AgentSZZ (Lyu et al., 2026; **abstract**), Simple-SZZ-Agent (Risse & Böhme, 2026; **abstract**) | Agents that search history beyond blame | Nearly a quarter of inducing commits can't be traced with blame. Linux kernel F1 0.81 vs 0.54 for SZZ |

"PySZZ" is the name usually given to Rosa et al.'s Python reimplementation of the variants,
released in their replication package. No separate paper was found.

**Evaluations.**

- **Rosa et al., ICSE 2021** (arXiv 2102.03300; **full**):
  - The oracle is 1,115 fixes whose developers described the inducing change.
  - Only 11% of real fixes cite an issue.
  - An issue-date filter adds 1–4 points of precision at no recall cost, and +7 for R-SZZ.
- **Herbold et al., EMSE 2022** (**full**):
  - A median 42.3% of linked bug issues are not bugs.
  - Only about half of SZZ's bug-fixing commits are bug fixes.
  - Plain SZZ's inducing step has 92.7% false positives relative to correct inducing commits.
    Ignoring tests, docs, whitespace and refactorings lowers that from 86.3% to 69.8%.
- **Cited by Herbold from Mills et al. 2018:** about 64% of file changes in fix commits are not
  part of the fix. Of those, 46.6% are pure additions, 30.9% test code, 8.7% refactorings and
  8.5% comments.
- **Rodríguez-Pérez et al., EMSE 2020** (**full**): 9–21% of bugs have no inducing change in
  the repository at all.
- **Lyu et al.** (arXiv 2308.05060; **abstract**): 17.5% of Linux fixes add lines only, so
  there is nothing to blame.
- **Fan et al., TSE 2019** (**abstract**): label noise from B-SZZ hardly changes just-in-time
  (JIT) prediction scores; AG-SZZ noise costs 1–5%.

**Which filters matter, in order of evidence:**

1. Whether the "fix" is a fix: label noise of 27–43% outweighs any blame filter.
2. One candidate per fix (R-SZZ), or a cap on candidates. This is the largest measured
   precision gain, and outlier fixes are what wrecked SZZ Unleashed.
3. Cosmetic lines (whitespace, formatting, comments): 14–25% of FP each (Kim).
4. Outlier commits (huge fixes or inducing commits): 7–16% of FP.
5. Test and doc files on the fix side (the Mills breakdown).
6. Tangled fix commits (up to 15% of fixes; Herzig & Zeller, MSR 2013; **full**).
7. Refactoring awareness, which has small or negative measured net gain outside Java.
8. Merge handling (MA-SZZ), with no precision gain measured.
9. Requiring an issue link. This costs most of the coverage (11% in Rosa) and biases towards
   low-severity bugs (Bird 2009).

## Finding fix commits

- **Keywords.** Mockus & Votta (ICSM 2000; **full**) classify a change as corrective by the
  words fix, bug, error, fixup and fail.
  - The classifier agreed with developers "more than 61%" of the time (kappa > 0.5).
  - A 2026 replication (Khosravani & Mockus; **full**) got precision 0.91 and recall 0.82 on
    288 commits.
  - Kamei et al. 2013 used keywords too.
- **Classifiers.** Diff-aware classification (Levin & Yehudai 2017; **abstract**) reaches 76%
  accuracy (kappa 0.63) on maintenance activities. LLM classifiers reach kappa about 0.7, which is the
  level humans reach with each other, against 0.38 for keywords on fine-grained intent
  (Rahman et al. 2026; **abstract**).
- **Issue links are biased** (Bird et al., FSE 2009; **full**):
  - linked shares of fixed bugs ranged from about 8% to 55% by project;
  - in Apache, 63% of minor bugs were linked but 15% of blockers.
- **Tracker labels are themselves wrong in about a third of cases** (Herzig 2013).

**Wicket** (`types.py`, `beads_xcheck.py`). Wicket's history is agent-written to one
convention, and its subjects describe the behaviour after the fix rather than saying "fix".
This is why keywords fail here:

| Label source | Fix commits found | Notes |
|---|---|---|
| Conventional type `fix` | 473 of 1,799 non-merge | Whitelist feat/fix/docs/test/refactor/ci/perf/style/build/chore/revert covers 1,740; 54 more use repo-specific types (`verify`, `wip`, `deploy`…) |
| Keywords, subject without prefix | 30 of the 473 | Plus 38 hits on non-fix commits |
| Keywords, subject + body | 128 of the 473 | Plus 161 hits on non-fix commits: precision about 44% against the type |
| Beads issue type `bug` | 72 of the 107 `fix` commits that reference an issue | 24 non-`fix` commits also reference a `bug` issue, mostly tests and docs for it |

- **Microforge:**
  - 44 of 201 commits (22%) carry a whitelisted type, and 5 are `fix`.
  - Most of the rest begin with a component name (`mf …`, `spawn …`, `ci-vm: …`), which a
    naive prefix regex would mistake for a type.
  - Keywords find 8 commits by subject.
- **Footprint:** 2 `fix` of 38.

**Mixed message styles.** For a repository like microforge:

1. Take the type when it is on the whitelist. Treat `component:` prefixes as untyped.
2. Otherwise apply Mockus–Votta keywords to the subject, then to the body.
3. Store the label's source (`type`, `keyword`, `issue`) with each commit, so reports can be run
   on the type-labelled subset only.
4. Measure the keyword precision once per repository on a hand-labelled sample. On wicket the
   type is the oracle.
5. For an issue-tracker cross-check, a referenced Beads issue of type `bug` is a third, sparse
   label (107 of 473 `fix` commits cite a Beads id; 350, or 74%, cite a Beads id or a `#NNN` issue number, which `refs` should capture too).

## What rework correlates with

- **Kamei et al., TSE 2013** (11 projects; **full**) is the canonical JIT study.
  - Fix-inducing changes are predicted from 14 change metrics: diffusion (NS, ND, NF,
    entropy), size (LA, LD, LT), purpose (FIX), history (NDEV, AGE, NUC) and experience (EXP,
    REXP, SEXP).
  - After dropping correlated metrics (LA/LD replaced by relative churn), the strongest
    risk-increasing factors were the number of files touched, relative churn and whether the
    change is itself a fix. More recently changed files were riskier.
  - Accuracy was 68% and recall 64%. With 20% of the inspection effort, 35% of inducing
    changes are found.
- **Zeng et al., ISSTA 2021** (310k changes; **full**): a logistic regression on lines added
  alone (AUC 0.724) matched all 14 Kamei features (0.721) and beat DeepJIT (0.707). Change
  size dominates, and code metrics are mostly size.
- **Concept drift** (McIntosh & Kamei, TSE 2018; **abstract**): models degrade after about a
  year, and the weights of size and experience move.
- **Verification latency** (Cabral et al., ICSE 2019; **full**): labels arrive late, and the
  median latency in 8 of 10 projects is about 90 days. Recent changes look clean only because
  they haven't been fixed yet.
- **Label noise:** see Herbold and Fan above.
- **File-level process metrics** beat code metrics in defect prediction (summarised in
  footprint's `docs/research/01-agent-cost-of-code.md`: Rahman & Devanbu 2013, Majumder 2020,
  Moser 2008). Code metrics' validity is largely predictable from their correlation with size
  (Gil & Lalouche 2017).
  - Ownership (Bird et al. 2011, "Don't touch my code"; **abstract**) and change entropy
    (Hassan 2009; not fetched) are the other replicated non-size signals.
  - Neither applies well to a single-author agent repository: every commit is by one address.
- **Effect sizes beyond size.** None of the fetched papers reports a partial correlation of a
  code metric with fix-inducing changes after controlling for size. The only effect size found
  was an odds ratio of 2.09 for NS (number of subsystems) in Kamei's Bugzilla model. The
  size-alone result of Zeng et al. suggests little is left after size, but that is an inference,
  not a measured figure.

**Pitfalls for fp:**

- **Size confounding.** Larger changes and larger files are blamed more, simply because they
  have more lines to blame. Control for the change's lines and the file's SLOC, as
  `fp mine report` does.
- **Time leakage.** Metrics must come from the inducing commit's parent, and history features
  only from before it. Any evaluation that trains a predictor must split by time.
- **Right-censoring.** Use a fixed window and drop changes younger than it.
- **Label noise.** Report results on R-SZZ labels and on B-SZZ labels. A metric whose
  correlation only shows under the noisier labels is suspect.
- **Fix-on-fix.** Fixes are themselves risky (Kamei's FIX). On wicket, 26% of blamed pairs
  have a `fix` as the inducing commit. Control for change type (fp-jek).
- **Clustering.** Rows of one commit, and files of one repository, aren't independent.

## Fit for fp

**Why rework fits fp's purpose.** fp wants evidence about what makes changes expensive for
agents.

- A later fix of the same lines is a second change to the same code: more turns, more reads,
  another review. Rework is therefore "tokens spent again", measured from git alone, over
  thousands of changes rather than the 45 tasks in agent sessions.
- It is also the outcome the human defect literature studied, so the priors in `01-…` carry
  over.

**The outcomes to compute, per (commit, file) change and per file:**

- **`reworked_within_W`.** The change's lines in that file are blamed by a fix within W days.
  W = 7 on wicket, where 76.7% of the pairs that can be joined fall within 7 days.
- **Rework rate per file.** Of a file's changes old enough for the window, the share reworked.
- **Time to fix,** with censoring.
- **Same-landing rework.**
  - Inducing commit and fix enter the main line through the same merge. That is rework inside
    one branch or task, typically an agent's own follow-up or a reviewer-requested fix.
  - Median 0.95 h on wicket, against 81 h otherwise. The flag is a lower bound: 465 of the 1,799
    non-merge commits sit directly on the first-parent line (fast-forwarded or rebased in by the
    merge queue), and each of those counts as its own landing. Branch identity needs the forge's
    merge records, or the agent task from fp's hook database.
  - Keep them as separate outcomes. Same-landing rework is the closest git proxy for an
    agent's revisits.
- **Per kind of change.** The rework rate by the inducing commit's type. Across wicket's
  1,839 blamed pairs, `feat` dominates (57%), then `fix` (26%) and `refactor` (6%). Normalise by how many changes of each type there are.

**Agent-authored commits.**

- On wicket this comparison is not testable from git alone.
- The only author addresses are one human's address (1,693 commits) and `wicket-bot` (104,
  ordinary feature, fix and refactor work).
- No trailers mark agent commits, and the agents commit under the human's identity.
- fp's bot filter (`looks_like_bot`, `-bot` suffix) would drop the `wicket-bot` commits as
  bots; they are agent work and should be kept.
- The way to tell agent from human is fp's own hook database, which records the commit at task
  start and the files each task changed. Joining SZZ pairs to tasks would give "this task's
  change was reworked".
- The literature on agent pull requests is conflicted. Takerngsaksiri et al. 2026
  (**abstract**) report 1.62× the odds of a follow-up fix. Mazloomzadeh et al. 2026
  (**full**) find negligible SZZ differences. Rahman et al. 2026 (**abstract**) find that
  clustered errors erase most differences.

**Testing fp metrics against rework beyond size.** Do it the way `fp mine report` tests spread:

- Use Spearman correlation, raw and partial, controlling for the change's lines and the file's
  SLOC. Add the change type (fp-jek) as a further control, using one-hot indicators in the
  partial regression.
- Run it per change (rows = (commit, file modified)) and per file (rows = files with ≥5 mature
  changes; outcome = rework rate).
- **Sample sizes:**

  | Repository | Mature changes | Commits | Files with ≥5 changes | Noise band |
  |---|---|---|---|---|
  | wicket | 3,517 | about 1,050 | 170 | ±0.06 per change, ±0.15 per file |
  | microforge | 5 fixes | | | no test |
  | footprint | 2 fixes | | | no test |

  Clustering widens the per-change band; read n as an upper bound, as `report.rs` already says.
- The base rate (14% positive) is high enough for rank correlation and logistic models.
- A single repository repeats the cross-project instability warning of `01-…`. To get
  replication, run fp on public repositories that use conventional commits.

## Feasibility probe on wicket

**Setup.**

- **Scripts:** `szz_probe.py` (blame-based SZZ), `analyse.py` (summary), `inspect_pair.py`
  (hand inspection), `types.py`, `beads_xcheck.py`.
- **Inputs:** the wicket clone at its HEAD of 2026-12-05, and `wk-issues.json` (a `bd list`
  export of wicket's Beads issues, used only for issue types).
- **Raw output:** `wicket-all.jsonl` (one `fix` record per fix and one `pair` record per
  (fix, inducing, path)), and `wicket-all-inspect.jsonl` (a seed-7 draw from the current run; the 24 pairs judged by hand were drawn the same way from the first run, before the test filters, and are not in this file).
- **Method:**
  - Every non-merge commit with conventional type `fix` (473) is diffed against its parent with
    `git diff -w -M -C --unified=0`.
  - Each deleted or changed line is blamed at the parent with `git blame -w -M -C`.
  - Blank lines, comment-only lines and lines in doc files are dropped.
  - Each candidate is classified as production code (a language fp reads, outside test paths),
    test, or other.
- **History:** 2026-11-08 to 2026-12-05 (27 days), 1,799 non-merge commits and 815 merges.

**Counts.** The whole run takes about a minute.

| Measure | Count |
|---|---|
| Fix commits | 473 |
| ... with no deleted lines (add-only, the "ghost" recall gap) | 20 |
| ... with no candidate at all after filters | 60 |
| ... with a production-code candidate | 342 |
| Deleted lines dropped as inline Rust test code (`#[cfg(test)]` onward) | 1,810 |
| Candidates per fix (where any) | median 2, mean 2.9, max 32; 8 fixes have more than 10 |
| (fix, inducing, path) triples | 1,530: 1,204 production, 95 test, 231 other (shell, TOML, Lean, TLA+…) |
| Distinct inducing commits (production) | 413 |
| Distinct (inducing, production file) pairs | 789 |
| ... whose file the inducing commit *added* | 185 (23%); `fp mine join` has no row for these today |
| ... that join today (file modified, inducing commit ≤50 files, not bot) | 581 |
| Production triples from `wicket-bot` commits / from inducing commits over 50 files | 44 / 63 |
| Blamed commit outside `git log --no-merges` | 21 (boundary or merge) |
| Inducing commit's type, over all 1,530 triples | feat 57%, fix 26%, refactor 6%, test 6% |

**Timing** (production triples):

| Measure | Value |
|---|---|
| Time to fix, all triples | p25 2.3 h, median 50 h, p75 174 h, p90 325 h |
| Same landing (232 triples; a lower bound, see below) | median 0.95 h |
| Other (972 triples) | median 81 h |
| R-SZZ (most recent candidate per fix, 342 fixes) | median 3.8 h |

The p90 of 13.5 days is half the repository's age, so rework is heavily right-censored.

**Base rate.** 4,336 (commit, production file modified) changes, from non-bot commits of at
most 50 files; 3,517 of them are older than 7 days.

- 409 of those 3,517 (11.6%) were blamed by a fix within 7 days.
- Over all time, 581 of 4,336 (13.4%) were blamed.
- 374 production files are among the mature changes, 170 of them with 5 or more changes.

**Hand inspection.**

- **Sample:** 24 production triples drawn at random (seed 7) from the first full run, before
  test files and inline test modules were excluded. One of the 24, a `tests.rs` file, would now
  be excluded.
- **Method:** one rater (this note's author), reading the commit subjects and the fix's deleted
  lines that blame to the inducing commit, across all files of that (fix, inducing) pair, judged
  against the fix's stated intent. Not a developer oracle.
- **Results:**
  - **True inducing: 8.** The fix rewrites a condition, an order or a bound that the inducing
    commit wrote. 5 of these 8 are fix-on-fix, 4 of them within a day (for example `b6aeb33589` →
    `04938007c0`, 1 h apart), and 3 are same-landing.
  - **Plausible: 6.** The lines are in the area the fix is about, but the true origin may be
    older, because blame finds the last toucher.
  - **Noise: 10.**
    - 8 are fix commits that also extend behaviour: a new parameter, enum variant, CLI argument
      or scenario-list entry. Blame then points at whoever last wrote the signature or call
      site. One is a call changed to support a new option, last touched a minute earlier by an
      unrelated fix.
    - 1 is a mechanical cross-cutting replacement in the fix: print macros replaced everywhere.
    - 1 is a test request line.
- **Precision:** about 33% strict and 58% lenient. This is consistent with B-SZZ's 0.39 in
  Rosa et al., not a measurement of it.
- **What to filter next:**
  - Signature and call-site lines on the fix side, which is exactly what fine-grained or LLM
    variants target.
  - A per-fix candidate cap.
  - R-SZZ as an alternative label.

**Recall gap.**

- The 20 add-only fixes, which add a guard or a missing call, can't be blamed by any
  line-based SZZ.
- The 4 add-only fixes in the 50-fix pilot added a test configuration line, a check plus tests,
  a CI script line, and a hardening step. Their inducing change is an omission, so blame has no
  line to point at.

**Same-landing check.** `same_landing` means both commits entered the first-parent line
through the same mainline commit. Three of the sampled same-landing pairs were two commits of
one issue minutes apart, and one paired two different issues landed in one batch. 465 of the
1,799 non-merge commits are themselves on the first-parent line (fast-forwarded or rebased
in), and each counts as its own landing. So the flag means "same merge", not "same task", and
it undercounts within-branch rework.

## Proposed design

**Commands and data flow.** These extend fp's existing miners, with JSON lines first and the
database later:

1. **`fp mine git` gains the message label (fp-jek).** It gets the subject via
   `%s`, and the body only for keyword fallback. It stores:

   ```
   "type": "fix", "scope": "egress", "breaking": false,
   "label_source": "type" | "keyword" | "none",
   "refs": ["wk-abc12"]
   ```

   Message text is not stored. Repository-specific types (`verify`) are kept as-is with
   `label_source: type`. `component:` prefixes count as untyped. The bot filter becomes
   configurable (`--keep-author wicket-bot`).
2. **`fp mine szz REPO [--window 7d] [--max-candidates 10] > szz.jsonl`.**
   - For each commit labelled fix that stands for one change (not a merge, ≤ max_files), diff
     it against its parent with `-w -M -C -U0`.
   - Drop deleted lines that are blank, comment-only (using the tree-sitter grammars fp already
     has through `big_code_analysis`, so that `///` and `#` are handled by language), or in docs, tests, lockfiles or
     generated files (the existing `GENERATED` and `LOCKFILES` lists), and lines inside inline
     test items (`#[cfg(test)]`, which `testcode.rs` already finds): on wicket these were 1,810
     deleted lines, more than any other filter removed.
   - Blame the remaining lines at the parent with `git blame -w -M -C --line-porcelain`, in
     batched `-L` ranges.
   - Write one record per fix and one per (fix, inducing, path), where path is the path *in the
     inducing commit* as blame reports it:

     ```
     {"kind":"fix","commit":…,"deleted_lines":…,"candidates":…,"label_source":…}
     {"kind":"induced","fix":…,"inducing":…,"path":…,"lines":…,"hours":…,
      "same_landing":…,"most_recent":true|false,"inducing_type":…}
     ```

   - Mark, without dropping, fixes over `--max-candidates` (`"skipped":"too many candidates"`)
     and inducing commits that are merges, bots or sweeping.
3. **`fp mine join --outcome rework REPO --szz szz.jsonl`** reuses `join.rs`.
   - The eligible changes are the same as today (modified code files of eligible commits,
     metrics at the commit's parent).
   - Each row adds `reworked` (blamed within the window), `reworked_r` (by R-SZZ only),
     `rework_lines`, `same_landing`, `hours_to_fix`, the change's `type`, and `mature` (older
     than the window).
   - The join is already at the inducing commit's parent, because the inducing commit *is* the
     sampled change. No new measurement code is needed, only the outcome columns.
   - Files the commit added get a row flagged `added: true`, with metrics from the commit
     itself rather than its parent. They are reported separately, because 23% of the distinct blamed (inducing, production file) pairs on wicket are of
     this kind.
   - `--sample` should default to all mature commits for this outcome. At about 1,050 parent
     exports, wicket is affordable.
4. **`fp mine report` gains a second outcome column set.**
   - Each metric is shown against `reworked`: raw, beyond the change's lines, and beyond those
     and the file's SLOC, plus the same with type controls.
   - Per-file aggregation: rework rate over files with ≥5 mature changes.
   - The R-SZZ label is a robustness row.
5. **Overview.** Only once a metric earns it, `history` findings can say "changes to this file
   are reworked N× the repository's rate". The per-file rework rate itself is an honest history
   signal even without static metrics. It belongs beside `changes` and `co_changed` in
   `history.rs`, and is computed from szz records, keeping only mature changes.
6. **Storage.**
   - Start with JSON lines, exactly like `fp mine git` and `fp mine join`.
   - Add an `szz` table to fp's SQLite database only when the overview needs rework at
     run time.
   - The table would hold (repo, fix, inducing, path, lines, hours, same_landing, label) and be
     keyed by HEAD so it can be refreshed incrementally: only fixes newer than the last run need
     blame.
   - Agent tasks in the database can then be joined on commit to get "task reworked".

**Filters, in implementation order:**

1. Whitespace (`-w`) and renames and copies (`-M -C`).
2. Blank and comment lines, by language.
3. Docs, tests and generated files on the fix side.
4. Skip merges and commits over max_files on both sides.
5. Cap candidates per fix, plus the R-SZZ column.
6. Fixed window and maturity.
7. Same-landing flag.
8. *Later:* a fix-side "signature and call site only" heuristic. Drop deleted lines whose
   replacement differs only by added arguments or fields. This targets the largest noise class
   found here.
9. *Later still:* an LLM line-ranking pass in the spirit of LLM4SZZ, as an optional labeller
   evaluated on a hand-labelled wicket sample.
10. Refactoring-awareness and MA-SZZ have no measured gain and are not worth the cost.

**Acceptance tests.** These are fixtures built with `git` in a temporary repository by a new
test helper (`a_real_history` in `git.rs` only reads fp's own history):

- **Basic chain.** Commit A adds `f.rs` with a function. B (`feat:`) modifies line 3. C
  (`fix:`) changes line 3. Expect one induced record (C → B, `f.rs`, lines 1), not A.
- **Whitespace.** B' reindents line 3 only, between B and C. Expect C → B, not B', because of
  `-w`.
- **Comment only.** C also deletes a `// note` line written by A. Expect no record for A.
- **Rename.** B renames `f.rs` → `g.rs` and edits it, then C fixes `g.rs`. Expect the path
  reported as in the inducing commit, and the join row present.
- **Move or copy.** A block moved from `a.rs` to `b.rs` by M, then fixed. Expect blame to
  follow it to the original author with `-C`.
- **Merge.** The fix lands through a merge, and the merge itself is not a candidate. Expect
  `same_landing` true when B and C are on one branch merged together, and false when B was on
  main first.
- **Add-only fix.** The fix only adds lines. Expect a `fix` record with `candidates: 0` and no
  induced records.
- **Candidate cap.** A fix that rewrites lines from 12 commits gets
  `skipped: "too many candidates"` at cap 10, with records kept but flagged.
- **Window.** An inducing commit fixed after W+1 days gives `reworked=false`. A change younger
  than W gives `mature=false`.
- **Labels (fp-jek).** Subjects `fix(x): …`, `fix!: …`, `Fix crash …`, `mf: …` and `ci-vm: …`
  map to type fix, fix (breaking), keyword fix, untyped and untyped respectively. Synthetic
  subjects only.
- **Regression on wicket.** Running against a pinned wicket commit reproduces the probe's
  counts within a tolerance (473 fixes; 342 with production candidates). This is a smoke test,
  not a unit test.

## Risks

- **Precision is about 0.4.** With a 14% base rate, many positives are wrong, which attenuates
  any correlation. Report the R-SZZ label alongside, and treat a metric as supported only if
  it shows under both.
- **Fixes that extend behaviour are common in agent-written history.** On wicket a `fix:`
  commit often adds a flag or a parameter as part of the fix. That inflates blame on signatures,
  and so may favour files with wide interfaces: a spurious link to coupling metrics.
- **One repository, 27 days, one development style.** Right-censoring is severe. Long-latency
  bugs are invisible: Cabral's median latency is about 90 days, against wicket's whole history
  of 27. Results may not transfer. Replicate on public conventional-commit repositories before
  writing findings.
- **Rework is not agent cost.** A blamed line costs a second change, but the size of that
  change and the reading it needed are not measured by SZZ. Weight by the fix's size, or join to
  agent tasks in the hook database, to get to tokens.
- **Omission bugs (add-only fixes) are invisible.** They probably correlate with missing tests
  or guards, the very things fp would like to flag.
- **Same-landing conflates batches with branches, and misses fast-forwarded branches.**
- **The bot filter currently drops real agent work** (`wicket-bot`).
- **Metrics for 23% of the distinct (inducing, file) pairs are missing,** because the file was new. If newly added
  files are reworked more, a join that keeps only modified files biases the rate down.

## Sources

**SZZ and evaluations**
- Śliwerski, Zimmermann, Zeller. When do changes induce fixes? MSR 2005. https://thomas-zimmermann.com/publications/files/sliwerski-msr-2005.pdf, doi:10.1145/1082983.1083147 (full)
- Kim, Zimmermann, Pan, Whitehead. Automatic identification of bug-introducing changes. ASE 2006. https://thomas-zimmermann.com/publications/files/kim-ase-2006.pdf, doi:10.1109/ASE.2006.23 (full)
- Davies, Roper, Wood. Comparing text-based and dependence-based approaches for determining the origins of bugs. JSEP 2014. https://strathprints.strath.ac.uk/45285/, doi:10.1002/smr.1619 (abstract and part of text)
- da Costa et al. A framework for evaluating the results of the SZZ approach. TSE 2017. doi:10.1109/TSE.2016.2616306 (abstract)
- Neto, da Costa, Kulesza. The impact of refactoring changes on the SZZ algorithm. SANER 2018. https://danielcalencar.github.io/papers/Edmilson_SANER18.pdf (full)
- Bao, Xia, Hassan, Yang. V-SZZ. ICSE 2022. https://baolingfeng.github.io/papers/ICSE2022VSZZ.pdf, doi:10.1145/3510003.3510113 (full)
- Borg et al. SZZ Unleashed. MaLTeSQuE 2019. https://arxiv.org/abs/1903.01742, doi:10.1145/3340482.3342742 (abstract)
- Rosa et al. Evaluating SZZ implementations through a developer-informed oracle. ICSE 2021. https://arxiv.org/abs/2102.03300 (full)
- Herbold et al. Problems with SZZ and features. EMSE 2022. https://arxiv.org/abs/1911.08938, doi:10.1007/s10664-021-10092-4 (full)
- Rodríguez-Pérez, Robles, González-Barahona. Reproducibility and credibility … SZZ. IST 2018. doi:10.1016/j.infsof.2018.03.009 (abstract; cited via Herbold)
- Rodríguez-Pérez et al. How bugs are born. EMSE 2020. https://azaidman.github.io/publications/rodriguezEMSE2019.pdf, doi:10.1007/s10664-019-09781-y (full)
- Fan et al. The impact of mislabeled changes by SZZ on just-in-time defect prediction. TSE 2019. doi:10.1109/TSE.2019.2929761 (abstract)
- Herzig, Just, Zeller. It's not a bug, it's a feature. ICSE 2013. https://www.st.cs.uni-saarland.de/publications/files/herzig-icse-2013.pdf, doi:10.1109/ICSE.2013.6606585 (full)
- Herzig, Zeller. The impact of tangled code changes. MSR 2013. https://www.st.cs.uni-saarland.de/publications/files/herzig-msr-2013.pdf (full)
- Kawrykow, Robillard. Non-essential changes in version histories. ICSE 2011. https://www.cs.mcgill.ca/~martin/papers/icse2011.pdf, doi:10.1145/1985793.1985842 (full)
- Mills et al. 2018, on file changes in fix commits (cited via Herbold)
- Tang et al. Neural SZZ. ASE 2023. https://baolingfeng.github.io/papers/ASE2023.pdf, doi:10.1109/ASE56229.2023.00037 (full)
- Tang et al. LLM4SZZ. ISSTA 2025. https://arxiv.org/abs/2504.01404 (full, results tables)
- Lyu et al. AgentSZZ. 2026. https://arxiv.org/abs/2604.02665 (abstract)
- Risse, Böhme. Simple-SZZ-Agent. ASE 2026. https://arxiv.org/abs/2603.29378 (abstract)
- Lyu et al. SZZ on the Linux kernel. TSE. https://arxiv.org/abs/2308.05060 (abstract)

**Fix identification**
- Mockus, Votta. Identifying reasons for software changes using historic databases. ICSM 2000. https://mockus.us/papers/class, doi:10.1109/ICSM.2000.883028 (full)
- Levin, Yehudai. Boosting automatic commit classification into maintenance activities by utilizing source code changes. PROMISE 2017. https://arxiv.org/abs/1711.05340, doi:10.1145/3127005.3127016 (abstract)
- Bird et al. Fair and balanced? Bias in bug-fix datasets. ESEC/FSE 2009. https://www.cs.ucdavis.edu/~filkov/papers/biasbusters.pdf, doi:10.1145/1595696.1595716 (full)
- Bachmann et al. The missing links. FSE 2010. doi:10.1145/1882291.1882308 (abstract)
- Quadir, Al Hasan, Tawhid. LLM commit classification. 2026. https://arxiv.org/abs/2605.02033 (abstract)

**JIT defect prediction**
- Kamei et al. A large-scale empirical study of just-in-time quality assurance. TSE 2013. doi:10.1109/TSE.2012.70 (full)
- Zeng et al. Deep just-in-time defect prediction: how far are we? ISSTA 2021. https://zhangyuqun.github.io/publications/issta2021.pdf, doi:10.1145/3460319.3464819 (full)
- McIntosh, Kamei. Are fix-inducing changes a moving target? TSE 2018. https://rebels.cs.uwaterloo.ca/journalpaper/2017/04/04/are-fix-inducing-changes-a-moving-target.html (abstract)
- Fu, Menzies. Revisiting unsupervised learning for defect prediction. FSE 2017. https://arxiv.org/abs/1703.00132, doi:10.1145/3106237.3106257 (abstract); Yang et al. FSE 2016, doi:10.1145/2950290.2950353 (cited)
- Cabral et al. Class imbalance evolution and verification latency in JIT defect prediction. ICSE 2019. https://minkull.github.io/publications/CabralICSE2019.pdf, doi:10.1109/ICSE.2019.00076 (full)
- Bird et al. Don't touch my code! ESEC/FSE 2011 (abstract)
- Gil & Lalouche 2017; Rahman & Devanbu 2013; Majumder et al. 2020; Moser et al. 2008, as summarised in footprint `docs/research/01-agent-cost-of-code.md` (cited)

**Agent- and AI-authored code**
- GitClear (Harding, Kloster). Coding on Copilot. 2024. https://gwern.net/doc/ai/nn/transformer/gpt/codex/2024-harding.pdf (full; vendor report)
- Takerngsaksiri et al. 2026. https://arxiv.org/abs/2609.26847 (abstract)
- Xia, Miller 2026. https://arxiv.org/abs/2607.09902 (abstract)
- Rahman, Begoug, Shihab 2026. https://arxiv.org/abs/2601.16809 and https://arxiv.org/abs/2611.21784 (abstract)
- Mazloomzadeh, Morovati, Khomh 2026. https://arxiv.org/abs/2607.21832 (full)
- Khosravani, Mockus 2026. https://arxiv.org/abs/2606.24429 (full, quality section)
