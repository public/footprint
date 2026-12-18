//! Degrees of freedom in a file's exported interface (fp-8sv.19): how many independent
//! choices a caller must make, or can get wrong, to use each exported function or method, and
//! to construct each exported struct/class/options object.
//!
//! Measured only. Per exported function or method:
//!
//! - each parameter by looseness: a precise type (a domain type, an enum, a newtype)
//!   [`DOF_PRECISE_PARAM`]; `bool` [`DOF_BOOL_PARAM`] (a hidden mode); a free string, `any` /
//!   `interface{}` / `object` or an untyped Python/JavaScript parameter [`DOF_LOOSE_PARAM`];
//!   `Option` / `Optional` / `T | None` / `?` or a nullable TypeScript union adds
//!   [`DOF_OPTIONAL_PARAM`] and a default value adds [`DOF_DEFAULTED_PARAM`]; `*args` /
//!   `**kwargs` / a rest or variadic parameter [`DOF_REST_PARAM`];
//! - order rules, each adding [`DOF_ORDER_RULE`]: it belongs to a paired operation
//!   (`crate::measure::paired_operations`), a sequential pair (`crate::cohesion`), or a rule
//!   comment directly above it names another of the file's functions.
//!
//! An exported type's construction surface is one more interface item: the public fields of a
//! Rust struct or Go struct type (struct/composite literal), or the public fields of a Python
//! or TypeScript class not already named by its constructor's parameters. Constructors
//! (`new`, `NewX`, `__init__`, `constructor`) are exported methods; a builder setter returning
//! `Self`/`this` is an exported method too, so its parameters count.
//!
//! Collected in the hazards walk (no second pass over the tree).

use std::collections::{BTreeSet, HashSet};

use big_code_analysis::tree_sitter::Node;

use crate::imports::FileFacts;
use crate::lang::Language;

/// A precise parameter type (a domain type, enum, newtype): one choice.
pub const DOF_PRECISE_PARAM: u32 = 1;
/// A `bool` parameter: a hidden mode.
pub const DOF_BOOL_PARAM: u32 = 2;
/// A free string, `any` / `interface{}` / `object`, or an untyped parameter.
pub const DOF_LOOSE_PARAM: u32 = 2;
/// A parameter the caller may skip (`Option`, `Optional`, `T | None`, `?`) or a field that
/// may be omitted (over its type's base weight).
pub const DOF_OPTIONAL_PARAM: u32 = 1;
/// A defaulted parameter or field initialiser (over its type's base weight).
pub const DOF_DEFAULTED_PARAM: u32 = 1;
/// `*args`, `**kwargs`, a rest or variadic parameter.
pub const DOF_REST_PARAM: u32 = 3;
/// Each order rule a function is under (paired operation, sequential pair, rule comment).
pub const DOF_ORDER_RULE: u32 = 2;

/// One exported function or method's degrees of freedom, to match a `FunctionMetrics` row.
#[derive(Clone, Debug, PartialEq)]
pub struct FunctionDof {
    /// Its own name, as the tree gives it (`save`, `__init__`, `constructor`).
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub dof: u32,
}

struct FnItem {
    /// Scope-qualified as `measure` names functions (`Type.method`, else `name`).
    qualified: String,
    name: String,
    start_line: usize,
    end_line: usize,
    exported: bool,
    dof: u32,
    bool_params: u32,
}

struct TypeItem {
    start_line: usize,
    dof: u32,
}

/// What the hazards walk collected.
#[derive(Default)]
pub struct Collector {
    functions: Vec<FnItem>,
    types: Vec<TypeItem>,
}

fn text<'a>(n: Node<'_>, code: &'a [u8]) -> &'a str {
    n.utf8_text(code).unwrap_or("")
}

fn has_kind(n: Node<'_>, kind: &str) -> bool {
    let mut c = n.walk();
    n.children(&mut c).any(|k| k.kind() == kind)
}

/// An identifier token's first character is an upper-case letter (Go's export rule).
fn go_exported(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_uppercase())
}

/// The `...` inner text of a generic wrapper naming `name` (`Option<T>`, `Optional[T]`).
fn generic_inner<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let s = s.trim();
    let lt = s.find('<')?;
    let head = s[..lt]
        .trim()
        .rsplit("::")
        .next()
        .unwrap_or("")
        .rsplit('.')
        .next()
        .unwrap_or("")
        .trim();
    if head != name {
        return None;
    }
    let rest = s[lt + 1..].trim_end();
    let mut depth = 1i32;
    for (i, b) in rest.bytes().enumerate() {
        match b {
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(rest[..i].trim());
                }
            }
            _ => {}
        }
    }
    None
}

/// Split `s` on `sep` at bracket/paren/brace depth zero.
fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '<' | '[' | '(' | '{' => depth += 1,
            '>' | ']' | ')' | '}' => depth -= 1,
            _ if c == sep && depth == 0 => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

// --- Rust ---

