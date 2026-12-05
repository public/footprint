# fp test-suite survey: cases to borrow from third-party dependency tools

Date: 2026-12-05. fp under test: ~/src/footprint @ 4c76a7821d474ba38e54358905cabcac187c6679,
release binary ~/work/footprint-target/release/fp (not rebuilt during the survey).

Method: for each project, its tests with fixture projects and expected import/dependency results
were read (expected results come from test sources and snapshots; no third-party test suite was
run). Each case was materialised (inline fixtures written out as file trees) or copied, and fp
was run with `bin/fpedges <dir> <name> [--js2ts]` (`fp --json --no-history --no-agents`), output
in `run/<name>/` and the console. Comparison rules are in `conventions.md`: file-level edges,
re-exports followed to the defining file, Go imports fan out to every non-test file of the
package, assets give nothing, own-namespace misses are `unresolved`, std/builtins dropped,
symbol-level results n/a. Plain JS is not analysed by fp, so JS fixtures were run after renaming
to TS (`--js2ts`, rows marked "(js2ts)"). Every `disagree` has a minimal repro under `run/`,
`probe/`, `cases/` or `stage/`, and was checked against src/resolve/<lang>.rs,
src/imports/<lang>.rs and the existing tests to make sure the behaviour is not deliberate.
Three were re-run independently while assembling this file (Rust inline-module shadow, TS
renamed re-export, Python relative import past a namespace dir): all reproduce.

Caveat found while running: outside a git checkout fp does not apply `.gitignore`, so it analyses
`node_modules` in fixtures (dependency-cruiser #22). Port such fixtures into the fp repo (inside
git) or exclude node_modules explicitly.

## Counts (computed from the tables by bin/count.py, then two hand corrections: golang-tools
#12 is split "agree for the present package, disagree for the missing one" and counted as a
disagree; ast-metrics row A2-A7 is six n/a cases. golang-tools #14 was re-classified from
disagree to n/a during review.)

