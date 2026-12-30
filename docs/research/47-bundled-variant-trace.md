# Flat and god variants: what moved in one fixture

This is a static comparison of the pinned trees in [note 40](40-single-degradations.md), not a causal experiment or a general detector assessment. No dataset code or agents were run. Recompute the JSON reports with `fp --json --no-history --no-agents` at footprint `fc300b0` on the clean, flat and god `invoicing` directories; see note 40 for package identifiers. Graph cycle indices refer to the report's file list. The reports reproduce clean/flat cycle counts 2/1 and clean/god function-clone lines 403/361.

## Flattening and cycles

The clean report has two multi-file cycle components: `orders/conversion.py`, `orders/order.py`, `orders/validation.py`; and `subscriptions/changes.py`, `subscriptions/renewal.py`, `subscriptions/subscription.py`. The flat report has one, `invoice.py` and `models.py`. The generator puts the order files into `orders.py` and the subscription files into `subscriptions.py`, rewriting imports among grouped modules. Thus the original multi-file components cannot remain the same multi-file components in that representation. The surviving component is different; a drop in the reported count is not evidence of improved architecture. The generator also moves other modules, rewrites imports, removes module docstrings and renames a colliding private function. This bundled comparison does not isolate a single edit's effect on cycles.

## God workflow edits and clones

Comparing unique pairs in the two reports gives two clean pairs absent in god and no new pairs:

| Clean pair | Clean comparison | God edit and reported result |
|---|---|---|
| `payments/ledger.py:Ledger.record_invoice` / `Ledger.record_credit_note` | 95 tokens, 0.937 similarity; 11 and 13 covered lines | The two methods become calls to `_post_operation`; their former bodies are moved into its branches. Both wrappers report zero compared tokens and zero clone lines. |
| `rendering/invoice_text.py:render_invoice` / `render_order` | 63 tokens, 0.968 similarity; 9 and 9 covered lines | `render_invoice` absorbs header and conditions helpers; it reports 154 compared tokens and no copy of `render_order`. The report does not identify which comparison gate caused the pair to disappear. |

The 24 plus 18 covered lines lost account for the 42-line drop. The report counts distinct covered lines per file; these functions occupy disjoint ranges. This is not proof that the underlying work or its duplication vanished.

The expression report also falls from 81 groups to 79. Two patterns vanish and none appears: `49719c77b16055a2` at clean ledger lines 111 and 130 (the customer checks) and `9e0e102f0e46c125` at lines 117 and 134 (the number-membership checks). Both clean pairs occur in the two separate ledger methods above; the corresponding checks move into separate branches of the single `_post_operation` function in god. The repeat detector requires occurrences in at least two distinct functions, so these two placements alone cannot form a group. Other surviving patterns move between functions as helpers are inlined or dispatched; identical group totals do not imply identical locations.

Other edits include dispatchers, helper moves and lazy imports, and the complexity count rises from 13 to 16. No independent effect of any one of these changes is established by the aggregate contrast.

A future agent-cost comparison would also bundle layout, naming, imports, docstrings and workflow changes with measured size or complexity. Differences in cost could not be attributed to flattening, a particular metric, or god functions alone without a separate design controlling those changes. The fixture's visible tests and historical tasks, and their limits, are described in note 40; they do not establish full behavioral equivalence.
