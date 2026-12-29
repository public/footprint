# 34. Dead code: mark and sweep from roots

*2026-12-25. fp-78w.4. Python, TypeScript (including JavaScript), Rust and Go (TypeScript and Go added in fp-78w.16). Measured only: no finding, no advice.*

## Library or application (written before the rule was run on any of the pairs)

Per language, first the line that fits:

1. `[dead] kind = "library" | "application"` in footprint.toml.
2. **Application** when the project has an entry point: Python: a `__main__.py`, a module (not a test)
   with an `if __name__ == "__main__":` block, or a `[project.scripts]` / `console_scripts` entry in
   `pyproject.toml`, `setup.py` or `setup.cfg`. Rust: no `src/lib.rs` (only `src/main.rs` and
   `src/bin/`). TypeScript: no root `package.json` with `main`, `exports`, `types` or `bin`. Go:
   `package main`.
3. **Library** when it has none and offers an API: Python: a package-root `__init__.py` with
   `__all__`, or packaging metadata (`[project]` or `[tool.poetry]` in `pyproject.toml`, a
   `setup.py` or `setup.cfg`) at the root. Rust: a `src/lib.rs` (a crate with both a lib and a bin is
   a library for the files its `lib.rs` reaches, and an application for the files only `main.rs`
   reaches). TypeScript: a root `package.json` with `main`, `exports`, `types` or `bin`. Go: a
   file whose package is not `main` (an `internal/` package is a library too, though its exported
   names are not API).
4. Otherwise **application**.

Having an `__init__.py` is not a reason by itself.

What is the API of a library: Python: the names of `__all__` in the package root `__init__.py` when
it has one (then no other name is API, whatever its spelling: the module paths inside are
internal), else every top-level name without a leading underscore; and the public methods and
properties of an exported class. Rust: `pub` items of a module that is public all the way from
`lib.rs` (`pub mod`), and of a private module only when a `pub use` names them; where that can't be
told, the item is API. TypeScript: what the entry files named by the root `package.json`'s `main`,
`exports`, `types` and `bin` export (every string under those keys, at any depth of `exports`,
resolved from the package root; a wildcard `export * from` in an entry file follows the relative
module and brings its exports into the API), and the public methods of exported classes there; a default
export of a file a framework loads by path is not API by itself: list its file or path in `[dead]
roots` of `footprint.toml`. Go: the capitalised names of a package that is not `main` and whose
path has no `internal` directory component. In an application nothing is API, but `__all__` is
still read as a statement of what is meant to be used.

## What is measured

Python, TypeScript (including JavaScript), Rust and Go files; a language fp does not read has no
file entry. Per file: `dead_definitions` (functions, methods, classes/structs/enums/traits,
interfaces and type aliases, constants, macros that no root
reaches; a dead definition inside a dead one counts once, as the outer one; **high and medium only**:
a low item, whose name a string also spells, is listed in `dead` and `fp show`, marked low, and counted
in `dead_low` alone, since in the reviewer's draw 1 of 14 low items was really dead), `dead_density` (the
high and medium definitions' code lines over the file's code lines), `dead_high`, `dead_medium`, `dead_low`
and `test_only_definitions`; a per-file list `dead` (name, line, end_line, kind, confidence). Overall
sums the same over code files, and `dead_density` there is the dead code lines over the code lines of the files measured (tests left out). Measured only: no finding, no advice.

Mark and sweep: roots are marked, what they use is marked, and so on; two dead functions that call
each other are both dead. Roots: the API of a library (above), entry points (`main`, Python's main
guard), decorators and attributes that register something (`property`, `staticmethod`, `dataclass`,
`derive`, `inline`, `cfg`, `allow` do not; `no_mangle`, `export_name`, `used` and any other do),
build scripts, benches and examples, `[dead] roots` of footprint.toml, test code, and the names in
Python's `__all__`, the entry points the packaging files name (`[project.scripts]`, `[project.gui-scripts]`, `[project.entry-points.*]`, poetry's scripts and plugins, setup.cfg's `entry_points`, setup.py's `entry_points=` argument: its strings that read `name = module:attr`, also those of a name assigned elsewhere in the file, but not an argument passed through `**kwargs` or built by a helper function (an accepted gap: such an entry point is not a root); the names after the colon, by name), a module's own `__getattr__`/`__dir__`, and the module-level names (constants and variables, not functions or classes) of a Python file that nothing imports and that has no main guard (a tool outside reads them: Sphinx's `conf.py`, a PyInstaller hook, a server's configuration). Python classes with a `TestCase` or `IsolatedAsyncioTestCase` base (or a base that is one in the project) are test code. A Rust `pub use module::*` in the public API makes the `pub` items of that module API, through further globs of such modules (a plain `use module::*` or a glob in a module the crate does not export does not). TypeScript decorated classes and methods, and methods written with `override`, are roots (a decorator registers something; an override may be called through the base's type); names used in JSX and in type positions are uses, and a value import is a use of the imported name while `import type` is not a use by itself. Go `main` and `init` functions are roots, and test functions (`Test*`, `Benchmark*`, `Example*`, `Fuzz*` in `_test.go` files) are roots with the rest of the test code. Scripts without an extension whose first line is a Python shebang are read for
what they use (entry points); they are not measured and have no file entry. Dunder methods, a trait
implementation's methods and a class with a base from outside are reached when their type is.
The methods of the project bases of such a class (a mixin) are reached too, at any depth and all
of them, since the outside base may call any: this errs towards "not dead". Bases are found by
name, as everything here; a dotted base is resolved through the file's imports to a project
module or package that defines the class, and any base that is not a class the project defines
counts as outside (for example Exception, Enum, ABC, Protocol, NamedTuple, dict or Generic;
object does not). A base written as a call (`make_base()`) isn't read.

