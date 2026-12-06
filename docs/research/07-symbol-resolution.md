# 07: Would full symbol resolution help fp?

*Research note for fp-ktb, 2026-12-06. Scripts: `scripts/symbol-research/`. Raw output stays in
local scratch: paths, spans and counts only, no source text.*

**Question.** fp resolves imports to files (tree-sitter and one resolver per language). Full
symbol resolution would map each reference to the function, type or constant it names,
methods included, by driving each language's analyser (rust-analyzer, pyright, tsc, go/types)
or an index format (SCIP, LSIF, stack-graphs). Would that make fp's findings better supported or
more precise, and is it worth what it costs? The deciding test is whether symbol-level reach
predicts what agents read better than file-level reach.

## Summary

- **Symbol-level reach does not predict what agents read.** On pydantic (82 SWE-Gym tasks),
  reads before the first edit landing in files other than the changed ones fell 94% in fp's
  file-level reading list. Only 6% fell in the definitions the changed functions use, 8% with
  their callers added, and 6% with two hops. Inside the changed files, the definitions the
  target functions use held 13% of the non-target lines read, while making up 11% of those
  files' lines: barely better than chance. On moto (161 tasks) the result is the same: 87% of
  other-file reads fell in fp's list and 2% in the definitions used plus callers.
- **Agents read in file-shaped windows, not by symbol.** OpenHands agents view 21 to 41 lines
  at a time (median, moto and pydantic), and 42–45% of ranged views continue the previous view
  of the same file. Within files the agents opened, a function the change references was read
  13% of the time and an unreferenced one 10% on pydantic. On moto the rates were 13% and
  11%, and 8% and 9% more than 100 lines from the change.
- **The cost is two to three orders of magnitude.** rust-analyzer indexing wicket (`scip`)
  took 7 min 9 s of wall time on a loaded host, 589 s of CPU and 6.2 GB of RSS. It also ran
  50 build scripts and 32 proc macros, writing 607 MB of build output. fp reads the same tree
  in 0.86 s with 156 MB. Each language needs its own analyser, its own toolchain and, for
  TypeScript and Go, its dependencies installed.
- **Recommendation: don't build general symbol resolution.**
  - Without an analyser, settle fp-vln with item-level edges through crate roots, which
    tree-sitter already sees: wicket-store's 41-file cycle falls to 3 files with `lib.rs` taken out, as a ceiling.
  - Leave symbol-level affected tests (`over_selection`) as the one open case, decided by the
    experiment at the end.

## Method

**Data.** SWE-Gym's OpenHands runs (GPT-4o and Claude 3.5 Sonnet) in a database fp mined
earlier (`fp mine trajectories --into-db`, 2,251 runs in 11 repositories), with each instance's
reference patch (`gold.jsonl`) and base commit. Two repositories were chosen for where their
reading goes. In pydantic, 65% of placed pre-edit reading is in other files, which tests
cross-file reach (`wide_reach`, `two_way`). In moto, 57% falls in the changed files outside
the changed functions, which tests same-file reach (`unfocused_reads`); figures from
`fp mine context --ranged-only`, run earlier.

**Prototype** (`scripts/symbol-research/symreach.py`, jedi 0.20.1, pure Python, no
install beyond two wheels). For each instance:

1. Export the base commit; take the patch's old-side changed lines, as `fp mine context`
   does; the *targets* are the innermost functions holding them (the top-level statement for a
   change outside any function).
2. Resolve every name used in each target with jedi `goto` (following imports). Plain names
   and attribute names (`x.attr`, `self.m()`) are counted apart: tree-sitter and fp's
   `locality.rs` already see plain names; only attributes need inference. Definitions inside
   the project, outside the target, form **Y1**, each as the span jedi gives (a class is its
   whole body). **Y2** adds what those functions use in turn (at most 80 per instance).
   **Callers** are grep hits of each target's name that jedi resolves back to the target, each
   as its enclosing function.
3. fp's file lists, from `fp show --json` at the same tree: **F1** is the changed files plus
   their direct dependencies; **F2** is fp's reading list (dependencies within 2 hops plus
   direct dependents), the list `fp mine reads` scores.
4. For each run: the lines it read with a range (editor views with a range, `sed -n`, `head`;
   grep spans left out) before its first edit to a file that existed, minus the target lines.
   Each line is placed in each set. Also counted: ranged reads anywhere in the run of files it
   never edited (their base-commit lines stay valid), and a **control**. Among the function
   units of files the run read, compare the read rate of those the targets reference with
   those they don't, overall and more than 100 lines from any target.

