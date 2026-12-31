# Copy and dead-code exposures

The research extractor of [note 51](../../docs/research/51-copies-study-plan.md): what each
first-parent change of a repository met at its parent. It reads the history only; nothing after a
change is used to say anything about it, and it computes no outcome. `fp` itself is unchanged.

```sh
python3 -I -B scripts/copy-exposures/extract.py REPO HEAD OUT [--since UNIX] [--until UNIX]
```

`HEAD` is a full commit id; `--since` and `--until` bound the commit time (`since <= time < until`).
`OUT` is written only if the whole run succeeds and passes `check.py`. A git failure stops the run.
It builds [`examples/copy-exposures.rs`](../../examples/copy-exposures.rs) with `cargo --offline`,
so fetch the dependencies once first. `python3 -I -B scripts/copy-exposures/check.py OUT` checks a
file again. The same head, period and build give the same bytes. The file holds paths and function
names of the measured repository: treat it as that repository's code.

The functions, pairs, matching between a change's two versions, "left out" rule and dead-code sweep
are those of `fp calibrate --dump`'s change measures (`src/change.rs`,
`src/change/exposures.rs`).

## Schema `fp-copy-exposures/1`

JSON lines: one `header`, one `change` per first-parent commit (oldest first), one `end` with their
number (a file without it is cut short). `check.py` is the exact list of keys and types.

`header`: `schema`, `fp_version`, `head`, `since`, `until`, `shallow`.

`change`: `change` and `parent` (full ids; the parent is the first), `time` (commit time), `merge`,
`status`, the change measures `copies_missed`, `literal_cases_unread`, `edited_any_clone_group` and
`clone_groups_edited`, and `exposure`. The last five are null unless `status` is `measured`:

| status | meaning |
|---|---|
| `measured` | |
| `no_code` | no code file fp measures changed |
| `root` | no parent (also the oldest commit of a shallow clone) |
| `failed` | the code could not be measured; the reason goes to standard error |

A **function** is `path`, `name` (qualified), `ordinal` (which of that name in the file), `line`,
`end_line`, `language`, `test`, and `tokens` as the clone search counts them (null if it does not
read the function). Places are the parent's.

`exposure`:

- `members`: the edited functions that had a copy, each with its `partners`: `function`, `state`,
  `edited` (any of its tokens changed), and the pair's `run` and `tokens`. States: `omitted` (in
  `copies_left_out`), `co_edited` (edited in the shared part too), `not_needed` (the edit asks
  nothing of it by the measure's rules), `gone` (not found in the result), `unread` and
  `unaligned` (unknown).
- `omitted`, `co_edited`: those partners, each once. Two edited copies of each other are each in
  `co_edited`.
- `missed`: `true` with an omitted copy; `false` without; `null` if unknown.
- `removal`: `pairs` of the parent, with an end in a changed file, that are not pairs in the result:
  `member_deleted`, `shared_call` (both now call the one project function `callee`, or one now
  calls the other), `diverged` or `ambiguous` (a member can't be followed, or a call can't be tied
  to one function). `removes_copies` is `true` for either of the first two, `null` if none is but one is
  unknown. A move or rename that keeps the pair is not listed.
- `dead_at_parent`: for each changed file the parent had, `status` (`measured`, `unsupported`,
  `parse_error`) and, if measured, `definitions` (`path`, `name`, `line`, `kind`, `confidence`,
  `allowed`: kept by configuration). `incomplete` says some file of the parent did not parse.
- `candidates`: null unless a copy was omitted. The parent's functions the change did not edit that
  share language and test flag with an omitted one and have its tokens within a factor of √2, each
  with `clone`: `none`, `untouched_group` (a copy, neither it nor any function it copies edited) or
  `edited_group`. Where each lies and how often it changed before is left to the matching step
  (paths, and git history before the change).
- `unknown`: why something above is null (`parse_error:PATH`, `unread`, `unaligned`, `removal`).

## Limits

- The clone search reads no test code and no function under 50 tokens (nor mostly-data or very
  large ones). So `test` is always false here, note 51's test-code split finds nothing to split,
  and comparators just under the size band's floor are missing for copies of under about 71 tokens.
- `shared_call` reads the calls of the parse tree and ties a name to a project function only if a
  bare call has one free function (not a method) in the caller's file, or one it imports (Go: in
  its package), or the call is qualified by a method's owner or a function's imported module.
  Types, re-exports and import aliases are not resolved: what can't be told is `ambiguous`, or
  `diverged`. Read it as evidence, not proof.
- `members` follows the measure: an edited function left too short for the clone search, or
  deleted, is not one, and `missed` is then `false`, not `null`. `removal` still lists its pairs.
- `missed` is null on any parse error in a changed file, which is stricter than `copies_missed`.
- A function now too short for the clone search is followed by its name; unnamed functions
  (`<anonymous>`) or repeated names that cannot be told apart give `ambiguous`.
- The measure's own faults carry over: note 36 found `copies_missed` right in 2 of 9 places, and
  definitions used only by generated code or a build script count as dead.

## Tests

`cargo test --test g2 copy_exposures` (a synthetic history with known answers, checked against the
schema) and `python3 -I -B scripts/copy-exposures/test_check.py`.
