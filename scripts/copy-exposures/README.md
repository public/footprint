# Copy and dead-code exposures, following a function, and matching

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

The study's freeze manifest, the gate that holds a run to it and the exposure-only view of a
calibration dump are in [`HANDOFF.md`](HANDOFF.md).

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
- A file the result still holds but fp no longer reads (a generated header, lines too long, now a
  submodule or a link, or under one) says nothing about its functions. One of them is `unread`
  rather than `gone`, and a pair is `ambiguous` rather than `member_deleted`, with `unread` in
  `unknown`, unless its other function is gone from a file that was read.
- The same holds for a function the change may have **moved** into a file fp does not read: a code
  file it added or modified, and skips (by name, by content, by `export-ignore` or because it fails
  to measure), that newly has a function of that name or a copy of it (or
  that can't be parsed whole, for any function of its language), or a deleted file whose exact
  bytes it put at such a path, in any extension. That is a reason not to call it gone, not proof it
  is the same function: `removes_copies` is `null` even if it was in fact deleted. A file that
  already held the function before is no such reason. **Not seen:** a move that also edits the file
  into an extension fp does not know, one that renames and rewrites the function, and one into a
  file the change leaves untouched; these still read as deleted. When a function is gone, the
  skipped files are parsed whole to look for it, which is slow for a large minified bundle.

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
- `missed` is null on any parse error in a changed file, which is stricter than `copies_missed`,
  and when a pair went `unread`.
- A function now too short for the clone search is followed by its name; unnamed functions
  (`<anonymous>`) or repeated names that cannot be told apart give `ambiguous`.
- The measure's own faults carry over: note 36 found `copies_missed` right in 2 of 9 places, and
  definitions used only by generated code or a build script count as dead.

## Following a function

```sh
python3 -I -B scripts/copy-exposures/follow.py REPO END OBSERVED REQUESTS OUT
```

Follows chosen parent functions, omitted members and comparators alike, through the first-parent
history up to `END` (a full commit id), one snapshot's matching at a time. `OBSERVED` is the Unix
time `END` was the head at. `OUT` is written as `extract.py` writes it. `REQUESTS` is JSON lines,
one per function, with no other keys:

```json
{"id":"…","start":"FULL_ID","path":"a.py","name":"f","ordinal":0,"line":1,"end_line":9,"until":0}
```

`start` is the snapshot the function is taken from (an exposure's `parent`), `path` to `end_line`
are as the exposure file names it, and `id` is yours, returned as given.

**Time.** `until` is exclusive, by commit time. A function is followed through the commits after
`start` up to the last one before `until` in first-parent order; a commit between them with a later
time (clocks disagree) is followed too and marked `in_window: false`. Nothing after it is read for
that function. If `OBSERVED < until` the follow-up is not complete.

**Edit.** A commit edits a function if its syntax differs: the parse tree of its lines, with the
text of its names and literals (strings and format specifiers in full), without comments, positions
or layout. So moving it, shifting its lines, reindenting it as a whole or commenting it is no edit;
any other token or nesting change is, including a local's name, a literal, a string's text (and so
the indentation inside a multi-line string; JSX text counts as it is rendered, so its line breaks
and indentation do not) and formatting that adds a token. This is finer than
`edited` in the exposure file, which reads the clone search's tokens (local names and literal values
there may not count).

A rename is no edit where it changes only the definition's name and what surely calls itself: a bare
call of a function outside any class, or a member of `self`, `cls`, `this`, `Self` or a Go receiver
in a method. If the other changes are only the old name becoming the new one somewhere that may or
may not be the function (`child.walk()`, a callback, `self.db.save`), `edited` is null: unknown.

It reads whole lines, so code sharing a line with the function counts. Decorators and attributes are
outside the function's lines: adding one is no edit.

### Schema `fp-copy-lineage/1`

A `header` (`schema`, `fp_version`, `end`, `observed`, `shallow`), one `function` per request in
their order, and `end` with their number.

`function`: `id`, `start`, `until`, `selected` (the request's `path`, `name`, `ordinal`, `line`,
`end_line`), `outcome`, `reason`, `commits` (first-parent commits followed, code-less ones
included), `last` (the place it was last found, or null), `stopped` (null, or the commit it could
not be followed through: `change`, `time`, `merge`, `in_window`) and `events`: each commit that
edited (or may have: `edited` null), moved or renamed it, with the same four keys, `edited` and its
new `place`.

| outcome | reason | meaning |
|---|---|---|
| `followed` | | found at the end of the follow-up, and the follow-up is complete |
| `removed` | `deleted` | no successor |
| | `merged` | it and another, similar, function became one |
| `ambiguous` | `duplicate`, `split` | moved or renamed, and another function holds it, or a piece of it, too |
| | `several_possible` | a short function, or one unnamed or sharing its name, that likeness does not settle |
| `incomplete` | `window_not_observed` | `OBSERVED < until`; the events seen are kept |
| | `start_not_on_history`, `not_found` | the request does not name a function of `END`'s history |
| | `parse_error`, `failed`, `unread` | a commit could not be measured |
| | `unread` | also the function's file is no longer one fp reads, it or a directory it is in became a submodule or a link (hidden from git's diff by `ignore` or not), or a commit that changed one seems to delete the function |

