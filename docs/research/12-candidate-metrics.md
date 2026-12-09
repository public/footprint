# 12: Candidate metrics, brainstormed

*Research note, 2026-12-09. A deliberately speculative brainstorm (Alex asked for one) of code
metrics that might predict what changes cost agents: tokens, turns and time, and difficulty (CI
failures, send-backs, later fixes). Nothing here is measured. It is a list to draw from, each
with why it might matter to an agent (which reads through tools with limited context, finds
code by grep and names, and checks its work with tests). C, M, H: cheap, moderate, hard to
compute. Already measured or being added (notes 01 to 11, fp-mcd, fp-4pz, fp-4u8, fp-w41) are
left out.*

## Naming and greppability

1. **Name ambiguity** (C): per identifier a function uses, how many places define the same
   name. `handle` or `new` greps to hundreds of hits; agents open the wrong ones.
2. **Grep precision** (M): per exported symbol, the share of word-boundary grep hits that are
   really it (against resolved references). Noisy greps cost tokens every search.
3. **Dynamic names** (C): identifiers, routes or events built from strings (`getattr`,
   `obj[key]`, reflection, format strings) per kLOC. Callers invisible to grep get missed.
4. **Stale names** (M): symbols renamed in history whose old names live on in docs, comments
   or strings. Agents follow them into dead ends.
5. **Synonym spread** (M): clusters of near-names for one concept (`user`/`account`/`member`).
   A search for one misses code written under another.
6. **File and symbol name agreement** (C): the share of files whose main item matches the file
   name. Agents guess paths; each miss is a `find`.

## Locality of understanding

7. **Semantic read radius** (H): definitions a reader must visit to know the types and
   behaviour of what a function calls, through traits and interfaces, not imports.
8. **Dispatch fan-out** (M): implementations behind each trait or interface call. Go to
   definition fails; the agent reads all of them.
9. **Far constants** (C): literals defined many files away, or magic values repeated. One copy
   changed, the others missed.
10. **Read-window overflow** (C): the share of a change's relevant lines in files beyond an
    agent's default read window (about 2,000 lines): partial reads, re-reads, offsets.

## Implicit coupling

11. **String-keyed coupling** (C): the same literal (config key, event, column, CSS class,
    header) in two or more modules with no import between them: a contract that compiles and
    breaks at run time.
12. **Schema mirroring** (M): one shape repeated across layers or languages (Rust struct, TS
    type, SQL migration, OpenAPI). A field added in one needs edits nothing links.
13. **Registration indirection** (C): decorators, `inventory`/`linkme`, DI containers, plugin
    registries, import side effects. New code that never runs, and no static reason why.
14. **Hidden initialisation order** (C): global mutable state, `static mut`, lazy statics,
    module-level side effects.
15. **Co-change without an import** (C): pairs that change together often but have no path in
    the dependency graph: the coupling an agent can't discover by reading imports.

## Test feedback loop

16. **Narrowest test cost** (M): time or build size of the smallest test target covering a
    file. Every verify turn pays it.
17. **Test distance** (C): path distance from code to its tests (same file, sibling, separate
    tree, e2e only). Hard-to-find tests get duplicated or skipped.
18. **Assertion strength** (M): exact-value assertions against "doesn't panic", `is_ok` or
    snapshots. Weak tests pass bad edits that review or a later fix catches.
19. **Golden files** (C): tests against stored output. A correct change fails until the agent
    finds and updates them.
20. **Flaky exposure** (M): past rerun or fail-then-pass rate of the tests a file affects.
    Agents chase phantoms and "fix" correct code.
21. **Test seams** (C): mocks, fakes and `cfg(test)` hooks per function. Behaviour lives in
    fakes the agent doesn't update.

## Build and tooling friction

22. **Rebuild blast radius** (M): packages recompiled when the file changes.
23. **Configuration combinatorics** (C): `cfg`s, features, build tags and env gates touching a
    file. The local build covers one combination; CI another.
24. **Generated or build-script code** (C): files generated, or depending on `build.rs`,
    protobuf, macros or ORM schemas. Agents edit the output, or can't see the source.
25. **Gate gap** (M): CI checks with no single obvious local command. Agents push untested.

