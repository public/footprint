# Intent stretches: locked comparison plan

Use `step-labels` 2026-12-23: steps and cached, outcome-blind step labels only;
never inspect per-run pass/fail to define, label or score windows. Partition
each run into consecutive non-overlapping windows of eight steps; retain the
last window even if shorter. A fixed hash selects two windows from different
runs of each task when possible, before any hand annotation. The task and run
identifiers are not shown to the annotator. Annotate each selected window from
its steps and observed local tool output, without seeing either algorithm's
label or the overall outcome. Use locate, reproduce, fix, circling or uncertain;
uncertain windows are retained and their count reported, not scored. These are
manual annotations by the researcher, not human labels, and a single annotator
cannot estimate inter-rater reliability.

The baseline translates the `fp mine loops` phase state machine to the
canonical cached-step representation: before the first edit is orientation;
a failed check after any edit starts a fix loop; a passing check ends it;
otherwise the phase after an edit is editing. Map orientation to locate,
editing to fix and fix-loop to circling. A window takes the modal phase among
its eight steps, with ties broken in that order. Unlike the original DB query,
canonical labels supply edit and check events; absent paths and imperfect
check detection may cause disagreement with actual `fp mine loops`. This
adaptation must be validated against synthetic transition examples; it is a
proxy, not a claim to have run the command on these trajectories. The baseline
has no reproduce class.

Correction after the first score: the DB query excludes failed edits, but the
initial adaptation counted them. The corrected baseline also excludes edits
labelled `not_applied` or `error`. Both scores and generated labels are kept;
the same blind sample and fixed win criterion are used without relabelling.

The fixed candidate uses step roles/results only, not the run outcome: a window
with at least two failed test/build/lint checks is circling; otherwise a window
containing an edit or write is fix; otherwise a window containing a test,
build or lint check is reproduce; otherwise locate. Failed checks are recognized
by cached result `failed`. No learning, text keyword tuning or new model calls.
All decisions are fixed before scoring or inspecting the hand labels.

Report the confusion matrices, overall accuracy on certain windows, per-label
precision and recall, support, uncertain count, and both algorithms' scores on
the identical windows. The candidate beats the baseline only if its overall
accuracy is strictly greater; otherwise report the comparison and stop rather
than presenting the labels as a validated improvement. Pin the sample IDs,
manual labels, all window labels, code and report. The sample is small and
clustered by task; an observed win is not a population-wide guarantee.
