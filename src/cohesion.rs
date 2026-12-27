//! Cohesion of each type with methods: LCOM4, how many disconnected groups its methods fall
//! into. Two methods are connected when they use the same member (`self.x`, `this.x`,
//! `recv.x`) or one calls the other through it. A type whose methods split into two groups
//! that share nothing is two types in one.
//!
//! A type is a Rust `struct`/`enum` with the methods of its `impl` blocks in the same file, a
//! Python or TypeScript/JavaScript class, or a Go type with the methods whose receiver is it.
//! Only methods that take the instance count (`self`, a receiver); associated functions and
//! static methods don't, and nor do methods that use no member at all (counted apart). Uses
//! through other names (a local bound to `self`, `match self`) aren't seen.

use std::collections::{BTreeMap, BTreeSet};

use big_code_analysis::tree_sitter::{Node, Tree};
use serde::Serialize;

use crate::lang::Language;

/// One type's cohesion.
#[derive(serde::Deserialize, Clone, Debug, PartialEq, Serialize)]
pub struct TypeCohesion {
    pub name: String,
    /// The line its first method group starts on (its `impl`, class or first method).
    pub line: usize,
    /// Methods that take the instance.
    pub methods: usize,
    /// Of those, the ones that use no member through it (a stateless type's trait methods, an
    /// enum's `match self`): left out of the groups, since they share nothing by construction.
    pub memberless: usize,
    /// LCOM4: connected groups among the methods that use a member (1 is cohesive).
    pub groups: usize,
    /// Methods that change the instance outside its constructor: assign a member through it,
    /// or (Rust) take `&mut self`.
    pub mutating: usize,
    /// Sequential coupling (research note 14): inter-method def-use pairs, (writer, reader,
    /// member) where one method writes the member outside the constructor and a different one
    /// reads it. Calling or changing the reader assumes the writer ran first.
    pub sequential_pairs: usize,
    /// Of those, the ones whose reader branches on the member (`if self.ready`, `match
    /// self.state`, `self.conn.is_none()`, `.unwrap()`): a state check implying a prerequisite.
    pub guarded_pairs: usize,
    /// The most state flowing through one method: members it reads times members it writes
    /// (Henry and Kafura's fan-in and fan-out, over the instance's members).
    pub max_state_flow: usize,
    /// The qualified methods (`Type.method`) that are the writer or reader of a sequential
    /// pair. Not part of the serialized file metrics.
    #[serde(skip)]
    pub sequential_methods: Vec<String>,
}

/// Methods per type: each method's name and the members it uses through the instance.
type Methods = BTreeMap<String, (usize, Vec<Method>)>;

/// One instance method: the members it uses and writes through the instance.
#[derive(Default)]
struct Method {
    name: String,
    uses: BTreeSet<String>,
    writes: BTreeSet<String>,
    /// Members it branches on: in a condition, or checked (`is_none`, `unwrap`).
    guards: BTreeSet<String>,
    /// Rust's `&mut self`.
    mut_self: bool,
    /// `__init__`, `constructor`: writes there set the instance up rather than change it.
    constructor: bool,
}

/// The cohesion of each type in the file with at least two instance methods, in source order.
pub fn types(language: Language, tree: &Tree, code: &[u8]) -> Vec<TypeCohesion> {
    let mut methods: Methods = BTreeMap::new();
    let root = tree.root_node();
    match language {
        Language::Rust => rust(root, code, &mut methods),
        Language::Python => python(root, code, &mut methods),
        Language::TypeScript | Language::JavaScript => typescript(root, code, &mut methods),
        Language::Go => go(root, code, &mut methods),
    }
    let mut out: Vec<TypeCohesion> = methods
        .into_iter()
        .filter(|(_, (_, m))| m.len() >= 2)
        .map(|(name, (line, m))| {
            let total = m.len();
            let mutating = m
                .iter()
                .filter(|x| !x.constructor && (x.mut_self || !x.writes.is_empty()))
                .count();
            let (mut sequential_pairs, mut guarded_pairs) = (0, 0);
            let mut sequential_methods: BTreeSet<String> = BTreeSet::new();
            for w in m.iter().filter(|w| !w.constructor) {
                for f in &w.writes {
                    // A constructor reads nothing set before it.
                    for r in m
                        .iter()
                        .filter(|r| r.name != w.name && !r.constructor && r.uses.contains(f))
                    {
                        sequential_pairs += 1;
                        guarded_pairs += usize::from(r.guards.contains(f));
                        sequential_methods.insert(format!("{name}.{}", w.name));
                        sequential_methods.insert(format!("{name}.{}", r.name));
                    }
                }
            }
            let max_state_flow = m
                .iter()
                .map(|x| x.uses.difference(&x.writes).count().max(1) * x.writes.len())
                .max()
                .unwrap_or(0);
            let using: Vec<(String, BTreeSet<String>)> = m
                .into_iter()
                .filter(|x| !x.uses.is_empty())
                .map(|x| (x.name, x.uses))
                .collect();
            TypeCohesion {
                name,
                line,
                methods: total,
                memberless: total - using.len(),
                groups: groups(&using),
                mutating,
                sequential_pairs,
                guarded_pairs,
                max_state_flow,
                sequential_methods: sequential_methods.into_iter().collect(),
            }
        })
        .collect();
    out.sort_by_key(|t| t.line);
    out
}

