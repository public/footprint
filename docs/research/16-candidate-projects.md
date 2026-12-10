# 16: Projects to mine for agents' outcomes

*Research note, 2026-12-10. Two surveys by research subagents (web pages and GitHub metadata,
nothing cloned), and a count of agent pull requests per repository in the `aidev` package
(2026-10-21). Details marked "unchecked" came from the surveying model's background knowledge
and need checking before they are relied on.*

**Why.** fp's evidence on what predicts agents' outcomes rests on a few hundred changes in
wicket and microforge and on benchmark tasks that are mostly one-file Python fixes (notes 13,
15). Projects developed largely by agents, with public review, CI and bug histories, would give
thousands of agent changes in single codebases.

## Agent-built projects (chosen to mine, fp-2bz.5 to .8)

| Project | Language | Agent changes | Outcome data | Evidence |
|---|---|---|---|---|
| PhotoCraft and the ArtCraft apps (`storytold/photocraft`; Filmcraft, Lightcraft, VectorCraft) | Rust | ~11.4k PRs and 24k commits in ten weeks (Oct-Dec 2026) | CodeRabbit and Opus reviews on each PR, `bugfix` and severity labels, PRs linking the regressions they close, Actions and SonarCloud, many rejected PRs | press reports ("written with Claude"); `autocraft-bot[bot]` opens integration PRs and posts reviews marked AI-generated; AGENTS.md and CLAUDE.md for agent contributors |
| Gas Town (`gastownhall/gastown`) | Go | 1,457 agent PRs in AIDev (47% merged); 7.8k commits | PRs, ~400 issues, CI, Beads ids in commit subjects | `Co-authored-by: Claude` on most commits; agent branches named per worker (`polecat/<name>/…`) |
| Beads (`gastownhall/beads`) | Go | 11.7k commits, ~760 PRs | issues, PRs, CI | author's account of it as entirely agent-written (unchecked) |
| openclaw (`openclaw/openclaw`) | TypeScript | 5,248 agent PRs in AIDev, **13% merged** | reviews (AIDev), CI | Claude Code 3,169, Codex 2,073 |
| VS Code (`microsoft/vscode`) | TypeScript | 1,649 agent PRs, 33% merged | heavy review, CI | Copilot coding agent |
| airbyte, prefect, mlflow | Python | 1,410 (48% merged), 1,259 (86%), 1,417 (88%) | reviews, CI, labelled issues | Devin, Claude Code, Copilot |

Also strong in AIDev's count (620 repositories have 100 or more agent PRs): github/gh-aw (Go,
8,775, 75%), oven-sh/bun (Zig, 1,750, 37%), microsoft/aspire and dotnet/runtime (C#, Copilot),
fastrepl/char (Rust, Devin), bytebase (Go), liam and fern (TypeScript, Devin). Aider tags the
commits it writes (exact attribution; little review) and OpenHands mixes agent and human PRs in
one codebase (both unchecked here).

**No project publishes transcripts of agents working on its own code.** Token and turn costs
still come only from our own sessions (wicket, microforge, footprint); these projects give the
outcome side: reviews, CI, rejections and later fixes.

## Human-developed projects (from The Architecture of Open Source Applications)

Useful as contrast, not for agents: their agent pull requests are few. Best outcome data among
those fp reads today: SQLAlchemy (`Fixes: #N` in every fix, Gerrit review), matplotlib (labelled
bugs, two-approver review; global pyplot state beside the object API), Twisted (every commit
tied to a ticket under mandatory review), pip and setuptools, jitsi-meet, Buildbot, and
Mercurial (Python and Rust implementations side by side; on GitLab). With C++: LLVM, ITK,
Firefox; with Java: Hadoop (the classic later-fix corpus), Selenium; with PHP: MediaWiki,
Moodle. Outside the books: Cassandra, HBase, CPython, Redis.

## Data needed

Merges and rejections come from git (`refs/pull/*/head`, squash subjects naming `#N`); reviews,
review comments, labels, linked issues and CI need GitHub's API (a read-only token on home1).
Each project's download becomes a pinned mf package (docs/datasets.md).
