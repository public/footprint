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
#[derive(Clone, Debug, PartialEq, Serialize)]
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
}

/// Methods per type: each method's name and the members it uses through the instance.
type Methods = BTreeMap<String, (usize, Vec<(String, BTreeSet<String>)>)>;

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
            let using: Vec<_> = m.into_iter().filter(|(_, u)| !u.is_empty()).collect();
            TypeCohesion {
                name,
                line,
                methods: total,
                memberless: total - using.len(),
                groups: groups(&using),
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

fn add(methods: &mut Methods, ty: &str, line: usize, name: &str, uses: BTreeSet<String>) {
    let e = methods
        .entry(ty.to_owned())
        .or_insert_with(|| (line, Vec::new()));
    e.0 = e.0.min(line);
    e.1.push((name.to_owned(), uses));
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
            let takes_self = f.child_by_field_name("parameters").is_some_and(|p| {
                let mut c = p.walk();
                p.named_children(&mut c)
                    .any(|x| x.kind() == "self_parameter")
            });
            let (Some(name), Some(fbody), true) = (
                f.child_by_field_name("name"),
                f.child_by_field_name("body"),
                takes_self,
            ) else {
                continue;
            };
            let uses = members(fbody, code, "field_expression", "value", "field", "self");
            add(
                methods,
                &ty,
                imp.start_position().row + 1,
                text(name, code),
                uses,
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
            add(
                methods,
                text(cname, code),
                class.start_position().row + 1,
                text(name, code),
                uses,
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
            add(
                methods,
                cname,
                class.start_position().row + 1,
                text(name, code),
                uses,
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
        add(
            methods,
            &rtype,
            m.start_position().row + 1,
            text(name, code),
            uses,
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
