//! The TypeScript dependency graph of a small project (tests/fixtures/typescript), edge by
//! edge, and of one small project per case (tests/fixtures/ts_cases).
//!
//! The cases come from other tools' tests, cited at each one (see
//! docs/research/04-borrowed-test-cases.md): `nested_paths` is a copy of dependency-cruiser's
//! `ts-config-paths-without-baseurl`, reformatted; the others are rewritten (the same cases and
//! some identical lines, bodies fp's), or follow only the idea. Which is which, file by file:
//! third-party/sources.toml. The projects:
//!
//! - dependency-cruiser: MIT, Copyright (c) 2016-2026 Sander Verweij;
//! - madge: MIT, Copyright (c) 2017 Patrik Henningsson;
//! - knip: ISC, Copyright 2022-2026 Lars Kappert;
//! - ast-metrics: MIT, Copyright (c) 2023 Jean-François Lépine.

use crate::common;

use std::collections::BTreeSet;

use common::{Fixture, edge};

#[test]
fn edges_follow_relative_aliased_and_reexported_imports() {
    let fx = Fixture::load("typescript");
    assert_eq!(
        fx.edges(),
        BTreeSet::from([
            // `export * from './models'`, `export { helper } from './util/helpers'`.
            edge("src/index.ts", "src/models.ts"),
            edge("src/index.ts", "src/util/helpers.ts"),
            // `import { User } from '.'` is the directory's index.ts, which re-exports User
            // from models.ts with `export *`; `'./index.js'` is index.ts, re-exporting helper.
            edge("src/service.ts", "src/models.ts"),
            edge("src/service.ts", "src/util/helpers.ts"),
            // `'@/service'` through tsconfig `paths`.
            edge("src/util/helpers.ts", "src/service.ts"),
            // `'@fx/shared'`, a workspace package whose `types` points at an unbuilt
            // `dist/`, read as `src/`; `'src/models'` through `baseUrl`; `import('./service')`.
            edge("src/app.tsx", "packages/shared/src/index.ts"),
            edge("src/app.tsx", "src/models.ts"),
            edge("src/app.tsx", "src/service.ts"),
            // Default imports land on the file whose `export default` it is, not on what that
            // file itself imports by default.
            edge("src/c.ts", "src/components/a.tsx"),
            edge("src/components/a.tsx", "src/components/b.tsx"),
            // `import util = require('./util/helpers')`.
            edge("src/legacy.ts", "src/util/helpers.ts"),
        ])
    );
}

#[test]
fn libraries_builtins_and_unresolved() {
    let fx = Fixture::load("typescript");
    let service = fx.file("src/service.ts");
    // `node:fs` and `path` are Node's own; a scoped package is named by scope and name.
    assert_eq!(service.libraries, ["@scope/pkg", "react"]);
    assert_eq!(service.unresolved, 1);
    // `./app.css` exists but isn't TypeScript: not unresolved, not an edge.
    assert_eq!(fx.file("src/app.tsx").unresolved, 0);
    assert!(fx.file("src/app.tsx").libraries.is_empty());
}

#[test]
fn cycles_and_coupling() {
    let fx = Fixture::load("typescript");
    assert_eq!(fx.cycles(), [["src/service.ts", "src/util/helpers.ts"]]);
    let models = fx.file("src/models.ts");
    assert_eq!((models.afferent, models.efferent), (3, 0));
    assert!(fx.undeclared().is_empty());
}

/// Every edge of `tests/fixtures/ts_cases/<case>`.
fn case_edges(case: &str) -> (Fixture, BTreeSet<(String, String)>) {
    let fx = Fixture::load(&format!("ts_cases/{case}"));
    let edges = fx.edges();
    (fx, edges)
}

