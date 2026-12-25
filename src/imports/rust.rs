//! Rust `use` and `mod` declarations.
//!
//! Ported from ast-metrics' Rust adapter (internal/engine/rust/tree_sitter_rust_adapter.go,
//! `parseUse`, `parseMod`, `inlineModules`, `fromFileModule`; MIT).

use std::collections::HashMap;

use big_code_analysis::tree_sitter::{Node, Tree};

use super::{Declared, FileFacts, Import};
use crate::passes::{At, Visitor};

/// The first component of a `#[path]` file that is relative to the declaring module's own
/// directory rather than its file's: the directory named after the file for a file that isn't
/// `mod.rs` or a crate root (`a/b.rs` holds `a/b/…`), nothing for one that is.
pub const MODULE_DIR: &str = "{module}";

/// Item kinds whose names are in the type namespace, so a path can start with them.
const PATH_ROOTS: &[&str] = &[
    "struct_item",
    "enum_item",
    "union_item",
    "trait_item",
    "type_item",
    "mod_item",
];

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

#[cfg(test)]
fn facts(tree: &Tree, code: &[u8]) -> FileFacts {
    let mut pass = Pass::new(tree, code);
    crate::passes::walk_one(tree.root_node(), &mut pass);
    pass.finish()
}

/// Reading a file's facts: [`Pass::new`] reads its top-level items, the walk its `use`s, `mod`s
/// and paths, and [`Pass::finish`] gives the facts.
pub struct Pass<'a> {
    code: &'a [u8],
    facts: FileFacts,
    scopes: Scopes,
}

impl<'a> Pass<'a> {
    pub fn new(tree: &Tree, code: &'a [u8]) -> Self {
        let root = tree.root_node();
        let mut facts = FileFacts::default();

        let mut cursor = root.walk();
        for item in root.named_children(&mut cursor) {
            if item.kind() == "impl_item" {
                facts.has_impls = true;
            }
            if DECLARING.contains(&item.kind())
                && let Some(name) = item.child_by_field_name("name")
            {
                facts.declared.push(Declared::new(
                    text(name, code),
                    item.start_position().row + 1,
                ));
                // A `pub mod` is the module tree, not an item: uses of it resolve to its file.
                let mut c = item.walk();
                if item.kind() != "mod_item"
                    && item
                        .children(&mut c)
                        .any(|k| k.kind() == "visibility_modifier")
                {
                    facts.exported.push(text(name, code).to_owned());
                }
            }
        }
        Pass {
            code,
            facts,
            scopes: Scopes::default(),
        }
    }

    /// What the file exports, known before the walk.
    pub fn exported(&self) -> &[String] {
        &self.facts.exported
    }

    pub fn finish(mut self) -> FileFacts {
        dedup(&mut self.facts.imports);
        self.facts.runs = binaries_run(self.code);
        self.facts.includes_generated = includes_generated(self.code);
        self.facts.included = included(self.code);
        self.facts
    }
}

impl<'t> Visitor<'t> for Pass<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        let node = at.node;
        let code = self.code;
        if !node.is_named() {
            return false;
        }
        let before = self.facts.imports.len();
        let descend = self.read(node);
        // A path read inside test code (an item under `#[cfg(test)]` or `#[test]`) is a test
        // import: the file needs it to be tested, not to be compiled and run.
        if self.facts.imports.len() > before && in_test_code(node, code) {
            for import in &mut self.facts.imports[before..] {
                import.test_only = true;
            }
        }
        descend
    }
}

impl Pass<'_> {
    /// Reads what `node` imports or declares; whether to read its children.
    fn read(&mut self, node: Node<'_>) -> bool {
        let code = self.code;
        match node.kind() {
            "use_declaration" => {
                uses(node, code, &mut self.scopes, &mut self.facts.imports);
                false
            }
            "mod_item" if node.child_by_field_name("body").is_none() => {
                if let Some(name) = node.child_by_field_name("name") {
                    // `self::` marks the path as relative to the declaring module, which is what
                    // `mod` means, and keeps the resolver from reading it as a crate name.
                    let module = from_file_module(
                        &inline_modules(node, code),
                        &format!("self::{}", text(name, code)),
                    );
                    self.facts.imports.push(
                        Import::declares(module)
                            .in_file(declared_file(node, code))
                            .gated(off_in_tests(node, code))
                            .for_tests(test_only(node, code))
                            .binding(Some(text(name, code).to_owned())),
                    );
                }
                false
            }
            "scoped_identifier" | "scoped_type_identifier" => {
                if let Some(import) = inline_path(node, code, &mut self.scopes) {
                    self.facts.imports.push(import);
                }
                false
            }
            "token_tree" => {
                macro_paths(node, code, &mut self.scopes, &mut self.facts.imports);
                false
            }
            _ => true,
        }
    }
}

