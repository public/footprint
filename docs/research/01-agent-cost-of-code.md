> **Status: inspiration and future research direction, not a plan.** Alex's research notes,
> kept here as written on 2026-12-05. They frame what footprint might measure later; nothing
> in them is committed work.

# Measuring code quality by what it costs coding agents

*Research notes for footprint, December 2026*

## Scope

These notes ask which properties of a codebase change **how much work a coding agent does** (tokens, reads, revisits) to make a change. Whether the agent eventually succeeds is a secondary question. The notes cover four areas:

- agent studies
- signals from language models and deep learning
- classic and graph-based metrics from the defect-prediction literature
- methodology

Each source is marked as read in full (**full**), checked only through its abstract or secondary summaries (**abstract**), or cited second-hand by another paper (**cited**).

---

## 1. Key takeaways

1. **For frontier agents, code quality changes cost, not success.**
   - The SonarSource minimal-pair study found no change in pass rate (91.3% vs 92.1%), but 7.1% fewer input tokens and 34% fewer revisits (re-reading a file the agent already edited) on cleaner code.
   - CodeScene/Lund found no significant effect of code quality on refactoring breakage for Sonnet 4.5 or Claude Code. Weaker models did show one.
2. **Size explains most of the signal.**
   - Classic complexity metrics (cyclomatic, Halstead, maintainability index) mostly lose their correlation with LLM performance once length is controlled.
   - In the human-defect literature, a metric's validity can largely be predicted from how strongly it correlates with size (Gil & Lalouche 2017).
3. **Size has several dimensions, and the useful version is the change's footprint ("closure").** This means the amount of code that must be read to locate, understand, edit and verify a typical change. Smaller units help only when they let the agent skip code: splitting a god switch into named helpers cut tokens by 35%, while extracting helpers around logic that stayed in place raised them by 8%.
4. **Names are the one clear factor that is not size.** In single-call LLM studies, making identifiers uninformative hurt more than removing comments or fixing static-analysis issues.
5. **Static graph metrics have not shown reliable value beyond simple code metrics.**
   - Network metrics beat complexity metrics in one Windows study, but showed no advantage when predicting future releases or across projects.
   - Coupling (CBO) is the OO metric whose link to defects is most consistently explained by size.
6. **Git history is the best-replicated signal that is not size.** Process metrics (churn, developers, co-change) beat code metrics from 3 projects up to 700. The gap is probably inflated by leakage, because labels and features come from the same history.
7. **Agent cost is very noisy.** The same task on the same code varies about 2.5× between runs. A design with 27 tasks × 10 runs probably has under 50% power to detect a 7% effect. Prefer more tasks over more runs, and always compare within the same task.
8. **The code is a smaller lever than the model.** Swapping the LLM moved SWE-bench success by 31–52 points; code cleanliness moved tokens by about 7%. Expect gains of single-digit to low-double-digit percent, not multiples.

---

## 2. Framing: the cost of a change

An agent's cost is dominated by **input tokens**, so cost is mostly reading. A change has four phases, and each has its own kind of "size".

| Phase | What gets read | Size dimension | Factors that are not size |
|---|---|---|---|
| **Locate** | Files opened before finding the edit site | Grep hits × size of the files they land in | Distinct, descriptive names |
| **Understand** | The unit plus its dependencies | Unit size + dependencies' *interface* size, or *body* size when the interface can't be trusted | Types, signatures, absence of hidden side effects |
| **Edit consistently** | Other places that must change too | Referrers × their size, *if the contract changes* | Duplication (copies are hidden referrers) |
| **Verify** | Edits re-read, callers and tests checked | Revisits | How clear module boundaries are |

The principle behind "breaking the code the right way" is Parnas (1972): decompose so that each likely change is confined to one module behind a stable interface. That is a design argument, not an empirical result, but it predicts both minimal-pair case studies.

### A candidate metric: change closure

For a unit *u*:

```
closure(u) = size(u)
           + Σ interface_size(d)   for dependencies d whose interface can be trusted
           + Σ body_size(d)        for dependencies d whose interface is opaque
           + P(contract change | u changes) × Σ size(r)   for referrers r
```

- **Opaque interface:** untyped or `Any`, generic names (`handle`, `process`, `utils`), side effects.
- **P(contract change):** estimated from git history, as the fraction of past changes to *u* that also touched its referrers.
- **Repo score:** closure averaged over units, weighted by how often each unit changes. Code that never changes costs nothing.

