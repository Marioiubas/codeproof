//! Iterative syntax-tree traversal.
//!
//! Every walker in the analyzers, the data-flow rules, the index and the
//! mutation engine goes through these functions or keeps its own explicit
//! stack, so the depth of a file's syntax tree costs heap, never call stack.
//! A 50,000-level nested file is analysed on an ordinary 8 MB thread stack.

use std::cell::Cell;
#[cfg(debug_assertions)]
use std::sync::atomic::{AtomicU64, Ordering};
use tree_sitter::Node;

/// The most that the analysis of a file of `len` bytes may read: nodes of its
/// tree, each as often as it is read. In 10,000 real files that was three
/// million at most. What takes more is written to take long,
/// whatever its form.
fn most_work(len: usize) -> u64 {
    10_000_000 + 50 * len as u64
}

thread_local! {
    /// What [`bounded`] has left on this thread. Everywhere else, no bound.
    static LEFT: Cell<u64> = const { Cell::new(u64::MAX) };
}

/// Runs `f`, the reading of `source`, and gives `None` when that took more
/// than [`most_work`], or ran past the deadline. From then on every walk ends
/// at once, so what `f` made of the file is partial and is not given back.
pub(crate) fn bounded<T>(source: &str, f: impl FnOnce() -> T) -> Option<T> {
    struct Restore(u64);
    impl Drop for Restore {
        fn drop(&mut self) {
            LEFT.set(self.0);
        }
    }
    let _restore = Restore(LEFT.replace(most_work(source.len())));
    let made = f();
    (LEFT.get() > 0).then_some(made)
}

/// How much this process has read: nodes of syntax trees, and what else a
/// file can have many of that are looked through again and again. For tests:
/// how it grows with a file says more than the time that takes. No part of a
/// release build.
#[cfg(debug_assertions)]
static WORK: AtomicU64 = AtomicU64::new(0);

/// Adds to [`work`], and takes from what is [`bounded`]; whether anything of
/// that is left.
#[inline]
pub(crate) fn count(steps: usize) -> bool {
    let left = LEFT.get();
    if left != u64::MAX {
        let now = left.saturating_sub(steps as u64);
        // The clock is read once for many nodes.
        let late = left >> 18 != now >> 18 && crate::deadline::expired();
        LEFT.set(if late { 0 } else { now });
    }
    #[cfg(debug_assertions)]
    WORK.fetch_add(steps as u64, Ordering::Relaxed);
    LEFT.get() > 0
}

/// The steps that were counted since the process began.
#[doc(hidden)]
#[cfg(debug_assertions)]
pub fn work() -> u64 {
    WORK.load(Ordering::Relaxed)
}

/// Counts what one walk visits, at once when it is over.
struct Counted(usize);

