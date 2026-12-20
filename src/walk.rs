//! Iterative syntax-tree traversal.
//!
//! Every walker in the analyzers, the data-flow rules, the index and the
//! mutation engine goes through these functions or keeps its own explicit
//! stack, so the depth of a file's syntax tree costs heap, never call stack.
//! A 50,000-level nested file is analysed on an ordinary 8 MB thread stack.

use tree_sitter::Node;

/// What a pre-order visitor wants done after seeing a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visit {
    /// Visit the node's children next.
    Descend,
    /// Do not visit the node's children; continue with its next sibling.
    Skip,
    /// End the whole traversal.
    Stop,
}

/// Visits `root` and its descendants in pre-order (document order). `f`
/// receives each node and its depth below `root` (0 for `root` itself).
/// Uses a tree cursor: no recursion and no allocation per node.
pub fn preorder<'t>(root: Node<'t>, mut f: impl FnMut(Node<'t>, usize) -> Visit) {
    let mut cursor = root.walk();
    let mut depth = 0usize;
    loop {
        let descend = match f(cursor.node(), depth) {
            Visit::Stop => return,
            Visit::Descend => true,
            Visit::Skip => false,
        };
        if descend && cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        loop {
            if depth == 0 {
                return;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            cursor.goto_parent();
            depth -= 1;
        }
    }
}

/// `root` and all its descendants, in pre-order.
pub fn descendants(root: Node<'_>) -> Vec<Node<'_>> {
    let mut out = Vec::new();
    preorder(root, |n, _| {
        out.push(n);
        Visit::Descend
    });
    out
}

/// Pre-order traversal that threads a context from each node to its
/// children, as a recursive walker passes arguments down. `f` receives a
/// node and the context its parent handed down, and returns the context for
/// the node's children, or `None` to skip them. Siblings each see their
/// parent's context, never one another's. Uses an explicit heap stack.
pub fn preorder_with<'t, C: Clone>(
    root: Node<'t>,
    ctx: C,
    mut f: impl FnMut(Node<'t>, &C) -> Option<C>,
) {
    let mut stack: Vec<(Node<'t>, C)> = vec![(root, ctx)];
    let mut kids: Vec<Node<'t>> = Vec::new();
    while let Some((node, ctx)) = stack.pop() {
        let Some(child_ctx) = f(node, &ctx) else {
            continue;
        };
        kids.clear();
        let mut cursor = node.walk();
        kids.extend(node.children(&mut cursor));
        for &k in kids.iter().rev() {
            stack.push((k, child_ctx.clone()));
        }
    }
}

/// Post-order fold: computes a value for every node from its children's
/// values, as a recursive evaluator would, using an explicit heap stack.
/// `f` receives a node and its children's values in order.
pub fn fold_postorder<'t, R>(root: Node<'t>, mut f: impl FnMut(Node<'t>, Vec<R>) -> R) -> R {
    // (node, children pushed?) frames; values accumulate on `vals`.
    let mut frames: Vec<(Node<'t>, bool)> = vec![(root, false)];
    let mut vals: Vec<R> = Vec::new();
    let mut counts: Vec<usize> = Vec::new();
    while let Some((node, expanded)) = frames.pop() {
        if expanded {
            let n = counts.pop().unwrap_or(0);
            let at = vals.len() - n;
            let children: Vec<R> = vals.drain(at..).collect();
            vals.push(f(node, children));
        } else {
            let n = node.child_count();
            frames.push((node, true));
            counts.push(n);
            let mut cursor = node.walk();
            let kids: Vec<Node<'t>> = node.children(&mut cursor).collect();
            for k in kids.into_iter().rev() {
                frames.push((k, false));
            }
        }
    }
    vals.pop().expect("the root produces a value")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> tree_sitter::Tree {
        let mut p = tree_sitter::Parser::new();
        p.set_language(&tree_sitter_rust::LANGUAGE.into()).unwrap();
        p.parse(src, None).unwrap()
    }

    fn recursive_kinds(n: Node<'_>, out: &mut Vec<String>) {
        out.push(n.kind().to_string());
        let mut c = n.walk();
        for k in n.children(&mut c) {
            recursive_kinds(k, out);
        }
    }

    #[test]
    fn preorder_matches_a_recursive_walk() {
        let t = parse("fn a() { let x = (1 + [2, 3][0]); if x > 1 { b(x) } }");
        let mut want = Vec::new();
        recursive_kinds(t.root_node(), &mut want);
        let got: Vec<String> = descendants(t.root_node())
            .iter()
            .map(|n| n.kind().to_string())
            .collect();
        assert_eq!(got, want);
        let mut with = Vec::new();
        preorder_with(t.root_node(), (), |n, _| {
            with.push(n.kind().to_string());
            Some(())
        });
        assert_eq!(with, want);
    }

    #[test]
    fn skip_and_stop_are_honoured_and_a_subtree_root_is_a_boundary() {
        let t = parse("fn a() { b(); } fn c() { d(); }");
        let first_fn = t.root_node().child(0).unwrap();
        // Walking a subtree never escapes to its siblings.
        let names: Vec<String> = descendants(first_fn)
            .iter()
            .filter(|n| n.kind() == "identifier")
            .map(|n| {
                n.utf8_text(b"fn a() { b(); } fn c() { d(); }")
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(names, ["a", "b"]);
        let mut seen = 0;
        preorder(t.root_node(), |n, _| {
            seen += 1;
            if n.kind() == "function_item" {
                Visit::Skip
            } else {
                Visit::Descend
            }
        });
        assert_eq!(seen, 3, "root and two skipped functions");
        let mut seen = 0;
        preorder(t.root_node(), |_, _| {
            seen += 1;
            if seen == 2 {
                Visit::Stop
            } else {
                Visit::Descend
            }
        });
        assert_eq!(seen, 2);
    }

    #[test]
    fn contexts_flow_to_children_not_siblings() {
        let src = "fn a() { { x(); } y(); }";
        let t = parse(src);
        let mut depths = Vec::new();
        preorder_with(t.root_node(), 0usize, |n, d| {
            if n.kind() == "identifier" {
                depths.push((n.utf8_text(src.as_bytes()).unwrap().to_string(), *d));
            }
            Some(if n.kind() == "block" { d + 1 } else { *d })
        });
        assert_eq!(
            depths,
            [
                ("a".to_string(), 0),
                ("x".to_string(), 2),
                ("y".to_string(), 1)
            ]
        );
    }

    #[test]
    fn postorder_fold_counts_like_recursion() {
        let t = parse("fn a() { (((1))) + f(2, [3]) }");
        let total = fold_postorder(t.root_node(), |_, kids: Vec<usize>| {
            1 + kids.iter().sum::<usize>()
        });
        assert_eq!(total, descendants(t.root_node()).len());
    }

    #[test]
    fn a_50k_deep_tree_walks_on_a_small_stack() {
        let depth = 50_000;
        let src = format!(
            "fn a() {{ let x = {}1{}; }}",
            "(".repeat(depth),
            ")".repeat(depth)
        );
        let r = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || {
                let t = parse(&src);
                let mut max = 0;
                preorder(t.root_node(), |_, d| {
                    max = max.max(d);
                    Visit::Descend
                });
                let mut n = 0usize;
                preorder_with(t.root_node(), (), |_, _| {
                    n += 1;
                    Some(())
                });
                let folded = fold_postorder(t.root_node(), |_, k: Vec<usize>| {
                    1 + k.iter().sum::<usize>()
                });
                (max, n, folded)
            })
            .unwrap()
            .join()
            .expect("no stack overflow on a 1 MB stack");
        assert!(r.0 > depth, "depth {}", r.0);
        assert_eq!(r.1, r.2);
    }
}