## Types and contracts

26. **Type opacity** (C): parameters and returns that are `any`, untyped, `interface{}`,
    `serde_json::Value`, `dict` or plain strings. No compiler as a cheap oracle.
27. **Domain types** (C): newtypes and enums per primitive parameter. Mistakes become compile
    errors on the first turn.
28. **Unchecked invariants** (C): comments with "must", "never", "before calling" and no
    assertion or type behind them.

## Documentation

29. **Comment drift** (M): comments in hunks whose code changed and the comment didn't.
30. **Orientation** (C): an AGENTS.md, CLAUDE.md or code map, and the share of modules it names.
31. **Boundary docs** (C): doc comments on exported items against internal ones; agents read
    signatures and docs before bodies.

## Errors, concurrency, time

32. **Error-path share** (C): a function's tokens spent on error handling, and the error types
    crossing a boundary. Agents get the happy path right and the mapping wrong.
33. **Swallowed errors** (C): `catch {}`, `let _ =`, `.ok()`, bare `except`.
34. **Panics in code** (C): `unwrap`/`expect`/`panic!` outside tests.
35. **Async and lock surface** (C): locks, channels, spawns, awaits per function; locks held
    across `await`.
36. **Time and randomness** (C): `now()`, sleeps and RNG without injection: slow or flaky tests.

## Conventions

37. **Pattern variance** (H): for recurring tasks (an endpoint, a command, a migration), how
    many structurally different ways the repository already does it. Agents copy the nearest.
38. **Sibling symmetry** (M): whether parallel modules have the same shape.
39. **Unwritten rules** (M): review comments that recur with no lint behind them.

## History and agents

40. **Fix-up rate** (C): "fix", "fixup", "revert" commits touching a file within days of a change
    (a difficulty label rather than a predictor).
41. **Review rounds per file** (M): from the forge's reviews (a label too).
42. **Knowledge concentration** (C): the share of recent changes by one author or session.
43. **Re-read rate** (C): the same range read again within a session, from agent records.

## Odd ones

44. **Line noise** (C): very long lines, minified code, data blobs and base64 in source.
45. **Edit-anchor uniqueness** (C): the share of a file's lines that occur more than once.
    Exact-string edit tools fail on a non-unique old string; the agent retries.
46. **Near-clones** (M): token-level clones across files. A fix lands in one copy.

## What could test each

Ranked by what can check them, not by a guess at promise (a second review of the list,
2026-12-09):

| Bucket | Items | Note |
|---|---|---|
| From facts fp holds, against labels it records | 15, 23, 24, 44, 1, 17, 16, 19, 22 | 23: fp reads Rust cfg gates; 24, 44: its machine-written check; 1: against bytes returned by searches. 15 on code files only, or `changes/`, docs and code maps dominate |
| Cheap syntax-tree counts, like nesting depth | 28, 32, 33, 34, 35, 36, 26, 27, 31, 6 | label: later fixes. 26, 27 are near-constant in Rust: test them on the token study's Python tasks. 35 on wicket's channel code |
| One pass over string literals | 3, 9, 11 | |
| Need a record fp may not keep | 45, 20 | 45 needs failed edits (the hook keeps failed checks only); 20 needs reruns |
| Need symbol resolution (fp-ktb) | 2, 7, 8 | 1 gives most of 2 without it |
| Repository-level, or labels too thin here | 30, 25, 37, 38, 39, 5 | the token study's repositories, not four local ones; 37 has about 20 send-backs on wicket |
| Labels, not predictors | 40, 41, 43 | 40, 41 are `fixed_later` and `sent_back`; 43, re-reads, is computable now from read ranges: build it first, as a target |
| Length restated | 10 | ruled out |
| Moderate, no strong view | 4, 12, 13, 14, 18, 21, 29, 46 | |

Missing from the brainstorm: **concurrent branches per file**, how many open branches touch a
file at once (wk-1052 documents the merge cost on wicket; the audit log has it, and queue
drops become the label once microforge's mf-em5 lands).

Labels to test against: re-reads, failed edits, test runs and fix loops from agent records;
CI failures, send-backs, review threads and later fixes from `fp mine outcomes`.
