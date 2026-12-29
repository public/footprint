# Findings

The graph the findings rest on has [limits](../explanation/limits.md).

## What each finding is for

fp's goal is guidance for making a project cheaper for coding agents to work on:
fewer tokens read and fewer turns per change. Each finding answers one of four
questions, and says how well its answer is supported by fp's own measurements
on agent sessions and git histories (`fp mine reads`, `fp mine agents`,
`fp mine szz` + `fp mine report`; notes in [docs/research/](../research)):

| Purpose | Question |
|---|---|
| `reading` | How much code does an agent read to change it? |
| `spread` | How far does a change to it spread to other files? |
| `rework` | How likely is a change to it to need fixing later? |
| `testing` | How many tests does a change to it make CI run that it can't affect? |
| `health` | Is it hard to work on, whatever agents do? Not shown to affect agents' cost. |

| Finding | Purpose | Support | Why |
|---|---|---|---|
| `read_heavy` | reading | observed | [why](#read_heavy) |
| `model_outcomes` | rework | observed | [why](#model_outcomes) |
| `unfocused_reads` | reading | observed | [why](#unfocused_reads) |
| `wide_reach` | reading | strong | [why](#wide_reach) |
| `large` | reading | strong | [why](#large) |
| `inline_tests` | reading | not shown | [why](#inline_tests) |
| `imports_function` | reading | not shown | [why](#imports_function) |
| `co_change` | spread | observed | [why](#co_change) |
| `ripple` | spread | observed | [why](#ripple) |
| `over_selection` | testing | moderate | [why](#over_selection) |
| `module_co_change` | spread | observed | [why](#module_co_change) |
| `split_point` | reading | observed | [why](#split_point) |
| `two_way` | reading | weak | [why](#two_way) |
| `hub` | spread | not shown | [why](#hub) |
| `cycle` | spread | not shown | [why](#cycle) |
| `churn` | rework | observed | [why](#churn) |
| `untested` | rework | weak | [why](#untested) |
| `complex_function` | reading | not shown | [why](#complex_function) |
| `paired_state` | rework | moderate | [why](#paired_state) |
| `swallowed_errors` | rework | strong | [why](#swallowed_errors) |
| `config_gates` | rework | strong | [why](#config_gates) |
| `external_io` | rework | weak | [why](#external_io) |
| `wide_change` | rework | strong | [why](#wide_change) |
| `undeclared` | health | fact | [why](#undeclared) |

What the support labels mean: [evidence levels](../explanation/evidence-levels.md).

## Each finding

### `read_heavy`

Purpose: reading. Support: observed.

What agents read in this repository.

### `model_outcomes`

Purpose: rework. Support: observed.

This repository's merged beads in the file's area (its package, else its top directory), by the model that did most of the work (`fp report models`, from the `outcomes` table that `fp mine outcomes --into-db` fills): shown only where one model's first-pass rate (merged with no changes round and no failed-on-code CI run; box-ended runs count apart like CI errors) is above another's with their 95% intervals apart, each with at least 5 beads. It gives the counts and rates, and says how many of the area's beads were assigned by the split rule (`assigned:split`) rather than chosen: beads sent to the stronger model because they looked hard make it look worse, so a difference among chosen beads may be selection. Route beads touching the area to the model that passes first time, or leave the choice open. It is about routing, not about the file needing attention: `fp show` prints it for each code file in the area, the overview once per area under "Models by area" (`area_findings` in `--json`), and it never moves a file in the overview's ranking.

### `unfocused_reads`

Purpose: reading. Support: observed.

When agents change the file, the share of what they read in it that lies outside the code they change (from 3 tasks with recorded lines; the hook records changed lines). It describes where reading goes; splitting only helps where the parts read apart also change apart.

### `wide_reach`

Purpose: reading. Support: strong.

Agents read within a change's dependencies and dependents (fp's reading list): 44–92% of code reads per SWE-Gym repository (OpenHands runs), 95% on the Rust project wicket. Direct dependencies alone hold about half (research note 07), so the reading list, not the dependencies, is what agents follow; reach also predicts how far changes spread (wicket history). On wicket a change cost more tokens the more dependencies its files had (+0.19 beyond its size; research note 13).

### `large`

Purpose: reading. Support: strong.

In larger files agents read more of the file before editing but not more in total: they read correspondingly less of other files (10 SWE-Gym repositories, `fp mine context --ranged-only`), so a split moves reading rather than removing it unless the parts change separately. Tasks changing larger files took more turns (+0.36) and tokens (+0.30) beyond the task's and the repository's size in SWE-rebench's Python tasks (n = 110, 36 agent configurations), not beyond noise in its other languages (`fp mine tokens`, research note 08): a large file costs round trips more than reading.

### `inline_tests`

Purpose: reading. Support: not shown.

Inline test size didn't predict agents' cost; test code went with less rework.

### `imports_function`

Purpose: reading. Support: not shown.

Imported names didn't predict agents' cost.

### `co_change`

Purpose: spread. Support: observed.

This repository's history. Names the code files it changes with most often (tests aren't partners) and whether they are in another module ([metrics.md](metrics.md#words-on-the-overviews-first-screen) defines the module boundary). On wicket, tasks whose edits spanned more modules took more turns (+0.26) and more reading after the first edit (+0.22, at the noise threshold; research note 09), beyond files and edits; more files within one module didn't (`fp mine loops`).

### `ripple`

Purpose: spread. Support: observed.

This repository's history: the share of a code file's counted changes (as `changes` in [metrics.md](metrics.md#words-on-the-overviews-first-screen)) in which at least one file that directly depends on it in fp's import graph changed in the same commit; flagged when the file has at least 5 counted changes and the share is at least 75%.

### `over_selection`

Purpose: testing. Support: moderate.

The repository's test selection as fp models it from its CI (`fp show` says which: determinator, nextest `rdeps`, `cargo test`; it agreed with wicket's own on 150 of 150 files), against the tests a change can affect by fp's static graph: imports (`#[path]` modules through their names), `include_str!`/`include_bytes!`/`include!` of a literal path, a child module's `impl` blocks through the module declaring it, a crate root through every use of its crate (re-exports resolve past it), and a package's `build.rs` through its crate roots. `#[cfg(test)]` modules are test code and aren't flagged. Packages the selection's own rules mark for a path (a determinator path rule naming the crates that read it) count as affected. When a package that can't be affected lists the file's package as a dependency but imports none of its code, the finding names it: remove the dependency. A binary gets its own advice: a package of its own. Only Rust files are flagged: what reads a script or a page inside a crate is out of the graph's sight. An example or benchmark, a target of its own, affects no test: the move is a path rule. It names the selected packages none of whose tests reach the file, and their test files. A file compiled only under a `cfg` no test build sets (`#[cfg(kani)] mod proofs;`) can affect no test, its own package's included: the move there is a path rule in the selection, not a restructure. The graph doesn't see files read at run time or other packages' binaries a test runs, hence moderate, not observed: check before moving code. At most 2 files per package and 10 in all, most changed first. With `--test-timings junit.xml` (nextest's JUnit report) it also says how many of the selected tests' seconds the unneeded packages take.

### `module_co_change`

Purpose: spread. Support: observed.

This repository's history: modules (manifest directories) whose code changed together in 5 or more commits covering at least half of the less changed one's; on its directory, naming the other. On wicket, changes spanning more modules took more turns and more reading after the first edit. Merge, or move what they share into a module of its own.

### `split_point`

Purpose: reading. Support: observed.

This repository's history at function level: for large, often changed files (the 10 most changed), the groups of functions that never changed in the same commit, each changed in 3 or more; split between them. Sweeping commits (more than half the functions) are left out. `of N commits read`: the commits these groups rest on, from the file's last 100 non-merge commits, without the sweeping ones. Function spans per file version are cached in `~/.cache/footprint/spans`.

### `two_way`

Purpose: reading. Support: weak.

Agents read the two-way neighbours of a changed file (it depends on them and they on it) more often than its direct dependencies: in 9 of 11 SWE-Gym repositories (typically 2–4 times), and 3.7 times on wicket (37% against 10%, research note 09). Names the other files; cut one direction or merge. A Rust module and the modules it declares are not two-way neighbours, and neither are files that import each other only in `#[cfg(test)]` code. On wicket a change cost more tokens the more two-way neighbours its files had (+0.28 beyond its size; research note 10).

### `hub`

Purpose: spread. Support: not shown.

Dependents didn't predict change spread or SWE-Gym agents' cost; on wicket alone, a change cost more tokens the more dependents its files had (+0.26 beyond its size; research note 10).

### `cycle`

Purpose: spread. Support: not shown.

Cycle size didn't predict agents' cost consistently.

### `churn`

Purpose: rework. Support: observed.

This repository's history.

### `untested`

Purpose: rework. Support: weak.

Files with more test code were fixed later less often (wicket).

### `complex_function`

Purpose: reading. Support: not shown.

A function with many branches for its length: branches (cyclomatic) in the repository's top 1% (at least 10), and more branches per line than the repository's median. Tasks changing such functions took more turns and tokens beyond the functions' length and the task's and repository's size (SWE-rebench, 243 tasks, +0.17; +0.28 outside Python, within noise in Python; `fp mine tokens`, research note 08). On wicket, changes touching such functions were also more often fixed later by a bug fix (+0.21 beyond the change's size; not shown on microforge, with few fixes; `fp mine waste`, research note 10). Cognitive complexity and exit points predicted nothing once length was held, and complexity didn't predict reading or rework, except in Beads, where the changed functions' cognitive complexity predicted later fixes (+0.14 beyond the change's size and date; research note 20; barely in five agent-built Rust workspaces (the craft workspaces, note 19)). `fp review` says a function grew by comparing it with its old version: a name found once on both sides is the same function (a name found more than once, closures or functions defined twice, is paired by tokens, whatever the functions are), and the closures of one function (all named alike) are paired by their tokens, the most alike first, at least half of the longer one's. A closure with no old version reads "new function": one that more than doubled, one rewritten, and one under 50 tokens that was edited at all (it has no tokens to pair by; an unchanged one pairs by its counts). With too many closures of one name to compare by their tokens (about 20 million word steps: 2,000 short callbacks, all edited, or 300 closures of 150 branches), none is compared and the edited ones read "new function". The opposite case: a function's only closure, replaced by another, is still compared with the old one and can read as grown.

### `paired_state`

Purpose: rework. Support: moderate.

Paired operations (open and close, lock and unlock, begin and end on one object) in the repository's top 5% (at least 2). In five agent-built Rust workspaces, changes to such files were fixed later more often (+0.12 beyond the change's code files, lines and date; 2,220 merged pull requests, research note 19) and closed unmerged more often (+0.06); on SWE-bench guarded pairs went with agents failing (note 15); +0.04 in Beads and −0.04 in bun (notes 20, 21): pooled over those five studies it is +0.05 ±0.03, confidently above zero by a hair (0.001 at 90%), so it decides verdicts, though weakly (`priors.toml`). Outcomes measured on the same or overlapping changes (one sample) count as one study. Keep each pair in one function or behind a guard.

### `swallowed_errors`

Purpose: rework. Support: strong.

Errors discarded unhandled (Rust `let _ =` other than `write!`/`writeln!`, `.ok();`; Python `except: pass`; empty TS/JS `catch`; Go `_ =`) in the repository's top 5% (at least 3). Changes to such files were fixed later more often: Beads +0.16 beyond the change's size and date (835 merged pull requests, note 20), the craft workspaces +0.06 (note 19); in bun they drew more review-bot findings (+0.10, note 21).

### `config_gates`

Purpose: rework. Support: strong.

Configuration or feature gates in the repository's top 5% (at least 3): a change has to hold under each. Beads +0.18 for later fixes beyond the change's size and date (note 20), the craft workspaces +0.05 (note 19); bun +0.07 for review-bot findings (note 21).

### `external_io`

Purpose: rework. Support: weak.

Calls to databases, processes, the network or files in the repository's top 5% (at least 5). Changes to such files were fixed later more often in Beads (+0.14 beyond the change's size and date; note 20) but not in the craft workspaces or bun (+0.01 each; notes 19, 21). Pooled, the research is too mixed for it to decide `fp plan`'s or `fp review`'s verdicts (`priors.toml`); it shows as a note. Keep the I/O at the edges, apart from the logic.

### `wide_change`

Purpose: rework. Support: strong.

A change (not a file; for `fp review`) touching more code files fails and is fixed more often: SWE-bench agents fail 42% of one-file fixes, 72% of two-file and 85% of three-or-more, also with lines held (note 18); later fixes and review findings follow code files in the craft workspaces, Beads and bun, and review rounds in AIDev (notes 18–21). The packages a change spans add nothing once its files are held. Per line, larger changes cost less (note 18): know the files a change needs before starting rather than splitting it.

### `undeclared`

Purpose: health. Support: fact.

A fact about the code.

## Notes in `fp plan` and `fp review`

`fp plan` and `fp review` print findings they hold for reference as notes, named by the
kinds in the table above, and notes never decide the verdict. `new_symbols` is a
`fp review`-only note that is not an overview finding: the change brings in at least five
names its changed code files did not use before, and more per changed line than three in
four of this repository's changes do (from `fp calibrate`; without a calibration, a studied Rust project's
0.13 per line). The overview's words are in
[metrics.md](metrics.md#words-on-the-overviews-first-screen).
