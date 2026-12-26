//! Rust: the threads and tasks of a test that nothing in it visibly waits
//! for. A check in one fails the test only if it ends in time, and whether a
//! helper waits for it or nobody does, the syntax cannot tell. So this makes
//! no finding (those are of [`super::idle`]); the requirement says it.
//!
//! A task is waited for where its handle, or something that it has, is awaited,
//! joined or received from (`h.await`, `rx.recv()`, `done.notified()`), or is
//! given to what waits (`join!(a, b)`, `timeout(limit, rx)`). Names that one
//! pattern takes from each other are of one thing: `let (tx, rx) = channel()`,
//! `for h in all`.

use super::inert::{Span, callee, span, words};
use super::node_text;
use crate::walk::preorder_with;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// A statement, less those within it and the tasks it starts.
#[derive(Default)]
struct Step<'t> {
    /// The names in it, and what follows each.
    names: Vec<(&'t str, &'t str)>,
    /// How many of them, the first, its patterns give.
    given: usize,
    tasks: Vec<usize>,
    awaits: bool,
    /// It has something that waits for what it is given.
    takes: bool,
}

/// Follows a name to the one that stands for its thing.
fn thing<'t>(of: &HashMap<&'t str, &'t str>, mut name: &'t str) -> &'t str {
    while let Some(next) = of.get(name) {
        name = next;
    }
    name
}

/// A method that waits for its object.
fn waits(method: &str) -> bool {
    matches!(
        method,
        "await" | "notified" | "changed" | "closed" | "cancelled" | "acquire"
    ) || method.starts_with("wait")
        || ["join", "recv"].iter().any(|m| method.contains(m))
}

pub(super) fn unwaited(body: Node<'_>, source: &str) -> Vec<Span> {
    if !node_text(body, source).contains("spawn") {
        return Vec::new();
    }
    let mut tasks: Vec<(Span, Vec<&str>)> = Vec::new();
    let mut steps = vec![Step::default()];
    // `scope(|s| s.spawn(…))` waits for all.
    let mut scopes: HashSet<&str> = HashSet::new();
    // The statement, where its pattern ends, and the task.
    let top: (usize, usize, Option<usize>) = (0, 0, None);
    preorder_with(body, top, |n, at| {
        let (mut step, mut pattern, task) = *at;
        if n.child_count() == 0 {
            let name = node_text(n, source);
            let is_name = n.kind().ends_with("identifier");
            let of = &mut steps[step];
            if let Some(task) = task {
                tasks[task].1.extend(is_name.then_some(name));
            } else if is_name || name == "await" {
                of.awaits |= name == "await";
                of.takes |= name.contains("join")
                    || matches!(name, "select" | "timeout" | "timeout_at" | "block_on");
                let next = source[n.end_byte()..].trim_start();
                if n.start_byte() >= pattern {
                    of.names.push((name, next));
                } else if name.starts_with(|c: char| c == '_' || c.is_lowercase()) {
                    of.names.insert(of.given, (name, next));
                    of.given += 1;
                }
            }
            return None;
        }
        if task.is_some() {
            return Some(*at);
        }
        if matches!(n.kind(), "let_declaration" | "expression_statement") {
            step = steps.len();
            steps.push(Step::default());
        } else if n.kind() == "closure_parameters" {
            pattern = n.end_byte();
            scopes.extend(words(node_text(n, source)));
        } else if n.kind() == "call_expression"
            && let Some(f) = callee(n)
            && let Some(name) = node_text(f, source).rsplit(['.', ':']).next()
            && ["spawn", "spawn_blocking", "spawn_local", "spawn_fifo"].contains(&name)
            && !(f.child_by_field_name("value"))
                .is_some_and(|on| scopes.contains(node_text(on, source)))
        {
            steps[step].tasks.push(tasks.len());
            tasks.push((span(n), Vec::new()));
            return Some((step, 0, Some(tasks.len() - 1)));
        }
        if let Some(p) = n.child_by_field_name("pattern") {
            pattern = p.end_byte();
        }
        Some((step, pattern, None))
    });

    let given = steps.iter().flat_map(|s| &s.names[..s.given]);
    let bound: HashSet<&str> = given.map(|(name, _)| *name).collect();
    let mut of: HashMap<&str, &str> = HashMap::new();
    let (mut waited, mut done) = (Vec::new(), HashSet::new());
    for s in &steps {
        // The handle: `let h = spawn(…);`, `all.push(spawn(…));`.
        for task in &s.tasks {
            let held = &s.names[..s.given.max(1).min(s.names.len())];
            tasks[*task].1.extend(held.iter().map(|(name, _)| *name));
            done.extend((s.awaits || s.takes).then_some(*task));
        }
        for (i, (name, next)) in s.names.iter().enumerate() {
            if s.given > 0 && i > 0 && bound.contains(name) {
                let (a, b) = (thing(&of, s.names[0].0), thing(&of, name));
                if a != b {
                    of.insert(a, b);
                }
            }
            let method = next.strip_prefix('.').and_then(|m| words(m).next());
            if method.is_some_and(waits)
                || s.takes && [")", ",", "=>"].iter().any(|n| next.starts_with(n))
            {
                waited.push(*name);
            }
        }
    }
    let waited: HashSet<&str> = waited.into_iter().map(|name| thing(&of, name)).collect();
    let is_waited = |names: &[&str]| names.iter().any(|n| waited.contains(thing(&of, n)));
    (tasks.iter().enumerate())
        .filter(|(i, (_, names))| !done.contains(i) && !is_waited(names))
        .map(|(_, (at, _))| *at)
        .collect()
}