Removal stands even when the follow-up is not complete. Matching is the change measures' own:
same file and name first, then similar tokens anywhere among the commit's changed files, then same
file and name. So:

- A function renamed or moved and rewritten too much to be similar reads as `deleted`; one
  rewritten in place keeps its identity whatever is left of it. A wrapper left under the old name
  loses to the similar body elsewhere.
- One left in place is followed even if copies or pieces of it appear elsewhere.
- An unnamed function, or one of several of a name in a file, is followed only by likeness: rewritten
  too much it is `several_possible`.
- `split` compares tokens in order, so a large function can seem to hold a small unrelated one: a
  plain deletion may then read as ambiguous.
- Functions under 50 tokens or over 10,000, mostly data, or in tests are found only by name in the
  same file.
- A merge commit is one change against its first parent: the event carries the merge's id, not the
  branch commit's.
- A function moved to a file fp does not read (excluded, generated, another language) reads as
  `deleted`. Its own file ceasing to be read (a generated header, lines too long) is `unread`.
  A commit that also changes a submodule or a link is the exception: it is `unread`, which a mere
  pointer update beside a real deletion makes too.
- Whether a commit is a fix is not said here: join `change` to the history at analysis time.
- Edits confined to the part an omitted member shares with its copy are not told apart.

## Matching the omitted copies (H1)

```sh
python3 -I -B scripts/copy-exposures/match.py MANIFEST OUT [--seed N]
```

The blind matching step of note 51: no commit after a change is used to match it, and no message,
diff or outcome is read. `MANIFEST` is JSON lines, one project each:

```json
{"project":"…","repo":"/path","exposures":"/path.jsonl","history":null,"snapshot":0,"head":"FULL_ID","since":null,"until":null}
```

`exposures` is a file of `extract.py`, checked by `check.py` (so an added column, an outcome
included, is refused). Its header must say `head`, `since` and `until` as the manifest does. `snapshot` is the freeze's `T`: changes with
`T - 425 days <= time < T - 60 days` are matched, and the exposure file must cover that period.
`repo` gives the first-parent commit ids and times of `head`, nothing else. The file
must have exactly one row, whatever its `status`, for each of those commits within its `since` and
`until` (every one if neither is given), and none other; a shallow clone must reach back past the
period. So a period with commits left out is refused, not read as a quiet one. `OUT` is written
only if every project passes; the same inputs and seed give the same bytes.

### Pre-index history (`fp-copy-history/1`)

```sh
python3 -I -B scripts/copy-exposures/history.py REPO EXPOSURES OUT
```

Writes it for every omitted copy and candidate of a file of `extract.py`, checked by `check.py`
like the other two, and counts the unknown ones by reason on standard error. It builds
[`examples/copy-history.rs`](../../examples/copy-history.rs) as `extract.py` does.

A header (`schema`), one `function` per parent function (an omitted copy or a candidate), then `end`
with their number (`functions`). `parent` and `function` are exactly the exposure file's:

```json
{"record":"function","parent":"FULL_ID","function":{"path":"a.py","name":"f","ordinal":0,"line":1,"end_line":9},"from":"FULL_ID","born":false,"edits":[{"change":"FULL_ID","fix":true}]}
{"record":"function","parent":"FULL_ID","function":{"path":"a.py","name":"g","ordinal":0,"line":11,"end_line":19},"unknown":"ambiguous"}
```

`from` is the oldest first-parent commit the function was traced back to, `born` that it first
appears there, and `edits` every later commit up to `parent` that edited it (`fix` by fp's own rule
for commit messages). The producer vouches that the list is whole: if one commit's edit or fix flag
is in doubt, the function is `unknown`. The matcher refuses the file if a commit is not on the
first-parent history up to `parent` (the change itself and anything later included), or a record
names no such function. It counts the edits no more than 180 days older than the change, by commit
time; ancestry, not time, says what came before. History that is not `born` and does not reach back
180 days, or that ends at the edge of a shallow clone, is unknown.

#### How `history.py` traces

From `parent` back along the first-parent history, never forward. At each commit that changed the
function's file, the follower (below) is run from the commit to its parent, and a match counts only
if following it forward again leads back, with the same answer about the edit. It stops at the
newest commit that is, with every commit before it, older than 180 days before the change (`from`;
`born` false).

A function is `born` at a commit only if nothing before it can be it, and all of these hold:

- the follower finds no predecessor;
- its file had no function of its name before;
- no file has fewer functions of any name after the commit than before (so nothing was renamed or
  moved away in it);
- no line of at least 12 characters that a file or a function lost there is in it (so it was not
  split off or moved out of any file, parsed or not);
- no older commit within the window removed a function of its name, or took such a line.

The commit that created it is not an edit. These tests are strict on purpose: a commit that adds
one function and removes another leaves the new one unknown. Unknown is never zero.

