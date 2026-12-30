# Contributing

Issues from outside the project are welcome. Please include what you expected, what happened,
steps or a small example that reproduces it, your operating system and the fp version or commit.
Remove credentials and private project data before posting.

This repository's main branch is copied to GitHub from the project's forge. We do not accept pull
requests on GitHub; please open an issue to discuss a problem or suggestion instead.

## Build and test

You need Rust 1.94 or newer, a C compiler and git. From the repository root, build and run one
integration-test module:

```sh
cargo build --locked -j2 --quiet
cargo test --locked -j2 --quiet --test g1 attributes::
```

The build printed nothing. The test printed the following on one run (timing and filtered counts
can vary):

```text
running 4 tests
....
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 211 filtered out; finished in 0.34s
```

The `scripts/ci/checks` script contains the project's format, build, lint, test, documentation,
notice and research checks. Its Cargo steps default to locked, offline dependencies; fetch the
locked dependencies first when the cache is empty. See [AGENTS.md](AGENTS.md) for the check layout.

Integration tests are grouped into four programs under `tests/g1` through `tests/g4`. Add a test
module to one group's `main.rs`; use fixtures rather than real models or network services. Update
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) when dependencies or their licences change, and
list copied material in `third-party/sources.toml`.
