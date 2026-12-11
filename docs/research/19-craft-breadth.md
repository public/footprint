# 19: Files or crates? Agent-built Rust projects

*Research note, 2026-12-11 (fp-2bz.5). 3,000 closed pull requests, 600 at random from each of
five agent-built Rust workspaces: PhotoCraft, Filmcraft, Lightcraft and VectorCraft
(`storytold/*`) and SolidCraft (`tangency-labs/solidcraft`). Data: package `craft-prs`
2026-12-10; scripts: `scripts/github-prs` (fetch in a wicket box, `sample`, `later-fixed`,
`analyse`). Exploratory.*

**Question.** Note 18 found that a change's breadth predicts trouble more than its line count,
but couldn't tell whether files or packages are what matter: on wicket the two move together,
and SWE-bench and AIDev, which pointed at files, rarely span packages. These projects are
multi-crate workspaces with many changes on both sides: 1,100 PhotoCraft pull requests touch
4 to 9 Rust files in one crate and 1,492 the same number across crates.

## The data

- **Pull requests:** every pull request, issue and comment of the five repositories (41,673
  pull requests) through GitHub's REST API, from a wicket program box that reaches only GET
  api.github.com/repos/** and never holds the token. GraphQL would take fewer requests, but
  wicket treats a GraphQL POST as able to mutate and blocks it without an escalation.
- **Sample:** closed pull requests against the default branch, not drafts, not by bots (the
  integration pull requests `autocraft-bot` opens bundle others' work). A pull request's base is
  the merge base of its head with the base commit GitHub gives, so those merged with a merge
  commit keep their diff (3 of 3,000 were lost, against 149 of 360 merged ones in note 18's
  AIDev sample).
- **Measures:** fp at each base (1,970 snapshots); code files changed, crates (the nearest
  directory with a `Cargo.toml`) and patch lines; within-repository percentiles throughout.
- **Outcomes:** people barely review here (inline comments by people on 0 to 4% of pull
  requests), so:
  - **bot findings:** inline comments by review bots (mostly CodeRabbit), on the 938 pull
    requests a bot reviewed;
  - **later fixed:** a later fix commit (`fp mine szz`, most recent inducing commit) blames one
    of the pull request's commits or its merge commit; 163 of 2,572 merged (6%);
  - **not merged:** 5 to 25% by repository.

## Files, not crates

Same file count, one crate against several:

| Code files | Bot findings: 1 crate | 2+ crates | Later fixed: 1 crate | 2+ crates | Not merged: 1 crate | 2+ crates |
|---|---|---|---|---|---|---|
| 1 | 2.8 (246) | | 3% (807) | | 14% (942) | |
| 2–3 | 3.6 (168) | 3.2 (104) | 4% (437) | 4% (228) | 12% (494) | 13% (263) |
| 4–9 | 4.3 (73) | 4.7 (226) | 8% (164) | 12% (406) | 11% (184) | 14% (471) |
| 10+ | 8.1 (7) | 10.9 (114) | 25% (12) | 28% (166) | 25% (16) | 25% (220) |

Partial correlations (within-repository percentiles):

| Outcome | n | noise | Files, crates held | Crates, files held | Lines, files and crates held | Files, crates and lines held |
|---|---|---|---|---|---|---|
| Bot findings | 938 | ±0.07 | **+0.18** | +0.07 | **+0.30** | +0.02 |
| Later fixed | 2,220 | ±0.04 | **+0.12** | +0.04 | **+0.12** | +0.06 |
| Not merged | 2,590 | ±0.04 | +0.01 | +0.04 | +0.00 | +0.01 |

- **Crossing a crate adds little once the number of files is held.** With 2–3 or 4–9 files,
  pull requests across crates draw about as many bot findings, and are later fixed about as
  often, as those inside one crate. Only the widest pull requests (10+ files) differ, where one
  crate has 7 to 16 of them.
- **This agrees with SWE-bench and AIDev** (note 18): files, not directories or packages. On
  wicket the package step was most likely the file count in disguise.
- **Lines here beat files** once both are held, unlike SWE-bench, where files mattered within
  bands of lines. Both outcomes rise with lines almost by construction: a review bot comments
  per hunk, and a later fix has more lines to blame in a bigger change. SWE-bench's outcome
  (tests pass) has no such bias, so its result stands for "getting it right".
- **Merging doesn't follow size or breadth**, as in AIDev, except that 10+ file pull requests
  are closed unmerged twice as often.

**With time held** (each pull request's date, as a within-repository percentile; note 20 found
it matters), every figure above stays within 0.01, and paired_operations stays at +0.12.

**Correction, 2026-12-11.** The first version counted a pull request later fixed only when
SZZ blamed one of its branch's commits, which missed squash merges (their one commit on the
default branch is new). Counting the merge commit GitHub gives raised later fixes from 101 to
163; the later-fix figures here are the corrected ones, with time held. The conclusions stand.

## Other metrics, beyond files, crates and lines

Every fp metric of the changed files, against each outcome with size held (about 70 metrics
per outcome, so a few pass the noise level by chance):

| Outcome | Strongest beyond size |
|---|---|
| Later fixed (n 2,220, noise ±0.04) | **paired_operations +0.12**, io_process +0.08, fn_params_max +0.06, swallowed +0.06, opaque_types +0.06 |
| Bot findings (n 938, noise ±0.07) | golden_tests +0.10, repo_code_tokens +0.10, io_files +0.08 |
| Not merged (n 2,590, noise ±0.04) | paired_operations +0.06, repeated_lines +0.06 |

**paired_operations** (open and close, lock and unlock, begin and end called on one object; note
14) is the strongest predictor of a later fix here, three times the noise, and leads not merged
too. With note 14's guarded pairs on SWE-bench and note 18's state metrics on AIDev, it is the
third source in which state that has to be kept in step goes with agents' mistakes.

## For fp

- A change-breadth finding should count **code files**, not packages: "this change touches N
  code files; past one, agents fail more often (SWE-bench 42% to 72%) and their changes are
  fixed later more often".
- Its advice can't be "split the change": per line, larger changes are cheaper and no worse
  (note 18). It can be "know which files a change needs before starting".
- paired_operations has support from three sources and should weigh more in fp's state finding.
