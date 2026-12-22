# Working on footprint

footprint is `fp`: it measures how much context code asks of an agent that has to change it, and
says what to do about it. README.md says what each command and finding does.

## Once per clone

```sh
mf setup            # credentials, Beads, the hooks that run mf prime, the microforge skill
fp install-hooks    # fp's advice when a branch for an issue starts, and before each commit
```

Both are safe to run again; `mf setup --check` says what a clone lacks. Worktrees share their
clone's setup, so a new worktree needs neither.

## While you work

- **Before changing files:** `fp plan FILE...` (`FILE:START-END` or `FILE#function` for the part
  you'll change). It says *consider refactoring first* or *fine to change*, which files usually
  change with them, and where to test; `--where` and `--why` say more.
- **Before committing:** the pre-commit hook prints `fp review`'s advice on what you're about to
  commit, if any; run `fp review` yourself for the whole working tree.
- Both are advice from fp's research, not rules. Act on a *consider refactoring first* when it is
  within your task; otherwise say so in your commit or issue.
- After changing fp, run it on footprint itself (`fp`, `fp plan` on what you changed).

## Gates

What CI runs (`.mf/workflows/ci.yml`), last of all `cargo fmt --check`:

```sh
cargo build --offline --locked
cargo clippy --offline --locked --all-targets -- -D warnings
cargo test --offline --locked
cargo fmt --check
```

The test step runs `scripts/ci/prior-failures-test.sh`: with `MF_PRIOR_FAILURES` (a JSON Lines file of
this job's earlier failed tests) it runs those first, then the rest; with `MF_BISECT=1` it stops after
them if any still failed, else runs the rest. Unset or empty, it is plain `cargo test --offline --locked`.

## Research

Research notes are `docs/research/NN-*.md`. External datasets are pinned mf packages, each a
row in `docs/datasets.md`; studies read them from there, never from a scratch directory.