**Win criterion, set before the results.** Symbol-level resolution is worth building for
reading findings if all three hold:

- Y1 or Y1+callers covers at least half of the other-file lines that F1 covers, while
  listing at most a third of F1's lines.
- Referenced functions are read at least twice as often as unreferenced ones in the same
  files.
- Attribute references, the part tree-sitter can't do, carry at least a quarter of the
  covered lines.

## Results

### Where agents' reading falls (measured, Python, SWE-Gym)

| | pydantic | moto |
|---|---|---|
| instances (one run each) | 82 (all) | 161 of 343 (time-boxed: the first 95 by id, 4787–5478, and 66 from the 201st, 6308–6868) |
| runs with ranged reads before the first edit | 43 | 68 |
| non-target lines read: changed files / other files | 44% / 56% | 80% / 20% |
| **other files'** lines read that fall in: | | |
| Y1, definitions the targets use | 6% (1% without classes) | 1% (1%) |
| Y1 via attribute names only | 1% | 1% |
| callers of the targets | 2% | 1% |
| Y2, two hops | 6% | 1% |
| F1, changed files' direct dependencies | 46% | 51% |
| F2, fp's reading list | 94% | 87% |
| same, ranged reads over the whole run, files never edited: Y2+callers / F1 / F2 | 8% / 53% / 98% | 11% / 63% / 98% |
| **changed files'** non-target lines read in Y1 (same-file definitions used) | 13% | 13% (2% without classes) |
| Y1's share of the changed files' lines (what chance would give) | 11% | 6% |
| median lines listed per instance, other files: Y1 / Y2 / F1 / F2 | 146 / 342 / 6,606 / 23,222 | 0 / 0 / 3,528 / 18,351 |
| pooled precision (lines read / lines listed): Y1 / F1 / F2 | 2.2% / 1.0% / 0.6% | 0.9% / 0.3% / 0.1% |
| other files read, file level (whole-file views too): in Y2+callers' files / F1 / F2 | 32% / 50% / 86% | 20% / 47% / 83% |
| control: referenced vs unreferenced functions read, in files the run read | 13% (of 92) vs 10% (of 3,720) | 13% (of 126) vs 11% (of 7,303) |

The other-file rows rest on few runs: 34 pydantic runs and 22 moto runs read ranged lines in
other files before their first edit (7,321 and 1,821 lines, pooled). The three heaviest runs
supply 2,152 and 1,067 of them. Without those three: Y1 8%, F1 51%, F2 91% on pydantic; Y1 3%,
F1 48%, F2 97% on moto. Per run, the medians are Y1 0%, F1 40% (pydantic) and 30% (moto), and
F2 100%.

None of the three criteria holds in either repository:

- On pydantic, Y1 lists 6% of F1's other-file lines and covers 13% of what F1 covers (6
  points of 46). On moto it lists 0.8% and covers 2% (1 point of 51).
- Per line listed, Y1 is read more than F1: 2.2% against 1.0% on pydantic, 0.9% against 0.3%
  on moto. Nearly all of that comes from plain names (6 points against 1 for attributes), so
  it is a ranking signal that tree-sitter's names can already give. Coverage falls far more
  than precision rises.
- Referenced functions are read 1.3 times as often as unreferenced ones on pydantic (13%,
  95% interval 6–20%, of 92, against 10%) and 1.2 times on moto (13%, 7–19%, of 126, against
  11%). That is not twice.
- Attribute references add at most 1 point.

On moto, most targets use nothing defined in other project files (median Y1 is 0 lines).
Its 13% inside the changed files comes from whole-class spans (2% without them). A class span
takes in the methods read beside a target; which classes those were was not measured.

**What jedi resolved.** pydantic: of plain names used in targets, 8% resolve into the project,
53% are locals or parameters, 24% outside (standard library, libraries) and 14% unresolved. Of
attribute names, 32% resolve into the project and 43% stay unresolved: Python's dynamic
attributes. moto: plain 6% in the project, 68% local, 13% outside, 13% unresolved; attribute 30% in the project, 52% unresolved. A stronger analyser
(pyright) would resolve more attributes. What those would add is unmeasured; the only hard
ceiling is F1's coverage. The case that better resolution would not reach the criterion rests
on the control (referenced functions are hardly read more than others in the same files) and
on the paging below, not on a bound.

