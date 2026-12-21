//! One walk over a file's syntax tree for every per-file pass.
//!
//! The passes that read a tree node by node (imports, uses, nesting, inline tests, literals,
//! globals and hazards) each used to walk the whole tree on their own, and most of the work in
//! each was visiting nodes. Each is now a [`Visitor`]: [`walk`] visits every node once, in
//! source order (a node before its children, children in order), and offers it to the
//! visitors still interested in it. A visitor that has no use for a node's children says so
//! (`enter` returns false), and a subtree no visitor wants isn't entered.
//!
//! Each visitor therefore sees what its own walk saw, in the same order, so a pass gives the
//! same answer alone ([`walk_one`], what the passes' own functions do) as in the combined walk.

use big_code_analysis::tree_sitter::Node;

/// A node and where it is in the tree.
#[derive(Clone, Copy)]
pub struct At<'t> {
    pub node: Node<'t>,
    pub parent: Option<Node<'t>>,
    /// Edges from the root (the root is 0).
    pub depth: u32,
}

/// One pass over the nodes of a tree.
pub trait Visitor<'t> {
    /// A node, before its children. Returns whether this visitor wants the children.
    fn enter(&mut self, at: &At<'t>) -> bool;

    /// Whether [`Visitor::exit`] should be called, for a visitor that tracks the path down to
    /// a node.
    fn wants_exit(&self) -> bool {
        false
    }

    /// A node this visitor entered and went into, after its last child.
    fn exit(&mut self, _node: Node<'t>) {}
}

/// Visits every node under `root` once, offering it to each visitor that wants it.
pub fn walk<'t>(root: Node<'t>, visitors: &mut [&mut dyn Visitor<'t>]) {
    assert!(visitors.len() <= 64, "at most 64 visitors");
    let all = if visitors.len() == 64 {
        u64::MAX
    } else {
        (1u64 << visitors.len()) - 1
    };
    let exiting = visitors
        .iter()
        .enumerate()
        .filter(|(_, v)| v.wants_exit())
        .fold(0u64, |m, (i, _)| m | 1 << i);
    // A cursor, not recursion or `child(i)`: a generated or minified file nests deep enough to
    // overflow a thread's stack one call per level, and `child(i)` rescans from the first
    // child on every call.
    let mut cursor = root.walk();
    // For each node on the path down to the current one, its parent and the visitors that
    // went into the parent.
    let mut path: Vec<(Node<'t>, u64)> = Vec::new();
    let mut parent: Option<Node<'t>> = None;
    let mut mask = all;
    loop {
        let node = cursor.node();
        let at = At {
            node,
            parent,
            depth: path.len() as u32,
        };
        let mut wanted = 0u64;
        let mut bits = mask;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            if visitors[i].enter(&at) {
                wanted |= 1 << i;
            }
        }
        if wanted != 0 && cursor.goto_first_child() {
            path.push((node, wanted));
            parent = Some(node);
            mask = wanted;
            continue;
        }
        // Done with this node: leave it, and every ancestor whose last child it was.
        let mut leaving = (node, wanted);
        loop {
            let (left, went) = leaving;
            let mut bits = went & exiting;
            while bits != 0 {
                let i = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                visitors[i].exit(left);
            }
            if cursor.goto_next_sibling() {
                // The siblings share their parent's mask and parent.
                (parent, mask) = match path.last() {
                    Some(&(p, m)) => (Some(p), m),
                    None => (None, all),
                };
                break;
            }
            let Some(up) = path.pop() else {
                return;
            };
            cursor.goto_parent();
            leaving = up;
        }
    }
}

/// Visits every node under `root` with one visitor.
pub fn walk_one<'t>(root: Node<'t>, visitor: &mut dyn Visitor<'t>) {
    walk(root, &mut [visitor]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use big_code_analysis::tree_sitter::Parser;

    /// Records the kinds of the named nodes it enters, and those it leaves.
    #[derive(Default)]
    struct Log {
        /// Don't go into nodes of this kind.
        prune: Option<&'static str>,
        entered: Vec<(String, u32, Option<String>)>,
        left: Vec<String>,
    }

    impl<'t> Visitor<'t> for Log {
        fn enter(&mut self, at: &At<'t>) -> bool {
            if at.node.is_named() {
                self.entered.push((
                    at.node.kind().to_owned(),
                    at.depth,
                    at.parent.map(|p| p.kind().to_owned()),
                ));
            }
            Some(at.node.kind()) != self.prune
        }

        fn wants_exit(&self) -> bool {
            true
        }

        fn exit(&mut self, node: Node<'t>) {
            if node.is_named() {
                self.left.push(node.kind().to_owned());
            }
        }
    }

    fn tree(code: &str) -> big_code_analysis::tree_sitter::Tree {
        let mut parser = Parser::new();
        let (_, grammar) = crate::lang::Language::of(std::path::Path::new("a.rs")).unwrap();
        parser
            .set_language(&grammar.tree_sitter_language().unwrap())
            .unwrap();
        parser.parse(code, None).unwrap()
    }

    #[test]
    fn nodes_come_in_source_order_with_their_parents_and_depths() {
        let t = tree("fn a() {}\nfn b() {}\n");
        let mut log = Log::default();
        walk_one(t.root_node(), &mut log);
        let kinds: Vec<&str> = log.entered.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "source_file",
                "function_item",
                "identifier",
                "parameters",
                "block",
                "function_item",
                "identifier",
                "parameters",
                "block"
            ]
        );
        assert_eq!(log.entered[0], ("source_file".into(), 0, None));
        assert_eq!(
            log.entered[2],
            ("identifier".into(), 2, Some("function_item".into()))
        );
        // Each node is left after its children, so the last left is the root.
        assert_eq!(log.left.last().map(String::as_str), Some("source_file"));
        assert_eq!(log.left.len(), log.entered.len());
    }

    #[test]
    fn a_visitor_that_declines_a_node_never_sees_its_children() {
        let t = tree("fn a() { let x = 1; }\nstruct S;\n");
        let mut pruning = Log {
            prune: Some("function_item"),
            ..Log::default()
        };
        let mut all = Log::default();
        walk(t.root_node(), &mut [&mut pruning, &mut all]);
        let kinds: Vec<&str> = pruning.entered.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "source_file",
                "function_item",
                "struct_item",
                "type_identifier"
            ]
        );
        // Another visitor in the same walk still sees everything, in the same order as alone.
        let mut alone = Log::default();
        walk_one(t.root_node(), &mut alone);
        assert_eq!(all.entered, alone.entered);
        assert_eq!(all.left, alone.left);
        // And the one that declined leaves exactly the nodes it went into.
        assert_eq!(
            pruning.left,
            ["type_identifier", "struct_item", "source_file"]
        );
    }
}
