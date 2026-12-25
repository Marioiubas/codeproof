//! Python: checks that run in a pool whose results nobody reads.
//!
//! What fails in `executor.map(check, rows)`, `executor.submit(check)` or
//! `pool.apply_async(check)` is kept in the result and raised only where that
//! is read. So the question is whether anything reads the result: a statement
//! does not, nor does a variable or a list that is never mentioned again.
//! `multiprocessing`'s own `pool.map(check, rows)` waits and raises. A pool is
//! what the test makes as one (`ThreadPoolExecutor()`, `Pool()`): another
//! object's `submit` may run what it is given at once.
//!
//! Anything else done with a result reads it. To hand futures to `wait`, whose
//! answer is dropped, does not.

use super::inert::{Span, callee, is_closure, named, short, span, tail};
use super::node_text;
use crate::walk::preorder_with;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// Where the value of an expression goes.
#[derive(Clone, Copy)]
enum To<'t> {
    Nowhere,
    /// Into a variable, or a list under that name.
    Kept(&'t str),
    Read,
}

/// What to do about a test whose only checks may be lost so.
pub(super) const ADVICE: &str = "what fails in a pool reaches the test only when its result is read, as in `list(pool.map(…))` or `future.result()`";

/// The checks of a body that are lost so: where a function is named that a
/// pool runs, and the lambdas it is given.
pub(super) fn unread<'t>(body: Node<'t>, source: &'t str) -> (Vec<usize>, Vec<Span>) {
    let text = node_text(body, source);
    if ![".map(", ".submit(", "_async(", ".imap"]
        .iter()
        .any(|w| text.contains(w))
    {
        return Default::default();
    }
    let mut pools: HashSet<&str> = HashSet::new();
    // Those whose `map` waits for nothing.
    let mut executors: HashSet<&str> = HashSet::new();
    let mut calls: Vec<(Node<'t>, To<'t>)> = Vec::new();
    // How often a name is read.
    let mut reads: HashMap<&str, usize> = HashMap::new();
    let name = |n: Node<'t>| {
        (n.kind() == "identifier")
            .then(|| short(n, source))
            .flatten()
    };
    // One of the standard library's, not anything with a `submit`: a form has
    // one, too.
    let made = |n: Node<'t>| {
        let name = callee(n).map_or("", |f| tail(f, source).rsplit('.').next().unwrap_or(""));
        name.ends_with("Executor") || matches!(name, "Pool" | "ThreadPool")
    };
    let lazy = |n: Node<'t>| callee(n).is_some_and(|f| node_text(f, source).ends_with("Executor"));
    preorder_with(body, (To::Nowhere, None), |n, (to, part)| {
        let to: To<'t> = *to;
        // The parts of a node that its own value does not go through.
        let to = match part {
            Some((through, onto)) if *through == n.id() => *onto,
            _ => to,
        };
        let read = (To::Read, None);
        Some(match n.kind() {
            "expression_statement" => {
                let one = n.named_child_count() == 1;
                (if one { To::Nowhere } else { To::Read }, None)
            }
            "block" | "module" | "parenthesized_expression" | "list" | "tuple" | "set" => {
                (to, None)
            }
            "assignment" => {
                let left = n.child_by_field_name("left");
                let right = n.child_by_field_name("right");
                match (left.and_then(name), right) {
                    (Some(v), Some(r)) => {
                        if made(r) {
                            pools.insert(v);
                            if lazy(r) {
                                executors.insert(v);
                            }
                        }
                        (To::Nowhere, Some((r.id(), To::Kept(v))))
                    }
                    _ => read,
                }
            }
            "as_pattern" => {
                if let (Some(value), Some(target)) = (
                    n.named_child(0),
                    n.child_by_field_name("alias")
                        .and_then(|t| t.named_child(0)),
                ) && made(value)
                {
                    pools.extend(name(target));
                    if lazy(value) {
                        executors.extend(name(target));
                    }
                }
                read
            }
            "list_comprehension" | "set_comprehension" | "generator_expression" => {
                let lazy = n.kind() == "generator_expression";
                match n.child_by_field_name("body").filter(|_| !lazy) {
                    Some(b) => (To::Read, Some((b.id(), to))),
                    None => read,
                }
            }
            "call" => {
                calls.push((n, to));
                let f = callee(n);
                let args = n.child_by_field_name("arguments");
                let last = f.map_or("", |f| tail(f, source).rsplit('.').next().unwrap_or(""));
                let object = f
                    .and_then(|f| f.child_by_field_name("object"))
                    .and_then(name);
                match (last, object, args) {
                    // `futures.append(pool.submit(check))`
                    ("append" | "add", Some(list), Some(a)) if matches!(to, To::Nowhere) => {
                        (To::Nowhere, Some((a.id(), To::Kept(list))))
                    }
                    ("wait", _, Some(a)) if matches!(to, To::Nowhere) => {
                        (To::Read, Some((a.id(), To::Nowhere)))
                    }
                    _ => read,
                }
            }
            "argument_list" => (to, None),
            "attribute" if matches!(to, To::Nowhere) => (To::Nowhere, None),
            "identifier" => {
                if !matches!(to, To::Nowhere) {
                    *reads.entry(node_text(n, source)).or_default() += 1;
                }
                read
            }
            _ => read,
        })
    });
    let mut targets = Vec::new();
    let mut dead = Vec::new();
    for (call, to) in calls {
        let lost = match to {
            To::Nowhere => true,
            To::Kept(v) => reads.get(v).is_none_or(|n| *n == 0),
            To::Read => false,
        };
        let Some(f) = callee(call).filter(|f| lost && f.kind() == "attribute") else {
            continue;
        };
        let part = |field| f.child_by_field_name(field);
        let method = part("attribute").map_or("", |m| node_text(m, source));
        let of = |o: Node<'t>| made(o) || short(o, source).is_some_and(|o| pools.contains(o));
        let keeps = part("object").is_some_and(of)
            && match method {
                "submit" | "apply_async" | "map_async" | "starmap_async" | "imap"
                | "imap_unordered" => true,
                "map" => part("object").is_some_and(|o| {
                    let name = if made(o) { callee(o) } else { Some(o) };
                    let name = name.map_or("", |n| node_text(n, source));
                    name.ends_with("Executor") || executors.contains(name)
                }),
                _ => false,
            };
        let args = call.child_by_field_name("arguments").map(named);
        let Some(mut given) = args.and_then(|a| a.first().copied()).filter(|_| keeps) else {
            continue;
        };
        // `partial(check, 3)`
        if let Some(inner) = given.child_by_field_name("arguments")
            && callee(given).is_some_and(|f| tail(f, source).ends_with("partial"))
            && let Some(first) = inner.named_child(0)
        {
            given = first;
        }
        if given.kind() == "identifier" {
            targets.push(given.start_byte());
        } else if is_closure(given, source) {
            dead.push(span(given));
        }
    }
    (targets, dead)
}
