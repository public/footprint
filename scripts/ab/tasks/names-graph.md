Each code file in the dependency graph should record how ambiguous the names it uses are. For each file, take the names its code uses but does not declare itself (leave inline tests out). Report on each file's graph node (`graph::build(...)` files, i.e. `g.files[id]`) two new fields:

- `ambiguous_names: usize`: how many of those names are declared at top level by two or more other code files.
- `name_ambiguity: Option<f64>`: the mean number of declaring files over the names that some file declares (None when the file uses no name that any file declares).

Methods are not top-level declarations, so `new` or `run` count only where declared as functions. Example: a.py and b.py both define `def handle`; c.py imports `handle` from a and calls it; d.py imports only_b (declared once, in b.py) from b. Then c.py has `ambiguous_names == 1` and `name_ambiguity == Some(2.0)`, and d.py has 0 and `Some(1.0)`. Also put both numbers in `fp --json` per file and in `fp mine agents` output, and describe them in the README next to the other graph measures. They are measures only, nothing is flagged.
