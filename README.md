# footprint

`fp` measures how much context code asks of an agent that has to change it. It
reads Python, TypeScript, Rust and Go, and reports size and complexity per file
and per function. Next come cross-file reach, coupling and cycles.

```sh
fp                 # summary of the current directory
fp src other/dir   # specific paths
fp --json > m.json # every file's and function's metrics
```

It honours `.gitignore`, reads files in parallel, and parses each file once
(tree-sitter, through [big-code-analysis](https://crates.io/crates/big-code-analysis)).

## What it measures today

Per file: bytes; lines (source, code, logical, comment, blank); lexical tokens;
summed cyclomatic and cognitive complexity.

Per function, named with the classes, impls or modules around it: its line
span, lines, lexical tokens, parameters, cyclomatic and cognitive complexity.

"Lexical tokens" are the parser's tokens, not an LLM tokenizer's: they track
size, but are not a context-window cost.

## Build

```sh
cargo build --release   # binary at target/release/fp
cargo test
```

MIT licensed. big-code-analysis, a dependency, is MPL-2.0.
