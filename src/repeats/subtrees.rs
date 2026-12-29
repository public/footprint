//! Expression subtrees, hashed bottom-up, for the detector of small repeated rules.
//!
//! Every maximal run of expression nodes in a function (operators, calls, member accesses,
//! indexing, conditionals and their operands) is hashed from its leaves up. What is kept in the
//! hash, and what is blanked, was set on the clean/messy pairs (research note 33):
//!
//! - Kept: called names, named constants and class members (a path whose first name starts with
//!   an upper-case letter, `CustomerTier.GOLD`, `Math::PI`), and the operators.
//! - Blanked: locals, parameters and literals, to one symbol each.
//! - A path of plain names (`self._cp.percent_off`, `line.item.price`) is collapsed to its end:
//!   copies nearly always reach the same value by different routes. [`Paths::Whole`] makes the
//!   whole path one symbol, [`Paths::Field`] keeps a public last field (`N.percent_off`).
//!
//! A subtree is a candidate when it holds at least [`MIN_NODES`] nodes, an operator or a
//! conditional (comparisons and boolean operators included), and a public field or a named
//! constant: without the last, `x(y.a * y.b)` matches everywhere; without the first, so does
//! `a.b.c`. Statements are not subtrees: a subtree stops at the first node that is not an
//! expression, which is what keeps `if not x: raise ValueError(..)` out.
//!
//! A subtree's size is counted on the tree as written, before paths are collapsed: a name, a
//! literal or an operator is 1, a member access or a call 2 (so `a.b` is 3 and `f(a.b)` is 6).

use big_code_analysis::tree_sitter::Node;

use crate::lang::Language;

/// Subtrees with fewer nodes than this are not candidates (at 6, the coupon expiry and the rate
/// per tax category of the small clean/messy pair are lost).
pub const MIN_NODES: u32 = 5;

/// Bump when what a pattern's hash means changes: the idiom tables (`idioms/`) are built from it.
pub const HASH_VERSION: u32 = 2;

/// How much of a path of plain names is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paths {
    /// A public last field stays: `N.percent_off`.
    Field,
    /// The whole path is one symbol.
    Whole,
}

/// One candidate subtree.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sub {
    pub hash: u64,
    /// The same hash with each literal's text kept, to tell an edited literal from the same rule.
    pub exact: u64,
    /// The hash of the nearest candidate that holds this one (0 when none does): a rule that is
    /// repeated only as part of a larger repeated rule is reported once, as the larger.
    pub parent: u64,
    pub nodes: u32,
    /// 1-based first and last line.
    pub line: u32,
    pub end_line: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Binary, unary, comparison and boolean operators, conditionals.
    Operator,
    Call,
    Member,
    Index,
    Paren,
    /// Argument lists and the like: no node of their own.
    List,
    Name,
    Literal,
    /// Not an expression: a subtree stops here.
    Other,
}

fn kind_of(language: Language, kind: &str) -> Kind {
    use Kind::*;
    match kind {
        "binary_operator"
        | "comparison_operator"
        | "boolean_operator"
        | "not_operator"
        | "unary_operator"
        | "binary_expression"
        | "unary_expression"
        | "conditional_expression"
        | "ternary_expression" => Operator,
        "call" | "call_expression" => Call,
        "attribute"
        | "field_expression"
        | "member_expression"
        | "selector_expression"
        | "scoped_identifier" => Member,
        "subscript" | "index_expression" | "subscript_expression" => Index,
        "parenthesized_expression"
        | "reference_expression"
        | "try_expression"
        | "await_expression" => Paren,
        "argument_list" | "arguments" | "keyword_argument" | "tuple" | "expression_list" => List,
        "identifier"
        | "field_identifier"
        | "property_identifier"
        | "type_identifier"
        | "package_identifier"
        | "self"
        | "this" => Name,
        "true" | "false" | "none" | "null" | "nil" | "boolean_literal" | "undefined" => Literal,
        k if crate::clones::tokens::literal_kind(language, k) => Literal,
        _ => Other,
    }
}

