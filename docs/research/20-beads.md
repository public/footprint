# 20: Beads: files, not packages, again

*Research note, 2026-12-11 (fp-2bz.6). 1,500 closed pull requests at random from Beads
(`gastownhall/beads`, Go, written largely by agents with Claude trailers on nearly every
commit). Data: package `beads-prs` 2026-12-11; scripts: `scripts/github-prs` (fetch, `sample`,
`later-fixed`, `analyse SAMPLE dirs_spanned`). Exploratory.*

**Question.** Note 19 found, on five agent-built Rust workspaces, that the number of code files
a change touches predicts trouble and the number of crates adds little. Does that hold in a Go
project, where a package is a directory, with people reviewing?

## The data

- **Pull requests:** 5,527 (REST API from a wicket box, as in note 19); 1,500 sampled from the
  4,064 closed, non-draft, non-bot pull requests against `main`; 1,129 touch Go code.
- **Outcomes:** Beads is reviewed in conversation and formal reviews, not inline comments
  (people comment inline on almost none):
  - **changes requested:** a person submitted a "changes requested" review (128 of 1,500;
    formal reviews fetched for the sample with `prs.py reviews`). Most approvals come from one
    account, `bee-ghosttrack`, which may itself be automated;
  - **comments by people** other than the author;
  - **later fixed:** a later fix commit blames one of the pull request's commits or its merge
    commit (`fp mine szz`); 333 of 1,142 merged (29%);
  - **not merged:** 24%, noisy here: maintainers sometimes close a pull request and land the
    change themselves.
- **Beads ids** don't link fixes: only 27 of 1,142 merged pull requests name an issue in their
  title, and one has a later fix naming the same issue.
- **Time is held** in every comparison below: a later pull request has had less time to be
  fixed later, and review habits changed over the project's life (repository size alone
  correlated −0.22 with later fixes and +0.24 with changes requested before time was held).

## Breadth

| Code files | Later fixed: 1 package | 2+ packages | Changes requested: 1 package | 2+ packages |
|---|---|---|---|---|
| 1 | 21% (336) | | 7% (437) | |
| 2–3 | 37% (115) | 35% (124) | 7% (152) | 7% (184) |
| 4–9 | 68% (34) | 59% (150) | 10% (40) | 14% (204) |
| 10+ | (2) | 73% (74) | (2) | 19% (110) |

| Outcome (time held) | n | noise | Files, packages and lines held | Packages, files and lines held | Lines, files and packages held |
|---|---|---|---|---|---|
| Later fixed | 835 | ±0.07 | **+0.17** | −0.05 | **+0.21** |
| Changes requested | 1,129 | ±0.06 | −0.02 | +0.05 | +0.06 |
| Comments by people | 1,129 | ±0.06 | +0.06 | −0.03 | +0.01 |
| Not merged | 1,129 | ±0.06 | −0.01 | +0.05 | +0.01 |

- **Later fixes follow files**, not packages: after SWE-bench, AIDev and the craft workspaces,
  the fourth source where files carry the breadth effect. Here files and lines each keep an
  effect with the other held (+0.17 and +0.21); packages none, and with the same number of
  files a pull request across packages is later fixed no more often than one inside a package.
- **Reviewers' objections** (changes requested, comments) follow size only weakly, none of the
  three clearly.
- **Merging** follows none of them, as in notes 18 and 19.

**Correction, 2026-12-11.** The first version counted a pull request later fixed only when
SZZ blamed one of its branch's commits, which missed squash merges, most of Beads' merges.
Counting the merge commit GitHub gives raised later fixes from 94 to 333; the figures here are
the corrected ones. Files still carry the effect and packages none.

## Other metrics, beyond files, packages, lines and time

| Outcome | Strongest |
|---|---|
| Later fixed (n 835, noise ±0.07) | config_gates +0.18, functions_changed +0.17, swallowed +0.16, io_database +0.15, fn_params_max +0.15, fn_cognitive_max +0.14, max_nesting +0.14 |
| Changes requested (n 1,129, noise ±0.06) | affected_tests +0.12, narrowest_test_tokens −0.11, efferent +0.08, reach +0.08, global_state +0.07 |
| Not merged (n 1,129, noise ±0.06) | io_database +0.11, swallowed +0.08, concurrency +0.08, rebuild_packages +0.08 |

- **External state again:** configuration gates, swallowed errors and database access lead
  later fixes, and database access and swallowed errors lead rejections. In the craft workspaces paired operations and process I/O led (note 19); the
  common thread is code whose correctness depends on state outside the function.
- **Changes touching code many tests cover** draw "changes requested" more often, and those
  whose nearest test is small draw it less: reviewers object where a change's effects are wide.
- The size and complexity of the changed functions (functions changed, parameters, cognitive
  complexity, nesting) predict later fixes here beyond the change's size, which they barely did
  in the craft workspaces.

## For fp

The change-breadth finding should count code files (now four sources), and fp's state finding
has support from a fourth: external state (database, process, paired operations) predicts later
fixes beyond size in both mined project families.
