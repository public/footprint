# Research datasets

The external datasets footprint's research reads are kept as packages on footprint's mf forge:
one package per dataset, one version per download (named for its date or upstream version),
each a `PACKAGE.tar.zst` of the files as downloaded plus `PACKAGE.manifest.json` (sources,
licences, size, sha256, what reads it). Files never change once uploaded, every version a
research note uses is pinned so retention keeps it, and mf's backups copy package files off
the forge. Repositories the tasks name are never stored: clone them at the base commit each task
gives.

```sh
scripts/datasets/get swe-rebench-trajectories 2026-12-06 data/   # download, check, unpack
mf package list                                                # every package
mf package list swe-gym-openhands                              # its versions
```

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
| `dataset-survey` | 2026-12-06 | Metadata of the candidate trajectory datasets surveyed | choosing datasets |

**Adding one.** Download it with a script under `scripts/` (so it can be fetched again), pack the
files as downloaded (`tar -cf - FILES | zstd -19`), write a manifest like the others, then
`mf package upload NAME VERSION NAME.tar.zst NAME.manifest.json` and `mf package pin NAME
VERSION`, and add a row here. Research notes name the package and version they read.
