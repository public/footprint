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