Links are **by name**, not resolved to the definition: a bare call reaches functions, classes and
constants of that name anywhere (not methods); `x.f` reaches methods and, in Python, any of that
name; `a::f` and a name inside a macro reach any. In TypeScript an aliased import is followed, a
namespace import's `ns.member` is a use of `member`, and a default import is followed through a
relative module to the default export's declared name (else by its local name). In Go a use
`pkg.Name` where `pkg` is an imported package's name (its alias, else the last segment of its
import path) is a bare use of `Name`, while `x.Name` is a member use reaching methods; a method is
grouped with its receiver's type name. Every approximation errs toward "not dead".
Confidence: *low* when the name is also a whole string somewhere (it may be reached by name at run
time); *medium* when the name is public in an application, or is any public TypeScript or Go
definition (both languages match interfaces by shape, so a public method nothing calls can still
satisfy an outside interface such as Go's `String()` or `ServeHTTP`), or is used in live code but
only in a form that doesn't reach this definition (a bare call of a method's name); *high*
otherwise: private or unexported and its name found nowhere live (a TypeScript definition not
exported, a `private` or `#member`, or a Go name starting lower case). Format strings (`{WIDTH}`, `{x:w$}`), the strings and arguments of
attributes (`serde(default = "f")`, `#[error("{}", f(.0))]`) and macro tokens count as uses.
`test_only_definitions` is the definitions that only tests reach, found by a second sweep without
test roots.

## Known limits

- A name read in a class body (`name = cached_property(_get_stem)`, `alias = _plain`, a decorator
  argument, an item of a list or dict) may be a method, so a read of `size` there keeps every
  method called `size` of every class alive, since fp links by name. Names that are written
  (`size = 3`, `size: int = 3`, `a, size = 1, 2`, `for size in ...`, a keyword
  `field(size=1)`, `del size`, `del (a, size)`) are no use; `size += 1` reads. A default value, an
  annotation or a return annotation of a method, and the bases and keywords of a nested class, run
  when the class body does, so they are reads there; those of a function inside a method are not.
  Names that only look like reads also keep a method of that name alive, which errs towards "not
  dead": a lambda's parameter used in its body, a comprehension's variable, a name captured by a
  `match` pattern.
- The name-based link: a method named like a live one elsewhere is not reported as dead because of
  that name; when a definition is reported although its name is used in live code, it is *medium*.
  Aliases (`import x as y`, `use a::X as Y`) are followed; exact import resolution is not done (a
  follow-up).
- A trait with an implementation for a live type is not reported even if nothing else uses the trait
  (rustc reports it).
- A name used only in a file fp doesn't read (a shell script, a template, a config) makes the definition
  look dead; Python entry points named in the packaging files are roots (by the name after the colon, wherever defined), and scripts with a Python shebang are read.
- `allow(dead_code)` items are reported, flagged `allowed`: rustc stays silent on them.
- Rust `pub` items of a library reached through a `pub use module::*` are API when the module is found by its name (the last segment of the path; an equal name elsewhere also counts). The items of modules below it are not, unless a glob names them too.
- A Rust `pub use super::*;` (a glob of `self`, `super` or `crate`) is not followed; `pub(crate) use` makes nothing API.
- The rule for files nothing imports compares by module name: a file counts as imported when any import names its last name (`import conf`, `from docs import conf`, `from a.conf import x`), so an unrelated module of the same name hides it; that errs toward reporting (its constants are then not roots). The constants of a module that nobody imports and that is entirely dead are missed (they are roots). The rule is about module-level names; in a library, public functions and classes of such a file are API by the library rule like any public name (they are reported only in an application or when private).
- A Python file that looks names up at run time (`getattr(x, name)`, `setattr`/`hasattr`/`delattr` with a second argument that is not a string literal, `globals()`/`vars()`/`locals()` subscripted or `.get` with such a key) counts every identifier word of its strings (docstrings left out) as a string name, so a definition named like one of them is *low* instead of medium or high (it is still reported; the confidence says it may be reached by name), and in such a file ordinary words (`get`, `name`, a one-letter `A`) in strings make low of what would be medium. An f-string with a field is not a literal.
- TypeScript's default-import resolution follows relative modules only (with extension and `index`
  fallbacks); a bare package name, a tsconfig path alias or a re-export chain is not followed, so a
  default export imported under another name through one of those can be reported. Package entry
  files are matched to measured files by the exact path written in package.json: a built or
  generated path such as `dist/index.js` matches no measured source file, so its source is not an
  entry file unless package.json or `[dead] roots` names it. TypeScript
  path aliases are likewise not resolved for dead code; the TSX grammar is used for `.tsx`/`.jsx`
  and JSX in a `.ts` file is a parse error. Decorators on classes and methods, and `override`, are
  roots; other decorator-like registration is not seen. A type-only import is not a use by itself;
  a value import is. A function or method declared in a `.d.ts` file is a signature and counted as
  a definition, so ambient declarations can be reported.
- Go package names are taken from an import's alias or the last segment of its path; a version
  suffix (`/v2`) or a path whose package name differs can make `pkg.Name` a member use, hiding a
  package function from the sweep. Exported names of `package main` and of paths with an `internal`
  directory component are not API. Interfaces are matched by shape only through the confidence cap:
  a public method nothing calls is reported at most *medium*, never *high*. Go build tags other
  than the test naming conventions are not read for dead code.
- Scope: definitions are functions, methods, classes, interfaces and type aliases, and top-level
  constants/variables written as a statement directly in the module (Python), `const`/`static`
  items (Rust), top-level `const`/`var` items (Go), and top-level declarations in TypeScript. Not
  definitions: local variables and parameters, attributes (`self.probe`, class attributes such as
  `protocol_version`), a module-level variable set inside a loop or `if`, enum variants and struct
  fields.
- Dead code inside a script without an extension is not reported (it is read for what it uses, not
  measured): `scripts/repeats/sample` had one such constant (removed in this branch).

## Results on our repositories (each item checked by hand with `git grep`)

| repository | fp: dead items | by hand |
|---|---|---|
| footprint (05604765) | 0 | the two Python items of the first run (`mh.py`) were false: used by extensionless scripts, now read; the Rust side: rustc's `dead_code` and fp agree (below) |
| microforge (58babe45) | 0 | the first run had 1 false item (`type Data = Bytes;` in a trait impl, an associated type), fixed |
| wicket (426398de) | 1 medium | `experiments/hibernate/mock_llm.py: has_tool_result`: one `git grep` hit, its definition: really dead. A first false item (`sql_message`, used in `#[error("{}", sql_message(.0))]`) is fixed |

A later wicket (807959fd) gives 60 high-confidence dead items on main's build, all of them the
`const STEP` of the migration files, which `crates/wicket-store/build.rs` generates a table from
and uses (`m{file}::STEP`): a use fp's by-name sweep does not see (found reading the change
measures, note 36). The 1 medium above is from before it.

