# A small name-quality trial

`fp` now measures **identifier uses**, not whether a name is actually meaningful. It counts
identifier nodes as the locality walker does: chiefly expressions and types, but also some
assignment targets (not definition names, import clauses or member names). Which parameters count
differs by grammar (a Python parameter with a default and Go parameters are not counted; plain
Rust and TypeScript ones are). After trimming underscores and lowercasing, a name of at most two characters is *short*;
common short forms (`i`, `j`, `k`, `x`, `y`, `z`, `id`, `db`, `os`, `sys`, `re`, `io`, `ui`,
`ip`, `ok`, `on`, `to`, `of`, `in`, `as`, `if`, `is`, `at`, `or`, `no`, `up`, `do`) are not
counted as opaque, and `self`/`cls` are excluded. This is a convention list, not a dictionary
or an assessment of intent. It has no entry for import aliases
such as `np` or `pd`, or for the usual short names of Go and Rust (`r`, `w`, `t`, `n`, `e`, `T`),
so those count as short. Per function `opaque_name_share` is the short non-conventional
share of its uses, or null with none. File `opaque_name_share` weights each use within a
function span by 1 and each use outside by 3, excluding inline-test spans; `name_scope_weight`
is the weighted denominator. A weighted mean combines files. `fp show`, JSON and `fp mine join`
expose the measure; it is not a finding or a recommendation.

**Scope is only the lexical location of the use**, approximated by function line spans; a use
in a class body is outside a function. The parser does not resolve the binding or determine
its visibility. In particular a global used inside a function gets weight 1, and declarations
and member names are not measured. A short conventional name can still be poor and a long name
can mislead. The weight of 3 and the exemption list are exploratory choices, not calibrated
impact or a proven link to outcomes. Line spans can overlap in nested functions, and
function-level figures include uses in their nested spans. These limitations matter before
comparing unrelated languages, styles or projects.

## Clean/messy check

The bundled `clean-vs-messy` 2026-12-17 package contains two pairs of invoicing apps; the
checker reads their `invoicing/` trees without executing them. `scripts/clean-messy/check`
combines file shares using `name_scope_weight`. On the package, the exploratory measure is:

| pair | clean weighted short uses / all | messy weighted short uses / all |
| --- | ---: | ---: |
| small | 0 / 1,193 (0.0%) | 167 / 1,090 (15.3%) |
| large | 311 / 20,375 (1.5%) | 790 / 21,149 (3.7%) |

Both pairs separate in the intended direction. These are two constructed examples with other
changes mixed in, not an independent estimate of false positives or a causal test. The rule and
weights were explored against these examples, so the separation is in-sample. The clean/messy
checker reports the row; the value alone should not be used as a threshold.

## Misleading name versus body

A separate narrow trial, `scripts/name-quality/mismatch-trial`, parses Python source with the
standard library and never imports the source being read. It flags a return expression whose
names mention a rate/ratio/percent when the function name includes total/fee/amount/price/
discount without a rate word, or whose expression mentions `net` when the function name
contains `total`. It is a lexical heuristic: multiplication by a rate can produce an amount,
and a total can legitimately include net. A nested function's returns are also read as the outer function's,
so one body can be reported twice. Its `--self-test` is synthetic; to repeat the trial,
pass the large messy `invoicing/` directory and two project source trees with `python3 -I`.

On large messy it raised 11 hits: manual comparison with `docs/degradations.md` and the bodies
found two of the three documented traps (`get_discount`, `invoice_total`), missed
`calc_reminder`, and produced nine other hits not identified as misleading in this trial.
The latter include `early_payment_discount_on` (an amount calculated using a percentage),
`price_for_margin` and `total` returning `net + tax`; `cost_of_skipping_discount` is ambiguous
and counted as a non-trap rather than asserted correct. This is 9/11 non-trap hits on this
constructed app, not a population false-positive rate. On microforge at
`379fea9fdbdde12186884a6d710860f33d85b74e` and wicket at
`c63a8f48bd49e1b4c3e5299fb24ee81d75e395c8`, the Python-only trial produced zero hits among
3 and 51 Python files respectively; this is not evidence of specificity for their predominantly
non-Python code. No files failed to parse.
We did not add this misleading-name rule to fp: the trial is too noisy and misses a known trap.
