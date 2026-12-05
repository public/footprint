# Test selection semantics, per tool: what a changed file makes each tool run

Research for footprint (`fp`): for each changed file, which tests a repository's *actual* selection
tool runs, against which tests really depend on the file (fp's file graph), to show over-selection
caused by package/module structure. Every rule below cites a primary source (official docs or
source code). Where a rule was checked by running the tool, the run is described. Claims whose source
was not actually read for this note are marked **(not verified)**. Date: 2026-12-05.

**Verified by a run here:** cargo-nextest `rdeps()`/`deps()` (Rust fixture), jest
`--findRelatedTests` (JS fixture), vitest `related` (JS fixture), wicket's determinator (real repo).
Everything else (Go, gta, Nx, Turbo, Pants, Bazel, Buck2, pytest plugins) is from docs/source only;
their ground-truth commands are **untested**.

The note's fixtures were local scratch projects, not kept here (fixtures `fixture-js/`, `fixture-jest/`, a fresh build
of wicket's determinator in `det-target/`, comparison script `scripts/compare.py`, downloaded sources
in `src/`).

## 0. What is installed locally (home1, 2026-12-05)

| tool | state |
|---|---|
| cargo | 1.99.1 (`/usr/bin/cargo`) |
| cargo-nextest | 0.9.152 (`cargo nextest`; no `cargo-nextest` on PATH as a bare name, it is a cargo subcommand) |
| cargo-hack | missing |
| go, gotestsum | missing |
| node / npm / npx | v26.14.0 in `~/.local/opt/node/bin` (not on the default PATH) |
| jest 30.5.2, vitest 5.1.2 | installed into the scratch fixtures only (`npm i -D`), not globally |
| pytest, pytest-testmon, pytest-picked | missing (python3 present) |
| bazel / bazelisk, pants, buck2, nx, turbo | missing |
| fp | `/usr/local/bin/fp` |

So offline ground truth can be produced today for cargo, nextest, jest and vitest; Go, Python and
the build systems need installing first (Go toolchain and pytest are a package-manager install;
Bazel/Pants/Buck2 download themselves and need network on first run).

## 1. Two kinds of "selection" to model

