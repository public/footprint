# Comment analyses (research note 24)

Two analyses over `join --out` rows (one `*.rows.jsonl` per repository, in one directory) and the
`*-text` packages' Parquet versions (`VERSION-parquet`, unpacked one `OWNER__NAME` directory each).
They need DuckDB and NumPy (`python3 -m venv V && V/bin/pip install duckdb numpy`).

```sh
V/bin/python -I comment-lines ROWS_DIR PARQUET_DIR   # where reviewers' inline comments land
python3 -I uncommented ROWS_DIR                       # uncommented vs commented code, within size
```

- `comment-lines` splits each inline review comment by the line it is attached to (the last line
  of its `diff_hunk`: a comment line or code), by wording (prose nits: typo, wording, grammar,
  `nit`), and by who wrote it (a reviewer, a reviewer's reply, the PR's own author), and
  correlates `comments_added` with each count beyond `patch_lines` and `code_files_changed`,
  within project ranks.
- `uncommented` compares changes to code files with no comments (and no doc comments) against
  the rest: Mantel-Haenszel risk ratios over project × size-quartile strata, with 95% intervals.