This folds file, function and class size, referent counts and referrer counts into one number measured in tokens, which can be compared directly with agent input tokens. It is falsifiable: if closure doesn't beat plain file size at predicting agent cost, the extra structure is not worth computing.

---

## 3. Evidence: agent and LLM studies

| Study | Design | Finding | Quality | Read |
|---|---|---|---|---|
| **Trivedi & Schmitt 2026, "Does code cleanliness affect coding agents?"** (SonarSource) | 6 minimal pairs (same behaviour, different SonarQube issue counts), 33 tasks, Claude Code + Sonnet 4.6, 660 runs | Pass rate −0.9 pp. Input tokens −7.1%, output −8.5%, revisits −34%. Multi-file tasks: tokens −10.7%, revisits −51%. Single-hotspot tasks: tokens about +2%. Per-task token change ranges from −47% to +44%; cleaner was cheaper on 16 of 27 tasks. | No significance tests or confidence intervals; runs more than 50% from the median were dropped (9.7%); authors chose the repos and wrote the tasks; one model; vendor authors. A comment-normalization ablation ruled out comments as the cause. | full |
| **Borg et al. 2026, "Code for machines, not just humans"** (CodeScene/Lund) | 5,000 Python competitive-programming files, 60–120 SLOC; LLM refactoring, success = tests still pass | Mid-size LLMs break healthy code 8.6–15.1 points less often (relative risk 0.69–0.85). Sonnet 4.5 and Claude Code: no significant difference (Claude breaks about 5% either way). File-level perplexity has negligible correlation with code health and size. Predictive AUC is about 0.55. | Sound statistics; toy code; prediction barely above chance; vendor authors. The "22–35% fewer tokens" headline does not appear in this paper. | full |
| **Xie et al. 2026, "Rethinking code complexity through the lens of LLMs"** (LM-CC, ICML) | Token entropy from a code LM splits code into units, which form a nesting tree; LM-CC = α·branching + (1−α)·depth | Claims partial correlation r = −0.80 to −0.97 with pass@1 after controlling for length; classic metrics are not significant. Rewriting to lower LM-CC: program repair 13.4% → 16.2% (58 programs). | Correlations are computed on about 10 binned groups, and the best significant result over 9–11 bin counts is reported. The rewrite asked an LLM to "improve readability", with no comparison condition. Single-function tasks only. Code: `github.com/xchen121/lm-cc`. | full |
| **Huang et al. 2026, "Beyond functional correctness"** | Static analysis of 65,663 LiveCodeBench solutions from 73 LLMs | Models differ in maintainability even at equal correctness. Correctness goes with longer, more complex code on LiveCodeBench but cleaner code on HumanEval. | Descriptive only; measures generated output, not codebase effects | full |
| **Mehtiyev et al. 2026, "Beyond resolution rates"** | 9,374 SWE-bench Verified runs, 19 agents | "Failed runs are longer" reverses when compared within the same task. Model swap changes success by 31–52 pp; framework swap by 4–19 pp. In 10 of 12 tasks no agent solved, the best agent patched the wrong layer. | Observational; 90 tests with no correction; one run per agent per task | full (subagent) |
| **Deng et al. 2025, SWE-Bench Pro** (Scale AI) | 1,865 multi-file tasks across 41 repos | Success drops sharply as the number of files changed rises (shown in a figure only). Success varies from under 10% to over 50% by repo, unexplained. | No statistical tests; some prose/table inconsistencies; vendor authors | full (subagent) |
| **"Needle in the Repo" 2026** | 21 small C++ repos with structural checks, 23 configurations | 13.3% of outcomes pass the tests but fail the structure check. Dependency-control tasks pass 4.3% of the time. | One run per case; 2–3 cases per dimension; string-matching checks | full (subagent) |
| **Le et al. 2025, "When names disappear"** | Minimal pairs differing only in identifier names | GPT-4o summarization accuracy 87.3% → 58.7% with uninformative names | Single LLM calls, not agents | cited |
| **Simoes & Venson 2025** | Java classes varied on comments, names and SonarQube issues | Renaming has the most impact; fixing SonarQube issues barely matters | Single LLM calls | cited |

### Signals from language models and deep learning

