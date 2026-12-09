# 11: The held metrics, measured again

*Research note, 2026-12-09. Commands: `fp mine join` (100 sampled changes per repository, the
edited files' metrics before each change) and `fp mine report`, fp at main 5be790d; note 08 for
function-level cost. Repositories: wicket, microforge, footprint (Rust), ma (TypeScript),
ytmusicapi and MemPalace (Python); four more timed out.*

**Question.** fp-a8o held five metrics for data: the size measure, cyclomatic against cognitive
complexity, parameters, definition span and external ratio. What does the data say, and what
follows?

## Numbers

ρ with the file's lines (~size) and, beyond the change's lines and the file's lines, with how
far the change spread (beyond size); per repository, wicket / microforge / footprint /
MemPalace / ytmusicapi / ma (noise 0.09 to 0.27).

| Metric | ~size | Beyond size |
|---|---|---|
| bytes | 0.99 / 0.99 / 1.00 / 1.00 / 1.00 / 0.89 | −0.11 to +0.03 |
| lexical tokens | 0.98 / 0.97 / 0.97 / 0.98 / 0.90 / 0.60 | −0.00 to +0.14 |
| mean definition span | 0.94 / 0.93 / 0.86 / 0.85 / 0.68 / 0.43 | −0.13 to +0.08 (ma +0.50, n = 27) |
| max cognitive complexity | 0.66 / 0.13 / 0.75 / 0.41 / 0.33 / 0.55 | −0.12 to +0.12 |
| mean external ratio | 0.11 / −0.35 / −0.24 / −0.14 / 0.06 / −0.04 | −0.01 to +0.10 (ma +0.30) |

Per function, against agents' tokens per task beyond the functions' length (note 08, 243
SWE-rebench tasks): branches (cyclomatic) +0.17, +0.28 outside Python; cognitive complexity
+0.12, within noise; parameters +0.03; exit points −0.07.

## What follows

Nothing is dropped. Six repositories and about 100 changes each can't show a metric carries
nothing: a null result here lowers what fp claims for a metric, not whether fp measures it.
Only measures that are structurally one thing are duplicates: bytes, lines and lexical tokens
(ρ 0.89 to 1.00), all of which stay as facts, with findings measuring size in tokens of code.

- **Branches** (cyclomatic) now stand beside cognitive complexity everywhere: a file's
  `max_branches`, `fp check --max-branches`, and a column in the mining reports. They are what
  carries evidence so far (note 08, and rework on wicket in note 10).
- **Cognitive complexity, parameters, definition span, external ratio** are kept and
  re-measured as data grows (cloud sessions' transcripts, more repositories, the outcome rows of
  `fp mine outcomes`). Definition span tracks size in four of six repositories but not in ma or
  ytmusicapi, so it isn't a structural proxy.
