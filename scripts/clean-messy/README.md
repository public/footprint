# clean-messy checks

`check` runs `fp --json` on the clean and messy variants of the `clean-vs-messy` package (over
each variant's `invoicing/` directory, without tests) and prints, for each degradation, the
metric that should be worse on messy, both values, and `pass`, `fail` or `no metric yet`.
Expectations live in the one `EXPECTATIONS` table in `check`; the metric beads of the epic
change a row there.

The package is untrusted data. Unpack it into its own empty directory, and run Python with
`-I` from the repository so nothing from the package can be imported; the script only passes
the source directory to `fp`, which parses it.

```sh
scripts/datasets/get clean-vs-messy 2026-12-17 data/clean-vs-messy
python3 -I scripts/clean-messy/check data/clean-vs-messy --fp "${CARGO_TARGET_DIR:-target}/release/fp"
```

The default package is `data/clean-vs-messy`, and both the small and large pairs are checked
every time. Use `--fp` (or the `FP` environment variable) to choose the fp binary; build a
release one with `cargo build --release --locked` and pass
`${CARGO_TARGET_DIR:-target}/release/fp` if `fp` on `PATH` is not current.

To check the single-degradation variants, pass the two variant directories (or `--clean` and
`--messy`). `--size small|large` selects the matching ground truth if the path names do not
say it:

```sh
python3 -I scripts/clean-messy/check \
  variants/small-some-degradation-clean-codebase \
  variants/small-some-degradation-messy-codebase \
  --size small --fp "${CARGO_TARGET_DIR:-target}/release/fp"
```

`ground-truth.json` beside the script lists, per size, the duplicated rules and dead items
from `docs/degradations.md`, checked against the code of both variants. The check prints how
many ground-truth items fp reports as found, and names the missed ones and the rules marked
not expected. Any disagreement found between the document and the code is recorded in that
file (and printed by the check). This is not a CI job: it needs the package.

Duplication row: the check reports `overall.duplicated_lines` and the clone groups. Large
messy shows more duplicated lines than large clean (six pairs of tax-rule functions). The
small app has no function copies in the degradation document; fp reports one pair of
`__post_init__` validators in small messy (the inlined SKU call of S8 makes their called names
equal). That is a known false match (see ground-truth.json), so the small row fails its tie.
Ground-truth "found" matches the names of functions with copies against rule names and
markers, so it can over-count.

Small repeated expressions row (fp-78w.10): `overall.repeat_groups` and `rule_lines`, kept apart
from the function clones: expressions that occur in two or more functions, with the paths of
fields collapsed to their end. Messy should show more groups than clean on both sizes. The
ground-truth "found" count for duplicated rules takes the functions of both rows together and
matches by name, so it over-counts; the groups themselves (`fp --json`, each file's `repeats`)
say which rule a group is. `scripts/repeats/sample` writes groups with their code to read.
