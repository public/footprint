# Duplication fixture: a partial rule trace

This is a static inspection of the pinned clean and duplication trees described
in [note 40](40-single-degradations.md), not an estimate of general accuracy.
It does not execute dataset code. Reproducing the two package hashes and running
`fp --json --no-history --no-agents` on each tree's `invoicing` directory with
footprint at `fc300b0` yields the totals in note 40: 403 versus 398 function
clone lines, 16 groups in each, and 81 expression groups with 210 lines in each.
These are newly reproduced reports, not preserved individual report rows from
the historical run. The output also reports 39 versus 40 cloned functions.

Paths below are relative to `invoicing/`; line numbers are from the duplication
tree unless marked clean.

| Intended rule | Observed function-clone evidence | Expression evidence and limit |
|---|---|---|
| Tax rounding | `tax/calculation.py:tax_lines` (62), `credit_notes/credit_note.py:_credit_tax_lines` (241), `orders/order.py:_order_tax_lines` (744), and `subscriptions/renewal.py:_renewal_tax_lines` (203) form all six pairs, each 58 compared tokens and 1.0 similarity. The first exists in clean too; the other three are added. | No repeat place is reported in these four functions. The rounding expression has no public field or named constant, required by the subtree filter. |
| Used days | `subscriptions/proration.py:days_used` (12), retained by the generic `unused_amount` (31), and the three new functions `_pause_unused_amount` (510), `_plan_unused_amount` (516) in `subscriptions/subscription.py`, and `_deferred_unused_amount` (220) in `reporting/deferred.py` all show zero compared tokens and no function copies. | No repeat place is reported in these functions. The copied `days_between(period_start, on)` has no operator or public field or named constant, required by the subtree filter. |
| Open balance | `payments/balances.py:is_open` (22) has zero compared tokens; the new expressions live inside `reporting/aging.py:aging_report` (77), `payments/dunning.py:reminders_due` (67), and `reporting/statement.py:_open_items` (101). None has a function-clone pair in the duplication report. | None of the new balance expressions is reported as a repeat place in these three functions. `reminders_due` does have an unrelated repeat place at line 80; its existence is not evidence that the balance rule matched. The copied `amount > 0` has no public field or named constant, required by the subtree filter. |

Zero compared tokens means these functions were not compared by the function
clone detector; it does not by itself explain the expression detector, which
extracts subtrees separately. The function tokeniser discards bodies below 50
normalised tokens (`src/clones/tokens.rs`, `src/clones/mod.rs`); zero is not a
measurement of their exact token counts.

The net change is not just the new tax group. In the clean report,
`reporting/statement.py:_open_items` (101) pairs with
`reporting/aging.py:aging_detail` (119), similarity 0.964, and
`payments/dunning.py:reminders_due` (67), similarity 0.946. Both pairs are
absent in duplication. The clean report assigns these three functions 6, 8 and
15 clone lines, respectively; the duplication report assigns them zero. The
four tax functions add six lines each. Thus 24 added and 29 lost lines account
for the net five-line decrease. The statement and dunning functions were edited; aging_detail was not. This
comparison alone does not identify which detector gate removed either pair. Function-clone line totals count distinct covered lines per file, not
pair counts; these functions have disjoint line ranges.

To reproduce, verify the SHA-256 hashes in note 40 for `single-degradations`
2026-12-29 and the `clean-vs-messy` 2026-12-17 archive SHA-256
`7b7ab1b3af382cd42fcb256804a3fdd32cf0d563f0a6842b04685c6e966281ee`,
unpack them as data, and run the above
command against `variants/large-clean-codebase/invoicing` in the latter and
`variants/duplication/invoicing` in the former. Inspect `overall`, each
function's `compared_tokens`, `copies` and `duplicated_lines`, and each file's
`repeats`. Exact attribution of the lost pair gates remains open; equal group totals
alone cannot settle it.
