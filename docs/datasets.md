# Research datasets

The tables record datasets and derived results used by the research scripts. Versions identify
the material studied, not a promise that it is publicly available. Some underlying agent sessions,
CI and review records are private, so not every result can be reproduced from this repository.
Consult the individual research notes for sources, methods and limitations.

The pinned packages are on a private forge and require access. For an accessible package,
`scripts/datasets/get` takes a package name, version and destination; it downloads, verifies
and unpacks the archive. It needs `mf`, `tar`, and either `zstd` or a current `fp` on PATH.
`scripts/datasets/pin` packs and publishes a version with a manifest and pins it; its usage
text lists the required source, description and consumer metadata. Research notes name the
versions they used.

| Package | Version | What | Used by |
|---|---|---|---|
| `swe-rebench-trajectories` | 2026-12-06 | Nebius's SWE-rebench leaderboard runs (46 parquet files, 27k runs over 221 Python and multilingual tasks) and their task sets; CC-BY-4.0 | `fp mine tokens` (notes 08, 13) |
| `mini-swe-agent-verified` | 2026-12-06 | mini-swe-agent bash-only runs on SWE-bench Verified (6 entries × 40 runs) and their results | `fp mine shell-eval` (note 06), `fp mine tokens` |
| `swe-gym-openhands` | 2026-12-05 | SWE-Gym's OpenHands trajectories (2,251 runs) and task table | `fp mine trajectories`, `reads`, `context` (notes 01, 07, 09) |
| `swe-bench-verified` | 2026-12-10 | SWE-bench Verified's 500 tasks and the per-task results of 175 published submissions (87,441 rows: resolved, API calls where published); `scripts/swebench-submissions/fetch` | `fp mine tokens` (note 15) |
| `repo-screen` | 2026-12-10 | GitHub API screen of 90 candidate repositories (PR counts, merge rates, reviews, bug labels, agent authors and trailers); `scripts/screen-repos` | choosing projects to mine (note 17) |
| `aidev` | 2026-10-21 | AIDev's pull_request, repository, pr_reviews and pr_commits tables (CC-BY-4.0, arXiv 2602.09185) and footprint's sample of 506 closed agent pull requests with base and patch; `scripts/aidev/fetch` | `fp mine tokens` (note 18) |
| `craft-prs` | 2026-12-10 | Every pull request, issue and comment total of PhotoCraft, Filmcraft, Lightcraft, VectorCraft and SolidCraft (41,673 pull requests, GitHub REST API), fp mine szz per repository, and a 3,000-pull-request sample with outcomes and fp's measures; `scripts/github-prs` | note 19 |
| `beads-prs` | 2026-12-11 | Every pull request, issue and comment total of Beads (5,527 pull requests, GitHub REST API), fp mine szz, and a 1,500-pull-request sample with formal reviews, outcomes and fp's measures; `scripts/github-prs` | note 20 |
| `bun-prs` | 2026-12-11 | Every pull request, issue and comment total of bun (29,407 pull requests, GitHub REST API), fp mine szz, and a 2,000-pull-request sample of its Rust era with outcomes and fp's measures; `scripts/github-prs` | note 21 |
| `aidev-sample` | 2026-12-11 | footprint's AIDev sample redone with merge-commit merges kept: 610 closed agent pull requests (314 merged) with base and patch; replaces the sample inside `aidev` 2026-10-21; `scripts/aidev/fetch` | not yet analysed (note 18 used the old sample) |
| `beads-text` | 2026-12-11, 2026-12-11-parquet | gastownhall/beads's text: 5,527 pull requests, 3,063 issues, 18,702 conversation comments, 650 inline review comments and 5,126 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). `scripts/github-prs/text` | not yet analysed |
| `filmcraft-text` | 2026-12-11, 2026-12-11-parquet | storytold/filmcraft's text: 3,322 pull requests, 2,655 issues, 13,043 conversation comments, 10,977 inline review comments and 9,490 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). `scripts/github-prs/text` | not yet analysed |
| `lightcraft-text` | 2026-12-11, 2026-12-11-parquet | storytold/lightcraft's text: 3,291 pull requests, 2,230 issues, 16,903 conversation comments, 13,707 inline review comments and 13,950 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). `scripts/github-prs/text` | not yet analysed |
| `photocraft-text` | 2026-12-13.3, 2026-12-13.3-parquet | storytold/photocraft's text: 12,094 pull requests, 11,549 issues, 51,354 conversation comments, 28,044 inline review comments and 28,886 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). Earlier versions miss issues and comments past GitHub's paging caps: use this one. `scripts/github-prs/text` | not yet analysed |
| `vectorcraft-text` | 2026-12-13.3, 2026-12-13.3-parquet | storytold/vectorcraft's text: 8,867 pull requests, 2,905 issues, 25,871 conversation comments, 21,876 inline review comments and 20,286 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). Earlier versions miss issues and comments past GitHub's paging caps: use this one. `scripts/github-prs/text` | not yet analysed |
| `solidcraft-text` | 2026-12-13.3, 2026-12-13.3-parquet | tangency-labs/solidcraft's text: 15,447 pull requests, 15,528 issues, 77,782 conversation comments, 33,698 inline review comments and 23,417 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). Earlier versions miss issues and comments past GitHub's paging caps: use this one. `scripts/github-prs/text` | not yet analysed |
| `prefect-text` | 2026-12-13.3, 2026-12-13.3-parquet | PrefectHQ/prefect's text: 16,080 pull requests, 7,392 issues, 42,569 conversation comments, 27,992 inline review comments and 35,899 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). Earlier versions miss issues and comments past GitHub's paging caps: use this one. `scripts/github-prs/text` | not yet analysed |
| `mlflow-text` | 2026-12-13.3, 2026-12-13.3-parquet | mlflow/mlflow's text: 21,693 pull requests, 6,339 issues, 73,486 conversation comments, 96,029 inline review comments and 101,449 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). Earlier versions miss issues and comments past GitHub's paging caps: use this one. `scripts/github-prs/text` | not yet analysed |
| `bun-text` | 2026-12-13.3, 2026-12-13.3-parquet | oven-sh/bun's text: 29,490 pull requests, 19,661 issues, 173,348 conversation comments, 257,447 inline review comments and 255,808 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). Earlier versions miss issues and comments past GitHub's paging caps: use this one. `scripts/github-prs/text` | not yet analysed |
| `vscode-text` | 2026-12-17.4, 2026-12-17.4-parquet | microsoft/vscode's text: 75,357 pull requests, 261,126 issues, 968,965 conversation comments, 95,234 inline review comments and 87,169 reviews (every review of the pull requests created since 2025-12-16, and of a random 5,000 pull requests (seed 20261211)), with titles, descriptions and bodies (GitHub REST API; no rows skipped). Earlier versions miss issues and comments past GitHub's paging caps, and 2026-12-13.3 has the sampled reviews only: use this one. `scripts/github-prs/text` | not yet analysed |
| `orca-text` | 2026-12-17, 2026-12-17-parquet | stablyai/orca's text: 49,553 pull requests, 21,516 issues, 115,759 conversation comments, 121,168 inline review comments and 105,385 reviews (every review), with titles, descriptions and bodies (GitHub REST API; no rows skipped). `scripts/github-prs/text` | not yet analysed |
| `pi-lens-text` | 2026-12-19, 2026-12-19-parquet | apmantza/pi-lens's text: 3,500 pull requests, 2,862 issues, 18,715 conversation comments, 6,293 inline review comments and 3,454 reviews (every review), with titles, descriptions and bodies (GitHub REST API). `scripts/github-prs/text` | note 25 |
| `dataset-survey` | 2026-12-06 | Metadata of the candidate trajectory datasets surveyed | choosing datasets |
| `clean-vs-messy` | 2026-12-17 | zguesmi/clean-vs-messy-code-for-ai-agents at a06816e5, Apache-2.0: one Python invoicing app in two sizes, each clean and messy, with tasks, runner and the results of 200 published runs plus a first try of 30 | notes 32, 35 |
| `single-degradations` | 2026-12-29 | Clean and original messy large invoicing trees, five independently derived single-degradation variants, source licence, tasks and isolated-check evidence. A separately patched Python 3.11 compatibility copy of the messy tree passed the stated behavioral checks with API and checker qualifications. | note 40; fp-78w.6 |
| `single-degradations-evidence` | 2026-12-29 | Complete raw isolated compatibility-check evidence for the original messy tree, including failed attempts and reported checks. | note 40; fp-78w.6 |