**Why.** Take the 12 pydantic runs that read most in other files before their first edit. In 7
of them, most of those lines were outside the changed files' direct dependencies, and in 4 of
those 7 none were inside them. One run, inspected by hand, shows the pattern: the fix is in
`json_schema.py`, and the run first pages through
`type_adapter.py` in 50-line windows (lines 1–350): that is the entry point the issue names, a
dependent of the changed file, not something the changed function uses. Two habits make
reading file-shaped rather than symbol-shaped:

- agents follow a path from the issue's entry point down to the change (*locating*, seen in
  the run inspected), which fp's F2 catches through dependents and two hops;
- they page through windows (median 41 lines on pydantic, 21 on moto; 45% and 42% of ranged
  views continue the previous view of the same file).

### What it costs (Rust measured on wicket; the rest estimated)

| Language | Tool | Speed on a wicket-sized repository | Offline | Install | Failure modes |
|---|---|---|---|---|---|
| Rust | rust-analyzer `scip` | **measured**: 7 min 9 s wall (host load ~25 on 16 cores), 589 s CPU, 6.2 GB RSS, 80 MB index, 607 MB target dir; fp: 0.86 s, 156 MB (wicket main, 901 files, 3.3M lexical tokens) | only if every crate is already in the cargo registry (`cargo metadata`) | `rustup component add rust-analyzer`, 41 MB, matched to the toolchain | runs build scripts and proc macros: it executes the repository's code, which fp never does (unsafe on untrusted clones such as SWE-bench's); logged 1,217 error lines on wicket (928 of one index-construction kind) and still exited 0; cfg-dependent code resolved for one cfg set |
| Python | jedi (lazy, per query) | **measured** for the prototype's queries: median 1.5 s per instance on pydantic, 2.4 s on moto (only the targets' names, not a whole index; about 8 ms per name) | yes | two wheels, 5 MB (36 MB unpacked) | 43–52% of attribute names unresolved |
| Python | pyright / basedpyright, scip-python | estimated: tens of seconds to minutes for a whole index of a large repository | in-project yes; library types need the environment installed | Node.js plus the package (tens of MB) | dynamic attributes, missing environments |
| TypeScript | tsc / tsserver, scip-typescript | estimated: minutes and GBs for a large monorepo | needs `node_modules` installed for library types | Node.js plus `typescript` | project-references and path-alias configurations; JS without types |
| Go | go/packages + go/types, scip-go (scip-go's repository not checked) | estimated: fast (seconds to a minute) | needs the module cache filled (network) unless vendored | the Go toolchain, ~250 MB | build tags (one set at a time); cgo |
| any | stack-graphs (tree-sitter rules, no build) | n/a | yes | n/a | its GitHub repository is archived (last push 2025-09-09); as far as recalled, rules for Python, TypeScript and Java only, not Rust or Go |

**How the graphs would coexist.** Any symbol graph would sit beside the file graph, never
replace it: fp's 20 ms hook, its half-second `fp check` and its four-language overview depend
on not building anything. A symbol index would be an optional input, made per commit (by CI
or a nightly job) and cached by commit. It would be keyed by (file, span), so every symbol
edge also folds into a file edge, and findings would keep speaking in files. Where the index
is missing or stale, fp would fall back to the file graph. That is four integrations, each
with its own toolchain, to keep working.

## What it changes, finding by finding

| Finding or measurement | What symbol data would change | Evidence now |
|---|---|---|
| `wide_reach` (strong), reach | "a change can pull in N tokens" would count the definitions used, not whole files | **Overturns the symbol version**: reading follows files on fp's list (94%), not the definitions used (6–8%). Keep reach at file level. The 79% figure (code reads in the list) stands; its wording "agents read a change's dependencies" should say dependencies *and dependents*, at file level. |
| `two_way` (moderate) | two-way at item level would drop file pairs whose items don't really loop | Not tested directly. Agents read in file windows, so a file-level loop is what they meet; no reason to expect item-level to predict reading better. |
| `cycle` (not shown), fp-vln | cycles through a crate root would split into item-level edges | wicket-store's 41-file cycle is 3 files with `lib.rs` taken out of the graph. That is a ceiling, not what item-level edges would give: where an item defined in `lib.rs` (`Ledger`'s methods) calls back into modules, the loop is real at item level too. On current fp, re-exports are already followed: the cycle comes from items *defined* in `lib.rs` (`now`, `Ledger`, `StoreError`, `QUOTA_HOST`) that 48 of 103 modules use. The same holds in wicket-cli (51 → 8), wicket-console (32 → 22) and wicket-core (11 → 10); wicket-control's 29 doesn't change. `use crate::Ledger` already names the item, so item-level edges through the root need no analyser. |
| `unfocused_reads` (observed) | could say which of the non-target lines read are definitions the change uses | **Overturns that explanation**: same-file definitions used hold 13% of non-target reads on pydantic against 11% by chance (13% against 6% on moto, but 2% once whole-class spans are left out on moto). The reading in a changed file is proximity and paging, not dependency. The finding's advice (split only where parts change apart) stands. |
| split points (branch fp-spl-split-points-4) | none needed | Built from function-level co-change in history: no resolution involved. |
| `over_selection` (moderate), affected tests | "can't be affected" could be decided per item (a change to `store::close` affects only tests reaching `close`) | **The one case symbol data could strengthen.** The outcome is CI time, not agent reading, so the paging result doesn't apply. It needs Rust (rust-analyzer, measured above), and cfg handling. Unmeasured: how many tests it would drop. |
| hop cost, `co_change`, `module_co_change` | none | History and module boundaries; resolution plays no part. |
| locality (imported/local names) | methods (`self.x`) and Go sibling files would count | `health`-level metrics that didn't predict cost (`imports_function`, not shown); not worth an analyser. |
| mapping read ranges to symbols | `fp mine` could say which symbols agents read | The prototype did this with jedi at query time, cheaply, for research. It doesn't need to be in fp. |