fn mix(h: u64, x: u64) -> u64 {
    // FNV-style, 64 bits.
    (h ^ x).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(23)
}

fn text_hash(text: &[u8]) -> u64 {
    text.iter()
        .fold(0xcbf2_9ce4_8422_2325, |h, &b| mix(h, u64::from(b)))
}

fn is_upper(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_uppercase)
}

/// `MAX_RATE`: all upper case, more than one character.
fn is_constant(text: &str) -> bool {
    text.len() > 1
        && text.chars().any(char::is_alphabetic)
        && text
            .chars()
            .all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '_')
}

/// What a node's hash stands for.
struct Hashed {
    hash: u64,
    exact: u64,
    nodes: u32,
    /// Holds an operator.
    op: bool,
    /// Holds a public field or a named constant.
    named: bool,
}

pub struct Extract<'a> {
    pub language: Language,
    pub code: &'a [u8],
    pub paths: Paths,
    pub out: Vec<Sub>,
}

/// How deep a subtree may be: nesting past it is a generated expression, not a rule.
const MAX_DEPTH: u32 = 48;

impl Extract<'_> {
    fn text(&self, n: Node<'_>) -> &str {
        n.utf8_text(self.code).unwrap_or("")
    }

    /// Whether `n` is an expression node (not a statement, a block or an unknown kind).
    pub fn is_expression(&self, n: Node<'_>) -> bool {
        n.is_named() && kind_of(self.language, n.kind()) != Kind::Other
    }

    /// The names of a path of plain names (`a.b.c`, `A::b`), first to last; `None` for any
    /// other node.
    fn path<'t>(&self, n: Node<'t>, names: &mut Vec<Node<'t>>) -> bool {
        match kind_of(self.language, n.kind()) {
            Kind::Name => {
                names.push(n);
                true
            }
            Kind::Member => {
                let (base, last) = match n.kind() {
                    "attribute" => (
                        n.child_by_field_name("object"),
                        n.child_by_field_name("attribute"),
                    ),
                    "field_expression" => (
                        n.child_by_field_name("value"),
                        n.child_by_field_name("field"),
                    ),
                    "member_expression" => (
                        n.child_by_field_name("object"),
                        n.child_by_field_name("property"),
                    ),
                    "selector_expression" => (
                        n.child_by_field_name("operand"),
                        n.child_by_field_name("field"),
                    ),
                    // `a::b`: a path, then a name.
                    _ => (n.child_by_field_name("path"), n.child_by_field_name("name")),
                };
                match (base, last) {
                    (Some(b), Some(l)) => {
                        let ok = if b.kind() == "crate" || b.kind() == "super" {
                            true
                        } else {
                            self.path(b, names)
                        };
                        names.push(l);
                        ok
                    }
                    // `scoped_identifier` with no path: `::a`.
                    (None, Some(l)) => {
                        names.push(l);
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn leaf(&self, n: Node<'_>, depth: u32) -> Option<Hashed> {
        let _ = depth;
        match kind_of(self.language, n.kind()) {
            Kind::Literal => {
                let hash = mix(1, 1);
                let text = self.code.get(n.byte_range()).unwrap_or(b"");
                Some(Hashed {
                    hash,
                    exact: mix(hash, text_hash(text)),
                    nodes: 1,
                    op: false,
                    named: false,
                })
            }
            Kind::Name => {
                let t = self.text(n);
                let (hash, named) = if is_upper(t) {
                    (mix(text_hash(t.as_bytes()), 3), true)
                } else {
                    (mix(2, 2), false)
                };
                Some(Hashed {
                    hash,
                    exact: hash,
                    nodes: 1,
                    op: false,
                    named,
                })
            }
            _ => None,
        }
    }

    /// A path of plain names as a value.
    fn path_value(&self, names: &[Node<'_>]) -> Hashed {
        let first = self.text(names[0]);
        let last = self.text(names[names.len() - 1]);
        let raw = 1 + 2 * (names.len() as u32 - 1);
        if is_upper(first) || (names.len() > 1 && is_constant(last)) {
            // A class member or a constant: kept whole.
            let mut h = 5;
            for n in names {
                h = mix(h, text_hash(self.text(*n).as_bytes()));
            }
            return Hashed {
                hash: h,
                exact: h,
                nodes: raw,
                op: false,
                named: true,
            };
        }
        let public = names.len() > 1 && !last.starts_with('_');
        if public && self.paths == Paths::Field {
            let hash = mix(mix(7, 7), text_hash(last.as_bytes()));
            Hashed {
                hash,
                exact: hash,
                nodes: raw,
                op: false,
                named: true,
            }
        } else {
            let hash = mix(2, 2);
            Hashed {
                hash,
                exact: hash,
                nodes: raw,
                op: false,
                named: public,
            }
        }
    }

    /// Records the candidates in the expression `n`, the outermost of its run.
    pub fn candidates(&mut self, n: Node<'_>) {
        self.hash(n, 0, &mut Vec::new());
    }

    /// Hashes `n` and records the candidates under it (each one's `parent` is set when the one
    /// above is known). `None` when `n` is not an expression all the way down. `pending` are
    /// the candidates (indexes in `out`) still without a parent.
    fn hash(&mut self, n: Node<'_>, depth: u32, pending: &mut Vec<usize>) -> Option<Hashed> {
        if depth > MAX_DEPTH {
            return None;
        }
        // Candidates already waiting belong to earlier siblings: this node adopts only those
        // found below it, after this point.
        let entry = pending.len();
        let kind = kind_of(self.language, n.kind());
        let mut names = Vec::new();
        let mut result = match kind {
            Kind::Other => return None,
            Kind::Literal | Kind::Name => self.leaf(n, depth)?,
            Kind::Member if self.path(n, &mut names) => self.path_value(&names),
            Kind::Paren => {
                // `(x)`, `&x`, `&mut x`, `x?`, `x.await`: the value inside is the expression.
                let inner = n
                    .child_by_field_name("value")
                    .or_else(|| n.named_child(0))?;
                return self.hash(inner, depth + 1, pending);
            }
            Kind::Member | Kind::Index | Kind::Operator | Kind::Call | Kind::List => {
                self.compound(n, kind, depth, pending)?
            }
        };
        // A candidate: record it, and give the ones below it their parent.
        if matches!(
            kind,
            Kind::Operator | Kind::Call | Kind::Member | Kind::Index
        ) && result.op
            && result.named
            && result.nodes >= MIN_NODES
        {
            let at = self.out.len();
            for &p in &pending[entry..] {
                self.out[p].parent = result.hash;
            }
            pending.truncate(entry);
            self.out.push(Sub {
                hash: result.hash,
                exact: result.exact,
                parent: 0,
                nodes: result.nodes,
                line: n.start_position().row as u32 + 1,
                end_line: n.end_position().row as u32 + 1,
            });
            pending.push(at);
        }
        result.hash = mix(result.hash, 0);
        result.exact = mix(result.exact, 0);
        Some(result)
    }

    fn compound(
        &mut self,
        n: Node<'_>,
        kind: Kind,
        depth: u32,
        pending: &mut Vec<usize>,
    ) -> Option<Hashed> {
        let mut h = mix(
            text_hash(match kind {
                Kind::Operator => b"op",
                Kind::Call => b"call",
                Kind::Member => b"member",
                Kind::Index => b"index",
                _ => b"list",
            }),
            11,
        );
        let mut eh = h;
        let mut nodes = match kind {
            Kind::Call => 2,
            Kind::Operator | Kind::Index => 1,
            _ => 0,
        };
        let mut op = kind == Kind::Operator;
        let mut named = false;
        // A child that is no expression makes this one no expression, but the children after
        // it are still hashed: a rule that follows it is a rule of its own.
        let mut failed = false;
        let entry = pending.len();
        let mut cursor = n.walk();
        let kids: Vec<Node<'_>> = n.children(&mut cursor).collect();
        for kid in kids {
            if kid.is_extra() {
                continue;
            }
            if !kid.is_named() {
                // Operators and keywords (`+`, `and`, `is not`, `?`) are part of the shape;
                // brackets and separators are not.
                if !matches!(kid.kind(), "(" | ")" | "[" | "]" | "," | ":") {
                    let t = text_hash(kid.kind().as_bytes());
                    h = mix(h, t);
                    eh = mix(eh, t);
                }
                continue;
            }
            // The callee of a call, or the member of a member access, keeps its name.
            let is_callee = kind == Kind::Call && n.child_by_field_name("function") == Some(kid);
            if is_callee {
                let mut names = Vec::new();
                let pure = self.path(kid, &mut names);
                if pure {
                    let last = names[names.len() - 1];
                    let t = text_hash(self.text(last).as_bytes());
                    h = mix(h, t);
                    eh = mix(eh, t);
                    if names.len() == 1 {
                        nodes += 1;
                    } else {
                        let recv = self.path_value(&names[..names.len() - 1]);
                        h = mix(h, recv.hash);
                        eh = mix(eh, recv.exact);
                        named |= recv.named;
                        nodes += recv.nodes + 2;
                    }
                    continue;
                }
                // A call on a call (`x.strip().upper()`): the member name, then the receiver.
                if kid.kind() == "attribute"
                    || kid.kind() == "member_expression"
                    || kid.kind() == "field_expression"
                    || kid.kind() == "selector_expression"
                {
                    let name = ["attribute", "property", "field"]
                        .iter()
                        .find_map(|f| kid.child_by_field_name(f));
                    let base = ["object", "value", "operand"]
                        .iter()
                        .find_map(|f| kid.child_by_field_name(f));
                    if let (Some(name), Some(base)) = (name, base) {
                        let t = text_hash(self.text(name).as_bytes());
                        h = mix(h, t);
                        eh = mix(eh, t);
                        nodes += 2;
                        match self.hash(base, depth + 1, pending) {
                            Some(r) => {
                                h = mix(h, r.hash);
                                eh = mix(eh, r.exact);
                                nodes += r.nodes;
                                op |= r.op;
                                named |= r.named;
                            }
                            None => failed = true,
                        }
                        continue;
                    }
                }
            }
            if kind == Kind::Member {
                // A member of something that is not a path of names: `f(x).total`.
                let field = ["attribute", "property", "field", "name"]
                    .iter()
                    .find_map(|f| n.child_by_field_name(f));
                if field == Some(kid) {
                    let t = self.text(kid);
                    let t = text_hash(t.as_bytes());
                    h = mix(h, t);
                    eh = mix(eh, t);
                    nodes += 2;
                    named |= !self.text(kid).starts_with('_');
                    continue;
                }
            }
            if kind == Kind::List
                && kid.kind() == "identifier"
                && n.kind() == "keyword_argument"
                && n.child_by_field_name("name") == Some(kid)
            {
                let t = text_hash(self.text(kid).as_bytes());
                h = mix(h, t);
                eh = mix(eh, t);
                continue;
            }
            match self.hash(kid, depth + 1, pending) {
                Some(r) => {
                    h = mix(h, r.hash);
                    eh = mix(eh, r.exact);
                    nodes += r.nodes;
                    op |= r.op;
                    named |= r.named;
                }
                None => failed = true,
            }
        }
        if failed {
            // What was found below has no parent: the candidates found under a node that is
            // not one are dropped from the waiting list, so a node further up can't adopt them.
            pending.truncate(entry);
            return None;
        }
        Some(Hashed {
            hash: h,
            exact: eh,
            nodes,
            op,
            named,
        })
    }
}