/// The literal paths `code` embeds with `include_str!`, `include_bytes!` or `include!`.
fn included(code: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(code);
    let mut out: Vec<String> = Vec::new();
    for mac in ["include_str!", "include_bytes!", "include!"] {
        let mut rest = text.as_ref();
        while let Some(i) = rest.find(mac) {
            // `include!` is also the end of `include_str!`'s name: only whole names count.
            let whole = i == 0 || {
                let b = rest.as_bytes()[i - 1];
                !(b.is_ascii_alphanumeric() || b == b'_')
            };
            rest = &rest[i + mac.len()..];
            let arg = rest.trim_start();
            let Some(arg) = arg.strip_prefix('(').map(str::trim_start) else {
                continue;
            };
            if let (true, Some(lit)) = (whole, arg.strip_prefix('"'))
                && let Some(end) = lit.find('"')
            {
                let path = &lit[..end];
                if !path.is_empty() && !out.iter().any(|p| p == path) {
                    out.push(path.to_owned());
                }
            }
        }
    }
    out
}

/// Whether a `cfg` predicate holds in a plain test build (`cargo test`, nextest): `test` does;
/// a configuration only a tool or `RUSTFLAGS` sets (`kani`, `fuzzing`, `loom`, `miri`) or
/// rustdoc's `doc` doesn't; targets and features may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    Yes,
    No,
    Maybe,
}

/// Configurations Cargo or rustc set for some ordinary builds.
const ORDINARY_CFG: &[&str] = &[
    "unix",
    "windows",
    "target_os",
    "target_family",
    "target_arch",
    "target_pointer_width",
    "target_endian",
    "target_env",
    "target_vendor",
    "target_abi",
    "target_has_atomic",
    "target_feature",
    "debug_assertions",
    "panic",
    "proc_macro",
    "overflow_checks",
    "feature",
    "relocation_model",
    "ub_checks",
    "fmt_debug",
    "sanitize",
];

fn cfg_holds(pred: &str) -> Holds {
    cfg_holds_in(pred, true)
}

/// Whether `pred` holds in a plain build, a test build when `test`.
fn cfg_holds_in(pred: &str, test: bool) -> Holds {
    let pred = pred.trim();
    let (head, args) = match pred.find('(') {
        Some(i) if pred.ends_with(')') => (pred[..i].trim(), Some(&pred[i + 1..pred.len() - 1])),
        _ => (pred, None),
    };
    let parts = |a: &str| -> Vec<Holds> {
        split_top(a)
            .into_iter()
            .map(|p| cfg_holds_in(p, test))
            .collect()
    };
    match (head, args) {
        ("all", Some(a)) => {
            let v = parts(a);
            if v.contains(&Holds::No) {
                Holds::No
            } else if v.iter().all(|h| *h == Holds::Yes) {
                Holds::Yes
            } else {
                Holds::Maybe
            }
        }
        ("any", Some(a)) => {
            let v = parts(a);
            if v.contains(&Holds::Yes) {
                Holds::Yes
            } else if v.iter().all(|h| *h == Holds::No) {
                Holds::No
            } else {
                Holds::Maybe
            }
        }
        ("not", Some(a)) => match cfg_holds_in(a, test) {
            Holds::Yes => Holds::No,
            Holds::No => Holds::Yes,
            Holds::Maybe => Holds::Maybe,
        },
        _ => {
            let name = pred.split('=').next().unwrap_or("").trim();
            match name {
                "test" if test => Holds::Yes,
                "test" => Holds::No,
                _ if ORDINARY_CFG.contains(&name) => Holds::Maybe,
                _ => Holds::No,
            }
        }
    }
}

/// The comma-separated items of a predicate list, nested parentheses and strings kept whole.
fn split_top(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut quoted, mut start) = (Vec::new(), 0, false, 0);
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out.into_iter().filter(|p| !p.trim().is_empty()).collect()
}