#[test]
fn renamed_reexports_follow_the_alias() {
    // knip packages/knip/test/re-exports/default-renamed.test.ts (fixtures/re-exports/
    // default-renamed), extended to named imports of the renamed names.
    let (_, edges) = case_edges("renames");
    // `export { default as pear } from './pear'`: `{ pear }` is pear.ts's default.
    assert!(edges.contains(&edge("named-default.ts", "fruit/pear.ts")));
    // `export { apple as fruit } from './apple'`.
    assert!(edges.contains(&edge("named-alias.ts", "fruit/apple.ts")));
    // crate.ts has no default of its own: a default import stops there.
    assert!(edges.contains(&edge("no-default.ts", "fruit/crate.ts")));
    assert!(!edges.contains(&edge("no-default.ts", "fruit/pear.ts")));
    // `import picked …; export { picked as chosen, apple as default }`.
    assert!(edges.contains(&edge("through-import.ts", "fruit/pear.ts")));
    assert!(edges.contains(&edge("through-import.ts", "fruit/apple.ts")));
    assert!(!edges.contains(&edge("through-import.ts", "fruit/local.ts")));
    // `export * as tools from './tools'`: `{ tools }` is the module; `* as shelf` the barrel.
    assert!(edges.contains(&edge("namespace.ts", "fruit/tools.ts")));
    assert!(edges.contains(&edge("namespace.ts", "fruit/shelf.ts")));
    // The same in JavaScript.
    assert!(edges.contains(&edge("js/main.js", "js/pear.js")));
    assert!(edges.contains(&edge("js/main.js", "js/basket.mjs")));
}

#[test]
fn a_barrel_member_importing_from_its_barrel() {
    // knip packages/knip/test/re-exports/export-ns.test.ts (fixtures/re-exports/export-ns):
    // a plain import in leaf-a.ts is not a re-export, so the barrel is no cycle.
    let (_, edges) = case_edges("barrel");
    assert_eq!(
        edges,
        BTreeSet::from([
            edge("branch.ts", "leaf-a.ts"),
            edge("branch.ts", "leaf-b.ts"),
            edge("leaf-a.ts", "leaf-b.ts"),
            edge("main.ts", "leaf-b.ts"),
        ])
    );
}

#[test]
fn export_star_passes_on_no_default() {
    // madge test/es6.js:38 (test/es6/re-export): `import star from './b-star'`.
    let (_, edges) = case_edges("star_default");
    assert_eq!(
        edges,
        BTreeSet::from([
            edge("b-star.ts", "a.ts"),
            edge("c.ts", "a.ts"),
            edge("d.ts", "b-star.ts"),
        ])
    );
}

#[test]
fn tsconfig_extends_without_json() {
    // knip packages/knip/test/resolution/tsconfig-paths-extends.test.ts.
    let (_, edges) = case_edges("extends");
    assert_eq!(
        edges,
        BTreeSet::from([edge("src/cli.ts", "src/lib/main.ts")])
    );
}

#[test]
fn imports_of_a_tsconfigs_build_output_are_its_sources() {
    // chrome-devtools-mcp: scripts and tests import `../out/Default/gen/src/x.js`, the build
    // output of `src/x.ts`; the output isn't in the repository. `outDir` mirrors `rootDir`,
    // read from the nearest tsconfig, its `extends` included (pkg/).
    let (fx, edges) = case_edges("outdir");
    assert_eq!(
        edges,
        BTreeSet::from([
            edge("scripts/run.ts", "src/x.ts"),
            edge("scripts/run.ts", "src/y.ts"),
            edge("src/y.ts", "src/x.ts"),
            edge("pkg/test/lib.test.ts", "pkg/src/lib.ts"),
        ])
    );
    // `gone.js` has no source under rootDir: still unresolved.
    assert_eq!(fx.file("scripts/run.ts").unresolved, 1);
    assert_eq!(fx.file("pkg/test/lib.test.ts").unresolved, 0);
}

#[test]
fn package_json_imports() {
    // dependency-cruiser test/cli/__fixtures__/workspaces-mono-repo-aliases (`#mies`);
    // knip packages/knip/test/resolution/subpath-import.test.ts and subpath-patterns.test.ts
    // (conditions, patterns, a package as target, `..` not let out of the pattern).
    let (fx, edges) = case_edges("subpath_imports");
    assert_eq!(
        edges,
        BTreeSet::from([
            edge("apps/admin/a.ts", "libs/mies/index.ts"),
            edge("apps/admin/a.ts", "src/internals/used.ts"),
            edge("apps/admin/a.ts", "src/internals/other.ts"),
            edge("apps/admin/a.ts", "src/polyfill.js"),
            edge("apps/admin/b.mjs", "libs/mies/index.ts"),
        ])
    );
    let a = fx.file("apps/admin/a.ts");
    // `#native` is the package it names; `#data` a file that isn't code; `#missing` and the
    // `..` escape are the package's own, unresolved, never a library named `#…`.
    assert_eq!(a.libraries, ["dep-native"]);
    assert_eq!(a.unresolved, 2);
}