impl Drop for Counted {
    fn drop(&mut self) {
        count(self.0);
    }
}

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
    let mut seen = Counted(0);
    let left = LEFT.get();
    loop {
        if seen.0 as u64 >= left {
            return;
        }
        seen.0 += 1;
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
    let mut seen = Counted(0);
    let left = LEFT.get();
    while let Some((node, ctx)) = stack.pop() {
        if seen.0 as u64 >= left {
            return;
        }
        seen.0 += 1;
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

/// A fold over the whole subtree of each of `targets` (by node id), in
/// one walk of `root`: `at` adds one node to an accumulator, and a target
/// nested in another adds its finished accumulator to the outer one with
/// `merge`, instead of the outer subtree being read again. Each node is
/// given to `at` once; reading every function of a file with functions
/// nested a thousand deep reads each node once, not a thousand times.
pub fn fold_subtrees<'t, A: Default>(
    root: Node<'t>,
    targets: &std::collections::HashSet<usize>,
    mut at: impl FnMut(Node<'t>, &mut A),
    merge: impl Fn(&mut A, &A),
) -> std::collections::HashMap<usize, A> {
    let mut done = std::collections::HashMap::new();
    if targets.is_empty() {
        return done;
    }
    // The open targets, innermost last.
    let mut open: Vec<(usize, A)> = Vec::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if targets.contains(&node.id()) {
            open.push((node.id(), A::default()));
        }
        if let Some((_, acc)) = open.last_mut() {
            at(node, acc);
        }
        if cursor.goto_first_child() {
            continue;
        }
        // Leave nodes until one has a next sibling.
        loop {
            let left = cursor.node();
            if open.last().is_some_and(|(id, _)| *id == left.id()) {
                let (id, acc) = open.pop().expect("an open target");
                if let Some((_, outer)) = open.last_mut() {
                    merge(outer, &acc);
                }
                done.insert(id, acc);
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return done;
            }
        }
    }
}

/// Parent and sibling links of every node of a tree, recorded once in
/// O(n) by a cursor walk.
///
/// tree-sitter's `Node::parent()` walks down from the root, and
/// `prev_sibling()` / `next_sibling()` go through the parent and then
/// along its children, so each costs O(depth + width): a walker that asks
/// for them at every node of a deeply nested or very wide file does
/// quadratic work. The links answer the same questions in O(1). A node
/// from another tree, or one the links were not built for, falls back to
/// tree-sitter's own method, so the answers are always the same.
pub struct Links<'t> {
    slot: std::collections::HashMap<usize, u32>,
    nodes: Vec<Node<'t>>,
    /// Slot of the parent, previous sibling and next sibling (`NONE` if
    /// there is none).
    links: Vec<[u32; 3]>,
    /// Memoized [`Links::inherited`] facts, by fact and the slot of the parent
    /// that hands them down.
    facts: std::cell::RefCell<std::collections::HashMap<(u8, u32), u32>>,
}

const NONE: u32 = u32::MAX;

/// The facts [`Links::inherited`] memoizes, one tag each.
pub mod fact {
    /// Rust: the named inline modules (`mod m { … }`) around a node.
    pub const RUST_MOD_DEPTH: u8 = 0;
    /// Rust: 1 when the nearest enclosing item is the file, not an
    /// `impl`, `trait`, function or closure.
    pub const RUST_FREE_FN: u8 = 1;
    /// Rust: the nearest `impl` block.
    pub const RUST_IMPL: u8 = 2;
    /// Rust: the nearest `impl` block, function or file.
    pub const RUST_IMPL_OR_FN: u8 = 3;
    /// Rust: the nearest `impl` block, function, closure or file.
    pub const RUST_IMPL_FN_OR_CLOSURE: u8 = 4;
    /// The nearest function, type or anonymous object (`index::reach`).
    pub const REACH_OWNER: u8 = 5;
    /// C#: the nearest interface, class, struct or record.
    pub const CS_TYPE_OR_INTERFACE: u8 = 6;
    /// C#: the nearest class, struct or record.
    pub const CS_TYPE: u8 = 7;
    /// Python: the nearest class or module whose markers skip every test
    /// in it (`@pytest.mark.skip` on a class, `pytestmark`).
    pub const PY_SKIP_SCOPE: u8 = 8;
    /// Java/Kotlin: the nearest class annotated `@Disabled`/`@Ignore`.
    pub const JVM_SKIPPED_CLASS: u8 = 9;
    /// C#: the nearest class carrying `[Ignore]`/`[Explicit]`.
    pub const CS_SKIPPED_CLASS: u8 = 10;
    /// JavaScript: the nearest function.
    pub const JS_FUNCTION: u8 = 11;
    /// Java/Kotlin: the nearest method or constructor.
    pub const JVM_METHOD: u8 = 12;
    /// Java, Kotlin, C#: the nearest function, or `catch` in one.
    pub const THROW_SCOPE: u8 = 13;
    /// Java, Kotlin, C#: the nearest function or lambda.
    pub const RETURN_SCOPE: u8 = 14;
    /// Python: the nearest class.
    pub const PY_CLASS: u8 = 15;
}