/// The `cfg` predicates on a `mod` item, as written without spaces.
fn cfgs(item: Node<'_>, code: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut sibling = item.prev_named_sibling();
    while let Some(node) = sibling {
        if node.kind() != "attribute_item" {
            break;
        }
        let attr: String = text(node, code)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if let Some(pred) = attr
            .strip_prefix("#[cfg(")
            .and_then(|r| r.strip_suffix(")]"))
        {
            out.push(pred.to_owned());
        }
        sibling = node.prev_named_sibling();
    }
    out
}

/// Whether `node` is inside an item marked as test code (`#[cfg(test)]`, `#[test]`, ...), by an
/// attribute before the item or an inner attribute (`#![cfg(test)]`) of a module around it.
fn in_test_code(node: Node<'_>, code: &[u8]) -> bool {
    let mut at = Some(node);
    while let Some(n) = at {
        let mut sibling = n.prev_named_sibling();
        while let Some(s) = sibling {
            match s.kind() {
                "attribute_item" => {
                    if attr_is_test(s.utf8_text(code).unwrap_or("")) {
                        return true;
                    }
                }
                k if k.contains("comment") => {}
                _ => break,
            }
            sibling = s.prev_named_sibling();
        }
        if matches!(n.kind(), "declaration_list" | "source_file") && has_inner_test_attr(n, code) {
            return true;
        }
        at = n.parent();
    }
    false
}

/// Whether a module body (or file) opens with an inner attribute that marks it test code.
fn has_inner_test_attr(body: Node<'_>, code: &[u8]) -> bool {
    let mut cursor = body.walk();
    for child in body.named_children(&mut cursor) {
        match child.kind() {
            "inner_attribute_item" => {
                if attr_is_test(child.utf8_text(code).unwrap_or("")) {
                    return true;
                }
            }
            k if k.contains("comment") => {}
            _ => break,
        }
    }
    false
}

/// Whether an attribute makes the item under it test code: a `cfg` that holds only in a test
/// build (`cfg(test)`, `cfg(all(test, ..))`, not `cfg(any(test, feature = ".."))`, which a
/// feature turns on in production), or a test function's attribute (`#[test]`,
/// `#[tokio::test]`).
fn attr_is_test(attr: &str) -> bool {
    let inner: String = attr
        .trim()
        .trim_start_matches('#')
        .trim_start_matches('!')
        .trim_start_matches('[')
        .trim_end_matches(']')
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    match inner.strip_prefix("cfg(").and_then(|r| r.strip_suffix(')')) {
        Some(pred) => {
            cfg_holds_in(pred, false) == Holds::No && cfg_holds_in(pred, true) != Holds::No
        }
        None => crate::testcode::is_test_attribute(attr),
    }
}

/// Whether a `mod` item is compiled only into its crate's own tests (`#[cfg(test)]`).
fn test_only(item: Node<'_>, code: &[u8]) -> bool {
    cfgs(item, code)
        .iter()
        .any(|p| cfg_holds_in(p, false) == Holds::No && cfg_holds_in(p, true) != Holds::No)
}

/// The `cfg` on a `mod` item that a plain test build never turns on, as written.
fn off_in_tests(item: Node<'_>, code: &[u8]) -> Option<String> {
    cfgs(item, code)
        .into_iter()
        .find(|p| cfg_holds(p) == Holds::No)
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
fn inline_path(node: Node<'_>, code: &[u8], scopes: &mut Scopes) -> Option<Import> {
    path_import(node, code, scopes, text(node, code))
}

/// Paths written inside a macro call's arguments (`vec![generic::Generic]`), which the parser
/// leaves as tokens: each `a::b` run read as `inline_path` reads a path in code.
fn macro_paths(node: Node<'_>, code: &[u8], scopes: &mut Scopes, out: &mut Vec<Import>) {
    let body = text(node, code);
    let bytes = body.as_bytes();
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0;
    while i < bytes.len() {
        // Skip string literals: their text isn't code.
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
            continue;
        }
        if !ident(bytes[i]) || (i > 0 && (ident(bytes[i - 1]) || bytes[i - 1] == b':')) {
            i += 1;
            continue;
        }
        let start = i;
        let mut end = i;
        loop {
            while end < bytes.len() && ident(bytes[end]) {
                end += 1;
            }
            if body[end..].starts_with("::") && bytes.get(end + 2).is_some_and(|&b| ident(b)) {
                end += 2;
            } else {
                break;
            }
        }
        let path = &body[start..end];
        if path.contains("::")
            && let Some(import) = path_import(node, code, scopes, path)
        {
            out.push(import);
        }
        i = end.max(i + 1);
    }
}

