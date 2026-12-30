# Evidence levels

Each finding says how well it is supported. The findings and their labels are in the
[findings reference](../reference/findings.md).

*Observed* findings report what happened rather than predict it, and *fact* is a fact about the
code. The other labels come from the numbers: a finding's studies of its purpose's outcomes
(tokens and turns for a reading finding; later fixes, send-backs, changes requested, CI
failures, review findings and failures for a rework finding) are pooled into one strength, and
*strong* is confidently above zero from two or more studies that agree, *moderate* confidently
above zero otherwise, *weak* above +0.05 without confidence, and *not shown* measured with no
effect. The labels are revised as fp measures more: `priors.toml` holds the studies, and
[decision-model.md](decision-model.md) says how supports and verdicts are decided.

## Being studied

A line marked *studying* is a measure that fp can take correctly and that nobody has yet
studied: whether acting on it saves anything is not known. It is different from *weak* and
*not shown*, which are both results of a study; this is the lack of one. It is shown for
reference only, never to act on, and never changes a verdict or fails a check.

The figure on such a line is how often a reader who checked that kind of line agreed with what
it says (a copy worth looking at, code that really is unused). It says how often the measure is
right, not what it is worth. "Not checked yet" means nobody has checked that kind in that
language; a figure is never carried over from another kind or language. A measure under study
moves to one of the levels above when a study says where it belongs, or stays here with the
result written down.
