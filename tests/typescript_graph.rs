//! The TypeScript dependency graph of a small project (tests/fixtures/typescript), edge by
//! edge.

mod common;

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
