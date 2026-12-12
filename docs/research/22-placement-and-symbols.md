# 22: Edit placement and symbol diversity

*Research note, 2026-12-12 (fp-6v1.7). Three sources: SWE-bench Verified (500 tasks; outcome:
share of 175 submissions failing; package `swe-bench-verified` 2026-12-10), AIDev's corrected
sample (441 agent pull requests touching code; outcome: review rounds asking for changes;
package `aidev-sample` 2026-12-11) and wicket's history (791 changes on main, 331 fixed later;
`fp calibrate --dump`). Exploratory.*

**Question (Alex).** Does it matter how far apart a change's edits are within a file? And how
many distinct names a change, or the files it touches, involves: are more diverse files harder,
and do more diverse changes go wrong more?

**Measures** (now in fp: `fp mine tokens` scores them, `fp calibrate --dump` writes them):

- per change, from its diff: `hunks` (separate edits), `hunk_span_max` (first to last edit in a
  file), `hunk_gap_max` (the largest gap between two), `hunk_span_rel_max` (span against the
  file's lines), `symbols_changed` (distinct identifiers in the changed lines), `new_symbols`
  (added identifiers the file didn't use);
- per file, worst over the files touched: `vocabulary` (distinct names used) and
  `name_diversity` (distinct names per 100 uses).

## Results

Partial rank correlations beyond the change's code files and lines; SWE-bench and wicket also
hold hunks (for the placement and symbol measures) and wicket packages and date; the file
measures hold file size.

| Measure | SWE-bench failed (±0.09) | AIDev review rounds (±0.10) | wicket later fixed (±0.07) |
|---|---|---|---|
| symbols changed | **+0.11** | +0.03 | **+0.10** |
| new symbols | **+0.09** | +0.06 | **+0.08** |
| hunks | +0.09 | +0.03 | +0.08 |
| span, first to last edit | −0.07 | −0.02 | +0.03 |
| largest gap | −0.02 | +0.02 | 0.00 |
| span against file length | −0.09 | 0.00 | −0.05 |
| file vocabulary | +0.02 | −0.06 | −0.01 |
| file name diversity | +0.02 | +0.02 | −0.04 |

- **Diverse changes go wrong more.** The distinct names a change touches, and the new ones it
  introduces, predict failure, review rounds and later fixes beyond its size in all three
  sources (+0.03 to +0.11): each near the noise level alone, the same sign and size in each. On SWE-bench, tasks
  changing 3 to 12 lines fail 33% with 5 or fewer distinct names changed, 46% with 6 to 8 and
  50% with more.
- **Where in a file the edits fall doesn't matter** once how many there are is known: span and
  gap add nothing, and span against the file's length leans the other way.
- **Diverse files aren't harder:** vocabulary and name diversity predict nothing beyond size.
- **The number of separate edits** carries a little (+0.03 to +0.09): breadth again, as files
  (notes 18 to 21) and now names.

**Scanner.** The AIDev and wicket figures are from fp's identifier scanner after a fix: the first
version read text inside multi-line strings and nested template literals as names. Rerun with
the fix, symbols changed and new symbols moved by at most 0.01; SWE-bench's figures came from a
separate scan that stripped strings and docstrings.

## For fp

The thread is breadth: how many different things a change touches, in files, in edits and in
names, while the shape and vocabulary of the code don't predict. `fp review` notes a change bringing in
more new names per changed line than the repository's 75th percentile (wicket's: 0.13); the
measures stay in fp whatever the output does with them.
