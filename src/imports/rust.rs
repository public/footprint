//! Rust `use` and `mod` declarations.
//!
//! Ported from ast-metrics' Rust adapter (internal/engine/rust/tree_sitter_rust_adapter.go,
//! `parseUse`, `parseMod`, `inlineModules`, `fromFileModule`; MIT).

use big_code_analysis::tree_sitter::{Node, Tree};

use super::{Declared, FileFacts, Import};

/// Top-level item kinds whose `name` a file declares.
const DECLARING: &[&str] = &[
    "struct_item",
    "enum_item",
    "union_item",
    "trait_item",
    "function_item",
    "type_item",
    "const_item",
    "static_item",
    "macro_definition",
    "mod_item",
];

pub fn facts(tree: &Tree, code: &[u8]) -> FileFacts {
    let root = tree.root_node();
    let mut facts = FileFacts::default();

    let mut cursor = root.walk();
    for item in root.named_children(&mut cursor) {
        if DECLARING.contains(&item.kind())
            && let Some(name) = item.child_by_field_name("name")
        {
            facts.declared.push(Declared::new(
                text(name, code),
                item.start_position().row + 1,
            ));
        }
    }

    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "use_declaration" => {
                uses(node, code, &mut facts.imports);
                continue;
            }
            "mod_item" if node.child_by_field_name("body").is_none() => {
                if let Some(name) = node.child_by_field_name("name") {
                    // `self::` marks the path as relative to the declaring module, which is what
                    // `mod` means, and keeps the resolver from reading it as a crate name.
                    let module = from_file_module(
                        &inline_modules(node, code),
                        &format!("self::{}", text(name, code)),
                    );
                    facts.imports.push(
                        Import::declares(module)
                            .in_file(path_attribute(node, code))
                            .binding(Some(text(name, code).to_owned())),
                    );
                }
                continue;
            }
            "scoped_identifier" | "scoped_type_identifier" => {
                if let Some(import) = inline_path(node, code) {
                    facts.imports.push(import);
                }
                continue;
            }
            _ => {}
        }
        for i in (0..node.named_child_count() as u32).rev() {
            if let Some(child) = node.named_child(i) {
                stack.push(child);
            }
        }
    }

    dedup(&mut facts.imports);
    facts.runs = binaries_run(code);
    facts.includes_generated = includes_generated(code);
    facts
}

/// Whether `code` includes a file from the build script's output directory.
fn includes_generated(code: &[u8]) -> bool {
    let text = String::from_utf8_lossy(code);
    text.lines()
        .any(|l| l.contains("include!") && l.contains("OUT_DIR"))
}

/// The binaries named by `CARGO_BIN_EXE_<name>` in `code`, which Cargo sets for integration
/// tests and benchmarks to run the package's binaries.
fn binaries_run(code: &[u8]) -> Vec<String> {
    const MARK: &[u8] = b"CARGO_BIN_EXE_";
    let mut names = Vec::new();
    let mut at = 0;
    while let Some(i) = code[at..].windows(MARK.len()).position(|w| w == MARK) {
        let start = at + i + MARK.len();
        let len = code[start..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || **b == b'-')
            .count();
        if len > 0 {
            let name = String::from_utf8_lossy(&code[start..start + len]).into_owned();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        at = start + len;
    }
    names
}

/// First segments of paths that name no module of the project: the standard library, and
/// primitive types (`u8::MAX`, `str::from_utf8`).
const STD_OR_PRIMITIVE: &[&str] = &[
    "std", "core", "alloc", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64", "bool", "char", "str",
];

/// A path written in code rather than imported (`crate::store::open(…)`, `super::Config`,
/// `other_crate::sockpath::listen(…)`): a use of its module, resolved as a `use` of the same
/// path would be. It binds no name. Paths starting with a type (`Vec::new`, `Kind::A`: a
/// capitalised first segment) or in the standard library are left out.
fn inline_path(node: Node<'_>, code: &[u8]) -> Option<Import> {
    let path = text(node, code);
    // Generic arguments end the module part: `crate::a::B::<T>::new`.
    let path = path.split("::<").next()?.split('<').next()?;
    let path: String = path.chars().filter(|c| !c.is_whitespace()).collect();
    let first = path.split("::").next()?;
    let module_like = first
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && first.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !module_like || STD_OR_PRIMITIVE.contains(&first) || !path.contains("::") {
        return None;
    }
    let full = from_file_module(&inline_modules(node, code), &path);
    let (module, name) = split_leaf(&full);
    // `self::item` is this module's own item.
    (module != "self").then(|| Import::uses(module, name).written_in_code())
}

/// The file a `#[path = "…"]` attribute on a `mod` item points at.
fn path_attribute(item: Node<'_>, code: &[u8]) -> Option<String> {
    let mut sibling = item.prev_named_sibling();
    while let Some(node) = sibling {
        if node.kind() != "attribute_item" {
            break;
        }
        let attr = text(node, code);
        if let Some(rest) = attr
            .trim_start_matches("#[")
            .trim_start()
            .strip_prefix("path")
            && let Some(value) = rest.trim_start().strip_prefix('=')
        {
            let value = value.trim().trim_end_matches(']').trim();
            if let Some(path) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                return Some(path.to_owned());
            }
        }
        sibling = node.prev_named_sibling();
    }
    None
}