/// Connected groups of methods: linked by a shared member, or by one using the other's name.
fn groups(methods: &[(String, BTreeSet<String>)]) -> usize {
    let n = methods.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let index: BTreeMap<&str, usize> = methods
        .iter()
        .enumerate()
        .map(|(i, (name, _))| (name.as_str(), i))
        .collect();
    let mut by_member: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, (_, uses)) in methods.iter().enumerate() {
        for u in uses {
            // A call of another method links the two.
            if let Some(&j) = index.get(u.as_str()) {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                parent[a] = b;
            }
            match by_member.get(u.as_str()) {
                Some(&j) => {
                    let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                    parent[a] = b;
                }
                None => {
                    by_member.insert(u.as_str(), i);
                }
            }
        }
    }
    (0..n)
        .map(|i| find(&mut parent, i))
        .collect::<BTreeSet<_>>()
        .len()
}

fn text<'a>(n: Node<'_>, code: &'a [u8]) -> &'a str {
    n.utf8_text(code).unwrap_or("")
}

/// Every node under `node`, depth first.
fn descendants(node: Node<'_>) -> Vec<Node<'_>> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        out.push(n);
        let mut c = n.walk();
        stack.extend(n.children(&mut c));
    }
    out
}

/// Members used through `receiver` (`receiver.x`) in `body`: `kind` is the member access node,
/// with the object and member in fields `object_field` and `member_field`.
fn members(
    body: Node<'_>,
    code: &[u8],
    kind: &str,
    object_field: &str,
    member_field: &str,
    receiver: &str,
) -> BTreeSet<String> {
    descendants(body)
        .into_iter()
        .filter(|n| n.kind() == kind)
        .filter(|n| {
            n.child_by_field_name(object_field)
                .is_some_and(|o| text(o, code) == receiver)
        })
        .filter_map(|n| n.child_by_field_name(member_field))
        .map(|m| text(m, code).to_owned())
        .collect()
}

/// Members assigned through `receiver` in `body`: the member accesses (`kind`, object and
/// member in fields `object_field` and `member_field`) on the left of an assignment, a
/// compound assignment or an increment (`assigns`).
fn writes(
    body: Node<'_>,
    code: &[u8],
    assigns: &[&str],
    kind: &str,
    object_field: &str,
    member_field: &str,
    receiver: &str,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for a in descendants(body)
        .into_iter()
        .filter(|n| assigns.contains(&n.kind()))
    {
        let target = a.child_by_field_name("left").or_else(|| a.named_child(0));
        let Some(target) = target else { continue };
        out.extend(members(
            target,
            code,
            kind,
            object_field,
            member_field,
            receiver,
        ));
    }
    // Mutation through a call on a member, `self.items.push(x)` or
    // `self.map.lock().unwrap().insert(k, v)`: the member is written.
    for call in descendants(body)
        .into_iter()
        .filter(|n| matches!(n.kind(), "call_expression" | "call"))
    {
        let Some(f) = call.child_by_field_name("function") else {
            continue;
        };
        if f.kind() != kind
            || !f
                .child_by_field_name(member_field)
                .is_some_and(|m| MUTATORS.contains(&text(m, code)))
        {
            continue;
        }
        if let Some(member) = member_under(
            f.child_by_field_name(object_field),
            code,
            kind,
            object_field,
            member_field,
            receiver,
        ) {
            out.insert(member);
        }
    }
    // Rust's `&mut self.x`, handed to something that changes it.
    for r in descendants(body)
        .into_iter()
        .filter(|n| n.kind() == "reference_expression" && text(*n, code).starts_with("&mut"))
    {
        out.extend(members(r, code, kind, object_field, member_field, receiver));
    }
    out
}

