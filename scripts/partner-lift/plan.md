# Preregistered partner-selection comparison

Compare partner precision in three previously studied large repositories, at
these fixed main-branch commits: footprint
`5a61027f488f71675d18850ea389b0dae67fe020`, wicket
`df6649304d714ed51ceb591e0e77f51f0f192b4c`, and microforge
`f771d4594625d20b3f4c875fb9153ceb88855d20`. These are newer snapshots than
note 31's, not an independent sample from those histories. The older
microforge snapshot named in note 31 is not in this local history. Only git
metadata and trees are read; repository code is not executed.

Use note 31's method and approximations: non-merge commits oldest first,
skipping those changing over 50 files; current-snapshot code and test paths
only, using its extension and test-path rules; no rename following, bot removal,
or treatment of deleted paths. File change and co-change counts are updated
after scoring the commit, including test-file commits in the former. For each
changed code file with at least eight earlier changes, candidate partners are
code files (not tests) with at least two earlier co-changes, top five by
co-change count with path as tie-break; eligible candidates have at least four
co-changes. Share = earlier co-changes / earlier changes of the file. The
partner's own earlier rate = its earlier changes / number of eligible earlier
non-merge commits (including those without code), which is strictly positive
for an eligible partner. Lift = share / that rate.

Baseline names up to three eligible candidates in decreasing share (path
breaks ties), retaining only share >= 0.70, matching note 31's gate. The
comparison names **exactly the same number in each commit × source-file
query**, selected from the same eligible top-five candidates by decreasing
`share * lift` (path breaks ties); candidates below 0.70 may be chosen. A query
with no baseline names contributes no cases to either method. Both are frozen
before inspecting outcomes; this score is a specified combination, not a claim
that it is the only or best way to use lift. A named partner is a hit if it is
also changed in the scored commit. Report named counts, hits and precision,
including overlaps and changes in which partner is named.

Primary comparison: the newer half of each repository's non-merge commits by
position, as in note 31, with all earlier commits available for history. Report
the older half and full history separately as descriptive checks. For each
repository, the paired difference is (comparison hits minus baseline hits) /
number named. Resample whole scored commits with replacement 2,000 times,
seed 20261229, separately per repository and split, to give a percentile 95%
interval for this paired difference; cases in a commit are dependent. If fewer
than 30 names or fewer than two scored commits exist in a split, mark the
comparison unavailable rather than zero. A repository meets the specified
five-percentage-point criterion when its primary point difference is >= 0.05;
the overall criterion requires this in all three repositories. Intervals and
uncertainty are reported independently and are not silently made an additional
threshold. Bootstrap intervals do not address temporal/file dependence across
commits or selection of the repositories. No outcomes, defaults or product
behavior will be changed.