| Signal | Is it just size? | Validated against | Status |
|---|---|---|---|
| Line-level n-gram entropy (Ray et al. 2015) | No (average per token) | Location of human-written bugs: buggy lines are 0.8–1.8 bits more surprising, d = 0.26–0.56. As good as PMD/FindBugs at ranking lines to inspect. | Real but modest; pre-LLM; not tested on agents. Read in full by the subagent. |
| File-level LLM perplexity (Borg et al.) | No (ρ ≈ 0 with SLOC) | Refactoring breakage | Barely predictive; averaging over the file appears to wash out the local signal |
| LM-CC (entropy + nesting) | Claimed not | Single-function pass@1 | Promising idea, unreliable effect sizes |
| CodeBERT fine-tuned on human quality labels | Unclear | Human ratings | Learns human opinion from small datasets; not read in depth |

No one has validated a deep-learning code metric against agent cost on real repositories.

---

## 4. Evidence: classic and graph metrics (human defect outcomes)

| Study | Finding | Read |
|---|---|---|
| **El Emam et al. 2001** | "Strong size confounding effect" on Chidamber–Kemerer metrics; one C++ telecom framework (174 classes) | abstract |
| **Tahir et al. 2021, "Does class size matter?"** | Retested on 23 systems from 2 datasets with bootstrapped mediation analysis. Size has **no consistent** mediating effect for most OO metrics. **CBO is the exception** (its link to defects is mediated by size in 13 of 23 systems). Size moderates fan-out. Results vary by system. | full |
| **Gil & Lalouche 2017** | Across 26 metrics, a metric's validity is predictable from its correlation with size (R² up to 0.97). The method was disputed in 2022. | abstract |
| **Zimmermann & Nagappan 2008** | Windows Server 2003 binaries. Network metrics: recall 0.70 vs 0.60 for complexity metrics, precision about 0.70 for both. As regression, about 0.50 each and 0.60 combined. No size control, and some network measures are themselves size. | full |
| **Premraj & Herzig 2011** | Replication on JRuby, ArgoUML and Eclipse. Matches with random splits; **no advantage** for future-release or cross-project prediction (8 code metrics vs about 58 network metrics). | full |
| **Moser et al. 2008** | Eclipse: process metrics predict defects better than code metrics | abstract |
| **Rahman & Devanbu 2013** | 85 releases of 12 projects: process metrics beat code metrics; code metrics barely change between releases, so models keep flagging the same files | abstract |
| **Majumder et al. 2020** | 700 GitHub projects, 722k commits. Median recall 98% vs 44% and AUC 95% vs 54%, process vs product metrics. Feature-importance findings from small studies don't hold at scale. | full |
| **D'Ambros et al. 2009** | Co-change coupling correlates with defects better than CK metrics (3 systems) | abstract |

**Synthesis:**
- Metrics describing a unit's internals are mostly size.
- Static graph metrics add little that reliably generalizes.
- History metrics, including co-change, carry the most independent signal.
- All of this concerns human defects. None of it has been tested on agent cost.

---

## 5. Methodology lessons

### Confounds

- **Size:** control for it explicitly, with log(SLOC) as a covariate, residuals, or mediation analysis following Tahir. Avoid dividing by size (issues/KLOC, Ce/(Ca+Ce)), because ratio metrics can create spurious correlations.
- **Task difficulty:** compare within the same task (minimal pairs, or per-task fixed effects). Cross-task correlations mostly measure difficulty, as the reversal in Mehtiyev et al. shows.
- **Correlated metrics:** fan-out, N-hop reach and file size are likely to be highly correlated. Compute the correlation matrix on your own corpus and keep the metrics that stay independent.
- **Cross-project instability:** validate on several repos. Within-repo findings often fail across repos (Premraj; Majumder).

### Statistical power for cost outcomes

Simulation of a paired design. Assumptions: run-to-run noise SD 0.3 in log tokens (taken from the 2.5× max/min spread), true effect −7%, one-sided t-test at t < −2. Script: `power.py` (see appendix).

| Tasks × runs per side | Effect same for every task | Varies a bit by task (SD 0.15) | Varies a lot (SD 0.25) |
|---|---|---|---|
| 27 × 10 | 0.76 | 0.43 | 0.25 |
| 30 × 5 | 0.51 | 0.35 | 0.22 |
| 60 × 5 | 0.80 | 0.59 | 0.39 |
| 100 × 3 | 0.80 | 0.66 | 0.51 |
| 100 × 5 | 0.95 | 0.80 | 0.59 |

The minimal-pair study's spread of per-task effects implies task-to-task variation of about 0.15–0.2, so its −7.1% headline is under-powered. **Scale tasks, not runs.**

### Cost accounting