impl<'t> Links<'t> {
    /// Links for `root` and all its descendants.
    pub fn new(root: Node<'t>) -> Self {
        let mut slot = std::collections::HashMap::new();
        let mut nodes = Vec::new();
        let mut links: Vec<[u32; 3]> = Vec::new();
        // The slots of the current path, and of the last child seen at
        // each depth below it.
        let mut path: Vec<u32> = Vec::new();
        let mut last_child: Vec<u32> = vec![NONE];
        let mut cursor = root.walk();
        loop {
            let node = cursor.node();
            let me = nodes.len() as u32;
            let parent = path.last().copied().unwrap_or(NONE);
            let prev = *last_child.last().expect("a frame per depth");
            if prev != NONE {
                links[prev as usize][2] = me;
            }
            *last_child.last_mut().expect("a frame per depth") = me;
            slot.insert(node.id(), me);
            nodes.push(node);
            links.push([parent, prev, NONE]);
            if cursor.goto_first_child() {
                path.push(me);
                last_child.push(NONE);
                continue;
            }
            loop {
                if path.is_empty() {
                    return Links {
                        slot,
                        nodes,
                        links,
                        facts: Default::default(),
                    };
                }
                if cursor.goto_next_sibling() {
                    break;
                }
                cursor.goto_parent();
                path.pop();
                last_child.pop();
            }
        }
    }