fn text<'a>(node: Node<'_>, code: &'a [u8]) -> &'a str {
    node.utf8_text(code).unwrap_or("")
}

/// Every path a `use` declaration brings in, groups expanded.
fn uses(node: Node<'_>, code: &[u8], out: &mut Vec<Import>) {
    let inline = inline_modules(node, code);
    let mut add = |full: &str, binds: Option<String>| {
        let full = full.trim();
        if full.is_empty() {
            return;
        }
        let full = from_file_module(&inline, full);
        let (module, name) = split_leaf(&full);
        out.push(Import::uses(module, name).binding(binds));
    };
    let start = node.child_by_field_name("argument").unwrap_or(node);
    walk_use(start, "", None, code, &mut add);
}

fn join(prefix: &str, path: &str) -> String {
    if prefix.is_empty() {
        return path.to_owned();
    }
    format!(
        "{}::{}",
        prefix.trim_end_matches("::"),
        path.trim_start_matches("::")
    )
}

/// The last segment of a path: the name a `use` of it binds.
fn leaf(path: &str) -> Option<String> {
    let last = path.rsplit("::").next()?.trim();
    (!last.is_empty() && !matches!(last, "crate" | "super" | "self")).then(|| last.to_owned())
}

/// Every path in a `use` tree, with the name each binds (its alias, else its last segment;
/// none for a glob).
fn walk_use(
    node: Node<'_>,
    prefix: &str,
    alias: Option<&str>,
    code: &[u8],
    add: &mut impl FnMut(&str, Option<String>),
) {
    let binds = |path: &str| alias.map(str::to_owned).or_else(|| leaf(path));
    match node.kind() {
        "scoped_use_list" => {
            let prefix = match node.child_by_field_name("path") {
                Some(path) => join(prefix, text(path, code)),
                None => prefix.to_owned(),
            };
            if let Some(list) = node.child_by_field_name("list") {
                walk_use(list, &prefix, None, code, add);
            }
        }
        "use_list" => {
            for i in 0..node.named_child_count() as u32 {
                if let Some(child) = node.named_child(i) {
                    walk_use(child, prefix, None, code, add);
                }
            }
        }
        "use_as_clause" => {
            let alias = node.child_by_field_name("alias").map(|a| text(a, code));
            if let Some(path) = node.child_by_field_name("path") {
                walk_use(path, prefix, alias, code, add);
            }
        }
        "use_wildcard" => match node.named_child(0) {
            Some(path) => add(&join(prefix, text(path, code)), None),
            None if !prefix.is_empty() => add(prefix, None),
            None => {}
        },
        "self" => {
            let path = if prefix.is_empty() { "self" } else { prefix };
            add(path, binds(path))
        }
        "scoped_identifier" | "identifier" | "crate" | "super" => {
            let path = join(prefix, text(node, code));
            let b = binds(&path);
            add(&path, b)
        }
        _ => {
            for i in 0..node.child_count() as u32 {
                if let Some(child) = node.child(i) {
                    walk_use(child, prefix, alias, code, add);
                }
            }
        }
    }
}

/// Names of the inline modules (`mod x { … }`) around a node, outermost first.
fn inline_modules(node: Node<'_>, code: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut parent = node.parent();
    while let Some(p) = parent {
        if p.kind() == "mod_item"
            && p.child_by_field_name("body").is_some()
            && let Some(name) = p.child_by_field_name("name")
        {
            names.push(text(name, code).to_owned());
        }
        parent = p.parent();
    }
    names.reverse();
    names
}

/// Rewrite a `self::`/`super::` path written inside inline modules so it is relative to the
/// file's own module instead.
fn from_file_module(inline: &[String], path: &str) -> String {
    if inline.is_empty() {
        return path.to_owned();
    }
    let segments: Vec<&str> = path.split("::").collect();
    match segments[0] {
        "self" => {
            let mut out = vec!["self"];
            out.extend(inline.iter().map(String::as_str));
            out.extend(&segments[1..]);
            out.join("::")
        }
        "super" => {
            let mut depth = inline.len();
            let mut rest = &segments[..];
            while depth > 0 && rest.first() == Some(&"super") {
                depth -= 1;
                rest = &rest[1..];
            }
            if rest.first() == Some(&"super") {
                return rest.join("::");
            }
            let mut out = vec!["self"];
            out.extend(inline[..depth].iter().map(String::as_str));
            out.extend(rest);
            out.join("::")
        }
        _ => path.to_owned(),
    }
}

