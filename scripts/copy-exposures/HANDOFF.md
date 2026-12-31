# Freeze and blinded run of the copy study: handoff

For [note 51](../../docs/research/51-copies-study-plan.md). This prepares step 1 (freeze) and the
parts of step 2 that exist. **No freeze has been made and no study input fetched, pinned or
measured.** The note's hypotheses are unchanged.

## The freeze manifest

Copy [`freeze.template.json`](freeze.template.json), fill every `<…>` and commit it before any
study row is read. `freeze.py check` refuses a placeholder or an unknown field.

| field | what |
|---|---|
| `revisions` | build, extractor, follower, history producer, matcher: all built from one checkout, so one commit. Runs use a clean checkout at it (the manifest itself is committed later and passed by path) |
| `fp_version` | from that checkout's `Cargo.toml` |
| `seeds` | fixed by note 51: 20261231 (matching, bootstrap), 20270101 (readings). Only the matching seed is used by code that exists |
| `commands` | the command shapes this revision runs, copied from the template; `follow` is recorded for step 5 and not run |
| `archives` | each dataset file used, by package, version, file name and SHA-256 |
| `projects[].id`, `remote`, `default_branch` | the intended project and where it is read from; `remote` must end in the id |
| `head`, `pin` | the full default-branch head, and the line `git ls-remote REMOTE refs/heads/BRANCH` printed. Take it from the remote, not from a clone or a package. The gate only checks that the line agrees with the two fields beside it: it is a record, not independent evidence |
| `snapshot` | `T`: the UTC time `ls-remote` ran, `YYYY-MM-DDTHH:MM:SSZ` |
| `since`, `until` | `T - 425 days`, `T - 60 days` in Unix seconds; checked against `snapshot` |
| `max_changes` | how many of the newest first-parent commits reach the oldest one dated in the 425 days before `T`; `verify` says the number if it is wrong |

Get the clone after the pin: full (not shallow), on the default branch, `HEAD` at `head`, clean,
with `origin` set to `remote`. The package heads of `github-outcomes` 2026-12-19 are **treated as
absent**: its metadata does not give them back, and no head is inferred from its rows.

## Running it

```sh
python3 -I -B scripts/copy-exposures/freeze.py check  FREEZE.json
python3 -I -B scripts/copy-exposures/freeze.py verify FREEZE.json REPOS.json --archives DIR
python3 -I -B scripts/copy-exposures/freeze.py run    FREEZE.json REPOS.json WORKDIR --archives DIR
```

`REPOS.json` maps each project id to its clone. `run` needs a `WORKDIR` that does not exist, so
nothing from an earlier head can be picked up. Per project it makes the dump, its view, the
exposures (with the frozen `--since` and `--until`, and checks their header) and the history; then
the matches, whose manifest carries `head`, `since` and `until`, which `match.py` requires to equal
the exposure file's. It verifies again at the end and only then writes `view/receipt.json`, with the
hash of the manifest file, of every output and of the three binaries, the toolchain's versions, and
each project's remote, head, snapshot and bounds. **A work directory without a receipt is not a
result**, and a receipt whose `freeze_sha256` is not the committed manifest's is not this study's.

It builds into `WORKDIR/build`, new each time (a full release build), whatever `CARGO_TARGET_DIR`
says: cargo judges freshness by file times, so a shared target directory can hold another
checkout's binaries. Other `CARGO*` (but `CARGO_HOME`), `RUSTC*`, `RUSTFLAGS` and `GIT_*` variables
are dropped and rustc wrappers turned off. **Not checked:** cargo's configuration files (in
`CARGO_HOME` or above the checkout), which can set flags or another compiler; which toolchain
`rustup` picks; and the registry's cached sources.

A dry run with the real builds on a made-up project (no network, no real data):

```sh
python3 -I -B scripts/copy-exposures/rehearse.py NEW_DIR
```

`test_freeze.py` covers the refusals without building; `cargo test --test g2 copy_freeze` holds the
view's field list against a real dump.

## Restricted and exposure-only

| directory | holds | who reads it |
|---|---|---|
| `WORKDIR/restricted/` (mode 0700) | the raw dump, with `fixed_later`, `fixed_ever`, `observed`, `clone_history`; what `calibrate` printed | nobody before step 5 |
| `WORKDIR/view/` | `dump-view.jsonl`, exposures, history, matches, the receipt | steps 2 to 4 |

The mode does not separate two processes of one user: give steps 2 to 4 a copy of `view/` alone.
[`blind.py`](blind.py) builds each view row from a list of fields, checks their types, refuses
anything unknown without printing values, and keeps only the size covariates of `values` (note 51
says `values`; this is narrower, so list it as a deviation). The history file holds which commits
before a change edited a function and whether each was a fix: information from before the change,
which matching needs, and about an earlier change it is part of that change's outcome. Do not join
it to the changes under study.

