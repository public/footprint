# What fp measures

## Words on the overview's first screen

| Word in the output | What it means | Details |
|---|---|---|
| `tokens` | The parser's lexical tokens in the code or test files counted, not an LLM tokenizer's tokens. | [metrics](#what-it-measures-today) |
| `hottest` | Up to five code files with the most counted changes. | [metrics](#what-it-measures-today) |
| `top 10% of files` | The tenth of code files with the most counted changes, rounded up, and the share of all changes to code files that fell on them. | [metrics](#what-it-measures-today) |
| `changes` | The number of commits that changed the file, leaving out merges, commits changing over 50 files, bots, lockfiles and vendored paths. | [metrics](#what-it-measures-today) |
| `changes with` | The number of other measured files that changed with it in at least two counted commits. | [metrics](#what-it-measures-today) |
| `in other modules` | The percentage of those files in another module. A file's module is the nearest directory above it with a package manifest; where only the repository's root has one, or none is found, it is the top-level directory. `-` when none changed with it. | [metrics](#what-it-measures-today) |
| `ripple` | Of the commits that changed this file, the share in which a file that depends on it changed too; high means changes here tend to spread, the history line flags files with 5 or more changes at 75% or more, and `-` means no file depends on it. | [findings.md](findings.md#what-each-finding-is-for) |
| `modules changing together` | Module pairs whose code changed together in 5 or more commits covering at least half of the less changed module's changes. | [findings.md](findings.md#what-each-finding-is-for) |
| `X of Y commits` | For a module pair, the commits that changed both modules, out of the less changed module's commits. | [findings.md](findings.md#what-each-finding-is-for) |
| `clone groups` | Groups of two or more functions that are near copies of each other. | [research note 32](../research/32-clone-detection.md) |
| `match lines of a similar function elsewhere` | The percentage of code files' source lines that share tokens with a similar function elsewhere, and how many such lines there are; the number after the comma is the clone groups. | [research note 32](../research/32-clone-detection.md) |
| `near copies` | Functions that closely resemble other functions in the repository, with the counted changes to their files (a commit changing two of the files counts twice; shown with `[copies] advice` on). | [commands.md](commands.md) |
| `agent sessions (tasks)` | The agent sessions and the tasks within them recorded for this repository (shown when records exist). | [events.md](events.md) |
| `Agents read` | Per file, how many bytes of it agents read in their recorded sessions, and in how many tasks (shown when records exist). | [events.md](events.md) |

## What it measures today

See also the [limits of the numbers](../explanation/limits.md).

fp honours `.gitignore`, reads files in parallel, and parses each file once
(tree-sitter, through [big-code-analysis](https://crates.io/crates/big-code-analysis)).
Its design follows [ast-metrics](https://github.com/Halleck45/ast-metrics):
per-language import extraction and resolvers feeding one graph.

Per file: bytes, source lines, lexical tokens, and the highest cognitive
complexity of any of its functions. Following [SonarSource's Cognitive Complexity definition](https://www.sonarsource.com/docs/CognitiveComplexity.pdf),
big-code-analysis counts breaks in control flow and sequences of logical operators, adding
more for nested control structures. Its implementation varies by language and does not count
recursion.

Metrics that only restate size or other fields were dropped: line breakdowns, summed complexity, instability (see
docs/research/01-agent-cost-of-code.md); bytes and lexical tokens both stay
until mined agent data decides which tracks reading cost better.

big-code-analysis scores nested named functions separately from their enclosing function. It also
scores Rust, Go, TypeScript and JavaScript closures separately; Python lambdas are included in the
enclosing function.

`parse_error` (the `unvouched` line in `fp plan` and `fp review`, and the JSON field) is the first
line fp's parser couldn't make sense of, not a verdict on the code: newer syntax than fp's grammar
can cause it, and TypeScript `in`/`out` variance modifiers on type parameters are known and passed
over.

Tests are code with their own job, measured alongside it rather than mixed in.
Every file and function is code or test: test files by their language's
conventions (with [`[tests] dirs`](configuration.md#test-directories), which says what a test
directory counts from), and Rust's inline tests
(`#[cfg(test)]` and `#[test]` items) by the lines they span. Each file's size is
code plus tests; rankings and `fp check` look at code unless given
`--include-tests`. Tests are linked to the code they test: inline tests to
their file, a test file to what it imports, a Go package's `_test.go` files to
the package, and a test named for a file (`test_x.py`, `x.test.ts`, `x_test.ts`,
a Rust `tests/x.rs` or `src/tests/x.rs`) to the nearest code file of that name:
fewest directory steps apart (counting a `tests/` tree that mirrors the code's
as beside it), at most 3, with no tie; Python and TypeScript also take the only
file of that name in the repository. A test of a thin TypeScript wrapper, a
small file that imports a name and exports or extends it again
(`define('x-card', Card); export { Card }`), tests what it wraps too. Each file
then says which tests test it, which a change can affect at any distance, how
many code and test files depend on it, and its reach counted in code alone.

Per type with two or more methods that take the instance (a Rust `struct` or `enum` with its
`impl` blocks in the same file, a Python or TypeScript class, a Go type with its methods):
cohesion, LCOM4, how many groups its methods fall into when two methods are joined by a member
they both use (`self.x`, `this.x`) or by one calling the other. Methods that use no member are
counted apart. A type of two groups sharing nothing is two types in one.

Per file, counts from its syntax tree (inline tests left out): calls that can abort (`unwrap`,
`panic!`, `assert`, `throw`), errors dropped (`let _ =`, a bare or empty `except`/`catch`, Go's
`_ =`), concurrency (awaits, spawns, locks, channels, `go`), clock and randomness calls, loose
types (`any`, `interface{}`, `serde_json::Value`, unannotated Python parameters), comments
stating a rule (`must`, `never`, `before calling`), the share of its exports with a doc
comment, whether its name matches an item it declares, and names looked up at run time
(`getattr`, `import_module`, reflection, `eval`). Its line noise too: lines over 200 characters, embedded data blobs
(long base64 or hex strings), and whether it uses generated code (`include!` of a build
script's output, generated protobuf modules). And the distinct build or run configurations its code depends on: Rust
`cfg` predicates, Go build constraints, environment variables read (`os.getenv`,
`process.env`), `sys.platform`. And the share of its lines (trimmed, eight characters or more) that occur
more than once in it, where an exact-string edit's old text may not be unique. Per file from its literals: key-like strings
it shares with code files no import path links it to (a config key, an event name, an API
field both sides spell out), and particular numbers it shares with other files. Measured only, as candidates
(research note 12).

Comments too, measured only, inline tests left out: their lines per code line (`comment_density`,
a trailing comment counting as code and a doc comment's lines here too, and per function in
`fp --json`), doc-comment lines (`doc_comment_lines`: Rust `///`, `//!` and `/** */`, JSDoc, and
Python docstrings) and their share of its non-blank lines (`doc_comment_density`), how many say
the code they sit beside or below again — at least `RESTATING_MIN_WORDS` (2) content words, at
least `RESTATING_SHARE` (60%) of them on that statement, doc comments directly above an exported
item left out (`restating_comments`) — and how many name a code identifier (in backticks,
`snake_case`, `camelCase`, or with a `(`) the file's code and imports don't mention
(`stale_comments`). What a change adds in comment-only lines (`comments_added`, the same comment
test SZZ leaves out of the lines it blames) and their share of the code lines it adds
(`comment_share_added`, absent from a change adding none) are change-level measures like the
names it brings in, scored by `fp mine tokens` and `fp mine waste` and in `fp calibrate --dump`.

Type escapes, assertions and suppressions, measured only and kept apart because
they mean different things, inline tests left out. **`type_escapes`** are types and calls that
give checking up: TypeScript's `any` (annotations, `as any`, `<any>`, `any[]`, generic arguments),
`Function`, `Object`, `{}` and `x as unknown as T`; Python's `Any` in an annotation, `object` as a
parameter's type and `typing.cast(...)`; Go's `interface{}`, `any` and `unsafe.Pointer`; Rust's
`unsafe` blocks, `transmute`, `dyn Any` and `downcast`, `downcast_ref`, `downcast_mut`.
**`type_assertions`** are the programmer saying what the checker can't see: TypeScript's `x as T`
(not `as const`) and non-null `x!`; Go's `x.(T)` without the ok form (`v, ok := x.(T)` and a type
switch can't panic); Rust's numeric `as` casts (`unwrap` and `expect` stay in `panics`). `x as any`
is both an escape and an assertion; `x as unknown as T` is one escape and no assertion.
**`type_suppressions`** are the checker told to be quiet: TypeScript's `@ts-ignore`,
`@ts-expect-error`, `@ts-nocheck` and `eslint-disable` of `no-explicit-any` or `no-unsafe-*`;
Python's `# type: ignore`, `# pyright: ignore` and `# mypy: ignore-errors`; Go's `//nolint`;
Rust's `#[allow(...)]`; one per comment or attribute. Each is counted per file and per function in
`fp --json` (`type_escapes`, `type_assertions`, `type_suppressions`), with a density per 100 code
lines (`type_escapes_density`, …; absent without code lines), and is a file metric in `fp mine
agents`, `loops`, `waste` and `tokens` (a change's worst file). What a change adds
(`type_escapes_added`, `type_assertions_added`, `type_suppressions_added`) is counted from its
added lines read as source (inside a class, impl, function or `if` when they don't parse alone), so a construct a hunk cuts in two may be missed; it is scored by `fp
mine tokens` and `fp mine waste` and in `fp calibrate --dump`. The defaults are each language's
conventions; `[typing.<language>]` in `footprint.toml` replaces any of them (see [configuration.md](configuration.md)),
and a project's own rules never live in fp's code. Whether the project runs strict checking is
a project-level value, `strict_typing` in `fp --json`, for each of TypeScript (a `tsconfig*.json`
at the root, or one it extends, with `strict` or `noImplicitAny`) and Python (mypy `strict` or a
`disallow_any_*` flag in `pyproject.toml`, `mypy.ini`, `setup.cfg` or `tox.ini`; pyright's strict
mode in `pyproject.toml` or `pyrightconfig.json`) it has code in, with the settings that make it so
(`by`). Kotlin and Java aren't read by fp, so aren't measured. Nothing here says a count is bad
(the research decides that).

Interface degrees of freedom, measured only: how many independent choices a caller
must make, or can get wrong, to use an exported function or method, and to construct an exported
struct or class. Per parameter, by looseness: a precise type (a domain type, an enum, a newtype)
`DOF_PRECISE_PARAM` = 1; `bool` `DOF_BOOL_PARAM` = 2 (a hidden mode); a free string (`&str`,
`str`, `string`), `any`, `interface{}`, `object` or an untyped Python/JavaScript parameter
`DOF_LOOSE_PARAM` = 2; `Option`/`Optional`/`T | None`/`?` or a nullable TypeScript union adds
`DOF_OPTIONAL_PARAM` = 1 and a default value adds `DOF_DEFAULTED_PARAM` = 1; `*args`,
`**kwargs`, a rest or variadic parameter `DOF_REST_PARAM` = 3. An order rule adds
`DOF_ORDER_RULE` = 2: the function is part of a paired operation (`paired_operations`), a
sequential pair (`sequential_pairs`), or has a rule comment directly above it naming another
of the file's functions. An exported type's construction surface is one more interface item:
the public fields of a Rust struct or Go struct type (struct or composite literal), or the
public fields of a Python or TypeScript class not already named by its constructor's
parameters; constructors (`new`, `NewX`, `__init__`, `constructor`) and builder setters
returning `Self`/`this` are exported methods too. Per file: `interface_dof_sum` (all exported
interface items summed), `interface_dof_max` (the largest), `bool_params` (boolean parameters
of exported functions and methods, counted apart) and `dof_per_export` (sum per exported
interface item; `None` without one); per function its own `interface_dof` (0 when not
exported), listed by `fp show FILE`.

Statefulness (research note 14), per type and file: methods that change the instance outside
its constructor; sequential coupling, the (writer, reader, member) pairs where one method writes
a member outside the constructor and another reads it, and those whose reader branches on it
(`if self.ready`, `match self.state`, `self.conn.is_none()`); the most state flowing through one
method (members read times members written); pairs of functions named for paired operations
(`open_x`/`close_x`, `start`/`stop`, `lock`/`unlock`); global mutable state, where defined
(`static mut`, lock, cell and lazy statics, `thread_local!`, Python `global`, module-level
`let`/`var`, Go package `var`s) and where used: globals defined in other files that its code
uses, and the files it shares one with (common coupling); and external state, calls that
touch files, sockets and the network, databases, or other processes, each counted apart.

Per function, named with the classes, impls or modules around it: its line
span, source lines, lexical tokens, parameters, cyclomatic and cognitive complexity, and
nesting depth: the most control blocks (conditionals, loops, `match`, `try`, `with`) open around
any point in it, an `else if` chain counting as one level and a closure starting again. Branches
count the ways through, depth how far decisions enclose one another: a flat `match` of twenty
arms has depth 1.

Per file, from git history (whenever the path is in a git repository, in
`fp --json` and `fp show`): how many commits changed it, how many files changed with it in at
least two commits (and how many of those are in other modules), and when it
changed, how often a file depending on it changed too. Also its distinct authors: the
commit author and every `Co-authored-by` trailer in the message's trailer block, by email
case-insensitively, bots left out (where agents commit under one person's name with no
trailer this says nothing), the days
since its first and last change, and how scattered its co-change partners are (the entropy, in
bits, of its co-changes over them: 0 for one partner). And the code files it changes with
(in at least two commits) that no path in the dependency graph links it to, either way:
coupling an agent can't find by following imports. Merges, commits of more
than 50 files, bots, lockfiles and vendored paths are left out; renames are
followed. `fp mine git` prints the commits themselves.

Per function, from the names it uses (no studied tool measures these):

- imported names: distinct names it uses that an import brings into the file;
- local names: distinct names it uses that the file declares at top level;
- external ratio: imported / (imported + local), how much of what it uses an
  agent has to look up in other files;
- definition span: the mean distance in lines from the function to the
  top-level definitions it uses.

A use is an identifier in an expression or type: not a member (`x.attr`), not
the end of a path (`a::b`), not a definition's own name, not an import. There
is no scope analysis, so a local that shadows a file-level name counts as it.

Per file, from the dependency graph:

- the files it depends on, and afferent and efferent coupling (how many files
  depend on it, how many it depends on);
- third-party libraries it imports, and imports that name no analysed file;
- test-only imports kept apart: a Rust `use` or path inside `#[cfg(test)]` code or a `#[test]`
  function (in a file that isn't itself a test file) is a *test edge*, not a dependency: it is
  left out of the file's dependencies, afferent and efferent coupling, cycles, reach, two-way
  neighbours and rebuild radius. It still counts for the other file's test dependents, and a
  change to the imported file still affects the importing file's inline tests (it goes on only
  through test edges and test files, since tests use helpers in other files' test code, never through
  production edges: the tests of files that use the importer's code aren't affected through it). An import written
  in code as well as in tests is a dependency. Test files' own imports were always test edges;
  Python, TypeScript and Go have test code only in test files, so they need nothing more;
- the size of the dependency cycle it is in;
- reach: the lexical tokens in the files within `--hops` edges (`fp show`
  lists the files);
- whether nothing declares it (a Rust file no `mod` names isn't compiled,
  unless a build script or `include!` brings it in).
- its rebuild radius: the packages (nearest directory with a package manifest) holding it or a
  code file depending on it at any distance, which a change makes rebuild;
- its tests' reach: how far its nearest test is (0 inline or in the same directory, else
  directory steps, a mirrored `tests/` tree counting as beside it), the tokens of its smallest
  test, and how many of its tests assert against stored output (snapshots, golden files);
- name ambiguity: the names its code uses that two or more other files declare at top level,
  and how many files declare each name it uses on average (a grep for a definition finds that
  many);
- its interface: the items it exports (Rust's `pub` items, not `pub mod`; TypeScript's and
  JavaScript's exports; Python's top-level names without a leading `_`; Go's capitalised
  names), and how many of those other files import by name. A whole-module import names no
  item, so that count is a lower bound.

Rust imports are resolved without running cargo: crates by each package's
`Cargo.toml` (its dependencies, renamed, inherited from the workspace or
patched, and its `[lib]` and `[[bin]]` paths; a crate name no dependency
declares is the only analysed crate of that name), modules by path or
`#[path]` (the modules under a `#[path]` file follow it), a path starting
with a module or type declared in its scope (an inline `mod x {}`) as that
item, `use` paths by longest module prefix, re-exports (named,
aliased, grouped and glob) followed to the defining file, also for an item
named inside a longer path (`crate::Kind::A`). `mod` declarations count only for finding
undeclared files, not as dependencies. Known gaps: fully qualified paths
with no `use` make no edge.

Python modules are named from the packages (`__init__.py`) above a file and
the project root (`pyproject.toml`, `setup.py`, `setup.cfg`; a leading `src/`
is dropped). `from m import n` is the submodule `m.n` if there is one, else
`m`, with re-exports in `__init__.py` followed. Relative imports are found by
directory, so they reach through namespace packages. Imports that don't resolve
are the standard library (CPython's own list), a library, or, under one of the
project's own top-level packages or a namespace package the importer is in,
unresolved. Imports done through `importlib` aren't seen.

TypeScript specifiers resolve as the compiler does for relative paths
(`./x.js` may be `x.ts`; a directory is its `index` file), through the nearest
`tsconfig.json`'s `paths` and `baseUrl` (following `extends`), `package.json`
`imports` (`#x`), build output a tsconfig's `outDir` names that isn't in the
repository (`../out/gen/src/x.js` is the file `src/x.ts` under its `rootDir`;
the tsconfig's own directory when it sets none), and by the `package.json` name of the workspace's own packages
(their `exports`, `types` or `main`, with `dist/` read as `src/` when nothing is
built). A named import goes through re-exports to the file defining the name,
renames included; `export *` never passes on `default`. `require()`
and `import()` with a literal module count. Node's built-ins are the standard
library; an import of an existing file footprint doesn't read (a stylesheet,
a `.vue` file) is neither an edge nor unresolved. JavaScript files (`.js`, `.mjs`, `.cjs`, `.jsx`) are read as TypeScript.

A Go import names a package, which is a directory: the edge goes to each of
its non-test files. Packages are named by the nearest `go.mod`, so the
modules of one repository resolve to each other. Otherwise a path under the
file's own module is unresolved, one whose first element has no dot is the
standard library, and a library is named by the module `go.mod` requires.
Files a build constraint keeps out of every build (`//go:build ignore`) are no
package's. Files of one package use each other without imports, so
there are no edges between them.

"Lexical tokens" are the parser's tokens, not an LLM tokenizer's: they track
size, but are not a context-window cost.