    fn link(&self, n: Node<'t>, which: usize) -> Option<Option<Node<'t>>> {
        // A climb from each node of a file is what takes long in a nested one.
        if !count(1) {
            return Some(None);
        }
        let &i = self.slot.get(&n.id())?;
        // Same id, same node: guards against a node of another tree.
        if self.nodes[i as usize] != n {
            return None;
        }
        // The root the links start from: its parent and siblings (if it
        // is a subtree) are tree-sitter's to find.
        if i == 0 {
            return None;
        }
        let j = self.links[i as usize][which];
        Some((j != NONE).then(|| self.nodes[j as usize]))
    }

    /// `n.parent()`.
    pub fn parent(&self, n: Node<'t>) -> Option<Node<'t>> {
        self.link(n, 0).unwrap_or_else(|| n.parent())
    }

    /// `n.prev_sibling()`.
    pub fn prev_sibling(&self, n: Node<'t>) -> Option<Node<'t>> {
        self.link(n, 1).unwrap_or_else(|| n.prev_sibling())
    }

    /// `n.next_sibling()`.
    pub fn next_sibling(&self, n: Node<'t>) -> Option<Node<'t>> {
        self.link(n, 2).unwrap_or_else(|| n.next_sibling())
    }

    /// `n.prev_named_sibling()`.
    pub fn prev_named_sibling(&self, n: Node<'t>) -> Option<Node<'t>> {
        let mut p = self.prev_sibling(n);
        while let Some(x) = p {
            if x.is_named() {
                return Some(x);
            }
            p = self.prev_sibling(x);
        }
        None
    }

    /// The ancestors of `n`, nearest first.
    pub fn ancestors(&self, n: Node<'t>) -> impl Iterator<Item = Node<'t>> + '_ {
        std::iter::successors(self.parent(n), move |&p| self.parent(p))
    }

    /// A fact a node inherits from its ancestors: `step(p, value(p))` for
    /// its parent `p`, and `top` for a node with no parent (the root the
    /// links were built from). Memoized under `tag` (one of [`fact`]), so
    /// asking it of every node of a tree costs O(n) in all rather than a
    /// climb to the root each time.
    pub fn inherited(
        &self,
        tag: u8,
        n: Node<'t>,
        top: u32,
        step: impl Fn(Node<'t>, u32) -> u32,
    ) -> u32 {
        let known = self
            .slot
            .get(&n.id())
            .copied()
            .filter(|&i| self.nodes[i as usize] == n);
        let Some(mut i) = known else {
            // Not one of these nodes: climb with tree-sitter.
            let up: Vec<Node<'t>> = std::iter::successors(n.parent(), |p| p.parent()).collect();
            return up.iter().rev().fold(top, |v, &p| step(p, v));
        };
        // Kept by parent: what a node hands down is the same for each of its
        // children, so a module's is worked out once, not for every
        // statement in it.
        let mut facts = self.facts.borrow_mut();
        let mut path = Vec::new();
        i = self.links[i as usize][0];
        let mut value = loop {
            if i == NONE {
                break top;
            }
            if let Some(&v) = facts.get(&(tag, i)) {
                break v;
            }
            path.push(i);
            i = self.links[i as usize][0];
        };
        for &p in path.iter().rev() {
            value = step(self.nodes[p as usize], value);
            facts.insert((tag, p), value);
        }
        value
    }

    /// The nearest proper ancestor of `n` that `is` accepts, memoized
    /// under `tag` (one of [`fact`]; one tag per `is`).
    pub fn nearest(&self, tag: u8, n: Node<'t>, is: impl Fn(Node<'t>) -> bool) -> Option<Node<'t>> {
        let slot = |p: Node<'t>| {
            self.slot
                .get(&p.id())
                .copied()
                .filter(|&i| self.nodes[i as usize] == p)
        };
        match slot(n) {
            Some(_) => {
                let found = self.inherited(tag, n, NONE, |p, v| {
                    if is(p) { slot(p).unwrap_or(NONE) } else { v }
                });
                (found != NONE).then(|| self.nodes[found as usize])
            }
            None => std::iter::successors(n.parent(), |p| p.parent()).find(|&p| is(p)),
        }
    }

    /// The root the links were built from.
    pub fn root(&self) -> Node<'t> {
        self.nodes[0]
    }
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

    /// Every node's links agree with tree-sitter's own parent and
    /// sibling methods, for the whole tree and for a subtree root.
    fn assert_links_match(t: &tree_sitter::Tree) {
        let root = t.root_node();
        let links = Links::new(root);
        assert_eq!(links.root(), root);
        let all = descendants(root);
        assert!(all.len() > 10);
        for &n in &all {
            assert_eq!(links.parent(n), n.parent());
            assert_eq!(links.prev_sibling(n), n.prev_sibling());
            assert_eq!(links.next_sibling(n), n.next_sibling());
            assert_eq!(links.prev_named_sibling(n), n.prev_named_sibling());
            let want: Vec<_> = std::iter::successors(n.parent(), |p| p.parent()).collect();
            assert_eq!(links.ancestors(n).collect::<Vec<_>>(), want);
        }
        // Built from a subtree, links outside it fall back to tree-sitter.
        let sub = all[all.len() / 2];
        let links = Links::new(sub);
        for &n in &descendants(sub) {
            assert_eq!(links.parent(n), n.parent());
            assert_eq!(links.prev_sibling(n), n.prev_sibling());
            assert_eq!(links.next_sibling(n), n.next_sibling());
        }
        // A node of another tree is never confused with one of this tree.
        let other = t.clone();
        let o = descendants(other.root_node())[all.len() / 3];
        assert_eq!(links.parent(o), o.parent());
    }

    #[test]
    fn links_match_tree_sitter_in_every_language() {
        let cases: Vec<(tree_sitter::Language, &str)> = vec![
            (
                tree_sitter_rust::LANGUAGE.into(),
                "/// d\n#[test]\nfn a() { let x = (1 + [2, 3][0]); if x > 1 { b(x) } }\nmod m { fn c() {} }",
            ),
            (
                tree_sitter_python::LANGUAGE.into(),
                "@d\ndef f(a, b):\n    # c\n    with open(a) as fh:\n        return [x for x in fh if x]\nclass C:\n    pass\n",
            ),
            (
                tree_sitter_javascript::LANGUAGE.into(),
                "// c\ndescribe('d', () => { it('t', async () => { await expect(f(1)).resolves.toBe(2); }); });",
            ),
            (
                tree_sitter_typescript::LANGUAGE_TSX.into(),
                "const a: number = 1; test('x', () => { expect(<A b={1} />).toBeTruthy(); });",
            ),
            (
                tree_sitter_go::LANGUAGE.into(),
                "package p\nimport \"testing\"\n// c\nfunc TestX(t *testing.T) { if f() != 1 { t.Fatal(\"x\") } }",
            ),
            (
                tree_sitter_java::LANGUAGE.into(),
                "class T { @Test void t() { assertEquals(1, f(new int[]{1, 2})); } }",
            ),
        ];
        for (lang, src) in cases {
            let mut p = tree_sitter::Parser::new();
            p.set_language(&lang).unwrap();
            assert_links_match(&p.parse(src, None).unwrap());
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