## Proposed readings, to confirm at the freeze

They change no hypothesis; the code does what the first column says.

| question | proposal | note |
|---|---|---|
| Clock | commit time, UTC, for period, repeats, 180-day history and follow-up; ancestry for what came before | a head dated after `T` is refused; with commits out of order, `max_changes` exceeds the count of commits in the 425 days, and `verify` reports both |
| Exact edges | period `T - 425 d <= t < T - 60 d`; a history edit exactly 180 days older counts; a member left out again exactly 60 days later is still a repeat; follow-up `until` = landing + `H`, exclusive | as `match.py` and the follower do |
| Repeat identity | path and name, all ordinals; the 60 days run from the last member **kept** | so the unnamed functions of a file are one. Sensitivity: count rows this merges |
| Direct copies | `untouched` means none of a function's *direct* copies was edited; report it under that name | not the whole clone group. It is descriptive only |
| `footprint.toml` and `.gitattributes` exclusions | each change is measured under those of **its own commit**, not the pinned head's: a file the head excludes is still read in an older change | before the run, list per project what these files said at the period's start and each change to them in it |

## Readiness checklist

Before the freeze:

- [ ] **Moves into unread files** are `unknown` where README says they can be told. Still read as
  deletions: an edited copy moved to an unknown extension, a function renamed and rewritten on the
  way, and a move into a file the change does not touch. The **follower** (step 5) still reads any
  move into an unread file as `deleted`: decide whether to hold it to the same rule first. How often
  either happens in real histories is not measured; count changes with `unread` in `unknown` as
  attrition.
- [ ] **Silently skipped files**: a file newly marked in `.gitattributes` (generated, vendored,
  `export-ignore`) without moving, or skipped for a measuring error or parse limit where the walk
  reads it, drops its pairs with nothing in `unknown`.
- [ ] Choose the projects (candidates: those of `scripts/github-prs/outcomes`), `T`, and dataset
  versions; record languages the measures cannot read.
- [ ] Confirm the readings above and README's "Choices to confirm before the freeze".
- [ ] A project too small for `calibrate` to calibrate from makes `calibrate` fail and `run`
  refuse: drop it, and say so. The reason is in `restricted/`'s `dump.err`: someone who takes no
  part in steps 2 to 4 reads it and passes on the reason alone.
- [ ] Decide whether matched rows and exposure files (paths and names of others' code) are
  published.

## Inventory

| input or step | state |
|---|---|
| Pinned manifest, gate, exposure-only view | exists (this directory); synthetic only |
| Exposures, pre-index history, H1 matching, H1 balance and attrition up to matching | exists |
| Function follower | exists; not run before step 5 |
| `follow.py` requests from the matches, and a gate holding step 5 to the frozen head, `T` and `H` | **needs a task**, with the analysis: nothing does either |
| Authorship, pull request join, bots | **needs a task**: `scripts/github-prs/join` writes review outcomes beside authorship, so it must not be run before step 5; it needs an outcome-free mode on the view |
| Size, fix-change flag, clusters for H1–H4 | **needs a task**: the view has the sizes; nothing joins them to matched sets, and nothing builds H2–H4 arms or strata |
| Attrition and balance tables for H2–H4, detectable differences, the gate | **needs a task** |
| Reading 1 sample (seed 20270101) and its blind sheet | **needs a task** |
| C1 and C2 on `token-study` (extractor at base commit for the reference patch) | **needs a task**; C2 needs `dead_at_parent` per task |
| Post-outcome analysis (Aalen–Johansen, Mantel–Haenszel, bootstrap, Holm, sensitivities) | **needs a task**, written on synthetic data before step 5 |
| Late fixes in only the shared part of a member (description) | **needs its own task**: the follower does not tell them apart |
| Reading 2 sample | **needs a task**, with the analysis |
| Agent session linker | **absent**, a separate task; without it and readable sessions, the arm from project histories is *unavailable* |

Independent of each other, so they can run at once: the two readiness fixes; authorship and the
join's outcome-free mode; the reading 1 sampler; the `token-study` exposures; the analysis code.
The H2–H4 arms, attrition and detectable differences follow authorship. The freeze follows the
readiness decisions; the blinded run follows the freeze.

## Deviations and limits so far

- The view keeps fewer of `values` than note 51 names.
- `match.py`'s manifest now needs `head`, `since` and `until`.
- The gate checks the clone and the checkout it is run from, not the remote: the pin is as good as
  the person who ran `ls-remote`. It does not check the Rust toolchain, the machine or a user's own
  git or fp configuration.
- It has run on made-up repositories only. How long the dump and the history trace take on the real
  projects, and how much stays unknown, is not known.