#[test]
fn tsconfig_paths_take_the_longest_prefix() {
    // dependency-cruiser test/extract/resolve/index.tsconfig.spec.mjs:66 and :106
    // (__mocks__/ts-config-with-path), with both candidates of `gewoon/wood/tree` present.
    let (_, edges) = case_edges("paths_prefix");
    assert_eq!(
        edges,
        BTreeSet::from([
            edge("src/main.ts", "src/common/wood/tree.ts"),
            edge("src/main.ts", "src/typos/daddayaddaya.ts"),
        ])
    );
}

#[test]
fn bare_specifiers_are_not_read_from_the_package_root() {
    // Without `baseUrl`, `'debug'` is the package, not a root debug.ts (unlike ast-metrics'
    // internal/engine/typescript/deps/resolver_test.go:187, which anchors it there).
    let (fx, edges) = case_edges("no_root_fallback");
    assert_eq!(edges, BTreeSet::from([edge("main.ts", "debug.ts")]));
    assert_eq!(fx.file("main.ts").libraries, ["debug"]);
}

#[test]
fn extension_substitutions() {
    // dependency-cruiser test/extract/resolve/index.typescript.spec.mjs:98-231 (`.cjs` to
    // `.cts`/`.d.cts`, `.mjs` to `.mts`/`.d.mts`); ast-metrics internal/engine/typescript/
    // deps/resolver_test.go:70-142 (`.mts`, `.ts` before `.tsx`, `..` normalised, an explicit
    // `.tsx`, only JavaScript extensions substituted).
    let (fx, edges) = case_edges("extensions");
    let from_main: BTreeSet<String> = edges
        .iter()
        .filter(|(f, _)| f == "main.ts")
        .map(|(_, t)| t.clone())
        .collect();
    assert_eq!(
        from_main,
        BTreeSet::from(
            [
                "c1.cts",
                "c2.d.cts",
                "m1.mts",
                "m2.d.mts",
                "plain.mts",
                "both.ts",
                "view.tsx",
                "sub/inner.ts",
            ]
            .map(String::from)
        )
    );
    // `./only-ts.cjs`, `./only-cjs.js`, `./vue-twin.vue`, `./tsx-only.ts`: no substitution.
    assert!(!edges.iter().any(|(f, _)| f == "misses.ts"));
    assert_eq!(fx.file("misses.ts").unresolved, 4);
}

#[test]
fn reexport_chains_and_cycles() {
    // knip packages/knip/test/re-exports/deep.test.ts (seven files alternating `export *`
    // and `export { x } from`) and recursive.test.ts (`export * as default` of itself, an
    // `export *` cycle): followed to the end, and the cycles end.
    let (_, edges) = case_edges("chains");
    assert!(edges.contains(&edge("1-entry.ts", "7-my-module.ts")));
    assert!(edges.contains(&edge("user.ts", "cycle-b.ts")));
    // `missing` is declared nowhere: the import stays on the barrel it names.
    assert!(edges.contains(&edge("user.ts", "cycle-a.ts")));
    assert!(edges.contains(&edge("user.ts", "self.ts")));
}

#[test]
fn paths_without_base_url_are_relative_to_their_tsconfig() {
    // dependency-cruiser test/extract/resolve/index.tsconfig.spec.mjs:281
    // (__mocks__/ts-config-paths-without-baseurl).
    let (_, edges) = case_edges("nested_paths");
    assert_eq!(
        edges,
        BTreeSet::from([edge("repro/src/a.ts", "repro/src/b.ts")])
    );
}

#[test]
fn jsconfig_base_url() {
    // A JavaScript project's `jsconfig.json` sets `baseUrl` as a `tsconfig.json` would.
    let (_, edges) = case_edges("jsconfig");
    assert_eq!(edges, BTreeSet::from([edge("main.js", "src/b.js")]));
}

#[test]
fn a_missing_module_counts_once() {
    // Not once per name it imports.
    let (fx, _) = case_edges("missing");
    assert_eq!(fx.file("main.ts").unresolved, 2);
}
