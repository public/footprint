# Research notes

These are working notes, including early ideas, negative results, hand checks and later
remeasurements. They are not a polished guide or a promise that every idea is implemented. Start
with the [decision model](../explanation/decision-model.md) and [findings reference](../reference/findings.md)
for what fp currently reports. Numbers in output, documentation and `priors.toml` refer to the
numbered notes below. Some numbers have more than one supporting file; there is no note 26.

## Methods and limits

The studies join static code measurements and dependency graphs to changes, later fixes, CI,
reviews or agent activity. Some compare within a repository or adjust for change size and other
factors; some are hand readings, tool surveys or proposals rather than outcome studies. Each note
states its own data, method and caveats. A correlation is not evidence that changing a metric will
cause an outcome. [Note 13](13-every-metric.md) discusses multiple comparisons and shared sources;
[notes 18–21](18-change-size.md) include subsequent measurements in other projects, and
[note 23](23-walk-forward-validation.md) describes a forward-in-time check.

Wicket and [microforge](https://github.com/public/microforge) are Rust projects whose histories
were studied. Some session transcripts, CI and review records, and prepared datasets are private or
not distributed here. The notes retain methods and results, but those studies cannot be fully
reproduced from this repository alone. Public datasets and their versions are identified in the
individual notes; availability and preparation differ between studies.

In fp, **observed** describes data from this repository rather than a predicted outcome. For a
pooled outcome estimate, **strong** means confidently above zero with at least two positive studies,
**moderate** confidently above zero otherwise, **weak** not confident with pooled mean at least
0.05, and **not shown** not confident with pooled mean below 0.05. Some findings have written labels
instead of a pooled estimate. See the [decision model](../explanation/decision-model.md) and
[findings](../reference/findings.md) for the full context; the categories are not causal claims.

## Numbered notes

| Number | Note | Subject |
|---|---|---|
| 01 | [Agent cost of code](01-agent-cost-of-code.md) | Initial research direction |
| 02 | [Bash attribution](02-agent-bash-attribution.md) | Attributing agent reads and edits |
| 03 | [Test selection tools](03-test-selection-tools.md) | Tool semantics |
| 04 | [Borrowed test cases](04-borrowed-test-cases.md) | Dependency-tool test survey |
| 05 | [SZZ and rework](05-szz-rework.md) | Later fixes as an outcome |
| 06 | [Shell classifier](06-shell-classifier.md) | Agent shell-command attribution |
| 07 | [Symbol resolution](07-symbol-resolution.md) | Limits of dependency resolution |
| 08 | [Tokens](08-tokens.md) | Code measures and agent cost |
| 09 | [Remeasure](09-remeasure.md) | Revised reading evidence |
| 10 | [Waste](10-waste.md) | CI, review, fixes and agent effort |
| 11 | [Held metrics](11-held-metrics.md) | Repeated metric measurements |
| 12 | [Candidate metrics](12-candidate-metrics.md) | Unmeasured ideas |
| 13 | [Every metric](13-every-metric.md) | Metrics against outcomes |
| 14 | [State](14-state.md) | State and sequential coupling |
| 15 | [Agent failure](15-agent-failure.md) | Benchmark outcomes |
| 16 | [Candidate projects](16-candidate-projects.md) | Projects to mine |
| 17 | [Repository screen](17-repo-screen.md) | Screening candidate projects |
| 18 | [Change size](18-change-size.md) | Size, breadth and outcomes |
| 19 | [Craft breadth](19-craft-breadth.md) | Agent-built Rust projects |
| 20 | [Beads](20-beads.md) | File and package breadth |
| 21 | [bun](21-bun.md) | Pull requests and rejections |
| 22 | [Placement and symbols](22-placement-and-symbols.md) | Edit placement and new names |
| 23 | [Walk-forward validation](23-walk-forward-validation.md) | Time-ordered validation |
| 24 | [Comments](24-comments.md) | Comments and outcomes |
| 25 | [pi-lens](25-pi-lens.md) | Checks and evidence |
| 27 | [Outcome costs](27-outcome-costs.md) | Estimated agent turns per outcome |
| 28 | [Couple backtest](28-couple-backtest.md) | Limits of the available data |
| 29 | [Agent motifs design](29-agent-motifs-design.md), [hand check](29-hand-check.md) | Proposed work-pattern study and labels |
| 30 | [Guidance A/B](30-guidance-ab.md) | Guidance and agent cost |
| 31 | [Partner cutoff](31-partner-cutoff.md) | Which co-change partners to name |
| 32 | [Clone detection](32-clone-detection.md) | Survey and initial trial |
| 33 | [Repeated rules](33-repeated-rules.md), [readings](33-reading/) | Repeated code |
| 34 | [Dead code](34-dead-code.md), [third-draw plan](34-plan-third-draw.md), [commits](34-plan-third-draw-commits.md), [hand check](34-unused-api-handcheck.txt), [readings](34-third-draw/) | Reachability and hand checks |
| 35 | [Clean vs messy runs](35-clean-vs-messy-runs.md) | Published agent runs |
| 36 | [Change measures](36-change-measures.md), [readings](36-reading/) | Duplication and dead-code changes |
| 37 | [Advice on copies](37-advice-on-copies.md), [readings](37-reading/) | Hand reading copy advice |
| 38 | [Name quality](38-name-quality.md) | Lexical short-name trial |
| 39 | [External summary](39-external-summary.md) | Unverified outside summary and ideas |
| 40 | [Single degradations](40-single-degradations.md) | Constructed comparison corpus and limitations |
| 41 | [Agent motif confirmation](41-agent-motifs-confirmation.md) | Frozen candidate and prediction study |
| 42 | [Intent stretches](42-intent-stretches.md) | Small blind comparison of window labels |
| 43 | [Partner lift](43-partner-lift.md) | Equal-volume partner-ranking backtest |
| 44 | [Calibration placebo](44-calibration-placebo.md) | Conditional outcome shuffles |
| 45 | [Test changes and later fixes](45-test-changes-later-fixes.md) | Observational size-stratified comparison |
| 46 | [Duplication fixture trace](46-duplication-trace.md) | Rule-by-rule interpretation of the duplication comparison |
| 47 | [Flat and god variant trace](47-bundled-variant-trace.md) | Coupled cycle and clone changes |
| 48 | [Calibration follow-up](48-calibration-followup.md) | Shuffled outcomes and planted contrasts |
| 49 | [Early warning](49-early-warning.md) | A run's first steps against its configuration |
| 50 | [Metric candidates](50-metric-candidates.md) | What the notes show for five candidate metrics |
| 51 | [Copies study plan](51-copies-study-plan.md) | Preregistered study of missed copies, duplication and dead code |