/// The import a path written in code stands for (see `inline_path`).
fn path_import(node: Node<'_>, code: &[u8], scopes: &mut Scopes, path: &str) -> Option<Import> {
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
    let full = from_file_module(
        &inline_modules(node, code),
        &scopes.anchor(node, code, &path),
    );
    let (module, name) = split_leaf(&full);
    // `self::item` is this module's own item.
    (module != "self").then(|| Import::uses(module, name).written_in_code())
}

/// The file a `mod x;` names, relative to the declaring file's directory, when the module
/// index can't find it from the module path: its own `#[path]`, or a `mod` inside inline
/// modules one of which has a `#[path]` (`#[path = "dir"] mod m { mod x; }` is `dir/x.rs`). A
/// `#[path]` inside inline modules is relative to their directory, which starts at
/// [`MODULE_DIR`] unless an outer inline module's own `#[path]` replaced it.
fn declared_file(item: Node<'_>, code: &[u8]) -> Option<String> {
    let own = path_attribute(item, code);
    let mut chain = Vec::new();
    let mut parent = item.parent();
    while let Some(p) = parent {
        if p.kind() == "mod_item"
            && p.child_by_field_name("body").is_some()
            && let Some(name) = p.child_by_field_name("name")
        {
            chain.push((text(name, code).to_owned(), path_attribute(p, code)));
        }
        parent = p.parent();
    }
    chain.reverse();
    if chain.is_empty() || (own.is_none() && chain.iter().all(|(_, a)| a.is_none())) {
        return own;
    }
    let mut dir: Vec<String> = Vec::new();
    for (name, attr) in chain {
        match attr {
            Some(a) => dir.push(a),
            None => {
                if dir.is_empty() {
                    dir.push(MODULE_DIR.to_owned());
                }
                dir.push(name);
            }
        }
    }
    let name = item.child_by_field_name("name").map(|n| text(n, code))?;
    dir.push(own.unwrap_or_else(|| format!("{name}.rs")));
    Some(dir.join("/"))
}

/// Per module scope (the file, or an inline module's body), the names of the modules and
/// types declared directly in it: the names a path written there can start with.
#[derive(Default)]
struct Scopes {
    names: HashMap<usize, Vec<String>>,
}

impl Scopes {
    /// `path` anchored with `self::` when its first segment is a module or type declared in
    /// the scope it is written in: Rust reads `inner::X` there as that item, whatever crate has
    /// the same name.
    fn anchor(&mut self, node: Node<'_>, code: &[u8], path: &str) -> String {
        let first = path.split("::").next().unwrap_or("").trim();
        if matches!(first, "" | "crate" | "self" | "super") || !self.declares(node, code, first) {
            return path.to_owned();
        }
        format!("self::{path}")
    }