/// Members `receiver` branches on in `body`: those inside the conditions `conds` names (node
/// kind, field), and those a check is called on (`is_none`, `is_empty`, `unwrap`...).
#[allow(clippy::too_many_arguments)]
fn guards(
    body: Node<'_>,
    code: &[u8],
    conds: &[(&str, &str)],
    kind: &str,
    object_field: &str,
    member_field: &str,
    receiver: &str,
) -> BTreeSet<String> {
    const CHECKS: &[&str] = &[
        "is_none", "is_some", "is_empty", "is_ok", "is_err", "unwrap", "expect", "is_set",
    ];
    let mut out = BTreeSet::new();
    for n in descendants(body) {
        if let Some(&(_, field)) = conds.iter().find(|(k, _)| *k == n.kind())
            && let Some(c) = n.child_by_field_name(field)
        {
            out.extend(members(c, code, kind, object_field, member_field, receiver));
        }
        if matches!(n.kind(), "call_expression" | "call")
            && let Some(f) = n.child_by_field_name("function")
            && f.kind() == kind
            && f.child_by_field_name(member_field)
                .is_some_and(|m| CHECKS.contains(&text(m, code)))
            // On the member itself (`self.c.unwrap()`), not on something derived from it
            // (`self.items.lock().unwrap()` unwraps a lock, not state).
            && let Some(o) = f.child_by_field_name(object_field)
            && o.kind() == kind
            && o.child_by_field_name(object_field)
                .is_some_and(|x| text(x, code) == receiver)
            && let Some(member) = o.child_by_field_name(member_field).map(|m| text(m, code).to_owned())
        {
            out.insert(member);
        }
    }
    out
}

/// Method names that change what they're called on, across the four languages.
const MUTATORS: &[&str] = &[
    "push",
    "push_str",
    "push_back",
    "push_front",
    "pop",
    "pop_back",
    "pop_front",
    "insert",
    "remove",
    "clear",
    "extend",
    "append",
    "retain",
    "truncate",
    "drain",
    "sort",
    "sort_by",
    "sort_by_key",
    "dedup",
    "swap",
    "take",
    "replace",
    "set",
    "get_mut",
    "entry",
    "iter_mut",
    "borrow_mut",
    "write",
    "store",
    "fetch_add",
    "fetch_sub",
    "send",
    "update",
    "add",
    "discard",
    "setdefault",
    "shift",
    "unshift",
    "splice",
    "delete",
    "reverse",
    "fill",
];

/// The member of `receiver` a call chain starts from: `self.items` in
/// `self.items.lock().unwrap()`, passing through calls and further member accesses.
fn member_under(
    mut node: Option<Node<'_>>,
    code: &[u8],
    kind: &str,
    object_field: &str,
    member_field: &str,
    receiver: &str,
) -> Option<String> {
    for _ in 0..16 {
        let n = node?;
        if n.kind() == kind {
            let object = n.child_by_field_name(object_field)?;
            if text(object, code) == receiver {
                return n
                    .child_by_field_name(member_field)
                    .map(|m| text(m, code).to_owned());
            }
            node = Some(object);
        } else if matches!(
            n.kind(),
            "call_expression"
                | "call"
                | "try_expression"
                | "await_expression"
                | "parenthesized_expression"
        ) {
            node = n
                .child_by_field_name("function")
                .or_else(|| n.named_child(0));
        } else {
            return None;
        }
    }
    None
}

fn add(methods: &mut Methods, ty: &str, line: usize, method: Method) {
    let e = methods
        .entry(ty.to_owned())
        .or_insert_with(|| (line, Vec::new()));
    e.0 = e.0.min(line);
    e.1.push(method);
}

