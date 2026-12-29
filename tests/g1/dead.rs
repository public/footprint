//! Dead code: what the roots of a program do not reach, by confidence; what they must reach
//! (format strings, serde strings, macros, trait impls, API of a library, entry points).

use std::path::PathBuf;

use footprint::dead::{self, sweep::Packaging};
use footprint::measure::FileMetrics;
use footprint::walk::measure_all;

/// Measures the files (path, text) in a fresh directory and sweeps; returns the dead names
/// as `name:confidence` and the test-only names, sorted.
fn run(tag: &str, files: &[(&str, &str)], cfg: dead::Config) -> (Vec<String>, Vec<String>) {
    run_from(tag, files, cfg, false)
}

/// `inside`: the paths as they are when fp runs from inside the directory (`fp .` there).
fn run_from(
    tag: &str,
    files: &[(&str, &str)],
    cfg: dead::Config,
    inside: bool,
) -> (Vec<String>, Vec<String>) {
    let dir: PathBuf = std::env::temp_dir().join(format!("fp-dead-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in files {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let (mut m, skipped) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let pack = Packaging::read(&dir);
    assert!(skipped.is_empty(), "{skipped:?}");
    let sources = files
        .iter()
        .filter(|(n, _)| {
            matches!(
                PathBuf::from(n).extension().and_then(|e| e.to_str()),
                Some(
                    "py" | "pyi"
                        | "rs"
                        | "ts"
                        | "tsx"
                        | "mts"
                        | "cts"
                        | "js"
                        | "jsx"
                        | "mjs"
                        | "cjs"
                        | "go"
                )
            )
        })
        .count();
    assert_eq!(m.len(), sources);
    if inside {
        let prefix = format!("{}/", dir.display());
        for f in &mut m {
            f.path = f.path.strip_prefix(&prefix).unwrap().to_string();
        }
    }
    dead::find(&mut m, &cfg, &pack);
    // The sweep reads the Cargo.toml files of the tree (for the build scripts).
    let _ = std::fs::remove_dir_all(&dir);
    out(&m)
}

fn out(m: &[FileMetrics]) -> (Vec<String>, Vec<String>) {
    let mut d: Vec<String> = m
        .iter()
        .flat_map(|f| f.dead.iter())
        .map(|x| {
            format!(
                "{}:{}",
                x.name,
                format!("{:?}", x.confidence).to_lowercase()
            )
        })
        .collect();
    let mut t: Vec<String> = m
        .iter()
        .flat_map(|f| f.test_only.iter())
        .map(|x| x.name.clone())
        .collect();
    d.sort();
    t.sort();
    (d, t)
}

fn go(tag: &str, files: &[(&str, &str)]) -> Vec<String> {
    run(tag, files, dead::Config::default()).0
}

#[test]
fn python_two_dead_functions_calling_each_other_are_both_dead() {
    let d = go(
        "py-cycle",
        &[(
            "app.py",
            "def a():\n    return _b()\n\n\ndef _b():\n    return a()\n\n\ndef used():\n    return 1\n\n\nif __name__ == \"__main__\":\n    used()\n",
        )],
    );
    assert_eq!(d, ["_b:high", "a:medium"]);
}

#[test]
fn python_method_is_not_reached_by_a_bare_call_of_its_name() {
    let src = "class C:\n    def go(self):\n        return 1\n\n\ndef go():\n    return 2\n\n\ndef main():\n    C()\n    return go()\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let d = go("py-meth", &[("app.py", src)]);
    // The bare call reaches the function; the method of a live class is dead, with the name in use.
    assert_eq!(d, ["go:medium"]);
}

#[test]
fn python_entry_hook_and_string_names() {
    let src = "import registry\n\n\n@registry.register\ndef hooked():\n    return 1\n\n\n@property\ndef plain():\n    return 2\n\n\ndef by_string():\n    return 3\n\n\nTABLE = \"by_string\"\n\n\nif __name__ == \"__main__\":\n    pass\n";
    let d = go("py-hook", &[("app.py", src)]);
    // The hook is a root; the string makes the name only a possible use; `plain` is nothing.
    assert_eq!(d, ["TABLE:medium", "by_string:low", "plain:medium"]);
}

#[test]
fn python_library_api_is_all_and_the_rest_is_dead() {
    let files = [
        (
            "pkg/__init__.py",
            "__all__ = [\"shown\"]\n\nfrom .m import shown\n",
        ),
        (
            "pkg/m.py",
            "def shown():\n    return _inner()\n\n\ndef _inner():\n    return 1\n\n\ndef hidden():\n    return 2\n",
        ),
    ];
    let d = go("py-lib", &files);
    assert_eq!(d, ["hidden:high"]);
}

#[test]
fn python_tests_reach_but_do_not_keep_alive() {
    let files = [
        (
            "app.py",
            "def only_tests():\n    return 1\n\n\ndef main():\n    return 2\n\n\nif __name__ == \"__main__\":\n    main()\n",
        ),
        (
            "test_app.py",
            "from app import only_tests\n\n\ndef test_it():\n    assert only_tests() == 1\n",
        ),
    ];
    let (d, t) = run("py-test", &files, dead::Config::default());
    assert!(d.is_empty(), "{d:?}");
    assert_eq!(t, ["only_tests"]);
}

#[test]
fn python_override_of_an_outside_base_is_reached_with_its_class() {
    let src = "import threading\n\n\nclass W(threading.Thread):\n    def run(self):\n        return 1\n\n\ndef main():\n    W().start()\n\n\nif __name__ == \"__main__\":\n    main()\n";
    assert!(go("py-over", &[("app.py", src)]).is_empty());
}

#[test]
fn config_roots_and_kind() {
    let src = "def exported():\n    return 1\n\n\ndef main():\n    return 2\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let cfg = dead::Config {
        roots: vec!["app.py::exported".into()],
        kind: None,
    };
    assert!(run("cfg", &[("app.py", src)], cfg).0.is_empty());
    assert_eq!(go("cfg0", &[("app.py", src)]), ["exported:medium"]);
}

// ---- Rust ----

const LIB: &str = "pub mod api;\nmod inner;\n";

#[test]
fn rust_format_string_names_a_constant() {
    let src = "const WIDTH: usize = 4;\nconst UNUSED: usize = 5;\nfn main() {\n    println!(\"{:WIDTH$}\", 1);\n}\n";
    assert_eq!(go("rs-fmt", &[("src/main.rs", src)]), ["UNUSED:high"]);
}

#[test]
fn rust_serde_string_and_macro_tokens_use_a_name() {
    let src = "fn dflt() -> u8 { 1 }\nfn viamac() -> u8 { 2 }\nfn nothing() -> u8 { 3 }\nstruct S { #[serde(default = \"dflt\")] x: u8 }\nfn main() {\n    let _ = vec![viamac()];\n    let _ = S { x: 0 };\n}\n";
    assert_eq!(go("rs-serde", &[("src/main.rs", src)]), ["nothing:high"]);
}

#[test]
fn rust_trait_impl_is_reached_with_its_type_and_not_without() {
    let src = "struct Live;\nstruct Gone;\ntrait T { fn f(&self); }\nimpl T for Live { fn f(&self) {} }\nimpl T for Gone { fn f(&self) {} }\nfn main() {\n    let _ = Live;\n}\n";
    let d = go("rs-trait", &[("src/main.rs", src)]);
    // The dead type is one finding; its trait method is part of it.
    assert_eq!(d, ["Gone:high"]);
}

#[test]
fn rust_cfg_test_and_test_attr_are_tests_not_dead() {
    let src = "fn used() {}\nfn main() { used(); }\n\n#[cfg(test)]\nfn only_for_tests() {}\n\n#[cfg(test)]\nmod tests {\n    fn helper() {}\n    #[test]\n    fn t() { helper(); }\n}\n";
    assert!(go("rs-test", &[("src/main.rs", src)]).is_empty());
}

#[test]
fn rust_allow_dead_code_is_still_reported_but_marked() {
    let src = "#[allow(dead_code)]\nfn legacy() {}\nfn main() {}\n";
    let (m, _) = {
        let dir = std::env::temp_dir().join(format!("fp-dead-allow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), src).unwrap();
        let r = measure_all(
            std::slice::from_ref(&dir),
            &[],
            &footprint::testcode::TestRules::default(),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        r
    };
    let mut m = m;
    dead::find(&mut m, &dead::Config::default(), &Packaging::default());
    let f = &m[0];
    assert_eq!(f.dead.len(), 1);
    assert!(f.dead[0].allowed);
}

#[test]
fn rust_library_pub_api_is_a_root_binary_pub_is_not() {
    let api = "pub fn exported() {}\nfn private() {}\n";
    let files = [
        ("src/lib.rs", LIB),
        ("src/api.rs", api),
        ("src/inner.rs", "pub fn hidden() {}\n"),
    ];
    let d = go("rs-lib", &files);
    assert_eq!(d, ["hidden:high", "private:high"]);
    let bin = [
        ("src/main.rs", "mod api;\nfn main() {}\n"),
        ("src/api.rs", "pub fn exported() {}\n"),
    ];
    assert_eq!(go("rs-bin", &bin), ["exported:medium"]);
}

#[test]
fn rust_build_script_and_examples_are_roots() {
    let files = [
        ("src/main.rs", "fn main() { }\n"),
        ("build.rs", "fn helper() {}\nfn main() {}\n"),
        ("examples/e.rs", "fn only_here() {}\nfn main() {}\n"),
    ];
    assert!(go("rs-side", &files).is_empty());
}

#[test]
fn rust_no_mangle_is_a_root() {
    let src = "#[no_mangle]\npub extern \"C\" fn exported() {}\nfn main() {}\n";
    assert!(go("rs-mangle", &[("src/main.rs", src)]).is_empty());
}

// ---- scripts without an extension ----

fn with_scripts(tag: &str, files: &[(&str, &str)]) -> (Vec<String>, usize, usize) {
    let dir: PathBuf = std::env::temp_dir().join(format!("fp-dead-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in files {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let (mut m, _, bare) = footprint::walk::measure_all_and_bare(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
        None,
    )
    .unwrap();
    let mut pack = Packaging::read(&dir);
    pack.scripts = dead::scripts::read(&bare);
    let _ = std::fs::remove_dir_all(&dir);
    let (measured, scripts) = (m.len(), pack.scripts.count);
    dead::find(&mut m, &dead::Config::default(), &pack);
    (out(&m).0, measured, scripts)
}

#[test]
fn shebang_script_without_extension_is_an_entry_point_and_is_not_measured() {
    let files = [
        (
            "mh.py",
            "def used_by_script():\n    return 1\n\n\ndef used_by_nested():\n    return 2\n\n\ndef nobody():\n    return 3\n",
        ),
        (
            "tool",
            "#!/usr/bin/env python3\nfrom mh import used_by_script\n\nprint(used_by_script())\n",
        ),
        (
            "sub/nested",
            "#!/usr/bin/python\nimport sys\nsys.path.insert(0, \"..\")\nimport mh\n\nprint(mh.used_by_nested())\n",
        ),
        ("run.sh", "#!/bin/sh\necho nobody\n"),
        ("notes", "nobody\n"),
    ];
    let (d, measured, scripts) = with_scripts("shebang", &files);
    // Only mh.py is measured; the two scripts are read; `nobody` is still dead.
    assert_eq!((measured, scripts), (1, 2));
    assert_eq!(d, ["nobody:medium"]);
}

#[test]
fn a_script_that_imports_under_another_name_uses_the_original() {
    let files = [
        (
            "mh.py",
            "def helper():\n    return 1\n\n\ndef other():\n    return 2\n\n\ndef nobody():\n    return 3\n",
        ),
        (
            "tool",
            "#!/usr/bin/env python3\nfrom mh import helper as h\nimport mh as m\n\nprint(h(), m.other())\n",
        ),
    ];
    let (d, _, scripts) = with_scripts("script-alias", &files);
    assert_eq!(scripts, 1);
    assert_eq!(d, ["nobody:medium"]);
}

#[test]
fn rust_associated_type_in_an_impl_is_not_a_definition() {
    let src = "trait B { type Data; }\nstruct S;\nimpl B for S { type Data = u8; }\nfn main() { let _: Option<&dyn B<Data = u8>> = None; let _ = S; }\n";
    assert!(go("rs-assoc", &[("src/main.rs", src)]).is_empty());
}

#[test]
fn rust_attribute_arguments_use_names() {
    let src = "fn msg(x: u8) -> String { x.to_string() }\nfn other() {}\n#[derive(Debug)]\n#[error(\"{}\", msg(.0))]\nstruct E(u8);\nfn main() { let _ = E(1); }\n";
    assert_eq!(go("rs-attr", &[("src/main.rs", src)]), ["other:high"]);
}

#[test]
fn python_class_attributes_and_loop_variables_are_not_definitions() {
    // `protocol_version` of a handler and a variable set in a loop: not reported, not measured.
    let src = "import http.server\n\n\nclass H(http.server.BaseHTTPRequestHandler):\n    protocol_version = \"HTTP/1.1\"\n\n    def do_GET(self):\n        return 1\n\n\nfor i in range(3):\n    last = i\n\n\nif __name__ == \"__main__\":\n    H\n";
    assert!(go("py-attr", &[("app.py", src)]).is_empty());
}

#[test]
fn python_all_names_are_roots_even_in_an_application() {
    let src = "__all__ = [\"listed\"]\n\n\ndef listed():\n    return 1\n\n\nif __name__ == \"__main__\":\n    pass\n";
    assert!(go("py-all", &[("app.py", src)]).is_empty());
}

#[test]
fn python_a_class_with_a_base_that_has_an_outside_base_is_reached_with_all_its_methods() {
    let src = "import threading\n\n\nclass A(threading.Thread):\n    pass\n\n\nclass B(A):\n    def run(self):\n        return 1\n\n\ndef main():\n    B()\n\n\nif __name__ == \"__main__\":\n    main()\n";
    assert!(go("py-inherit", &[("app.py", src)]).is_empty());
}

// ---- rework: aliases, trait items, headers ----

#[test]
fn python_import_alias_is_a_use_of_the_original() {
    let files = [
        (
            "m.py",
            "def shown():\n    return 1\n\n\ndef unused():\n    return 2\n",
        ),
        (
            "app.py",
            "from m import shown as s\n\n\ndef main():\n    return s()\n\n\nif __name__ == \"__main__\":\n    main()\n",
        ),
    ];
    assert_eq!(go("py-alias", &files), ["unused:medium"]);
}

#[test]
fn python_an_import_alone_is_not_a_use() {
    let files = [
        ("m.py", "def shown():\n    return 1\n"),
        (
            "app.py",
            "from m import shown as s\n\n\nif __name__ == \"__main__\":\n    pass\n",
        ),
    ];
    assert_eq!(go("py-import-only", &files), ["shown:medium"]);
}

#[test]
fn rust_use_alias_is_a_use_of_the_original() {
    let src = "mod x { pub struct Foo; impl Foo { pub fn new() -> u8 { 1 } } }\nuse x::Foo as Bar;\nfn main() { let _ = Bar::new(); }\n";
    assert!(go("rs-alias", &[("src/main.rs", src)]).is_empty());
}

#[test]
fn rust_associated_const_of_a_trait_impl_is_reached_with_the_type() {
    let src = "struct S;\nstruct Gone;\nimpl ext::NamedService for S { const NAME: &'static str = \"x\"; }\nimpl ext::NamedService for Gone { const NAME: u8 = helper(); }\nconst fn helper() -> u8 { 1 }\nfn main() { let _ = S; }\n";
    // `NAME` of the live type is reached; the dead type is one finding, and what only its
    // constant uses is dead too.
    assert_eq!(
        go("rs-assoc-const", &[("src/main.rs", src)]),
        ["Gone:high", "helper:high"]
    );
}

#[test]
fn rust_impl_of_a_foreign_trait_for_a_foreign_type_is_reached() {
    let src = "struct Mine;\nimpl PartialEq<Mine> for String { fn eq(&self, _o: &Mine) -> bool { true } }\nimpl From<Mine> for std::io::Error { fn from(_m: Mine) -> Self { todo!() } }\ntrait Local {}\nimpl<T: Local> ext::Outside for T { fn outside(&self) {} }\nfn main() { let _ = Mine; }\n";
    let d = go("rs-foreign", &[("src/main.rs", src)]);
    // `Local` is used by the bound of the header.
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn rust_bounds_and_where_clauses_of_an_impl_header_are_uses() {
    let src = "trait Marker {}\ntrait Other {}\nstruct A;\nstruct W<T>(T);\nimpl Marker for A {}\nimpl<T: Marker> W<T> { fn f(&self) {} }\nimpl<T> W<T> where T: Other { fn g(&self) {} }\nimpl Other for A {}\nfn main() { let w = W(A); w.f(); w.g(); }\n";
    assert!(go("rs-header", &[("src/main.rs", src)]).is_empty());
}

#[test]
fn python_only_the_package_roots_all_narrows_the_api() {
    let files = [
        ("pyproject.toml", "[project]\nname = \"p\"\n"),
        ("pkg/__init__.py", "from .m import shown\n"),
        ("pkg/m.py", "def shown():\n    return 1\n"),
        (
            "pkg/sub/__init__.py",
            "__all__ = [\"inner\"]\n\nfrom .x import inner\n",
        ),
        ("pkg/sub/x.py", "def inner():\n    return 1\n"),
    ];
    // The root has no `__all__`: every public name is API, the subpackage's list narrows nothing.
    assert!(go("py-root-all", &files).is_empty());
}

#[test]
fn python_a_library_with_packaging_and_one_script_stays_a_library() {
    let files = [
        ("pyproject.toml", "[project]\nname = \"p\"\n"),
        ("pkg/__init__.py", "from .m import shown\n"),
        (
            "pkg/m.py",
            "def shown():\n    return 1\n\n\ndef _hidden():\n    return 2\n",
        ),
        ("tools/run", "#!/usr/bin/env python3\nprint(1)\n"),
    ];
    let (d, _, scripts) = with_scripts("py-lib-script", &files);
    assert_eq!(scripts, 1);
    assert_eq!(d, ["_hidden:high"]);
}

#[test]
fn rust_const_underscore_extern_statics_and_cfg_test_use_are_not_dead() {
    let src = "const _: () = assert!(true);\nextern \"C\" {\n    static environ: *const u8;\n    fn getpid() -> i32;\n}\n#[cfg(test)]\nuse std::fmt::Debug;\nfn main() {}\n";
    let d = go("rs-misc", &[("src/main.rs", src)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn rust_dead_type_with_an_inherent_impl_is_one_finding_and_its_methods_lines_count() {
    let src =
        "struct Dead;\nimpl Dead {\n    fn a(&self) {}\n    fn b(&self) {}\n}\nfn main() {}\n";
    let dir = std::env::temp_dir().join(format!("fp-dead-inh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), src).unwrap();
    let (mut m, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    dead::find(&mut m, &dead::Config::default(), &Packaging::default());
    assert_eq!(m[0].dead_definitions, Some(1));
    assert_eq!(m[0].dead[0].name, "Dead");
    // The struct's line and its two methods' lines, of the six code lines.
    assert_eq!(m[0].dead_density, Some(0.5));
}

#[test]
fn config_errors_name_the_key() {
    let bad_kind = dead::Config {
        roots: vec![],
        kind: Some("libary".into()),
    };
    let e = bad_kind.check().unwrap_err().to_string();
    assert!(e.contains("[dead] kind") && e.contains("libary"), "{e}");
    let bad_glob = dead::Config {
        roots: vec!["src/[a.py::f".into()],
        kind: None,
    };
    let e = bad_glob.check().unwrap_err().to_string();
    assert!(e.contains("[dead] roots") && e.contains("src/[a.py"), "{e}");
    assert!(dead::Config::default().check().is_ok());
}

#[test]
fn rust_a_bin_target_finds_its_modules_beside_it() {
    let files = [
        (
            "src/bin/x.rs",
            "mod helper;\nfn main() { helper::used(); }\n",
        ),
        (
            "src/bin/helper/mod.rs",
            "pub fn used() {}\npub fn unused() {}\n",
        ),
    ];
    assert_eq!(go("rs-bin-mod", &files), ["unused:medium"]);
}

#[test]
fn rust_shared_test_helper_links_to_its_tests_and_production() {
    let dir = std::env::temp_dir().join(format!("fp-dead-shared-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("src/lib.rs", "pub fn reached() {}\nfn unused() {}\n"),
        (
            "tests/common/mod.rs",
            "use sample::reached;\npub fn helper() { reached(); }\n",
        ),
        (
            "tests/first.rs",
            "mod common;\n#[test] fn first() { common::helper(); }\n",
        ),
        (
            "tests/second.rs",
            "mod common;\n#[test] fn second() { common::helper(); }\n",
        ),
    ] {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let (mut files, skipped) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    let index = |suffix: &str| files.iter().position(|f| f.path.ends_with(suffix)).unwrap();
    let common = index("tests/common/mod.rs");
    let first = index("tests/first.rs");
    let second = index("tests/second.rs");
    let lib = index("src/lib.rs");
    let graph = footprint::graph::build(&files, 2, &footprint::config::Config::default().tests);
    assert!(graph.files[first].dependencies.contains(&common));
    assert!(graph.files[second].dependencies.contains(&common));
    assert!(graph.files[common].dependencies.contains(&lib));
    let cfg = dead::Config {
        kind: Some("application".into()),
        roots: vec![],
    };
    dead::find(&mut files, &cfg, &Packaging::read(&dir));
    assert!(files[common].dead.is_empty(), "{:?}", files[common].dead);
    assert_eq!(
        files[lib]
            .dead
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        ["unused"]
    );
    assert_eq!(
        files[lib]
            .test_only
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        ["reached"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn python_names_of_the_roots_all_are_roots_in_an_application_too() {
    let files = [
        (
            "pkg/__init__.py",
            "__all__ = [\"Exported\"]\n\nfrom .m import Exported\n",
        ),
        (
            "pkg/m.py",
            "class Exported:\n    pass\n\n\nclass Other:\n    pass\n",
        ),
        ("pkg/__main__.py", "print(1)\n"),
    ];
    assert_eq!(go("py-all-app", &files), ["Other:medium"]);
}

#[test]
fn python_an_alias_re_exported_under_a_new_name_is_followed_across_files() {
    let files = [
        (
            "m.py",
            "def shown():\n    pass\n\n\ndef unused():\n    pass\n",
        ),
        ("compat.py", "from m import shown as s\n"),
        ("app.py", "from compat import s\n\ns()\n"),
        ("__main__.py", "import app\n"),
    ];
    assert_eq!(go("py-alias-chain", &files), ["unused:medium"]);
}

#[test]
fn python_a_chain_of_two_aliases_is_followed() {
    let files = [
        ("m.py", "def shown():\n    pass\n"),
        ("a.py", "from m import shown as s\n"),
        ("b.py", "from a import s as t\n"),
        ("app.py", "from b import t\n\nt()\n"),
    ];
    assert_eq!(go("py-alias-chain2", &files), Vec::<String>::new());
}

#[test]
fn rust_a_use_alias_is_followed_across_files() {
    let files = [
        ("src/main.rs", "mod a;\nmod x;\nfn main() { a::go(); }\n"),
        ("src/x.rs", "pub fn shown() {}\npub fn unused() {}\n"),
        (
            "src/a.rs",
            "pub(crate) use crate::x::shown as display;\npub fn go() { crate::a::display(); }\n",
        ),
    ];
    assert_eq!(go("rs-alias-file", &files), ["unused:medium"]);
}

#[test]
fn python_a_library_root_import_under_a_public_name_is_api() {
    for all in ["", "__all__ = [\"run\"]\n"] {
        let files = [
            (
                "pkg/__init__.py",
                format!("{all}from ._core import _run as run\n"),
            ),
            (
                "pkg/_core.py",
                "def _run():\n    pass\n\n\ndef _other():\n    pass\n".to_string(),
            ),
        ];
        let f: Vec<(&str, &str)> = files.iter().map(|(a, b)| (*a, b.as_str())).collect();
        let config = dead::Config {
            roots: vec![],
            kind: Some("library".into()),
        };
        assert_eq!(
            run("py-root-alias", &f, config).0,
            ["_other:high"],
            "all={all:?}"
        );
    }
}

#[test]
fn python_a_tests_init_is_not_the_package_root() {
    let files = [
        ("tests/__init__.py", ""),
        ("tests/test_a.py", "def test_x():\n    pass\n"),
        (
            "src/pkg/__init__.py",
            "__all__ = [\"shown\"]\n\nfrom .m import shown\n",
        ),
        (
            "src/pkg/m.py",
            "def shown():\n    pass\n\n\ndef hidden():\n    pass\n",
        ),
    ];
    // The library stays a library (its root has an `__all__`), and only `shown` is API.
    assert_eq!(go("py-tests-init", &files), ["hidden:high"]);
}

#[test]
fn python_each_package_root_narrows_only_its_own_package() {
    let files = [
        (
            "a/__init__.py",
            "__all__ = [\"one\"]\n\nfrom .m import one\n",
        ),
        ("a/m.py", "def one():\n    pass\n\n\ndef two():\n    pass\n"),
        ("b/__init__.py", ""),
        ("b/n.py", "def public_b():\n    pass\n"),
    ];
    assert_eq!(go("py-two-packages", &files), ["two:high"]);
}

#[test]
fn python_an_all_in_a_tests_init_does_not_make_an_application_a_library() {
    let files = [
        ("tests/__init__.py", "__all__ = [\"x\"]\n"),
        ("pkg/__init__.py", ""),
        ("pkg/m.py", "def public():\n    pass\n"),
    ];
    assert_eq!(go("py-tests-all", &files), ["public:medium"]);
}

#[test]
fn rust_public_items_of_an_impl_of_a_re_exported_type_are_api() {
    let files = [
        ("src/lib.rs", "mod raw;\npub use raw::Raw;\n"),
        (
            "src/raw.rs",
            "pub struct Raw;\nimpl Raw {\n    pub const A: u8 = 1;\n    pub fn f() {}\n    fn g() {}\n}\n",
        ),
    ];
    // `g` is private, so dead; the public const and fn are what users of `Raw` call.
    assert_eq!(go("rs-reexported-impl", &files), ["g:high"]);
}

#[test]
fn rust_a_trait_is_reached_by_a_call_of_its_method() {
    let files = [
        (
            "src/main.rs",
            "mod ext;\nuse ext::Ext;\nfn main() {\n    let _ = [1u8].iter().twice();\n}\n",
        ),
        (
            "src/ext.rs",
            "pub(crate) trait Ext: Iterator {\n    fn twice(self) -> u8\n    where\n        Self: Sized,\n    {\n        2\n    }\n}\nimpl<I: Iterator> Ext for I {}\npub(crate) trait Idle {\n    fn never(self);\n}\n",
        ),
    ];
    assert_eq!(go("rs-trait-by-method", &files), ["Idle:high"]);
}

#[test]
fn rust_an_underscore_name_is_written_to_be_unused() {
    let files = [(
        "src/main.rs",
        "fn _assert_object(_b: &dyn std::fmt::Debug) {}\nfn _t() {}\nfn gone() {}\nfn main() {}\n",
    )];
    assert_eq!(go("rs-underscore", &files), ["gone:high"]);
}

#[test]
fn python_a_package_measured_from_inside_gives_the_same_items_as_from_outside() {
    let body = [
        (
            "__init__.py",
            "__all__ = [\"shown\"]\n\nfrom .m import shown\n",
        ),
        (
            "m.py",
            "def shown():\n    pass\n\n\ndef hidden():\n    pass\n",
        ),
        ("sub/__init__.py", ""),
        ("sub/n.py", "def inner():\n    pass\n"),
    ];
    let inside = run_from("py-inside", &body, dead::Config::default(), true).0;
    let outer: Vec<(String, &str)> = body.iter().map(|(n, t)| (format!("pkg/{n}"), *t)).collect();
    let outer: Vec<(&str, &str)> = outer.iter().map(|(n, t)| (n.as_str(), *t)).collect();
    let outside = go("py-outside", &outer);
    assert_eq!(inside, outside);
    assert_eq!(inside, ["hidden:high", "inner:high"]);
}

#[test]
fn a_second_load_from_the_cache_has_its_facts_and_gives_the_same_items() {
    let dir: PathBuf = std::env::temp_dir().join(format!("fp-dead-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("m.py"),
        "def used():\n    pass\n\n\ndef unused():\n    pass\n\n\nused()\n",
    )
    .unwrap();
    let cache = footprint::walk::Cache::default();
    let mut seen = Vec::new();
    for _ in 0..2 {
        let (mut m, _) = footprint::walk::measure_all_cached(
            std::slice::from_ref(&dir),
            &[],
            &footprint::testcode::TestRules::default(),
            Some(&cache),
        )
        .unwrap();
        assert!(m.iter().all(|f| f.dead_facts.is_some()));
        dead::find(&mut m, &dead::Config::default(), &Packaging::read(&dir));
        assert!(
            m.iter().all(|f| f.dead_facts.is_none()),
            "facts are given back"
        );
        seen.push(out(&m));
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(cache.len(), 1);
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0].0, ["unused:medium"]);
}

// ---- configured entry points ----

#[test]
fn python_entry_points_of_the_packaging_files_are_roots() {
    let pkg = "def main():\n    return 1\n\n\ndef cli():\n    return 2\n\n\nclass App:\n    def run(self):\n        return 3\n\n\ndef nobody():\n    return 4\n";
    for (tag, name, text) in [
        (
            "ep-pyproject",
            "pyproject.toml",
            "[project]\nname = \"p\"\n[project.scripts]\np-cli = \"pkg:main\"\n[project.entry-points.\"p.plugins\"]\nx = \"pkg.mod:App.run [extra]\"\n[tool.poetry.scripts]\nq = \"pkg:cli\"\n",
        ),
        (
            "ep-setup-cfg",
            "setup.cfg",
            "[options.entry_points]\nconsole_scripts =\n    p-cli = pkg:main\n    q = pkg:cli [extra]\np.plugins =\n    x = pkg.mod:App.run\n",
        ),
        (
            "ep-setup-py",
            "setup.py",
            "from setuptools import setup\nsetup(name='p', entry_points={'console_scripts': ['p-cli = pkg:main', 'q=pkg:cli'], 'p.plugins': ['x = pkg.mod:App.run']})\n",
        ),
    ] {
        let d = go(tag, &[(name, text), ("pkg/__init__.py", pkg)]);
        assert_eq!(d, ["nobody:medium"], "{tag}");
    }
}

#[test]
fn python_public_methods_of_an_exported_private_class_are_api() {
    let d = go(
        "py-private-class-exported",
        &[
            ("pyproject.toml", "[project]\nname = \"p\"\n"),
            ("pkg/__init__.py", "from ._core import _Widget as Widget\n"),
            (
                "pkg/_core.py",
                "class _Widget:\n    def render(self):\n        return 1\n\n    def _inner(self):\n        return 2\n\n\nclass _Hidden:\n    def show(self):\n        return 3\n",
            ),
        ],
    );
    assert_eq!(d, ["_Hidden:high", "_inner:high"]);
}

#[test]
fn python_an_alias_listed_in_all_keeps_its_original_even_with_an_underscore() {
    let d = go(
        "py-all-underscore-alias",
        &[
            ("pyproject.toml", "[project]\nname = \"p\"\n"),
            (
                "pkg/__init__.py",
                "from ._core import _run as _private\nfrom ._core import _other as _not_listed\n\n__all__ = [\"_private\"]\n",
            ),
            (
                "pkg/_core.py",
                "def _run():\n    return 1\n\n\ndef _other():\n    return 2\n",
            ),
        ],
    );
    assert_eq!(d, ["_other:high"]);
}

#[test]
fn rust_a_pub_glob_reexport_makes_the_pub_items_of_that_module_api() {
    let d = go(
        "rs-glob",
        &[
            (
                "src/lib.rs",
                "mod raw;\nmod hidden;\nmod far;\nmod deeper;\nmod plain;\nmod quiet;\npub use raw::*;\nuse plain::*;\npub fn api() {\n    helper();\n}\n",
            ),
            (
                "src/raw.rs",
                "pub use deeper::*;\n\npub struct Foo;\n\npub fn bar() {\n    let _ = Foo;\n}\n\nfn private_one() {}\n",
            ),
            ("src/deeper.rs", "pub use raw::*;\n\npub fn deep() {}\n"),
            (
                "src/plain.rs",
                "pub fn helper() {}\n\npub fn not_exported() {}\n",
            ),
            ("src/quiet.rs", "pub fn nobody_reexports() {}\n"),
            // A glob in a module the crate does not export exports nothing.
            ("src/hidden.rs", "pub use far::*;\n"),
            ("src/far.rs", "pub fn far_fn() {}\n"),
        ],
    );
    assert_eq!(
        d,
        [
            "far_fn:high",
            "nobody_reexports:high",
            "not_exported:high",
            "private_one:high"
        ]
    );
}

#[test]
fn python_module_level_dunder_functions_are_hooks() {
    let d = go(
        "py-module-dunder",
        &[
            ("pyproject.toml", "[project]\nname = \"p\"\n"),
            (
                "pkg/__init__.py",
                "def __getattr__(name):\n    raise AttributeError(name)\n\n\ndef __dir__():\n    return []\n\n\ndef _plain():\n    pass\n",
            ),
        ],
    );
    assert_eq!(d, ["_plain:high"]);
}

#[test]
fn python_classes_derived_from_testcase_are_test_code() {
    let (d, only) = run(
        "py-testcase",
        &[(
            "scripts/release_tests.py",
            "import unittest\n\n\nclass Base(unittest.TestCase):\n    def helper(self):\n        return 1\n\n\nclass TestRelease(Base):\n    def check(self):\n        return self.helper()\n\n\nclass Async(IsolatedAsyncioTestCase):\n    def one(self):\n        return 1\n\n\nclass NotATest(object):\n    def method(self):\n        return 2\n\n\ndef unused():\n    pass\n",
        )],
        dead::Config::default(),
    );
    assert_eq!(d, ["NotATest:medium", "unused:medium"]);
    // Nothing is "only tests reach it".
    assert!(only.is_empty(), "{only:?}");
}

#[test]
fn python_constants_of_a_file_nothing_imports_are_roots() {
    let consts = "html_static_path = [\"_static\"]\nunused = 1\n\n\ndef helper():\n    return 1\n";
    // Nobody imports it and it has no main guard: a tool reads its names.
    let d = go(
        "py-config-free",
        &[("docs/conf.py", consts), ("m.py", "x = 1\n")],
    );
    assert_eq!(d, ["helper:medium"]);
    // Imported by another module (by its name, as `import`, `from` or `from . import`).
    for (tag, user) in [
        (
            "py-config-import",
            "import conf\n\nprint(conf.html_static_path)\n",
        ),
        (
            "py-config-from",
            "from docs.conf import html_static_path\n\nprint(html_static_path)\n",
        ),
        (
            "py-config-pkg",
            "from docs import conf\n\nprint(conf.html_static_path)\n",
        ),
    ] {
        let d = go(tag, &[("docs/conf.py", consts), ("m.py", user)]);
        assert_eq!(d, ["helper:medium", "unused:medium"], "{tag}");
    }
    // A main guard: it is a program, its constants are its own.
    let guarded = format!("{consts}\n\nif __name__ == \"__main__\":\n    helper()\n");
    let d = go(
        "py-config-guard",
        &[("docs/conf.py", &guarded), ("m.py", "x = 1\n")],
    );
    assert_eq!(d, ["html_static_path:medium", "unused:medium"]);
}

#[test]
fn python_words_of_strings_count_only_in_a_file_that_looks_names_up() {
    let table = "TABLE = \"\"\"\nPLUS +\nMINUSEQUAL -=\n\"\"\"\n";
    let consts = "PLUS = 1\nMINUSEQUAL = 2\nOTHER = 3\n";
    let lookup = "def load(token):\n    for line in TABLE.splitlines():\n        name = line.split()[0]\n        print(getattr(token, name))\n";
    // Without a dynamic lookup in the file, the words are just text: nothing changes.
    let d = go(
        "py-words-plain",
        &[
            ("token.py", consts),
            (
                "g.py",
                &format!("import token\n\n{table}\ndef load():\n    return TABLE\n\nload()\n"),
            ),
        ],
    );
    assert_eq!(d, ["MINUSEQUAL:medium", "OTHER:medium", "PLUS:medium"]);
    // With one (`getattr` with a name that isn't a literal), the words are names it may reach: low.
    let d = go(
        "py-words-dynamic",
        &[
            ("token.py", consts),
            (
                "g.py",
                &format!("import token\n\n{table}\n{lookup}\nload(token)\n"),
            ),
        ],
    );
    assert_eq!(d, ["MINUSEQUAL:low", "OTHER:medium", "PLUS:low"]);
    // `getattr(x, "literal")` is no dynamic lookup; nor are `globals()["literal"]`.
    let fixed = "def load(token):\n    return getattr(token, \"x\"), globals()[\"y\"], globals().get(\"z\")\n\nload(1)\n";
    let d = go(
        "py-words-literal",
        &[
            ("token.py", consts),
            ("g.py", &format!("import token\n\n{table}\n{fixed}")),
        ],
    );
    assert_eq!(d, ["MINUSEQUAL:medium", "OTHER:medium", "PLUS:medium"]);
    // `globals()[name]`, `vars().get(name)` and `locals()[name]` are dynamic.
    for (tag, body) in [
        (
            "globals-sub",
            "def load(name):\n    return globals()[name]\n\nload(1)\n",
        ),
        (
            "vars-get",
            "def load(name):\n    return vars().get(name)\n\nload(1)\n",
        ),
        (
            "locals-sub",
            "def load(name):\n    return locals()[name]\n\nload(1)\n",
        ),
        (
            "setattr",
            "def load(o, name):\n    setattr(o, name, 1)\n\nload(1, 2)\n",
        ),
        (
            "hasattr",
            "def load(o, name):\n    return hasattr(o, name)\n\nload(1, 2)\n",
        ),
    ] {
        let d = go(
            tag,
            &[
                ("token.py", consts),
                ("g.py", &format!("import token\n\n{table}\n{body}")),
            ],
        );
        assert_eq!(d, ["MINUSEQUAL:low", "OTHER:medium", "PLUS:low"], "{tag}");
    }
}

#[test]
fn the_overall_has_a_dead_density_and_show_keeps_the_names_spelling() {
    let dir: PathBuf = std::env::temp_dir().join(format!("fp-dead-overall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    // Four code lines of which two are dead (a class); the test file's lines don't count.
    std::fs::write(
        dir.join("m.py"),
        "def used():\n    return 1\n\n\nclass MyClass:\n    pass\n\n\nused()\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("tests/test_m.py"),
        "def test_a():\n    assert True\n\n\ndef test_b():\n    assert True\n",
    )
    .unwrap();
    let project = footprint::project::Project::load(
        std::slice::from_ref(&dir),
        &footprint::project::Options {
            history: false,
            agents_db: None,
            clones: true,
            ..Default::default()
        },
    )
    .unwrap();
    let o = project.overview();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(o.overall.dead_definitions, Some(1));
    let m = project
        .files
        .iter()
        .find(|f| f.path.ends_with("m.py"))
        .unwrap();
    let want = f64::from(m.dead_code_lines.0) / f64::from(m.dead_code_lines.1);
    assert!(want > 0.0 && want < 1.0, "{want}");
    assert_eq!(o.overall.dead_density, Some(want));
    assert_eq!(o.overall.dead_density, m.dead_density);
    // `fp show`: the name keeps its spelling, only the confidence is lower case.
    let id = footprint::show::find(&project.files, std::path::Path::new("m.py"))
        .or_else(|| project.files.iter().position(|f| f.path.ends_with("m.py")))
        .unwrap();
    let text = footprint::show::text(&footprint::show::shown(&project.files, &project.graph, id));
    assert!(text.contains("MyClass (line 5, medium)"), "{text}");
}

// ---- review, round 2 ----

#[test]
fn python_a_script_that_imports_a_file_makes_it_imported() {
    let files = [
        ("docs/conf.py", "VALUE = 1\n"),
        (
            "tool",
            "#!/usr/bin/env python3\nimport conf\n\nprint(conf)\n",
        ),
    ];
    let (d, _, scripts) = with_scripts("script-imports", &files);
    assert_eq!(scripts, 1);
    assert_eq!(d, ["VALUE:medium"]);
}

#[test]
fn python_only_entry_point_values_of_the_packaging_files_are_entry_points() {
    let pkg = "def _helper():\n    pass\n";
    for (tag, name, text) in [
        (
            "ep-text-py",
            "setup.py",
            "from setuptools import setup\nsetup(name='p', description=\"Usage: _helper\")\n",
        ),
        (
            "ep-text-py-pair",
            "setup.py",
            "from setuptools import setup\nsetup(name='p', description=\"demo = pkg:_helper\")\n",
        ),
        (
            "ep-text-cfg",
            "setup.cfg",
            "[metadata]\nname = p\ndescription = Usage: _helper\n",
        ),
        (
            "ep-text-toml",
            "pyproject.toml",
            "[project]\nname = \"p\"\ndescription = \"Usage: _helper\"\n",
        ),
    ] {
        let d = go(tag, &[(name, text), ("pkg/__init__.py", pkg)]);
        assert_eq!(d, ["_helper:high"], "{tag}");
    }
}

#[test]
fn rust_only_a_plain_pub_glob_makes_items_api() {
    let d = go(
        "rs-glob-visibility",
        &[
            (
                "src/lib.rs",
                "mod raw;\nmod far;\nmod near;\nmod listed;\nmod two;\nmod named;\npub(crate) use named::hidden_fn;\npub(crate) use raw::*;\nmod hidden {\n    pub use far::*;\n}\npub mod shown {\n    pub use super::near::*;\n}\npub use listed::{*};\npub use two::{*, Thing};\npub fn api() {}\n",
            ),
            ("src/raw.rs", "pub fn internal() {}\n"),
            ("src/named.rs", "pub fn hidden_fn() {}\n"),
            ("src/far.rs", "pub fn far_fn() {}\n"),
            ("src/near.rs", "pub fn near_fn() {}\n"),
            ("src/listed.rs", "pub fn listed_fn() {}\n"),
            ("src/two.rs", "pub struct Thing;\n\npub fn two_fn() {}\n"),
        ],
    );
    assert_eq!(d, ["far_fn:high", "hidden_fn:high", "internal:high"]);
}

#[test]
fn python_f_strings_are_not_literals_and_one_letter_words_count() {
    let table = "TABLE = \"A B\"\n";
    let consts = "A = 1\nB = 2\nC = 3\n";
    for (tag, body) in [
        (
            "fstring-getattr",
            "def load(token, n):\n    return getattr(token, f\"{n}\")\n\nload(1, 2)\n",
        ),
        (
            "fstring-get",
            "def load(n):\n    return globals().get(f\"{n}\")\n\nload(1)\n",
        ),
    ] {
        let d = go(
            tag,
            &[
                ("token.py", consts),
                ("g.py", &format!("import token\n\n{table}\n{body}")),
            ],
        );
        assert_eq!(d, ["A:low", "B:low", "C:medium"], "{tag}");
    }
}

#[test]
fn python_a_testcase_base_imported_under_another_name_is_still_one() {
    let (d, only) = run(
        "py-testcase-alias",
        &[(
            "scripts/release_tests.py",
            "from unittest import TestCase as Base\n\n\nclass T(Base):\n    class Inner:\n        def m(self):\n            return 1\n\n\nclass NotATest(object):\n    pass\n",
        )],
        dead::Config::default(),
    );
    assert_eq!(d, ["NotATest:medium"]);
    assert!(only.is_empty(), "{only:?}");
}

#[test]
fn python_escapes_and_plain_f_strings_in_a_dynamic_file() {
    let lookup = "def load(token, n):\n    return getattr(token, n)\n\n\nload(1, 2)\n";
    // `"x\n"` holds the escape `\n`, not the word `n`; a one-letter name stays medium.
    let d = go(
        "py-escape",
        &[
            ("token.py", "t = 1\nA = 2\nB = 3\n"),
            (
                "g.py",
                &format!(
                    "import token\n\nTEXT = \"line\\n\\t\\x41\"\nTABLE = f\"A B\"\n\n{lookup}"
                ),
            ),
        ],
    );
    assert_eq!(d, ["A:low", "B:low", "t:medium"]);
}

#[test]
fn python_setup_py_entry_points_are_read_from_the_entry_points_argument() {
    let pkg = "def _main():\n    pass\n\n\ndef _helper():\n    pass\n\n\ndef _dead():\n    pass\n";
    for (tag, text) in [
        (
            "setup-const",
            "SCRIPTS = ['p-cli = pkg:_main']\nsetup(name='p', entry_points={'console_scripts': SCRIPTS})\n",
        ),
        (
            "setup-quoted-mention",
            "setup(name='p', description=\"entry_points\", entry_points={'console_scripts': ['p-cli = pkg:_main']})\n",
        ),
        (
            "setup-description-after",
            "setup(name='p', entry_points={'console_scripts': ['p-cli = pkg:_main']},\n      description=\"demo = pkg:_helper\")\n",
        ),
        (
            "setup-ini-string",
            "setup(name='p', entry_points=\"\"\"\n[console_scripts]\np-cli = pkg:_main\n\"\"\", description='x = pkg:_helper')\n",
        ),
    ] {
        let d = go(tag, &[("setup.py", text), ("pkg/__init__.py", pkg)]);
        assert_eq!(d, ["_dead:high", "_helper:high"], "{tag}");
    }
}

#[test]
fn python_named_escapes_and_raw_strings_in_a_dynamic_file() {
    let lookup = "def load(token, n):\n    return getattr(token, n)\n\n\nload(1, 2)\n";
    let d = go(
        "py-named-escape",
        &[
            ("token.py", "LATIN = 1\ntest = 2\nest = 3\n"),
            (
                "g.py",
                &format!("import token\n\nTEXT = \"\\N{{LATIN}}\"\nRAW = r\"\\test\"\n\n{lookup}"),
            ),
        ],
    );
    // `\N{LATIN}` is one escape; in a raw string the backslash is a letter of its own.
    assert_eq!(d, ["LATIN:medium", "est:medium", "test:low"]);
}

#[test]
fn python_a_method_in_a_block_of_the_class_body_is_the_class_s_method() {
    let src = "class C:\n    if __debug__:\n\n        def __post_init__(self):\n            pass\n\n    try:\n\n        def _gone(self):\n            pass\n\n    except ImportError:\n        pass\n\n\ndef main():\n    return C()\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let d = go("py-class-block", &[("app.py", src)]);
    // The dunder is reached with its class; the plain method of the try block is a dead method.
    assert_eq!(d, ["_gone:high"]);
}

#[test]
fn rust_write_and_writeln_use_write_fmt() {
    let src = "struct W;\n\nimpl W {\n    fn write_fmt(&mut self) {}\n    fn write_str(&mut self) {}\n}\n\nfn main() {\n    let mut w = W;\n    write!(w, \"x\");\n    writeln!(w);\n}\n";
    let d = go("rs-write-macro", &[("src/main.rs", src)]);
    assert_eq!(d, ["write_str:high"]);
}

#[test]
fn low_items_are_listed_but_not_counted() {
    let src = "def _hidden():\n    return 1\n\n\ndef _plain():\n    return 2\n\n\ndef main():\n    return 0\n\n\nTABLE = \"_hidden\"\n\n\ndef look(x):\n    return getattr(x, \"y\")\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let dir = std::env::temp_dir().join(format!("fp-dead-low-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.py"), src).unwrap();
    let (mut m, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    dead::find(&mut m, &dead::Config::default(), &Packaging::default());
    let f = &m[0];
    let names: Vec<_> = f
        .dead
        .iter()
        .map(|d| (d.name.as_str(), d.confidence))
        .collect();
    assert!(
        names.contains(&("_hidden", dead::Confidence::Low)),
        "{names:?}"
    );
    assert_eq!(f.dead_low, Some(1));
    // `_plain` (high), `TABLE` and `look` (medium) count; `_hidden` (low) does not, nor its lines.
    assert_eq!(f.dead_definitions, Some(3), "{names:?}");
    assert_eq!(f.dead_high.unwrap() + f.dead_medium.unwrap(), 3);
    assert_eq!(f.dead_code_lines.0, 2 + 1 + 2);
}

// ---- build scripts (note 34) ----

const PACKAGE: &str = "[package]\nname = \"x\"\nversion = \"0.1.0\"\n";

/// A crate whose build script writes `m{stem}::STEP` (the shape of wicket's migrations).
fn migrations(manifest: &str, script: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Cargo.toml", format!("{PACKAGE}{manifest}")),
        ("src/main.rs", "fn main() {}\n".to_owned()),
        (
            "src/migrations/0001_a.rs",
            "const STEP: u32 = 1;\nconst OTHER: u32 = 2;\n".to_owned(),
        ),
        ("build.rs", script.to_owned()),
    ]
}

fn go_owned(tag: &str, files: &[(&str, String)]) -> (Vec<String>, Vec<String>) {
    let f: Vec<(&str, &str)> = files.iter().map(|(a, b)| (*a, b.as_str())).collect();
    run(tag, &f, dead::Config::default())
}

const STEP_SCRIPT: &str = "fn main() {\n    let stem = \"a\";\n    \
    let _ = format!(\"    Migration {{ step: m{stem}::STEP }},\\n\");\n}\n";

#[test]
fn rust_a_build_script_string_names_what_the_generated_code_uses() {
    let (dead, test_only) = go_owned("bs-path", &migrations("", STEP_SCRIPT));
    assert_eq!(dead, ["OTHER:high"]);
    assert!(test_only.is_empty(), "{test_only:?}");
}

#[test]
fn rust_words_in_a_build_script_message_are_not_uses() {
    let script = "fn main() {\n    println!(\"cargo:warning=migrated {n} files: the STEP and the OTHER of each\");\n}\n";
    let (dead, _) = go_owned("bs-prose", &migrations("", script));
    assert_eq!(dead, ["OTHER:high", "STEP:high"]);
}

#[test]
fn rust_build_false_means_no_build_script() {
    let (dead, _) = go_owned("bs-off", &migrations("build = false\n", STEP_SCRIPT));
    assert_eq!(dead, ["OTHER:high", "STEP:high"]);
}

#[test]
fn rust_build_key_names_the_script() {
    let mut files = migrations("build = \"other.rs\"\n", STEP_SCRIPT);
    files.push((
        "other.rs",
        "fn main() { let _ = \"m{s}::OTHER\"; }\n".to_owned(),
    ));
    let (dead, _) = go_owned("bs-path-key", &files);
    // `build.rs` is no script of this crate now; `other.rs` is.
    assert_eq!(dead, ["STEP:high"]);
}

#[test]
fn rust_one_crates_build_script_does_not_help_another() {
    let files: Vec<(&str, String)> = vec![
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"a\", \"b\"]\n".to_owned(),
        ),
        ("a/Cargo.toml", PACKAGE.to_owned()),
        ("a/src/main.rs", "fn main() {}\n".to_owned()),
        ("a/build.rs", STEP_SCRIPT.to_owned()),
        ("b/Cargo.toml", PACKAGE.replace("\"x\"", "\"y\"")),
        (
            "b/src/main.rs",
            "fn main() {}\nconst STEP: u32 = 1;\n".to_owned(),
        ),
    ];
    let (dead, _) = go_owned("bs-two", &files);
    assert_eq!(dead, ["STEP:high"]);
}

#[test]
fn rust_a_type_named_in_the_middle_of_a_path_or_before_braces_is_used() {
    let script = "fn main() {\n    let _ = \"crate::Table::new()\";\n    \
        let _ = \"Record {{ a: 1 }}\";\n}\n";
    let mut files = migrations("", script);
    files.push((
        "src/types.rs",
        "struct Table;\nstruct Record;\nstruct Spare;\n".to_owned(),
    ));
    let (dead, _) = go_owned("bs-types", &files);
    assert_eq!(dead, ["OTHER:high", "STEP:high", "Spare:high"]);
}

#[test]
fn rust_a_package_inside_another_is_not_helped_by_the_outer_build_script() {
    let mut files = migrations("", STEP_SCRIPT);
    files.push(("inner/Cargo.toml", PACKAGE.replace("\"x\"", "\"inner\"")));
    files.push((
        "inner/src/main.rs",
        "fn main() {}\nconst STEP: u32 = 1;\n".to_owned(),
    ));
    let (dead, _) = go_owned("bs-nested", &files);
    assert_eq!(dead, ["OTHER:high", "STEP:high"]);
}

/// A git repository with the crate `crates/a`; runs `fp --json ARG` in `cwd`
/// (relative to the repository) and gives the dead names of the files it lists.
fn fp_dead_from(tag: &str, cwd: &str, arg: &str, manifest: &str) -> Vec<String> {
    let repo: PathBuf = std::env::temp_dir().join(format!("fp-dead-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&repo);
    std::fs::create_dir_all(&repo).unwrap();
    for (name, text) in migrations(manifest, STEP_SCRIPT) {
        let p = repo.join("crates/a").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "x",
        ],
    ] {
        let ok = std::process::Command::new("git")
            .current_dir(&repo)
            .args(args)
            .status();
        assert!(ok.unwrap().success());
    }
    let arg = arg.replace("REPO", &repo.display().to_string());
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(repo.join(cwd))
        .args(["--json", arg.as_str()])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&repo);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut names: Vec<String> = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| f["dead"].as_array().cloned().unwrap_or_default())
        .map(|d| {
            format!(
                "{}:{}",
                d["name"].as_str().unwrap(),
                d["confidence"].as_str().unwrap()
            )
        })
        .collect();
    names.sort();
    names
}

#[test]
fn rust_the_build_script_is_found_wherever_fp_starts() {
    // `STEP` is used by the script; `OTHER` is dead whichever way fp is started.
    for (cwd, arg) in [
        (".", "."),
        (".", "crates/a"),
        ("crates", "a"),
        ("crates/a", "."),
        ("crates", "REPO/crates/a"),
        ("crates/a/src", "REPO/crates/a"),
    ] {
        let dead = fp_dead_from("bs-start", cwd, arg, "");
        assert_eq!(dead, ["OTHER:high"], "cwd {cwd}, path {arg}");
    }
}

#[test]
fn rust_raw_and_raw_byte_strings_of_a_build_script_are_read_too() {
    let script = "fn main() {\n    let _ = r\"x::RAW_A\";\n    let _ = r#\"x::RAW_B \"quoted\"\"#;\n    \
        let _ = br\"x::RAW_C\";\n    let _ = r\"the RAW_D is prose \\n\";\n}\n";
    let mut files = migrations("", script);
    files.push((
        "src/types.rs",
        "const RAW_A: u8 = 1;\nconst RAW_B: u8 = 1;\nconst RAW_C: u8 = 1;\nconst RAW_D: u8 = 1;\n"
            .to_owned(),
    ));
    let (dead, _) = go_owned("bs-raw", &files);
    assert_eq!(dead, ["OTHER:high", "RAW_D:high", "STEP:high"]);
}

#[test]
fn rust_a_build_rs_with_no_manifest_above_it_is_no_script() {
    // Cargo wouldn't run it: nothing it writes is a use.
    let files: Vec<(&str, String)> = vec![
        ("src/main.rs", "fn main() {}\n".to_owned()),
        (
            "src/migrations/0001_a.rs",
            "const STEP: u32 = 1;\nconst OTHER: u32 = 2;\n".to_owned(),
        ),
        ("build.rs", STEP_SCRIPT.to_owned()),
    ];
    let (dead, _) = go_owned("bs-no-manifest", &files);
    assert_eq!(dead, ["OTHER:high", "STEP:high"]);
}

/// Two git repositories with the same tree: `crates/a` (script writing `m{stem}::STEP`, a
/// package `inner` inside it with its own `STEP`), `crates/off` (`build = false`).
/// Runs `fp --json ARGS` (`R1` and `R2` are the repositories) and gives `repo/path:name` of
/// the dead names.
fn fp_dead_two_repos(tag: &str, args: &[&str]) -> Vec<String> {
    let base: PathBuf = std::env::temp_dir().join(format!("fp-dead-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for r in ["r1", "r2"] {
        let repo = base.join(r);
        let mut files = migrations("", STEP_SCRIPT)
            .into_iter()
            .map(|(n, t)| (format!("crates/a/{n}"), t))
            .collect::<Vec<_>>();
        files.push((
            "crates/a/inner/Cargo.toml".into(),
            PACKAGE.replace("\"x\"", "\"inner\""),
        ));
        files.push((
            "crates/a/inner/src/main.rs".into(),
            "fn main() {}\nconst STEP: u32 = 1;\n".into(),
        ));
        files.push((
            "crates/off/Cargo.toml".into(),
            format!("{PACKAGE}build = false\n").replace("\"x\"", "\"off\""),
        ));
        files.push((
            "crates/off/src/main.rs".into(),
            "fn main() {}\nconst STEP: u32 = 1;\n".into(),
        ));
        files.push(("crates/off/build.rs".into(), STEP_SCRIPT.into()));
        for (name, text) in files {
            let p = repo.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        for a in [
            &["init", "-q"][..],
            &["add", "-A"],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "x",
            ],
        ] {
            let ok = std::process::Command::new("git")
                .current_dir(&repo)
                .args(a)
                .status();
            assert!(ok.unwrap().success());
        }
    }
    let args: Vec<String> = args
        .iter()
        .map(|a| {
            a.replace("R1", &base.join("r1").display().to_string())
                .replace("R2", &base.join("r2").display().to_string())
        })
        .collect();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&base)
        .arg("--json")
        .args(&args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let prefix = format!("{}/", base.display());
    let mut names: Vec<String> = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| {
            let path = f["path"].as_str().unwrap().replace(&prefix, "");
            f["dead"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |d| format!("{path}:{}", d["name"].as_str().unwrap()))
        })
        .collect();
    names.sort();
    let _ = std::fs::remove_dir_all(&base);
    names
}

#[test]
fn rust_two_repositories_in_one_run_give_what_each_gives_alone() {
    let a = fp_dead_two_repos("two-a", &["R1/crates/a"]);
    let b = fp_dead_two_repos("two-b", &["R2/crates"]);
    assert!(!a.is_empty() && !b.is_empty(), "{a:?} {b:?}");
    // The paths differ by the repository's name: the two runs name r1 and r2.
    let mut alone: Vec<String> = a.iter().chain(&b).cloned().collect();
    alone.sort();
    for order in [["R1/crates/a", "R2/crates"], ["R2/crates", "R1/crates/a"]] {
        assert_eq!(fp_dead_two_repos("two-both", &order), alone, "{order:?}");
    }
}

/// A git repository `repo` and a plain directory `plain` (in no repository), each holding the
/// crate of `migrations` (a script writing `m{stem}::STEP`). Runs `fp --json ARGS` (`@R` and `@P`
/// are the two) and gives `dir/path:name` of the dead names.
fn fp_dead_repo_and_plain(tag: &str, args: &[&str]) -> Vec<String> {
    fp_dead_repo_and_plain_in(tag, ".", args)
}

/// As `fp_dead_repo_and_plain`, run in `cwd` (below the directory that holds `repo` and `plain`);
/// the paths it names are as the run printed them, with the directory's prefix cut off.
fn fp_dead_repo_and_plain_in(tag: &str, cwd: &str, args: &[&str]) -> Vec<String> {
    let base: PathBuf = std::env::temp_dir().join(format!("fp-dead-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for d in ["repo", "plain"] {
        for (name, text) in migrations("", STEP_SCRIPT) {
            let p = base.join(d).join("crate").join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }
    for a in [
        &["init", "-q"][..],
        &["add", "-A"],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "x",
        ],
    ] {
        let ok = std::process::Command::new("git")
            .current_dir(base.join("repo"))
            .args(a)
            .status();
        assert!(ok.unwrap().success());
    }
    let args: Vec<String> = args
        .iter()
        .map(|a| {
            a.replace("@R", &base.join("repo").display().to_string())
                .replace("@P", &base.join("plain").display().to_string())
        })
        .collect();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(base.join(cwd))
        .arg("--json")
        .args(&args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let prefix = format!("{}/", base.display());
    let mut names: Vec<String> = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| {
            let path = f["path"].as_str().unwrap().replace(&prefix, "");
            f["dead"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |d| format!("{path}:{}", d["name"].as_str().unwrap()))
        })
        .collect();
    names.sort();
    let _ = std::fs::remove_dir_all(&base);
    names
}

#[test]
fn rust_a_plain_directory_beside_a_repository_has_its_build_script_read_in_either_order() {
    let a = fp_dead_repo_and_plain("plain-a", &["@R/crate"]);
    let b = fp_dead_repo_and_plain("plain-b", &["@P/crate"]);
    // Each alone: `STEP` is used by the script, `OTHER` is dead.
    assert_eq!(a, ["repo/crate/src/migrations/0001_a.rs:OTHER"]);
    assert_eq!(b, ["plain/crate/src/migrations/0001_a.rs:OTHER"]);
    let mut alone: Vec<String> = a.iter().chain(&b).cloned().collect();
    alone.sort();
    for order in [["@R/crate", "@P/crate"], ["@P/crate", "@R/crate"]] {
        assert_eq!(
            fp_dead_repo_and_plain("plain-both", &order),
            alone,
            "{order:?}"
        );
    }
}

#[test]
fn rust_a_line_continued_string_of_a_build_script_is_read_as_one_name() {
    // `"x::\` + newline + indent + `JOINED"` is the string `x::JOINED` to rustc.
    let script = "fn main() {\n    let _ = \"x::\\\n        JOINED\";\n}\n";
    let mut files = migrations("", script);
    files.push(("src/types.rs", "const JOINED: u8 = 1;\n".to_owned()));
    let (dead, _) = go_owned("bs-join", &files);
    assert_eq!(dead, ["OTHER:high", "STEP:high"]);
}

#[test]
fn rust_a_root_given_with_dotdot_is_the_root_given_by_its_plain_path() {
    // From inside the repository, `../../plain/crate` is the plain directory, not a way up from
    // `repo/crate/..` (which is the repository).
    let alone = fp_dead_repo_and_plain_in("dotdot-plain", ".", &["@P/crate"]);
    assert_eq!(alone, ["plain/crate/src/migrations/0001_a.rs:OTHER"]);
    let dead = fp_dead_repo_and_plain_in("dotdot", "repo/crate", &["../../plain/crate"]);
    assert_eq!(dead, alone);
}

/// A plain directory `o2` with a crate (manifest and build script) and, inside it, `o2/in` with
/// one of its own, beside the git repository `repo` (and a repository `o2/gr` inside `o2`);
/// runs `fp --json ARGS` with `@R` and `@O` for the repository's crate and `o2`, `@I` for
/// `o2/in` and `@G` for `o2/gr`; `@S` is the repository `o2/gs` and `@U` the repository
/// `repo/crate/sub` inside the repository's crate, both with sources only.
fn fp_dead_nested_plain(tag: &str, args: &[&str]) -> Vec<String> {
    let base: PathBuf = std::env::temp_dir().join(format!("fp-dead-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for d in [
        "repo/crate",
        "o2",
        "o2/in",
        "o2/gr",
        "o2/gs",
        "repo/crate/sub",
    ] {
        for (name, text) in migrations("", STEP_SCRIPT) {
            // `o2/in`, `o2/gs` and `repo/crate/sub` have the sources only: no manifest, no script.
            if ["o2/in", "o2/gs", "repo/crate/sub"].contains(&d)
                && (name == "Cargo.toml" || name == "build.rs")
            {
                continue;
            }
            let p = base.join(d).join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }
    for repo in ["o2/gr", "o2/gs", "repo/crate/sub", "repo"] {
        for a in [
            &["init", "-q"][..],
            &["add", "-A"],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "x",
            ],
        ] {
            let ok = std::process::Command::new("git")
                .current_dir(base.join(repo))
                .args(a)
                .status();
            assert!(ok.unwrap().success());
        }
    }
    let b = base.display().to_string();
    let args: Vec<String> = args
        .iter()
        .map(|a| {
            a.replace("@R", &format!("{b}/repo/crate"))
                .replace("@O", &format!("{b}/o2"))
                .replace("@I", &format!("{b}/o2/in"))
                .replace("@G", &format!("{b}/o2/gr"))
                .replace("@S", &format!("{b}/o2/gs"))
                .replace("@U", &format!("{b}/repo/crate/sub"))
        })
        .collect();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&base)
        .arg("--json")
        .args(&args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let prefix = format!("{b}/");
    let mut names: Vec<String> = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| {
            let path = f["path"].as_str().unwrap().replace(&prefix, "");
            f["dead"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |d| format!("{path}:{}", d["name"].as_str().unwrap()))
        })
        .collect();
    names.sort();
    let _ = std::fs::remove_dir_all(&base);
    names
}

#[test]
fn rust_nested_plain_roots_give_the_same_whichever_comes_first() {
    // `o2/in` has no manifest: as a root of its own, the search for one stops at it, so `o2`'s
    // build script doesn't reach its `STEP`. The nearest root decides, in either order.
    let a = fp_dead_nested_plain("nested-a", &["@R", "@O", "@I"]);
    let b = fp_dead_nested_plain("nested-b", &["@R", "@I", "@O"]);
    assert_eq!(a, b);
    assert!(
        a.contains(&"o2/in/src/migrations/0001_a.rs:STEP".to_owned()),
        "{a:?}"
    );
}

#[test]
fn rust_a_repository_inside_a_plain_root_gives_the_same_whichever_comes_first() {
    // `o2/gr` is a repository of its own with a manifest and a script: its `STEP` is used.
    let alone = fp_dead_nested_plain("gr-alone", &["@G"]);
    assert_eq!(alone, ["o2/gr/src/migrations/0001_a.rs:OTHER"]);
    let a = fp_dead_nested_plain("gr-a", &["@O", "@G"]);
    let b = fp_dead_nested_plain("gr-b", &["@G", "@O"]);
    assert_eq!(a, b);
    assert!(
        a.contains(&alone[0])
            && !a
                .iter()
                .any(|n| n.ends_with("gr/src/migrations/0001_a.rs:STEP"))
    );
}

/// The items of `names` under `dir/`.
fn under(names: &[String], dir: &str) -> Vec<String> {
    let prefix = format!("{dir}/");
    names
        .iter()
        .filter(|n| n.starts_with(&prefix))
        .cloned()
        .collect()
}

#[test]
fn rust_a_repository_without_a_manifest_inside_a_plain_root_gives_the_same_in_either_order() {
    // `o2/gs` is a repository with sources only: whichever root is named first, its files are
    // read with it as the top, so `o2`'s build script doesn't reach its `STEP`.
    let alone = under(&fp_dead_nested_plain("gs-alone", &["@S"]), "o2/gs");
    assert_eq!(alone.len(), 2, "{alone:?}");
    for (tag, args) in [("gs-a", ["@O", "@S"]), ("gs-b", ["@S", "@O"])] {
        let got = under(&fp_dead_nested_plain(tag, &args), "o2/gs");
        assert_eq!(got, alone, "{args:?}");
    }
}

#[test]
fn rust_a_repository_without_a_manifest_inside_another_gives_the_same_in_either_order() {
    // A submodule-like repository inside the outer repository's crate, given beside it.
    let alone = under(
        &fp_dead_nested_plain("sub-alone", &["@U"]),
        "repo/crate/sub",
    );
    assert_eq!(alone.len(), 2, "{alone:?}");
    for (tag, args) in [("sub-a", ["@R", "@U"]), ("sub-b", ["@U", "@R"])] {
        let got = under(&fp_dead_nested_plain(tag, &args), "repo/crate/sub");
        assert_eq!(got, alone, "{args:?}");
    }
}

#[test]
fn rust_a_second_root_inside_the_repository_keeps_the_repositorys_manifest() {
    // `crates/a crates/b/src`: b's manifest is above its root, and the repository's top finds it.
    let both = fp_dead_nested_plain("keep-a", &["@R", "@R/src"]);
    let alone = fp_dead_nested_plain("keep-b", &["@R"]);
    assert_eq!(both, alone);
}

const REGISTRY_BASE: &str = "class Base:\n    registry = []\n\n    def __init_subclass__(cls, **kw):\n        super().__init_subclass__(**kw)\n        Base.registry.append(cls)\n\n\nclass A(Base):\n    pass\n\n\nclass B(A):\n    pass\n\n\nclass Alone:\n    pass\n\n\ndef main():\n    return Base.registry\n";

#[test]
fn python_classes_derived_from_a_reached_hook_class_are_reached() {
    let main = format!("{REGISTRY_BASE}\n\nif __name__ == \"__main__\":\n    main()\n");
    let d = go("py-initsub", &[("app.py", &main)]);
    // `A` and `B` (a subclass of a subclass) are registered by the hook; `Alone` isn't.
    assert_eq!(d, ["Alone:medium"]);
}

#[test]
fn python_classes_derived_from_an_unreached_hook_class_stay_dead() {
    let main = "def used():\n    return 1\n\n\nif __name__ == \"__main__\":\n    used()\n";
    let d = go(
        "py-initsub-dead",
        &[("app.py", main), ("reg.py", REGISTRY_BASE)],
    );
    assert_eq!(
        d,
        [
            "A:medium",
            "Alone:medium",
            "B:medium",
            "Base:medium",
            "main:medium"
        ]
    );
}

#[test]
fn python_classes_derived_from_a_hook_class_only_tests_reach_are_test_only() {
    let main = "def used():\n    return 1\n\n\nif __name__ == \"__main__\":\n    used()\n";
    let test = "from reg import Base\n\n\ndef test_it():\n    assert Base.registry == []\n";
    let (dead, test_only) = run(
        "py-initsub-test",
        &[
            ("app.py", main),
            ("reg.py", REGISTRY_BASE),
            ("test_reg.py", test),
        ],
        dead::Config::default(),
    );
    // Reached by tests alone, `Base` and what its hook registers are test-only, not live.
    assert_eq!(dead, ["Alone:medium", "main:medium"]);
    assert_eq!(test_only, ["A", "B", "Base"]);
}

#[test]
fn python_a_dotted_path_string_names_its_last_part_when_the_project_has_what_precedes_it() {
    let app = "import logging.config\n\n\nclass Registry:\n    pass\n\n\nCONFIG = {\"h\": {\"()\": \"pkg.log.Handler\"}}\nBY_CLASS = \"Registry.Inner\"\nOUTSIDE = \"os.path\"\n\n\ndef main():\n    logging.config.dictConfig(CONFIG)\n    return BY_CLASS, OUTSIDE\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let log = "class Handler:\n    pass\n\n\nclass Stray:\n    pass\n\n\nclass Inner:\n    pass\n\n\ndef path():\n    return 1\n";
    let (dead, _) = run(
        "py-dotted",
        &[("app.py", app), ("pkg/log.py", log)],
        dead::Config::default(),
    );
    // `Handler` is named through the module `log` and `Inner` through the class `Registry`: used
    // by name (low, not counted). `path` follows `os`, which the project doesn't have.
    assert_eq!(
        dead,
        [
            "Handler:low",
            "Inner:low",
            "Registry:medium",
            "Stray:medium",
            "path:medium"
        ]
    );
}

#[test]
fn python_a_dotted_path_string_counts_only_what_lies_inside_the_project_wherever_fp_starts() {
    // The directories above the project (here the temp directory) and the project's own name
    // aren't parts of it: the answer is the same by the absolute path and from inside.
    let above = std::env::temp_dir();
    let above = above.file_name().unwrap().to_str().unwrap();
    let tag = "py-dotted-above";
    let own = format!("fp-dead-{tag}-{}", std::process::id());
    let app = format!(
        "def main():\n    return \"{above}.load\", \"{own}.save\"\n\n\nif __name__ == \"__main__\":\n    main()\n"
    );
    let lib = "def load():\n    return 1\n\n\ndef save():\n    return 2\n";
    let files = [("app.py", app.as_str()), ("lib.py", lib)];
    let outside = run(tag, &files, dead::Config::default()).0;
    let inside = run_from(tag, &files, dead::Config::default(), true).0;
    assert_eq!(outside, inside);
    assert_eq!(inside, ["load:medium", "save:medium"]);
}

#[test]
fn rust_a_dotted_string_with_a_struct_before_the_last_part_names_nothing() {
    // The rule is Python's: a Rust string must be the whole name, as before.
    let main = "pub struct Foo;\n\nfn bar() -> u32 {\n    1\n}\n\nfn main() {\n    let _ = (\"Foo.bar\", Foo);\n}\n";
    let d = go("rs-dotted", &[("src/main.rs", main)]);
    assert_eq!(d, ["bar:high"]);
}

#[test]
fn a_rust_string_or_struct_does_not_lower_a_python_item_in_a_mixed_project() {
    let main = "pub struct config;\n\nfn main() {\n    let _ = (\"config.load\", config);\n}\n";
    let lib = "def load():\n    return 1\n";
    let d = go("mixed-dotted", &[("src/main.rs", main), ("lib.py", lib)]);
    assert_eq!(d, ["load:medium"]);
}

/// `fp --json ARGS` in the directory `cwd`: the dead items of `lib.py`/`t_*` as "name:confidence".
fn fp_dotted(cwd: &std::path::Path, args: &[&str]) -> Vec<String> {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(cwd)
        .args(["--json", "--no-history", "--no-agents"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut d: Vec<String> = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| f["dead"].as_array().cloned().unwrap_or_default())
        .map(|d| {
            format!(
                "{}:{}",
                d["name"].as_str().unwrap(),
                d["confidence"].as_str().unwrap()
            )
        })
        .collect();
    d.sort();
    d
}

/// `outer/app.py` names `"inner.t_inner"`; `outer/inner/lib.py` defines `t_inner`. With `repo`,
/// `outer/inner` is a repository of its own.
fn two_roots_tree(tag: &str, repo: bool) -> PathBuf {
    let base: PathBuf = std::env::temp_dir().join(format!("fp-dead-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let app =
        "def main():\n    return \"inner.t_inner\"\n\n\nif __name__ == \"__main__\":\n    main()\n";
    for (name, text) in [
        ("outer/app.py", app),
        ("outer/inner/lib.py", "def t_inner():\n    return 1\n"),
    ] {
        let p = base.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    if repo {
        for a in [
            &["init", "-q"][..],
            &["add", "-A"],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "x",
            ],
        ] {
            let ok = std::process::Command::new("git")
                .current_dir(base.join("outer/inner"))
                .args(a)
                .status()
                .unwrap();
            assert!(ok.success());
        }
    }
    base
}

#[test]
fn python_a_root_inside_another_gives_the_same_whichever_comes_first() {
    for repo in [false, true] {
        let base = two_roots_tree(if repo { "two-repo" } else { "two-plain" }, repo);
        let a = fp_dotted(&base, &["outer", "outer/inner"]);
        let b = fp_dotted(&base, &["outer/inner", "outer"]);
        assert_eq!(a, b, "repo: {repo}");
        // `inner` is the top of its own tree when it is named: its name isn't a directory below
        // a top, so the string doesn't name `t_inner`.
        assert_eq!(a, ["t_inner:medium"], "repo: {repo}");
        // Named alone, `outer` holds `inner` below its top: the string names it.
        assert_eq!(
            fp_dotted(&base, &["outer"]),
            ["t_inner:low"],
            "repo: {repo}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[test]
fn python_a_root_named_through_a_link_gives_the_answer_of_its_plain_spelling() {
    let base = two_roots_tree("two-link", false);
    std::os::unix::fs::symlink("outer/inner", base.join("lnk")).unwrap();
    let plain = fp_dotted(&base, &["outer", "outer/inner"]);
    assert_eq!(plain, ["t_inner:medium"]);
    for args in [["outer", "lnk"], ["lnk", "outer"]] {
        let mut d = fp_dotted(&base, &args);
        d.dedup();
        assert_eq!(d, plain, "{args:?}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn python_a_dotted_path_string_names_a_part_by_a_directory_of_the_project() {
    let app = "def main():\n    return \"pkgd.target\", \"nothing.other\"\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let lib = "def target():\n    return 1\n\n\ndef other():\n    return 2\n";
    let d = go("py-dotted-dir", &[("app.py", app), ("pkgd/mod.py", lib)]);
    assert_eq!(d, ["other:medium", "target:low"]);
}

#[test]
fn python_the_parents_packaging_reads_dotted_strings_the_way_the_results_does() {
    // A change that touches pyproject.toml has its parent's packaging read again; the project's
    // tops are those of the result's, so a directory named in a string counts in both.
    let dir: PathBuf = std::env::temp_dir().join(format!("fp-dead-parent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app =
        "def main():\n    return \"inner.t_inner\"\n\n\nif __name__ == \"__main__\":\n    main()\n";
    for (name, text) in [
        ("app.py", app),
        ("inner/lib.py", "def t_inner():\n    return 1\n"),
    ] {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let result_pack = Packaging::read(&dir);
    let changed = vec![(
        "pyproject.toml".to_owned(),
        Some(b"[project]\nname = \"x\"\n".to_vec()),
    )];
    let scratch = dir.join("scratch");
    let parent_pack =
        footprint::change::parent_packaging(&dir, &[], &result_pack, &changed, &scratch).unwrap();
    let rules = footprint::testcode::TestRules::default();
    let mut answers = Vec::new();
    for pack in [&result_pack, &parent_pack] {
        let (mut m, _) = measure_all(std::slice::from_ref(&dir), &[], &rules).unwrap();
        dead::find(&mut m, &dead::Config::default(), pack);
        answers.push(out(&m).0);
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(answers[0], ["t_inner:low"]);
    assert_eq!(answers[0], answers[1]);
}

#[test]
fn python_a_test_class_derived_from_a_reached_hook_class_is_test_only_not_production() {
    let reg = "class Base:\n    registry = []\n\n    def __init_subclass__(cls, **kw):\n        super().__init_subclass__(**kw)\n        Base.registry.append(cls)\n\n\ndef helper():\n    return 1\n\n\ndef main():\n    return Base.registry\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let test = "from reg import Base, helper\n\n\nclass FakeCase(Base):\n    value = helper()\n";
    let (dead, test_only) = run(
        "py-hook-test-sub",
        &[("reg.py", reg), ("tests/test_reg.py", test)],
        dead::Config::default(),
    );
    // What the test's class uses is reached by tests alone, not by the program.
    assert_eq!(dead, Vec::<String>::new());
    assert_eq!(test_only, ["helper"]);
}

#[test]
fn python_a_reached_base_without_a_hook_does_not_reach_its_subclasses() {
    let app = "class Plain:\n    pass\n\n\nclass Unused(Plain):\n    pass\n\n\ndef main():\n    return Plain()\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let d = go("py-plain-base", &[("app.py", app)]);
    assert_eq!(d, ["Unused:medium"]);
}

#[test]
fn a_python_dotted_string_lowers_python_items_only() {
    let reg =
        "def main():\n    return \"reg.toml\"\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let lib = "def toml():\n    return 1\n";
    let rs = "fn toml() -> u32 {\n    1\n}\n\nfn main() {}\n";
    let d = go(
        "py-dotted-only",
        &[("app.py", reg), ("reg.py", lib), ("src/main.rs", rs)],
    );
    // The Python `toml` is named by the string (low); the Rust one is as on main (high).
    assert_eq!(d, ["toml:high", "toml:low"]);
}

#[test]
fn python_the_parents_packaging_keeps_the_other_roots_of_the_result() {
    let dir: PathBuf = std::env::temp_dir().join(format!("fp-dead-parent2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app =
        "def main():\n    return \"inner.t_inner\"\n\n\nif __name__ == \"__main__\":\n    main()\n";
    for (name, text) in [
        ("app.py", app),
        ("inner/lib.py", "def t_inner():\n    return 1\n"),
    ] {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    // `inner` is named as a root too, so it is a top of its own in both packagings.
    let mut result_pack = Packaging::read(&dir);
    result_pack.other_roots = vec![dir.join("inner")];
    let changed = vec![(
        "pyproject.toml".to_owned(),
        Some(b"[project]\nname = \"x\"\n".to_vec()),
    )];
    let scratch = dir.join("scratch");
    let parent_pack =
        footprint::change::parent_packaging(&dir, &[], &result_pack, &changed, &scratch).unwrap();
    let rules = footprint::testcode::TestRules::default();
    let mut answers = Vec::new();
    for pack in [&result_pack, &parent_pack] {
        let (mut m, _) = measure_all(&[dir.clone(), dir.join("inner")], &[], &rules).unwrap();
        dead::find(&mut m, &dead::Config::default(), pack);
        answers.push(out(&m).0);
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(answers[0], ["t_inner:medium"]);
    assert_eq!(answers[0], answers[1]);
}

#[test]
fn python_file_and_host_names_are_no_dotted_paths() {
    let app = "class py:\n    pass\n\n\nclass com:\n    pass\n\n\ndef main():\n    return \"setup.py\", \"example.com\", \"a sentence. Or two\"\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let d = go("py-dotted-files", &[("app.py", app)]);
    assert_eq!(d, ["com:medium", "py:medium"]);
}

const CLASS_BODY_APP: &str = "from functools import cached_property\n\n\nclass File:\n    def _get_stem(self):\n        return 1\n\n    def _get_url(self):\n        return 2\n\n    def _plain(self):\n        return 3\n\n    def _unused(self):\n        return 4\n\n    name = cached_property(_get_stem)\n    url = property(fget=_get_url)\n    alias = _plain\n\n\nif __name__ == \"__main__\":\n    File()\n";

#[test]
fn python_a_method_named_bare_in_its_class_body_is_used() {
    let d = go("py-classbody", &[("app.py", CLASS_BODY_APP)]);
    assert_eq!(d, ["_unused:high"]);
}

#[test]
fn python_a_method_named_in_a_decorator_or_a_container_in_its_class_body_is_used() {
    let app = "def deco(f):\n    return lambda g: g\n\n\nclass Q:\n    def _a(self):\n        return 1\n\n    def _b(self):\n        return 2\n\n    def _c(self):\n        return 3\n\n    def _d(self):\n        return 4\n\n    @deco(_a)\n    def run(self):\n        return 5\n\n    table = [_b]\n    named = {\"k\": _c}\n\n\nif __name__ == \"__main__\":\n    Q().run()\n";
    let d = go("py-classbody2", &[("app.py", app)]);
    assert_eq!(d, ["_d:high"]);
}

#[test]
fn python_a_method_named_in_a_methods_default_or_annotation_is_used() {
    // A default, an annotation and a return annotation run when the class body does.
    let app = "class Q:\n    def _d(self):\n        return 1\n\n    def _a(self):\n        return 2\n\n    def _r(self):\n        return 3\n\n    def _s(self):\n        return 4\n\n    def _t(self):\n        return 5\n\n    def f(self, x=_d, y: _a = 1) -> _r:\n        return x, y\n\n    async def g(self, v=_s):\n        return v\n\n\nif __name__ == \"__main__\":\n    Q().f()\n    Q().g()\n";
    let d = go("py-classbody-sig", &[("app.py", app)]);
    assert_eq!(d, ["_t:high"]);
}

#[test]
fn python_a_method_named_in_a_dead_nested_classs_bases_or_keywords_is_used() {
    let app = "class Q:\n    def _b(self):\n        return 1\n\n    def _k(self):\n        return 2\n\n    class N(_b, metaclass=_k):\n        pass\n\n\nif __name__ == \"__main__\":\n    Q()\n";
    let d = go("py-classbody-bases", &[("app.py", app)]);
    // The bases and keywords run in `Q`'s body: used even though `N` is dead.
    assert_eq!(d, ["N:medium"]);
}

#[test]
fn python_a_name_in_a_methods_body_defaults_is_no_class_body_read() {
    // A default of a function inside a method runs with the method, not the class body.
    let app = "class Q:\n    def _h(self):\n        return 1\n\n    def run(self):\n        def inner(x=_h):\n            return x\n        return inner\n\n\nif __name__ == \"__main__\":\n    Q().run()\n";
    let d = go("py-classbody-inner", &[("app.py", app)]);
    assert_eq!(d, ["_h:medium"]);
}

#[test]
fn python_a_parenthesised_del_is_no_use_of_a_method() {
    let app = "class Q:\n    def _a(self):\n        return 1\n\n    def _b(self):\n        return 2\n\n    del (_a, _b)\n\n\nif __name__ == \"__main__\":\n    Q()\n";
    let d = go("py-classbody-del", &[("app.py", app)]);
    assert_eq!(d, ["_a:high", "_b:high"]);
}

#[test]
fn python_a_bare_name_inside_a_method_body_does_not_keep_a_method_alive() {
    // `_helper` in `run` is a name in a function body: it can't be the method.
    let app = "class Q:\n    def _helper(self):\n        return 1\n\n    def run(self):\n        _helper = 2\n        return _helper + len([_helper])\n\n\nif __name__ == \"__main__\":\n    Q().run()\n";
    let d = go("py-classbody3", &[("app.py", app)]);
    assert_eq!(d, ["_helper:medium"]);
}

#[test]
fn python_a_method_named_in_the_body_of_a_dead_class_is_dead() {
    // `Live._m` is named only by the dead class's body, so it stays dead too.
    let app = "class Dead:\n    def _m(self):\n        return 1\n\n    x = property(_m)\n\n\nclass Live:\n    def _m(self):\n        return 2\n\n    def run(self):\n        return 3\n\n\nif __name__ == \"__main__\":\n    Live().run()\n";
    let d = go("py-classbody4", &[("app.py", app)]);
    assert_eq!(d, ["Dead:medium", "_m:high"]);
}

#[test]
fn python_a_property_setter_decorator_is_no_use_of_the_property() {
    let app = "class Q:\n    @property\n    def size(self):\n        return 1\n\n    @size.setter\n    def size(self, v):\n        pass\n\n\nif __name__ == \"__main__\":\n    Q()\n";
    let d = go("py-classbody5", &[("app.py", app)]);
    assert_eq!(d, ["size:medium", "size:medium"]);
}

#[test]
fn python_names_written_in_a_class_body_are_no_use_of_a_method_of_that_name() {
    // `a`, `b`, `c`, `d`, `e` and `f` are written in `Live`'s body (assigned, annotated, unpacked,
    // looped over, deleted, a keyword); none is a read, so the methods of `Other` stay dead.
    let app = "class Live:\n    a = 1\n    b: int = 2\n    c, d = 1, 2\n    for e in range(2):\n        pass\n    f = 3\n    del f\n    g = dict(h=1)\n\n\nclass Other:\n    def a(self):\n        return 1\n\n    def b(self):\n        return 1\n\n    def c(self):\n        return 1\n\n    def d(self):\n        return 1\n\n    def e(self):\n        return 1\n\n    def f(self):\n        return 1\n\n    def g(self):\n        return 1\n\n    def h(self):\n        return 1\n\n\nif __name__ == \"__main__\":\n    Live()\n    Other()\n";
    let d = go("py-classbody6", &[("app.py", app)]);
    assert_eq!(
        d,
        [
            "a:medium", "b:medium", "c:medium", "d:medium", "e:medium", "f:medium", "g:medium",
            "h:medium"
        ]
    );
}

#[test]
fn python_an_augmented_assignment_in_a_class_body_reads_its_name() {
    let app = "class Live:\n    size = 1\n    size += 1\n\n\nclass Other:\n    def size(self):\n        return 1\n\n\nif __name__ == \"__main__\":\n    Live()\n    Other()\n";
    let d = go("py-classbody7", &[("app.py", app)]);
    assert!(d.is_empty(), "{d:?}");
}

const MIXIN_HEAD: &str = "import urllib.request\n\n\n";

fn mixin_app(classes: &str, tail: &str) -> String {
    format!("{MIXIN_HEAD}{classes}\n\nif __name__ == \"__main__\":\n    {tail}\n")
}

#[test]
fn python_a_mixin_of_a_reached_class_with_an_outside_base_is_reached() {
    let app = mixin_app(
        "class Guard:\n    def do_open(self, conn, req):\n        return super().do_open(conn, req)\n\n    def other(self):\n        return 1\n\n\nclass Handler(Guard, urllib.request.HTTPHandler):\n    pass\n",
        "Handler()",
    );
    let d = go("py-mixin1", &[("app.py", &app)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_mixin_two_levels_up_is_reached() {
    let app = mixin_app(
        "class Root:\n    def hook(self):\n        return 1\n\n\nclass Guard(Root):\n    def do_open(self):\n        return 1\n\n\nclass Handler(Guard, urllib.request.HTTPHandler):\n    pass\n",
        "Handler()",
    );
    let d = go("py-mixin2", &[("app.py", &app)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_mixin_of_a_class_nobody_reaches_stays_dead() {
    let app = mixin_app(
        "class Guard:\n    def do_open(self):\n        return 1\n\n\nclass Handler(Guard, urllib.request.HTTPHandler):\n    pass\n",
        "pass",
    );
    let d = go("py-mixin3", &[("app.py", &app)]);
    assert_eq!(d, ["Guard:medium", "Handler:medium"]);
}

#[test]
fn python_a_mixin_none_of_whose_subclasses_has_an_outside_base_is_unchanged() {
    let app = mixin_app(
        "class Guard:\n    def do_open(self):\n        return 1\n\n\nclass Handler(Guard):\n    pass\n",
        "Handler()",
    );
    let d = go("py-mixin4", &[("app.py", &app)]);
    assert_eq!(d, ["do_open:medium"]);
}

#[test]
fn python_a_mixin_reached_by_tests_only_is_test_only() {
    let classes = "class Guard:\n    def do_open(self):\n        return 1\n\n\nclass Handler(Guard, urllib.request.HTTPHandler):\n    pass\n";
    let app = mixin_app(classes, "pass");
    let test = "from app import Handler\n\n\ndef test_it():\n    assert Handler()\n";
    let (dead, test_only) = run(
        "py-mixin5",
        &[("app.py", &app), ("test_app.py", test)],
        dead::Config::default(),
    );
    assert!(dead.is_empty(), "{dead:?}");
    // Not live in production: the classes (and the mixin's method with them) are test-only.
    assert_eq!(test_only, ["Guard", "Handler"]);
}

#[test]
fn python_a_cycle_of_bases_ends() {
    let app = mixin_app(
        "class A(B):\n    def a(self):\n        return 1\n\n\nclass B(A, urllib.request.HTTPHandler):\n    def b(self):\n        return 1\n",
        "B()",
    );
    let d = go("py-mixin6", &[("app.py", &app)]);
    assert!(d.is_empty(), "{d:?}");
}

const HOOK_BASE: &str = "class Base:\n    registry = []\n\n    def __init_subclass__(cls, **kw):\n        super().__init_subclass__(**kw)\n        Base.registry.append(cls)\n";

#[test]
fn python_a_hook_class_imported_under_another_name_registers_its_subclasses() {
    let app = "from base import Base as B\n\n\nclass A(B):\n    pass\n\n\nif __name__ == \"__main__\":\n    print(B.registry)\n";
    let d = go("py-alias-hook", &[("app.py", app), ("base.py", HOOK_BASE)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_hook_class_renamed_twice_registers_its_subclasses() {
    let mid = "from base import Base as Middle\n";
    let app = "from mid import Middle as B\n\n\nclass A(B):\n    pass\n\n\nif __name__ == \"__main__\":\n    print(B.registry)\n";
    let d = go(
        "py-alias-hook2",
        &[("app.py", app), ("mid.py", mid), ("base.py", HOOK_BASE)],
    );
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_class_without_a_hook_imported_under_another_name_leaves_subclasses_dead() {
    let base = "class Base:\n    registry = []\n";
    let app = "from base import Base as B\n\n\nclass A(B):\n    pass\n\n\nif __name__ == \"__main__\":\n    print(B.registry)\n";
    let d = go("py-alias-nohook", &[("app.py", app), ("base.py", base)]);
    assert_eq!(d, ["A:medium"]);
}

#[test]
fn python_a_mixin_imported_under_another_name_is_reached() {
    let mix = "class Guard:\n    def do_open(self):\n        return 1\n";
    let app = "import urllib.request\nfrom mix import Guard as G\n\n\nclass Handler(G, urllib.request.HTTPHandler):\n    pass\n\n\nif __name__ == \"__main__\":\n    Handler()\n";
    let d = go("py-alias-mixin", &[("app.py", app), ("mix.py", mix)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_base_a_file_defines_itself_is_not_given_another_files_original() {
    let one = "from base import Base as B\n\n\nprint(B.registry)\n";
    let two = "class B:\n    pass\n\n\nclass A(B):\n    pass\n";
    let d = go(
        "py-alias-own",
        &[("one.py", one), ("two.py", two), ("base.py", HOOK_BASE)],
    );
    assert_eq!(d, ["A:medium"]);
}

#[test]
fn python_a_mixin_a_file_defines_itself_is_not_given_another_files_original() {
    let mix = "class Guard:\n    def do_open(self):\n        return 1\n";
    let one = "from mix import Guard as G\n\n\nprint(G)\n";
    let two = "import urllib.request\n\n\nclass G:\n    def own(self):\n        return 1\n\n\nclass K(G, urllib.request.HTTPHandler):\n    pass\n\n\nK()\n";
    let d = go(
        "py-alias-own-mixin",
        &[("mix.py", mix), ("one.py", one), ("two.py", two)],
    );
    assert_eq!(d, ["do_open:medium"]);
}

#[test]
fn python_a_base_a_star_import_brings_in_is_followed_by_the_projects_aliases() {
    let mid = "from base import Base as Middle\n";
    let app = "from mid import *\n\n\nclass A(Middle):\n    pass\n\n\nif __name__ == \"__main__\":\n    print(Middle.registry)\n";
    let d = go(
        "py-alias-star",
        &[("app.py", app), ("mid.py", mid), ("base.py", HOOK_BASE)],
    );
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_base_renamed_to_two_originals_in_its_file_takes_both() {
    let other = HOOK_BASE.replace("Base", "Other");
    let app = "try:\n    from nothere import Thing as B\nexcept ImportError:\n    from other import Other as B\n\n\nclass A(B):\n    pass\n\n\nif __name__ == \"__main__\":\n    print(B.registry)\n";
    let d = go("py-alias-two", &[("app.py", app), ("other.py", &other)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_base_renamed_in_one_branch_and_defined_in_another_keeps_its_own_name() {
    let app = "try:\n    from nothere import Base as B\nexcept ImportError:\n    class B:\n        registry = []\n\n        def __init_subclass__(cls, **kw):\n            B.registry.append(cls)\n\n\nclass A(B):\n    pass\n\n\nif __name__ == \"__main__\":\n    print(B.registry)\n";
    let d = go("py-alias-branch", &[("app.py", app)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_mixin_renamed_in_one_branch_and_defined_in_another_keeps_its_own_name() {
    let app = "import urllib.request\n\ntry:\n    from nothere import Guard as G\nexcept ImportError:\n    class G:\n        def do_open(self):\n            return 1\n\n\nclass H(G, urllib.request.HTTPHandler):\n    pass\n\n\nif __name__ == \"__main__\":\n    H()\n";
    let d = go("py-alias-branch-mixin", &[("app.py", app)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_base_imported_plainly_and_renamed_inside_a_function_keeps_its_own_name() {
    let mid = HOOK_BASE.replace("Base", "B");
    let app = "from mid import B\n\n\ndef later():\n    from x import Y as B\n    return B\n\n\nclass A(B):\n    pass\n\n\nif __name__ == \"__main__\":\n    later()\n    print(B.registry)\n";
    let d = go("py-alias-fn", &[("app.py", app), ("mid.py", &mid)]);
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn python_a_dotted_base_through_a_project_module_is_a_project_base() {
    let layer = "class Layer:\n    def debug_only(self):\n        return 1\n";
    let app = "import layer\n\n\nclass Sub(layer.Layer):\n    pass\n\n\nif __name__ == \"__main__\":\n    Sub()\n";
    let d = go(
        "py-dotted-project-base",
        &[("app.py", app), ("layer.py", layer)],
    );
    assert!(d.iter().any(|x| x.starts_with("debug_only:")), "{d:?}");
}

#[test]
fn python_dotted_bases_resolve_through_the_three_import_forms() {
    let layer = "class Layer:\n    def debug_only(self):\n        return 1\n";
    for (tag, app) in [
        (
            "py-dotted-import",
            "import pkg.layer\n\n\nclass Sub(pkg.layer.Layer):\n    pass\n\n\nif __name__ == \"__main__\":\n    Sub()\n",
        ),
        (
            "py-dotted-import-as",
            "import pkg.layer as mod\n\n\nclass Sub(mod.Layer):\n    pass\n\n\nif __name__ == \"__main__\":\n    Sub()\n",
        ),
        (
            "py-dotted-from-import",
            "from pkg import layer\n\n\nclass Sub(layer.Layer):\n    pass\n\n\nif __name__ == \"__main__\":\n    Sub()\n",
        ),
    ] {
        let d = go(
            tag,
            &[
                ("app.py", app),
                ("pkg/__init__.py", ""),
                ("pkg/layer.py", layer),
            ],
        );
        assert!(
            d.iter().any(|x| x.starts_with("debug_only:")),
            "{tag}: {d:?}"
        );
    }
}

#[test]
fn python_a_dotted_foreign_base_with_a_project_namesake_stays_outside() {
    let request = "class Request:\n    def debug_only(self):\n        return 1\n";
    let app = "import urllib.request\nfrom request import Request as ProjectRequest\n\n\nclass Sub(urllib.request.Request):\n    pass\n\n\ndef main():\n    Sub()\n    ProjectRequest()\n\n\nif __name__ == \"__main__\":\n    main()\n";
    let d = go(
        "py-dotted-foreign-namesake",
        &[("app.py", app), ("request.py", request)],
    );
    assert!(d.iter().any(|x| x.starts_with("debug_only:")), "{d:?}");
}

#[test]
fn python_a_dotted_base_with_whitespace_around_its_dots_is_still_read() {
    for (tag, base) in [
        ("py-dotted-space", "foo . Bar"),
        ("py-dotted-break", "foo.\n    Bar"),
    ] {
        let app = format!(
            "import foo\n\n\nclass Sub({base}):\n    def hook(self):\n        return 1\n\n\nif __name__ == \"__main__\":\n    Sub()\n"
        );
        let d = go(tag, &[("app.py", &app)]);
        assert!(
            !d.iter().any(|x| x.starts_with("hook:")),
            "{tag}: an outside dotted base keeps its method live: {d:?}"
        );
    }
    let layer = "class Layer:\n    def debug_only(self):\n        return 1\n";
    let app = "import layer\n\n\nclass Sub(layer . Layer):\n    pass\n\n\nif __name__ == \"__main__\":\n    Sub()\n";
    let d = go(
        "py-dotted-space-project",
        &[("app.py", app), ("layer.py", layer)],
    );
    assert!(
        d.iter().any(|x| x.starts_with("debug_only:")),
        "a project dotted base still resolves with spaces: {d:?}"
    );
}

#[test]
fn python_an_outside_base_imported_under_a_project_classes_name_is_outside() {
    for (tag, import, base) in [
        (
            "py-outside-alias",
            "from urllib.request import HTTPHandler as Handler",
            "Handler",
        ),
        (
            "py-outside-plain",
            "from urllib.request import HTTPHandler",
            "HTTPHandler",
        ),
    ] {
        let handlers = format!("class {base}:\n    pass\n");
        let app = format!(
            "{import}\n\n\nclass A({base}):\n    def do_open(self):\n        return 1\n\n\nif __name__ == \"__main__\":\n    A()\n"
        );
        let d = go(tag, &[("app.py", &app), ("handlers.py", &handlers)]);
        assert!(!d.iter().any(|x| x.starts_with("do_open:")), "{tag}: {d:?}");
    }
}

#[test]
fn python_an_unused_method_of_a_project_base_imported_under_another_name_is_dead() {
    let base = "class Base:\n    def unused(self):\n        return 1\n";
    let app = "from base import Base as B\n\n\nclass A(B):\n    pass\n\n\nif __name__ == \"__main__\":\n    A()\n";
    let d = go(
        "py-project-base-alias",
        &[("app.py", app), ("base.py", base)],
    );
    assert!(
        d.iter().any(|x| x.starts_with("unused:")),
        "unused method of a project base: {d:?}"
    );
}

#[test]
fn python_an_outside_alias_keeps_a_project_namesake_kept() {
    let handler = "class HTTPHandler:\n    def do_open(self):\n        return 1\n";
    let app = "from urllib.request import HTTPHandler as H\n\n\nclass A(H):\n    pass\n\n\nif __name__ == \"__main__\":\n    A()\n";
    let d = go(
        "py-outside-alias-opposite",
        &[("app.py", app), ("handlers.py", handler)],
    );
    assert!(
        !d.iter().any(|x| x.starts_with("do_open:")),
        "the project namesake stays kept: {d:?}"
    );
}

#[test]
fn python_a_mixin_reached_in_production_and_by_a_test_is_not_test_only() {
    let app = "import urllib.request\n\n\nclass Guard:\n    def do_open(self):\n        return 1\n\n\nclass Prod(Guard, urllib.request.HTTPHandler):\n    pass\n\n\nif __name__ == \"__main__\":\n    Prod()\n";
    let test = "from app import Guard, Prod\n\n\nclass TestSub(Guard, urllib.request.HTTPHandler):\n    pass\n\n\ndef test_it():\n    assert Prod()\n    TestSub()\n";
    let (dead, test_only) = run(
        "py-mixin-shared-pass",
        &[("app.py", app), ("test_app.py", test)],
        dead::Config::default(),
    );
    assert!(dead.is_empty(), "{dead:?}");
    assert!(
        !test_only.iter().any(|x| x == "Guard" || x == "do_open"),
        "a mixin production reaches is not test-only: {test_only:?}"
    );
}

#[test]
fn python_a_test_class_base_is_not_reached_by_a_outside_subclass_in_production() {
    let app = "import urllib.request\nfrom test_guard import Guard\n\n\nclass ProdBase:\n    def do_open(self):\n        return 1\n\n\nclass Prod(Guard, urllib.request.HTTPHandler):\n    pass\n\n\nif __name__ == \"__main__\":\n    Prod()\n";
    let guard = "from app import ProdBase\n\n\nclass Guard(ProdBase):\n    pass\n";
    let (dead, test_only) = run(
        "py-outside-test-base",
        &[("app.py", app), ("test_guard.py", guard)],
        dead::Config::default(),
    );
    assert!(dead.is_empty(), "{dead:?}");
    assert!(
        test_only.iter().any(|x| x == "do_open"),
        "a production method reached only through a test class is test-only: {test_only:?}"
    );
}

// ---- TypeScript ----

#[test]
fn ts_two_dead_functions_calling_each_other_are_both_dead() {
    let src = "function a(): number { return b(); }\nfunction b(): number { return a(); }\nfunction main(): number { return 1; }\nmain();\n";
    assert_eq!(go("ts-cycle", &[("app.ts", src)]), ["a:high", "b:high"]);
}

#[test]
fn ts_method_is_not_reached_by_a_bare_call_of_its_name() {
    let src = "class C { go() { return 1; } }\nfunction go() { return 2; }\nfunction main() { new C(); return go(); }\nmain();\n";
    assert_eq!(go("ts-meth", &[("app.ts", src)]), ["go:medium"]);
}

#[test]
fn ts_public_api_is_what_entry_files_export() {
    let files = [
        ("package.json", "{\"main\":\"src/index.ts\"}"),
        (
            "src/index.ts",
            "export function api() { return 1; }\nexport class Public { method() { return 2; } }\nexport { hidden } from \"./impl\";\n",
        ),
        (
            "src/impl.ts",
            "export function hidden() { return 3; }\nexport function unused() { return 4; }\n",
        ),
    ];
    assert_eq!(go("ts-api", &files), ["unused:medium"]);
}

#[test]
fn ts_bin_entry_point_exports_are_api() {
    let files = [
        ("package.json", "{\"bin\":{\"x\":\"src/cli.ts\"}}"),
        (
            "src/cli.ts",
            "export function run() { return 1; }\nfunction helper() { return 2; }\n",
        ),
    ];
    assert_eq!(go("ts-bin", &files), ["helper:high"]);
}

#[test]
fn ts_decorated_class_is_a_root_and_plain_one_is_not() {
    let src = "function deco(target: unknown) { return target; }\n@deco\nclass Widget {}\nclass Plain {}\n";
    assert_eq!(go("ts-deco", &[("app.ts", src)]), ["Plain:high"]);
}

#[test]
fn ts_override_is_reached_with_a_member_call() {
    let src = "class Base { run() { return 1; } }\nclass Child extends Base { override run() { return 2; } }\nfunction main() { const c = new Child(); return c.run(); }\nfunction deadHelper() { return 3; }\nmain();\n";
    assert_eq!(go("ts-over", &[("app.ts", src)]), ["deadHelper:high"]);
}

#[test]
fn ts_dynamic_access_makes_a_name_low() {
    let src = "function hidden() { return 1; }\nfunction main() { const n = \"hidden\"; return (globalThis as any)[n](); }\nmain();\n";
    assert_eq!(go("ts-dyn", &[("app.ts", src)]), ["hidden:low"]);
}

#[test]
fn ts_tests_reach_but_do_not_keep_alive() {
    let files = [
        (
            "app.ts",
            "export function onlyTests() { return 1; }\nexport function main() { return 2; }\nmain();\n",
        ),
        (
            "app.test.ts",
            "import { onlyTests } from \"./app\";\nonlyTests();\n",
        ),
    ];
    let (d, t) = run("ts-test", &files, dead::Config::default());
    assert!(d.is_empty(), "{d:?}");
    assert_eq!(t, ["onlyTests"]);
}

#[test]
fn ts_public_method_is_medium_and_private_or_hash_is_high() {
    let src = "class Thing {\n  toString() { return \"thing\"; }\n  #secret() { return 1; }\n  private hidden() { return 2; }\n}\nfunction main() { const t = new Thing(); return t; }\nmain();\n";
    assert_eq!(
        go("ts-iface", &[("app.ts", src)]),
        ["#secret:high", "hidden:high", "toString:medium"]
    );
}

#[test]
fn ts_value_import_is_a_use_but_a_type_only_import_is_not() {
    let files = [
        (
            "src/a.ts",
            "export function Imported() { return 1; }\nexport function TypeOnly() { return 2; }\n",
        ),
        (
            "src/main.ts",
            "import { Imported } from \"./a\";\nimport type { TypeOnly } from \"./a\";\n",
        ),
    ];
    assert_eq!(go("ts-import-use", &files), ["TypeOnly:medium"]);
}

#[test]
fn ts_default_import_reaches_the_default_export_under_another_name() {
    let files = [
        (
            "src/widget.ts",
            "export default function Widget() { return 1; }\nexport function Unused() { return 2; }\n",
        ),
        (
            "src/main.ts",
            "import W from \"./widget\";\nexport function run() { return W(); }\n",
        ),
    ];
    let cfg = dead::Config {
        roots: vec!["src/main.ts::run".into()],
        kind: None,
    };
    assert_eq!(run("ts-default-import", &files, cfg).0, ["Unused:medium"]);
}

#[test]
fn ts_default_export_identifier_unused_is_dead() {
    let files = [(
        "src/page.ts",
        "function Page() { return 1; }\nexport default Page;\n",
    )];
    assert_eq!(go("ts-default-value", &files), ["Page:medium"]);
}

#[test]
fn ts_default_export_not_imported_stays_dead_even_beside_one_that_is() {
    let files = [
        (
            "src/page.ts",
            "export default function Page() { return 1; }\n",
        ),
        (
            "src/other.ts",
            "export default function Used() { return 2; }\n",
        ),
        ("src/main.ts", "import Used from \"./other\";\nUsed();\n"),
    ];
    assert_eq!(go("ts-default-unused", &files), ["Page:medium"]);
}

#[test]
fn ts_type_only_import_is_no_use_but_type_and_jsx_are() {
    let files = [
        (
            "src/a.ts",
            "export type Shape = { x: number };\nexport function Comp() { return 1; }\nexport function Typed() { return 2; }\nexport function OnlyTypeImport() { return 3; }\n",
        ),
        (
            "src/app.tsx",
            "import type { OnlyTypeImport } from \"./a\";\nimport { Comp, Shape } from \"./a\";\nconst value: Shape = { x: 1 };\nconst view = <Comp />;\nexport function main() { return [value, view]; }\nmain();\n",
        ),
    ];
    assert_eq!(
        go("ts-types", &files),
        ["OnlyTypeImport:medium", "Typed:medium"]
    );
}

#[test]
fn ts_roots_config_keeps_a_default_export() {
    let files = [(
        "src/page.ts",
        "export default function page() { return 1; }\n",
    )];
    assert_eq!(
        run("ts-default", &files, dead::Config::default()).0,
        ["page:medium"]
    );
    let cfg = dead::Config {
        roots: vec!["src/page.ts".into()],
        kind: None,
    };
    assert!(run("ts-default-root", &files, cfg).0.is_empty());
}

// ---- Go ----

#[test]
fn go_two_dead_functions_calling_each_other_are_both_dead() {
    let src = "package main\nfunc a() { b() }\nfunc b() { a() }\nfunc main() {}\n";
    assert_eq!(go("go-cycle", &[("main.go", src)]), ["a:high", "b:high"]);
}

#[test]
fn go_method_is_not_reached_by_a_bare_call_of_its_name() {
    let src = "package main\ntype C struct{}\nfunc (c C) run() {}\nfunc run() {}\nfunc main() { var c C; _ = c; run() }\n";
    assert_eq!(go("go-meth", &[("main.go", src)]), ["run:medium"]);
}

#[test]
fn go_public_api_is_exported_names_outside_internal_and_main() {
    let files = [
        (
            "pkg/lib.go",
            "package lib\nfunc Exported() {}\nfunc hidden() {}\n",
        ),
        (
            "internal/secret/secret.go",
            "package secret\nfunc Secret() {}\nfunc hidden2() {}\n",
        ),
        (
            "cmd/app/main.go",
            "package main\nfunc main() {}\nfunc ExportedInMain() {}\n",
        ),
    ];
    assert_eq!(
        go("go-api", &files),
        [
            "ExportedInMain:medium",
            "Secret:medium",
            "hidden2:high",
            "hidden:high"
        ]
    );
}

#[test]
fn go_main_and_init_are_entry_roots() {
    let src = "package main\nfunc main() { helper() }\nfunc init() {}\nfunc helper() {}\nfunc unused() {}\n";
    assert_eq!(go("go-entry", &[("main.go", src)]), ["unused:high"]);
}

#[test]
fn go_embedded_override_is_reached_with_a_member_call() {
    let src = "package main\ntype Base struct{}\nfunc (Base) Run() {}\ntype Child struct{ Base }\nfunc (Child) Run() {}\nfunc unused() {}\nfunc main() { var c Child; c.Run() }\n";
    assert_eq!(go("go-over", &[("main.go", src)]), ["unused:high"]);
}

#[test]
fn go_dynamic_access_makes_a_name_low() {
    let src = "package main\nfunc hidden() {}\nfunc main() { name := \"hidden\"; _ = name }\n";
    assert_eq!(go("go-dyn", &[("main.go", src)]), ["hidden:low"]);
}

#[test]
fn go_tests_reach_but_do_not_keep_alive() {
    let files = [
        (
            "app.go",
            "package main\nfunc OnlyTests() {}\nfunc main() {}\n",
        ),
        (
            "app_test.go",
            "package main\nimport \"testing\"\nfunc TestOnly(t *testing.T) { OnlyTests() }\n",
        ),
    ];
    let (d, t) = run("go-test", &files, dead::Config::default());
    assert!(d.is_empty(), "{d:?}");
    assert_eq!(t, ["OnlyTests"]);
}

#[test]
fn ts_js_jsx_and_tsx_files_use_their_own_grammars() {
    let ts = "function used() { return 1; }\nfunction neverTs() { return 4; }\nused();\n";
    let js = "function used() { return 1; }\nfunction neverJs() { return 2; }\nused();\n";
    let jsx = "function used() { return 1; }\nfunction neverJsx() { return <div />; }\nused();\n";
    let tsx = "function used() { return 1; }\nfunction neverTsx() { return 3; }\nused();\n";
    let expected = [
        "neverJs:high",
        "neverJsx:high",
        "neverTs:high",
        "neverTsx:high",
    ];
    let first = go(
        "ts-grammars-ts-first",
        &[("a.ts", ts), ("b.js", js), ("c.jsx", jsx), ("d.tsx", tsx)],
    );
    assert_eq!(first, expected);
    let last = go(
        "ts-grammars-ts-last",
        &[("a.js", js), ("b.jsx", jsx), ("c.tsx", tsx), ("z.ts", ts)],
    );
    assert_eq!(last, expected);
}

#[test]
fn go_public_method_satisfying_outside_interface_is_medium_lowercase_is_high() {
    let src = "package main\ntype Thing struct{}\nfunc (Thing) String() string { return \"thing\" }\nfunc (Thing) helper() {}\nfunc main() { var t Thing; _ = t }\n";
    assert_eq!(
        go("go-iface", &[("main.go", src)]),
        ["String:medium", "helper:high"]
    );
}

#[test]
fn go_package_constants_and_unexported_vars() {
    let src =
        "package main\nconst Used = 1\nconst Unused = 2\nvar gone = 3\nfunc main() { _ = Used }\n";
    assert_eq!(
        go("go-const", &[("main.go", src)]),
        ["Unused:medium", "gone:high"]
    );
}

#[test]
fn go_blank_identifier_declarations_add_no_dead_definitions() {
    let src = "package main\n\nimport \"net/http\"\n\ntype T struct{}\n\nfunc (T) ServeHTTP(http.ResponseWriter, *http.Request) {}\n\nvar _ http.Handler = T{}\nvar _ http.Handler = (*T)(nil)\n\nfunc main() {}\n";
    assert_eq!(go("go-blank", &[("main.go", src)]), ["ServeHTTP:medium"]);
}

#[test]
fn ts_export_star_entry_exports_are_api() {
    let files = [
        ("package.json", "{\"main\":\"src/index.ts\"}"),
        ("src/index.ts", "export * from \"./impl\";\n"),
        (
            "src/impl.ts",
            "export function api() { return 1; }\nexport function alsoApi() { return 2; }\nfunction dead() { return 3; }\n",
        ),
    ];
    assert_eq!(go("ts-star-api", &files), ["dead:high"]);
}

#[test]
fn ts_type_only_default_import_under_another_name_is_used_by_a_type_position() {
    let files = [
        ("src/widget.ts", "export default class Widget {}\n"),
        (
            "src/main.ts",
            "import type W from \"./widget\";\nfunction main() { let x: W | null = null; return x; }\nmain();\n",
        ),
    ];
    assert_eq!(go("ts-type-default", &files), Vec::<String>::new());
}

#[test]
fn api_roots_and_test_roots_keep_distinct_reachability() {
    let files = [
        ("pyproject.toml", "[project]\nname = 'p'\nversion = '1'\n"),
        ("pkg/__init__.py", ""),
        (
            "pkg/api.py",
            "def public_api():\n    return _api_helper()\n\ndef _api_helper():\n    return _shared()\n\ndef _shared():\n    return 1\n\ndef _test_helper():\n    return 2\n",
        ),
        (
            "test_api.py",
            "from pkg.api import _shared, _test_helper\n\ndef test_it():\n    return _shared() + _test_helper()\n",
        ),
    ];
    let (dead, test_only) = run("api-reach-and-tests", &files, dead::Config::default());
    assert!(dead.is_empty(), "{dead:?}");
    assert!(
        test_only.contains(&"_test_helper".to_owned()),
        "{test_only:?}"
    );
    assert!(
        !test_only.contains(&"_api_helper".to_owned()),
        "{test_only:?}"
    );
    assert!(!test_only.contains(&"_shared".to_owned()), "{test_only:?}");
}

/// The public items of a Rust and a Python library that nothing in the project uses, as a
/// measure of their own: `unused_api` and its per-file list, never in `dead`/`dead_definitions`.
/// TypeScript and Go have no value (missing, not 0). The two simple patterns are marked.
#[test]
fn unused_public_items_are_counted_listed_and_never_dead_definitions() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("fp-dead-unused-api-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files: &[(&str, &str)] = &[
        (
            "Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "pub mod api;\n"),
        (
            "src/api.rs",
            "pub fn used_public() -> u32 { 1 }\n\
             pub fn unused_public() -> u32 { 2 }\n\
             pub fn wrapper() -> u32 { wrapper_with(1) }\n\
             pub fn wrapper_with(n: u32) -> u32 { n }\n\
             pub fn long_user(n: u32) -> u32 {\n\
                 let a = n + 1;\n                 let b = a + 1;\n                 let c = b + 1;\n\
                 let d = c + 1;\n                 let e = d + 1;\n                 long_user_with(e)\n\
             }\n\
             pub fn long_user_with(n: u32) -> u32 { n }\n\
             pub const DOC_CONST: u32 = 1;\n\
             pub const DOC_CONST_MS: u32 = 2;\n\
             pub const TTL_SECS: u64 = 1;\n\
             pub const TTL_MS: u64 = 1000;\n\
             pub struct Thing { pub x: u32 }\n\
             impl Thing {\n\
                 pub fn used_method(&self) -> u32 { 4 }\n\
                 pub fn unused_method(&self) -> u32 { 3 }\n\
             }\n\
             pub struct UnusedThing;\n\
             impl UnusedThing {\n\
                 pub fn hidden_method(&self) -> u32 { 5 }\n\
             }\n",
        ),
        (
            "tests/use.rs",
            "#[test]\nfn t() {\n\
                 x::api::used_public();\n\
                 x::api::wrapper_with(1);\n\
                 x::api::long_user_with(1);\n\
                 let t = x::api::Thing { x: 1 };\n\
                 t.used_method();\n\
                 let _ = x::api::DOC_CONST_MS;\n\
                 let _ = x::api::TTL_MS;\n\
             }\n",
        ),
        (
            "pyproject.toml",
            "[project]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("pkg/__init__.py", ""),
        (
            "pkg/api.py",
            "def used_public():\n    return 1\n\n\n\
             def unused_public():\n    return 2\n\n\n\
             def wrapper():\n    return wrapper_with(1)\n\n\n\
             def wrapper_with(n):\n    return n\n\n\n\
             class Thing:\n    def used_method(self):\n        return 4\n\n    def unused_method(self):\n        return 3\n\n\n\
             class UnusedThing:\n    def hidden_method(self):\n        return 5\n\n\n\
             DOC_CONST = 1\nDOC_CONST_MS = 2\nTTL_SECS = 1\nTTL_MS = 1000\n",
        ),
        (
            "test_use.py",
            "from pkg.api import used_public, wrapper_with, Thing, DOC_CONST_MS, TTL_MS\n\n\n\
             def test_use():\n\
                 used_public()\n\
                 wrapper_with(1)\n\
                 Thing().used_method()\n\
                 assert DOC_CONST_MS == 2\n                 assert TTL_MS == 1000\n",
        ),
        ("web/app.ts", "export function unusedTs() { return 1; }\n"),
        (
            "cmd/main.go",
            "package main\n\nfunc unusedGo() {}\n\nfunc main() {}\n",
        ),
    ];
    for (name, text) in files {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fp"))
        .current_dir(&dir)
        .args(["--json", "--no-history", "--no-agents", "."])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let file = |suffix: &str| {
        v["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"].as_str().unwrap().ends_with(suffix))
            .unwrap_or_else(|| panic!("no file {suffix} in {}", v["files"]))
    };
    let patterns = |f: &serde_json::Value| -> Vec<(String, Option<String>)> {
        let mut got: Vec<(String, Option<String>)> = f["unused_api_items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                (
                    x["name"].as_str().unwrap().to_owned(),
                    x["pattern"].as_str().map(str::to_owned),
                )
            })
            .collect();
        got.sort();
        got
    };
    let want = |con: &str, con_pattern: &str, long: bool| {
        let mut v = vec![
            (con.to_owned(), Some(con_pattern.to_owned())),
            ("TTL_SECS".to_owned(), Some("docs_twin".to_owned())),
            ("unused_public".to_owned(), None),
            ("wrapper".to_owned(), Some("with_variant".to_owned())),
            ("unused_method".to_owned(), None),
            ("UnusedThing".to_owned(), None),
        ];
        if long {
            v.push(("long_user".to_owned(), None));
        }
        v.sort();
        v
    };
    for (suffix, con, con_pattern, count, long) in [
        ("src/api.rs", "DOC_CONST", "docs_twin", 7, true),
        ("pkg/api.py", "DOC_CONST", "docs_twin", 6, false),
    ] {
        let f = file(suffix);
        assert_eq!(f["dead_definitions"], 0, "{suffix}: {f}");
        assert!(
            f["dead"].as_array().is_none_or(|a| a.is_empty()),
            "{suffix}: {f}"
        );
        assert_eq!(f["unused_api"], count, "{suffix}: {f}");
        assert_eq!(patterns(f), want(con, con_pattern, long), "{suffix}: {f}");
    }
    for suffix in ["web/app.ts", "cmd/main.go"] {
        let f = file(suffix);
        assert!(
            !f.as_object().unwrap().contains_key("unused_api"),
            "{suffix}: missing, not 0: {f}"
        );
        assert!(
            !f.as_object().unwrap().contains_key("unused_api_items"),
            "{suffix}: {f}"
        );
    }
    assert_eq!(v["overall"]["unused_api"], 13, "{}", v["overall"]);
    let _ = std::fs::remove_dir_all(&dir);
}
