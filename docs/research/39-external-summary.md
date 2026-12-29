> **Origin:** External summary supplied to the project, 2026-12-29; unverified and not evidence of a result.

# 39: External summary and ideas

This is a record of an outside summary, not a review of the cited tools or a new measurement.
The descriptions, comparisons and proposed controls below have not been independently checked
against their sources here. The links into our notes identify related work, not confirmation of
every claim in the summary.

## Summary received

Footprint combines static structure, dependency graphs, git history and optional agent activity,
using evidence labels and a relative ranking in estimated agent turns. It reads Python,
TypeScript/JavaScript, Rust and Go. It includes overview, planning, review, checking, calibration,
inspection, coupling and validation commands, plus hooks. It stores local data under `.git/fp`,
the relevant XDG directories and temporary storage. It does not itself make network requests;
subprocesses such as git or optional data-fetching commands may do so. Calibration and research
coverage, shallow history and parse errors limit what can be vouched for. See the current
[commands reference](../reference/commands.md) and [decision model](../explanation/decision-model.md)
for the maintained description.

The summary names adjacent work on churn and code health (CodeScene), architecture and design
(ArchUnit, Designite, NDepend, ast-metrics), static analysis (Semgrep, CodeQL, SonarQube,
Clippy, Ruff and golangci-lint), and agent telemetry and deterministic gates. These names are
comparisons suggested by the summary, not endorsements or verified equivalences.

## Ideas and their status here

| Area | Idea in the summary | Relationship to these notes |
|---|---|---|
| Graph and API | Fan-in/out, strongly connected components, surface and caller diversity, I/O ratios | Related graph and state measures are discussed in [14](14-state.md); not every proposed ratio is studied. |
| History | Windowed or change-point churn; author and agent entropy; recency-based ownership | Related candidate measures are listed in [12](12-candidate-metrics.md); the specific proposals are not established there. |
| Co-change | Normalize partner relationships and adjust for how often a partner changes overall | **New idea:** partner-baseline adjustment. The partner cutoff is studied in [31](31-partner-cutoff.md), not this adjustment. |
| Verification | Test/code co-change and assertion density | Related test measures appear in [13](13-every-metric.md); assertion density is not established by that note. |
| Verification | Changes touching no test | **New idea**, not studied in this form here. |
| Outcomes | Revert, amend and retry conditioned on task and diff | Related outcomes and agent motifs appear in [10](10-waste.md) and [29](29-agent-motifs-design.md); the proposed conditioning is not established. |
| Controls | Adjust for size, age, language, layer and diff; hierarchical Bayes | Size and other adjustments are discussed in [13](13-every-metric.md) and [18](18-change-size.md); the full proposed model is not studied. |
| Placebo | Shuffle outcomes to check calibration | **New idea**, not studied here. |
| Validation | Temporal splits, decay or change points, matched comparisons and difference-in-differences | A time-ordered validation is described in [23](23-walk-forward-validation.md); the other proposed comparisons are not established by it. |
| Agent data | Stratify by model, harness and task; account for censoring and mechanical follow-ups | Related limitations are discussed in [10](10-waste.md), [15](15-agent-failure.md) and [29](29-agent-motifs-design.md); the full proposal is not studied. |
| Use | Avoid Goodhart effects by pairing file limits with fan-out, co-change and duplicates; keep unvouched results visible; favor precision for gates and probabilistic advice otherwise | Related evidence and caveats are in [13](13-every-metric.md), [31](31-partner-cutoff.md) and [32](32-clone-detection.md). The combined policy is not studied. |

The summary also suggests consulting the named projects and their original publications before
making comparisons or implementing a proposed measure. These are leads for future work, not a
claim that a metric improves outcomes.