| `unknown` | meaning |
|---|---|
| `ambiguous:…` | the follower's own doubts (`split`, `duplicate`, `merged`, `several_possible`, `one_way`: forward does not lead back), or a test of `born` failed (`name_was_there`, `another_name_left`, `lines_moved`, `removed_before`) |
| `edit_unknown` | a rename leaves open whether a commit edited it |
| `incomplete:…` | `parse_error` (also a path that is not UTF-8), `failed`, `unread` (also a commit that changed a submodule or a link, hidden from git's diff by `ignore` or not, or where the function's path was one or lay under one), `not_found` |
| `history_start` | it is in the first commit, and that is within the window: an import says nothing about the code's past |
| `shallow` | a shallow clone does not reach back the whole window, born or not: what it hides could show a move |

Its limits:

- It tells creation by what left the files. A rewrite from another language, code copied from
  outside the repository, an extraction that changes every line, or a function removed more than
  180 days before the change and written again, reads as new. So does a copy made while the
  original stayed, even if a later commit removes the original.
- Code outside any function that is wrapped into a new one in the same file is a creation: no
  function was there, whatever was fixed in those lines.
- A function renamed and rewritten in one commit is unknown, not traced.
- The follower's limits below apply to each step; a wrong match there is a wrong history.
- A merge is one change against its first parent, with the merge's message.
- Each exposed change walks its own 180 days (steps shared between changes are matched once), so a
  large history with many candidates is slow (every differing file of a walked commit is read). It has been run on synthetic repositories only, so
  how often a real function stays unknown is not known.

### What is matched

- **Exposed:** each omitted copy of a measured change that removed no copies. With `removes_copies`
  unknown it stays, marked `removal_unknown`. In first-parent order, one with the path and name of a
  member kept within 60 days is a repeat.
- **Candidates:** the change's `candidates` of the same language and test flag, tokens within a
  factor of √2, in the same place relative to the edited functions that left the member out (same
  file, else same directory, else elsewhere; the closest of them), and with known history in the
  same bin (0, 1, 2-3, 4+ edits) and fix flag.
- **Arms:** `comparators` from candidates in no clone pair at the parent; `untouched`, descriptive,
  from copies in no edited group (the extractor looks at direct copies only).
- **Draws:** up to 3 per arm. A path and name is drawn once per project and arm. Exposed rows draw
  in first-parent order, so a later change never alters an earlier set; within a set, candidates are
  ranked by a SHA-256 of the seed (20261231), project, change, arm, member and candidate.

### Output `fp-copy-matches/1`

An arm's `reason` for drawing nothing: `no_candidate_structural` (none of the language, test flag,
size and place), `candidate_history_unknown` (none with known history is in the member's bin, and
one not yet drawn has unknown history, so might be), `no_candidate_in_stratum` (the history of
every one not yet drawn is known, and none is in the bin) or `all_used`.

A `header` (seed, input hashes), one `set` per omitted member (the member, its `stratum`, a `reason`
if it is not matched, and per arm its `pool` sizes, `drawn` functions and `reason`), a `summary` per
project and pooled, and `end`. `summary.changes` and `summary.rows` count the attrition, each row
under its first reason; `arms.*.balance` has, for matched rows and their comparators (weighted by
one over the set's number), each matched variable's means and standardized difference (`smd` null:
no spread to divide by).

### Choices to confirm before the freeze

- Note 51 says neither whether the 60-day repeat window starts again at a repeat (here: no, it
  runs from the last member kept) nor what a member is across ordinals (here: path and name, so a
  file's `<anonymous>` functions count as one).
- "Without replacement" is read as above: by path and name, across snapshots, per arm.
- A change whose removal of copies is unknown is kept.
- Only exposures inside the period count for repeats: one just before it does not.
- With several edited functions, the closest one sets the relation.
- The commit that created a function is not an edit of it.

Open, and to be decided before the freeze (the code does as said here):

- **Clocks.** The period, the 60-day repeats, the 180 days of edits and the trace's stop all go by
  commit time, which can be out of order or wrong; only what came before what goes by ancestry. A
  shallow clone is taken to reach past the period if its oldest commit is older than it.
- **The 180 days' edge.** History that is not `born` counts as reaching back if `from` is exactly
  180 days older than the change, or older.
- **Anonymous identity.** A repeat and a draw without replacement go by path and name, so all the
  unnamed functions of a file (`<anonymous>`), and all of one name in it, are one.
- **Clone groups.** `untouched` rests on a function's direct copies, not on its whole clone group:
  a copy of a copy may have been edited.

Not done here: bots, authorship and pull requests (the exposure file has none of them), change size,
which changes are fixes, the clusters of the bootstrap, and the split of test code (the clone search
reads none).

## Tests

`cargo test --test g2 copy_` (synthetic histories with known answers, checked against the
schemas) and `python3 -I -B scripts/copy-exposures/test_check.py`. The matcher:
`python3 -I -B scripts/copy-exposures/test_match.py`.
