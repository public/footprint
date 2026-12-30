# Early warning from a run's first steps: locked plan (fp-6v1.11)

Written before any outcome was read for this question. What was already known: note
41's published figures, including the pass share of each of its prediction folds. Read
for this plan, without outcomes: the field names of the run records, step counts per
run, and counts of step labels.

## Question and data

Does what an agent did in its first k steps (k = 10, 20, 40) say that the run will
fail, beyond what is known when it starts?

The input is `step-labels` 2026-12-23: 300 SWE-rebench runs, 17 tasks, 52 model and
harness configurations. It is the input of note 41's corrected package
(`agent-motifs-2` 2026-12-29-corrected), whose features count whole runs and so cannot
be used at step k. A step is one labelled entry, thoughts included. Failure means
`resolved` is false; a run without a true or false `resolved` is dropped and counted.

No model is called. The thought labels are the cached ones, made one text at a time
without the outcome. A delivered warning would need a model call to make them.

## What is known at step k

- Features come from the run's steps 1 to k and its configuration. A test changes the
  later steps and checks that no feature changes.
- Total length, exit status, event counts and token usage are not used.
- A run with k steps or fewer has nothing left to warn about, so it is left out at
  that k, from training and testing alike. The number left out and their failure share
  are reported. Among the runs kept, length up to k is k for every run.

## Split

Leave one task out, over all 17 tasks. Everything fitted (rates, scaling,
coefficients, thresholds) uses the other 16 tasks' runs. The configuration is known
when a run starts, so it may appear in training; the task may not.

## Models

All are fixed here, with no tuning: L2 logistic regression, C = 1, counts
standardised on the training rows. A configuration or model unseen in training gets
zero in its column.

- **majority:** the training failure share for every run.
- **config:** one column per configuration and per model.
- **counts:** the number of steps of each role in steps 1 to k.
- **config+counts:** both.
- **trace** (reported, not part of the rule): counts, results other than `ok`, targets
  other than `none`, test-file steps and cached thought labels.
- **candidate:** config plus trace.

## Measures, by k

Runs, failure share, Brier score, log loss, ROC AUC pooled and within task (pairs of
a failed and a passed run of the same task), and calibration: five equal-width bins of
predicted against observed failure, and their size-weighted mean absolute difference
(ECE). Precision and recall of "will fail" at probability 0.5, and at a warning
threshold.

The warning threshold is chosen inside each fold's training tasks: from their own
leave-one-task-out predictions, the lowest threshold whose precision is at least 0.80
over at least 10 warned runs. If none does, that fold warns about nothing.

## Useful precision and the stopping rule

A warning interrupts an agent, and most runs may well fail anyway. **Useful** means
precision of at least 0.80, at least 0.10 above the failure share at that k, with
recall of at least 0.20, at the warning threshold.

Go on to a larger study only if at some k all of these hold:

1. the candidate's Brier score is lower than that of majority, config, counts and
   config+counts;
2. the interval for Brier(config) minus Brier(candidate), from 10,000 resamples of
   whole tasks (seed 619), lies above zero, at 98.3% because three values of k are
   tried, and the difference itself is at least 0.01;
3. the candidate's warnings are useful.

Otherwise stop: the note reports a null result and recommends not delivering. Nothing
larger is built, and no other features, models or values of k are tried. 17 tasks are
few, so a null result here does not show that no early signal exists.

The least difference of 0.01 in condition 2 was added before outcomes were read: on
made-up runs where the steps only repeat what the configuration says, the candidate
still scored slightly better, because two sets of columns saying the same thing are
shrunk less than one.
