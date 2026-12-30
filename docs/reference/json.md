# JSON output

The fields of what fp prints as JSON. What each command does is in [commands](commands.md).

## Before a branch's first commit

Before the branch's first commit, `fp --json` sets `history` and `history_summary` to `null`, and
`measured.commits` is `null`. In `fp plan --json`, each file's `partners` and
`weak_partners` and the change's `with_partners` are `null`: their values are unknown,
not zero or empty. In both `fp plan --json` and `fp review --staged --json`,
`stale_calibration` is `null`: without history, fp cannot tell whether a calibration is stale.
After the first commit, the field is omitted when there is no stale-calibration warning.

## Repeated rules

In `fp --json`, a repeated rule
([note 33](../research/33-repeated-rules.md)) is an expression in two or more functions of one
language. TypeScript (with TSX) and JavaScript (with JSX) count as one language. The same
expression in two other languages is not repeated. `overall.repeat_groups` counts the rules,
each language's apart, and a file's `repeats` lists its places: places of one rule have the same
`rule` number. Two languages may each have a rule with the same `pattern`.

## fp review

Before the first commit on a branch, `fp review --staged --json` sets `missing_partners`
to `null`: there is no branch history from which to find usual partners, rather than an empty
list of known partners.

## fp couple

`--json` prints, with `schema_version` 1 (fields are added within a version, never changed or
removed):

```json
{"schema_version": 1, "base": "main",
 "branches": [{"name": "BR1", "files": ["src/a.rs"]}, ...],
 "pairs": [{"a": "BR1", "b": "BR2", "score": 0.84,
            "signals": [{"kind": "shared_files", "strength": 0.84,
                         "reasons": ["both change src/a.rs (different lines)"]}]}]}
```

`pairs` has one entry for each pair of branches, in the order given (`a` before `b`);
`signals` lists the ones that fired, strongest first, and is empty at score 0.

## fp plan