## Recommendation

- **Don't build general symbol resolution.** The finding it was meant to sharpen most,
  reach, gets worse at symbol level on measured reads. The cost is about 500 times fp's
  run time on Rust, executing the project's code, and four toolchains.
- **Do part of it without an analyser (fp-vln).** Give edges into a crate root (or an
  `index.ts`, or an `__init__.py`) the item names their `use` already carries. Count a cycle
  through the root only when an item defined there uses the importing module back. Report hub
  cycles apart until then.
- **The cheapest experiment that would decide the rest (`over_selection`).**
  - Index wicket once with rust-analyzer (`scip`, 7 minutes).
  - For the last 100 commits on main, compute the tests a change can affect at item level,
    from changed functions to the tests whose call graph reaches them.
  - Compare with fp's file-level affected tests and with the determinator's selection.
  - If item level drops under 10% more test files than fp's file level already does, close
    fp-ktb. If it drops much more, a nightly index for Rust test selection only is worth a
    design.
- **Wider reading data would only matter if it showed symbol-shaped reads.** These are
  OpenHands runs from 2024-era models, which page through files. Agents that read by symbol
  (through an LSP tool, or `grep -n` then a narrow view) could behave differently. The
  prototype can be rerun on any `fp mine` database with gold patches, for example the
  mini-swe-agent runs of note 06.

## Limits

- One harness (OpenHands), two models, two Python repositories, one run per instance. Many
  runs view whole files, which have no range and are left out of the line-level numbers
  (counted at file level).
- Targets come from the reference patch, not from what each run edited.
- A run that never edits a file that existed has all its reads counted as before the first
  edit; `fp mine context` drops such runs.
- jedi gives a class's whole body as its span, which inflates Y1 (hence the "without classes"
  column). It misses dynamic attributes, and callers through attributes; grep caps at 150
  hits per name.
- fp's file lists come from the fp installed on 2026-12-06 (built from main).

## Reproduce

```sh
# jedi and parso wheels from PyPI, unzipped into scripts/symbol-research/lib/
python3 -I scripts/symbol-research/symreach.py --db swe.db \
    --clone CLONES/pydantic__pydantic --gold gold.jsonl --fp fp --out pydantic.jsonl
python3 -I scripts/symbol-research/summarise.py pydantic.jsonl
fp --json --no-history --no-agents WICKET > wicket.json
python3 -I scripts/symbol-research/scc.py wicket.json wicket-store wicket-cli
CARGO_TARGET_DIR=... /usr/bin/time -v rust-analyzer scip WICKET --output index.scip
```
