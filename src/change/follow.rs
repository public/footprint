//! Research only (research note 51, `scripts/copy-exposures`): where chosen parent functions of a
//! change are in its result, and whether they were edited. The matching is the change measures'
//! own ([`super::match_functions`]); what it leaves in doubt is said so, not guessed.

use std::collections::HashSet;
use std::path::Path;

use big_code_analysis::tree_sitter::{Node, Parser};
use serde::Serialize;

use super::exposures::{Image, View, relative};
use crate::clones::{self, lcs};
use crate::lang::Language;
use crate::measure::FileMetrics;

/// A function of one tree: its file (relative), qualified name and which of that name it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub path: String,
    pub name: String,
    pub ordinal: usize,
}

/// A target's place in the result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Place {
    pub path: String,
    pub name: String,
    pub ordinal: usize,
    pub line: usize,
    pub end_line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// `edited` is `None` where a rename leaves it open (see [`edited`]).
    Is {
        place: Place,
        edited: Option<bool>,
    },
    Removed(&'static str),
    Ambiguous(&'static str),
    Incomplete(&'static str),
}

pub(crate) fn place(root: &Path, file: &FileMetrics, at: usize) -> Place {
    let f = &file.functions[at];
    Place {
        path: relative(root, &file.path),
        name: f.name.clone(),
        ordinal: file.functions[..at]
            .iter()
            .filter(|g| g.name == f.name)
            .count(),
        line: f.start_line,
        end_line: f.end_line,
    }
}

/// One piece of a function's syntax.
struct Piece {
    text: String,
    identifier: bool,
    /// It is the function's own name: in its definition, or calling itself.
    own: bool,
}

/// The function's syntax without comments, places or layout, in order.
fn shape(path: &str, code: &[u8], name: &str, from: usize, to: usize) -> Option<Vec<Piece>> {
    let (_, grammar) = Language::of(Path::new(path))?;
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.tree_sitter_language().ok()?)
        .ok()?;
    let tree = parser.parse(code, None)?;
    let mut reader = Reader {
        code,
        own: last_segment(name),
        lines: (from, to),
        definition: None,
        out: Vec::new(),
    };
    reader.node(tree.root_node(), false);
    Some(reader.out)
}

fn last_segment(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

struct Reader<'a, 't> {
    code: &'a [u8],
    own: &'a str,
    lines: (usize, usize),
    definition: Option<Node<'t>>,
    out: Vec<Piece>,
}

impl<'t> Reader<'_, 't> {
    fn push(&mut self, text: &[u8], identifier: bool, own: bool) {
        self.out.push(Piece {
            text: String::from_utf8_lossy(text).into_owned(),
            identifier,
            own,
        });
    }

    fn node(&mut self, node: Node<'t>, inside: bool) {
        let (first, last) = (node.start_position().row + 1, node.end_position().row + 1);
        let kind = node.kind();
        if last < self.lines.0
            || first > self.lines.1
            || kind.contains("comment")
            || kind == "line_continuation"
        {
            return;
        }
        let inside = inside || (first >= self.lines.0 && last <= self.lines.1);
        if node.child_count() == 0 {
            if inside {
                let code = self.code;
                let text = &code[node.start_byte()..node.end_byte()];
                if kind == "jsx_text" {
                    let rendered = jsx_rendered(&String::from_utf8_lossy(text));
                    if !rendered.is_empty() {
                        self.push(rendered.as_bytes(), false, false);
                    }
                    return;
                }
                let identifier = kind.ends_with("identifier");
                let own = identifier && text == self.own.as_bytes() && self.is_own(node);
                self.push(text, identifier, own);
            }
            return;
        }
        if inside {
            self.push(kind.as_bytes(), false, false);
            self.push(b"(", false, false);
        }
        // Text a node holds between its children: in a string or a format specifier all of it
        // counts (escapes split it), elsewhere only what isn't space.
        let literal = kind == "format_specifier"
            || (kind.contains("string") && kind != "concatenated_string");
        let mut at = node.start_byte();
        for i in 0..node.child_count() {
            if let Some(child) = node.child(i as u32) {
                if inside {
                    self.gap(at, child.start_byte(), literal);
                }
                at = child.end_byte();
                self.node(child, inside);
            }
        }
        if inside {
            self.gap(at, node.end_byte(), literal);
            self.push(b")", false, false);
        }
    }

    fn gap(&mut self, from: usize, to: usize, literal: bool) {
        let code = self.code;
        let Some(text) = code.get(from..to) else {
            return;
        };
        let text = if literal { text } else { text.trim_ascii() };
        if !text.is_empty() {
            self.push(text, false, false);
        }
    }

    /// Whether this identifier, spelled like the function, is surely the function: the name it
    /// is defined by, a bare call outside a class, or a member of its own receiver in a method.
    fn is_own(&mut self, leaf: Node<'t>) -> bool {
        let Some(parent) = leaf.parent() else {
            return false;
        };
        let field = |name: &str| parent.child_by_field_name(name);
        if self.definition.is_none() && field("name") == Some(leaf) {
            let function = |kind: &str| {
                ["function", "method", "closure"]
                    .iter()
                    .any(|k| kind.contains(k))
            };
            // The definition itself, or what gives a function expression its name.
            self.definition = Some(parent)
                .filter(|p| function(p.kind()))
                .or_else(|| field("value").filter(|v| function(v.kind())));
            if self.definition.is_some() {
                return true;
            }
        }
        let definition = self.definition.unwrap_or(leaf);
        if matches!(parent.kind(), "call" | "call_expression") && field("function") == Some(leaf) {
            return !is_method(definition);
        }
        let member = ["attribute", "property", "field", "name"]
            .iter()
            .any(|f| field(f) == Some(leaf));
        let Some(receiver) = ["object", "value", "operand", "path"]
            .iter()
            .find_map(|f| field(f))
            .filter(|_| member)
        else {
            return false;
        };
        let receiver = &self.code[receiver.start_byte()..receiver.end_byte()];
        let go = definition
            .child_by_field_name("receiver")
            .and_then(|list| list.named_child(0))
            .and_then(|p| p.child_by_field_name("name"))
            .map(|n| &self.code[n.start_byte()..n.end_byte()]);
        is_method(definition)
            && (matches!(receiver, b"self" | b"cls" | b"this" | b"Self") || go == Some(receiver))
    }
}

/// JSX text as it is rendered: a line break and the space around it is one space between two
/// pieces of text, and nothing at the ends.
fn jsx_rendered(text: &str) -> String {
    let lines: Vec<&str> = text.split(['\n', '\r']).collect();
    let last = lines.len() - 1;
    let space = |c: char| c == ' ' || c == '\t';
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let line = if i == 0 {
                line
            } else {
                line.trim_start_matches(space)
            };
            if i == last {
                line
            } else {
                line.trim_end_matches(space)
            }
        })
        .filter(|line| !line.is_empty())
        .collect();
    kept.join(" ")
}

