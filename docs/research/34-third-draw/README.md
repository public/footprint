# Third draw: raw material (fp-vz0)

Produced by `run.sh` with fp-vz0's binary (sha256 in `fp-binary.sha256`; the binary is a debug build
of a commit since rewritten, which no commit of this branch has the sources of: the branch was
rebased onto a newer main afterwards. A reviewer's debug build of 53234e9 gives the same two item
lists, `glances.items.txt` and `mkdocs.items.txt`, byte for byte), default settings, no `roots`,
from the root of a full copy of each commit without its `.git` (`tar` of the checkout). Items are
`path:line:name:kind:confidence`, all confidences.

| project | commit | files in ls-tree | files in the copy | items (high+medium / low) |
|---|---|---|---|---|
| borgmatic | 09fc3845fc6ac9c08edc69ee7463e3d34973490b | 577 | 577 | 1 / 18: passed over (fewer than 12) |
| glances | 6760b25a4d91b06728e1c844759fde6cdc9377ef | 957 | 957 | 45 / 6 |
| mkdocs | 2862536793b3c67d9d83c33e0dd6d50a791928f8 | 280 | 280 | 18 / 1 |

mkdocs is the next in the plan's list. pip 4a58567 and mitmproxy 484d8a5 (`*.check-items.txt`)
are a check that the rules work, not precision: their `git archive` has all the files of
`ls-tree` (1102 and 1288, one a symlink), so no second run was needed.

The draw (`draw.py`, seed 78): glances has 45 items at high or medium, so 20 are drawn
(`glances.draw.txt`); mkdocs has 18, so all are judged (`mkdocs.draw.txt`). Low items: drawn
apart, up to 10 per project, not counted (borgmatic's 18 low items are not part of the figure).
