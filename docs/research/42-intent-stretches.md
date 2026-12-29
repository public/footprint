# 42: Intent stretches against a phase baseline

A fixed rule labelled eight-step stretches as locate, reproduce, fix or
circling. On a small blind single-annotator comparison it agreed with **22 of
25** certain windows, against **20 of 25** for an adapted `fp mine loops` phase
baseline. That meets the preregistered strict-greater rule by two windows, so
we generated the full label file. **It is not strong validation:** nine of 34
windows were uncertain, only two certain windows were reproduce, none was
circling, and the two classifiers shared 19 correct answers. Three windows were
correct only for the candidate and one only for the baseline. There is no
independent annotator and no evidence here that the rule reliably detects
circling or generalizes beyond this sample.

## Procedure

`step-labels` 2026-12-23 supplies 300 runs and 33,436 steps. Consecutive
non-overlapping windows contain up to eight steps, including a shorter last
window. The locked SHA-256 selection drew two windows from different runs per
task where possible: 34 across 17 tasks. The rules and sampling plan were
committed before annotation; the sample IDs were committed before looking at
the blind view. One researcher agent then assigned each window locate,
reproduce, fix, circling or uncertain, without the run outcome, task/run
identifiers, or either algorithm's prediction. These are manual annotations by
an agent, **not human labels**; the annotator also specified the rules, so
expectation bias remains possible. No new agent or language-model calls were
made. The view renderer truncates each text, output and string argument to
its first 200 characters and omits exit/ok; it can hide the end of a test
output. Paths can reveal repository names despite hiding task and run IDs.
Uncertain cases were retained and reported but excluded from scoring. This
choice can reverse the comparison: if three uncertain windows whose candidate
and baseline predictions disagree were all labelled fix, the figures would be
22/28 versus 23/28; labelling them reproduce instead gives 25/28 versus 20/28.

The baseline follows the `fp mine loops` phase state machine: orientation before
an edit maps to locate, editing to fix, and a fix loop after a failed check to
circling; a passing check ends the loop. A window takes its modal mapped phase,
with a fixed tie order. This is an **adaptation** of the phase state machine to
cached step labels, not an execution of `fp mine loops` on the original
activity database: its input schema, successful-edit detection, check labels
and per-step window mapping can differ. It has no reproduce class. Synthetic
transition tests check the adaptation, not complete interchangeability with the
command.

The candidate is a fixed, non-learned window rule: two or more failed checks
mean circling; otherwise an edit/write means fix; otherwise a check means
reproduce; otherwise locate. It uses no run outcome. Unlike the corrected
baseline, it counts unapplied edits as edits: 109 full-sample windows were
classified fix only because of such edits. This follows the original rule and
was not changed after scoring. The rule is not an intent-reading model and
verification checks can be mistaken for attempts to reproduce a bug.

After the first score, we noticed that the baseline adaptation counted failed
edits although the original database query excludes them. Correcting that
mismatch **after scoring** left the blind sample's two accuracy figures and
confusion matrices unchanged, but changed the baseline labels on 63 of 4,307
full-sample windows. The candidate, manual labels and win threshold did not
change. Both initial and corrected results are retained; the main results below
use the corrected baseline. This post-score correction is a limitation, not a
new blind experiment.

## Agreement on the same 25 certain windows

| Manual label | Support | Baseline precision | Baseline recall | Candidate precision | Candidate recall |
|---|---:|---:|---:|---:|---:|
| locate | 12 | .846 | .917 | 1.000 | .917 |
| reproduce | 2 | not defined | .000 | 1.000 | .500 |
| fix | 11 | .818 | .818 | .833 | .909 |
| circling | 0 | .000 | not defined | .000 | not defined |
| **overall** | **25** | — | **.800 accuracy** | — | **.880 accuracy** |

Neither classifier predicted a correct circling window; recall for that class
is undefined without a positive example, not zero or a pass. The baseline
never predicted reproduce, so its precision is undefined. These numbers are
counts on a deliberately small, task-clustered sample, not confidence bounds.

## Full labels and limits

After the fixed rule beat the adapted baseline on that sample, the corrected
script emitted 4,307 windows over all 300 runs. Candidate counts were 1,887
locate, 700 reproduce, 1,595 fix and 125 circling. Corrected baseline counts
were 1,610 locate, 2,229 fix and 468 circling. These are algorithm outputs,
not independently verified intent frequencies. No pass/fail outcome was used
to produce them.

The pinned `intent-stretches` 2026-12-29 package contains both versions of
the comparison and window labels, the locked plan and sample, manual labels,
and the source manifest. The archive SHA-256 is
`fd3967903e67e3c65f93517182dc4be683ea525eec44830f3780ce5b2b3fd387`.
It carries the source dataset's terms and is not for publication.
`scripts/motifs/stretch_score.py` reproduces
the blind comparison and `write_stretches.py` refuses to emit full labels if
the supplied report does not show the candidate beating the baseline; it
checks source step and label hashes against the supplied manifest, not an
independently pinned manifest hash. Thus this is a guard against accidental
no-win runs, not protection against altered inputs or reports. Synthetic tests
cover the phase transitions, including failed edits, sampling, scoring, class
support and the no-win gate; they are not run by CI.