fn rust(root: Node<'_>, code: &[u8], methods: &mut Methods) {
    for imp in descendants(root)
        .into_iter()
        .filter(|n| n.kind() == "impl_item")
    {
        let Some(ty) = imp.child_by_field_name("type") else {
            continue;
        };
        // `Foo<T>` is Foo.
        let ty = text(ty, code)
            .split('<')
            .next()
            .unwrap_or("")
            .trim()
            .to_owned();
        let Some(body) = imp.child_by_field_name("body") else {
            continue;
        };
        let mut c = body.walk();
        for f in body.named_children(&mut c) {
            if f.kind() != "function_item" {
                continue;
            }
            let self_param = f.child_by_field_name("parameters").and_then(|p| {
                let mut c = p.walk();
                p.named_children(&mut c)
                    .find(|x| x.kind() == "self_parameter")
            });
            let takes_self = self_param.is_some();
            let mut_self = self_param.is_some_and(|p| text(p, code).contains("mut"));
            let (Some(name), Some(fbody), true) = (
                f.child_by_field_name("name"),
                f.child_by_field_name("body"),
                takes_self,
            ) else {
                continue;
            };
            let uses = members(fbody, code, "field_expression", "value", "field", "self");
            let writes = writes(
                fbody,
                code,
                &["assignment_expression", "compound_assignment_expr"],
                "field_expression",
                "value",
                "field",
                "self",
            );
            let guards = guards(
                fbody,
                code,
                &[
                    ("if_expression", "condition"),
                    ("while_expression", "condition"),
                    ("match_expression", "value"),
                ],
                "field_expression",
                "value",
                "field",
                "self",
            );
            add(
                methods,
                &ty,
                imp.start_position().row + 1,
                Method {
                    name: text(name, code).to_owned(),
                    uses,
                    writes,
                    guards,
                    mut_self,
                    constructor: false,
                },
            );
        }
    }
}

fn python(root: Node<'_>, code: &[u8], methods: &mut Methods) {
    for class in descendants(root)
        .into_iter()
        .filter(|n| n.kind() == "class_definition")
    {
        let (Some(cname), Some(body)) = (
            class.child_by_field_name("name"),
            class.child_by_field_name("body"),
        ) else {
            continue;
        };
        let mut c = body.walk();
        for item in body.named_children(&mut c) {
            let f = if item.kind() == "decorated_definition" {
                match item.child_by_field_name("definition") {
                    Some(d) => d,
                    None => continue,
                }
            } else {
                item
            };
            if f.kind() != "function_definition" {
                continue;
            }
            // The first parameter is the instance, whatever it's called; static methods
            // (decorated so) have none.
            let first = f.child_by_field_name("parameters").and_then(|p| {
                let mut c = p.walk();
                p.named_children(&mut c)
                    .next()
                    .filter(|x| x.kind() == "identifier")
                    .map(|x| text(x, code).to_owned())
            });
            let is_static = item.kind() == "decorated_definition"
                && text(item, code).trim_start().starts_with("@staticmethod");
            let (Some(name), Some(fbody), Some(me), false) = (
                f.child_by_field_name("name"),
                f.child_by_field_name("body"),
                first,
                is_static,
            ) else {
                continue;
            };
            let uses = members(fbody, code, "attribute", "object", "attribute", &me);
            let writes = writes(
                fbody,
                code,
                &["assignment", "augmented_assignment"],
                "attribute",
                "object",
                "attribute",
                &me,
            );
            let guards = guards(
                fbody,
                code,
                &[
                    ("if_statement", "condition"),
                    ("elif_clause", "condition"),
                    ("while_statement", "condition"),
                    ("match_statement", "subject"),
                ],
                "attribute",
                "object",
                "attribute",
                &me,
            );
            add(
                methods,
                text(cname, code),
                class.start_position().row + 1,
                Method {
                    name: text(name, code).to_owned(),
                    uses,
                    writes,
                    guards,
                    mut_self: false,
                    constructor: text(name, code) == "__init__",
                },
            );
        }
    }
}