- Separate **cached from uncached** input tokens. Cached reads are about 10× cheaper, so revisits to files already in cache matter less for dollars than token counts suggest.
- Use log tokens or medians. Avoid ad-hoc outlier filters.
- Log behaviour as well as tokens: files read, revisits, turns before the first edit. These explain *why* cost moved.

---

## 6. Future directions

Ordered by cost against what each one tells you.

### Cheap (hours, no agent runs)

1. **Size-baseline audit of footprint's existing metrics.**
   - Compute every metric on 3–5 public repos, then report its correlation with SLOC and how much SLOC explains of it.
   - Drop or residualize anything with ρ > 0.9 against size.
   - Run Tahir-style mediation if defect or change data is available.
2. **Prototype closure(u)** for one language. Check its correlation with file size. Around 0.5–0.7 means it is measuring something different and is worth validating. Above 0.9 means it adds nothing.
3. **Co-change coupling from git.** For each file: how many files co-change with it, how many of those cross module boundaries, and P(referrers change | file changes). This is the best-replicated non-size signal, and it feeds closure directly.
4. **Grep precision.** For each defined name, the number of hits a search for it returns, and how many generic names there are. This measures the "locate" phase directly.

### Medium (days, no or few agent runs)

5. **Static navigation proxy.** From historical commits (message → files changed), simulate a scripted agent: grep the message terms, open the hits, follow imports until every changed file is reached, and count the tokens. This gives a deterministic, noise-free "tokens to reach the edit site" per change and per repo.
6. **Retrieval rank.** Embed commit messages and files with a code embedding model. Score the rank of the files that were actually changed. This is a learned version of the locate cost.
7. **Model-based signals that are not file averages:**
   - per-function maximum or 95th-percentile token entropy, or spikes per function;
   - entropy measured with the rest of the repo in context (how far code breaks the repo's own conventions);
   - identifier predictability: mask a name and recover it from the body, and the reverse.

   Each must beat a size-only baseline.

### Expensive (agent runs; the validation that matters)

8. **Validate the proxies against real agents.**
   - About 50 tasks: does the navigation proxy, closure or retrieval rank correlate with actual uncached input tokens within the same repo, after controlling for patch size?
   - Target ρ > 0.5. If it holds, the proxy replaces most future agent runs.
9. **Minimal pairs at scale.**
   - Reuse the SonarSource protocol, built on the open Harbor framework. The pairs may need to be requested from the authors.
   - Aim for about 100 tasks × 3–5 runs per side.
   - Score both sides with footprint and check whether the metric gap predicts the per-task cost gap.
10. **Natural experiments from refactoring commits.**
    - Find real refactoring commits in history.
    - Replay later tasks on the versions before and after the refactor.
    - This gives realistic minimal pairs without artificial degradation or cleanup.

### Longer horizon

11. **Transfer across models.** Do the effects hold across model families and harnesses, and do they shrink as models improve? CodeScene's results suggest stronger agents are less sensitive to code quality.
12. **Compounding.**
    - Do per-task savings accumulate over months of agent work?
    - Do agents degrade the metrics over time? SlopCodeBench found agent-maintained code grows to 2.3× the length of human baselines (cited, not read).
    - Track footprint's metrics over agent-authored commit histories.
13. **Feedback into agents.** Expose closure or co-change to the agent as a tool, for example "files likely to need changes with X". Measure whether that cuts revisits. This is a direct test of whether the metric captures what the agent is missing.

---

## 7. Open questions

- Does closure explain agent cost beyond plain file size? The answer decides whether graph structure is worth computing at all.
- How much of the cost effect is locate (names, search) versus understand and verify (structure)?
- What does it cost in dollars, not tokens, once caching is taken into account?
- Is the effect stable across languages? Most evidence is Python and Java.
- Do frontier agents become insensitive to code quality, so the window for these metrics is closing?

---

## References

Agent and LLM studies:
- Trivedi & Schmitt (2026). *Does code cleanliness affect coding agents? A controlled minimal-pair study.* [arXiv:2605.20049](https://arxiv.org/abs/2605.20049)
- Borg, Hagatulah, Tornhill, Söderberg (2026). *Code for machines, not just humans: quantifying AI-friendliness with code health metrics.* [arXiv:2601.02200](https://arxiv.org/abs/2601.02200). Replication package: [ai-friendliness-forge-2026](https://github.com/codescene-research/ai-friendliness-forge-2026)
- Xie, Gu, Shi, Shen (2026). *Rethinking code complexity through the lens of large language models.* ICML. [arXiv:2602.07882](https://arxiv.org/abs/2602.07882). Code: [xchen121/lm-cc](https://github.com/xchen121/lm-cc)
- Huang, Mahmud, Che, Yang (2026). *Beyond functional correctness: static code quality profiling of LLM-generated code.* [arXiv:2610.19167](https://arxiv.org/abs/2610.19167)
- Mehtiyev et al. (2026). *Beyond resolution rates: behavioral drivers of coding agent success and failure.* [arXiv:2604.02547](https://arxiv.org/abs/2604.02547)
- Deng, Da et al. (2025). *SWE-Bench Pro.* [arXiv:2509.16941](https://arxiv.org/abs/2509.16941)
- *Needle in the Repo: a benchmark for maintainability in AI-generated repository edits* (2026). [arXiv:2603.27745](https://arxiv.org/abs/2603.27745)
- Ray, Hellendoorn et al. (2016). *On the "naturalness" of buggy code.* ICSE. [arXiv:1506.01159](https://arxiv.org/abs/1506.01159)
- Le et al. (2025). *When names disappear.* [arXiv:2510.03178](https://arxiv.org/abs/2510.03178) (cited)
- Simoes & Venson (2025). *Measuring how changes in code readability attributes affect code quality evaluation by LLMs.* [arXiv:2507.05289](https://arxiv.org/abs/2507.05289) (cited)
- Bai et al. (2026). *How do AI agents spend your money?* [arXiv:2604.22750](https://arxiv.org/abs/2604.22750) (cited)
- Orlanski et al. (2026). *SlopCodeBench.* [arXiv:2603.24755](https://arxiv.org/abs/2603.24755) (cited)

Classic, graph and process metrics:
- El Emam, Benlarbi, Goel, Rai (2001). *The confounding effect of class size on the validity of object-oriented metrics.* IEEE TSE. [doi:10.1109/32.935855](https://doi.org/10.1109/32.935855)
- Tahir, Bennin, Xiao, MacDonell (2021). *Does class size matter?* EMSE. [arXiv:2106.04687](https://arxiv.org/abs/2106.04687)
- Gil & Lalouche (2017). *On the correlation between size and metric validity.* EMSE. [doi:10.1007/s10664-017-9513-5](https://doi.org/10.1007/s10664-017-9513-5)
- Zimmermann & Nagappan (2008). *Predicting defects using network analysis on dependency graphs.* ICSE. [MSR page](https://www.microsoft.com/en-us/research/publication/predicting-defects-using-network-analysis-on-dependency-graphs/)
- Premraj & Herzig (2011). *Network versus code metrics to predict defects: a replication study.* ESEM. [PDF](https://www.st.cs.uni-saarland.de/publications/files/premraj-esem-2011.pdf)
- Moser, Pedrycz, Succi (2008). *A comparative analysis of the efficiency of change metrics and static code attributes for defect prediction.* ICSE. [doi:10.1145/1368088.1368114](https://doi.org/10.1145/1368088.1368114)
- Rahman & Devanbu (2013). *How, and why, process metrics are better.* ICSE. [doi:10.1109/ICSE.2013.6606589](https://doi.org/10.1109/ICSE.2013.6606589)
- Majumder, Mody, Menzies (2020). *Revisiting process versus product metrics: a large scale analysis.* [arXiv:2008.09569](https://arxiv.org/abs/2008.09569)
- D'Ambros, Lanza, Robbes (2009). *On the relationship between change coupling and software defects.* WCRE. [doi:10.1109/WCRE.2009.19](https://doi.org/10.1109/WCRE.2009.19)
- Parnas (1972). *On the criteria to be used in decomposing systems into modules.* CACM 15(12). (Background; not re-read.)

---

## Appendix: power simulation

```python
import numpy as np
rng = np.random.default_rng(0)

def power(n_tasks, runs, effect=-0.07, sd_run=0.30, sd_task=0.0, sims=4000):
    hits = 0
    for _ in range(sims):
        te = effect + rng.normal(0, sd_task, n_tasks)        # per-task true effect (log scale)
        a = rng.normal(0, sd_run, (n_tasks, runs)).mean(1)   # messier side
        b = rng.normal(te[:, None], sd_run, (n_tasks, runs)).mean(1)  # cleaner side
        d = b - a
        t = d.mean() / (d.std(ddof=1) / np.sqrt(n_tasks))
        hits += t < -2.0
    return hits / sims
```
