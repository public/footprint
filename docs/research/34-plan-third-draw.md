# Plan: the third draw for Python dead code (fp-vz0)

Written and committed before fp is run on either project. The rules of fp are final when it is
run; they don't change after that reading.

## The change that is measured

1. A reached class with `__init_subclass__` (its own, or a project base's) reaches the classes
   derived from it (subclasses of subclasses too). Tests reaching the base don't make them live.
2. A string that is a dotted path of identifiers counts for its last part (low, as a whole-name
   string does) when the part before it names something the project has: the stem of a file, a
   directory (package) or a class. `os.path`, `example.com` and `app.json` don't count.

## The projects

Two Python **applications** (programs people run, not libraries), none used before: not httpx,
httpie, black, pip, mitmproxy, streamlink, beets, rich, thefuck, pytest, celery, poetry, cpython,
and nothing in `scripts/repeats/idiom-sources.json`.

Choice, fixed now, without running fp: the candidates below are the first two in alphabetical
order of the repository name, **borgmatic** and **glances**. A project with fewer than 12 reported
items at high or medium (found when it is read) is passed over for the next in the list; the note
names it and gives its count. Choosing by item counts is not done: it would choose by the output
that is measured.

Candidates: borgmatic-collective/borgmatic, nicolargo/glances, mkdocs/mkdocs, dbcli/mycli,
dbcli/pgcli, ranger/ranger, sherlock-project/sherlock, yt-dlp/yt-dlp. The list is from my memory
of well-known Python command-line or server applications of moderate size (a few thousand to some
tens of thousands of lines), made without looking at their code or at any fp output; the criterion
was only "an application, not a library, and not already used". It is left as it is.

Commits: full ids in `docs/research/34-plan-third-draw-commits.md`, from the clones made before
fp runs. Vendored directories (`_vendor/`, `vendor/`, `third_party/`) are excluded with
`--exclude`, as for pip.

fp runs with its default settings and **no `roots`**: hooks a host calls by an event's name count
as wrong if they turn up. That is what a new user sees.

## What counts as right (as in note 34)

An item is **right** when it is dead. A hit of `git grep -w` that means another thing of the same
name is not a use; a use by registry, string, entry point, configuration or documented extension
is one. Each verdict gets a line with the place that decides it. Unclear (not decided in ten
minutes of reading) counts as wrong. Each item is judged before the other build's list is looked
at.

## Sample

All items at high or medium, per project, if there are 20 or fewer. More than 20: a sample of 20
drawn with seed 78 (Python `random.Random(78).sample(items_sorted_by_path_and_name, 20)`).
Low items are drawn the same way (up to 10 per project) and reported apart; they are not counted
(as in note 34). Fewer than 12 items at high or medium: the project is skipped and the next
candidate is taken; if the candidates run out, the figure is given for what exists, with the
count, and said to be too small to compare.

## What is reported

For each project and together: drawn, right, wrong, unclear, with the 95% interval (Wilson),
beside the 24 of 40 of note 34 (other projects, the build before these rules: not the same
items). The wrong ones by cause. The figure replaces 60% in note 34 and wherever the docs state
it, whatever it is. No rule changes after it.