| Language | Cases | Agree | Disagree | n/a | Not run |
|---|---|---|---|---|---|
| Python (ast-metrics, grimp, import-linter, pydeps) | 66 | 50 | 4 (3 distinct: import-linter repeats grimp #12) | 11 | 1 |
| TypeScript/JS (ast-metrics, dependency-cruiser, madge, knip) | 116 | 73 | 20 | 21 | 2 |
| Rust (ast-metrics, cargo-modules, rust-analyzer, cargo-cycles) | 102 | 54 | 27 | 20 | 1 |
| Go (ast-metrics, golang-tools, goda) | 38 | 28 | 3 | 7 | 0 |
| Graph assembly, language-independent (ast-metrics) | 7 | 1 | 0 | 6 | 0 |
| **Total** | **329** | **206** | **54** | **65** | **4** |

Plus 19 guppy determinator cases (G1-G19), recorded as ground truth for cargo test selection,
not run (fixtures are cargo-metadata JSON). The rust-analyzer rows cover 92 fixtures (row 63
alone groups 19 single-file fixtures that agree); its 25 disagree rows collapse to ~12 causes
(D1-D13). Counted per row, as in each table.

## Licences

| Project | Licence | Porting note |
|---|---|---|
| Halleck45-ast-metrics | MIT | fixtures inline Go strings; keep notice (fp already credits it) |
| python-grimp-grimp | BSD-2-Clause | keep notice |
| seddonym-import-linter | BSD-2-Clause | keep notice |
| thebjorn-pydeps | BSD-2-Clause | keep notice |
| sverweij-dependency-cruiser | MIT | |
| pahen-madge | MIT | |
| webpro-nl-knip | ISC | |
| regexident-cargo-modules | **MPL-2.0** | fixture files carry MPL headers: a verbatim copy stays MPL (file-level copyleft). Re-write the layouts (they are trivial) instead of copying |
| rust-lang-rust-analyzer | MIT OR Apache-2.0 | |
| minfx-ai-cargo-cycles | Apache-2.0 | keep NOTICE/attribution if copying |
| golang-tools | BSD-3-Clause + PATENTS grant | keep notice |
| loov-goda | MIT | its alpha.test golden graph matches fp exactly; good ready-made fixture |
| guppy-rs-guppy | MIT OR Apache-2.0 | |

No fixture directory carries its own licence; no GPL anywhere.

## Ranked list of cases to port first

Disagreements first (ranked by harm: wrong edge > missing edge/false library > miscount), then
uncovered features where fp already agrees (regression guards). Fixture names are proposals
under tests/fixtures/.

### A. Disagreements (likely fp bugs)

1. **Rust: names of inline `mod x {}` blocks are not in scope** (cargo-modules #102, #172;
   rust-analyzer glob fixtures; D7). Worst case: an inline module named like a workspace crate
   produces a false cross-crate edge. Fixture `rust_inline_mods/`: workspace `app`, `util` (app
   depends on util); app/src/lib.rs
   `mod util { pub fn x() {} } pub mod a { use self::b::X; pub mod b { pub struct X; } pub mod c { pub struct Y; } pub struct Z { x: X, y: c::Y } } pub fn f() { util::x() }`;
   util/src/lib.rs `pub fn x() {}`. Expected: no edges, `libraries` empty, unresolved 0.
   fp today: `app/src/lib.rs -> util/src/lib.rs libs=c`.
2. **TS: renamed re-exports lose the alias** (knip #17, #18). `idx.ts`
   `export { default as pear } from './pear'; export { apple as fruit } from './apple';`,
   `pear.ts` `export default 'p'`, `apple.ts` `export const apple = 1`, `m1.ts`
   `import { pear } from './idx'`, `m2.ts` `import { fruit } from './idx'`, `m3.ts`
   `import d from './idx'`. Expected m1 -> pear.ts, m2 -> apple.ts, m3 -> idx.ts (no default
   there; fp must not jump to pear.ts). Repro cases/knip-default-renamed. fp today: `{pear}` stops at idx.ts and the default
   import goes to pear.ts (wrong file).
3. **TS: barrel member importing from its own barrel** (knip test/re-exports/export-ns.test.ts,
   #20): `branch.ts` `export * from './a'; export * from './b';`, `a.ts`
   `import { fnB } from './branch'; export const fnA = 1;`, `b.ts` `export const fnB = 1;`,
   `main.ts` `import { fnB } from './branch'`. Expected edge(main.ts, b.ts), edge(a.ts, b.ts),
   branch.ts -> a.ts, b.ts. fp: main.ts -> branch.ts, because `reexported` treats a.ts's plain
   `import {fnB}` as a re-export and the cycle guard then returns the barrel (repro
   cases/knip-barrel-cycle).
4. **TS: `export *` forwarded `default`** (madge test/es6.js:38). `a.ts`
   `export default 'd'; export const named = 1;`, `b-star.ts` `export * from './a';`, `d.ts`
   `import star from './b-star';`, `c.ts` `import { named } from './b-star';`. Expected
   edge(d.ts, b-star.ts), edge(c.ts, a.ts), edge(b-star.ts, a.ts); fp sends d.ts to a.ts.
5. **TS: `extends: "./tsconfig.base"` (no .json) not followed** (knip #6) - silently drops
   every `paths`/`baseUrl` in the base config. `tsconfig.json` `{"extends":"./tsconfig.base"}`,
   `tsconfig.base.json` `{"compilerOptions":{"baseUrl":"./src","paths":{"~/lib/*":["./lib/*"]}}}`,
   `src/lib/main.ts`, `src/cli.ts` `import m from '~/lib/main'`. Expected edge(src/cli.ts,
   src/lib/main.ts).
6. **Python: relative import climbing past the `__init__.py` chain into a namespace dir**
   (grimp tests/functional/test_namespace_packages.py:213; import-linter same fixture; also
   grimp test_scanning.py:1203 where the own `namespace` dir is reported as a library).
   Fixture `python_namespace/`: `nested/foo/alpha/green/__init__.py`,
   `nested/foo/alpha/green/one.py` `from ....bar.beta import orange`,
   `nested/bar/beta/__init__.py`, `nested/bar/beta/orange.py`, no pyproject; plus
   `nested/portion/__init__.py`, `nested/portion/sub/__init__.py`,
   `nested/portion/sub/importer.py` `from nested.portion.nonexistent import x`. Expected
   edge(one.py, orange.py); importer.py unresolved 1, libraries empty. Cause: `module_of`
   stops at the first dir without `__init__.py` (adding an empty pyproject.toml makes it work).
7. **TS: package.json `imports` (`#x`) is not read** (dependency-cruiser
   test/extract/__fixtures__ subpath-imports, row #52; knip fixtures #1-#2). Root package.json
   `{"name":"r","imports":{"#*":"./libs/*"}}`, `libs/mies/index.ts`, `apps/admin/a.ts`
   `import m from '#mies/index.js'`. Expected edge(apps/admin/a.ts, libs/mies/index.ts), no
   library. fp today: `libs=#mies`.
8. **Rust: `#[path]` modules** (rust-analyzer mod_resolution fixtures; D1-D4). Fixture
   `rust_path_attr/`: src/lib.rs
   `#[path="bar/baz/foo.rs"] mod foo; use self::foo::Bar; mod n { #[path="qwe.rs"] pub mod q; } use self::n::q::Q; #[path="models"] mod m { pub mod user; } #[path="module/m2.rs"] mod module;`;
   src/bar/baz/foo.rs, src/n/qwe.rs, src/models/user.rs, src/module/m2.rs (`pub mod submod;`),
   src/module/submod.rs. Expected edges lib.rs -> bar/baz/foo.rs and -> n/qwe.rs; `undeclared()`
   empty; unresolved 0. fp today: no edges, lib.rs unresolved=1, undeclared models/user.rs,
   module/submod.rs, n/qwe.rs.
9. **Rust: Cargo.toml `[lib] path`, `[[bin]] path`, renamed dependencies** (D6 derived from
   rust-analyzer mod_resolution.rs:100, a non-standard crate root, which in cargo needs
   `[lib] path`; D12 is an own probe, no upstream test). Fixture `rust_manifest/`: crate `odd` with
   `[lib] path="lib.rs"`; crate `tools` with `[[bin]] path="src/gen_main.rs"` declaring
   `mod local;`; app depends on `renamed = { package = "util", path = "../util" }` and odd;
   app/src/main.rs `use renamed::U; use odd::Odd;`. Expected edge(app/src/main.rs,
   util/src/lib.rs), edge(app/src/main.rs, odd/lib.rs); undeclared empty; no libraries.
   fp today: `app/src/main.rs libs=odd,renamed`, tools/src/gen_main.rs and local.rs undeclared.
10. **TS: tsconfig `paths` precedence is alphabetical, not longest prefix** (dependency-cruiser
    test/main/resolve-options/index.tsconfig.spec.mjs:66). `tsconfig.json`
    `{"compilerOptions":{"baseUrl":"./src","paths":{"*":["./typos/*"],"gewoon/*":["./common/*"]}}}`,
    `src/typos/gewoon/wood/tree.ts`, `src/common/wood/tree.ts`, `src/main.ts`
    `import {t} from 'gewoon/wood/tree'`. Expected edge(src/main.ts, src/common/wood/tree.ts).

Next disagreements, in order:

11. (Re-classified n/a while checking: Go `testdata/`, `_x/`, `.x/` directories. Go skips
    them only for wildcard patterns like `./...`; an explicit import of a testdata package is
    legal, and packages_test.go:1920 only asserts an "unexpected directory layout" load error
    in GOPATH mode. fp treating `testdata` as test code is a written rule in src/testcode.rs:16.)
12. TS tsconfig `paths` miss or asset reported as a library (ast-metrics T15b) and package-root
    asset `import "src/styles.css"` reported unresolved (T15); also assets under baseUrl
    (knip #8, #9). tsconfig paths `@/*`,`~/*` -> `src/*`; src/app.css; src/main.ts
    `import "@/app.css"; import {x} from "@/missing"; import {y} from "~/thing";` -> no
    edges, libraries empty, unresolved 2. `classify` ignores paths/baseUrl.
13. TS workspace `exports` wildcard keys (`"./format/*"`) unsupported (knip #3).
    packages/a/package.json `{"name":"@x/a","exports":{"./format/*":{"types":"./dist/*.format.d.ts"}}}`,
    packages/a/src/json.format.ts; consumer `import '@x/a/format/json'` -> edge to it.
14. TS directory `package.json` `main`/`types` ignored (dc __fixtures__/cjs.json:192).
    sub/package.json `{"main":"not-the-index.js"}`, sub/not-the-index.ts, sub/index.ts,
    main.ts `import {a} from './sub'` -> edge to sub/not-the-index.ts.
15. Go: missing package under a dotless module path counted as std (golang-tools
    TestIssue70394 + probe). go.mod `module m`; a/a.go; b/b.go imports `m/a` and `m/missing`
    -> edge b->a, unresolved 1. Cause: std check precedes own-module check in resolve/go.rs.
16. Rust: crates re-exported by another crate (`pub use util;`, D9, rust-analyzer
    nameres/tests.rs:393) and `extern crate util as u;` (D8: upstream tests.rs:364/439 use
    std `alloc`, so the non-std repro is an own probe). app main.rs `extern crate util as u; mod a;`; a.rs
    `use u::X; use facade::util::Y;`; facade/src/lib.rs `pub use util;` -> edges a.rs ->
    util/src/lib.rs.
17. TS triple-slash `/// <reference path="./hello.ts" />` not extracted (dc
    index.typescript.spec.mjs:248) -> edge(main.ts, hello.ts); `types="x"` -> library x.
18. TS template-literal specifiers without placeholders (dc commonjs.spec.mjs:97,
    dynamic-imports.spec.mjs:22): ``require(`./a`); import(`./b`); require(`./c/${x}`)`` ->
    edges to a.ts, b.ts only.
19. Go `//go:build ignore && linux` still part of the package (probe from golang-tools
    case 1); unit test build_ignored for compound expressions.
20. Rust raw identifiers `mod r#async; use crate::r#type::T;` (rust-analyzer; D5) - today even
    an edge to the crate root. Then D13 (`use Shape::*` after a glob -> libs=Shape) and minor
    D10/D11 (`use crate as foo`, `pub use i32 as int`).
21. Python PEP 263 coding cookie with non-UTF-8 import names (grimp
    test_encoding_handling.py:29): import vanishes silently; at least count it unresolved.
22. Low: TS `?query` specifiers (dc #26), `rootDirs` (knip #12); Go GOPATH vendor (low).

### B. Uncovered features where fp agrees today (regression guards)

- Rust (ast-metrics R7-R13): mutual re-export loop terminates (edges a<->b, event->a; cycle);
  alias shadowed by a local declaration; grouped/nested `use crate::model::{self, inner::{Deep},
  User as U}`; `pub(crate)`/`pub(super) use`; re-exported twice. Nested orphans
  (cargo-modules): `core/src/orphans/{bar.rs,foo/mod.rs}`, `core/src/_.rs` undeclared.
- Go: loov-goda alpha.test golden graph as a second fixture (MIT); go.mod directive variants and
  module prefix boundary (`example.com/demonstration` is not `example.com/demo`, ast-metrics);
  replace to local sub-modules, /v2 module, nested-module exclusion, go.work, cgo "C", in-package
  vs external test links (golang-tools 2, 9, 10, 15-18).
- Python: lazy imports; relative imports written in a package `__init__.py`
  (`from . import green`, `from ..two import yellow`); namespace packages (single portion, split
  over two locations); import-syntax sweep in one file (backslash continuations, multi-line
  parens, `;` lists, class-body and try-block imports; imports in strings/comments ignored);
  a module named like stdlib (`io.py` doing `import io`); cycle closed by a function-level import
  (import-linter); 3.14 t-string file parses.
- TS: extension mapping .cjs->.cts/.d.cts and .mjs->.mts/.d.mts (dc #3-#10); `.d.ts` and
  `export * as ns`; only JS extensions substituted (ast-metrics); `paths` without baseUrl in a
  nested tsconfig (dc #21); workspaces with unicode names (dc #50).

### C. guppy determinator (cargo test selection ground truth)

19 cases G1-G19 in the guppy section below. Key rules for fp's model: unmatched changed paths go
to the nearest-ancestor workspace package; a path matching nothing rebuilds everything;
dev-dependency edges propagate one hop only (G4, G13); G15/G16 need Cargo feature resolution
(out of scope for fp).

---

# Per-project tables
## Halleck45-ast-metrics

License: MIT (LICENSE, "Copyright (c) 2023 Jean-François Lépine"). No restrictions beyond keeping
the notice; fp's resolvers already credit it ("MIT") in their module docs. No fixture directory
carries its own licence (all fixtures are inline Go strings).

Tests/fixtures (all inline, materialised under a local repro (`astm/{src,unit}`) and run
from run/astm-*):
- internal/engine/conformance/dependency_conformance_test.go — whole-project scenarios with
  expected edges (go/rust/python/typescript; java/csharp/php/cpp out of scope). Extracted
  mechanically by astm/extract.py, compared by astm/compare.py.
- internal/engine/{python,typescript,rust,golang}/deps/resolver_test.go, .../module/module_test.go
- internal/engine/rust/inline_module_test.go; */…_runner_test.go (import extraction samples)
- internal/analyzer/file_dependency_analyzer_test.go (graph assembly; mostly symbol fallback)

Comparison note: ast-metrics counts Rust `mod x;` as an edge; fp deliberately does not
(src/graph.rs doc). compare.py drops expected edges whose only source is a `mod` line. With that,
every conformance scenario agrees.

Paths below: C = internal/engine/conformance/dependency_conformance_test.go,
E = internal/engine. All rows licence MIT.

| # | case | lang | source test file:line | license | fp result | notes (layout, expected, fp output) |
|---|---|---|---|---|---|---|
| G1 | import path built from module path; `fmt` no edge | go | C:55 | MIT | agree | go.mod example.com/demo; cmd/app/main.go→internal/store/store.go→internal/model/user.go |
| G2 | a package is every file of its directory | go | C:70 | MIT | agree | app.go→pkg/data/{order,user}.go (already in fp go fixture) |
| G3 | two modules in one repo, nearest go.mod | go | C:83 | MIT | agree | a/main.go→a/thing/thing.go, b/main.go→b/thing/thing.go (same import tail, different module). Not in fp tests |
| G4 | import resolved by path suffix with no go.mod | go | E/golang/deps/resolver_test.go:13 | MIT | agree | no go.mod; main.go imports example.com/demo/internal/model → internal/model/user.go |
| G5 | single-segment import (`fmt`) never suffix-matches a project dir `fmt/` | go | E/golang/deps/resolver_test.go:18 | MIT | agree | fmt/fmt.go exists; main.go `import "fmt"` gives no edge |
| G6 | library vs own module: example.com/demonstration/x is a library (prefix not at a segment boundary); example.com/demo root pkg is own; …/internal/leftout unresolved | go | E/golang/deps/resolver_test.go:24 | MIT | agree | fp: libs=example.com/demonstration/x,github.com/sirupsen/logrus unresolved=1 |
| G7 | std teller: net/http std; gopkg.in/yaml.v3, github.com/x/y libraries | go | E/golang/deps/resolver_test.go:44 | MIT | agree | |
| G8 | `_test.go` files left out of an imported package | go | E/golang/deps/resolver_test.go:62 | MIT | agree | main.go→scrape/scrape.go only (fp go fixture covers it) |
| G9 | go.mod `module` directive parsing: leading comment/blank lines, trailing comment, quoted path, require block, `modules` word, no directive | go | E/golang/module/module_test.go:10 | MIT | agree | 6 variants run; c1–c4 resolve main.go→p/p.go, c5/c6 (no module) give library. None in fp tests |
| G10 | aliased import `js "encoding/json"` | go | E/golang/golang_runner_test.go:120 | MIT | agree | |
| P1 | absolute and relative imports reach the same module | python | C:393 | MIT | agree | app.py→pkg/model.py,pkg/sub/store.py; pkg/sub/store.py (`from ..model`)→pkg/model.py |
| P2 | `.model` picks the sibling, not the parent package's model | python | C:408 | MIT | agree | two model.py; pkg/sub/store.py→pkg/sub/model.py |
| P3 | `from pkg import model` is the submodule | python | C:422 | MIT | agree | app.py→pkg/model.py |
| P4 | `import json` is stdlib even beside helpers/json.py | python | C:434 | MIT | agree | no edges |
| P5 | rebase: absolute, `.x`, `..x`, `from . import X`, `.store` from `__init__.py` | python | E/python/deps/resolver_test.go:23-58 | MIT | agree | all edges as expected; `from . import S` follows re-export to store.py (fp convention) |
| P6 | climbing past the top (`....model`) | python | E/python/deps/resolver_test.go:62 | MIT | agree | unresolved=1 |
| P7 | relative import from a file with no known module | python | E/python/deps/resolver_test.go:68 | MIT | n/a | contrived (file missing from module map); in a real layout fp resolves `from .model` in a top-level dir to model.py, arguably right for namespace packages |
| P8 | `import sub.store` matches by dotted path suffix (namespace pkgs, pyproject root) | python | E/python/deps/resolver_test.go:87 | MIT | agree | pyproject at root, project/pkg/sub/store.py, no __init__ |
| P9 | last segment alone (`import store`) never offered | python | E/python/deps/resolver_test.go:98 | MIT | agree | with pyproject root: libs=store. Without any root both tools resolve it (file's bare module name is `store`) |
| P10 | module named by `__init__.py` chain | python | E/python/module/module_test.go:19 | MIT | agree | `import company.product.artifact.entrypoint`, `from company.product import artifact`, `import company` |
| P11 | namespace package read from pyproject root, `src/` dropped; regular package below a namespace package; `..` across it | python | E/python/module/module_test.go:37 | MIT | agree | scripts/deploy.py→src/company/product/{clearing/clearing.py,shared/util.py}; shared/user.py `from ..clearing.clearing`→clearing.py |
| P12 | scripts/deploy.py is `scripts.deploy` | python | E/python/module/module_test.go:52 | MIT | agree | scripts/other.py `import scripts.deploy`→scripts/deploy.py |
| P13 | lonely script keeps its bare name | python | E/python/module/module_test.go:62 | MIT | agree | other/u.py `import script`→lonely/script.py |
| P14 | import forms: `import a as b, c.d`, `from x import A, B as C`, `from .pkg import util, helpers as h` keeps the dot | python | E/python/python_runner_test.go:126 | MIT | agree | mod/main.py→mod/pkg/{util,helpers}.py, pkg/sub/module.py; not pkg/util.py |
| R1 | crate/self/super anchor a path | rust | C:196 | MIT | agree | after dropping mod edges: store/inner.rs→store/mod.rs, store/mod.rs→model.rs |
| R2 | a.rs and a/mod.rs are the same module | rust | C:212 | MIT | agree | beta/mod.rs→alpha.rs |
| R3 | another crate of the workspace (dash→underscore) | rust | C:226 | MIT | agree | no root workspace manifest at all; app/src/main.rs→core/src/lib.rs |
| R4 | `use std::fmt::Display` stays std next to a module | rust | C:239 | MIT | agree | |
| R5 | external crate used below the root is not the crate root | rust | C:248 | MIT | agree | model.rs libs=serde, no edge to lib.rs |
| R6 | item re-exported by another module read where defined | rust | C:260 | MIT | agree | event.rs→error.rs, lib.rs→error.rs |
| R7 | item re-exported twice | rust | C:274 | MIT | agree | event.rs→node/parse.rs; ast-metrics' lib.rs→node.rs is its `mod node;` edge |
| R8 | `super` inside inline `mod tests` is the file's module | rust | C:290 | MIT | agree | event.rs→time.rs only |
| R9 | two modules re-exporting each other terminates | rust | C:304 | MIT | agree | a↔b, event→a. Not in fp tests |
| R10 | grouped use `use crate::{model::User, util::helper}` | rust | C:321 | MIT | agree | app.rs→model.rs,util.rs |
| R11 | nested group, `self`, alias | rust | C:336 | MIT | agree | app.rs→model/mod.rs,model/inner.rs |
| R12 | item declared next to an aliased import of the same name | rust | C:352 | MIT | agree | app.rs→error.rs (not parser.rs) |
| R13 | `pub(crate) use` / `pub(super) use` visibility is not an edge | rust | C:368 | MIT | agree | m/a.rs→m/b.rs, m/c.rs→m/b.rs |
| R14 | rebase: crate::, self::, super::, super::super::, other crate, climb above root → unresolved | rust | E/rust/deps/resolver_test.go:9-30 | MIT | agree | demo/src/a/b.rs→model, inner, a.rs, lib.rs, core/src/lib.rs; unresolved=1 |
| R15 | bare `use model::User` in a submodule read from the crate root | rust | E/rust/deps/resolver_test.go:28 | MIT | n/a | fp: libs=model, deliberately (2018+ editions: an unanchored path in a submodule is an extern crate; resolve/rust.rs doc). At the crate root both resolve |
| R16 | std teller: std::collections, core std; tracing, serde::de libraries | rust | E/rust/deps/resolver_test.go:61 | MIT | agree | |
| R17 | crate name from Cargo.toml: `name` under `[dependencies]` before `[package]` ignored; virtual workspace manifest has no package | rust | E/rust/module/module_test.go:99 | MIT | agree | core/Cargo.toml with `[dependencies] name = "serde"` first still resolves `demo_core::Config` |
| R18 | src/ without Cargo.toml is crate `crate` | rust | E/rust/module/module_test.go:35 | MIT | n/a | fp deliberately needs a `[package]` manifest. Side effect: src/lib.rs `mod a;` + `use crate::a::X` count unresolved=2 with a.rs beside it |
| R19 | build.rs is outside src/ | rust | E/rust/module/module_test.go:30 | MIT | agree | build.rs `mod helpers;` declares helpers.rs; nothing undeclared, no stray edges |
| R20 | paths inside inline modules (8 rows: super in tests, self in tests, super::super, nested a::b, crate, external) | rust | E/rust/inline_module_test.go:5 | MIT | agree | store/inner.rs `mod tests{use super::super::Store}`→store/mod.rs; `mod a{mod b{use super::Item}}` stays in file |
| T1 | relative, directory index, `./model.js` substitution | ts | C:467 | MIT | agree | |
| T2 | bare `lodash` is a library, not src/lodash.ts | ts | C:480 | MIT | agree | libs=lodash |
| T3 | extensionless sibling / dir index / parent dir | ts | E/typescript/deps/resolver_test.go:46-62 | MIT | agree | |
| T4 | explicit `.vue` target | ts | E/typescript/deps/resolver_test.go:64 | MIT | n/a | fp analyses no .vue; existing asset: no edge, no unresolved |
| T5 | extensionless resolves to `.mts` | ts | E/typescript/deps/resolver_test.go:70 | MIT | agree | |
| T6 | `.ts` wins over `.tsx` regardless of order | ts | E/typescript/deps/resolver_test.go:90 | MIT | agree | |
| T7 | `./sub/../Bar.ts` normalised to Bar.ts | ts | E/typescript/deps/resolver_test.go:106 | MIT | agree | |
| T8 | explicit `./Bar.tsx` beats Bar.ts | ts | E/typescript/deps/resolver_test.go:122 | MIT | agree | |
| T9 | `.js`→`.ts`, `.mjs`→`.mts` substitution | ts | E/typescript/deps/resolver_test.go:139-140 | MIT | agree | |
| T10 | only JS extensions substitute: `./Bar.vue` (with Bar.ts) and `./Bar.ts` (with Bar.tsx) are unresolved | ts | E/typescript/deps/resolver_test.go:141-142 | MIT | agree | unresolved=1 each. Not in fp tests |
| T11 | `react` library, `./missing` unresolved | ts | E/typescript/deps/resolver_test.go:163 | MIT | agree | |
| T12 | symbol dependency falls through | ts | E/typescript/deps/resolver_test.go:177 | MIT | n/a | symbol-level |
| T13 | package-root-anchored `src/log/logger` (package.json, no tsconfig) | ts | E/typescript/deps/resolver_test.go:187 | MIT | agree | service.ts→src/log/logger.ts |
| T14 | library teller: react, @scope/name/sub, node:fs, missing/dir/thing libraries; src/left/out unresolved | ts | E/typescript/deps/resolver_test.go:216 | MIT | agree | libs=@scope/name,missing |
| T15 | `import "src/styles.css"` (existing asset, package-root path) is not a library | ts | E/typescript/deps/resolver_test.go:219 | MIT | disagree (fp-internal) | fp: unresolved=1 (repro run/astm-iso-css). Matches ast-metrics' "not a library" but contradicts fp's own rule: the same file as `./styles.css` gives nothing. resolve/typescript.rs `classify` checks file existence only for relative specifiers |
| T15b | tsconfig `paths` alias that misses, or hits a non-TS file, becomes a "library" | ts | derived from T13/T15 | MIT | disagree | paths `@/*`,`~/*`→`src/*`: `@/app.css` (exists), `@/missing`, `~/thing` → libs=`@/app.css,@/missing,~` (repro run/astm-iso-csspaths2). Should be no-op / unresolved / unresolved. `classify` never consults config.paths |
| T16 | module location: dir index, `.d.ts`, `.tsx`, root index; `../../index` → root index.ts; `../shared/index`; `@/components/button` library | ts | E/typescript/module/module_test.go:10,42 | MIT | agree | entrypoint.ts→index.ts,App.tsx,importer.ts,clearing.ts,shared/index.ts,types.d.ts; libs=@/components |
| T17 | no package.json: bare `src/log/logger` not anchored | ts | E/typescript/module/module_test.go:35 | MIT | agree | libs=src (same as ast-metrics) |
| T18 | import forms: default, named+alias, namespace, side-effect `import './setup'` | ts | E/typescript/typescript_runner_test.go:146 | MIT | agree | main.ts→setup.ts; fs, fs/promises, path builtins |
| T19 | re-export forms: `export *`, `export * as ns`, `export {a, b as c} from`, `export type {X} from` | ts | E/typescript/typescript_runner_test.go:176 | MIT | agree | index.ts→bar,components,foo,types |
| A1 | analyzer: package import depends on every file of it | any | internal/analyzer/file_dependency_analyzer_test.go:55 | MIT | agree | = G2 |
| A2-A7 | analyzer: out-of-scope targets dropped; ambiguous class-name fallback; languages kept apart; dedup/sort; aggregation scopes; nil inputs | any | internal/analyzer/file_dependency_analyzer_test.go:60-202 | MIT | n/a | symbol fallback / aggregation internals fp does not have |

Duplicates folded (not counted): E/python/module/module_test.go:69 Rebase table (= P5/P6),
E/rust/module/module_test.go:58 Anchor and :73 ModuleOf tables (= R1/R2/R14),
E/dependency/relative_test.go and index_test.go (internal helpers).

Counts (A2-A7 counted as 6 n/a):
- go: 10 cases, 10 agree
- python: 14 cases, 13 agree, 1 n/a
- rust: 20 cases, 18 agree, 2 n/a
- ts: 20 cases (incl. T15b), 16 agree, 2 disagree, 2 n/a
- any: 7 cases, 1 agree, 6 n/a
- total 71: 58 agree, 2 disagree, 11 n/a, 0 not-run

### Port candidates (disagreements first, then uncovered features)

1. **TS: tsconfig `paths` miss / asset (T15b)** — fixture `tests/fixtures/typescript_paths/`:
   tsconfig.json `{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"],"~/*":["src/*"]}}}`,
   src/app.css (empty), src/main.ts: `import "@/app.css"; import {x} from "@/missing"; import {y}
   from "~/thing";`. Expect: no edges, `libraries == []`, `unresolved == 2`.
2. **TS: package-root asset (T15)** — package.json `{}`, src/styles.css, src/log/logger.ts,
   src/billing/service.ts: `import "src/styles.css"; import {Logger} from "src/log/logger";`.
   Expect edge service.ts→src/log/logger.ts, `unresolved == 0` (consistent with `./app.css`).
3. **Rust: mutual re-export loop terminates (R9)** — Cargo.toml demo; lib.rs `mod a; mod b; mod
   event;`; a.rs `pub use crate::b::Thing;`; b.rs `pub use crate::a::Thing;`; event.rs `use
   crate::a::Thing;`. Edges: a→b, b→a, event→a; cycle [a, b].
4. **Rust: aliased import shadowed by a local declaration (R12)** — parser.rs `pub struct Error;`,
   error.rs `use crate::parser::Error as ParseError; pub enum Error{Parse(ParseError)}`, app.rs
   `use crate::error::Error;`. Edges: app→error, error→parser.
5. **Rust: grouped / nested-group / self / alias uses (R10, R11)** — app.rs `use
   crate::model::{self, inner::{Deep}, User as U};` with model/mod.rs + model/inner.rs. Edges:
   app→model/mod.rs, app→model/inner.rs. Plus `use crate::{model::User, util::helper}` →
   model.rs, util.rs.
6. **Rust: `pub(crate)`/`pub(super) use` (R13)** — m/a.rs `pub(crate) use crate::m::b::Thing;`,
   m/c.rs `pub(super) use super::b::Thing;`. Edges a→b, c→b only (no edge to lib.rs or m/mod.rs).
7. **Rust: re-exported twice (R7)** — lib.rs `pub use node::Parsed;`, node.rs `mod parse; pub use
   self::parse::Parsed;`, event.rs `use crate::Parsed;`. Edges: event→node/parse.rs,
   lib→node/parse.rs, node→node/parse.rs.
8. **Rust: crate name read from `[package]` only (R17)** — core/Cargo.toml starting
   `[dependencies]\nname = "serde"` then `[package] name = "demo-core"`; app uses
   `demo_core::Config` → core/src/lib.rs.
9. **Go: two modules with the same package tail (G3)** — a/go.mod `module example.com/a`,
   b/go.mod `module example.com/b`, each with thing/thing.go and main.go importing its own
   thing. Edges a/main.go→a/thing/thing.go, b/main.go→b/thing/thing.go only.
10. **Go: go.mod directive variants and prefix boundary (G6, G9)** — go.mod `// c\n\n  module
    example.com/demo // main\n\nrequire (\n\tmodule.example/other v1.0.0\n)`; imports
    `example.com/demonstration/x` (library, not own module) and `example.com/demo/p` (edge to
    p/p.go).
11. **Go: suffix match without go.mod; `fmt/` dir not matched (G4, G5)** — main.go imports
    `fmt` and `example.com/demo/internal/model`; fmt/fmt.go and internal/model/user.go exist.
    Edge main.go→internal/model/user.go only.
12. **TS: only JS extensions substitute (T10)** — Foo.ts `import "./Bar.ts"` with only Bar.tsx →
    unresolved 1; `import "./Bar.vue"` with only Bar.ts → unresolved 1.
13. **TS: `.d.ts` module and root index via `../../index` (T16)**; **`export * as ns` /
    `export type {X} from` (T19)**.
14. **Python: namespace package under pyproject + `src/`, regular package below it, `..` across
    the namespace (P11)**; **`import store` not suffix-matched under a project root but
    `import sub.store` is (P8, P9)**.
## python-grimp-grimp

License: BSD-2-Clause (LICENSE, (c) 2018 David Seddon). Permissive; keep the copyright notice
when copying fixtures. No separate licence in fixture dirs.

Tests/fixtures: tests/assets/* (real package trees) used by tests/functional/*.py; inline
fake-filesystem cases in tests/unit/application/test_scanning.py; import-statement parsing in
rust/src/import_parsing.rs (#[cfg(test)]). Graph-algorithm tests (chains, layers, cycle breakers,
hierarchy) are module-graph queries, not resolution: skipped as n/a in bulk.

Module -> file mapping: `a.b` = a/b.py or a/b/__init__.py. Inline cases were materialised under
stage/grimp-scan/<case> and stage/grimp-syntax; repros under run/grimp-*.

| # | case | lang | source test file:line | license | fp result | notes (layout, expected edges, fp output) |
|---|------|------|------|------|------|------|
| 1 | Package graph: absolute `from pkg.x import y`, relative `..one`, function-level import, `if TYPE_CHECKING:` import | py | tests/functional/test_build_and_use_graph.py:5 (docstring), :121, :129, :144 (assets/testpackage) | BSD-2 | agree | 16 modules; e.g. utils -> one/__init__.py, two/alpha.py; three/gamma -> three/beta, utils; one/beta -> one/alpha, two/alpha (TYPE_CHECKING). fp output identical (run/grimp-testpackage). Note: grimp docstring says three.gamma -> two.beta, but the file says `.beta` = three.beta; fp is right. |
| 2 | `from . import one` where one is a subpackage -> edge to one/__init__.py | py | test_build_and_use_graph.py:121 | BSD-2 | agree | utils.py -> one/__init__.py |
| 3 | File with extra dot in name (dotted.module.py) is not a module | py | assets/testpackage/dotted.module.py; test_build_and_use_graph.py:33 | BSD-2 | n/a | fp lists it as a file with no edges; discovery rule, not resolution |
| 4 | Two root packages importing each other (relative inside, absolute across) | py | tests/functional/test_build_and_use_graph_with_multiple_roots.py:42, :57 | BSD-2 | agree | green/two -> blue/one/alpha.py, green/one.py; blue/two -> blue/one/alpha.py; blue/three -> blue/two.py |
| 5 | PEP 810 `lazy import` / `lazy from` (incl. under TYPE_CHECKING) | py | tests/functional/test_lazy_imports.py:4 | BSD-2 | agree | one -> two/__init__.py, two/blue.py, two/green.py, three.py |
| 6 | Root dir without `__init__.py`; `from .two import alpha` to a missing module | py | tests/unit/adaptors/test_packagefinder.py:46 (assets/missingrootinitpackage) | BSD-2 | agree | utils -> one/__init__.py, unresolved=1 (grimp drops missing; fp counts it, per convention) |
| 7 | Non-ASCII identifier in UTF-8 source (`from .imported import π`) | py | tests/functional/test_encoding_handling.py:8 | BSD-2 | agree | importer -> imported.py |
| 8 | Non-UTF-8 source with PEP 263 `# -*- coding: shift_jis -*-`, non-UTF-8 bytes in the imported name | py | tests/functional/test_encoding_handling.py:29 | BSD-2 | **disagree** | expected shift_jis_importer -> imported.py; fp: no edge, unresolved=0 (import silently lost). Repro run/grimp-enc-repro: a.py `from .imported import \x83\xce` (no edge) vs b.py latin-1 byte only in a comment (edge). Cause: fp reads bytes as UTF-8 (src/imports/python.rs `text()` = `utf8_text().unwrap_or("")`), never honours the coding cookie; tree-sitter/utf8 failure drops the statement. |
| 9 | Declared latin-1 coding, non-UTF-8 byte in a trailing comment | py | tests/functional/test_encoding_handling.py:103 | BSD-2 | agree | b.py -> imported.py |
| 10 | Syntax error in a module raises with file/line | py | tests/functional/test_error_handling.py:8 | BSD-2 | n/a | fp parses error-tolerantly and reports nothing; behaviour choice |
| 11 | PEP 420 namespace package split over two sys.path locations; absolute imports across portions | py | tests/functional/test_namespace_packages.py:86, :94 | BSD-2 | agree | locationtwo/mynamespace/blue/alpha -> locationone/mynamespace/green/alpha.py, blue/beta.py; yellow <-> green (via dotted-suffix fallback) |
| 12 | Relative import climbing past the `__init__.py` chain into a namespace dir: `from ....bar.beta import orange` in nestednamespace/foo/alpha/green/one.py (alpha, foo, nestednamespace have no `__init__`) | py | tests/functional/test_namespace_packages.py:213 | BSD-2 | **disagree** | expected green/one -> nestednamespace/bar/beta/orange.py; fp: unresolved=1. Repro run/grimp-ns-relative (4 files); adding an empty pyproject.toml at the root makes fp resolve it (run/grimp-ns-relative-pyproject). Cause: src/resolve/python.rs `module_of` stops at the first dir without `__init__.py` when there is no project marker, so the module is `green.one` and `rebase` refuses 4 dots. Fix idea: when rebase overflows, climb directories instead of module segments. |
| 13 | `exclude_type_checking_imports=True` drops TYPE_CHECKING imports | py | test_build_and_use_graph.py:325, :331 | BSD-2 | n/a | fp keeps them (grimp's default) |
| 14 | `import foo.two`, `import externalone`, `import externaltwo.subpackage` | py | tests/unit/application/test_scanning.py:14 | BSD-2 | agree | -> two/__init__.py; libs externalone, externaltwo (stage/grimp-scan/absfrom) |
| 15 | Absolute `from foo.one import green` (submodule) incl. under `if t.TYPE_CHECKING`, externals `from external.two import blue` | py | test_scanning.py:502 | BSD-2 | agree | blue -> one/green.py, two/yellow.py, three.py; libs external |
| 16 | Relative `from . import green`, `from ..two import yellow`, `from .. import three`, both from a module and from a package `__init__.py` | py | test_scanning.py:622 | BSD-2 | agree | both one/blue.py and one/__init__.py -> one/green.py, two/yellow.py, three.py (run/grimp-scan-relfrom) |
| 17 | "Trim to known module": `from .two.yellow import my_function` / absolute form -> the module, not a submodule | py | test_scanning.py:703 | BSD-2 | agree | -> two/yellow.py |
| 18 | Same, inside `__init__.py` of nested packages | py | test_scanning.py:754 | BSD-2 | agree | pkg/__init__ -> pkg/yellow.py; pkg/blue/__init__ -> pkg/blue/alpha.py |
| 19 | Import inside a function body | py | test_scanning.py:816 | BSD-2 | agree | fn.py -> onebis.py |
| 20 | Lazy imports, every form (absolute, from, relative, externals) | py | test_scanning.py:84 | BSD-2 | agree | -> two/__init__, one/green, two/yellow, three; libs external* |
| 21 | Non-ASCII package/module names (`ñon_ascii_变/ラーメン.py`); `from ñon_ascii_变 import *` is absolute (external) | py | test_scanning.py:232 | BSD-2 | agree | blue -> ñon_ascii_变/__init__.py, ñon_ascii_变/ラーメン.py; libs ñon_ascii_变 |
| 22 | Single namespace portion `namespace/foo` (namespace has no `__init__`): absolute `import namespace.foo.two`, relative `from ... import three` | py | test_scanning.py:291 | BSD-2 | agree | one -> two/__init__.py, three.py, four.py; two/green/alpha -> two/blue.py, three.py |
| 23 | Imports of namespace portions not in the graph (`from ..magenta.one import alpha`) | py | test_scanning.py:380 | BSD-2 | not-run | expected: external-squashed names only; overlaps #12/#28 |
| 24 | External packages sharing a namespace with internal ones squash to the shallowest non-clashing name | py | test_scanning.py:861 | BSD-2 | n/a | grimp naming of external nodes; fp names libraries by first segment |
| 25 | Multiple found packages: `import bar.blue`, `from bar import blue` | py | test_scanning.py:931 | BSD-2 | agree | one -> two.py, bar/blue.py; onebis -> bar/blue.py; libs externalone |
| 26 | TYPE_CHECKING else/elif branches are not type-checking-only | py | test_scanning.py:1082 | BSD-2 | n/a | fp includes every branch (one -> two, three, four, five) |
| 27 | Python 3.14 t-string in the file doesn't break parsing | py | test_scanning.py:1163 | BSD-2 | agree | one -> two.py |
| 28 | Missing module inside a dotted (namespace) root: `from namespace.portion.nonexistent import x`, `from .nonexistent`, `from ..nonexistent` | py | test_scanning.py:1203 | BSD-2 | **disagree** (minor) | grimp: no imports. fp: unresolved=2 (fine) but also libs=["namespace"]: the project's own namespace dir is reported as a third-party library. Same root cause as #12 (no `__init__` in `namespace/` so it is not a project root). run/grimp-scan-missing |
| 29 | Statement syntax: `import a, b as B, \` continuation, parenthesised multi-line `from` with comments, `;` lists, `from p import *`, imports in class body, single-line `if TYPE_CHECKING: import x`, imports inside docstrings/strings/comments ignored, `x = 42 # """` | py | rust/src/import_parsing.rs:190-520 | BSD-2 | agree | p/main.py -> a..o (+ __init__ for `*`), not x/y/z (in strings/comment) (run/grimp-syntax) |
| 30 | Module discovery: orphan .py in dirs without `__init__`, invalid-identifier dirs, hidden dirs, dotted filenames ignored | py | tests/unit/adaptors/test_modulefinder.py:147, :183, :244, :285 | BSD-2 | n/a | fp deliberately analyses every .py file |

Counts: 30 cases; agree 20, disagree 3, n/a 6, not-run 1.

### Port candidates (grimp)
1. **Relative import past a namespace dir** (#12). Fixture tests/fixtures/python_namespace/:
   `nested/foo/alpha/green/__init__.py` (empty), `nested/foo/alpha/green/one.py`
   (`from ....bar.beta import orange`), `nested/bar/beta/__init__.py`, `nested/bar/beta/orange.py`; no
   pyproject. Expect `edge("nested/foo/alpha/green/one.py", "nested/bar/beta/orange.py")`,
   unresolved 0. Add `nested/portion/sub/importer.py` with
   `from nested.portion.nonexistent import x` (+ `nested/portion/__init__.py`,
   `nested/portion/sub/__init__.py`) and assert `libraries` is empty, unresolved 1 (#28).
2. **PEP 263 coding cookie** (#8). Fixture `enc/__init__.py`, `enc/imported.py` (`π = 1`),
   `enc/sjis.py` = bytes `# -*- coding: shift_jis -*-\nfrom .imported import \x83\xce\n`. Expect
   `edge("enc/sjis.py", "enc/imported.py")`. Low real-world weight; at minimum the import must not
   vanish silently (count it unresolved).
3. **Lazy imports** (#5/#20) - uncovered feature, fp already agrees; cheap guard: `lazy from . import x`
   and `lazy import pkg.mod` -> edges.
4. **Relative imports from a package `__init__.py`** (#16): `foo/one/__init__.py` with
   `from . import green` / `from ..two import yellow` -> one/green.py, two/yellow.py. Not in fp's
   python fixture (its __init__ only uses `from .models`).
5. **Single namespace portion** (#22) and **two-location namespace** (#11): absolute imports across
   dirs without `__init__.py`.
6. **Import-syntax sweep** (#29) as one file, guarding against regressions in the tree-sitter walk
   (strings/comments/docstrings must not yield imports; class-body and `try/except` imports must).
## seddonym-import-linter

License: BSD-2-Clause (LICENSE, (c) 2019 David Seddon). Permissive.

Tests/fixtures: tests/assets/{cycles,privatemodules,testpackage,multipleroots,namespacepackages};
tests/functional/test_lint_imports.py runs contracts (kept/broken) over them. Unit tests build
graphs in code (contract logic) -> n/a. multipleroots and namespacepackages are copies of grimp's
(see that section; same results, including grimp #12 disagreement).

| # | case | lang | source test file:line | license | fp result | notes |
|---|------|------|------|------|------|------|
| 1 | Cycle through a function-level import plus relative/absolute mix: five -> four (`from cyclicpackage.foo.blue.delta import four` in a function), five -> charlie (`from ..charlie import X`), four -> five, charlie -> alpha, alpha -> bravo/three, bravo/two -> delta/five | py | tests/functional/test_lint_imports.py:85-86 (assets/cycles) | BSD-2 | agree | fp edges identical; fp cycles = [[delta/five.py, delta/four.py]] (the only SCC) |
| 2 | Private modules: `from privatepackage.foo import _secret` from sibling package and from same package | py | tests/functional/test_lint_imports.py:111 (expects `privatepackage.bar.uses_secret -> privatepackage.foo._secret (l.1)`) | BSD-2 | agree | uses_secret -> foo/_secret.py; uses_public -> foo/public.py; public -> foo/_secret.py |
| 3 | Layers testpackage: TYPE_CHECKING import, indirect chains (high.blue.one -> indirect.yellow -> high.green), third-party `from pytest import mark` | py | tests/functional/test_lint_imports.py:32-80 (assets/testpackage) | BSD-2 | agree | one -> two, indirect/yellow, utils; two -> indirect/brown; brown/yellow/utils -> high/green.py; utils libs=pytest |
| 4 | Nested namespace relative import (copy of grimp asset) | py | assets/namespacepackages | BSD-2 | **disagree** | same as grimp #12: green/one unresolved=1 |
| 5 | Multiple roots (copy of grimp asset) | py | assets/multipleroots | BSD-2 | agree | as grimp #4 (not re-run separately) |
| 6 | Contract semantics (layers, independence, forbidden, acyclic_siblings, ignore_imports, wildcards) | py | tests/unit/contracts/* | BSD-2 | n/a | policy over a graph; fp has no contracts |

Counts: 6 cases; agree 4, disagree 1 (duplicate of grimp #12), n/a 1, not-run 0.

### Port candidates (import-linter)
- assets/cycles as a Python cycle fixture: function-level imports closing a cycle
  (`delta/five.py` imports `four` inside `def`), expected cycle [[delta/five.py, delta/four.py]] and the
  6 edges above. fp's python fixture's cycle uses only module-level imports.
## thebjorn-pydeps

License: BSD-2-Clause (LICENSE, (c) 2014 Bjorn). Permissive.

Tests/fixtures: tests/test_*.py build tiny trees inline with tests/filemaker.py (YAML) and assert
`simpledeps()` = {"imported -> importer"} module edges. pydeps also adds an edge to each parent
package (`from bar import b` gives `bar -> foo.a` and `bar.b -> foo.a`); fp deliberately links only
the module named, so the parent-package edge is not compared. Materialised under stage/pydeps/<case>.

| # | case | lang | source test file:line | license | fp result | notes |
|---|------|------|------|------|------|------|
| 1 | `from . import b` chain a -> b -> c | py | tests/test_relative_imports.py:8, :20 | BSD-2 | agree | a -> b.py; b -> c.py |
| 2 | `from .b import c` where c is a name in empty b.py -> b | py | tests/test_relative_imports.py:36 | BSD-2 | agree | a -> b.py (run/pydeps-rel3). (If b.py itself does `from . import c`, fp follows the re-export to c.py and drops b.py, per fp convention.) |
| 3 | Module named like a stdlib module (`relimp/io.py` doing `import io`, with/without `from __future__ import absolute_import`) | py | tests/test_relative_imports.py:48, :63 | BSD-2 | agree | no self-edge; io is std |
| 4 | `from ..b import bmodule` from a subpackage | py | tests/test_relative_imports.py:97 | BSD-2 | agree | a/amodule -> b/bmodule.py (pydeps also lists b package) |
| 5 | `-x` exclude / `--show-cycles` / skip filters | py | tests/test_relative_imports.py:79, tests/test_cycles.py:21, tests/test_skip.py | BSD-2 | n/a | output filters |
| 6 | Two-module cycle via `from . import` | py | tests/test_cycles.py:5 | BSD-2 | agree | a <-> b, c -> a |
| 7 | `from bar import py` where bar/py.py exists (module named `py`) | py | tests/test_funny_names.py:6 | BSD-2 | agree | foo/a -> bar/py.py |
| 8 | File named `foo.bar.py` | py | tests/test_funny_names.py:24 | BSD-2 | n/a | only a stdlib import; nothing to link |
| 9 | `from bar import py` where bar is only `__init__.py` (name, not module) | py | tests/test_skinny_package.py:5 | BSD-2 | agree | foo/a -> bar/__init__.py |
| 10 | Script in a plain subdirectory `foo/a/b.py` does `import c` (sibling c.py) | py | tests/test_file.py:19, :42 | BSD-2 | agree | b -> c.py (fp's script-beside rule) |
| 11 | Sibling top-level packages: `from bar import b`, `from foobar import b` (prefix not internal), transitive `import baz` | py | tests/test_externals.py:9, :29, :56, :76 | BSD-2 | agree | foo/a -> bar/b.py, foobar/b.py, internal.py; bar/b -> baz/c.py; foobar/b -> baz/__init__.py |
| 12 | PEP 420: `import pkg1.foo` (pkg1 has no `__init__`) next to regular `pkg2.bar` | py | tests/test_namespace_packages.py:6, :42 | BSD-2 | agree | main -> pkg1/foo.py, pkg2/bar.py |
| 13 | PEP 420 transitive: `import ns.foo`, ns/foo.py `from . import bar` | py | tests/test_namespace_packages.py:25 | BSD-2 | agree | main -> ns/foo.py; ns/foo -> ns/bar.py |
| 14 | Namespace dir with a regular subpackage: `from ns import bar` from ns/foo.py and ns/sub/baz.py | py | tests/test_namespace_packages.py:58 | BSD-2 | agree | both -> ns/bar.py |
| 15 | Nested namespace dirs under src/ (no `__init__` anywhere): `from myapp.sub import helper`, `from myapp.sub.deeper import leaf` | py | tests/test_namespace_packages.py:79 | BSD-2 | agree | main -> sub/helper.py; helper -> sub/deeper/leaf.py |
| 16 | CLI target resolution by module name, editable installs, `.pyw` (Windows) | py | tests/test_module_names.py, tests/test_pyw.py | BSD-2 | n/a | entry-point lookup / platform |

Counts: 16 cases; agree 12, disagree 0, n/a 4, not-run 0.

### Port candidates (pydeps)
- PEP 420 trio (#12-#15) as one fixture `python_ns/`: `main.py` (`import pkg1.foo`, `import ns.foo`),
  `pkg1/foo.py`, `ns/foo.py` (`from . import bar`), `ns/bar.py`, `ns/sub/__init__.py`,
  `ns/sub/baz.py` (`from ns import bar`), `src/myapp/main.py` (`from myapp.sub import helper`),
  `src/myapp/sub/helper.py`, `src/myapp/sub/deeper/leaf.py`. Expected edges: main -> pkg1/foo.py,
  ns/foo.py; ns/foo -> ns/bar.py; ns/sub/baz -> ns/bar.py; src/myapp/main -> src/myapp/sub/helper.py;
  helper -> src/myapp/sub/deeper/leaf.py. fp agrees today; uncovered (fp's fixture always has
  `__init__.py`).
- stdlib-shadowing module (#3): `relimp/io.py` with `import io` -> no edge, no library.
- Skinny package (#9): `from bar import py` with only bar/__init__.py -> bar/__init__.py.
## sverweij-dependency-cruiser

License: MIT (`LICENSE`, "Copyright (c) 2016-2026 Sander Verweij"). No separate licence files in
fixture dirs. Fixtures may be copied with the MIT notice kept; no copyleft restriction.

Tests/fixtures:
- `test/extract/resolve/index.{typescript,tsconfig,general}.spec.mjs` + `test/extract/resolve/__mocks__/<case>/`
  (one specifier resolved from a mock dir; expected `resolved` path or `couldNotResolve`).
- `test/extract/__fixtures__/{ts,cjs,es6,ts-types}.json` + `test/extract/__mocks__/<lang>/` (whole-file
  extraction + resolution).
- `test/extract/tsc/*.spec.mjs` (code snippet -> extracted module names; no files).
- `test/cli/__fixtures__/workspaces-mono-repo{,-aliases}/` with `expected.json`, and
  `test/cli/__fixtures__/typescriptconfig/*` with `test/cli/__fixtures__/typescript-path-*.json`.

Repros: a local repro (`cases/dc/*`), `cases/dc-query`, run dirs `run/depcruise-*`.
Paths below: `R` = test/extract/resolve, `T` = test/extract/tsc, `X` = test/extract, `C` = test/cli.

| # | case | lang | source test file:line | license | fp result | notes (layout, expected, fp output) |
|---|------|------|------------------------|---------|-----------|--------------------------------------|
| 1 | `./x.js` specifier, only `x.ts` exists | TS | R/index.typescript.spec.mjs:60 | MIT | agree | main.ts -> i-am-secretly-typescript.ts |
| 2 | `./x.js`, both x.js and x.ts exist | TS | R/index.typescript.spec.mjs:79 | MIT | n/a | depcruise -> x.js (node semantics); fp -> x.ts (TypeScript prefers .ts for a .js specifier; fp ignores .js) |
| 3 | `./x.cjs`, only x.ts exists -> unresolved | TS | R/index.typescript.spec.mjs:98 | MIT | agree | fp unresolved=1 |
| 4 | `./x.cjs`, x.cts and x.d.cts exist -> x.cts | TS | R/index.typescript.spec.mjs:117 | MIT | agree | |
| 5 | `./x.cjs`, only x.d.cts -> x.d.cts | TS | R/index.typescript.spec.mjs:136 | MIT | agree | |
| 6 | `./x.cjs`, x.cjs and x.cts exist | TS | R/index.typescript.spec.mjs:155 | MIT | n/a | depcruise -> x.cjs; fp -> x.cts (TS order) |
| 7 | `./x.mjs`, x.mts and x.d.mts -> x.mts | TS | R/index.typescript.spec.mjs:174 | MIT | agree | |
| 8 | `./x.mjs`, only x.d.mts -> x.d.mts | TS | R/index.typescript.spec.mjs:193 | MIT | agree | |
| 9 | `./x.mjs`, x.mjs and x.mts exist | TS | R/index.typescript.spec.mjs:212 | MIT | n/a | as #6 |
| 10 | `./x.js` where only x.cjs exists -> unresolved | TS | R/index.typescript.spec.mjs:231 | MIT | agree | |
| 11 | `./x` prefers x.ts over x.vue | TS | R/index.typescript.spec.mjs:34 | MIT | agree | |
| 12 | `/// <reference path="./hello.ts" />` -> hello.ts | TS | R/index.typescript.spec.mjs:248; T/triple-slash-directives.spec.mjs:6 | MIT | **disagree** | fp: main.ts -> (none). Triple-slash directives are not extracted (src/imports/typescript.rs walks only import/export/call nodes). Gap, not deliberate. |
| 13 | `/// <reference types="something" />` -> library | TS | R/index.typescript.spec.mjs:265; T/triple-slash-directives.spec.mjs:21 | MIT | **disagree** | fp: no library recorded |
| 14 | tsconfig `paths` exact alias `@shared` -> src/shared/index.ts | TS | R/index.tsconfig.spec.mjs:26 | MIT | agree | |
| 15 | `paths` `gewoon/*` -> src/common/wood/tree.ts | TS | R/index.tsconfig.spec.mjs:66 | MIT | agree (fixture) | passes only because typos/gewoon/... doesn't exist; see #16 |
| 16 | `paths` longest-prefix wins over `*` (derived from #15's tsconfig) | TS | R/index.tsconfig.spec.mjs:66 (tsconfig `__mocks__/ts-config-with-path`) | MIT | **disagree** | repro cases/dc/p1: paths `{"*":["./typos/*"],"gewoon/*":["./common/*"]}`, both src/typos/gewoon/wood/tree.ts and src/common/wood/tree.ts exist. TS picks longest prefix `gewoon/*` -> common; fp -> typos. `Scoped::find` takes the first matching pattern in serde_json map order (alphabetical, no preserve_order). |
| 17 | `paths` `*` catch-all -> src/typos/daddayaddaya.ts | TS | R/index.tsconfig.spec.mjs:106 | MIT | agree | |
| 18 | no paths, baseUrl only: `common/wood/tree` | TS | R/index.tsconfig.spec.mjs:146 | MIT | agree | |
| 19 | alias to both x.d.ts and x.ts -> x.ts | TS | R/index.tsconfig.spec.mjs:198 | MIT | agree | |
| 20 | alias to both x.js and x.ts | TS | R/index.tsconfig.spec.mjs:241 | MIT | n/a | depcruise .js; fp .ts (fp ignores .js) |
| 21 | paths without baseUrl are relative to the tsconfig dir (nested repro/) | TS | R/index.tsconfig.spec.mjs:281,329 | MIT | agree | repro/src/a.ts -> repro/src/b.ts (not src/b.ts) |
| 22 | `types` field naming a directory in node_modules (type-only package) | TS | R/index.general.spec.mjs:385 | MIT | agree (with git) | In a git repo with node_modules ignored: library `lalala-interfaces`. Outside git, fp walks node_modules and draws an edge to node_modules/.../index.d.ts (walker honours .gitignore only inside git). |
| 23 | package `exports` subpath with import/require conditions in node_modules | TS | R/index.general.spec.mjs:321 | MIT | agree | library `export-testinga` |
| 24 | file names containing `#` | TS (js2ts) | R/index.general.spec.mjs:350 | MIT | agree | main.ts -> #/hashmark.ts |
| 25 | json / scss imports: no edge | TS | R/index.general.spec.mjs:144,192 | MIT | agree | |
| 26 | query string stripped: `./hots.js?blah` -> hots | TS | R/index.general.spec.mjs:283 | MIT | **disagree** (low) | cases/dc-query: fp unresolved=1. Bundler convention (also Vite `?raw`); arguably out of TS scope. |
| 27 | webpack aliases / modules array | JS | R/index.general.spec.mjs:219,248 | MIT | n/a | webpack config |
| 28 | builtInModules overrides/add | JS | R/index.general.spec.mjs:410-488 | MIT | n/a | depcruise option |
| 29 | kitchensink: namespace import of dir index, JS sibling, named import, `export *`, `require('fs')` | TS (js2ts) | X/__fixtures__/ts.json:1 (`__mocks__/ts`) | MIT | agree | index.ts -> javascriptThing, sub/index, sub/kaching, sub/willBeReExported |
| 30 | type-only + value import of same module | TS | X/__fixtures__/ts-types.json:3,35 | MIT | agree | -> things.ts |
| 31 | cjs root_one: 4 relative requires + npm + core | JS (js2ts) | X/__fixtures__/cjs.json:3 | MIT | agree | libs=commander, fs dropped |
| 32 | `require('./direct-require.js')` explicit ext | JS (js2ts) | X/__fixtures__/cjs.json:165 | MIT | agree | |
| 33 | `typeof require` not a call | JS (js2ts) | X/__fixtures__/cjs.json:185 | MIT | agree | no deps |
| 34 | `require('./sub')` where sub/package.json `main` = not-the-index.js | JS (js2ts) | X/__fixtures__/cjs.json:192 | MIT | **disagree** | fp unresolved=1 (no sub/index). Repro cases/dc/d1 (TS: sub/index.ts and sub/not-the-index.ts both exist): fp -> sub/index.ts; TS node10/bundler resolution reads sub/package.json `types`/`main` first -> not-the-index.ts. `lookup` only knows `index` files for directories. |
| 35 | bare require found in nested node_modules | JS (js2ts) | X/__fixtures__/cjs.json:212 | MIT | agree | library some-module |
| 36 | non-existing relative + bare | JS (js2ts) | X/__fixtures__/cjs.json:232 | MIT | agree | unresolved=1, libs=really-does-not-exist |
| 37 | symlinked module (preserveSymlinks variants) | JS | X/__fixtures__/cjs.json:264-330 | MIT | not-run | `__mocks__/symlinked` symlink absent in clone |
| 38 | import/require/`import()` inside nested function | TS | T/commonjs.spec.mjs:55 | MIT | agree | |
| 39 | `require(\`./a\`)` template without placeholders | TS | T/commonjs.spec.mjs:97 | MIT | **disagree** | cases/dc/t1: no edge. `called_module` accepts only `string` nodes, not `template_string` without substitutions. |
| 40 | `import(\`./b\`)` template without placeholders | TS | T/dynamic-imports.spec.mjs:22 | MIT | **disagree** | same cause |
| 41 | template with placeholders / non-string args ignored | TS | T/commonjs.spec.mjs:109-125; T/dynamic-imports.spec.mjs:39-58 | MIT | agree | |
| 42 | `import x = require('./m')` | TS | T/commonjs.spec.mjs:5 | MIT | agree | |
| 43 | type-position `import('./c').T` in const / parameter | TS | T/type-imports-and-exports.spec.mjs:5,29 | MIT | agree | main.ts -> c.ts, d.ts |
| 44 | `import type`, inline `type` specifiers, `export type * from` | TS | T/type-imports-and-exports.spec.mjs:80-198 | MIT | agree | |
| 45 | `export * as ns from`, `export {a as b} from` extracted | TS | T/exports.spec.mjs:5-38 | MIT | agree (module) | extraction agrees; see knip section for the alias being lost when following |
| 46 | imports inside `declare module "x" {}` not extracted by default | TS | T/imports.spec.mjs:17; T/ambient-modules.spec.mjs:6 | MIT | n/a | fp extracts them (edge to ./e); depcruise makes this an option. Defensible either way. |
| 47 | exotic requires (`window.require`, renamed require), `process.getBuiltinModule` | TS | T/exotics.spec.mjs:5-124 | MIT | n/a | configurable heuristics / builtins |
| 48 | JSDoc `@import` / `{import('x')}` | JS | T/jsdoc-*.spec.mjs | MIT | n/a | JS-only type hints; fp does not analyse .js |
| 49 | AMD | JS | X/__fixtures__/amd*.json | MIT | n/a | AMD |
| 50 | workspaces (`libs`, `packages/*`), unicode package names, `libs/books/index.mjs` deep import | JS (js2ts) | C/index.spec.mjs:134 (`C/__fixtures__/workspaces-mono-repo/expected.json`) | MIT | agree | all 8 edges |
| 51 | mono-repo aliases: relative into lib, tsconfig baseUrl, `paths` star with `.js`, `paths` exact with `*` target, workspace deep import `noot/index.js` | TS (js2ts) | C/index.spec.mjs:497 (`workspaces-mono-repo-aliases/expected.json`) | MIT | agree (5 of 6) | |
| 52 | package.json `imports` subpath: `#mies/index.js` with `"#*": "./libs/*"` | TS (js2ts) | same | MIT | **disagree** | fp: libs=`#mies`. package.json `imports` is not read; `#`-specifiers become a library named `#mies`. |
| 53 | tsconfig exact `paths` `shared` with baseUrl ./src | TS | C/index.spec.mjs:477 (`typescript-path-resolution.json`) | MIT | agree | |
| 54 | webpack `extensions` `.borky.ts` | TS | C/index.spec.mjs:644 | MIT | n/a | webpack. Side note: `shared/asneeze` is classified as library `shared` although `src/shared/` exists under baseUrl: `classify` checks the package root, not baseUrl. |

Port candidates (disagreements first):
- **tsconfig paths longest prefix** (#16): `tsconfig.json` `{"compilerOptions":{"baseUrl":"./src","paths":{"*":["./typos/*"],"gewoon/*":["./common/*"]}}}`; `src/typos/gewoon/wood/tree.ts`, `src/common/wood/tree.ts`, `src/main.ts`: `import {t} from 'gewoon/wood/tree'`. Expect `edge("src/main.ts","src/common/wood/tree.ts")`.
- **package.json `imports`** (#52): root `package.json` `{"imports":{"#*":"./libs/*"}}`, `libs/mies/index.ts`, `apps/admin/a.ts`: `import m from '#mies/index.js'`. Expect `edge("apps/admin/a.ts","libs/mies/index.ts")`, no library `#mies`.
- **triple-slash path** (#12): `hello.ts`, `main.ts`: `/// <reference path="./hello.ts" />`. Expect `edge("main.ts","hello.ts")`; `/// <reference types="node" />` gives no edge, `types="something"` -> library.
- **directory package.json** (#34): `sub/package.json` `{"main":"not-the-index.js"}`, `sub/not-the-index.ts`, `sub/index.ts`, `main.ts`: `import {a} from './sub'`. Expect `edge("main.ts","sub/not-the-index.ts")`.
- **template-literal specifiers** (#39-40): `a.ts`, `b.ts`, `main.ts`: ``require(`./a`); import(`./b`); require(`./c/${x}`)``. Expect edges to a.ts and b.ts only.
- Query strings (#26), low priority: `./hots.js?blah` -> hots.ts.
- Uncovered features already passing that are worth pinning: extension mapping .cjs->.cts/.d.cts and .mjs->.mts/.d.mts (#3-#10), paths without baseUrl in a nested tsconfig (#21), the workspaces fixture with unicode names (#50).
## pahen-madge

License: MIT (`LICENSE`, "Copyright (c) 2017 Patrik Henningsson"). No fixture-level licences.

Tests/fixtures: `test/<kind>.js` (mocha) + `test/<kind>/` fixture trees; expected results are
`res.obj()` adjacency maps (paths relative to the common base dir). Resolution is done by
`dependency-tree`/`filing-cabinet`, not madge itself. Repros: `cases/madge*`, run dirs `run/madge-*`.

| # | case | lang | source test file:line | license | fp result | notes |
|---|------|------|------------------------|---------|-----------|-------|
| 1 | import / `import x = require()` / tsx default imports | TS | test/typescript.js:11 | MIT | agree | import.ts -> require.ts, require-x.tsx; require-x.tsx -> export.ts, export-x.tsx; require.ts -> export.ts |
| 2 | tsconfig `paths` `@shortcut/*`, `@shortcut2/*` with baseUrl; dir index | TS | test/typescript.js:24 | MIT | agree | tsconfig written from the test's inline object at the fixture root |
| 3 | tsconfig `extends` parsed | TS | test/typescript.js:46 | MIT | n/a | asserts parsed config, not edges (fp's extends: see knip #6) |
| 4 | mixed `require()` + `import` in .ts | TS | test/typescript.js:61 | MIT | agree | mixed.ts -> export.ts, export-x.tsx |
| 5 | bare `absolute/a` resolved from base dir with no manifest | JS (js2ts) | test/es6.js:10 | MIT | n/a | madge resolves from its `baseDir` option; fp needs a package.json/tsconfig root, without one -> library `absolute` |
| 6 | 3-file circular | JS (js2ts) | test/es6.js:20 | MIT | agree | a->b->c->a |
| 7 | syntax error file has no deps | JS | test/es6.js:29 | MIT | agree | |
| 8 | `export { named } from`, `export *` named, `export x from` (proposal) | JS (js2ts) | test/es6.js:38 | MIT | agree | c.ts `import { named } from './b-named'` -> a.ts (convention: follow re-exports). `export someDefault from` is non-standard syntax |
| 8b | default import of an `export *` barrel (`import star from './b-star'`, b-star = `export * from './a'`) | JS (js2ts) | test/es6.js:38 | MIT | **disagree** | madge -> b-star.js; fp -> a.ts. `export *` never forwards `default`. Repro cases/star-default: d.ts `import star from './b-star'` -> fp a.ts. `Scoped::reexported` follows `*` for every name, including `default` |
| 9 | webpack resolve roots | JS | test/es6.js:55 | MIT | n/a | webpack |
| 10 | cjs recursive requires, `../d` outside dir | JS (js2ts) | test/cjs.js:10,22 | MIT | agree | |
| 11 | cjs circular; `require('./foo.json')` gives no cycle | JS (js2ts) | test/cjs.js:32,41 | MIT | agree | |
| 12 | core and npm modules excluded / shallow npm included | JS (js2ts) | test/cjs.js:48,57,67 | MIT | agree | core dropped, `a` library; includeNpm n/a |
| 13 | JSX import with explicit `.jsx` | JSX (js2ts) | test/jsx.js:10 | MIT | agree | basic.tsx -> other.tsx |
| 14 | ES7 async syntax doesn't break extraction | JS (js2ts) | test/es7.js:10 | MIT | agree | |
| 15 | AMD, Flow, Vue fixtures | JS | test/amd.js, flow.js, vue.js | MIT | n/a | languages/module systems fp doesn't model |

Port candidates:
- **`export *` does not forward `default`** (#8): `package.json` `{}`, `a.ts` `export default 'd'; export const named = 1;`, `b-star.ts` `export * from './a';`, `d.ts` `import star from './b-star';`, `c.ts` `import { named } from './b-star';`. Expect `edge("d.ts","b-star.ts")`, `edge("c.ts","a.ts")`, `edge("b-star.ts","a.ts")`.
- The TS fixture (#1, #2) is a compact port of `import x = require`, tsx default imports and paths; fp already covers these, so it's low value.
## webpro-nl-knip

License: ISC (`LICENSE`, "Copyright 2022-2026 Lars Kappert"). Permissive; keep the notice. No fixture-level licences.

Tests/fixtures: `packages/knip/test/<area>/<name>.test.ts` with `packages/knip/fixtures/<area>/<name>/`.
Assertions are issue counters (unused files/exports, unresolved, unlisted). The edge-level reading
is that every non-entry file in a fixture with `files: 0` must be reached from the entry. Only the
resolution-related fixtures were kept (resolution/*, imports/*, re-exports/*, workspaces/*).
Repros: `cases/knip-*`, run dirs `run/knip-*`. `F` = packages/knip/fixtures, `T` = packages/knip/test.

| # | case | lang | source test file:line | license | fp result | notes |
|---|------|------|------------------------|---------|-----------|-------|
| 1 | package.json `imports` `#dep` with node/default conditions, `#builtless` | TS | T/resolution/subpath-import.test.ts:8 | ISC | **disagree** | fp: entry.ts libs=`#builtless,#dep`; expected entry.ts -> lib/builtless.ts, lib/dep-polyfill.d.ts. `imports` not read |
| 2 | `imports` patterns: `#internals/*` -> `./src/internals/*.ts`, `#:/*`, explicit-ext pattern, exact alias, conditional pattern | TS | T/resolution/subpath-patterns.test.ts:8 | ISC | **disagree** | fp: 5 `#...` libraries, no edges; expected entry reaches used.ts, colon.ts, conditional.ts (unused.ts stays unused) |
| 3 | workspace `exports` subpath pattern `./format/*` -> `./src/*.format.ts`, plus `#formats/*` imports | TS | T/resolution/custom-conditions.test.ts:8 | ISC | **disagree** | fp: consumer `.../format/json` unresolved (exports pattern keys unsupported in `export_target`); `.../tuning` (json) counted unresolved instead of no edge; analyzer.ts libs=`#formats,#tuning`. Expected consumer -> analyzer.ts, json.format.ts; analyzer.ts -> wave.format.ts; `#formats/../src/wave` unresolved |
| 4 | knip.json `paths` | TS | T/resolution/path-aliases.test.ts:8; custom-paths-workspaces.test.ts | ISC | n/a | knip-specific config |
| 5 | tsconfig `extends` package array (`@tsconfig/esm`) | TSX | T/resolution/tsconfig-extends.test.ts:8 | ISC | agree | only library hast |
| 6 | tsconfig `extends: "./tsconfig.base"` (no `.json`) carries `paths` with baseUrl | TS | T/resolution/tsconfig-paths-extends.test.ts:8 | ISC | **disagree** | fp: cli.ts, index.ts libs=`~`, no edges. `read_config` adds `.json` only when `Path::extension()` is none, and `tsconfig.base` has extension `base`. With `"./tsconfig.base.json"` fp gives cli.ts -> index.ts -> lib/main.ts, util/index.ts (cases/knip-ext) |
| 7 | paths from tsconfigs in `references` applied to root files | TS | T/resolution/tsconfig-nested-paths.test.ts:8 | ISC | n/a | tsc would not resolve `@ui/*` from src/index.ts (root tsconfig has only `@root/*`), so this is knip leniency. fp resolves `@root/utils` (agree) |
| 8 | baseUrl implicit relative: `dir/main`, `hello/world` from baseUrl src | TS | T/resolution/module-resolution-baseurl-implicit-relative.test.ts:8 | ISC | agree (edges), **disagree** (classification) | edges agree. `assets/image.svg` (exists under baseUrl) -> fp library `assets`; should be no edge and no library (non-source asset). `classify` ignores baseUrl/paths |
| 9 | non-standard: paths to svg/png/css, webpack loader `!` syntax, `?raw`, unresolved | TS | T/resolution/module-resolution-non-std.test.ts:8 | ISC | **disagree** (classification), n/a (loaders) | fp libraries include `common`, `styles`, `~` (paths targets that exist but aren't TS) and loader strings. `./unresolved` is unresolved (agree); `./icon.svg?raw` unresolved (query, cf. depcruise #26) |
| 10 | no tsconfig: `dir/main.ts` read as relative | TS | T/resolution/module-resolution-non-std-implicit.test.ts:8 | ISC | n/a | knip fallback, not TS semantics |
| 11 | tsconfig paths `@/*`, `@alias/*`, exact `@internal`, `unprefixed`, dir index; unknown `@unknown` | TS | T/resolution/module-resolution-tsconfig-paths.test.ts:8 | ISC | agree | index.ts -> 5 files; libs @unknown, unresolved |
| 12 | `rootDirs: [".", "./generated"]`: `./index.generated.js` from src/ -> generated/src/index.generated.ts | TS | T/resolution/tsconfig-rootdirs.test.ts:8 | ISC | **disagree** | fp unresolved=1. rootDirs not modelled (rare) |
| 13 | solution references; package `exports.types` -> dist | TS | T/resolution/tsconfig-solution-references.test.ts | ISC | agree | src/index.ts -> src/fruits.ts |
| 14 | `.d.ts`/`.d.mts`/`.d.cts` siblings | TS | T/resolution/declaration-extension-alias.test.ts | ISC | not-run | fixture has no importer between them; no edges expected |
| 15 | `import x = require()`, `import s = NS.something` (not a module) | TS | T/imports/import-equals.test.ts | ISC | agree | index.ts -> local.ts, my-module.ts; libs=external |
| 16 | namespace imports of barrels with `export { default as x } from` | TS | T/re-exports/default-renamed.test.ts | ISC | agree | namespace imports stay on the barrel |
| 17 | named import through renamed re-export `export { default as pear } from './pear'` / `export { apple as fruit } from './apple'` | TS | derived from F/re-exports/default-renamed | ISC | **disagree** | cases/knip-default-renamed: `import { pear } from './idx'` -> fp idx.ts (expected pear.ts); `import { fruit }` -> idx.ts (expected apple.ts). `exports_from` records the original name (`default`, `apple`), not the exported alias |
| 18 | default import of a barrel with no default export but `export { default as pear } from './pear'` | TS | derived from F/re-exports/default-renamed | ISC | **disagree** | cases/knip-default-renamed m3.ts: `import d from './idx2'` -> fp pear.ts (wrong file); expected idx2.ts. Same cause as #17 |
| 19 | 7-deep chain alternating `export *` and `export {x} from` | TS | T/re-exports/deep.test.ts | ISC | agree | 1-entry.ts -> 7-my-module.ts |
| 20 | barrel member imports from its own barrel (cycle) | TS | T/re-exports/export-ns.test.ts (F/re-exports/export-ns) | ISC | **disagree** | 4-leaf-A.ts `import { fnB } from './3-branch'` -> fp 3-branch.ts (expected 4-leaf-B.ts). Minimal repro cases/knip-barrel-cycle: branch.ts `export * from './a'; export * from './b'`; a.ts imports fnB from branch; main.ts `import { fnB } from './branch'` -> fp branch.ts, expected b.ts. `reexported` treats a plain `import {fnB}` in a.ts as a re-export, and the cycle guard then returns the barrel |
| 21 | `export * as default from './barrel.js'` self-recursive barrel, `export *` cycle | TS | T/re-exports/recursive.test.ts | ISC | agree | no hang; cycle-a <-> cycle-b |
| 22 | workspaces cross-reference deep imports `@scope/lib-b/mod-b` | TS | T/workspaces/cross-reference.test.ts | ISC | agree | mod-a <-> mod-b |
| 23 | workspace `exports` with fallback arrays and conditions (rootDir src/outDir dist) | TS | T/resolution/workspace-export-fallback-array.test.ts | ISC | agree | app -> library/src/index.ts, src/conditional.ts |
| 24 | self-reference through own `exports` import/require conditions | TS (js2ts) | T/workspaces/self-reference.test.ts | ISC | agree | entry.ts -> dist/index.mts, dist/build.mts, from-plugin/file.ts |
| 25 | workspace exports `"./*": "./dist/*"`, baseUrl bare `exports`/`used-fn` | TS | T/workspaces/module-resolution.test.ts | ISC | agree | |
| 26 | tsconfig `extends` a workspace package's json export | TS | T/workspaces/tsconfig-package-extends.test.ts | ISC | n/a | only `extends` matters for compiler options; no edges. Outside git, fp also walked apps/client/node_modules/@types/chrome/index.d.ts |

Port candidates (disagreements first):
- **Renamed re-exports** (#17, #18): `idx.ts` `export { default as pear } from './pear'; export { apple as fruit } from './apple';`, `idx2.ts` `export { default as pear } from './pear';`, `pear.ts` `export default 'p'`, `apple.ts` `export const apple = 1`, `m1.ts` `import { pear } from './idx'`, `m2.ts` `import { fruit } from './idx'`, `m3.ts` `import d from './idx2'`. Expect m1 -> pear.ts, m2 -> apple.ts, m3 -> idx2.ts.
- **Barrel cycle** (#20): layout above. Expect `edge("main.ts","b.ts")`, `edge("a.ts","b.ts")`, branch.ts -> a.ts, b.ts.
- **tsconfig extends without .json** (#6): `tsconfig.json` `{"extends":"./tsconfig.base"}`, `tsconfig.base.json` with `baseUrl ./src`, `paths {"~/lib/*":["./lib/*"]}`, `src/lib/main.ts`, `src/cli.ts` `import m from '~/lib/main'`. Expect `edge("src/cli.ts","src/lib/main.ts")`.
- **package.json `imports`** (#1, #2): `package.json` `{"imports":{"#internals/*":"./src/internals/*.ts","#dep":{"node":"dep-native","default":"./lib/dep.ts"}}}`, `src/internals/used.ts`, `lib/dep.ts`, `src/entry.ts` imports `#internals/used` and `#dep`. Expect edges to used.ts and lib/dep.ts (or library `dep-native`, depending on which condition fp picks), and no `#` libraries.
- **exports subpath patterns** (#3): workspace `packages/a/package.json` `{"name":"@x/a","exports":{"./format/*":{"types":"./dist/*.format.d.ts"}}}`, `packages/a/src/json.format.ts`; consumer imports `@x/a/format/json`. Expect an edge to `packages/a/src/json.format.ts`.
- **Assets under baseUrl/paths aren't libraries** (#8, #9): baseUrl `src`, `src/assets/image.svg`, `src/index.ts` `import i from 'assets/image.svg'`. Expect no edge, `libraries` empty, `unresolved` 0.
- rootDirs (#12): low priority.
## regexident-cargo-modules

License: **MPL-2.0** (LICENSE.md; Cargo.toml `license = "MPL-2.0"`; fixture files carry MPL
headers, e.g. tests/projects/orphan_underscores/src/*.rs). File-level copyleft: copying a fixture
file verbatim makes that file MPL-2.0 (keep the header, publish changes to it). fp is not
infected beyond the copied files, but the clean route is to re-write fixtures from the case
description (layouts are trivial) rather than copy.

Tests/fixtures: tests/{dependencies,structure,orphans,general}.rs drive the CLI over
tests/projects/<name>/ and compare insta snapshots in tests/snapshots/. Almost every project is a
single src/lib.rs with inline modules and item-level ("owns"/"uses") edges, so the file-level
content is small: orphans (= fp `undeclared`), path dependencies, and the inline-module scoping
issues (#79, #102, #172), which exposed a real fp bug class.

| # | case | lang | source test file:line | license | fp result | notes |
|---|------|------|------------------------|---------|-----------|-------|
| 1 | orphan files under a declared module (src/orphans/bar.rs, src/orphans/foo/mod.rs; lib.rs `mod orphans;`, orphans.rs empty) | rust | tests/orphans.rs:52 (snap orphans__orphans__orphans.snap) | MPL-2.0 | agree | fp undeclared = bar.rs, foo/mod.rs, exactly the 2 orphans |
| 2 | orphans with odd names (`_stray.rs`, `stray_.rs`, `a_b.rs`, `zz_stray.rs`, `nested_name/mod.rs`, plus `_.rs`, `.txt` files, a dir with no .rs) | rust | tests/orphans.rs:61 | MPL-2.0 | agree (fp stricter) | fp flags the 5 orphans and also `_.rs`, which cargo-modules skips because `_` is not a valid module name; the file is never compiled, so fp's flag is right for fp |
| 3 | no orphans (lib.rs `mod dummy;`) | rust | tests/orphans.rs:43 | MPL-2.0 | agree | none undeclared |
| 4 | path dependency whose package name differs from its dir (`otherpackage = {path="./dependency"}`, used by inline path `otherpackage::dummy()`) | rust | tests/structure.rs:525 (github_issue_222) | MPL-2.0 | agree | src/lib.rs -> dependency/src/lib.rs |
| 5 | inline sibling module named in a type path (`mod a { mod c { pub struct Y; } struct Z { y: c::Y } }`) | rust | tests/dependencies.rs:556 (github_issue_102) | MPL-2.0 | disagree (D7) | expected: no library; fp libs=c |
| 6 | `use delta::ATrait` inside `mod alpha` where `delta` is alpha's inline child (2018 uniform paths) | rust | tests/dependencies.rs:568 (github_issue_172) | MPL-2.0 | disagree (D7) | snapshot: alpha uses alpha::delta::ATrait; fp libs=delta (chrono, rand correctly libraries) |
| 7 | nested inline modules with `use self::c; pub use c::X;` | rust | tests/dependencies.rs:516 (github_issue_79) | MPL-2.0 | agree | no spurious library (name brought in by an earlier use) |
| 8 | package with lib.rs + main.rs, workspace/single-package variants | rust | tests/dependencies.rs:44-90 (package_multi_target, workspace_single_package_multi_target, ...) | MPL-2.0 | agree | no edges, nothing undeclared |
| 9 | virtual workspaces with members that are not present | rust | dependencies.rs (virtual_workspace_*) | MPL-2.0 | n/a | no sources in fixture |
| 10 | item-level owns/uses graphs: smoke, readme examples, struct/enum/tuple/union fields, function inputs/outputs/body, focus_on, max_depth, colours | rust | tests/dependencies.rs:4-470, tests/structure.rs | MPL-2.0 | n/a | symbol-level within one file; fp gives no edges and no spurious libraries for all 19 single-file projects |
| 11 | `#[cfg(test)]` / `#[cfg(not(test))]` uses and modules (github_issue_80, cfg_test) | rust | tests/dependencies.rs:530, :542 | MPL-2.0 | n/a | cfg evaluation |
| 12 | cfg(feature) modules (github_issue_362) | rust | tests/dependencies.rs:578 | MPL-2.0 | n/a | cfg evaluation |
| 13 | blanket trait impl (github_issue_254) | rust | tests/structure.rs | MPL-2.0 | n/a | symbol-level |

Derived repro `probe/rs-inline-shadow` (D7, worst case): app/src/lib.rs with `mod util { pub fn
x() {} }` and `util::x()`, workspace crate `util` as dependency -> fp emits the false edge
`app/src/lib.rs -> util/src/lib.rs`. See the rust-analyzer section for the full class list.

Port candidates:
1. (disagree, D7) fixture `rust_inline_mods/`: as in rust-analyzer port candidate 1; reproduces
   #102 (`c::Y`), #172 (`use delta::ATrait` with an inline `mod delta`) and the false
   cross-crate edge. Expected: no edges from app/src/lib.rs, libraries empty.
2. (uncovered) orphans: add to tests/fixtures/rust a directory `core/src/orphans/` with `bar.rs`
   and `foo/mod.rs` under a declared but empty `orphans.rs`, plus `core/src/_.rs`. Expected
   `undeclared()` gains those three; fp already agrees, so this is a regression guard for the
   nested-orphan case (current fixture only has a top-level orphan).
3. (uncovered) path dependency renamed by directory: `dependency/` dir holding package
   `otherpackage`, referenced only by an inline path in a function body. Expected
   edge("src/lib.rs", "dependency/src/lib.rs"). Agrees today; guards the manifest lookup.
## rust-lang-rust-analyzer (name-resolution fixtures only)

License: MIT OR Apache-2.0 (LICENSE-MIT, LICENSE-APACHE at repo root). Permissive; fixtures may be
copied with attribution. No per-fixture licence.

Tests/fixtures: `crates/hir-def/src/nameres/tests.rs`, `tests/mod_resolution.rs`, `tests/globs.rs`,
`tests/imports.rs` (inline `//- /path crate:x deps:y edition:z` fixtures, expectations are rendered
DefMaps). `macros.rs`/`incremental.rs` skipped (macro expansion / caching, n/a for fp).

Method: `bin/ra_materialise.py` turned every `check(...)` fixture (92) into a cargo package under
a local repro (`ra/<file>-<fn>/`) (crate root dir -> `src/`; multi-crate fixtures -> a
workspace with path deps; edition 2021 unless the fixture says otherwise; non-`lib.rs`/`main.rs`
roots get `[lib] path`). fp run via `fpedges` + `fpundecl` (`bin/ra_run.sh <name>`). Expected
file edges derived from the DefMap expectation: a file -> the file defining each item it imports
(re-exports followed, fp convention); a file is "declared" when the DefMap has a module for it.
Fixtures whose only crate root was renamed by `[lib] path` were also re-run with the root renamed
to `lib.rs` (`ra/*-librs`) so the `[lib] path` gap (D6) does not mask other results.

Disagreement classes (verified against src/resolve/rust.rs: the module index is built only from
file locations, `#[path]` is used only to find the file of a `mod` declaration, inline
`mod x { }` names are not in the module index; src/imports/rust.rs strips no `r#`):
- D1 `use self::foo::X` through a `#[path]`-declared module: no edge (module path is not indexed
  under its declared name).
- D2 `#[path = "dir"]` on an inline `mod x { mod y; }`: y's file is looked up under x/, so it is
  flagged undeclared (and any use through it has no edge).
- D3 `#[path = "f.rs"]` on a `mod` inside an inline module: resolved relative to the wrong
  directory -> `unresolved=1` and the file undeclared.
- D4 children of a file loaded by `#[path]` (`#[path="module/m2.rs"] mod module;` then
  `pub mod submod;` in m2.rs -> module/submod.rs): flagged undeclared.
- D5 raw identifiers (`mod r#async;`, `use self::r#async::Bar`): no edge, files undeclared;
  `use crate::r#type::T` even falls back to an edge to the crate root.
- D6 `[lib] path = ...` / `[[bin]] path = ...` in Cargo.toml ignored: the root and everything it
  declares is undeclared, and the crate is not known to dependents (`use odd::Odd` -> libs=odd).
- D7 inline modules in scope are not names in scope: `c::Y` / `use delta::X` / `use inner::*`
  naming an inline module becomes a spurious library, and when the inline module shares its
  name with a workspace crate, a FALSE EDGE to that crate (repro below).
- D8 `extern crate foo as bar;` then `use bar::X` -> libs=bar instead of foo's file.
- D9 a crate re-exported by another (`pub use extern_crate1;`, `pub use extern_crate1 as alias;`)
  is not followed: `use importer::extern_crate1::exported::*` stops at importer.
- D10 `use crate as foo; use foo::bar` -> libs=foo.
- D11 `pub use i32 as int;` -> libs=i32 (primitive type as a crate).

| # | case | lang | source test file:line | license | fp result | notes |
|---|------|------|------------------------|---------|-----------|-------|
| 1 | broken `mod foo` (no `;`) | rust | nameres/tests/mod_resolution.rs:4 | MIT/Apache | n/a | invalid syntax; fp lenient (lib.rs -> foo/bar.rs) |
| 2 | nested file modules n1/n2 | rust | mod_resolution.rs:30 | MIT/Apache | agree | no uses, all declared |
| 3 | chain of `pub use self::x::Iterator` re-exports through 3 files | rust | mod_resolution.rs:56 | MIT/Apache | agree | prelude.rs, iter.rs, traits.rs -> iter/traits/iterator.rs |
| 4 | crate root `my_library.rs` (non-standard root) | rust | mod_resolution.rs:100 | MIT/Apache | disagree (D6) | expected my_library.rs -> foo/mod.rs; fp: none, both undeclared |
| 5 | raw module names `mod r#async;` | rust | mod_resolution.rs:122 | MIT/Apache | disagree (D5) | expected lib.rs -> async.rs; fp none; async.rs, async/async.rs undeclared |
| 6 | inline raw module holding file modules | rust | mod_resolution.rs:160 | MIT/Apache | disagree (D5) | expected lib.rs -> async/a.rs, async/async.rs; fp none, both undeclared |
| 7 | `#[path="bar/baz/foo.rs"] mod foo; use self::foo::Bar` | rust | mod_resolution.rs:197 | MIT/Apache | disagree (D1) | expected lib.rs -> bar/baz/foo.rs; fp none (file is declared) |
| 8 | `#[path="baz.rs"]` in foo/mod.rs + use through it | rust | mod_resolution.rs:220 | MIT/Apache | disagree (D1) | expected foo/mod.rs -> foo/baz.rs; fp none |
| 9 | `#[path="baz.rs"]` in non-mod-rs foo.rs + use | rust | mod_resolution.rs:249 | MIT/Apache | disagree (D1) | expected foo.rs -> baz.rs; fp none |
| 10 | `use super::Baz` in a `#[path]` file | rust | mod_resolution.rs:278 | MIT/Apache | agree | bar/baz/module.rs -> main.rs |
| 11 | `#[path="module/mod.rs"]` | rust | mod_resolution.rs:301 | MIT/Apache | agree | declared |
| 12 | `#[path="./sub.rs"]` from foo.rs | rust | mod_resolution.rs:322 | MIT/Apache | agree | declared |
| 13 | `#[path="../sub.rs"]` from foo/mod.rs | rust | mod_resolution.rs:349 | MIT/Apache | agree | declared |
| 14 | `#[path]` outside the crate root dir | rust | mod_resolution.rs:376 | MIT/Apache | not-run | fixture root is /a/b/c/d/e/main.rs; not materialisable as a cargo layout |
| 15 | `#[path="module/bar/mod.rs"]` | rust | mod_resolution.rs:403 | MIT/Apache | agree | declared |
| 16 | `#[path=r"module\bar\mod.rs"]` | rust | mod_resolution.rs:424 | MIT/Apache | n/a | RA leniency; rustc on unix treats `\` as a filename char |
| 17 | `#[path="models"] mod foo { mod bar; }` | rust | mod_resolution.rs:445 | MIT/Apache | disagree (D2) | models/bar.rs should be declared; fp: undeclared |
| 18 | `mod foo { mod bar; }` -> foo/bar.rs | rust | mod_resolution.rs:469 | MIT/Apache | agree | declared |
| 19 | `#[path="models/db"] mod foo { mod bar; }` | rust | mod_resolution.rs:492 | MIT/Apache | disagree (D2) | models/db/bar.rs undeclared |
| 20 | `#[path="models/db"] mod foo { #[path="users.rs"] mod bar; }` | rust | mod_resolution.rs:516 | MIT/Apache | disagree (D3) | fp unresolved=1, users.rs undeclared |
| 21 | `#[path=""] mod foo { #[path="users.rs"] mod bar; }` | rust | mod_resolution.rs:543 | MIT/Apache | agree | users.rs declared |
| 22 | `#[path=""] mod foo;` (a directory) | rust | mod_resolution.rs:570 | MIT/Apache | n/a | invalid code |
| 23 | `#[path="./models"] mod foo { mod bar; }` | rust | mod_resolution.rs:590 | MIT/Apache | disagree (D2) | models/bar.rs undeclared |
| 24 | `mod foo { #[path="baz.rs"] pub mod bar; }` in main.rs + use | rust | mod_resolution.rs:614 | MIT/Apache | disagree (D3) | expected main.rs -> foo/baz.rs; fp unresolved=1, baz.rs undeclared |
| 25 | same, inside foo/mod.rs (-> foo/bar/qwe.rs) | rust | mod_resolution.rs:642 | MIT/Apache | disagree (D3) | expected foo/mod.rs -> foo/bar/qwe.rs; fp unresolved=1 |
| 26 | same, inside non-mod-rs foo.rs | rust | mod_resolution.rs:676 | MIT/Apache | disagree (D3) | expected foo.rs -> foo/bar/qwe.rs; fp unresolved=1 |
| 27 | `#[path="bar"] mod bar { pub mod baz; }` in foo.rs + use | rust | mod_resolution.rs:710 | MIT/Apache | disagree (D2) | expected foo.rs -> bar/baz.rs and declared; fp none, undeclared |
| 28 | children of a `#[path]` file (m2.rs -> module/submod.rs) | rust | mod_resolution.rs:744 | MIT/Apache | disagree (D4) | submod.rs undeclared |
| 29 | `mod a { mod b { mod c; } }` -> a/b/c.rs | rust | mod_resolution.rs:771 | MIT/Apache | agree | declared |
| 30 | `mod a { #[path="d/e"] mod b { mod c; } }` -> a/d/e/c.rs | rust | mod_resolution.rs:801 | MIT/Apache | disagree (D2) | undeclared |
| 31 | `::core::hash` vs local `mod core` | rust | mod_resolution.rs:861 | MIT/Apache | n/a | fixture's user crate is named `core` (std name) |
| 32 | `#![cfg(NEVER)]` module file | rust | mod_resolution.rs:882 | MIT/Apache | n/a | cfg evaluation |
| 33 | imports of assoc items / variants that fail | rust | mod_resolution.rs:901 | MIT/Apache | agree | main.rs -> module.rs |
| 34 | `use self::module::Trait::{AssocType,..}` and `Trait::*` | rust | mod_resolution.rs:939 | MIT/Apache | agree | main.rs -> module.rs (2 fixtures) |
| 35 | same across crates | rust | mod_resolution.rs:1001 | MIT/Apache | agree | main -> lib (2 fixtures) |
| 36 | crate def map smoke (`use crate::foo::bar::E; use self::E::V`) | rust | nameres/tests.rs:36 | MIT/Apache | agree | lib.rs -> foo/bar.rs |
| 37 | `use super; use crate; use self;` | rust | tests.rs:138 | MIT/Apache | n/a | invalid code; fp gives foo/mod.rs -> lib.rs |
| 38 | `use crate::foo::Baz as Foo` | rust | tests.rs:162 | MIT/Apache | agree | |
| 39 | use tree `{Baz, Quux}` | rust | tests.rs:184 | MIT/Apache | agree | |
| 40 | re-export in foo/mod.rs followed | rust | tests.rs:215 | MIT/Apache | agree | lib.rs -> foo/bar.rs |
| 41 | `#[prelude_import]` glob then `use Foo::*` | rust | tests.rs:245 | MIT/Apache | n/a | unstable attr; but shows D13 (libs=Foo), see repro |
| 42 | edition 2015 `use bar::Bar` from crate root + dep crate | rust | tests.rs:286 | MIT/Apache | agree | foo.rs -> bar.rs, other_crate |
| 43 | `use crate::foo::bar::Baz::{self}` | rust | tests.rs:319 | MIT/Apache | agree | |
| 44 | `use test_crate::Baz` across crates | rust | tests.rs:347 | MIT/Apache | agree | |
| 45 | `extern crate alloc as alloc_crate;` used from a submodule | rust | tests.rs:364 | MIT/Apache | disagree (D8) | crate is named `alloc` here; repro with a non-std name (`extern crate util as u`) gives libs=u |
| 46 | crate re-exported by another crate (`pub use extern_crate1 [as x]`) | rust | tests.rs:393 | MIT/Apache | disagree (D9) | expected main -> importer, extern_crate1; fp main -> importer only (librs re-run) |
| 47 | extern crate rename, 2015 edition | rust | tests.rs:439 | MIT/Apache | disagree (D8) | as 45 |
| 48 | `pub use foo::Baz` re-export across crates | rust | tests.rs:483 | MIT/Apache | agree | main -> test_crate/src/foo.rs |
| 49 | `fn foo` does not shadow crate `foo` | rust | tests.rs:504 | MIT/Apache | agree | |
| 50 | std/core prelude precedence, cfg(test) in std | rust | tests.rs:591, :621, :649 | MIT/Apache | n/a | std preludes |
| 51 | `pub use tr::Tr as _` + glob | rust | tests.rs:766 | MIT/Apache | agree | main -> lib |
| 52 | value `settings` vs crate `settings` | rust | tests.rs:897 | MIT/Apache | agree | lib -> macros, settings (librs re-run) |
| 53 | dep without `extern crate` (RA non-prelude dep) | rust | tests.rs:918 | MIT/Apache | n/a / agree | Cargo puts deps in the extern prelude; fp's edge is right; `extern crate dep` variant agrees |
| 54 | `use crate as foo; use foo::bar as baz` | rust | tests.rs:855 | MIT/Apache | disagree (D10) | single file; fp libs=foo |
| 55 | globs over modules with re-exports (glob_1, glob_2, privacy 1/2) | rust | nameres/tests/globs.rs:4, :38, :75, :113 | MIT/Apache | agree | glob links to the module file (fp convention); reach covers the rest |
| 56 | glob across crates (+privacy) | rust | globs.rs:151, :169 | MIT/Apache | agree | |
| 57 | glob shadowed by explicit import (both orders) | rust | globs.rs:221, :261 | MIT/Apache | agree | lib.rs -> foo.rs, bar.rs |
| 58 | glob of an inline child module (`use serenity::*` in `mod event`) | rust | globs.rs:342 | MIT/Apache | disagree (D7) | libs=serenity |
| 59 | `pub use inner::*` (inline) | rust | globs.rs:372 | MIT/Apache | disagree (D7) | libs=inner |
| 60 | `pub use inner_superglob::*` (inline) | rust | globs.rs:417 | MIT/Apache | disagree (D7) | libs=inner_superglob |
| 61 | `use reexport_1::*` (inline child) | rust | globs.rs:456 | MIT/Apache | disagree (D7) | libs=reexport_1 |
| 62 | `pub use i32 as int;` | rust | nameres/tests/imports.rs:64 | MIT/Apache | disagree (D11) | foo.rs libs=i32 (edge lib.rs -> foo.rs right) |
| 63 | other single-file fixtures (19: super_super, fn_mod_same_name, enum variants, underscore imports, braced supers, kw renames, ...) | rust | tests.rs, imports.rs, globs.rs | MIT/Apache | agree | no edges, no spurious libraries/unresolved |

Repros derived from the classes above (not upstream tests; under a local repro (`probe`)):
- `rs-inline-shadow`: app/src/lib.rs has `mod util { pub fn x() {} }` and `pub fn f() { util::x() }`;
  workspace crate `util` is a dependency. fp: `app/src/lib.rs -> util/src/lib.rs` (FALSE EDGE)
  and `libs=c` from `c::Y` inside `mod a`. Expected: no edge, no libraries.
- `rs-misc`: `extern crate util as u;` in main.rs, `use u::X;` in a.rs -> fp libs=u (expected
  util/src/lib.rs); `use crate::model::*; use Shape::*;` (Shape re-exported by model.rs from
  util::kinds) -> fp libs=Shape (D13, expected util/src/kinds.rs or at least not a library);
  `use crate::r#type::T` -> fp a.rs -> main.rs, type.rs undeclared (expected a.rs -> type.rs);
  `odd` crate with `[lib] path="lib.rs"` -> libs=odd (expected odd/lib.rs). `u64::MAX`,
  `str::from_utf8` in code: no spurious libraries (good).
- `rs-names`: dependency `renamed = { package = "util", path = ... }` then `use renamed::U` ->
  fp libs=renamed (D12, expected util/src/lib.rs); `[lib] name = "utilities"` is read (agree);
  `my-dash` -> `my_dash` (agree); `[[bin]] path = "src/gen_main.rs"` -> gen_main.rs and the
  local.rs it declares are both undeclared (D6).
- `ra-repro-super-inline`: `super::`/`super::super::` inside `#[cfg(test)] mod tests` resolve
  correctly (agree).

Port candidates (disagreements first):
1. D7 inline-module names (fixture `rust_inline_mods/`): workspace with crates `app`, `util`
   (app depends on util). app/src/lib.rs: `mod util { pub fn x() {} } pub mod a { pub mod c {
   pub struct Y; } pub struct Z { y: c::Y } pub mod d { use inner::*; mod inner {} } } pub fn
   f() { util::x() }`. Expected edges: none; `libraries` empty; unresolved 0.
2. D1/D3 `#[path]` modules (fixture `rust_path_attr/`): src/lib.rs `#[path="bar/baz/foo.rs"]
   mod foo; use self::foo::Bar; mod n { #[path="qwe.rs"] pub mod q; } use self::n::q::Q;`;
   src/bar/baz/foo.rs `pub struct Bar;`; src/n/qwe.rs `pub struct Q;`. Expected:
   edge(src/lib.rs, src/bar/baz/foo.rs), edge(src/lib.rs, src/n/qwe.rs); undeclared empty.
3. D2/D4 path on inline mods and children of path files (same fixture): `#[path="models"] mod m
   { pub mod user; }` -> src/models/user.rs; `mod a { #[path="d/e"] mod b { mod c; } }` ->
   src/a/d/e/c.rs; `#[path="module/m2.rs"] mod module;` with `pub mod submod;` in m2.rs ->
   src/module/submod.rs. Expected undeclared empty.
4. D6/D12 manifest names (fixture `rust_manifest/`): crate `odd` with `[lib] path="lib.rs"`;
   crate `tools` with `[[bin]] path="src/gen_main.rs"` declaring `mod local;`; app depends on
   `renamed = { package = "util", path = "../util" }`. app/src/main.rs `use renamed::U; use
   odd::Odd;`. Expected edge(app/src/main.rs, util/src/lib.rs), edge(app/src/main.rs,
   odd/lib.rs); undeclared empty.
5. D8/D9 crate aliases (fixture `rust_crate_alias/`): app main.rs `extern crate util as u; mod
   a;`, a.rs `use u::X; use facade::util::Y;` where crate facade's lib.rs is `pub use util;`.
   Expected edge(a.rs, util/src/lib.rs) (both), edge(a.rs, facade/src/lib.rs) optional.
6. D5 raw identifiers: src/lib.rs `mod r#async; mod r#type; use self::r#async::Bar; use
   crate::r#type::T;`. Expected edges to src/async.rs and src/type.rs; undeclared empty.
7. D13 names from globs: `use crate::model::*; use Shape::*;` -> no library `Shape` (edge to
   the file defining Shape if resolvable).
8. D10/D11 (minor): `use crate as foo; use foo::bar;` and `pub use i32 as int;` -> no libraries.
## minfx-ai-cargo-cycles

License: Apache-2.0 (LICENCE; Cargo.toml `license = "Apache-2.0"`). Permissive, keep NOTICE/
attribution if copying code. Tests are unit tests with fixtures written to a tempdir in code
(src/extractor_modules.rs, src/extractor_packages.rs, src/graph.rs); no fixture directories.

| # | case | lang | source test file:line | license | fp result | notes |
|---|------|------|------------------------|---------|-----------|-------|
| 1 | 3-cycle a -> b -> c -> a via `use crate::b;` etc. | rust | src/extractor_modules.rs:447 | Apache-2.0 | agree | materialised as a package (lib.rs declares a,b,c): edges a->b, b->c, c->a, cycles [[a,b,c]] (probe/cc-abc) |
| 1b | same files with no Cargo.toml/src (as the test writes them) | rust | src/extractor_modules.rs:447 | Apache-2.0 | n/a | fp needs a manifest to place files in a crate (deliberate); each file unresolved=1 |
| 2 | `pub use crate::b::B;` re-export is a dependency | rust | src/extractor_modules.rs:474 | Apache-2.0 | agree | a.rs -> b.rs |
| 3 | package graph from manifests (crate_a depends on crate_b by path) | rust | src/extractor_packages.rs:303 | Apache-2.0 | n/a | manifest-only, no sources; fp is file-level |
| 4 | no package cycles | rust | src/extractor_packages.rs:349 | Apache-2.0 | n/a | as 3 |
| 5 | graph algorithm: triangle, none, complex, self-loop | rust | src/graph.rs:119, :131, :142, :199 | Apache-2.0 | n/a | pure SCC tests on hand-built graphs |

Port candidates: none needed beyond a 3-file cycle (fp's rust fixture only has a 2-cycle):
add `core/src/{a,b,c}.rs` with `use crate::b;` / `use crate::c;` / `use crate::a;` and expect
`cycles()` to contain the 3-file SCC. Agrees today.
## golang-tools (go/packages)

Clone: third-party/golang-tools @ 31a69d9c (2026-12-04).
License: LICENSE, BSD-3-Clause (Google LLC), plus PATENTS (Go patent grant). Permissive: porting
fixture layouts into fp's tests is fine with attribution; keep the copyright notice if code is copied
verbatim. The fixtures are tiny inline maps, so re-writing them is easier than copying.

Tests/fixtures: go/packages/packages_test.go. Fixtures are inline `packagestest.Module{Files: map}`
or txtar trees (`writeTree`), run in both GOPATH and Modules modes; expected results are
`importGraph` text dumps (package -> package) or per-package file lists. Materialised copies are
in a local repro (`src/go/<case>`) (generator: gen/go-cases.sh). fp ran on
run/gotools-<case>. Package-level edges were translated to fp's file edges (an import names every
non-test, non-`ignore` file of the package).

| # | case | lang | source test file:line | license | fp result | notes (layout, expected edges, fp output) |
|---|------|------|------|------|------|------|
| 1 | Import graph: plain imports, std, `+build ignore` file, in-package and external tests, two `package main` files, dir name != package name | go | go/packages/packages_test.go:129 | BSD-3 | agree | module golang.org/fake; a,b,c(+c2 `// +build ignore`),subdir/d(+d_test,x_test),subdir/e/d.go,e(e.go,e2.go),f. Expected b->a, c->b, e->b, e->c, d_test(x)->d; std dropped; c2.go ignored. fp: b/b.go->a/a.go, c/c.go->b/b.go, e/e.go->b/b.go, e/e2.go->c/c.go, subdir/d/x_test.go->subdir/d/d.go; c2.go is not a target of c. |
| 2 | Test variants: external test `b_test` imports a, which imports b | go | packages_test.go:305 | BSD-3 | agree | a/a.go imports b; b/b.go, b/b_test.go (pkg b), b/bx_test.go (pkg b_test) imports a. fp: a->b, bx_test->a; tested_by(b.go)=b_test,bx_test. Go's recompiled "a [b.test]" variant is n/a for a file graph. |
| 3 | GOPATH vendor: import "b" picks the nearest `vendor/b` of the importer | go | packages_test.go:515 | BSD-3 | disagree (low) | GOPATH layout src/golang.org/fake/{a/a.go, a/vendor/b/b.go, c/c.go, c/vendor/b/b.go}, no go.mod. Expected a->a/vendor/b, a->c, a/vendor/b->c, c->c/vendor/b. fp: a->c, a/vendor/b->c only; `"b"` (no dot) is taken as std and dropped. GOPATH-era; low value. |
| 4 | Module vendor dir: `vendor/b.com/b` with modules.txt, `-mod=vendor` | go | packages_test.go:2696 | BSD-3 | agree (as library) | go.mod requires b.com/b; a imports b.com/b; vendor/b.com/b/b.go. go/packages resolves to the vendored file; fp: a lib=b.com/b, c->a. Library is fp's right classification for third-party code, but vendor/ files are still analysed as project files (fp's history miner already excludes **/vendor/**; the graph walker does not). |
| 5 | Vendor dir does not capture a full import path | go | packages_test.go:1205 | BSD-3 | agree | b/vendor/a/a.go and b imports golang.org/fake/a -> a/a.go, not the vendored copy. fp agrees (index keyed by full path). |
| 6 | Diamond | go | packages_test.go:921 | BSD-3 | agree | a->b,c; b->d; c->d. fp identical. |
| 7 | Import cycle between packages | go | packages_test.go:2584 | BSD-3 | agree | a<->b. fp cycle [a.go,b.go]. |
| 8 | Import cycle only through an in-package test | go | packages_test.go:2616 | BSD-3 | n/a | a/a_test.go (pkg a) imports b, b imports a. Go: "import cycle not allowed in test". fp: a_test->b, b->a, no cycle reported (test files are no package's target). Could be a finding; not a resolution bug. |
| 9 | ForTest: in-package and external tests of one package | go | packages_test.go:2651 | BSD-3 | agree | a/a.go, a/a_test.go (pkg a), a/x_test.go (pkg a_test). fp: tested_by(a.go)=[a_test.go,x_test.go], no edges. |
| 10 | cgo `import "C"` | go | packages_test.go:2804 (also goda alpha.test migration.go) | BSD-3 | agree | a/a_cgo.go imports "C"; b imports a. fp: b->a.go,a_cgo.go; "C" dropped as std. |
| 11 | Missing dependency outside any module (`this/package/doesnt/exist`) | go | packages_test.go:1949 | BSD-3 | n/a (deliberate) | Go: error. fp: first element has no dot -> std, dropped (documented heuristic in src/resolve/go.rs header). |
| 12 | Module path without a dot (`module m`, `import "m/a"`) | go | packages_test.go:3450 (TestIssue70394) | BSD-3 | agree for present pkg; disagree for missing | go.mod `module m`; b imports m/a -> a/a.go: fp agrees. Extra probe run/gotools-dotless-module: b also imports `m/missing`; fp reports unresolved=0 (treated as std) where the own-module rule says unresolved=1. Cause: resolve() checks "first element has no dot -> Std" before "under own module path -> Unresolved" (src/resolve/go.rs ~L103-118). |
| 13 | Embed and non-Go files of a package | go | packages_test.go:1205 | BSD-3 | agree | g/g.go with `//go:embed g2.txt`, f/f.go + f/f.s; k imports f,g. fp: k->f.go,g.go; txt/.s give no edge. |
| 14 | `testdata/` dir is not part of any package (UnexpectedDirectoryLayout) | go | packages_test.go:1920 | BSD-3 | n/a (re-classified: explicit testdata imports are legal Go; the test only asserts a GOPATH load error; testdata-as-tests is fp's written rule) - original worker note: | Go ignores dirs named testdata and dirs starting with `_` or `.`. Probe run/gotools-testdata-dir: a/testdata/a.go imports b; b/testdata/fake.go; c imports golang.org/gopatha/b/testdata; _scratch/s.go imports b. Expected: no package for b/testdata (c's import unresolved), testdata and _scratch files not code. fp: c/c.go->b/testdata/fake.go (an edge Go would refuse); a/testdata/a.go is a test (testcode.rs counts any testdata dir) so b.go is tested_by a/testdata/a.go; _scratch/s.go analysed as code with an edge to b.go. |
| 15 | Replace directives to local sub-modules | go | packages_test.go:3734 (TestExportDataModeReportsGoListFailure tree) | BSD-3 | agree | go.mod example.com/a requires+replaces b=>./b, c=>./c; b/go.mod, c/go.mod. fp: a.go->b/b.go, b/b.go->c/c.go (works because each replacement's go.mod declares the required path; fp does not read `replace`). |
| 16 | Major-version module (`/v2`) with replace (packagestest groups/two) | go | internal/packagestest/testdata/groups/two | BSD-3 | agree | primary requires example.com/extra/v2 => ./extra/v2; main imports example.com/extra/v2/geez. fp: main.go->extra/v2/geez/help.go. |
| 17 | Nested module excluded from its parent | go | (Go module rule; packagestest Modules exporter) | BSD-3 | agree | outer go.mod, inner/go.mod (example.com/inner). x imports example.com/outer/inner/y -> fp unresolved=1 (correct: not a package of outer). z imports example.com/inner/y -> fp edge (Go would need require+replace or go.work; fp over-approximates within one repo, fine). |
| 18 | go.work workspace | go | (Go workspace rule; GOWORK env in several tests) | BSD-3 | agree | go.work uses ./app ./lib; app imports example.com/lib/util. fp: app/main.go->lib/util/u.go. |
| 19 | GOOS/GOARCH filename suffix and `//go:build linux` | go | packages_test.go (TestConfigFlags:636 uses build tags) | BSD-3 | n/a (platform-agnostic) | p/p.go, p_windows.go, p_linux.go (`//go:build linux`). go/packages on linux: p.go, p_linux.go. fp: q->all of p's files. fp builds one graph across platforms; not documented in src/resolve/go.rs but reasonable. Worth a sentence in the module doc. |
| 20 | `//go:build ignore && linux` (never-built file, compound constraint) | go | probe derived from case 1 | BSD-3 | disagree (low) | run/gotools-build-ignore-combo: p/never.go `//go:build ignore && linux`. fp treats it as a target of p (build_ignored only matches the exact expr `ignore`, src/imports/go.rs:58). Expected: excluded like plain `ignore`. Same for `//go:build ignore,linux`-style `+build` lines (fp splits on whitespace only). |
| 21 | Importing a `package main` | go | packages_test.go:2464 | BSD-3 | n/a | a imports b (package main). Go: error. fp: edge a->b. Error reporting is not fp's job. |
| 22 | Overlays, export data, driver, sizes, types, JSON, load modes | go | packages_test.go:635-3500 | BSD-3 | n/a | Loader/type-checker features with no file-graph counterpart. |

Port candidates (golang-tools):
- **testdata and `_`/`.` dirs (case 14, disagree).** Fixture tests/fixtures/go: add `internal/store/testdata/fixture.go` (package fixture), `_attic/old.go` importing example.com/fx/api, and a file importing `example.com/fx/internal/store/testdata`. Expected: no edge into testdata (import unresolved), `_attic/old.go` not analysed (or analysed with no package), store.go not tested_by testdata/fixture.go.
- **Missing package under a dotless module path (case 12, disagree).** New fixture go_dotless: go.mod `module m`; a/a.go; b/b.go imports `m/a` and `m/missing`. Expected: edge b/b.go -> a/a.go, b.unresolved == 1, libraries empty.
- **Compound ignore constraint (case 20, disagree).** Add to tests/fixtures/go/api: `never.go` with `//go:build ignore && linux`. Expected: main.go has no edge to api/never.go. Unit test in src/imports/go.rs: build_ignored(`//go:build ignore && linux`) == true, `//go:build !ignore` == false.
- **GOPATH vendor (case 3, disagree, low).** Only if GOPATH code matters; fixture as in case 3, expected a->a/vendor/b/b.go, c->c/vendor/b/b.go.
- **Uncovered features worth pinning (agree today):** replace to local sub-modules (15), /v2 module (16), nested module exclusion (17: unresolved for outer/inner/y), go.work (18), cgo "C" (10), in-package vs external test links (2, 9), module vendor dir gives a library (4).
## loov-goda

Clone: third-party/loov-goda @ b7bc747 (2026-11-09).
License: LICENSE, MIT (Egon Elbre, 2018). Permissive; the fixtures can be copied with the notice.

Tests/fixtures: internal/testdata/{alpha.test,beta.test,reflect.test} (real modules on disk);
golden outputs internal/graph/testdata/edges.golden (and dot/mermaid/tgf/graphml/digraph of the same
graph), internal/cut/testdata/cut.golden (in-degree, cut sizes), internal/tree/testdata/tree.golden.
Tests: internal/graph/golden_test.go:19, internal/cut/golden_test.go:18, internal/tree/golden_test.go:18.
Other tests (pkgset expression language, stat, weight/nm, memory) are n/a.

| # | case | lang | source test file:line | license | fp result | notes (layout, expected edges, fp output) |
|---|------|------|------|------|------|------|
| 1 | alpha.test package graph (9 edges, nested packages, `package main` commands, cgo, third-party require) | go | internal/graph/golden_test.go:19 + testdata/edges.golden | MIT | agree | module alpha.test requires github.com/loov/plot. Expected: cmd/client->rpc,service; cmd/server->database,service; database/migration->database; rpc->rpc/rpcconn; service->database,rpc; tool/migrate->database/migration. fp (run/goda-alpha): exactly these 9 file edges; service.go libs=github.com/loov/plot; migration.go's `import "C"` dropped. |
| 2 | alpha.test in-degree (cut.golden InDegree column) | go | internal/cut/golden_test.go:18 + testdata/cut.golden | MIT | agree | database 3, rpc 2, service 2, database/migration 1, rpc/rpcconn 1, commands 0. Matches fp afferent (one file per package). Cut sizes (lines removed with a package) n/a. |
| 3 | alpha.test dependency tree (tree.golden) | go | internal/tree/golden_test.go:18 + testdata/tree.golden | MIT | agree (derived) | Tree is the transitive closure of case 1; fp reach from cmd/client over 2 hops = rpc, service, rpcconn, database (tree lines 2-5). |
| 4 | beta.test: packages with only external tests (`package a_test`, no imports) | go | internal/testdata/beta.test (used by pkgset `test` selection) | MIT | agree | a/a.go + a/a_test.go (pkg a_test), b/b.go + b/b_test.go. fp: no edges; tested_by(a.go)=a_test.go, tested_by(b.go)=b_test.go (Go tests link by directory). |
| 5 | reflect.test: blank import and named import from a command | go | internal/testdata/reflect.test (weight tests) | MIT | agree | cmd/main.go imports `_ "reflect.test/clean"` and `reflect.test/dirty`. fp: cmd/main.go->clean/clean.go, dirty/dirty.go. |
| 6 | pkgset expressions, weight/nm binary sizes, stat token counts | go | internal/pkgset/set_test.go:12, internal/weight, internal/stat | MIT | n/a | Query language and binary analysis. |

Port candidates (goda): no disagreements. alpha.test is a good ready-made second Go fixture
(8 packages, two commands, a third-party require, cgo) with an independent golden edge list; port
it verbatim as tests/fixtures/go_alpha with the 9 edges of case 1 and afferent counts of case 2.
## guppy-rs-guppy: determinator (ground truth for cargo test selection)

Clone: third-party/guppy-rs-guppy @ 0cbe52c (2026-11-16).
License: LICENSE-MIT + LICENSE-APACHE, `MIT OR Apache-2.0` (tools/determinator/Cargo.toml:9; SPDX
headers in the tests). Permissive.

Tests: tools/determinator/tests/determinator_tests.rs (integration), plus unit tests in
src/rules.rs:612 (rule parsing) and src/paths0.rs:163 (NUL-separated path lists), both n/a.
Fixtures are **cargo-metadata JSON, not source trees**: fixtures/guppy/metadata_guppy_{78cb7e8,
869476c,c9b4f76}.json (old/new snapshots of guppy's own workspace), fixtures/guppy/path-rules.toml,
fixtures/guppy/package-rules.toml, fixtures/determinator-paths/{guppy-linux.json,git-diff.out}.
Default rules: tools/determinator/default-rules.toml. fp was not run (no source tree).

Model being tested (determinator.rs `compute`, ~L205): each changed path is matched against path
rules in order (custom first, then default unless `use-default-rules = false`); a rule marks
packages changed (list or "all") and then `skip` (stop for this path, default), `skip-rules`
(skip remaining rules, still do ancestor matching) or `fallthrough`. Unmatched paths are assigned
to the workspace package whose directory is the nearest ancestor; a path matching no rule and no
package rebuilds everything. The affected set is the reverse-dependency closure of changed
packages, where **dev-dependency edges are followed one hop only** (a dev-dep change affects the
package's tests but not the package's own dependents); package rules (`on-affected` ->
`mark-changed`) are applied to the closure; changes in a dependency that alter a package's
simulated Cargo build (versions, features) mark it changed ("summary changed").

Workspace (metadata_guppy_c9b4f76.json; package, dir, workspace deps):
```
cargo-compare    internal-tools/cargo-compare   -> guppy, guppy-cmdlib
cargo-guppy      cargo-guppy                    -> guppy, guppy-cmdlib
fixture-manager  internal-tools/fixture-manager -> fixtures, guppy, guppy-cmdlib, proptest-ext
fixtures         fixtures                       -> guppy
guppy            guppy                          -> fixtures (dev), guppy-summaries (optional), target-spec
guppy-benchmarks internal-tools/benchmarks      -> guppy, proptest-ext
guppy-cmdlib     guppy-cmdlib                   -> guppy
guppy-summaries  guppy-summaries                -> (none)
proptest-ext     internal-tools/proptest-ext    -> (none)
target-spec      target-spec                    -> (none)
```
guppy-linux.json adds determinator (tools/determinator -> guppy; fixtures dev) and hakari
(tools/hakari -> guppy; fixtures dev); fixture-manager also -> hakari.

| # | case | source file:line | changed paths | rules | expected packages | notes |
|---|------|------|------|------|------|------|
| G1 | No changes | determinator_tests.rs:55 | (none) | path-rules.toml + defaults | changed {} ; affected {} | baseline |
| G2 | README ignored by default rules | determinator_tests.rs:24 | README.md | defaults only | changed {} ; affected {} | default rule `**/README*` -> mark-changed [] |
| G3 | rust-toolchain rebuilds everything | determinator_tests.rs:35 | README.md, rust-toolchain | defaults only | changed = affected = whole workspace | default rule: rust-toolchain, Cargo.toml (root), **/.cargo/config(.toml) -> "all" |
| G4 | File inside a package, no rule matches | determinator_tests.rs:69 | fixtures/src/details.rs | path-rules.toml + defaults | changed {fixtures}; affected {fixtures, guppy, fixture-manager} | guppy via its dev-dep on fixtures, but NOT guppy's dependents (cargo-guppy, guppy-cmdlib, ...): dev edges are one hop |
| G5 | README/README.tpl ignored by custom rule | determinator_tests.rs:90 | + guppy/README.md, cargo-guppy/README.tpl | path-rules.toml rule 0 (`**/README.md`,`**/README.tpl` -> [], skip) | unchanged from G4 | |
| G6 | Cargo.lock and .gitignore ignored by default | determinator_tests.rs:98 | + .gitignore, Cargo.lock | defaults | unchanged from G4 | Cargo.lock -> [] (default rule 3) |
| G7 | Rule globs anchored at root | determinator_tests.rs:106 | + foo/CODE_OF_CONDUCT.md | custom `CODE_OF_CONDUCT.md` does not match in a subdir; default `**/CODE_OF_CONDUCT*` -> [] | unchanged from G4 | |
| G8 | fallthrough | determinator_tests.rs:116 | + CONTRIBUTING.md | custom rule 1 marks cargo-guppy, fallthrough; default `**/CONTRIBUTING*` -> [] | changed {cargo-guppy, fixtures}; affected G4 + {cargo-guppy} | |
| G9 | fallthrough into a second rule | determinator_tests.rs:131 | + CODE_OF_CONDUCT.md | rule 1 (cargo-guppy, fallthrough) then rule 2 (guppy) | changed {cargo-guppy, fixtures, guppy}; affected changed + {guppy-cmdlib, guppy-benchmarks, cargo-compare, fixture-manager} | changing guppy's own source affects all its normal dependents transitively |
| G10 | skip-rules | determinator_tests.rs:157 | + internal-tools/benchmarks/foo | `**/foo` -> cargo-compare, skip-rules (the later `**/foo` -> target-spec never applies); path then ancestor-matched to guppy-benchmarks | changed {cargo-guppy, fixtures, guppy, guppy-benchmarks, cargo-compare}; affected changed + {guppy-cmdlib, fixture-manager} | target-spec must NOT be changed |
| G11 | Defaults off: Cargo.lock rebuilds everything | determinator_tests.rs:205 | Cargo.lock | package-rules.toml (`use-default-rules = false`) | changed = affected = whole workspace | an unmatched path outside every package -> all |
| G12 | File in a leaf binary package | determinator_tests.rs:221 | cargo-guppy/foo.rs | package-rules.toml | changed {cargo-guppy}; affected {cargo-guppy} | nobody depends on cargo-guppy |
| G13 | package-rule on-affected | determinator_tests.rs:247 | + fixtures/src/main.rs | package-rules.toml: on-affected [fixtures] -> mark guppy-cmdlib | changed {cargo-guppy, fixtures}; affected changed + {guppy, guppy-cmdlib, cargo-compare, fixture-manager} | guppy via dev edge (one hop, so guppy-benchmarks NOT affected); guppy-cmdlib via package rule, then its dependents cargo-compare, fixture-manager |
| G14 | path rule -> package rule "all" | determinator_tests.rs:293 | foo/fake-trigger | package-rules.toml: `**/fake-trigger` -> proptest-ext; on-affected guppy-benchmarks -> "all" | changed {proptest-ext}; affected = whole workspace | proptest-ext -> guppy-benchmarks (normal dep) -> rule fires |
| G15 | Dependency version change (no paths) | determinator_tests.rs:319 | (none); old 78cb7e8 -> new 869476c bumps `toml` | path-rules.toml | summary-changed = affected = {cargo-guppy, fixture-manager, guppy, guppy-summaries, cargo-compare, target-spec} | target-spec uses toml only as a dev-dep and is still changed; fixtures, guppy-cmdlib, guppy-benchmarks are NOT, because they don't enable guppy's `summaries` feature. Needs Cargo.lock + feature resolution; out of reach for a file-graph model |
| G16 | features-only package widens the build | determinator_tests.rs:358 | (none), as G15 + set_features_only([fixture-manager], default) | path-rules.toml | G15 + {fixtures, guppy-cmdlib, guppy-benchmarks} | feature unification; out of scope for fp |
| G17 | Rule-match classification per path | determinator_tests.rs:390 | Cargo.toml, README.md, foo/README.tpl, CONTRIBUTING.md, CODE_OF_CONDUCT.md, guppy/src/foo, guppy/src/lib.rs, internal-tools/proptest-ext/src/lib.rs, Cargo.lock | path-rules.toml + defaults | Cargo.toml: matched-all; README.md, foo/README.tpl: custom 0; CONTRIBUTING.md: default 4; CODE_OF_CONDUCT.md: custom 2 (last of the fallthrough chain); guppy/src/*, proptest-ext/src/lib.rs: ancestor (package dir); Cargo.lock: default 3 | path -> package ownership table |
| G18 | A real commit's diff | determinator_tests.rs:439 + fixtures/determinator-paths/git-diff.out, guppy-linux.json | Cargo.lock, cargo-guppy/Cargo.toml, guppy/CHANGELOG.md, guppy/Cargo.toml, guppy/src/graph/cargo/cargo_api.rs, target-spec/{CHANGELOG.md,Cargo.toml}, tools/determinator/{CHANGELOG.md,Cargo.toml,src/determinator.rs}, tools/hakari/{CHANGELOG.md,Cargo.toml} | defaults only | changed {cargo-guppy, determinator, guppy, target-spec, hakari}; affected changed + {fixture-manager, cargo-compare, fixtures, guppy-cmdlib, guppy-benchmarks} | NOT affected: guppy-summaries, proptest-ext. A member's Cargo.toml and CHANGELOG count as that package (ancestor match). Also run with backslashes on Windows (L451) |
| G19 | Rule file parsing, NUL path lists | src/rules.rs:612, src/paths0.rs:163 | - | - | - | n/a |

Port candidates (for fp's cargo test-selection model):
- **G4/G13 dev-dependency one-hop rule** is the most valuable: build a source fixture with crates
  `lib` (normal dep of `app`), `fixtures` (dev-dep of `lib`, normal dep on `lib`), `tool` (normal dep
  on `fixtures`). Changing fixtures/src/x.rs must select tests of {fixtures, lib, tool} but not app.
- **G9/G18 transitive normal reverse deps**: change guppy-like core crate -> all normal dependents
  at any distance; leaf crates (proptest-ext, guppy-summaries) untouched.
- **G17/G18 path ownership**: a member's Cargo.toml, CHANGELOG.md and any non-.rs file under its
  directory belong to it; root Cargo.toml / rust-toolchain / .cargo/config mean "everything";
  Cargo.lock alone means nothing (defaults) unless a dependency's version actually changed (G15).
- **G11 unowned path**: a changed path outside every package and matched by no rule -> everything
  (a conservative choice fp should state explicitly either way).
- G15/G16 (feature unification) and the custom rule machinery (G5-G10, G14) are policy, not graph;
  record them as out of scope unless fp grows a rules file.