Derived results used in the research notes include:

| Package | Version | What | Used by |
|---|---|---|---|
| `github-outcomes` | 2026-12-19 | Every change on main with code of 11 GitHub projects measured by fp (`PROJECT.jsonl`, `fp calibrate --dump`), joined to its pull request's review outcomes, agent and human apart (`PROJECT.rows.jsonl`), and pooled (`pool.json`, `pool.txt`; `pool-novscode.json` without VS Code): 14,775 changes, 12,141 joined. The first seven projects' dumps predate interface DOF. `scripts/github-prs/outcomes` | note 24 |
| `validation-results` | 2026-12-16 | Walk-forward validation reports (`fp validate --period week`; wicket also by month): wicket, Beads, Filmcraft, Lightcraft and PhotoCraft, as JSON and as printed tables. `scripts/validate` | note 23 |
| `token-study` | 2026-12-06 | 27,588 published agent runs with their token use, turns and outcome (`runs.jsonl`), their 265 tasks (`tasks.jsonl`), the analyses' task lists, and notes on every field (`README.md`); built from `swe-rebench-trajectories` and `mini-swe-agent-verified`. `scripts/token-study` | `fp mine tokens`; notes 08, 12, 13, 15, 18, 22, 24 |
| `step-labels` | 2026-12-23 | Labelled steps of 300 SWE-rebench runs (two of its 46 parquet files, 33,436 steps: 1.1% of its runs): `labels.jsonl` (`fp mine steps` role × target × result, plus the LLM's `llm_label` for thoughts and commands no rule knows, deepseek-v4.1-flash, blind to the outcome), `steps.jsonl` (the steps without outcome), `runs.jsonl` (outcomes, kept apart), the 300 hand-labelled steps (`hand.jsonl`, `hand.labels.txt`, `hand.txt`) and `agreement.txt`. The hand set was labelled by a Sonnet agent, not a human, and the rules were tuned on it (their numbers are optimistic; the LLM's are not). `scripts/motifs` | notes 29, 49; fp-6v1.9, fp-6v1.11 |
| `intent-stretches` | 2026-12-29 | Outcome-blind eight-step window labels and adapted phase baseline, 34 manually labelled blind windows, initial and corrected agreement reports. Carries the source dataset's terms; not for publication. | note 42; fp-6v1.13 |
| `agent-motifs-2` | 2026-12-29; 2026-12-29-corrected | Frozen candidate stream and HMM, per-run features, confirmation results, predictive folds and descriptive harness coverage. The later version corrects post-outcome unknown-label decoding and retains the original features and folds. Carries its source datasets' terms; not for publication. | note 41; fp-6v1.9 |

The separately pinned `research-wheels` package, version `20261229`, holds the
Python wheels, requirements and checksums used by note 41 (including numpy,
scipy, statsmodels, scikit-learn and hmmlearn). It is a wheel-file package,
not a `scripts/datasets/get` tarball; download its files with `mf package
download` and verify `SHA256SUMS` before installing into an isolated directory.