fn rust_has_vis(n: Node<'_>) -> bool {
    has_kind(n, "visibility_modifier")
}

fn rust_type(t: &str) -> (u32, bool) {
    let mut s = t.trim();
    // Strip references and lifetimes.
    loop {
        let st = s.trim();
        let Some(rest) = st.strip_prefix('&') else {
            break;
        };
        let mut r = rest.trim_start();
        if let Some(lifetime) = r.strip_prefix('\'') {
            let skip = lifetime
                .char_indices()
                .find(|(_, c)| c.is_whitespace())
                .map_or(lifetime.len(), |(i, _)| i);
            r = lifetime[skip..].trim_start();
        }
        if let Some(rest) = r.strip_prefix("mut ") {
            r = rest.trim_start();
        }
        s = r;
    }
    if let Some(inner) = generic_inner(s, "Option") {
        let (w, _) = rust_type(inner);
        return (w + DOF_OPTIONAL_PARAM, false);
    }
    let base = s
        .trim_end_matches('!')
        .rsplit("::")
        .next()
        .unwrap_or(s)
        .trim();
    if base == "bool" {
        (DOF_BOOL_PARAM, true)
    } else if matches!(base, "str" | "String" | "Any" | "any") {
        (DOF_LOOSE_PARAM, false)
    } else {
        (DOF_PRECISE_PARAM, false)
    }
}

fn rust_params(params: Node<'_>, code: &[u8]) -> (u32, u32) {
    let (mut dof, mut bools) = (0u32, 0u32);
    let mut c = params.walk();
    for p in params.named_children(&mut c) {
        match p.kind() {
            "self_parameter" | "line_comment" | "block_comment" => {}
            "variadic_parameter" => dof += DOF_REST_PARAM,
            "parameter" => {
                let ty = p.child_by_field_name("type").map_or("", |t| text(t, code));
                let (w, b) = rust_type(ty);
                dof += w;
                bools += u32::from(b);
            }
            _ => {}
        }
    }
    (dof, bools)
}

fn rust_struct_dof(n: Node<'_>, code: &[u8]) -> u32 {
    let Some(body) = n.child_by_field_name("body") else {
        return 0;
    };
    let mut dof = 0u32;
    match body.kind() {
        "field_declaration_list" => {
            let mut c = body.walk();
            for f in body.named_children(&mut c) {
                if f.kind() == "field_declaration" && rust_has_vis(f) {
                    let ty = f.child_by_field_name("type").map_or("", |t| text(t, code));
                    dof += rust_type(ty).0;
                }
            }
        }
        "ordered_field_declaration_list" => {
            let mut public = false;
            let mut c = body.walk();
            for f in body.named_children(&mut c) {
                if f.kind() == "visibility_modifier" {
                    public = true;
                } else if f.kind() == "attribute_item" || f.kind() == "line_comment" {
                    // not a field
                } else {
                    if public {
                        dof += rust_type(text(f, code)).0;
                    }
                    public = false;
                }
            }
        }
        _ => {}
    }
    dof
}

/// The line a Rust function is declared on: its `function_item` starts at the `fn` token.
fn rust_visit(n: Node<'_>, code: &[u8], exported: &HashSet<&str>, c: &mut Collector) {
    match n.kind() {
        "function_item" | "function_signature_item" => {
            let Some(name_node) = n.child_by_field_name("name") else {
                return;
            };
            let name = text(name_node, code).trim().to_owned();
            if name.is_empty() {
                return;
            }
            let parent = n.parent();
            let (scope, exported_item) = match parent.map(|p| p.kind()) {
                Some("source_file") => (
                    String::new(),
                    rust_has_vis(n) && exported.contains(name.as_str()),
                ),
                Some("declaration_list") => {
                    let grand = parent.and_then(|p| p.parent());
                    match grand.map(|g| g.kind()) {
                        Some("impl_item") => {
                            let g = grand.unwrap();
                            let ty_name = g
                                .child_by_field_name("type")
                                .map_or("", |t| text(t, code))
                                .split('<')
                                .next()
                                .unwrap_or("")
                                .trim()
                                .to_owned();
                            let trait_impl = g.child_by_field_name("trait").is_some();
                            let public = (rust_has_vis(n) || trait_impl)
                                && exported.contains(ty_name.as_str());
                            (ty_name, public)
                        }
                        Some("trait_item") => {
                            let g = grand.unwrap();
                            let trait_name = g
                                .child_by_field_name("name")
                                .map_or("", |t| text(t, code))
                                .trim()
                                .to_owned();
                            let public = exported.contains(trait_name.as_str());
                            (trait_name, public)
                        }
                        _ => return,
                    }
                }
                _ => return,
            };
            let (dof, bools) = n
                .child_by_field_name("parameters")
                .map_or((0, 0), |p| rust_params(p, code));
            let qualified = if scope.is_empty() {
                name.clone()
            } else {
                format!("{scope}.{name}")
            };
            c.functions.push(FnItem {
                qualified,
                name,
                start_line: n.start_position().row + 1,
                end_line: n.end_position().row + 1,
                exported: exported_item,
                dof,
                bool_params: bools,
            });
        }
        "struct_item" if n.parent().is_some_and(|p| p.kind() == "source_file") => {
            let Some(name) = n.child_by_field_name("name") else {
                return;
            };
            let name = text(name, code).trim();
            if !exported.contains(name) || !rust_has_vis(n) {
                return;
            }
            c.types.push(TypeItem {
                start_line: n.start_position().row + 1,
                dof: rust_struct_dof(n, code),
            });
        }
        _ => {}
    }
}

