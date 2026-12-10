# 17: Screening candidate projects to mine

*Research note, 2026-12-10 (fp-2bz.9). A screen through GitHub's API of the 90 candidate
repositories listed in fp-2bz.9: 88 screened, two no longer exist (`fastrepl/char`,
`IssueFinder/IssueFixer`). Data: package `repo-screen` 2026-12-10; script:
`scripts/screen-repos` (a wicket program box that reaches only api.github.com, the read-only
token added by wicket's egress).*

**Why.** Note 16 chose projects to mine from surveys and AIDev's counts. This screen checks each
candidate for the outcome data mining needs: enough pull requests, real rejections (a merge rate
well below 100%), reviews, bug labels, agent attribution in commits, and code in a language fp
reads (Rust, Python, TypeScript, JavaScript, Go).

## What was measured

- **PRs, merged, closed unmerged, issues:** GitHub search counts over the whole history.
- **Reviewed:** how many of the 10 most recently updated closed PRs have at least one review.
  Bots that comment without submitting a review (PhotoCraft's `autocraft-bot`) don't count.
- **Agent commits:** of the latest 100 commits on the default branch, those whose author or
  `Co-authored-by` trailer names an agent (claude, copilot, codex, cursor, devin, jules,
  openhands, aider, gemini, "agent") or any `[bot]`. **The `[bot]` match also counts release
  and dependency bots** (`mlflow-app[bot]`, `worktrunk-bot`, `tangency-repo-manager[bot]`,
  `CodeWhale Bot`, dependabot), so the share is an upper bound; the raw top authors and
  trailers are in the package for judging each row.
- **`bug` issues:** issues labelled exactly `bug`; "other label" means a bug-like label under
  another name (`type: bug`, `regression`, ...).
- **Score:** a rough sort, not a measure: 1 if at least 60% of the code is in a language fp
  reads, + PRs/2000 (capped at 1), + 1 if 10% to 92% of closed PRs merged, + the reviewed share,
  + the agent share, + 0.5 for a bug label.

## Shortlist

Already chosen in note 16 (fp-2bz.5 to .8), and confirmed by the screen:

- **Beads** (`gastownhall/beads`, Go): 5.5k PRs, 74% merged, all 10 sampled PRs reviewed,
  Claude trailers on nearly every recent commit, `bug` label in use. The best all-round
  candidate.
- **VS Code** (TypeScript): 75k PRs, 84% merged, every sampled PR reviewed, Copilot trailers on
  most recent commits, 48k `bug` issues. Large enough that it must be sampled.
- **PhotoCraft** (`storytold/photocraft`, Rust): 11.4k PRs, 78% merged, 3.8k `bug` issues; its
  reviews are bot comments, so the review sample reads 3/10. Its siblings Filmcraft and
  Lightcraft are smaller (3.2k PRs each), VectorCraft has no agent trailers in its latest 100
  commits.
- **Prefect, MLflow, Airbyte** (Python): 16k, 22k and 72k PRs, 80 to 84% merged, reviewed, Devin
  and Copilot attribution. Airbyte is only 52% code fp reads (much of it is connector specs).
- **openclaw** (TypeScript): 146k PRs, 58% merged, 16k `bug` issues, but no reviews in the
  sample and agent attribution in 3 of its latest 100 commits: its agent PRs are mostly the
  rejected ones (AIDev, note 16), so it serves rejections, not merged agent code.
- **Gas Town** (Go): 3.6k PRs, 47% merged, but 1 of 10 sampled PRs reviewed and no `bug` label;
  weaker than Beads.

New candidates the screen puts beside them:

- **bun** (`oven-sh/bun`): 29k PRs, **42% merged**, every sampled PR reviewed, Claude trailers
  on most recent commits, 11k `bug` issues. Many rejections with reviews: the strongest new
  candidate.
- **SolidCraft** (`tangency-labs/solidcraft`, Rust): 15k PRs, 86% merged, 6.5k `bug` issues,
  Claude Opus trailers.
- **gh-aw** (`github/gh-aw`, Go): 27k PRs, 77% merged, Copilot coding agent throughout, reviewed.
- **fern** (`fern-api/fern`, TypeScript): 17k PRs, 82% merged, Devin trailers on most commits.
- **paperclip** (`paperclipai/paperclip`, TypeScript): 18k PRs, 48% merged, own bug bot.
- **OpenMausBot** (`milind-soni/OpenMausBot`, TypeScript): 7k PRs, 81% merged, Claude trailers,
  reviewed.
- **multica** (Go), **bytebase** (TypeScript and Go), **OpenHands** (TypeScript and Python):
  3.3k to 22k PRs with agent attribution; bytebase merges 96%, so few rejections.

Left out: C# (`microsoft/aspire`, `dotnet/runtime`), Swift and Kotlin projects until fp reads
those languages; projects under about 1,000 PRs (the bottom half of the table); and projects
whose recent commits show no agent at all.

## Every repository

| # | Repository | Largest language | Code fp reads | PRs | Merged | Reviewed | Agent commits | `bug` issues | Score |
|---|---|---|---|---|---|---|---|---|---|
| 1 | `gastownhall/beads` | Go | 97% | 5,515 | 74% | 10/10 | 100% | 70 | 5.5 |
| 2 | `microsoft/vscode` | TypeScript | 98% | 74,979 | 84% | 10/10 | 96% | 47,874 | 5.46 |
| 3 | `oven-sh/bun` | Rust | 89% | 29,352 | 42% | 10/10 | 84% | 11,325 | 5.34 |
| 4 | `milind-soni/OpenMausBot` | TypeScript | 99% | 7,247 | 81% | 10/10 | 78% | 123 | 5.28 |
| 5 | `mlflow/mlflow` | Python | 99% | 21,569 | 80% | 10/10 | 48% | 2,801 | 4.98 |
| 6 | `PrefectHQ/prefect` | Python | 99% | 16,015 | 84% | 9/10 | 55% | 2,850 | 4.95 |
| 7 | `OpenHands/OpenHands` | TypeScript | 99% | 13,647 | 68% | 10/10 | 39% | 3,038 | 4.89 |
| 8 | `garrytan/gbrain` | TypeScript | 99% | 6,742 | 42% | 10/10 | 33% | 472 | 4.83 |
| 9 | `roboflow/rf-detr` | Python | 100% | 1,110 | 89% | 9/10 | 86% | 254 | 4.82 |
| 10 | `tangency-labs/solidcraft` | Rust | 99% | 14,843 | 86% | 7/10 | 61% | 6,492 | 4.81 |
| 11 | `teng-lin/notebooklm-py` | Python | 100% | 1,836 | 90% | 7/10 | 67% | 218 | 4.79 |
| 12 | `AndyMik90/Aperant` | TypeScript | 99% | 1,144 | 49% | 10/10 | 70% | 481 | 4.77 |
| 13 | `pascalorg/editor` | TypeScript | 100% | 1,208 | 85% | 7/10 | 78% | 50 | 4.58 |
| 14 | `storytold/filmcraft` | Rust | 99% | 3,231 | 74% | 10/10 | 6% | 650 | 4.56 |
| 15 | `FailproofAI/failproofai` | TypeScript | 74% | 988 | 78% | 9/10 | 67% | 25 | 4.56 |
| 16 | `tinyhumansai/openhuman` | Rust | 98% | 5,635 | 89% | 10/10 | 1% | 531 | 4.51 |
| 17 | `codewhale-hq/Codewhale` | Rust | 99% | 4,169 | 69% | 10/10 | 0% | 1,323 | 4.5 |
| 18 | `colbymchenry/codegraph` | TypeScript | 97% | 2,593 | 65% | 0/10 | 98% | 0 | 4.48 |
| 19 | `ai-job-search-dev/ai-job-search` | Python | 99% | 701 | 60% | 9/10 | 70% | 0 | 4.45 |
| 20 | `open-gsd/gsd-core` | JavaScript | 100% | 3,354 | 88% | 2/10 | 74% | 1,739 | 4.44 |
| 21 | `paperclipai/paperclip` | TypeScript | 99% | 18,206 | 48% | 7/10 | 22% | 291 | 4.42 |
| 22 | `fern-api/fern` | TypeScript | 95% | 17,305 | 82% | 8/10 | 58% | - | 4.38 |
| 23 | `github/gh-aw` | Go | 98% | 26,696 | 77% | 9/10 | 45% | - | 4.35 |
| 24 | `multica-ai/multica` | Go | 91% | 8,734 | 73% | 0/10 | 82% | 669 | 4.32 |
| 25 | `storytold/lightcraft` | Rust | 99% | 3,201 | 74% | 6/10 | 20% | 704 | 4.3 |
| 26 | `experientiallabs/experiential` | Python | 100% | 1,445 | 84% | 10/10 | 4% | 0 | 4.26 |
| 27 | `nodetool-ai/nodetool` | TypeScript | 65% | 7,907 | 81% | 3/10 | 45% | 49 | 4.25 |
| 28 | `max-sixty/worktrunk` | Rust | 100% | 4,234 | 92% | 4/10 | 32% | 6 | 4.22 |
| 29 | `firecrawl/pdf-inspector` | Rust | 99% | 528 | 86% | 10/10 | 44% | 4 | 4.2 |
| 30 | `EverMind-AI/EverOS` | Python | 98% | 498 | 71% | 10/10 | 45% | 34 | 4.2 |
| 31 | `storytold/photocraft` | Rust | 99% | 11,426 | 78% | 3/10 | 39% | 3,791 | 4.19 |
| 32 | `microsoft/aspire` | C# | 20% | 12,403 | 80% | 7/10 | 96% | 65 | 4.16 |
| 33 | `anefzaoui/misterdownloadmanager` | Rust | 86% | 1,362 | 85% | 0/10 | 98% | 925 | 4.16 |
| 34 | `open-slide/open-slide` | TypeScript | 97% | 622 | 81% | 4/10 | 93% | 14 | 4.14 |
| 35 | `gsd-build/get-shit-done` | JavaScript | 100% | 1,869 | 64% | 0/10 | 70% | 812 | 4.13 |
| 36 | `thedotmack/claude-mem` | TypeScript | 99% | 4,030 | 73% | 0/10 | 62% | 483 | 4.12 |
| 37 | `dotnet/runtime` | C# | 0% | 59,608 | 86% | 10/10 | 61% | other label | 4.11 |
| 38 | `bytebase/bytebase` | TypeScript | 94% | 21,748 | 96% | 9/10 | 70% | 8 | 4.1 |
| 39 | `nesquena/hermes-webui` | Python | 98% | 7,156 | 60% | 5/10 | 1% | 1,407 | 4.01 |
| 40 | `elie222/rakazo` | TypeScript | 98% | 6,918 | 89% | 1/10 | 40% | 606 | 4.0 |
| 41 | `nexi-lab/nexus` | Python | 98% | 3,309 | 87% | 0/10 | 49% | 91 | 3.99 |
| 42 | `gastownhall/gastown` | Go | 96% | 3,553 | 47% | 1/10 | 38% | other label | 3.98 |
| 43 | `airbytehq/airbyte` | Python | 52% | 72,276 | 81% | 9/10 | 58% | 8 | 3.98 |
| 44 | `liam-hq/liam` | TypeScript | 88% | 3,917 | 78% | 1/10 | 38% | 52 | 3.98 |
| 45 | `Ray-lea/Argus` | Rust | 96% | 100 | 50% | 8/10 | 61% | 92 | 3.96 |
| 46 | `rehan-remade/universal-modder` | Python | 96% | 484 | 85% | 2/10 | 100% | 0 | 3.94 |
| 47 | `Renhuai123/ziwei-doushu` | TypeScript | 97% | 60 | 68% | 5/10 | 87% | 1 | 3.9 |
| 48 | `ruvnet/RuView` | Rust | 91% | 1,972 | 41% | 0/10 | 40% | 163 | 3.89 |
| 49 | `RyanCodrai/turbovec` | Rust | 97% | 278 | 87% | 3/10 | 95% | 41 | 3.89 |
| 50 | `czlonkowski/n8n-mcp` | TypeScript | 99% | 732 | 64% | 2/10 | 78% | 34 | 3.85 |
| 51 | `nanocoai/nanoclaw` | TypeScript | 98% | 3,552 | 37% | 1/10 | 19% | other label | 3.79 |
| 52 | `earthtojake/text-to-cad` | Python | 99% | 901 | 55% | 0/10 | 80% | 0 | 3.75 |
| 53 | `tirth8205/code-review-graph` | Python | 100% | 797 | 62% | 0/10 | 84% | 93 | 3.74 |
| 54 | `HarnessMD/munder-difflin` | JavaScript | 93% | 724 | 71% | 0/10 | 85% | 98 | 3.71 |
| 55 | `Egonex-AI/Understand-Anything` | TypeScript | 96% | 487 | 64% | 7/10 | 19% | 35 | 3.63 |
| 56 | `chenhg5/cc-connect` | Go | 100% | 1,744 | 63% | 1/10 | 16% | 300 | 3.63 |
| 57 | `holaboss-ai/holaOS` | TypeScript | 97% | 474 | 86% | 0/10 | 86% | 4 | 3.6 |
| 58 | `jub0t/Concat` | Rust | 78% | 285 | 50% | 0/10 | 93% | 310 | 3.57 |
| 59 | `citrolabs/ego-lite` | JavaScript | 97% | 352 | 74% | 2/10 | 67% | 152 | 3.55 |
| 60 | `openclaw/openclaw` | TypeScript | 92% | 145,904 | 58% | 0/10 | 3% | 16,089 | 3.53 |
| 61 | `Aider-AI/aider` | Python | 84% | 1,357 | 38% | 0/10 | 34% | 238 | 3.52 |
| 62 | `openai/codex` | Rust | 100% | 20,492 | 74% | 0/10 | 0% | 35,812 | 3.5 |
| 63 | `peach-mitao/peach` | Python | 97% | 208 | 22% | 1/10 | 69% | 1 | 3.39 |
| 64 | `nightly-labs/openbot` | TypeScript | 96% | 8,963 | 93% | 0/10 | 82% | 9,775 | 3.32 |
| 65 | `opendataloader-project/opendataloader-pdf` | Java | 22% | 702 | 83% | 7/10 | 71% | 94 | 3.26 |
| 66 | `open-jarvis/OpenJarvis` | Python | 98% | 1,027 | 70% | 4/10 | 33% | - | 3.24 |
| 67 | `vxcontrol/pentagi` | Go | 97% | 324 | 62% | 1/10 | 46% | 51 | 3.22 |
| 68 | `game1024/OpenSpeedy` | TypeScript | 90% | 132 | 90% | 0/10 | 59% | 18 | 3.16 |
| 69 | `pixel-agents-hq/pixel-agents` | TypeScript | 93% | 367 | 38% | 0/10 | 48% | other label | 3.16 |
| 70 | `ethanplusai/sellbird` | Python | 95% | 331 | 71% | 1/10 | 28% | 0 | 3.05 |
| 71 | `yusufkaraaslan/Skill_Seekers` | Python | 99% | 202 | 76% | 0/10 | 44% | 6 | 3.04 |
| 72 | `titanwings/distilly` | Python | 99% | 92 | 55% | 0/10 | 39% | 2 | 2.94 |
| 73 | `elementalsouls/Claude-BugHunter` | Python | 93% | 335 | 52% | 1/10 | 16% | 11 | 2.93 |
| 74 | `simplifaisoul/osiris` | TypeScript | 98% | 274 | 63% | 0/10 | 25% | 33 | 2.89 |
| 75 | `Vincentwei1021/video-shotcraft` | TypeScript | 80% | 96 | 84% | 0/10 | 33% | 0 | 2.88 |
| 76 | `storytold/vectorcraft` | Rust | 100% | 8,690 | 92% | 3/10 | 0% | 1,975 | 2.8 |
| 77 | `lemomo-ai/lemo-opuscar` | JavaScript | 88% | 42 | 23% | 0/10 | 17% | 5 | 2.69 |
| 78 | `pengchujin/aerial-tv` | Kotlin | 3% | 290 | 36% | 0/10 | 85% | 384 | 2.5 |
| 79 | `Lee-xeo/Claude-Cage` | Go | 86% | 651 | 93% | 5/10 | 17% | 214 | 2.5 |
| 80 | `aws/aws-emulator` | Rust | 100% | 0 | - | 0/0 | 100% | 7 | 2.5 |
| 81 | `vm0-ai/vm0` | TypeScript | 81% | 0 | - | 5/10 | 33% | other label | 2.33 |
| 82 | `alchaincyf/huashu-design` | HTML | 36% | 21 | 25% | 0/10 | 76% | 0 | 2.27 |
| 83 | `robbietilton/Compositor` | Swift | 0% | 177 | 36% | 1/10 | 58% | 0 | 2.27 |
| 84 | `KnifeLemon/Filee` | C# | 0% | 976 | 95% | 8/10 | 41% | 251 | 2.2 |
| 85 | `chatfire-AI/huobao-drama` | TypeScript | 57% | 70 | 41% | 0/10 | 61% | 0 | 2.15 |
| 86 | `danielmiessler/LifeOS` | TypeScript | 88% | 935 | 5% | 0/10 | 1% | 4 | 1.98 |
| 87 | `Lakr233/vphone-cli` | Swift | 0% | 653 | 90% | 0/10 | 11% | 0 | 1.94 |
| 88 | `microsoft/copilot-sdk` | Rust | 58% | 0 | - | 0/0 | 97% | 193 | 1.47 |
