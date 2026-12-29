# Limits of the numbers

- The graph is built from the paths given. `fp crates/foo` sees its sibling
  crates as libraries, and undercounts reach and cycles; measure the whole
  repository and narrow with `--exclude`.
- Reach follows every dependency edge. In Rust a crate root that re-exports its
  modules is not a hub: `use crate::Item` is an edge to the file defining
  `Item`, followed through `pub use` (plain, aliased, grouped or glob) in
  `lib.rs`, `main.rs` and `mod.rs`, so cycles and reach don't run through the
  root. Items the root defines itself (`Ledger` in `lib.rs`) keep their edge to
  it, and two modules that really use each other are still a cycle. A
  TypeScript `index.ts` that re-exports its modules still puts the whole
  package within two hops of anything that imports from it.
- A Go import is an edge to every file of the package, and files of one
  package have no edges between them, so Go's coupling and reach aren't
  comparable with the other languages'.
- Locality counts names used directly. Calls through `self.`/`this.` and Go
  names from sibling files of the same package aren't counted, so Go's
  external ratio understates.