/// Whether a definition belongs to a class, a type or an object, not to a module or function.
fn is_method(definition: Node) -> bool {
    if definition.kind().contains("method") {
        return true;
    }
    let mut at = definition.parent();
    while let Some(node) = at {
        let kind = node.kind();
        if matches!(
            kind,
            "class_definition" | "class_body" | "impl_item" | "trait_item"
        ) {
            return true;
        }
        if kind.contains("function") || kind.contains("closure") || kind.contains("method") {
            return false;
        }
        at = node.parent();
    }
    false
}

/// Whether the function's syntax changed. A rename, of its definition and of what surely calls
/// itself, is no edit; `None` if the only other changes are of the old name to the new one
/// where that may or may not be the function.
fn edited(was: &[Piece], is: &[Piece], old: &str, new: &str) -> Option<bool> {
    if was.len() != is.len() {
        return Some(true);
    }
    let mut unsure = false;
    for (a, b) in was.iter().zip(is) {
        if a.text == b.text {
            continue;
        }
        if !(a.identifier && b.identifier && a.text == old && b.text == new) {
            return Some(true);
        }
        unsure |= !(a.own && b.own);
    }
    if unsure { None } else { Some(false) }
}

impl<'e> View<'_, 'e> {
    /// The result's functions that are no parent function's image.
    fn appeared(&self) -> Vec<usize> {
        let taken: HashSet<usize> = self.of_parent.values().copied().collect();
        (0..self.env.entries.len())
            .filter(|&r| {
                let file = self.env.entries[r].at.file as usize;
                file < self.result.len()
                    && self.changed_result.contains(&file)
                    && !taken.contains(&r)
            })
            .collect()
    }

    fn similar(&self, a: usize, b: usize) -> bool {
        let env = self.env;
        clones::confirm(
            &env.entries[a],
            &env.entries[b],
            env.params,
            None,
            &mut None,
        )
        .is_some_and(|pair| f64::from(pair.lcs) / f64::from(pair.longer) >= env.params.similarity)
    }

    /// Whether `piece` is mostly tokens `whole` held.
    fn holds(&self, whole: usize, piece: usize) -> bool {
        let ids = &self.env.entries[piece].tokens.ids;
        !ids.is_empty()
            && lcs::Masks::new(&self.env.entries[whole].tokens.ids).lcs(ids) as f64
                >= self.env.params.similarity * ids.len() as f64
    }

    /// Where the changed parent file's function `target` went.
    pub(super) fn follow(&self, root: &Path, target: &Target) -> Found {
        let Some(change) = self.changed.iter().find(|c| c.edit.role == target.path) else {
            return Found::Incomplete("unread");
        };
        let Some(parent) = &change.parent else {
            return Found::Incomplete("unread");
        };
        if parent.parse_error.is_some() {
            return Found::Incomplete("parse_error");
        }
        let Some(file) = self.env.files[self.result.len()..]
            .iter()
            .copied()
            .find(|f| f.path == parent.path)
        else {
            return Found::Incomplete("unread");
        };
        let Some(at) = (0..file.functions.len())
            .filter(|&i| file.functions[i].name == target.name)
            .nth(target.ordinal)
        else {
            return Found::Incomplete("not_found");
        };
        let entry = self.env.entries.iter().position(|e| {
            std::ptr::eq(self.env.files[e.at.file as usize], file) && e.at.function as usize == at
        });
        let broken = |f: &FileMetrics| f.parse_error.is_some();
        let same_path = change.result.map(|r| self.result[r]);
        if same_path.is_some_and(broken) {
            return Found::Incomplete("parse_error");
        }
        // A name several functions share says nothing about which is which.
        let shared = |f: &FileMetrics| {
            target.name.ends_with("<anonymous>")
                || f.functions.iter().filter(|g| g.name == target.name).count() > 1
        };
        let alike =
            entry.is_some_and(|e| self.image(e).is_some_and(|r| r == e || self.similar(e, r)));
        let now_shared = same_path.is_some_and(shared);
        let name_decides = shared(file) || now_shared;
        let (now, i) = match self.image_of(file, at, entry) {
            Image::Is(now, i) => (now, i),
            Image::Unknown => return Found::Ambiguous("several_possible"),
            Image::Deleted => {
                if self
                    .changed
                    .iter()
                    .filter_map(|c| c.result)
                    .any(|r| broken(self.result[r]))
                {
                    return Found::Incomplete("parse_error");
                }
                // Its name's place may have gone to another by the name alone.
                let displaced = name_decides
                    && self.of_parent.iter().any(|(&q, &r)| {
                        let ((was, _), (now, i)) = (self.file_of(q), self.file_of(r));
                        std::ptr::eq(was, file)
                            && same_path.is_some_and(|f| f.path == now.path)
                            && now.functions[i].name == target.name
                            && q != r
                            && !self.similar(q, r)
                    });
                if displaced {
                    return Found::Ambiguous("several_possible");
                }
                let split =
                    entry.is_some_and(|e| self.appeared().into_iter().any(|r| self.holds(e, r)));
                return if split {
                    Found::Ambiguous("split")
                } else {
                    Found::Removed("deleted")
                };
            }
        };
        if broken(now) {
            return Found::Incomplete("parse_error");
        }
        if name_decides && !alike {
            return Found::Ambiguous("several_possible");
        }
        // A match found elsewhere or under another name is taken only if it is the one.
        let in_place = now.path == file.path && now.functions[i].name == target.name;
        if let Some(e) = entry.filter(|_| !in_place) {
            let image = self.image(e);
            // Another function that could be it: a new one, or one of its name matched to
            // another, holding it whole or a piece of it.
            let mut rivals = self.appeared();
            rivals.extend(self.of_parent.values().copied().filter(|&r| {
                let (file, at) = self.file_of(r);
                Some(r) != image && file.functions[at].name == target.name
            }));
            if rivals.iter().any(|&r| self.similar(e, r)) {
                return Found::Ambiguous("duplicate");
            }
            if rivals.iter().any(|&r| self.holds(e, r)) {
                return Found::Ambiguous("split");
            }
            let merged = image.is_some_and(|r| {
                self.parent_changed.iter().any(|&q| {
                    q != e
                        && !self.of_parent.contains_key(&q)
                        && matches!(self.image_function(q), Image::Deleted)
                        && self.similar(q, r)
                })
            });
            if merged {
                return Found::Removed("merged");
            }
        }
        let (Some(before), Some(after)) = (self.code(file, false), self.code(now, true)) else {
            return Found::Incomplete("unread");
        };
        let (was, is) = (&file.functions[at], &now.functions[i]);
        let (old, new) = (last_segment(&was.name), last_segment(&is.name));
        let was = shape(&file.path, &before, &was.name, was.start_line, was.end_line);
        let is = shape(&now.path, &after, &is.name, is.start_line, is.end_line);
        let (Some(was), Some(is)) = (was, is) else {
            return Found::Incomplete("unread");
        };
        Found::Is {
            place: place(root, now, i),
            edited: edited(&was, &is, old, new),
        }
    }
}