The rule that closes it (fp-92vy): the string literals of a crate's build script count as uses
(high, not test-only) of the names they write as code. The crate is the package of the nearest
`Cargo.toml`; its script is the file `build = "path"` names, none with `build = false`, else
`build.rs` beside the `Cargo.toml`. Normal, byte, raw (`r".."`, `r#".."#`) and raw byte strings are read; a `\` at the end of a line joins the next line as Rust does. A literal gives: every segment of a `::` path (a segment next
to a `{..}` placeholder is no name), a name followed by ` {` or `{{`, and `NAME(` or `NAME!(`.
Other words in the literals stay as they are. Comments and files read with `include_str!` give
nothing. Nothing crosses crates. On wicket 807959fd: 61 dead items become 1 (the 60 `STEP`
consts go; with `[dead] kind = "application"` 72 become 12, only the `STEP` items differ);
footprint and microforge give the same lists as before.
Known limits: a script split over files (`mod` of its own) reads only the file named as the
script; `build = [...]` lists are not read; names built from pieces (`format!("m{}", n)` is
no name); a `build.rs` fp does not measure (excluded or outside the tree) gives no uses, so
what it generates is dead as before (so `fp crates/x/src` finds the script of `crates/x` only if `build.rs` is in what is measured; the manifests are looked for from the file up to the root of the repository the file is in (of the first path measured, or else the file's own, so two repositories in one run give what each gives alone), wherever fp is started; a `build.rs` with no `Cargo.toml` above it is no script, as Cargo would not run it); a change that only turns a build key in `Cargo.toml` (`build = false`) does not show in `dead.orphaned` of fp review, because a manifest is not a measured file; `NAME(` in a prose literal keeps that name alive (accepted).

Against vulture 2.16 (`--min-confidence 60`, run by the operator on main of each repository, scripts
without `.py` included), among functions, methods, classes and constants of the files fp measures
the two tools agree: the one item `has_tool_result`. What vulture adds is out of scope here: local
variables and parameters, attributes of foreign modules (`sys.dont_write_bytecode`), class attributes of
classes with an outside base (`protocol_version`), `self.probe` written and never read, and a
module variable set in a loop (`peek_ids.py: return_`). Test classes and members of classes
with an outside base (`do_GET`, `log_message`, ...) are roots, as vulture's list shows.

That the measure can find something: an unused private function planted in `crates/wicket-store/src/lib.rs`
(high) and an unused function in `mock_llm.py` (medium) of a scratch checkout of wicket were found, with
the real item.

rustc's `dead_code` (cargo check) against fp on footprint itself with 8 planted items in `src/main.rs`
(an unused const, struct, enum, function; two functions calling each other; an unused method of a live
type; an unused trait with an impl; a live const used only in a format string; an `#[allow(dead_code)]`
function): rustc warns on 8 items; fp reports 7 of them (high) and the allowed function (flagged
`allowed`); the trait with an impl is the one rustc finds that fp does not (known limit above). The
live const used in `format!("{PLANT_LIVE}")` and the live method are reported by neither. On footprint's own code
both report nothing.

## TypeScript and Go (fp-78w.16)

The same mark and sweep reads TypeScript (JavaScript reads as TypeScript) and Go. The tests
(`tests/g1/dead.rs`) cover in both languages: two dead functions calling each other; a method and
a function of one name; public API and an entry point; an override; dynamic access through a
string; test-only reach; and a public method that may satisfy an outside interface by shape. They
also cover TypeScript decorators, JSX and type-position uses, type-only against value imports,
default exports and roots, and Go `init`/`main`, `internal/`, `package main`, and top-level
constants. TypeScript and Go public definitions are at most *medium* (never *high*), and their
unexported/private definitions are *high* unless used.

Knip reports unused exports, files, dependencies and (with its option) class members; fp reports
definitions not reached from roots. On our TypeScript fixtures (`tests/fixtures/typescript`,
`tests/fixtures/ts_cases`) knip was not run in the box; the expected disagreements from its rules are:

- `tests/fixtures/typescript` has no root `package.json` entry (`main`, `exports`, `types` or
  `bin`), so fp measures it as an application and reports `src/c.ts: c` and `src/legacy.ts: h` at
  *medium*; knip reports the two unimported files rather than their export definitions. Both see
  the same unused code, in different item shapes (knip file/export, fp definition).
- fp links uses by name across files and errs toward "not dead", so an export whose name appears
  in live code elsewhere is not reported; knip resolves symbols and can report it. fp also reports
  unexported dead functions and private methods, which knip does not list (its scope is exports).
- fp follows a default import only through a relative module to the file's declared default
  export; knip follows package exports, workspace paths and tsconfig paths. A default export
  imported under another name through a bare package path can be reported by fp and not by knip.
- fp caps public TypeScript definitions at *medium* for interfaces matched by shape, and reports
  dead class methods; knip reports unused class members only when asked.
- knip reports unused files and dependencies; fp has no such items and no finding for them.

## The published pairs (clean-vs-messy 2026-12-17, `scripts/clean-messy/check`, by name against `ground-truth.json`)

| pair | items in messy | found of the 10 | extra items | confidence | items in clean |
|---|---|---|---|---|---|
| small | 10 | 10 of 10 | 0 | 10 high | 0 |
| large | 10 | 10 of 10 | 0 | 9 high, 1 medium (`TaxTable._add`) | 0 |

`TaxTable._add` is *medium* in the large messy variant: another live function in `reports.py` calls a bare
`_add(...)`, a name that cannot reach a method, and by the confidence rule a definition whose name is used in
live code is medium. It is dead by hand (the call is to a different function). `LoyaltyBook.policy` (large)
is a public property of `LoyaltyBook`, which is in the root `__all__`; the large variants are libraries (no
entry point, `__all__` at the root), so it is API and a root, not reported; it is not in the ground truth. With
`kind = "application"` its class is still a root (the root `__all__`'s names are roots in both kinds) and its
property is not (an application has no API).

## How much of this is "not looked at"

Definitions checked (Python and Rust, non-test, nested definitions and methods included): footprint 170
Python and 1,938 Rust; microforge 50 and 3,017; wicket 364 and 16,694. In a Rust library every `pub` item
of the crates a `lib.rs` exposes is a root, so a 0 is partly "not looked at". Run once with `[dead] kind =
"application"` (nothing is API), which shows how many items are alive only because they are API:

| repository | default | `kind = "application"` | alive only because API (would be dead without the API rule) |
|---|---|---|---|
| footprint | 0 | 2 medium | 2 |
| microforge | 0 | 0 | 0 |
| wicket | 1 medium | 18 medium (17 more) | 17 |

Of 10 drawn at random per repository (Python `random.seed(78)` over the application-mode list in file order;
footprint has 2, microforge 0, wicket 19 when drawn, 18 after the last fixes): footprint 2 of 2 are really unused (`calibration_as_of`: its
definition is the only hit of `git grep -w`; `split_piped`: only its definition and a `pub use`),
wicket 10 of 10 (`DEFAULT_RESET`, `RELAY_CERT_TTL_SECS`, `REFUSED_FOR`, `claude_model`, `PROBE_EVERY`,
`default_child_model`, `config_name`, `store_prefix`, `DOWN_FOR`, `mcp_adapter_json`): each has no use in
code anywhere in the repository (its definition, comments and docs only). The measure is therefore
not "0 because nothing is looked at" for wicket's public API, but the default counts them as roots: an API
item nobody uses is outside this measure by design (the default stays; the application-mode number is the
other reading). On the pairs, application mode counts the libraries' whole API: small clean 17,
small messy 29, large clean 402, large messy 406 (not a comparison the pairs were made for).

## Precision outside our repositories

Four public projects chosen before any run, none used to tune anything here (httpx was among the sources of
the idiom tables of fp-78w.10, which has nothing to do with dead code). Each is a shallow `git clone` of the
default branch into its own directory, parsed only, nothing built or run. Lines are code plus comments of
the `.py`/`.rs` files.

| project | language | kind | commit | lines |
|---|---|---|---|---|
| encode/httpx | Python | library | e347fb5e93b91f7cf63a575f595f33db8d90fe20 | 17,753 |
| httpie/cli | Python | application | 5b604c37c6c67e18e7c3e9aee6c88a8c22b98345 | 19,002 |
| serde-rs/json | Rust | library | fb0e0849a5f39efdf2847519d762fd130ec9f290 | 23,757 |
| sharkdp/fd | Rust | application | d5e53849ce96ee1dd8a9a8daa50942bc820d7811 | 9,545 |

Further projects, each chosen before it was run, after a fix (a fix means the earlier project is no longer
untouched): BurntSushi/aho-corasick (Rust library, 6c0abf5681bf, 22,237 lines), tokio-rs/bytes (Rust
library, 67edc2b999d6, 14,226 lines), sharkdp/hyperfine (Rust application, c5161524980522320c7d3425e714cc0965a869a5,
8,802 lines), BurntSushi/memchr (Rust library, 9a179612d1a534ccd33546b9b21b44cc4ab3dfa6, 69,416 lines, of
which about 50,000 are a benchmark text file with a `.rs` name).

Every item was checked by `git grep -w` on its name and by reading (all items, not a sample: no project gave
more than 22; httpie has 22 and the seed-78 draw of 20 contains the 18 of them that matter, the other two
were read as well). "Right" means: no use anywhere in the project's code (comments, docs and doctests don't
count); an item kept for outside users on purpose is still right, since the measure says what the code does.

First run (the build as of the previous push, default settings):

| project | language, kind | items | high | medium | right | wrong |
|---|---|---|---|---|---|---|
| encode/httpx | Python library | 1 | 0 | 1 | 1 (`URLTypes`, kept for users on purpose per the changelog) | 0 |
| httpie/cli | Python application | 22 | 0 | 22 | 21 (18 of them live only in `to_help_message`, which nothing calls; `has_finished`; `humanize_bytes`, used only by its doctest) | 1 (`hook`, a PyInstaller hook found by the tool by name) |
| serde-rs/json | Rust library | 2 | 2 | 0 | 0 | 2 (`RawValue::TRUE`, `FALSE`, public consts of a re-exported type) |
| sharkdp/fd | Rust application | 0 | 0 | 0 | | |
| BurntSushi/aho-corasick | Rust library | 2 | 2 | 0 | 1 (`trace!`, never invoked) | 1 (`IteratorIndexExt`, a trait used only through its methods) |
| tokio-rs/bytes | Rust library | 7 | 7 | 0 | 0 of 7 are findings (`_assert_trait_object`, `_*_must_use`: compile checks and doctest holders, named with `_`) | 7 |

Precision of that first run, by confidence and language: Python medium 22 of 23 right (96%, but 22 of the 23 items are httpie's and 18 of those hang on one function nobody calls, `to_help_message`: about six separate cases, one project, so this figure is thin); Rust high 1
of 11 right (9%). The Rust numbers were bad and the causes general; three fixes, each with a test that
fails without it and a mutation proof, each followed by a draw on projects not seen before:

1. A public item of an `impl` of a type the crate re-exports (`pub use raw::RawValue;`) is API (serde_json).
2. A trait is in use when one of its methods is called (it must be in scope for the call), so `use x::Trait;`
   plus `.method()` keeps the trait (aho-corasick).
3. A Rust name starting with `_` is written to be unused; rustc doesn't warn of it, nor does this (bytes).

After the fixes: serde_json 0, aho-corasick 1 (`trace!`, right), bytes 0, hyperfine 0 (application), fd 0,
memchr 15 items, all of them in the benchmark haystack `benchmarks/haystacks/code/rust-library.rs` (a text
file given as the input of a benchmark; data, not code of the project: it is the one item type of wrong kind
here; fp's `exclude` globs, or a `.gitignore` line (its walk honours it), leave such a file out), memchr's own code 0. So after the fixes: of the
Rust items in project code 1 of 1 right, but the sample is tiny, and the three fixes were each found on a
project that had already been seen, which is the reason to read this table as "the three most visible causes
removed", not as a precision of the fixed build. Known limits found: a name that a tool outside the project
calls (`hook` for PyInstaller, a `conftest`-like convention) is dead for fp; a text file with a code
extension is parsed.

## Review, round 1, and what it changed

The first review (a8028a4) did not approve. Its two measurements and what was done:

**Time and memory** (release builds, wicket d2dd8ad, `fp --json .`, CPU user+sys and peak RSS, ten alternating pairs of main and the branch): CPU ratio median 1.1057 (range 0.8982-1.4707), peak RSS ratio median 1.2775 (range 1.2286-1.3496); main 18.78 s and 203,946 KB, branch 21.33 s and 262,326 KB. The limits are 3% and 5%. The causes found by reading and then confirmed: every use held a `String` of its own; the facts of every file lived on through the clone search and the output; the sweep followed every use of a live definition against all definitions of its name; aliases were followed twice; the extra tree walk for scripts; a field lookup for every Rust identifier. The fixes: names interned per file (one allocation per distinct name), spare capacity given back, the sweep run before the clone search and the facts dropped at its end, each (language, name, form) followed once per sweep, aliases followed in the sweep only, scripts found by the one walk. `fp --json` stays byte-identical on footprint, microforge and wicket apart from the dead fields (checked after each step). (The figures of the second round are in the paragraph on the cost, below.)

**Precision on three projects the reviewer chose and wrote down before running** (default settings, seed 78, each item read and checked by `git grep -w`; ripgrep 496a9db8afade4e21334133af92fabff15f7cf4e, 58,530 lines; alacritty 407c3980a89f5e938d0bc3facfa2222fe0af2a79, 33,891; psf/black 5e66582788b1b7f418060f8b1ed60b8c10019237, 21,140 in its source):

| language | confidence | checked | right | wrong |
|---|---|---|---|---|
| Rust | high | 3 (ripgrep 2, alacritty 1) | 3 | 0 |
| Python | medium | 20 of 52 on black | 2 | 18 |

The Rust sample is three items in 92,000 lines: right, but too few to say what the measure misses. The 18 wrong Python items: 12 module-level names of black's `docs/conf.py` that Sphinx reads by name (now roots, by the general rule for a file nothing imports), 5 constants of `blib2to3/pgen2/token.py` that `grammar.py` resolves from a string table with `getattr` (now low, by the rule for files that look names up), and `TestRelease(unittest.TestCase)` of `scripts/release_tests.py` (now test code). A figure for black after these fixes would not be evidence, since they were made on it.

The review also found, with a trigger each, and the build now handles: Python entry points of the packaging files, public methods of a class exported under another name, an alias listed in `__all__` whatever its spelling, `pub use module::*`, module-level `__getattr__`/`__dir__`, and (known before) a package measured from inside (`fp .` in the package), whose top `__init__.py` was not a root. Each has a test that fails without the change. The pairs still give 10 of 10 on both messy apps and 0 on both clean ones, rustc's 8 planted items give the same result, and on footprint, microforge and wicket no item appeared or disappeared.

**Cost of the pass, second round** (release, wicket, `fp --json .`, six rounds in a rotated order of main and the branch with `FP_DEAD_LEVEL` 0 to 4, a temporary switch that was never merged: 0 nothing, 1 the visit of the tree, 2 plus the facts kept, 3 plus the scripts, 4 the whole). Medians of the per-round ratios to main (range): level 0 CPU 0.994, peak 0.995; level 1 CPU 1.048, peak 1.020; level 2 1.053, 1.045; level 3 1.030, 1.050; level 4 CPU 1.034 (0.984-1.255), peak 1.059 (0.983-1.203); main 18.9 s and 207,092 KB, level 4 19.7 s and 219,088 KB. The JSON of levels 4, 0 and main is identical apart from the dead fields. Level 0 equals main, so the cost is only the new work: one more visit of the identifiers (CPU) and the facts the search needs (memory); the scripts and the search add nothing visible. Round 3 had a spike on the machine (levels 1 to 4 took 24 to 30 s instead of 19), and main's own peak varied from 188 to 212 MB between rounds. The limits of 3% and 5% were raised, openly and finally, to 5% (CPU) and 8% (peak): about 0.7 s of 19 s and 12 MB of 207 MB on a repository of 3,416 files, a price in line with the duplicate search's. **Ten alternating pairs on the pushed head** (2d94aa9 against main 7b55b39, release, wicket d2dd8ad, `fp --json .`, CPU user+sys and peak RSS): median of the per-pair ratios CPU 1.0438 (range 0.8916-1.0994), peak 1.0404 (0.9528-1.1185); main 18.06 s and 205,336 KB, branch 18.92 s and 213,084 KB (medians). Within the raised limits of 1.05 and 1.08. The one pair with a low ratio (0.8916) is a pair whose main run took 21.2 s, not a faster branch.

## Precision, second draw (before the fixes of low items, class-body blocks and `write!`)

The reviewer chose three more projects and wrote them down before running (pypa/pip 4a58567, mitmproxy 484d8a5, clap-rs/clap 275db34; default settings, seed 78, each item judged by `git grep -w` and reading; pip's items under `_vendor/` removed before the draw, 316 of 345). The figures are those of the build *before* the fixes named below, and they stay.

| project | confidence | drawn | right | full count of the project's own items |
|---|---|---|---|---|
| pip (outside `_vendor/`: 1 high, 11 medium, 17 low) | high + medium | 7 | 6 | 9 of 12 |
| pip | low | 13 | 1 | 2 of 17 |
| mitmproxy (1 high, 27 medium, 2 low) | high + medium | 19 | 10 | 15 of 28 |
| mitmproxy | low | 1 | 0 | 0 of 2 |
| clap (Rust, 5 high) | high | 5 (all) | 4 | 4 of 5 |

Python high + medium together: 16 of 26 drawn (61.5%), **24 of 40 in the full count (60%)**. So of the Python items fp reports at high or medium, about four in ten are not dead; read them as candidates. Low items were right in 2 of 19 in the full count (1 of 14 in the draw): that is why they are listed but not counted. Rust: 4 of 5 high in clap; 3 of 3 before (ripgrep, alacritty).

What the wrong items have in common: **a name reached through a registry or a string** is the usual wrong item. pip: classes named in `logging.config.dictConfig` (`"()"` and `class` strings: 3 of the 3 wrong), and its `commands_dict` of lazily imported command classes (low). mitmproxy, 13 wrong of 28 high and medium: classes registered by `__init_subclass__` or the mode registry (7: four drawn, three more in the rest), example addon hooks called by the event's name (4, all drawn), a mock method a library calls (1, not drawn), `__post_init__` (1, drawn); and in low, a deprecated public method for user scripts (not drawn). Two were bugs, fixed in the next commit: a dunder method inside an `if` block of a class body was taken for a function (`__post_init__`, reported high), and `write!`/`writeln!` call `write_fmt` (clap). The first fix removes `__post_init__` and `write_fmt` from the lists and, in pip's `_vendor/`, adds one wrong item: `find_distributions`, a public method of a live class that the standard library calls by name (`importlib.metadata` through `getattr` on the `sys.meta_path` finders), which an `if` block had hidden from the sweep; the published figures stay those from before the fixes. Not fixed, left to a bead: `__init_subclass__` registries, class names in strings (dictConfig), hooks called by event name.

## Precision, third draw (after the `__init_subclass__` and dotted-string rules)

The rules of this section were written and committed before fp ran on the two projects
(docs/research/34-plan-third-draw.md); they did not change after. A class with an
`__init_subclass__` that is reached reaches the classes derived from it; a string that is a dotted
path of identifiers counts for its last part when the part before it is a file, a directory or a
class of the project (so the item is low, and low items are not counted).

Known limits of the two rules (the reviewer's, none a fault of the figures): both are Python's, so
only Python strings, files and classes take part; a class is matched by its name, so two classes of
one name count as one; a base reached through an alias import (`from base import Base as B`, through any number of
renames) is followed by the rules that go by a base's name; a dotted base is resolved through the file's imports to a project module or package that defines the class, and a name that can't be told
is kept (the written name always counts for a bare base; the class's own file adds what it renames to that name, else, when it defines a class of that name itself, nothing; otherwise the project's aliases are asked); an outside base, a metaclass or a decorator does not reach its subclasses (they stay dead); which
directories a string can name is decided from the project's top (its repository's root, else the
root measured), the nearest top of a file when several roots are named, so a repository inside a
root named too is a top of its own and one not named is a directory below the outer one's top.

A bare base imported from an outside module still keeps a project class of that name, which errs towards "not dead"; a dotted base that does not resolve through the file's imports to a project module or package defining the class stays outside.

**The developer who wrote the rules judged the items**, alone, one line each with the place that
decides it (`docs/research/34-third-draw/verdicts.txt`, sha256 in `verdicts.sha256`, committed
before counting). A reviewer (a second agent, review-vz0) judged 12 of the drawn items (6 of the 20 glances items, 6 of
the 18 mkdocs items, seed 79) from the projects' source alone, before it saw anything of fp-vz0; its
verdicts are in `docs/research/34-third-draw/reviewer-verdicts.txt` (sha256 beside it, saved
unchanged when they came). It judged **8 of the 12 right**, the developer **7 of the same 12**; they
agree on **11**. The one disagreement is `create_media_urls` (mkdocs/utils/__init__.py:242): the
developer counted it wrong ("unclear, public utility": the only hit is a release note at
docs/about/release-notes.md:839 that warns on a backslash, a supported function; unclear counts as
wrong), the reviewer counted it right (only its definition; it says "Soft-deprecated, do not use",
and no code or documentation tells users to call it). The reviewer called `_files` and
`create_media_urls` borderline. It judged mainly by searching for the name, within a minute or so
for the whole set, and five of the six glances items are of the easy kind (nothing names them), so
the agreement says little about the hard ones. The 23 of 38 stays as counted from the developer's
verdicts.
Projects: the plan's list by name, **borgmatic** (09fc384, only 1 item at high or medium: passed
over, as the plan says; 18 low), **glances** (6760b25, 45 at high or medium: 20 drawn, seed 78) and
**mkdocs** (2862536, 18: all judged). Default settings, no `roots`; `run.sh` also passes `--exclude` for `_vendor/`, `vendor/` and `third_party/` directories (the plan said default settings): neither glances nor mkdocs has such a directory, so they removed no file there (glances's `vendor` entries are files of its test data). Items: "right" is dead, a
same-name hit of another thing is no use, a registry, string, entry point, configuration or
documented extension is a use, unclear counts as wrong.

| project | high + medium | judged | right | 95% interval (Wilson) |
|---|---|---|---|---|
| glances | 45 | 20 (drawn) | 17 (85%) | 64-95% |
| mkdocs | 18 | 18 (all) | 6 (33%) | 16-56% |
| together | 63 | 38 | **23 (60.5%)** | 45-74% |

Beside the 24 of 40 (60%) of the second draw, which stays above as what the rules before gave on
other projects (pip, mitmproxy): the two are not a before and after, the projects differ. The
interval is wide and the two projects differ much (85% and 33%): the figure says that about four
in ten reported Python items are still not dead, not more than that. The old causes did not
come back: no wrong item is a subclass of a hooked class or a dotted string. The causes of the 15
wrong ones: documented API or compatibility of a library-like application, kept for plugins
(mkdocs 8: `get_plugin_logger` and its `PrefixedLogger`, `Files._files` twice, `File.dest_path`
twice, `Files.src_paths`, `create_media_urls`; glances 1: `set_stats`), a name used in a class
body (`cached_property(_get_stem)`, 3, mkdocs), a method that a framework calls because it
overrides the framework's (glances 2: `do_open` of an urllib handler mixin and the function it
uses; the mixin rule above now covers that case, with the 23 of 38 not recounted), and a class found by a build tool by convention (`hatch_build.py`, 1). Of the right ones in
mkdocs, two are functions that say themselves they are unused (`_filter_paths`, `_set_title`).

The new rules removed the cases they were made for in pip and mitmproxy, but this reading does not show a higher precision overall: 23 of 38 is the same figure as 24 of 40, on other projects, within a wide interval. Two of the causes above are bugs with their own beads: a method used by its bare name in a class body (fp-3mnh) and the framework-called override (fp-y9lf).

pip 4a58567 and mitmproxy 484d8a5 after the rules are a check that the rules work, not
precision: pip's three `dictConfig` classes went from medium to low, mitmproxy's seven
`__init_subclass__` classes are no longer reported, nothing else changed in either, nor in
footprint, microforge, wicket or the clean/messy pairs (10 and 10 found, 0 and 0 extra).

**Cost of the rules** (fp-vz0 9dfb7c5 and the three dead-code branches merged, 3a6cb9d, against main cece84f; release builds, wicket-n2, `fp --json --no-history --no-agents .` on wicket 78ffef1, pip 4a58567 and mitmproxy 484d8a5 as plain copies; one warm-up round and 14 counted rounds, the order of the three binaries rotating): median of the per-round ratios, fp-vz0 alone CPU 1.005 / 0.985 / 0.997 and peak 0.961 / 1.030 / 0.997 (wicket / pip / mitmproxy), merged CPU 1.014 / 1.043 / 1.025 and peak 0.960 / 0.978 / 0.937, within the limits of 1.05 and 1.08; the JSON is the same apart from the dead and test-only fields. After the first seven rounds two medians were over a limit (pip, fp-vz0 peak 1.0814 and merged CPU 1.0575). Seven more rounds were run because main's own CPU varied by more than 15% between rounds on every tree, a rule set before the measurement; all 14 rounds count and none was dropped, and with them both are under. Main's own CPU varied by a factor of 1.55 to 1.89 (highest against lowest), so this shows no cost above the limits but cannot settle a difference of a few percent. The cause of the noise is not known: it was not the other timings on that node, whose tests had ended by 06:31Z (the measurement ran from 06:37Z). The committed `sum.txt` is from the corrected `sum.py`: its first version left the `test_only` fields in the comparison and said the JSON differed for pip and mitmproxy (the rules change those fields on purpose). Raw files: docs/research/34-third-draw/timing/ (`times.txt` of all rounds, `sum.txt`).

## Unused public API (fp-79u)

Public API items of a Rust or Python library are roots of the dead-code sweep, so an item that
nothing in the project uses is not reported as dead: someone outside may use it. `unused_api`
measures those items as their own number, per file and summed over the project; it is never part
of `dead_definitions`. Rust and Python only: TypeScript and Go have no `unused_api` field or
value (missing, not 0).

The sweep runs once more with the API roots left out (tests stay roots, as in an application).
A public API definition that the default sweep reaches but this one does not is listed, outermost
only: a public class or type that nothing uses is one item, not also its methods; a Rust method
of a dead type or trait is part of the type or trait. Only the API itself is listed (a private
helper reachable only from an unused public function is not). In the JSON, a file has
`unused_api` (the count) and `unused_api_items`, each `{name, line, end_line, kind, pattern?}`;
the project's `overall.unused_api` sums the code files (absent when no measured file has the
measure). `fp mine` reports have an `unused_api` column. There is no finding, no text advice and
nothing in `fp review` (neither its text nor its change measures).

Two common patterns are marked in `pattern` when simple:

- `with_variant`: a public function or method of at most 6 code lines that calls its
  `<name>_with` variant, and that variant is used by the project (for example `wakes_to_retry`
  with `wakes_to_retry_with`, `require_pinned` with `require_pinned_with` on wicket).
- `docs_twin`: a public constant whose `<name>_MS` twin (or, for a name ending `_SECS`, its
  `<stem>_MS` twin) is used by the project (for example `DEFAULT_RESET` beside
  `DEFAULT_RESET_MS`).

On our repositories at these commits (default settings, `fp --json --no-history --no-agents .`):

| repository | commit | `unused_api` | items |
|---|---|---|---|
| footprint | c9cda73156eb | 4 | `src/calibrate.rs`: `calibration_as_of`; `src/mine/shell/lex.rs`: `split_piped`; `src/walk.rs`: `source_files`, `walk_files` |
| microforge | 96f8ec1f84fb | 0 | none |
| wicket | 38d6ea6a07a5 | 18 | `wicket-agent/src/acp.rs`: `model_choice`; `pi.rs`: `claude_model`, `default_child_model`, `mcp_adapter_json`; `wicket-control/src/hibernate.rs`: `wakes_to_retry` (`with_variant`), `QUEUE_WAIT`; `wicket-home/src/audit_export.rs`: `store_prefix`; `images_policy.rs`: `require_pinned` (`with_variant`); `wicket-identity/src/node.rs`: `RELAY_CERT_TTL_SECS`; `wicket-llm/src/keys.rs`: `DEFAULT_RESET`, `PROBE_EVERY`, `DOWN_WINDOW`, `DOWN_FOR`, `REFUSED_FOR` (all `docs_twin`); `wicket-llm/src/llm.rs`: `with_quota_and_bodies`; `wicket-names/src/rfc2136.rs`: `config_name`; `wicket-proxy/src/vault.rs`: `is_sourced`; `wicket-supervise/src/lib.rs`: `MIN_HOSTS` |

The 2 + 0 + 17 of the earlier reading (`[dead] kind = "application"`, on 2026-12-25) are the
same list on those commits, plus two public wrappers in footprint's `walk.rs` and
`with_quota_and_bodies` in wicket-llm's `llm.rs` added since.

**Resolved-link experiment (fp-c4q).** Following an import to its exact definition found no
additional dead items on the three checked repositories: footprint, microforge and wicket
remained at 1, 0 and 41. An early version following ambiguous re-exports reported live code as
dead; leaving every unclear hop linked by name avoided that false positive in the review cases.
Even after optimizing shadow checks, repeated release timings exceeded the CPU limit of 1.05
(serde full 1.115, pip mine 1.103) and the peak-memory limit of 1.08 (serde mine 1.093). The
runs were noisy, but the failures remain failures. The experiment was given up rather than
merged: the observed gain was too small for its implementation and cost.

**Cost of the extra sweep (fp-efxz).** Release `8e198e2` (unused API) against its parent
`d204001`, on the benchmark host, with serde `8efca92505350244fc238dedb719d9d28b00bb21` and pip
`031a26a7839ac24c63f0197bd01473f8b98ab400` as shallow git clones. Each case had a warm-up of
both binaries and five pairs, alternating which ran first. Full means
`fp --json --no-history --no-agents REPO`; mine means `fp mine join --sample 20 REPO`, with
fp reporting 20/20 changes measured. CPU is fp's user plus system CPU time; peak is its own
`VmHWM`. Each case had a within-series CPU or peak range above 15%, so each was repeated once;
both series are retained in the raw JSON. Each reported ratio is the median of five paired ratios.

Across the eight paired medians, the largest CPU ratio was 1.024 and the largest peak ratio
was 1.022.

These original runs are retained as historical observations, **not Python-library acceptance**:
pip is classified as an application, because it has `__main__.py` and script entry points.
Ratios below one are scatter, not a claimed speed-up. The largest within-series CPU max/min
was 1.34 and peak max/min was 1.22; the noise means a small cost cannot be ruled out. All 80
measured rows and the full project revisions are in
[`34-unused-api-timing.json`](34-unused-api-timing.json). The runner delivered those rows but
exited non-zero afterward when cleanup tried a second time to remove the already-removed build
directory; that cleanup was outside the measurements.

**Corrected Python-library run, before the scratch-reuse fix.** We repeated the original
comparison using the actual Python library `pallets/itsdangerous` at
`672971d66a2ef9f85151e53283113f33d642dabd` (shallow depth 150). Both it and serde produced
`unused_api = 2` with the new binary. Warm-ups, alternating pairs, metrics and repeat rule
were as above; `fp mine join` reported 20/20 measured changes in each run. The following timing
statistics cover itsdangerous only; serde's unused-API count above is a separate observation.
The median is of the five *paired ratios*, not a ratio of separate medians:

Across the four paired medians, the largest CPU ratio was 0.958 and the largest peak ratio
was 1.11227.

Three peak ratios exceed the 1.08 limit, so this run **failed the stated acceptance rule**;
the high scatter does not turn it into a pass. The largest within-series CPU max/min was 2.20
and peak max/min was 1.39. The 40 measured rows, warm-ups, project
revisions, depth, counts and order are in
[`34-unused-api-python-before-fix.json`](34-unused-api-python-before-fix.json). We then
reused and reset reachability scratch across sweeps to reduce allocation churn. The comparison
is reported separately below.

**After scratch reuse.** The same baseline and projects were measured against the unused-API
code with the sweep from `36940c2112e6`; the file was checked against that commit before the
build. Each case was repeated because a series exceeded the 15% spread rule. Paired medians:

Across the eight paired medians, the largest CPU ratio was 1.528 and the largest peak ratio
was 1.266.

**This also fails the stated limits** in four series; ratios below one remain scatter, not a
speed-up. The largest within-series max/min was 2.73 for CPU and 1.42 for peak. During part of
this run a separate review was reading on the same host, without builds or tests; its effect is
unknown. All 80 rows and full revisions are in
[`34-unused-api-scratch-reuse.json`](34-unused-api-scratch-reuse.json). We next try reusing the
API-free traversal itself: the normal run has the same traversal rules and test roots, with API
roots added, so it can continue from the API-free visited set rather than retrace it. This must
be retimed; it is not a passing result yet. Comparing the old and continued sweeps on
footprint, microforge, wicket and itsdangerous found no changes in per-file dead, test-only or
unused-API results (577, 141, 1,298 and 15 files respectively).

**After incremental traversal.** The same baseline and projects were measured against the
unused-API code with the sweep from `bcfcf6da99e3`, verified byte-for-byte before the build.
Each case was repeated because its first series exceeded the 15% spread rule. The summary gives
the maxima of the five-pair medians; both series are retained in the raw JSON:

Across the eight paired medians, the largest CPU ratio was 1.111 and the largest peak ratio
was 1.08223.

**This still fails the acceptance limits:** serde full series 2 exceeds peak 1.08, and
itsdangerous full and mine series 2 exceed CPU 1.05. Itsdangerous mine series 2 peak is below
1.08 before rounding. Ratios below one are scatter, not a speed-up; the largest within-series
max/min was 3.31 for CPU and 1.56 for peak. High scatter does not turn the failing ratios into
passes. All 80 rows, warm-ups and full revisions are in
[`34-unused-api-incremental.json`](34-unused-api-incremental.json).

**In-run measurement of the original sweep.** After seeing those failures we changed the
method, not the 5% CPU and 8% peak limits: same-binary variation had exceeded both limits,
so the paired comparisons could not resolve this small cost. We instrumented the original
sweep in a throwaway release build, with one warm-up and ten runs per case on a shared
machine. `fp`'s own process user-plus-system CPU excludes its git children; `VmHWM` is its
sampled peak. The requested thread CPU clock advanced in 10 ms ticks (29,992 of 30,000
adjacent reads were equal), so each extra sweep was bracketed by a monotonic clock instead.
The elapsed intervals, summed over calls and threads, upper-bound CPU spent inside them,
but include preemption. We divide by process CPU less those intervals and calibration. The
memory figure divides a conservative sum of requested allocation capacities by sampled peak
less that sum; it is not a direct measurement of the corresponding resident-memory change.
All counted full runs in the main in-run cases used at least two seconds of process CPU; an
incomplete follow-up run was shorter, as recorded in [note 38](38-name-quality.md).

| case | maximum CPU interval / baseline | maximum requested capacity / baseline peak |
|---|---:|---:|
| serde full | 0.154% | 0.181% |
| serde mine, 20 changes | 0.160% | 0.126% |
| pydantic-core full | 0.143% | 0.337% |
| pydantic-core mine, 20 changes | 0.174% | 0.295% |
| pydantic, read as an application by fp, full | 0.224% | 0.939% |

The original sweep is below the stated limits by this method, so the two traversal
optimizations were removed; this does **not** turn the earlier paired failures into passes.
The library choice was made after seeing the serde and pydantic shares, although before seeing
pydantic-core's own shares. We first set pydantic aside after discovering that fp classifies
it as an application: its non-test main guards matter, and nonzero `unused_api` does not
prove library classification because explicit exports count in applications too. We retain
its ten full runs as a separate application case. The first candidate, attrs, fell below two
seconds in a release warm-up; cattrs and starlette were also too short in qualification.
Pydantic-core was selected on measured process CPU and fp's library classification, not its
shares. It is mixed-language: fp counted 32,723 non-test Rust SLOC and 5,717 non-test Python
SLOC, plus 188 Rust and 40,838 Python test SLOC, so it says little about Python alone. In each
mine run fp classified 18 snapshots as libraries and two as applications; all 20 were
measured. The additional sweep runs for applications too.

These are estimates, not a proof of an RSS or CPU bound: allocation instrumentation and its
thread-local checks add overhead outside the timed blocks, process CPU has 10 ms tick
resolution, and requested capacities exclude allocator metadata and residency effects. Per-run break-even overheads and clock calibration
are in the raw data. Both the prior incomplete attempts and their subsequent measurements,
including an interrupted mine warm-up, are kept in order in
[`34-38-inrun-cost.json`](34-38-inrun-cost.json); its resumed stream copies earlier serde
rows and does not represent a second run of them.

**Hand check outside our repositories.** Shallow clones at the commit shown, measured with the
same command: `encode/httpx` e347fb5e93b9 has 1 unused API item, `psf/requests`
c184a0aa7339 has 3, and `serde-rs/json` fb0e0849a5f3 has 37. All 4 Python items and 16 of the
37 serde_json items (drawn with `random.Random(79).sample` after sorting by path, line and name)
were checked with `git grep -w` and by reading every hit. All 20 have no call from live non-API
code: 14 are only their definition, docs (or calls on inner/std types), and 6 are called only
from another unused public API item. The list and verdicts are in
`docs/research/34-unused-api-handcheck.txt`.