1. **Static selection**: given the changed files, which tests are chosen to run at all (jest
   `--findRelatedTests`, nextest `rdeps()`, `nx affected`, `turbo --affected`, Pants
   `--changed-dependents`, Bazel `rdeps`, CI path filters, wicket's determinator).
2. **Result caching**: every test is "selected", but a cached pass is replayed unless an input
   changed (`go test` package-list mode, Bazel, Pants, Nx/Turbo task caches). The *effective*
   re-run set is what the cache key covers. For over-selection both count; the model is the same
   graph walk with a different unit and edge set.

`cargo test` and plain `pytest` do neither: they run what you name, every time.

---

## 2. Rust

### 2.1 `cargo test`

**Unit:** package (selected by `-p`/`--workspace`/default members) x target (lib unittests, bin
unittests, each integration test file, doctests of the lib). No change awareness, no result cache.

**Package selection rule** (cargo book, `cargo-test`, "Package Selection"; local clone
`~/src/third-party/rust-lang-cargo/doc/book/src/commands/cargo-test.md` lines 100-111):
"If the manifest is the root of a workspace then the workspaces default members are selected,
otherwise only the package defined by the manifest will be selected. ... If [`default-members`] is
not set, a virtual workspace will include all workspace members (equivalent to passing
`--workspace`), and a non-virtual workspace will include only the root crate itself."
`-p SPEC` (globs allowed) selects packages; `--exclude` only with `--workspace`.

**Target selection rule** (same file, "Target Selection", lines 147-171): with no target flags,
cargo test builds lib, bins (if integration tests are built), *examples (to ensure they compile, not
run)*, and runs lib as unit test, bins as unit tests, integration tests, and lib doctests.
The `test` field defaults to true "for lib, bins, and tests" (cargo-targets.md, "The `test` field");
examples and benches are not tested unless `test = true`; `doctest = false` disables doctests.
Integration tests live in `tests/` ("Integration tests go in the `tests` directory", project layout
guide `doc/book/src/guide/project-layout.md`), each file its own crate; auto-discovery details
(`tests/*.rs`, `tests/*/main.rs`) are in cargo-targets.md "Target auto-discovery" (line 321)
**(not verified line by line)**.

**What a change in crate A forces:** nothing about which tests *run* (cargo runs every selected
target; `src/ops/cargo_test.rs` `run_unit_tests`/`run_doc_tests` iterate all compiled test units, with
no cache lookup). It forces *rebuilds* of A and everything depending on A in the build graph, because
"a Fingerprint includes the Fingerprints of all dependencies" and the fingerprint tracks
"Immediate dependency's hashes" and "mtime of sources"
(`~/src/third-party/rust-lang-cargo/src/compiler/fingerprint/mod.rs` lines 60-100, 155-161).
`cargo test -p A` does **not** run tests of A's dependents. A CI that wants "A's change and everything
that could break" must compute the reverse closure itself (sections 2.2, 6).

**Granularity consequence for fp:** a crate is a single compilation unit: a change to any file in A
recompiles all of A, and every test target of every selected package runs. The natural "would run"
set for `cargo test -p A` is all test-bearing files of A; for `--workspace` it is every test.

**Detection:** `Cargo.toml` with `[workspace]` (+ `default-members`); CI scripts calling
`cargo test` (with or without `-p`). Absence of `.config/nextest.toml` and of `cargo nextest` in CI.

**Gaps:** `build.rs` and `include_str!`/`include_bytes!` inputs make non-Rust files real inputs
(cargo tracks them through dep-info, fingerprint mod.rs "dep-info files"); tests reading files at
run time (fixtures) are invisible to cargo and to any graph.

**Offline ground truth:** `cargo test -p A --no-run --message-format=json` lists the test
executables (each `compiler-artifact` with `profile.test == true`); `cargo test -p A -- --list` lists
test names. Needs dependencies vendored or in `~/.cargo/registry` (`--offline`).

### 2.2 cargo-nextest

**Unit:** test (binary-id + test name), filtered by package-level set operators. No changed-files
support: `cargo nextest run --help` (0.9.152) has no `--changed`/`--since` option, and the filterset
reference lists no git-based predicate (https://nexte.st/docs/filtersets/reference/).

**Rule** (https://nexte.st/docs/filtersets/reference/):
- `package(m)`: "Include all tests in packages (crates) matching" m.
- `deps(m)`: tests in m "and all of their (possibly transitive) dependencies."
- `rdeps(m)`: tests in m "and all the crates that (possibly transitively) depend on" m.
- also `kind()`, `binary()`, `binary_id()`, `test()`, `platform()`, `default()`.

Exact semantics from source: `nextest-filtering/src/compile.rs` `rdependencies_packages` inserts
every workspace package `p2` with `cache.depends_on(p2, id1)` (downloaded to `src/nx_compile.rs`).
`DependsCache::depends_on` is guppy's: "Returns true if `package_a` depends (directly or indirectly) on
`package_b`. ... This also returns true if `package_a` is the same as `package_b`"
(`~/src/third-party/guppy-rs-guppy/guppy/src/graph/graph_impl.rs` lines 279-287, 459-463). It walks
guppy's full `dep_graph` (`DfsSpace::new(&package_graph.dep_graph)`, line 455). Only workspace
packages are candidates (`cx_cache.workspace_packages`).

**Verified** (a local fixture, `fixture-rs`: `b` dev-depends on `a`, `c` depends on `b`, `d`
unrelated; `cargo nextest list -E ... --message-format json`, nextest 0.9.152):
`rdeps(=a)` -> tests of a (unit + `tests/it.rs`), b, **and c**; `rdeps(=b)` -> b, c;
`deps(=c)` -> c, b, **and a**. So dev-dependency edges are followed *and then chained through normal
edges*: c is selected for a change in a although building c never compiles a (b's dev-dependencies are
not part of c's build). That is a real over-approximation of nextest's (and guppy determinator's)
package closure versus Cargo's build graph.

**Config read:** `.config/nextest.toml` (profiles, `default-filter`, overrides), `Cargo.toml`
graph via `cargo metadata`.

**Detection:** `.config/nextest.toml`; `cargo nextest` / `taiki-e/install-action` with `nextest` in CI;
`-E 'rdeps(...)'` in scripts.

**Gaps:** nextest does not run doctests (wicket's gates.sh notes this and runs `cargo test --doc`
separately). Package-level: `rdeps(A)` runs every test of every dependent even if it never reaches
the changed file.

**Offline ground truth:** `cargo nextest list -E 'rdeps(=A)' --message-format json` (builds the
test binaries; add `--offline` with a populated registry).

### 2.3 Other Rust "changed" selectors

- **guppy `determinator`** (crate `determinator`, used by wicket, section 6.3): maps changed paths to
  packages (path inside a member's directory marks it; rules file overrides), simulates builds before
  and after manifest/lockfile changes, and returns `affected_set` = changed packages plus reverse
  transitive dependents (`~/src/third-party/guppy-rs-guppy/tools/determinator/src/determinator.rs`
  line 242 `reverse_index.affected_closure`; lines 139-154 say the *simulated builds* enable
  dev-dependencies; that the closure follows dev edges is stated by wicket's `rules.toml` header
  ("normal, dev and build dependencies") and is consistent with the nextest fixture above, but the
  reverse-index code was not read **(not verified)**). Default rules
  (`tools/determinator/default-rules.toml`): root `Cargo.toml`, `rust-toolchain`, `.cargo/config*`
  mark all; `Cargo.lock` marks none directly (analysed via simulated builds); README/LICENSE etc.
  none. A path in no package and matched by no rule marks everything (`PathMatch::NoMatches`).
- **cargo-hack**: feature-powerset and `--each-feature` runner (https://github.com/taiki-e/cargo-hack);
  no changed-files selector known **(README not read for this note)**.
- **cargo-workspaces `changed`**: lists packages changed since the last release tag, for publishing
  (https://github.com/pksunkara/cargo-workspaces#changed). Not re-read for this note: verify its
  dependent handling before modelling. Rarely used for tests.
- **cargo-ferris-wheel** (local clone `~/src/third-party/Ellipsis-Labs-cargo-ferris-wheel`): workspace
  cycle/affected analysis; check its README before modelling (not researched further here).

---

## 3. Go

### 3.1 `go test ./...` and `go test ./pkg`

**Unit:** package. Each package with tests gets one test binary that links the package's
`_test.go` files (internal tests, same package) plus the external test package `p_test`:
"Test files that declare a package with the suffix "_test" will be compiled as a separate package,
and then linked and run with the main test binary" (`go help test`,
https://pkg.go.dev/cmd/go#hdr-Test_packages).

**Pattern rule** (https://pkg.go.dev/cmd/go#hdr-Package_lists_and_patterns): `...` matches 0 or
more path elements; excluded: directories named `vendor`, `testdata`, directories containing a
`go.mod` (nested modules, "can only be matched by changing the working directory into module"),
names beginning with `_` or `.`, and directories matching an `ignore` directive in `go.mod`.

**Static selection:** none. `go test ./...` selects every package; `go test ./pkg` only that
package (dependents are not run).

**Result cache (the effective selection):** "In package list mode only, go test caches successful
package test results"; local directory mode (`go test` with no args) disables caching. "The rule for
a match in the cache is that the run involves the same test binary and the flags on the command line
come entirely from a restricted set of 'cacheable' test flags, defined as -benchtime, -coverprofile,
-cpu, -failfast, -fullpath, -list, -outputdir, -parallel, -run, -short, -skip, -timeout and -v.
... Tests that open files within the package's module or that consult environment variables only
match future runs in which the files and environment variables are unchanged." `-count=1` is the
idiomatic way to disable it (https://pkg.go.dev/cmd/go#hdr-Test_packages).

Source (`src/cmd/go/internal/test/test.go`, https://github.com/golang/go/blob/master/src/cmd/go/internal/test/test.go):
- key part 1: `fmt.Fprintf(h, "test binary %s args %q execcmd %q", id, cacheArgs, work.ExecCmd)` where
  `id` comes from `linkAction.BuildActionID()`; the `tryCacheWithID` comment says the lookup uses
  "the content hash of the test binary", stored also under an id that "uses the linker inputs".
  In `src/cmd/go/internal/work/exec.go`, `linkActionID` writes one
  `packagefile <importpath>=<object content ID>` line per package in the link action's deps, plus
  the main package's action ID. So the key changes when the compiled object of any package linked
  into the test binary changes: in effect any transitive dependency of the package, its `_test.go`
  files and its `p_test` package. (That the link action's deps list every transitively linked
  package follows from the linker's importcfg needing all of them; that construction code was not
  read **(not verified)**.) A change that leaves a dependency's object identical (comment-only edits
  may still change line info) does not invalidate.
- key part 2: `testAndInputKey(testID, testInputsID)`; the inputs ID hashes the test log the binary
  writes (`-test.testlogfile`): every `getenv` (value), `stat`/`open` (mtime+size, directories by
  entry listing), `chdir`; files outside the module/GOPATH/GOROOT root are not rechecked
  (`errFileNotInRoot`); GODEBUG is always hashed; a file newer than `modTimeCutoff = 2s` disables
  caching for that run.

**Rule for fp:** package P's tests re-run iff some file in `closure_deps(P ∪ P_test ∪ P's _test
files)` changed (Go files only; `//go:embed` files are compile inputs), or a file/env the test read at
run time changed. Unit is the package, edges are package imports, transitive, including test-only
imports.

**`go list -deps -test`** (https://pkg.go.dev/cmd/go#hdr-List_packages_or_modules): "The -deps flag
causes list to iterate over not just the named packages but also all their dependencies" (depth-first
post-order; non-named packages get `DepOnly`). "The -test flag causes list to report not only the
named packages but also their test binaries"; the binary's import path is the package path plus
`.test`, and packages recompiled for a test are reported as e.g. "math/rand [math/rand.test]" with
`ForTest` set. Package fields include `TestImports // imports from TestGoFiles`,
`XTestImports // imports from XTestGoFiles`, `EmbedFiles`. This is the
offline oracle for the package graph: `go list -deps -test -json ./...`.

**Detection:** `go.mod`/`go.work`; CI calling `go test ./...`. Caching is defeated by `-count=1` or
any non-cacheable test flag; build flags such as `-race` or `-tags` only change the test binary (a
different cache entry), they do not disable caching; with `-coverpkg` test.go hashes the covered
packages' build IDs (`c.covMeta`).

**gotestsum:** a formatter/runner around `go test -json`; it passes package arguments through and does
not select by change (https://github.com/gotestyourself/gotestsum README); its `--rerun-fails`
re-runs failed tests only. Not a selector (README not re-read for this note; verify before quoting).

**Affected-package tools:**
- **gta** (digitalocean/gta): differ maps changed dirs to packages (also packages that `//go:embed`
  a changed file; `testdata` changes mark the nearest non-ignored ancestor package as tests-only),
  then marks reverse transitive dependents. With `includeTransitiveTestDeps` (default true) test-only
  import edges are traversed like production edges; otherwise only direct test-only dependents are
  added (`gta.go` `markedPackages`, lines 239-445; downloaded to `src/gta_gta.go`). Comment admits a
  gap: "TODO(bc): handle changes to go.mod when vendoring is not being used."
- Bazel `rules_go`/Gazelle and Pants Go backend (sections 5.4, 5.5).

**Offline ground truth (untested here, no Go toolchain):** with modules in `GOMODCACHE`/vendor and `GOPROXY=off`:
`go test -json ./...` twice, change a file, run again; packages reported `(cached)` versus run.
Or compute statically: `go list -deps -test -json ./...` and take the reverse closure.

---

## 4. TypeScript / JavaScript

### 4.1 Jest: `--findRelatedTests`, `-o/--onlyChanged`, `--changedSince`, `--lastCommit`

**Unit:** test file.

**Rule** (CLI docs https://jestjs.io/docs/cli; source
`packages/jest-core/src/SearchSource.ts`, `packages/jest-resolve-dependencies/src/index.ts`,
downloaded to `src/`):
- `-o`, `--changedSince`, `--lastCommit`, `--changedFilesWithAncestor` get changed files from
  git/hg (`jest-changed-files`), then call `findRelatedTests(changedFiles)`; no SCM gives no tests.
- `findRelatedTests` = `DependencyResolver.resolveInverse(paths, isTestFilePath)`. Only changed
  paths **present in the haste FS** count (`if (this._hasteFS.exists(path))`, index.ts line 151);
  snapshot files map to their test. Then it builds the forward edge list for *every* file in the
  haste FS and repeatedly collects files depending on the changed set until fixpoint: reverse
  **transitive** closure. Results filtered by `isTestFilePath` (testMatch/testRegex,
  testPathIgnorePatterns). A changed test file selects itself.
- Edges: `hasteFS.getDependencies(file)` = the default dependency extractor's specifiers
  (`packages/jest-haste-map/src/lib/dependencyExtractor.ts`): comments stripped; `import`/`export
  ... from 'x'` (not `import type`), `require('x')`, `import('x')`, `jest.requireActual/requireMock/
  createMockFromModule('x')`; **string literals only**. `jest.mock('x')` is not an edge.
  Each specifier is resolved with the project resolver (so `moduleNameMapper`, `modulePaths`,
  `moduleDirectories`, `roots` apply); node core modules dropped; unresolvable specifiers dropped;
  a `__mocks__` sibling is added as a dependency too.
- The haste FS only holds files with `moduleFileExtensions` extensions
  (default `js mjs cjs jsx ts mts cts tsx json node`, https://jestjs.io/docs/configuration), inside
  `roots`, not matching `modulePathIgnorePatterns`. `node_modules` is not crawled unless
  `haste.retainAllFiles`.

**Verified on a fixture** (a local fixture, `fixture-jest`, jest 30.5.2,
`npx jest --listTests --findRelatedTests <file>`): changed `b.js` (imported by `a.js`, imported by
`a.test.js`) -> `a.test.js` (transitive); `style.css` (required by `a.js`) -> **nothing** (not in the
haste FS); `styleStub.js` (the `moduleNameMapper` target for `\.css$`) -> `a.test.js`; `d.js`
(reached only by `require("./" + "d")`) -> nothing; `package.json` -> nothing.

**Gaps / over-approximation:** file-level and transitive, so it is close to a file graph. Misses:
non-JS assets, dynamic requires, runtime fs reads, config changes (jest.config, babel config,
`setupFiles` changes are not edges unless imported). Over-approximates through barrel files
(`index.ts` re-exports) because edges are whole-file.

**Detection:** `jest.config.{js,ts,mjs,cjs,json}` or `"jest"` key in `package.json`; `jest` in
devDependencies; CI scripts with `--findRelatedTests`, `-o`, `--changedSince`. `lint-staged`
configs commonly run `jest --findRelatedTests --bail`.

**Offline ground truth:** `npx jest --listTests --findRelatedTests <files...>` (no test run; JSON with
`--json`). Changed-since form: `npx jest --listTests --changedSince=<ref>`.

### 4.2 Vitest: `vitest related`, `--changed`

**Unit:** test file.

**Rule** (CLI docs https://vitest.dev/guide/cli: "Run only tests that cover a list of source files";
source, vitest v5.1.2 / main, `packages/vitest/src/node/specifications.ts` `filterTestsBySource` and
`packages/vitest/src/node/affected-modules.ts` `AffectedModulesResolver`, downloaded to `src/`):
- `--changed[=ref]` asks the VCS provider (git; `mtime` needs `experimental.recordDependencies`)
  for changed files and treats them as `related`.
- If any related file matches `forceRerunTriggers` (default `["**/package.json", "**/{vitest,vite}.config.*"]`, read from the installed
  `node_modules/vitest/dist` of 5.1.2), **all** specs run.
- If a related file is a Vite config dependency, an env file loaded into `import.meta.env`, a
  `globalSetup` file or (through them) a setup/environment file, all specs of that project run.
- Otherwise each spec's graph is walked by **transforming modules through Vite** (plugins applied):
  edges are `transformed.deps` + `transformed.dynamicDeps` (static and dynamic imports with resolvable
  specifiers), plus files plugins add with `addWatchFile`; `node_modules` files are not tracked
  ("an existing file outside of node_modules, dependency changes are not tracked"); mocks from
  `vi.mock` are honoured (a statically mocked module is not walked from that spec); files that fail
  to transform count as affected; previously failed specs always run.
- With `experimental.recordDependencies`, it uses the modules actually loaded by each test at run
  time instead (`RecordedModulesResolver`), i.e. dynamic, coverage-like.
- Older vitest (v4.0.0 `specifications.ts` `getTestDependencies`) walked the SSR module graph from
  each spec the same way (deps + dynamicDeps, skipping node_modules) but without the
  config/env/setup/mocks refinements.

**Verified on a fixture** (a local fixture, `fixture-js`, vitest 5.1.2,
`npx vitest related <file> --run`): `b.js` -> 1 of 2 test files; `style.css` (imported by `a.js`) ->
1 of 2 (**unlike jest, CSS is an edge** because Vite resolves it); `package.json` -> 2 of 2
(forceRerunTriggers). (`vitest list` does not accept `--related` in 5.1.2: "Unknown option".)

**Gaps:** like jest at file level, but includes assets and dynamic imports with literal paths;
runtime `fs` reads still invisible. Vite plugins can add or hide edges, so a static model of vitest
must at least resolve `?raw`/CSS/asset imports as edges.

**Detection:** `vitest.config.*`, `vite.config.*` with `test:`, `vitest.workspace.*`/`projects`;
`vitest` in devDependencies; CI with `vitest related` or `--changed`.

**Offline ground truth:** `npx vitest related <files...> --run --reporter=json --outputFile=sel.json`
(runs the selected tests; the list is in the JSON). `--changed=<ref>` instead of file arguments.

### 4.3 Nx `affected`

Two modes. "Nx 23 and earlier use project-based affected"; "Running `nx migrate` to Nx 24 keeps that
behavior in existing workspaces" by writing `"affected": { "legacy": true }` to `nx.json`; "Remove the
setting, or set it to `false`, to use task-based affected"; "`NX_LEGACY_AFFECTED` overrides it for one
invocation: `true` uses project-based affected and `false` uses task-based"; "`nx graph --affected`
always shows projects" (https://nx.dev/docs/features/ci-features/affected). So: Nx <= 23 ->
project-based; Nx >= 24 -> task-based unless `affected.legacy: true` (migrated workspaces) or
`NX_LEGACY_AFFECTED=true`. Detection must read the Nx version, `nx.json` `affected.legacy`, and the
CI environment.

**Project-based (Nx <= 23; Nx 24 with `affected.legacy`):** "a changed file's owning project is found, and every
project that depends on that project is affected too. Then the requested target runs on all of them"
(Nx 23.3 release notes, https://nx.dev/blog/nx-23-3-release). CLI reference: affected projects are
"projects that have been changed and projects that depend on the changed projects"
(https://nx.dev/docs/reference/nx-commands). Source
(`packages/nx/src/project-graph/affected/affected-project-graph.ts`): touched projects come from
`runTouchedProjectLocators` (a native `locateTouchedProjects` plus the JS plugin's
`getTouchedProjects`), then `filterAffectedProjects` reverses the project graph and recursively adds
every reachable dependent (`addAffectedNodes` over `reverse(graph)`, shared visited set): reverse
transitive closure at **project** granularity. Graph edges: static/dynamic imports resolved through
tsconfig paths and workspace packages, `package.json` dependencies, and `implicitDependencies`
**(not verified: the locator/edge source files were not fetched; this is Nx's documented project
graph model from earlier versions)**.
Lock file: "By default, a change to your package manager's lock file affects every task";
`projectsAffectedByDependencyUpdates: "auto"` narrows to projects whose resolved deps changed
(https://nx.dev/docs/features/ci-features/affected). `.gitignore` and `.nxignore` paths are ignored.

**Task-based (opt-in in 23.3 via `NX_LEGACY_AFFECTED=false`; default from Nx 24):** "Nx
selects a task when your change touches one of its inputs, not by the task hierarchy in the task
graph"; tasks whose inputs (`namedInputs`, `{projectRoot}/**/*`, `^production` = dependencies'
production files) match a changed file are touched, and tasks reading their outputs follow.
"Task-based affected ignores implicit dependencies and only looks at inputs"
(https://nx.dev/blog/nx-23-3-release; https://nx.dev/docs/features/ci-features/affected). With the
common default `test: inputs: ["default", "^production"]`, a test task of project P is affected when
any file of P or any production file of any (transitive, through `^`) dependency changes; a spec
file change in a dependency no longer affects dependents.

**Unit:** project (and then *every* test of the project runs, unless the target itself does jest
`--findRelatedTests`).

**Detection:** `nx.json`, `project.json` files, `nx` in devDependencies; CI `nx affected -t test`,
`nrwl/nx-set-shas`.

**Offline ground truth:** `npx nx show projects --affected --base=<sha> --head=<sha> --json` or with
`--files=a,b` (no git needed); `npx nx affected -t test --graph=stdout` for tasks;
`--explain=stdout` (task-based) gives reasons as JSON. Needs `node_modules` installed; the daemon
can be disabled with `NX_DAEMON=false`.

### 4.4 Turborepo `--affected` / `--filter=...[ref]`

**Unit:** package (workspace member), optionally task (`futureFlags.affectedUsingTaskInputs`).

**Rule** (https://turborepo.dev/docs/reference/run): `--affected` "is equivalent to
`--filter=...[main...HEAD]`"; `[ref]` selects packages with changes, `...pkg` adds **dependents**,
`pkg...` dependencies, `^` omits the target itself. "By default, `--affected` operates at the package
level: if any file in a package changed, all of its tasks are selected." Shallow checkouts mark all
packages changed. Base/head overridable with `TURBO_SCM_BASE`/`TURBO_SCM_HEAD`.

File-to-package mapping (source `crates/turborepo-repository/src/change_mapper/package.rs` and
`mod.rs`): the deepest package directory containing the file owns it; a file in no package
invalidates **all** packages (`DefaultPackageChangeMapper`), unless a `globalDependencies` matcher is
configured, in which case non-global root files map to the root package; files matching
`globalDependencies` mark all; default global deps are `turbo.json`, `turbo.jsonc`, `.gitattributes`;
lockfile changes are analysed per package when contents are available (`LockfileChanged`), else all
packages (`LockfileChangedWithoutDetails`). Package edges are workspace `package.json`
dependencies, not source imports (Turborepo's documented package-graph model; **not verified** in the
source read here).

**Detection:** `turbo.json`/`turbo.jsonc`, `turbo` in devDependencies, `packageManager` workspaces;
CI `turbo run test --affected` or `--filter=...[origin/main]`.

**Offline ground truth:** `npx turbo run test --affected --dry=json` (or
`--filter='...[<sha>]' --dry=json`); `packages` and `tasks[].taskId` list the selection.

### 4.5 TypeScript project references (`tsc -b`)

Not a test selector **(handbook page not re-read for this note)**: `tsc --build` rebuilds a referenced project when its inputs or its references'
outputs (`.d.ts`) change (https://www.typescriptlang.org/docs/handbook/project-references.html). The
rebuild unit is the project; with `composite` it skips downstream rebuilds when the emitted `.d.ts` is
unchanged. Relevant only as Nx/Turbo project boundaries or for build-then-test CI.

---

## 5. Python, and the polyglot build systems

### 5.1 pytest

No selection by change. Arguments are paths/node IDs; collection follows `testpaths`,
`python_files` (default `test_*.py *_test.py`), `python_classes`, `python_functions`, **(reference page not re-read for this note)**
`norecursedirs` (https://docs.pytest.org/en/stable/reference/reference.html#ini-options-ref). A CI
that runs `pytest tests/pkg_x` selects by directory (section 6).

### 5.2 pytest-testmon

**Unit:** test function (node ID). **Rule:** dynamic, coverage-based. "It records which code each test
executes (with Coverage.py)" and deselects tests whose code did not change; it "compares file
contents, not commits" (https://testmon.org/). Granularity is the code *block*: "It splits the code
into blocks ... testmon doesn't store the whole code of the block but just a checksum of it. ...
testmon determines which blocks does test_s.py::test_add depend on ... we re-execute dependent tests
even on smallest change" (https://testmon.org/blog/determining-affected-tests/). Blocks are
function/method bodies with holes for nested blocks, so a change inside one function only reruns
tests that executed that function (finer than file). It also tracks the Python version, environment
variables, and installed package versions; it does **not** track "static files (txt, xml, other
project assets)" or network services (https://testmon.org/local/). Failed tests always re-run.
Data in `.testmondata`. Flags: `--testmon`, `--testmon-noselect`, `--testmon-forceselect`,
`--testmon-nocollect`, `--testmon-env`, `--no-testmon`.

**Detection:** `pytest-testmon` in requirements/pyproject; `--testmon` in `addopts` or CI; a committed
or cached `.testmondata`.

**Offline ground truth:** `pytest --testmon` once to record, edit, then
`pytest --testmon --collect-only -q` lists the selection. Needs the full test suite to run once
(it is a trace, not a static graph). This is the closest available oracle for "tests that really
depend on the file", finer than fp's static graph.

### 5.3 pytest-picked

**Unit:** test file / test directory. **Rule:** runs tests only from changed **test** files and
folders (git `--mode=unstaged` default, or `--mode=branch` against `--parent-branch`, default
`main`); the file convention is pytest's `python_files` ini option
(`pytest_picked/plugin.py` `_get_affected_paths`: `config._getini("python_files")`, result becomes
`config.args`; README https://github.com/anapaulagomes/pytest-picked). A changed *source* file selects
nothing. No graph at all; under-selects by design.

**Offline ground truth:** `pytest --picked --collect-only -q` in a git checkout.

### 5.4 Pants (Python, Go, JVM, shell, JS)

**Unit:** file-level target. "Targets for first-party code, like `resources` and `python_tests`, will
generate one target for each file in their `sources` field" (python_tests -> python_test per file)
(https://www.pantsbuild.org/stable/docs/using-pants/key-concepts/targets-and-build-files).

**Rule:** `--changed-since=<ref>` (or `--changed-diffspec`) gives the owning targets of changed files;
`--changed-dependents=none|direct|transitive`, default `none`
(https://www.pantsbuild.org/stable/reference/subsystems/changed). "Any change to a single dependency
within a lockfile or a target generator" is treated as a change to all users of that dependency,
transitively (https://www.pantsbuild.org/stable/docs/using-pants/advanced-target-selection). Then
`pants test` runs the test targets in that set, with results cached **(not verified)** by the hash of each test
target's transitive inputs (pantsd/local cache).

Edges (Python dependency inference, `[python-infer]`,
https://pantsbuild.org/dev/reference/subsystems/python-infer): `imports=True` (static imports mapped
to owning first-party targets or third-party requirements), `string_imports=False`,
`assets=False`, `init_files="content_only"` (ancestor `__init__.py` is a real dependency only when it
has content), `conftests=True` (tests depend on `conftest.py` in their and ancestor dirs),
`entry_points=True`, `unowned_dependency_behavior="warning"`, `ambiguity_resolution="none"`
(ambiguous imports get no edge). Explicit `dependencies=[...]` in BUILD files augment inference;
`!` excludes. Files/resources are not inferred by default.

**Detection:** `pants.toml`, `BUILD`/`BUILD.pants` files, `pants` launcher script; CI
`pants --changed-since=origin/main --changed-dependents=transitive test`.

**Offline ground truth:** `pants --changed-since=<ref> --changed-dependents=transitive list
--filter-target-type=python_test` (lists, does not run). Or `pants dependents --transitive <file>`.
Needs Pants' own download and resolved lockfiles on first run.

### 5.5 Bazel

**Unit:** test target (`*_test` rule, a whole binary: "The whole test target (not individual methods
or tests) is given a limited amount of time", https://bazel.build/reference/test-encyclopedia).

**Static selection:** none built in; CI computes it. Query language
(https://bazel.build/query/language): "`rdeps(u, x)` ... evaluates to the reverse dependencies of
the argument set x within the transitive closure of the universe set u"; optional depth;
`tests(x)` "returns the set of all test rules in set x, expanding any test_suite rules"; source
files are targets of kind "source file", so `rdeps(//..., //pkg:file.py)` should work with the file label
**(not verified: the page does not say so explicitly)**.
Typical: `bazel query 'kind(".*_test", rdeps(//..., set(<file labels>)))'`. Granularity of the
graph is whatever the BUILD files declare: one `go_library` per package (Gazelle), often one
`py_library` per directory, so over-selection is set by target size, not by imports.

**Result cache (effective selection):** `--cache_test_results=auto` (default): "Bazel will only rerun
a test if ... Bazel detects changes in the test or its dependencies; the test is marked as external;
multiple test runs were requested with --runs_per_test; the test failed"
(https://bazel.build/docs/user-manual). **(Not verified:)** the test action key covers all transitive inputs of the test
target (sources, deps' outputs, data files, flags, test env).

**CI tools** (section 6.1): `target-determinator`, `bazel-diff`.

**Detection:** `MODULE.bazel`, `WORKSPACE`/`WORKSPACE.bazel`, `BUILD`/`BUILD.bazel`, `.bazelrc`,
`.bazelversion`; CI `bazel test //...`.

**Offline ground truth:** `bazel query 'tests(rdeps(//..., set(//pkg:a.py)))' --output=label`
(needs external repos fetched once; `--nofetch` afterwards).

### 5.6 Buck2

Same model as Bazel at target granularity. `buck2 uquery`/`cquery`: `rdeps(universe, targets[,
depth])` "Find the reverse dependencies of the targets in the given target universe"; `owner(file)`
"Targets owning the given file"; `testsof(x)` "Returns the test targets associated with the
targets" (https://buck2.build/docs/users/query/uquery/); that this goes through the rule's `tests`
attribute is **not verified**. Typical CI:
`buck2 uquery 'testsof(rdeps(//..., owner(<file>)))'`. Detection: `.buckconfig`, `BUCK`/`TARGETS`
files, `.buckroot`.

---

## 6. CI-side selection from the git diff (the common case in practice)

Most repositories do not use a tool's built-in "changed" mode; their CI computes the changed files
(`git diff --name-only base...HEAD`) and maps them to a selection. The rule is whatever the
workflow file or script says, so fp has to read it (or the repo declares it).

### 6.1 Common patterns and their rules

| pattern | rule | transitive? | unit |
|---|---|---|---|
| Workflow path filters: GitHub Actions `on.push/pull_request.paths`/`paths-ignore` | globs (`*`, `**`, `!` negation, order matters) over the changed-file list; three-dot diff for PRs, two-dot for pushes; >1,000 commits or diff timeout -> always run; only first 3,000 files considered (https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax) | no | whole workflow |
| dorny/paths-filter, tj-actions/changed-files | named filters of picomatch globs; output `filter=true` if "any changed file matches at least one of the filter's rules" (`predicate-quantifier: some`, or `every`); base = PR base, previous commit on push, or merge-base for feature branches; `list-files` outputs matching files (https://github.com/dorny/paths-filter) | no | job/step, by `if:` |
| Directory prefix -> package (`git diff ... \| cut -d/ -f1-2 \| sort -u` then `cargo test -p`, `go test ./$dir/...`, `pytest $dir`) | first N path components name the package | no (unless the script adds dependents) | package |
| Directory -> package -> reverse deps (gta, guppy determinator, Nx, Turbo, Pants, Bazel rdeps scripts) | deepest owning package, then reverse transitive closure | yes | package/target |
| Before/after graph hashing (target-determinator, bazel-diff, guppy determinator for manifests, Nx task inputs, Turbo task hashes) | a target is affected iff its hash (own inputs + deps' hashes) differs between base and head | yes, by construction | target/task |

Tools:
- **guppy determinator** (Rust, section 2.3). **gta** (Go, section 3.1).
- **target-determinator** (bazel-contrib): "computes which targets have changed between two commits"
  using cquery and hashing; `--targets` "Targets to consider. Accepts any valid bazel query
  expression" (https://github.com/bazel-contrib/target-determinator). Configured-target granularity,
  catches changes to BUILD/flags/toolchains that `rdeps` of file labels misses.
- **bazel-diff** (Tinder): `generate-hashes` at both revisions, where the hash is "a canonical SHA256
  value representing all attributes and inputs into a target. For source_file inputs the content of
  the file are converted into a SHA256 value", then `get-impacted-targets`; impacted includes targets
  "impacted only due to a change in one of their target dependencies"
  (https://github.com/Tinder/bazel-diff).
- **Nx / Turbo / Pants** as in sections 4.3, 4.4, 5.4, invoked from CI with `--base`.

### 6.2 How fp could detect and model a repo's CI selection

1. **Read the CI entry points**: `.github/workflows/*.yml`, `.gitlab-ci.yml`, `.circleci/config.yml`,
   `.buildkite/*`, `Jenkinsfile`, `.mf/workflows/*.yml`, `azure-pipelines.yml`. Extract the `run:`
   commands and the scripts they call (`ci/*.sh`, `scripts/*`, `xtask`, `Makefile`/`justfile`
   targets). Recognise, in order of confidence:
   - known selector invocations: `cargo nextest ... -E 'rdeps(...)'`, `nx affected`,
     `turbo ... --affected|--filter=...[...]`, `jest --findRelatedTests|-o|--changedSince`,
     `vitest related|--changed`, `pants --changed-since ... --changed-dependents=...`,
     `bazel query ... rdeps(...)`, `target-determinator`, `bazel-diff`, `gta`, a `determinator` crate
     dependency in a CI helper's `Cargo.toml`, `pytest --testmon|--picked`;
   - path filters: `on.*.paths`, `paths-ignore`, `dorny/paths-filter` filter YAML, `changed-files`
     `files:` inputs. These are pure glob -> job mappings fp can evaluate exactly;
   - hand-written `git diff --name-only` pipelines: flag as "custom selection", show the script, and
     do not guess its rule.
2. **Fall back to the plain runner**: `cargo test --workspace`/default members, `go test ./...`,
   `pytest`, `jest`/`vitest` with no change flags = everything is selected (with Go's and Bazel's
   result cache as the effective re-run set).
3. **Let the repo declare it** where (1) cannot be decided: e.g. an `fp` config entry
   `[test-selection] tool = "nextest-rdeps" | "go-cache" | "jest-related" | "nx-affected" |
   "turbo-affected" | "pants-transitive" | "bazel-rdeps" | "paths" | "command"`, with `command =
   "ci/determinator ... --files -"` meaning "run this, feed changed paths on stdin, read the
   selection" (a protocol wicket's determinator already speaks: `--files -`).

### 6.3 Wicket as a worked example

**Where:** `.mf/workflows/ci.yml` runs `ci/gates.sh --only <part> --affected --base main` in four jobs
(lines 15-55). `ci/gates.sh` (lines 91-98) runs
`cargo run -q --locked --manifest-path ci/determinator/Cargo.toml -- --base "$base" --worktree` and
reads `key=value` lines (`crates`, `args`, `filter`, `doc_args`, `suites`, `fuzz`). A failing
determinator selects everything. The determinator is a standalone crate (`ci/determinator/`,
package `wicket-affected`) on guppy 0.19.1 and `determinator` 0.13.0, with
`ci/determinator/rules.toml` (path rules) and `ci/determinator/suites.toml` (suites).

**Exact rule** (`ci/determinator/src/lib.rs` `Selection::compute`, `src/main.rs` `select`):
1. Changed files = committed since merge-base with `--base`, plus uncommitted/untracked with
   `--worktree` (or `--files FILE|-`). No files -> everything.
2. Each path goes through `rules.toml` first (first match wins; `post-rule` `skip`, `skip-rules`,
   `fallthrough`), then the determinator's defaults. Rule results: `mark-changed = "all"` (the
   determinator itself, `ci/gates.sh`, `.mf/excluded-tests.txt`, toolchain, `.cargo/**`,
   `.config/**`, `third_party/**`) -> everything; `mark-changed = []` (docs, `**/*.md`, workflows, most
   `ci/*` scripts, `fuzz/**`, `verification/**`, `deploy/**`) -> no crate; `mark-changed = [crates]`
   for files a crate reads from outside its directory (e.g. `web/**` and `docs/reference/cli.md` ->
   `wicket-console`; `examples/**` -> seven crates; `images/**` -> `wicket-agent`,
   `wicket-control`). A path inside a member directory marks that crate (deepest member). A path no
   rule and no crate claims -> everything.
3. Manifest or `Cargo.lock` changes: build the package graph at the merge base too and mark crates
   whose simulated build differs (`summary_changed_set`).
4. `affected` = changed crates + all workspace crates depending on them, transitively, through
   normal, dev and build dependencies (`set.affected_set`).
5. Rust tests run as `cargo nextest run <-p for each affected crate> -E 'rdeps(=root1) | ...'`
   where roots are the changed crates not already covered by another root's `rdeps()`; doctests run
   with `cargo test --doc` over affected crates that have a doctest (`doctest_crates`).
6. Suites (end-to-end, fuzz targets, proofs) run when a changed path matches the suite's `paths`
   globs or one of its `packages` is affected; "binary" suites only by crates whose own non-test code
   changed (`built`). `[tests]` globs (`crates/*/tests/**`, `crates/*/benches/**`,
   `src/**/tests.rs`, `*_tests.rs`, `src/**/tests/**`, `testdata/**`) keep test-only edits from
   triggering binary suites.

So wicket's rule is nextest's `rdeps()` at crate granularity, with a hand-maintained table for
non-Rust inputs, failing towards everything.

**How far it is from the file graph.** Selection from a fresh build of the determinator at the
current tree (`det-target/debug/wicket-affected --files -`); file graph from
`fp crates --json --exclude target/` (657 files); "test-bearing file" = fp `is_test` or
`test_tokens > 0` (418 files in 35 crates under `crates/`; `wicket-driver-opensandbox` lives in
`examples/drivers/` and is not counted). Crate directory names were checked against
`cargo metadata --no-deps`: every member under `crates/` has directory name = package name.
Samples: 40 random non-test `.rs` files under `crates/*/src/`, seeds 1 and 2.

fp's Rust graph misses many real edges, so two file graphs were used:
(a) fp's raw graph (`scripts/compare.py`), and (b) fp's graph plus grep edges `F -> M` whenever F's
non-comment lines mention `<crate_ident>::<module path of M>` or (same crate) `crate::<module path>`
(`scripts/compare2.py`; 993 edges added). (b) still misses `super::` paths, re-exported items and
`mod`/`pub use` edges into `lib.rs`, so it is still a lower bound on true file-level dependents.

| sample | CI median test files | raw fp median | augmented median | CI / raw (sum) | CI / augmented (sum) |
|---|---|---|---|---|---|
| seed 1 | 232 | 14 | 108 | 3.9x | 2.3x |
| seed 2 | 188 | 33 | 107 | 3.1x | 1.9x |

- Read the ratios as **upper bounds** on wicket's over-selection: the true file-level closure is at
  least the augmented one, so crate-level selection runs at most ~2x the test files that really
  reach the change on these samples; per-file it ranges from 1x (files every test reaches) to
  ~190x (e.g. `crates/wicket-sandbox/src/driver.rs` and `crates/wicket-egress/src/lib.rs`: 190 and
  189 CI test files vs 2 and 1 in both graphs; both are probably graph gaps too: `mod` and `pub use`
  declarations are not edges, and items used through re-exports are not traced).
- In neither graph did any file reach a test file outside CI's selection (after excluding comment
  lines; a doc comment naming `wicket_control::noderun` had produced a false edge).
- Raw fp undercounts badly: `crates/wicket-core/src/time.rs` has 1 test file in fp's closure but
  62 files mention `wicket_core::time`/`crate::time`; augmented closure 332, CI 391.
- Test-only edits over-select hardest: `crates/wicket-core/tests/loom_budget.rs` (an integration
  test, a crate of its own that nothing can depend on) marks `wicket-core` changed, so CI runs
  `rdeps(=wicket-core)`: 31 crates. The determinator labels it "(its tests only)" but that label only
  narrows binary suites, not the Rust test selection. Real dependents: the file itself.
- The dev-dependency chaining shown by the nextest fixture (section 2.2) applies here too, since the
  filter is `rdeps(=root)`.
- fp gap found on the way: `wicket_proxy::sockpath::listen` written inline (not in a `use`) in
  `crates/wicket-llm/src/llm.rs` resolves to `crates/wicket-proxy/src/lib.rs` rather than
  `sockpath.rs`, so `fp show crates/wicket-proxy/src/sockpath.rs` reports 0 dependents although 9
  files use it.
- A local leftover build, `ci/determinator/target/debug/wicket-affected` (Nov 28, not in git),
  predates the `docs/reference/cli.md -> wicket-console` rule (source Nov 30) and selects only
  `wicket-cli` for that file; `gates.sh` always uses `cargo run`, so CI is unaffected.
- Other workflows: `.mf/workflows/e2e.yml` runs `ci/gates.sh --only-e2e --suites quick` and
  `e2e-nightly.yml` a fixed suite list; neither passes `--affected`, so they do not use the selection.
  `build.yml` builds main and runs no tests.

---

## 7. Summary table

| tool | unit | rule summary (changed file -> selected tests) | detection | offline ground-truth command ([run] = executed here, [untested] = from docs) |
|---|---|---|---|---|
| `cargo test` | package x target | no change awareness: all test targets (lib/bin unittests, `tests/*.rs`, lib doctests; examples built only) of selected packages (`-p`, `--workspace`, or default members; virtual ws = all) | `Cargo.toml` `[workspace]`, CI `cargo test` | `cargo test -p A --no-run --message-format=json`; `cargo test -p A -- --list` [untested] |
| cargo-nextest | test, filtered per package | `rdeps(A)`: tests of A and every workspace crate depending on A transitively over normal+build+dev edges, dev edges chained (c -> b -dev-> a selects c); `deps()`, `package()` likewise; no git mode | `.config/nextest.toml`, CI `cargo nextest` | `cargo nextest list -E 'rdeps(=A)' --message-format json` [run] |
| guppy determinator (Rust CI) | package | path -> deepest member (rules first; unclaimed path = all) + simulated-build diff for manifests/lockfile; then reverse closure incl. dev deps | `determinator` crate in a CI helper | the helper's own CLI (wicket: `wicket-affected --files -`) [untested] |
| `go test` (+cache) | package | all named packages run; cached pass replayed unless test-binary build ID (any transitive dep incl. test imports, embeds) or read files/env changed, or non-cacheable flag | `go.mod`, CI `go test ./...`, `-count=1` disables | `go list -deps -test -json ./...` (static); `go test -json ./...` before/after (cache) [untested] |
| gta (Go) | package | changed dirs (+embedders, testdata -> ancestor) -> packages -> reverse transitive closure, test-only edges traversed by default | `gta` in CI | `gta -include "$(go list -m)/"` [untested] |
| gotestsum | (none) | runner/formatter over `go test -json`; no selection | `gotestsum` in CI | n/a |
| jest `--findRelatedTests`/`-o`/`--changedSince` | test file | changed file must be in haste FS (moduleFileExtensions); reverse transitive closure over literal import/require/import() edges resolved with moduleNameMapper; filtered by testMatch | `jest.config.*`, `"jest"` in package.json, lint-staged | `npx jest --listTests --findRelatedTests <files>` [run] |
| vitest `related`/`--changed` | test file | forceRerunTriggers (package.json, vite/vitest config) -> all; config/env/globalSetup -> project; else Vite-transformed import graph (static+dynamic, assets, not node_modules), mocks honoured, failed specs always | `vitest.config.*`, `vite.config.*` `test:` | `npx vitest related <files> --run --reporter=json --outputFile=sel.json` [run] |
| Nx `affected` (project-based: Nx <= 23, or `affected.legacy`) | project | owning project(s) + reverse transitive dependents in project graph (imports, package.json, implicitDependencies); lockfile -> all unless `projectsAffectedByDependencyUpdates` | `nx.json`, `project.json` | `npx nx show projects --affected --files=<a,b> --json` [untested] |
| Nx `affected` (task-based: Nx >= 24 default, 23.3 opt-in) | task | tasks whose `inputs` match a changed file, then tasks consuming their outputs; implicitDependencies ignored | `NX_LEGACY_AFFECTED=false`, Nx >= 24 | `npx nx affected -t test --explain=stdout` [untested] |
| Turborepo `--affected`/`--filter=...[ref]` | package (task opt-in) | deepest owning package; file in no package -> all (or root with globalDependencies); globalDependencies/turbo.json -> all; `...` adds package.json dependents | `turbo.json` | `npx turbo run test --affected --dry=json` [untested] |
| pytest | path | what is named (`testpaths`, `python_files`) | `pytest.ini`, `[tool.pytest]` | `pytest --collect-only -q <paths>` [untested] |
| pytest-testmon | test function | coverage trace per test; rerun if any executed code block checksum, env var, Python or package version changed; not static files | `--testmon`, `.testmondata` | `pytest --testmon --collect-only -q` (after one recording run) [untested] |
| pytest-picked | test file | only changed test files/dirs (per `python_files`); source changes select nothing | `--picked` | `pytest --picked --collect-only -q` [untested] |
| Pants | file-level target | owners of changed files, `--changed-dependents=transitive` adds reverse closure over inferred imports, conftest, non-empty `__init__`; lockfile change -> all users; results cached per target | `pants.toml`, `BUILD` | `pants --changed-since=<ref> --changed-dependents=transitive list` [untested] |
| Bazel | test target | `tests(rdeps(//..., set(<file labels>)))` in CI scripts; cache: rerun iff any transitive input changed, external, runs_per_test, or failed | `MODULE.bazel`, `BUILD.bazel` | `bazel query 'tests(rdeps(//..., set(//p:f)))'` [untested] |
| target-determinator / bazel-diff | (configured) target | targets whose hash (attrs + inputs + deps' hashes) differs between two revisions | in CI | `target-determinator <base>`; `bazel-diff generate-hashes` x2 + `get-impacted-targets` [untested] |
| Buck2 | target | `testsof(rdeps(//..., owner(<file>)))` | `.buckconfig`, `BUCK` | `buck2 uquery 'testsof(rdeps(//..., owner(f)))'` [untested] |
| CI path filters (GH `paths:`, dorny/paths-filter, changed-files) | workflow / job | glob match over changed files (any file matches any rule, by default); no dependency closure | workflow YAML | evaluate the globs over the diff (exact, no tool needed) [exact, no tool] |
| CI directory-prefix scripts | package | `git diff --name-only` -> leading path components -> `-p`/`./dir/...`/`pytest dir`; usually not transitive | `git diff --name-only` in CI scripts | run the script with a fixed diff [untested] |
| wicket (`ci/determinator` + `ci/gates.sh`) | crate (+suites) | guppy determinator with `rules.toml`, reverse closure incl. dev deps, nextest `rdeps(=root)`, doctests on affected crates, suites by globs/packages | `.mf/workflows/ci.yml` -> `ci/gates.sh --affected` | `cargo run --manifest-path ci/determinator/Cargo.toml -- --files -` [run] |

## 8. Recommendation: what fp should model first

fp already has a file graph and test-to-code links. The cheapest accurate models are the ones whose
selection is "map file to a unit, then reverse-close over a package graph fp can read from a
manifest", because the over-selection number is then exact and needs no tool run:

1. **Cargo package-level (`cargo test -p` / nextest `rdeps()` / guppy determinator)** first.
   Unit = workspace member (deepest directory with a `Cargo.toml` that is a member), edges from
   `cargo metadata` (normal+build+dev, with dev edges chained as nextest does), rule = reverse transitive closure, tests = all test-bearing
   files of the selected crates (+ examples with `test = true`, doctests if the lib has `///` code
   blocks). Ground truth is available offline right now (cargo 1.99.1, nextest 0.9.152), and wicket
   is a ready real-world fixture (crate-level selection runs up to ~2-4x the test files the file graph
   links to a change, section 6.3). Model the integration-test special case
   (a `tests/*.rs` change marks the whole crate under package-level tools).
2. **Go package + test cache.** Unit = package directory, edges from imports incl. `TestImports`/
   `XTestImports`, rule = reverse transitive closure (identical for gta and for `go test` cache
   invalidation). fp's Go imports are already package-level, so this is mostly regrouping.
   Needs a Go toolchain for ground truth (`go list -deps -test -json`).
3. **CI path filters and workflow detection** (section 6.2): glob evaluation is exact and cheap,
   and detection tells fp which of the other models applies. Ship detection with a
   "custom selection, not modelled" verdict for hand-written diff scripts, plus a repo-declared
   override.
4. **Nx (legacy project mode) and Turborepo package mode**: both are "deepest owning project/package,
   then reverse closure", differing in edges (Nx: source imports + package.json + implicit; Turbo:
   package.json only) and in what marks all (lockfile, root files, globalDependencies). Same code as
   (1) with different unit discovery.
5. **jest/vitest**: their selection is already file-level, so the gap vs fp's graph is small and
   mostly edge-set differences (jest drops non-JS assets and `jest.mock`; vitest includes assets and
   dynamic imports, and reruns everything on `package.json`). Useful mainly as a validation oracle
   for fp's TS resolver.
6. **Pants / Bazel / Buck2** last: they need BUILD-file parsing (Bazel/Buck2 target granularity
   decides the gap) or the tool itself; Pants' file-level targets make its gap small, like jest.
   pytest-testmon is the best "really depends" oracle for Python, but needs a recorded run.

Before trusting per-file numbers, fix fp's Rust resolution of fully qualified paths used in
expressions (`crate_name::module::item` outside `use`), which currently attaches the edge to the
crate root (section 6.3 caveat).