// --- Go ---

fn go_type(t: &str) -> (u32, bool) {
    let s = t.trim().trim_start_matches('*').trim();
    if s.starts_with("...") {
        return (DOF_REST_PARAM, false);
    }
    let squashed: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    match squashed.as_str() {
        "bool" => (DOF_BOOL_PARAM, true),
        "string" => (DOF_LOOSE_PARAM, false),
        "any" | "interface{}" | "object" => (DOF_LOOSE_PARAM, false),
        _ => (DOF_PRECISE_PARAM, false),
    }
}

fn go_names_count(p: Node<'_>, code: &[u8]) -> usize {
    let type_id = p.child_by_field_name("type").map(|t| t.id());
    let mut c = p.walk();
    let n = p
        .named_children(&mut c)
        .filter(|k| {
            matches!(k.kind(), "identifier" | "field_identifier")
                && Some(k.id()) != type_id
                && !text(*k, code).trim().is_empty()
        })
        .count();
    n.max(1)
}

fn go_params(params: Node<'_>, code: &[u8]) -> (u32, u32) {
    let (mut dof, mut bools) = (0u32, 0u32);
    let mut c = params.walk();
    for p in params.named_children(&mut c) {
        let count = go_names_count(p, code) as u32;
        match p.kind() {
            "parameter_declaration" => {
                let ty = p.child_by_field_name("type").map_or("", |t| text(t, code));
                let (w, b) = go_type(ty);
                dof += w * count;
                if b {
                    bools += count;
                }
            }
            "variadic_parameter_declaration" => dof += DOF_REST_PARAM * count,
            _ => {}
        }
    }
    (dof, bools)
}