fn typescript(root: Node<'_>, code: &[u8], methods: &mut Methods) {
    for class in descendants(root).into_iter().filter(|n| {
        matches!(
            n.kind(),
            "class_declaration" | "class" | "abstract_class_declaration"
        )
    }) {
        let Some(body) = class.child_by_field_name("body") else {
            continue;
        };
        let cname = class
            .child_by_field_name("name")
            .map_or("<anonymous>", |n| text(n, code));
        let mut c = body.walk();
        for m in body.named_children(&mut c) {
            if m.kind() != "method_definition" {
                continue;
            }
            let mut mc = m.walk();
            let is_static = m.children(&mut mc).any(|x| x.kind() == "static");
            let (Some(name), Some(mbody), false) = (
                m.child_by_field_name("name"),
                m.child_by_field_name("body"),
                is_static,
            ) else {
                continue;
            };
            let uses = members(
                mbody,
                code,
                "member_expression",
                "object",
                "property",
                "this",
            );
            let writes = writes(
                mbody,
                code,
                &[
                    "assignment_expression",
                    "augmented_assignment_expression",
                    "update_expression",
                ],
                "member_expression",
                "object",
                "property",
                "this",
            );
            let guards = guards(
                mbody,
                code,
                &[
                    ("if_statement", "condition"),
                    ("while_statement", "condition"),
                    ("switch_statement", "value"),
                    ("ternary_expression", "condition"),
                ],
                "member_expression",
                "object",
                "property",
                "this",
            );
            add(
                methods,
                cname,
                class.start_position().row + 1,
                Method {
                    name: text(name, code).to_owned(),
                    uses,
                    writes,
                    guards,
                    mut_self: false,
                    constructor: text(name, code) == "constructor",
                },
            );
        }
    }
}