Each entry of `files` may have `studying`: what the measures
[being studied](../explanation/evidence-levels.md#being-studied) say about the part, all of
them (the text prints at most three). The other fields do not depend on it.

```json
{"kind": "near_copy", "level": "being_studied", "function": "records", "line": 135,
 "places": [{"path": "src/a.py", "line": 40, "function": "load_rows"}],
 "rate": {"readings": [{"right": 1, "of": 1, "on": "pairs in the projects the cut was made for"},
                       {"right": 2, "of": 20, "on": "pairs in other projects"}],
          "note": "docs/research/37-advice-on-copies.md"}}
```

`kind` is `near_copy`, `repeated_rule` or `unused`; a repeated rule also has
`expression_line`, and unused code has no `places`. `rate` is `null` where nobody has checked
that kind in that language. Near-copy figures are separated by language; each combines the relevant pairs from the draws described in note 37.

## The rows of fp calibrate --dump

Each dump row has
`change_measures`, read from the history for the dump only (plain `calibrate` and `validate`
don't pay for it): what the change did to duplication and dead code. `clone_pairs_added`
counts the pairs that became copies with an end the change added or edited (a moved, renamed or
split function adds none, nor do two copies split the same way); `clones_added` counts the
functions in them (a new function through any such pair, an edited one only through a pair with
a function that was there before: one pasted function is one);
`edited_any_clone_group` says whether it edited any function that had a copy; `copies_missed`
(and `copies_left_out`, the places) counts copies of an edited function that were not edited in
the part they share with it (`clone_groups_edited` and `clone_groups_with_member_left_out` count
the groups); `literal_cases_unread` counts the edits of a number or string whose copy's
literals could not be read. Kept apart from these, for the small repeated rules
([note 33](../research/33-repeated-rules.md)): `repeats_added` counts places of a repeated rule in
the result that weren't in the same matched function at the parent (a copied rule adds its new
place, a moved function or rule adds none, and a rule edited to another repeated rule adds its
places; literals are blanked in the rule, so editing a literal of one place adds none);
`repeat_places_added` lists up to 20 of them. `repeats_missed` counts groups of a repeated rule at
the parent that the change edited in some places and not in others, and `repeat_places_left_out`
lists up to 20 of the places left out. A place counts as edited when its rule expression is gone
from the matched result function or has another literal text there; a group with no unchanged place
left, or one changed only by deleting the function, is not missed. `dead` has `added` and `orphaned` (definitions now dead that were
new, or reached before), `became_test_only`, and `added_low` and `orphaned_low` for those whose
name also appears in a string; it is `null` when the change touches no Python, TypeScript,
JavaScript, Rust or Go file or turns a package or crate from application into library or back
(the roots move). Names come
with the counts, at most 20 of each list (the counts are the whole): `pairs_added`, the pairs
`clone_pairs_added` counts as `new` (the function the change wrote or edited) and `like` (the
one it resembles), each `{path, name, line}`, with `similarity`, `run` (the most tokens of an
unbroken run the two share) and `tokens` (of the shorter), the same numbers `fp --json` gives a
copy, the most alike (`run` over `tokens`) first, then by path and line; and in `dead`,
`added_defs`, `orphaned_defs` and `became_test_only_defs`, each `{path, name, line, kind,
confidence}` (`name` has its owners', `Class::method`; `confidence` is `null` for a definition
only tests reach; low ones are listed and marked), by confidence, then path and line; and in
`repeat_places_added` and `repeat_places_left_out`, each `{path, function, line, end_line,
pattern}` (`pattern` is the rule's hash as `fp --json` prints it in a file's places), by path,
function and line. `repeat_places_left_out` has the place's lines in the result. The
order doesn't depend on threads. The whole `change_measures` is `null`, with a line on stderr,
when the change could not be measured. These are numbers for research, not advice: in the only
reading so far (one reader, wicket and thefuck, [note 36](../research/36-change-measures.md)) 7 of the 9
`copies_missed` places and all 4 `dead.added` places were wrong.

Each dump row also has `clone_history`: what later changes did to the pairs of copies that
changes left out (`copies_left_out`). A pair is watched from the change that left its copy out
and gets an id (`pair`, numbered in the order pairs are left out in the dump). That change's
event has `left_out: true` and the result places of the copy and of the edited function
(`copy`, `edited`, each `{path, function, line}`). Every later change that edits, renames or
moves either function adds an event with the same `pair`, their places in its result (`null`
when deleted) and `copy_changes` and `edited_changes`, lists of `edited`, `moved`, `renamed`
and `deleted` (in that order). A pair whose function was deleted stops there; a pair with no
later event had neither function touched. `edited` and `renamed` compare a function's clone
tokens (with literal text kept) and its name, and `moved` its file; a pair whose function is no
longer in the clone search (too large, too plain or a test) stops there without an event.
`deleted` means the change's function matching found no result for it. History is followed
only over consecutive rows: when a row is skipped (a change with no code, one over the file
cap or one sampled out) or a change could not be measured, the pairs watched before it stop;
the next row starts from the pairs it leaves out itself. Only `--dump` keeps this history.

Limits of `change_measures`, as the review of the first version found them: (1) A file with a line
fp's parser couldn't make sense of is still measured (the parser recovers around it), and the
numbers can then be wrong with no sign in `change_measures`. In `fp review --json` the changed
file with such a line on the result side is named in `unvouched` (`parse_error`, the first line); a
dump row shows nothing at all. (2) A file renamed and edited at once is
a deleted file and a new one, whose definitions are matched only when their text is identical: a
dead function in it counts as `dead.added` although it was dead before. (3) Lines and paths: `copies_left_out` has the line the copy has at the
parent; `pairs_added`, the `dead` lists and both repeated-rule places lists have the lines of the
result. Paths in `fp review
--json` are as the other paths of that output (absolute when `--root` is given or fp runs from a
subdirectory, relative to the repository otherwise); those of a dump row are relative to the
repository. (4) `calibrate --dump` writes its scratch tree of snapshots under the temporary
directory and removes it at the end and on an error; killed by a signal (Ctrl-C) it leaves it
there, as `fp mine tokens` does. (5) Repeated-rule places use the same matching of functions as
copies (`src/change.rs`); a function too short or too plain for the clone search is matched by the
same file and name, so a moved short function with another name can count as new places. A
changed literal is told apart by an exact hash that keeps literal text, not by the rule's blanked
pattern.
