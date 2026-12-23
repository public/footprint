The test selection (`select` in the selection module, the per-file `Selection` that `Project::load` stores in `project.selection`) should say which selected tests a change cannot affect. For each file, record on its `Selection`:

- `package: Option<String>`: the name of the file's own package.
- `unneeded_packages: Vec<String>`: the selected packages (other than its own) none of whose tests a change to it can affect by fp's dependency graph: they are selected only because they depend on its package (for example a dev-dependency) while nothing in their tests uses the file. Most tests first, then by name.
- `unneeded_tests: usize`: the number of test files in those packages.

Example: crates a and b, b dev-depends on a but nothing in b's tests uses a's code. For `crates/a/src/lib.rs` the selection has `unneeded_packages == ["b"]`, `package == Some("a")`, and `unneeded_tests` equal to the number of b's test files (2 in the existing test's workspace). Also add a new observed overview finding `over_selection` that says, for a file, that a change there makes CI run N test files of which M, in the named packages, can't be affected by it, suggesting to move what those packages use into a small package of its own or move the file out (at most 2 files per package and 10 in all, most changed first), and mention it in the README. The existing tests must keep passing.