    fn declares(&mut self, node: Node<'_>, code: &[u8], name: &str) -> bool {
        let mut scope = node;
        while let Some(p) = scope.parent() {
            scope = p;
            if p.kind() == "declaration_list" && p.parent().is_some_and(|m| m.kind() == "mod_item")
            {
                break;
            }
        }
        self.names
            .entry(scope.id())
            .or_insert_with(|| {
                let mut cursor = scope.walk();
                scope
                    .named_children(&mut cursor)
                    .filter(|item| PATH_ROOTS.contains(&item.kind()))
                    .filter_map(|item| item.child_by_field_name("name"))
                    .map(|n| text(n, code).to_owned())
                    .collect()
            })
            .iter()
            .any(|n| n == name)
    }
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
fn uses(node: Node<'_>, code: &[u8], scopes: &mut Scopes, out: &mut Vec<Import>) {
    let inline = inline_modules(node, code);
    let mut add = |full: &str, binds: Option<String>| {
        let full = full.trim();
        if full.is_empty() {
            return;
        }
        let full = from_file_module(&inline, &scopes.anchor(node, code, full));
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
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                walk_use(child, prefix, None, code, add);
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
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                walk_use(child, prefix, alias, code, add);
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

/// An import written in production code and in test code stays a production import: the copy
/// kept is test-only only when every copy was.
fn dedup(imports: &mut Vec<Import>) {
    let mut seen = std::collections::HashMap::new();
    let mut kept: Vec<Import> = Vec::new();
    for i in imports.drain(..) {
        let key = (i.module.clone(), i.name.clone(), i.kind, i.file.clone());
        match seen.get(&key) {
            Some(&at) => {
                let first: &mut Import = &mut kept[at];
                first.test_only &= i.test_only;
            }
            None => {
                seen.insert(key, kept.len());
                kept.push(i);
            }
        }
    }
    *imports = kept;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imports::ImportKind;
    use big_code_analysis::LANG;
    use big_code_analysis::tree_sitter::Parser;

    #[test]
    fn exported_items_are_the_pub_ones_not_modules() {
        let f = facts_of("pub struct A;\nstruct B;\npub(crate) fn c() {}\nfn d() {}\npub mod m;\n");
        assert_eq!(f.exported, ["A", "c"]);
    }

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

    #[test]
    fn embedded_files_are_included() {
        let f = facts_of(
            "const A: &str = include_str!(\"../../fwd/src/lib.rs\");\nconst B: &[u8] = include_bytes!( \"x.bin\" );\ninclude!(\"gen.rs\");\ninclude!(concat!(env!(\"OUT_DIR\"), \"/g.rs\"));\n",
        );
        assert_eq!(f.included, ["../../fwd/src/lib.rs", "x.bin", "gen.rs"]);
    }

    #[test]
    fn cfg_predicates_in_a_plain_test_build() {
        for (pred, want) in [
            ("test", Holds::Yes),
            ("kani", Holds::No),
            ("fuzzing", Holds::No),
            ("doc", Holds::No),
            ("unix", Holds::Maybe),
            ("feature = \"x\"", Holds::Maybe),
            ("not(kani)", Holds::Yes),
            ("any(test, kani)", Holds::Yes),
            ("all(test, kani)", Holds::No),
            ("all(unix, not(miri))", Holds::Maybe),
            ("any(kani, fuzzing)", Holds::No),
        ] {
            assert_eq!(cfg_holds(pred), want, "{pred}");
        }
    }

    #[test]
    fn a_mod_behind_a_tool_only_cfg_is_gated() {
        let f = facts_of(
            "#[cfg(kani)]\n#[path = \"proofs/canon.rs\"]\nmod proofs;\n#[cfg(test)]\nmod tests;\n#[cfg(unix)]\nmod sys;\n",
        );
        let gate = |m: &str| {
            f.imports
                .iter()
                .find(|i| i.module == format!("self::{m}"))
                .unwrap()
                .only_under
                .clone()
        };
        assert_eq!(gate("proofs").as_deref(), Some("kani"));
        assert_eq!((gate("tests"), gate("sys")), (None, None));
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
    fn paths_inside_macro_calls_are_uses() {
        let got = uses_of(
            "fn f() {\n    let v = vec![generic::Generic, \"a::b\"];\n    assert_eq!(crate::x::y(), 1);\n    println!(\"{}\", std::mem::size_of::<u8>());\n}\n",
        );
        assert!(got.contains(&pair("generic", "Generic")), "{got:?}");
        assert!(got.contains(&pair("crate::x", "y")), "{got:?}");
        assert!(
            !got.iter().any(|(m, _)| m.contains("std") || m == "a"),
            "{got:?}"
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
    fn paths_starting_with_a_module_in_scope_are_anchored() {
        assert_eq!(
            uses_of(
                "mod util { pub fn x() {} }\nfn f() { util::x(); }\nmod a {\n    use delta::T;\n    mod c { pub struct Y; }\n    struct Z { y: c::Y }\n}\n"
            ),
            [
                pair("self::util", "x"),
                pair("delta", "T"),
                pair("self::a::c", "Y"),
            ]
        );
        // `util` is in scope only in the module that declares it.
        assert_eq!(
            uses_of("mod util {}\nmod b { fn g() { util::x(); } }\n"),
            [pair("util", "x")]
        );
    }

    #[test]
    fn files_of_mods_inside_inline_modules() {
        let f = facts_of(
            "mod n {\n    #[path = \"q.rs\"]\n    mod q;\n    mod plain;\n}\n#[path = \"models\"]\nmod m {\n    mod user;\n    mod s { mod t; }\n}\n",
        );
        let files: Vec<(&str, Option<&str>)> = f
            .imports
            .iter()
            .map(|i| (i.module.as_str(), i.file.as_deref()))
            .collect();
        assert_eq!(
            files,
            [
                ("self::n::q", Some("{module}/n/q.rs")),
                ("self::n::plain", None),
                ("self::m::user", Some("models/user.rs")),
                ("self::m::s::t", Some("models/s/t.rs")),
            ]
        );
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