fn go_visit(n: Node<'_>, code: &[u8], exported: &HashSet<&str>, c: &mut Collector) {
    match n.kind() {
        "function_declaration" | "method_declaration" => {
            let Some(name_node) = n.child_by_field_name("name") else {
                return;
            };
            let name = text(name_node, code).trim().to_owned();
            if name.is_empty() {
                return;
            }
            let scope = if n.kind() == "method_declaration" {
                n.child_by_field_name("receiver")
                    .and_then(|r| {
                        let mut c = r.walk();
                        r.named_children(&mut c).next()
                    })
                    .and_then(|p| p.child_by_field_name("type"))
                    .map(|t| {
                        text(t, code)
                            .trim()
                            .trim_start_matches('*')
                            .split('[')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_owned()
                    })
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let exported_item = go_exported(&name)
                && (n.kind() == "method_declaration" || exported.contains(name.as_str()));
            let (dof, bools) = n
                .child_by_field_name("parameters")
                .map_or((0, 0), |p| go_params(p, code));
            let qualified = if scope.is_empty() {
                name.clone()
            } else {
                format!("{scope}.{name}")
            };
            c.functions.push(FnItem {
                qualified,
                name,
                start_line: n.start_position().row + 1,
                end_line: n.end_position().row + 1,
                exported: exported_item,
                dof,
                bool_params: bools,
            });
        }
        "type_spec" => {
            let Some(name_node) = n.child_by_field_name("name") else {
                return;
            };
            let name = text(name_node, code).trim().to_owned();
            if !go_exported(&name) || !exported.contains(name.as_str()) {
                return;
            }
            let Some(ty) = n.child_by_field_name("type") else {
                return;
            };
            if ty.kind() != "struct_type" {
                return;
            }
            let mut dof = 0u32;
            let mut c2 = ty.walk();
            if let Some(list) = ty
                .named_children(&mut c2)
                .find(|k| k.kind() == "field_declaration_list")
            {
                let mut f = list.walk();
                for field in list.named_children(&mut f) {
                    if field.kind() != "field_declaration" {
                        continue;
                    }
                    let ty = field
                        .child_by_field_name("type")
                        .map_or("", |t| text(t, code));
                    let type_id = field.child_by_field_name("type").map(|t| t.id());
                    let mut fnames = 0usize;
                    let mut fc = field.walk();
                    for nm in field.named_children(&mut fc) {
                        if nm.kind() == "field_identifier"
                            && Some(nm.id()) != type_id
                            && go_exported(text(nm, code).trim())
                        {
                            fnames += 1;
                        }
                    }
                    // An embedded exported type is a settable field named by its type.
                    if fnames == 0 && field.named_child(0).is_some() {
                        let t = field
                            .child_by_field_name("type")
                            .map_or("", |t| text(t, code))
                            .trim()
                            .trim_start_matches('*');
                        let base = t.split(['[', '.']).next_back().unwrap_or(t).trim();
                        if go_exported(base) {
                            fnames = 1;
                        }
                    }
                    dof += go_type(ty).0 * fnames as u32;
                }
            }
            c.types.push(TypeItem {
                start_line: n.start_position().row + 1,
                dof,
            });
        }
        _ => {}
    }
}

// --- Python ---

fn python_param_type(t: Option<&str>) -> (u32, bool) {
    let Some(t) = t.map(str::trim).filter(|s| !s.is_empty()) else {
        return (DOF_LOOSE_PARAM, false);
    };
    // `X | None` (top level).
    let parts = split_top_level(t, '|');
    let mut optional = false;
    let mut rest = Vec::new();
    for p in &parts {
        let p = p.trim();
        if p == "None" || p == "NoneType" {
            optional = true;
        } else {
            rest.push(p);
        }
    }
    let base = if rest.len() == 1 { rest[0] } else { t };
    // Python's `Optional[T]` / `typing.Optional[T]` uses brackets.
    let lb = base.find('[');
    if let Some(lt) = lb {
        let head = base[..lt].trim().rsplit('.').next().unwrap_or("").trim();
        let inner = base[lt + 1..].trim_end();
        if head == "Optional"
            && let Some(inner) = inner.strip_suffix(']')
        {
            let (w, _) = python_param_type(Some(inner));
            return (w + DOF_OPTIONAL_PARAM, false);
        }
    }
    let clean = base
        .split('[')
        .next()
        .unwrap_or(base)
        .rsplit('.')
        .next()
        .unwrap_or(base)
        .trim();
    let (w, b) = match clean {
        "bool" => (DOF_BOOL_PARAM, true),
        "str" => (DOF_LOOSE_PARAM, false),
        "Any" | "object" => (DOF_LOOSE_PARAM, false),
        _ => (DOF_PRECISE_PARAM, false),
    };
    (
        w + if optional { DOF_OPTIONAL_PARAM } else { 0 },
        if optional { false } else { b },
    )
}

fn python_name_of(node: Node<'_>, code: &[u8]) -> Option<String> {
    match node.kind() {
        "identifier" => Some(text(node, code).trim().to_owned()),
        _ => {
            let mut c = node.walk();
            node.named_children(&mut c)
                .find(|x| x.kind() == "identifier")
                .map(|x| text(x, code).trim().to_owned())
        }
    }
}

/// Python parameter list: weights, bool count, and the parameter names.
fn python_params(params: Node<'_>, code: &[u8], exclude_receiver: bool) -> (u32, u32, Vec<String>) {
    let (mut dof, mut bools) = (0u32, 0u32);
    let mut names = Vec::new();
    let mut c = params.walk();
    let mut first = true;
    for p in params.named_children(&mut c) {
        let kind = p.kind();
        if matches!(
            kind,
            "keyword_separator" | "positional_separator" | "line_comment" | "comment"
        ) {
            continue;
        }
        // The name, type, default and variadic-ness of this parameter.
        let mut name_node = None;
        let mut type_node = p.child_by_field_name("type");
        let mut has_default = p.child_by_field_name("value").is_some();
        let mut variadic = matches!(kind, "list_splat_pattern" | "dictionary_splat_pattern");
        match kind {
            "identifier" => name_node = Some(p),
            "typed_parameter" => {
                let mut cc = p.walk();
                for ch in p.named_children(&mut cc) {
                    if Some(ch.id()) == type_node.map(|t| t.id()) {
                        continue;
                    }
                    if ch.kind() == "type" {
                        type_node = Some(ch);
                    } else if name_node.is_none() {
                        name_node = Some(ch);
                        if matches!(ch.kind(), "list_splat_pattern" | "dictionary_splat_pattern") {
                            variadic = true;
                        }
                    }
                }
            }
            "default_parameter" => {
                name_node = p.child_by_field_name("name").or_else(|| {
                    let mut cc = p.walk();
                    p.named_children(&mut cc).next()
                });
                has_default = true;
            }
            "typed_default_parameter" => {
                name_node = p.child_by_field_name("name");
                has_default = true;
            }
            "list_splat_pattern" | "dictionary_splat_pattern" => {
                name_node = p.child_by_field_name("name").or_else(|| p.named_child(0));
                variadic = true;
            }
            _ => {}
        }
        if variadic && kind != "list_splat_pattern" && kind != "dictionary_splat_pattern" {
            // A star pattern nested in a typed parameter keeps its star's weight.
        }
        let name = name_node
            .and_then(|n| python_name_of(n, code))
            .unwrap_or_default();
        if exclude_receiver && first {
            first = false;
            continue;
        }
        first = false;
        if !name.is_empty() {
            names.push(name);
        }
        if variadic {
            dof += DOF_REST_PARAM;
            continue;
        }
        let ty_text = type_node.map(|t| text(t, code));
        let (w, b) = python_param_type(ty_text);
        dof += w;
        bools += u32::from(b);
        if has_default {
            dof += DOF_DEFAULTED_PARAM;
        }
    }
    (dof, bools, names)
}

/// The `function_definition` a class's block declares as `__init__`, if any.
fn python_init_params(class: Node<'_>, code: &[u8]) -> Vec<String> {
    let Some(body) = class.child_by_field_name("body") else {
        return Vec::new();
    };
    let mut c = body.walk();
    for item in body.named_children(&mut c) {
        let f = if item.kind() == "decorated_definition" {
            match item.child_by_field_name("definition") {
                Some(d) if d.kind() == "function_definition" => d,
                _ => continue,
            }
        } else if item.kind() == "function_definition" {
            item
        } else {
            continue;
        };
        if f.child_by_field_name("name")
            .is_some_and(|n| text(n, code).trim() == "__init__")
            && let Some(params) = f.child_by_field_name("parameters")
        {
            return python_params(params, code, true).2;
        }
    }
    Vec::new()
}

fn python_visit(n: Node<'_>, code: &[u8], exported: &HashSet<&str>, c: &mut Collector) {
    match n.kind() {
        "function_definition" | "class_definition" => {
            let Some(name_node) = n.child_by_field_name("name") else {
                return;
            };
            let name = text(name_node, code).trim().to_owned();
            if name.is_empty() {
                return;
            }
            // A decorated definition wraps the def/class; its parent is the real scope.
            let (outer, parent) = match n.parent() {
                Some(p) if p.kind() == "decorated_definition" => (Some(p), p.parent()),
                Some(p) => (None, Some(p)),
                None => (None, None),
            };
            let is_static = outer.is_some_and(|o| text(o, code).contains("@staticmethod"));
            match n.kind() {
                "function_definition" => {
                    let (scope, exported_item) = match parent.map(|p| p.kind()) {
                        Some("module") => (
                            String::new(),
                            !name.starts_with('_') && exported.contains(name.as_str()),
                        ),
                        Some("block") => {
                            let Some(class) = parent.and_then(|p| p.parent()) else {
                                return;
                            };
                            if class.kind() != "class_definition" {
                                return; // nested function
                            }
                            let class_name = class
                                .child_by_field_name("name")
                                .map_or("", |c| text(c, code))
                                .trim()
                                .to_owned();
                            let class_exported = exported.contains(class_name.as_str());
                            let public = !name.starts_with('_') || name == "__init__";
                            (class_name, class_exported && public)
                        }
                        _ => return,
                    };
                    let receiver = parent.is_some_and(|p| p.kind() == "block") && !is_static;
                    let (dof, bools, _) = n
                        .child_by_field_name("parameters")
                        .map_or((0, 0, Vec::new()), |p| python_params(p, code, receiver));
                    let qualified = if scope.is_empty() {
                        name.clone()
                    } else {
                        format!("{scope}.{name}")
                    };
                    c.functions.push(FnItem {
                        qualified,
                        name,
                        start_line: n.start_position().row + 1,
                        end_line: n.end_position().row + 1,
                        exported: exported_item,
                        dof,
                        bool_params: bools,
                    });
                }
                "class_definition" => {
                    if !parent.is_some_and(|p| p.kind() == "module")
                        || name.starts_with('_')
                        || !exported.contains(name.as_str())
                    {
                        return;
                    }
                    let inits = python_init_params(n, code);
                    let mut dof = 0u32;
                    let mut fields = 0usize;
                    if let Some(body) = n.child_by_field_name("body") {
                        let mut c2 = body.walk();
                        for stmt in body.named_children(&mut c2) {
                            if stmt.kind() != "expression_statement" {
                                continue;
                            }
                            let mut sc = stmt.walk();
                            for expr in stmt.named_children(&mut sc) {
                                if expr.kind() != "assignment" {
                                    continue;
                                }
                                let Some(left) = expr.child_by_field_name("left") else {
                                    continue;
                                };
                                if left.kind() != "identifier" {
                                    continue;
                                }
                                let fname = text(left, code).trim();
                                if fname.starts_with('_') || inits.iter().any(|i| i == fname) {
                                    continue;
                                }
                                let ty = expr.child_by_field_name("type").map(|t| text(t, code));
                                let (mut w, _) = python_param_type(ty);
                                if expr.child_by_field_name("right").is_some() {
                                    w += DOF_DEFAULTED_PARAM;
                                }
                                dof += w;
                                fields += 1;
                            }
                        }
                    }
                    if fields > 0 {
                        c.types.push(TypeItem {
                            start_line: n.start_position().row + 1,
                            dof,
                        });
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

// --- TypeScript / JavaScript ---

fn ts_type(t: Option<&str>) -> (u32, bool) {
    let Some(t) = t.map(str::trim).filter(|s| !s.is_empty()) else {
        return (DOF_LOOSE_PARAM, false);
    };
    let s = t.trim_start_matches(':').trim();
    let parts = split_top_level(s, '|');
    let mut optional = false;
    let mut rest = Vec::new();
    for p in &parts {
        let p = p.trim();
        if matches!(p, "null" | "undefined") {
            optional = true;
        } else {
            rest.push(p);
        }
    }
    let base = if rest.len() == 1 {
        rest[0]
    } else if rest.is_empty() {
        "any"
    } else {
        rest[0]
    };
    let base = base
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .trim();
    if let Some(inner) = generic_inner(base, "Optional") {
        let (w, _) = ts_type(Some(inner));
        return (w + DOF_OPTIONAL_PARAM, false);
    }
    let (w, b) = match base {
        "boolean" | "bool" => (DOF_BOOL_PARAM, true),
        "string" => (DOF_LOOSE_PARAM, false),
        "any" | "unknown" | "object" => (DOF_LOOSE_PARAM, false),
        "" => (DOF_LOOSE_PARAM, false),
        _ => (DOF_PRECISE_PARAM, false),
    };
    (
        w + if optional { DOF_OPTIONAL_PARAM } else { 0 },
        if optional { false } else { b },
    )
}

fn ts_private(n: Node<'_>, code: &[u8]) -> bool {
    let mut c = n.walk();
    n.children(&mut c).any(|k| {
        (k.kind() == "accessibility_modifier" || k.kind() == "private_property_identifier")
            && (k.kind() == "private_property_identifier"
                || matches!(text(k, code).trim(), "private" | "protected"))
    })
}

fn ts_static(n: Node<'_>) -> bool {
    has_kind(n, "static")
}

fn ts_optional_token(n: Node<'_>, code: &[u8]) -> bool {
    let mut c = n.walk();
    n.children(&mut c)
        .any(|k| k.kind() == "?" || text(k, code).trim() == "?")
        || text(n, code).split(':').next().unwrap_or("").contains('?')
}

/// TypeScript parameter list: weights, bool count, and names.
fn ts_params(params: Node<'_>, code: &[u8]) -> (u32, u32, Vec<String>) {
    let (mut dof, mut bools) = (0u32, 0u32);
    let mut names = Vec::new();
    let mut c = params.walk();
    for p in params.named_children(&mut c) {
        let kind = p.kind();
        match kind {
            "required_parameter" | "optional_parameter" => {
                let Some(pattern) = p.child_by_field_name("pattern") else {
                    continue;
                };
                let (name, mut default) = if pattern.kind() == "assignment_pattern" {
                    let n = pattern
                        .child_by_field_name("left")
                        .map_or("", |n| text(n, code));
                    (n.trim().to_owned(), true)
                } else {
                    (text(pattern, code).trim().to_owned(), false)
                };
                if name == "this" || name.is_empty() {
                    continue;
                }
                default = default || p.child_by_field_name("value").is_some();
                let optional = kind == "optional_parameter" || ts_optional_token(p, code);
                let ty = p.child_by_field_name("type").map(|t| text(t, code));
                let (mut w, b) = ts_type(ty);
                if optional {
                    w += DOF_OPTIONAL_PARAM;
                }
                if default {
                    w += DOF_DEFAULTED_PARAM;
                }
                dof += w;
                if b && !optional {
                    bools += 1;
                }
                names.push(name);
            }
            "rest_pattern" => {
                dof += DOF_REST_PARAM;
                if let Some(n) = p
                    .child_by_field_name("pattern")
                    .or_else(|| p.named_child(0))
                    && n.kind() == "identifier"
                {
                    names.push(text(n, code).trim().to_owned());
                }
            }
            "identifier" => {
                // A single unparenthesised arrow parameter.
                let name = text(p, code).trim();
                if !name.is_empty() && name != "this" {
                    names.push(name.to_owned());
                    dof += DOF_LOOSE_PARAM;
                }
            }
            _ => {}
        }
    }
    (dof, bools, names)
}

fn ts_class_of(n: Node<'_>, code: &[u8]) -> Option<String> {
    // Walk up to the class a method belongs to.
    let mut cur = n.parent();
    while let Some(p) = cur {
        if matches!(
            p.kind(),
            "class_declaration" | "abstract_class_declaration" | "class"
        ) {
            return Some(
                p.child_by_field_name("name")
                    .map_or("", |n| text(n, code))
                    .trim()
                    .to_owned(),
            );
        }
        if matches!(p.kind(), "function_declaration" | "program") {
            return None;
        }
        cur = p.parent();
    }
    None
}

fn ts_visit(n: Node<'_>, code: &[u8], exported: &HashSet<&str>, c: &mut Collector) {
    match n.kind() {
        "function_declaration" | "generator_function_declaration" => {
            let Some(name_node) = n.child_by_field_name("name") else {
                return;
            };
            let name = text(name_node, code).trim().to_owned();
            if name.is_empty() {
                return;
            }
            let top = n.parent().is_some_and(|p| {
                p.kind() == "program"
                    || (p.kind() == "export_statement"
                        && p.parent().is_some_and(|pp| pp.kind() == "program"))
            });
            let exported_item = top && exported.contains(name.as_str());
            let (dof, bools) = n.child_by_field_name("parameters").map_or((0, 0), |p| {
                let (d, b, _) = ts_params(p, code);
                (d, b)
            });
            c.functions.push(FnItem {
                qualified: name.clone(),
                name,
                start_line: n.start_position().row + 1,
                end_line: n.end_position().row + 1,
                exported: exported_item,
                dof,
                bool_params: bools,
            });
        }
        "method_definition" => {
            let Some(class_name) = ts_class_of(n, code) else {
                return;
            };
            let Some(name_node) = n.child_by_field_name("name") else {
                return;
            };
            let name = text(name_node, code).trim().to_owned();
            if name.is_empty() || name.starts_with('#') {
                return;
            }
            let exported_item = exported.contains(class_name.as_str()) && !ts_private(n, code);
            let (dof, bools) = n.child_by_field_name("parameters").map_or((0, 0), |p| {
                let (d, b, _) = ts_params(p, code);
                (d, b)
            });
            let qualified = if class_name.is_empty() {
                name.clone()
            } else {
                format!("{class_name}.{name}")
            };
            c.functions.push(FnItem {
                qualified,
                name,
                start_line: n.start_position().row + 1,
                end_line: n.end_position().row + 1,
                exported: exported_item,
                dof,
                bool_params: bools,
            });
        }
        "variable_declarator" => {
            let Some(name_node) = n.child_by_field_name("name") else {
                return;
            };
            if name_node.kind() != "identifier" {
                return;
            }
            let name = text(name_node, code).trim().to_owned();
            if name.is_empty() || !exported.contains(name.as_str()) {
                return;
            }
            let Some(value) = n.child_by_field_name("value") else {
                return;
            };
            if !matches!(value.kind(), "arrow_function" | "function_expression") {
                return;
            }
            // Only a top-level declaration (`export const f = (...) => ...`).
            let mut cur = n.parent();
            let mut top = false;
            while let Some(p) = cur {
                match p.kind() {
                    "export_statement" => cur = p.parent(),
                    "lexical_declaration" | "variable_declaration" => cur = p.parent(),
                    "program" => {
                        top = true;
                        break;
                    }
                    _ => break,
                }
            }
            if !top {
                return;
            }
            let (dof, bools) = match value.child_by_field_name("parameters") {
                Some(p) => {
                    let (d, b, _) = ts_params(p, code);
                    (d, b)
                }
                None => {
                    // `x => ...`: one untyped parameter, or `x: number =>` not typical.
                    (DOF_LOOSE_PARAM, 0)
                }
            };
            c.functions.push(FnItem {
                qualified: name.clone(),
                name,
                start_line: n.start_position().row + 1,
                end_line: n.end_position().row + 1,
                exported: true,
                dof,
                bool_params: bools,
            });
        }
        "class_declaration" | "abstract_class_declaration" => {
            let Some(name_node) = n.child_by_field_name("name") else {
                return;
            };
            let class_name = text(name_node, code).trim();
            let top = n.parent().is_some_and(|p| {
                p.kind() == "program"
                    || (p.kind() == "export_statement"
                        && p.parent().is_some_and(|pp| pp.kind() == "program"))
            });
            if !top || !exported.contains(class_name) {
                return;
            }
            let Some(body) = n.child_by_field_name("body") else {
                return;
            };
            let mut ctor_params: Vec<String> = Vec::new();
            let mut field_dof = 0u32;
            let mut fields = 0usize;
            let mut c2 = body.walk();
            for item in body.named_children(&mut c2) {
                match item.kind() {
                    "method_definition" => {
                        if item
                            .child_by_field_name("name")
                            .is_some_and(|nm| text(nm, code).trim() == "constructor")
                            && !ts_private(item, code)
                            && let Some(p) = item.child_by_field_name("parameters")
                        {
                            ctor_params = ts_params(p, code).2;
                        }
                    }
                    "public_field_definition" | "field_definition" => {
                        if ts_private(item, code) || ts_static(item) {
                            continue;
                        }
                        let Some(fname_node) = item.child_by_field_name("name") else {
                            continue;
                        };
                        if fname_node.kind() == "private_property_identifier" {
                            continue;
                        }
                        let fname = text(fname_node, code).trim();
                        if fname.is_empty()
                            || fname.starts_with('#')
                            || ctor_params.iter().any(|c| c == fname)
                        {
                            continue;
                        }
                        let ty = item.child_by_field_name("type").map(|t| text(t, code));
                        let (mut w, _) = ts_type(ty);
                        if ts_optional_token(item, code) {
                            w += DOF_OPTIONAL_PARAM;
                        }
                        if item.child_by_field_name("value").is_some() {
                            w += DOF_DEFAULTED_PARAM;
                        }
                        field_dof += w;
                        fields += 1;
                    }
                    _ => {}
                }
            }
            if fields > 0 {
                c.types.push(TypeItem {
                    start_line: n.start_position().row + 1,
                    dof: field_dof,
                });
            }
        }
        _ => {}
    }
}

/// Collect one visited node from the hazards walk (only named nodes are passed).
pub fn visit(
    language: Language,
    n: Node<'_>,
    code: &[u8],
    facts: &FileFacts,
    exported: &HashSet<&str>,
    collector: &mut Collector,
) {
    let _ = facts;
    match language {
        Language::Rust => rust_visit(n, code, exported, collector),
        Language::Go => go_visit(n, code, exported, collector),
        Language::Python => python_visit(n, code, exported, collector),
        Language::TypeScript | Language::JavaScript => ts_visit(n, code, exported, collector),
    }
}

// --- order rules and totals ---

/// A rule comment directly above a function that names another of the file's functions.
fn order_comment(
    language: Language,
    lines: &[&str],
    start_line: usize,
    this_qualified: &str,
    fn_names: &[(String, String)],
) -> bool {
    if start_line < 2 {
        return false;
    }
    let mut block: Vec<&str> = Vec::new();
    let mut i = start_line as isize - 2;
    while i >= 0 {
        let Some(line) = lines.get(i as usize) else {
            break;
        };
        let t = line.trim();
        if t.is_empty() {
            break;
        }
        if t.starts_with("#[") || t.starts_with("#![") || t.starts_with('@') {
            i -= 1;
            continue;
        }
        if language.comment_only(line) {
            block.push(t);
            i -= 1;
            continue;
        }
        break;
    }
    if block.is_empty() {
        return false;
    }
    block.reverse();
    let joined = block.join(" ");
    let lower = format!(" {} ", joined.to_lowercase());
    let rule = crate::hazards::is_rule_comment(&joined)
        || lower.contains(" call ")
        || lower.contains(" before ")
        || lower.contains(" after ");
    if !rule {
        return false;
    }
    let mut token = String::new();
    let mut names_other = false;
    let check = |token: &str, names_other: &mut bool| {
        if token.is_empty() {
            return;
        }
        if fn_names
            .iter()
            .any(|(leaf, qualified)| leaf == token && qualified != this_qualified)
        {
            *names_other = true;
        }
    };
    for c in joined.chars() {
        if c.is_alphanumeric() || c == '_' {
            token.push(c);
        } else {
            check(&token, &mut names_other);
            token.clear();
        }
    }
    check(&token, &mut names_other);
    names_other
}

/// Apply order rules, fill the file's interface metrics on `h`, and return the exported
/// functions' degrees of freedom for `FunctionMetrics`.
pub fn finish(
    language: Language,
    code: &[u8],
    h: &mut crate::hazards::Hazards,
    collector: Collector,
    sequential: &BTreeSet<String>,
) -> Vec<FunctionDof> {
    let names: Vec<&str> = collector
        .functions
        .iter()
        .map(|f| f.qualified.as_str())
        .collect();
    let paired: HashSet<String> = crate::measure::operation_pairs(names.into_iter())
        .into_iter()
        .flat_map(|(a, b)| [a, b])
        .collect();
    let fn_names: Vec<(String, String)> = collector
        .functions
        .iter()
        .map(|f| (f.name.clone(), f.qualified.clone()))
        .collect();
    let lines: Vec<&str> = std::str::from_utf8(code)
        .map(|t| t.lines().collect())
        .unwrap_or_default();
    let (mut sum, mut max, mut count, mut bools) = (0u32, 0u32, 0u32, 0u32);
    let mut out = Vec::new();
    for f in &collector.functions {
        if !f.exported {
            continue;
        }
        let mut dof = f.dof;
        if paired.contains(&f.qualified) {
            dof += DOF_ORDER_RULE;
        }
        if sequential.contains(&f.qualified) {
            dof += DOF_ORDER_RULE;
        }
        if order_comment(language, &lines, f.start_line, &f.qualified, &fn_names) {
            dof += DOF_ORDER_RULE;
        }
        sum += dof;
        max = max.max(dof);
        count += 1;
        bools += f.bool_params;
        out.push(FunctionDof {
            name: f.name.clone(),
            start_line: f.start_line,
            end_line: f.end_line,
            dof,
        });
    }
    for t in &collector.types {
        sum += t.dof;
        max = max.max(t.dof);
        count += 1;
        let _ = t.start_line;
    }
    h.interface_dof_sum = sum;
    h.interface_dof_max = max;
    h.bool_params = bools;
    h.dof_per_export = (count > 0).then(|| sum as f64 / count as f64);
    out
}