fn split_leaf(full: &str) -> (String, String) {
    let full = full.trim_matches(':');
    match full.rfind("::") {
        Some(i) => (full[..i].to_owned(), full[i + 2..].to_owned()),
        None => (full.to_owned(), String::new()),
    }
}

fn dedup(imports: &mut Vec<Import>) {
    let mut seen = std::collections::HashSet::new();
    imports.retain(|i| seen.insert((i.module.clone(), i.name.clone(), i.kind, i.file.clone())));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imports::ImportKind;
    use big_code_analysis::LANG;
    use big_code_analysis::tree_sitter::Parser;

    fn facts_of(code: &str) -> FileFacts {
        let mut parser = Parser::new();
        parser
            .set_language(&LANG::Rust.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        facts(&tree, code.as_bytes())
    }

    fn uses_of(code: &str) -> Vec<(String, String)> {
        facts_of(code)
            .imports
            .into_iter()
            .filter(|i| i.kind == ImportKind::Use)
            .map(|i| (i.module, i.name))
            .collect()
    }

    fn pair(m: &str, n: &str) -> (String, String) {
        (m.to_owned(), n.to_owned())
    }

    #[test]
    fn simple_and_grouped_uses() {
        assert_eq!(
            uses_of(
                "use std::collections::HashMap;\nuse crate::proto::{Body, frame::Kind as K, self};\n"
            ),
            [
                pair("std::collections", "HashMap"),
                pair("crate::proto", "Body"),
                pair("crate::proto::frame", "Kind"),
                pair("crate", "proto"),
            ]
        );
    }

    #[test]
    fn wildcards_and_bare_crates() {
        assert_eq!(
            uses_of("use super::*;\nuse serde;\n"),
            [pair("super", ""), pair("serde", "")]
        );
    }

    #[test]
    fn mod_declarations_but_not_inline_modules() {
        let f = facts_of("mod a;\npub mod b;\nmod c { mod d; }\n");
        let declared: Vec<&str> = f
            .imports
            .iter()
            .filter(|i| i.kind == ImportKind::Declare)
            .map(|i| i.module.as_str())
            .collect();
        assert_eq!(declared, ["self::a", "self::b", "self::c::d"]);
    }

    #[test]
    fn uses_inside_inline_modules_are_relative_to_the_file() {
        assert_eq!(
            uses_of("mod inner {\n    use super::Thing;\n    use self::deep::X;\n}\n"),
            [pair("self", "Thing"), pair("self::inner::deep", "X")]
        );
    }

    #[test]
    fn uses_inside_functions_count() {
        assert_eq!(
            uses_of("fn f() { use crate::a::B; }"),
            [pair("crate::a", "B")]
        );
    }

    #[test]
    fn inline_paths_into_this_crate_are_uses() {
        let got = uses_of(
            "fn f(c: crate::config::Config) -> super::Out {\n    crate::store::spool_add(1);\n    crate::a::B::<u8>::new();\n    std::fs::read(\"x\");\n    Vec::new();\n    self::g();\n}\n",
        );
        assert_eq!(
            got,
            [
                pair("crate::config", "Config"),
                pair("super", "Out"),
                pair("crate::store", "spool_add"),
                pair("crate::a", "B"),
            ]
        );
        // Another crate's module by full path is a use too; std and types are not.
        assert_eq!(
            uses_of(
                "fn f() { other::sock::listen(); Vec::<u8>::new(); std::fs::read(1); u8::MAX; str::from_utf8(b); }"
            ),
            [pair("other::sock", "listen")]
        );
        // `self::g` alone is this module's own item: no module to depend on.
        assert!(facts_of("fn f() { self::g(); }").imports.is_empty());
        // Inline paths bind no names (locality counts only names a `use` brings in).
        assert!(
            facts_of("fn f() { crate::a::b(); }").imports[0]
                .binds
                .is_none()
        );
    }

    #[test]
    fn path_attributes_name_the_file() {
        let f = facts_of(
            "#[cfg(kani)]\n#[path = \"proofs/canon.rs\"]\nmod canon_proofs;\nmod plain;\n",
        );
        let files: Vec<Option<&str>> = f.imports.iter().map(|i| i.file.as_deref()).collect();
        assert_eq!(files, [Some("proofs/canon.rs"), None]);
    }

    #[test]
    fn top_level_declarations() {
        let f = facts_of("pub struct S;\nenum E {}\nfn f() {}\ntrait T {}\nmod m;\nimpl S {}\n");
        let names: Vec<&str> = f.declared.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["S", "E", "f", "T", "m"]);
        assert_eq!(f.declared[2], Declared::new("f", 3));
    }

    #[test]
    fn uses_bind_their_last_segment_or_alias() {
        let f = facts_of("use a::B;\nuse c::{D as E, self};\nuse g::*;\n");
        let binds: Vec<Option<&str>> = f.imports.iter().map(|i| i.binds.as_deref()).collect();
        assert_eq!(binds, [Some("B"), Some("E"), Some("c"), None]);
    }
}