fn go(root: Node<'_>, code: &[u8], methods: &mut Methods) {
    let mut c = root.walk();
    for m in root.named_children(&mut c) {
        if m.kind() != "method_declaration" {
            continue;
        }
        // `func (s *Store) Get()`: the receiver's name and type.
        let Some(recv) = m.child_by_field_name("receiver").and_then(|r| {
            let mut c = r.walk();
            r.named_children(&mut c)
                .find(|x| x.kind() == "parameter_declaration")
        }) else {
            continue;
        };
        let rname = recv.child_by_field_name("name").map(|n| text(n, code));
        let rtype = recv.child_by_field_name("type").map(|t| {
            text(t, code)
                .trim_start_matches('*')
                .split('[')
                .next()
                .unwrap_or("")
                .to_owned()
        });
        let (Some(name), Some(body), Some(rname), Some(rtype)) = (
            m.child_by_field_name("name"),
            m.child_by_field_name("body"),
            rname,
            rtype,
        ) else {
            continue;
        };
        let uses = members(body, code, "selector_expression", "operand", "field", rname);
        let writes = writes(
            body,
            code,
            &["assignment_statement", "inc_statement", "dec_statement"],
            "selector_expression",
            "operand",
            "field",
            rname,
        );
        let guards = guards(
            body,
            code,
            &[
                ("if_statement", "condition"),
                ("expression_switch_statement", "value"),
                ("for_statement", "condition"),
            ],
            "selector_expression",
            "operand",
            "field",
            rname,
        );
        add(
            methods,
            &rtype,
            m.start_position().row + 1,
            Method {
                name: text(name, code).to_owned(),
                uses,
                writes,
                guards,
                mut_self: false,
                constructor: false,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use big_code_analysis::tree_sitter::Parser;

    use super::*;

    fn of(path: &str, code: &str) -> Vec<(String, usize, usize)> {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        types(language, &tree, code.as_bytes())
            .into_iter()
            .map(|t| (t.name, t.methods, t.groups))
            .collect()
    }

    fn state(path: &str, code: &str) -> Vec<(String, usize, usize, usize)> {
        let (language, grammar) = Language::of(Path::new(path)).unwrap();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        let tree = parser.parse(code, None).unwrap();
        types(language, &tree, code.as_bytes())
            .into_iter()
            .map(|t| (t.name, t.mutating, t.sequential_pairs, t.guarded_pairs))
            .collect()
    }

    /// (type, mutating methods, sequential pairs, guarded pairs): a method sets a member
    /// another reads; the reader branching on it makes the pair guarded. Writes in a
    /// constructor don't count.
    #[test]
    fn sequential_coupling_and_mutation() {
        let rust = "struct S { ready: bool, n: u8 }\nimpl S {\n fn start(&mut self) { self.ready = true; }\n fn run(&self) -> u8 { if self.ready { 1 } else { 0 } }\n fn peek(&self) -> u8 { self.n }\n}\n";
        assert_eq!(state("a.rs", rust), [("S".to_owned(), 1, 1, 1)]);
        let py = "class C:\n    def __init__(self):\n        self.conn = None\n        self.n = 0\n    def connect(self):\n        self.conn = 1\n    def send(self):\n        if self.conn is None:\n            raise ValueError()\n        return self.conn\n    def count(self):\n        return self.n\n";
        assert_eq!(state("a.py", py), [("C".to_owned(), 1, 1, 1)]);
        // open writes h (read by send) and a (read by size): two pairs, neither guarded.
        let ts = "class K {\n  constructor() { this.a = 0; }\n  open() { this.h = 1; this.a += 1; }\n  send() { return this.h; }\n  size() { return this.a; }\n}\n";
        assert_eq!(state("a.ts", ts), [("K".to_owned(), 1, 2, 0)]);
        // Through calls on members: a push behind a lock and `&mut self.log`; an unwrap on an
        // Option member is a check.
        let rust_calls = "struct Q { items: Mutex<Vec<u8>>, log: Vec<u8>, c: Option<u8> }\nimpl Q {\n fn add(&self, x: u8) { self.items.lock().unwrap().push(x); }\n fn len(&self) -> usize { self.items.lock().unwrap().len() }\n fn note(&mut self) { fill(&mut self.log); self.c = Some(1); }\n fn show(&self) -> usize { self.log.len() + self.c.unwrap() as usize }\n}\n";
        assert_eq!(state("b.rs", rust_calls), [("Q".to_owned(), 2, 3, 1)]);
        let py_calls = "class B:\n    def __init__(self):\n        self.items = []\n    def add(self, x):\n        self.items.append(x)\n    def size(self):\n        return len(self.items)\n";
        assert_eq!(state("b.py", py_calls), [("B".to_owned(), 1, 1, 0)]);
        let ts_calls =
            "class L {\n  add(x) { this.xs.push(x); }\n  first() { return this.xs[0]; }\n}\n";
        assert_eq!(state("b.ts", ts_calls), [("L".to_owned(), 1, 1, 0)]);
        let go = "package m\n\ntype S struct{ conn int }\n\nfunc (s *S) Open() { s.conn = 1 }\nfunc (s *S) Send() int { if s.conn == 0 { return 0 }; return s.conn }\n";
        assert_eq!(state("a.go", go), [("S".to_owned(), 1, 1, 1)]);
    }

    #[test]
    fn rust() {
        let code = "struct S { a: u8, b: u8 }\nimpl S {\n fn new() -> Self { S { a: 0, b: 0 } }\n fn get_a(&self) -> u8 { self.a }\n fn set_a(&mut self) { self.a = 1; }\n fn b(&self) -> u8 { self.b }\n}\nimpl<T> Other<T> {\n fn x(&self) { self.y() }\n fn y(&self) {}\n}\n";
        // get_a and set_a share a; b stands alone: two groups. new takes no self.
        // Other's x calls y: one group.
        assert_eq!(
            of("a.rs", code),
            [("S".to_owned(), 3, 2), ("Other".to_owned(), 2, 1)]
        );
    }

    #[test]
    fn methods_that_use_no_member_are_counted_apart() {
        let code = "enum E { A, B }\nimpl E {\n fn name(&self) -> &str { match self { E::A => \"a\", E::B => \"b\" } }\n fn other(&self) -> u8 { 1 }\n}\n";
        assert_eq!(of("a.rs", code), [("E".to_owned(), 2, 0)]);
    }

    #[test]
    fn python() {
        let code = "class C:\n    def a(self):\n        return self.x\n    def b(self):\n        self.x = 1\n    def c(this):\n        return this.y\n    @staticmethod\n    def s():\n        pass\n";
        assert_eq!(of("a.py", code), [("C".to_owned(), 3, 2)]);
    }

    #[test]
    fn typescript() {
        let code = "class K {\n  a() { return this.x; }\n  b() { this.a(); }\n  c() { return this.z; }\n  static d() {}\n}\n";
        assert_eq!(of("a.ts", code), [("K".to_owned(), 3, 2)]);
    }

    #[test]
    fn go() {
        let code = "package m\n\ntype S struct{ a, b int }\n\nfunc (s *S) A() int { return s.a }\nfunc (s *S) B() int { return s.b }\nfunc (s S) C() int { return s.a + s.b }\n";
        // C uses both a and b, joining A and B: one group.
        assert_eq!(of("a.go", code), [("S".to_owned(), 3, 1)]);
    }
}
