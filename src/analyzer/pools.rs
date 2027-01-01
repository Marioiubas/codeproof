//! Python: checks that run in a pool or a task whose results nobody reads.
//!
//! What fails in `executor.map(check, rows)`, `executor.submit(check)` or
//! `pool.apply_async(check)` is kept in the result and raised only where that
//! is read. So the question is whether anything reads the result: a statement
//! does not, nor does a variable or a list that is never mentioned again.
//! `multiprocessing`'s own `pool.map(check, rows)` waits and raises. A pool is
//! what the test makes as one (`ThreadPoolExecutor()`, `Pool()`): another
//! object's `submit` may run what it is given at once.
//!
//! The same holds for the tasks of `asyncio` (1.0.0-rc.15). `await` raises
//! what a task or a plain `gather(…)` failed with, but not what
//! `gather(…, return_exceptions=True)` and `asyncio.wait(…)` kept: of those
//! the results have to be read.
//!
//! Anything else done with a result reads it. To hand futures to `wait`, whose
//! answer is dropped, does not, nor does a loop that never looks at them, nor
//! to ask whether it is `done()`.

use super::inert::{Span, callee, is_closure, named, short, span, tail};
use super::node_text;
use super::per_file::{Last, of_file, placed_words};
use crate::walk::preorder_with;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// Where the value of an expression goes.
#[derive(Clone, Copy)]
enum To<'t> {
    Nowhere,
    /// Into a variable, or a list under that name.
    Kept(&'t str),
    /// Over it runs a loop, whose variable this is.
    Looped(&'t str),
    Read,
}

/// What the parts of a node are.
#[derive(Clone, Copy)]
struct At<'t> {
    to: To<'t>,
    /// The part whose value goes elsewhere than that of the others.
    but: Option<(usize, To<'t>)>,
    /// Given to something that runs coroutines and keeps their failures.
    task: bool,
}

/// What to do about a test whose only checks may be lost so.
pub(super) const ADVICE: &str = "what fails in a pool or a task reaches the test only when its result is read, as in `list(pool.map(…))`, `future.result()` or `await task`";

/// The texts one of which is in every body that has such a check.
const WORDS: &[&str] = &[
    ".map(",
    ".submit(",
    "_async(",
    ".imap",
    "gather(",
    "wait(",
    "create_task(",
    "ensure_future(",
    "to_thread(",
    "run_in_executor(",
];

/// The checks of a body that are lost so: where a function is named that a
/// pool or a task runs, and the lambdas and coroutines it is given.
pub(super) fn unread<'t>(body: Node<'t>, source: &'t str) -> (Vec<usize>, Vec<Span>) {
    let text = node_text(body, source);
    if !WORDS.iter().any(|w| text.contains(w)) {
        return Default::default();
    }
    let mut pools: HashSet<&str> = HashSet::new();
    // Those whose `map` waits for nothing.
    let mut executors: HashSet<&str> = HashSet::new();
    let mut calls: Vec<(Node<'t>, To<'t>, bool)> = Vec::new();
    // The names that are read, and those that are what another holds.
    let mut reads: HashSet<&str> = HashSet::new();
    let mut parts: HashMap<&str, Vec<&str>> = HashMap::new();
    // Those that a loop runs over, and those that something runs as tasks.
    let mut looped: HashSet<&str> = HashSet::new();
    let mut tasks: HashSet<&str> = HashSet::new();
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
    let start = At {
        to: To::Nowhere,
        but: None,
        task: false,
    };
    preorder_with(body, start, |n, at| {
        let to = match at.but {
            Some((part, onto)) if part == n.id() => onto,
            _ => at.to,
        };
        let task = at.task;
        let all = |to| At {
            to,
            but: None,
            task,
        };
        let one = |part: Option<Node<'t>>, onto| At {
            to: To::Read,
            but: part.map(|p| (p.id(), onto)),
            task: false,
        };
        let read = all(To::Read);
        let read = At {
            task: false,
            ..read
        };
        Some(match n.kind() {
            "expression_statement" => match n.named_child_count() {
                1 => At {
                    task: false,
                    ..all(To::Nowhere)
                },
                _ => read,
            },
            "block"
            | "module"
            | "parenthesized_expression"
            | "list"
            | "tuple"
            | "set"
            | "list_splat"
            | "pattern_list"
            | "argument_list" => all(to),
            "assignment" => {
                let left = n.child_by_field_name("left");
                let right = n.child_by_field_name("right");
                let Some(r) = right else {
                    return Some(read);
                };
                if let Some(v) = left.and_then(name) {
                    if made(r) {
                        pools.insert(v);
                        if lazy(r) {
                            executors.insert(v);
                        }
                    }
                    At {
                        to: To::Nowhere,
                        ..one(Some(r), To::Kept(v))
                    }
                } else if let Some(done) =
                    left.filter(|_| keeps_failures(r, source) == Some("wait"))
                {
                    // `done, pending = await asyncio.wait(tasks)`
                    let first = done
                        .named_child(0)
                        .filter(|_| done.kind() == "pattern_list");
                    match first.and_then(name) {
                        Some(v) => At {
                            to: To::Nowhere,
                            ..one(Some(r), To::Kept(v))
                        },
                        None => read,
                    }
                } else {
                    read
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
            // A loop reads what it runs over where it looks at the elements.
            "for_statement" => {
                let left = n.child_by_field_name("left");
                match (left.and_then(name), n.child_by_field_name("right")) {
                    (Some(v), Some(over)) => {
                        let mut body = one(Some(over), To::Looped(v));
                        // Its own name is no use of it.
                        body.to = To::Nowhere;
                        body
                    }
                    _ => read,
                }
            }
            "list_comprehension" | "set_comprehension" | "generator_expression" => {
                // A generator that nothing asks makes nothing.
                let asked = n.kind() != "generator_expression" || task;
                let body = n.child_by_field_name("body").filter(|_| asked);
                At {
                    task,
                    ..one(body, to)
                }
            }
            // What `await` raises is seen, but not what was kept.
            "await" => match n.named_child(0) {
                Some(of) if keeps_failures(of, source).is_some() => all(to),
                _ => read,
            },
            "call" => {
                calls.push((n, to, task));
                let args = n.child_by_field_name("arguments");
                let object = object_of(n).and_then(name);
                let dropped = matches!(to, To::Nowhere);
                match last_name(n, source) {
                    // `futures.append(pool.submit(check))`
                    "append" | "add" if dropped && object.is_some() => At {
                        to: To::Nowhere,
                        ..one(args, To::Kept(object.unwrap_or_default()))
                    },
                    "wait" if of_futures(n, source) => At {
                        task: true,
                        ..one(args, to)
                    },
                    "wait" if dropped => one(args, To::Nowhere),
                    "gather" | "create_task" | "ensure_future" if of_futures(n, source) => At {
                        task: true,
                        ..one(args, to)
                    },
                    "as_completed" if !dropped => At {
                        task: true,
                        ..one(args, to)
                    },
                    "run" | "run_until_complete" | "wait_for" | "shield"
                        if keeps_failures(n, source).is_some() =>
                    {
                        one(args, to)
                    }
                    // That it ended, not how.
                    "done" if object.is_some() => all(To::Nowhere),
                    _ => read,
                }
            }
            "attribute" if matches!(to, To::Nowhere) => all(To::Nowhere),
            "identifier" => {
                let me = node_text(n, source);
                if task {
                    tasks.insert(me);
                }
                match to {
                    To::Nowhere => {}
                    To::Kept(v) => parts.entry(v).or_default().push(me),
                    To::Looped(v) => {
                        parts.entry(v).or_default().push(me);
                        looped.insert(me);
                    }
                    To::Read => {
                        reads.insert(me);
                    }
                }
                read
            }
            _ => read,
        })
    });
    // What happens to a name happens to what it holds under another.
    let spread = |names: &mut HashSet<&'t str>| {
        let mut todo: Vec<&str> = names.iter().copied().collect();
        while let Some(v) = todo.pop() {
            for of in parts.get(v).into_iter().flatten() {
                if names.insert(of) {
                    todo.push(of);
                }
            }
        }
    };
    spread(&mut reads);
    spread(&mut looped);
    spread(&mut tasks);
    let mut targets = Vec::new();
    let mut dead = Vec::new();
    let signalled = waits_for_a_signal(body, source, &|name| {
        tasks.contains(name) || parts.contains_key(name)
    });
    for (call, to, task) in calls {
        let lost = match to {
            To::Nowhere => true,
            To::Kept(v) | To::Looped(v) => !reads.contains(v),
            To::Read => false,
        };
        // To take the results of a `map` raises.
        let taken = match to {
            To::Looped(_) => true,
            To::Kept(v) => looped.contains(v),
            _ => false,
        };
        let task = task || matches!(to, To::Kept(v) if tasks.contains(v));
        let Some(f) = callee(call).filter(|_| lost) else {
            continue;
        };
        let method = last_name(call, source);
        let args = call.child_by_field_name("arguments").map(named);
        let args = args.unwrap_or_default();
        let of = |o: Node<'t>| made(o) || short(o, source).is_some_and(|o| pools.contains(o));
        let of_pool = object_of(call).is_some_and(of);
        let given = match method {
            "submit" | "apply_async" | "map_async" | "starmap_async" if of_pool => args.first(),
            "imap" | "imap_unordered" if of_pool && !taken => args.first(),
            "map" if of_pool && !taken => {
                let lazy = object_of(call).is_some_and(|o| {
                    let name = if made(o) { callee(o) } else { Some(o) };
                    let name = name.map_or("", |n| node_text(n, source));
                    name.ends_with("Executor") || executors.contains(name)
                });
                args.first().filter(|_| lazy)
            }
            "to_thread" => args.first(),
            "run_in_executor" if signalled => None,
            "run_in_executor" => args.get(1),
            // `gather(*map(check, rows), return_exceptions=True)`
            "map" if task && f.kind() == "identifier" => args.first(),
            "gather" | "wait" | "create_task" | "ensure_future" | "wait_for" | "shield"
            | "as_completed" => None,
            // `gather(check(1), return_exceptions=True)`
            // `t = create_task(consume())`, and the test waits for what it does
            // last: without that the test fails all the same.
            _ if task && signalled && is_started(call, source) => None,
            _ if task => {
                if f.kind() == "identifier" {
                    targets.push(f.start_byte());
                }
                dead.push(span(call));
                None
            }
            _ => None,
        };
        let Some(mut given) = given.copied() else {
            continue;
        };
        // What it is given by name is no call that counts.
        dead.push(span(call));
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

/// Whether the call stands in `create_task(…)` or `ensure_future(…)`.
fn is_started(call: Node<'_>, source: &str) -> bool {
    let of = call.parent().and_then(|a| a.parent());
    of.filter(|of| of.kind() == "call")
        .is_some_and(|of| matches!(last_name(of, source), "create_task" | "ensure_future"))
}

/// Whether a test awaits an event, a queue or a future, which a task that
/// failed does not set: `await done.wait()`, `await wait_for(result, 1)`.
/// `held` says of a name that it is that of a task.
fn waits_for_a_signal(body: Node<'_>, source: &str, held: &dyn Fn(&str) -> bool) -> bool {
    let mut found = false;
    crate::walk::preorder(body, |n, _| {
        if found {
            return crate::walk::Visit::Skip;
        }
        // `while not done.is_set():`
        if n.kind() == "while_statement" {
            let asked = n.child_by_field_name("condition");
            let asked = asked.map_or("", |c| node_text(c, source));
            let body = n.child_by_field_name("body");
            let body = body.map_or("", |b| node_text(b, source));
            // `while not seen: await asyncio.sleep(0.01)`: for ever, when
            // nothing is. Not one that gives up, or that asks the task.
            let gives_up = asked.contains(" and ")
                || asked.contains("time")
                || asked.contains("deadline")
                || asked.contains(".done()");
            found |= asked.contains(".is_set()")
                || !gives_up
                    && !matches!(asked, "True" | "1")
                    && body.contains("await ")
                    && body.contains("sleep(")
                    && !body.contains("break")
                    && !placed_words(asked).any(|(_, w)| held(w));
        }
        // `await asyncio.wait({result}); result.result()`
        if n.kind() == "call" && last_name(n, source) == "result" {
            let of = object_of(n).map_or("", |o| node_text(o, source));
            let made = [
                format!("{of} = loop.create_future()"),
                format!("{of} = asyncio.Future()"),
            ];
            let text = node_text(body, source);
            found |= !of.is_empty()
                && (made.iter().any(|m| text.contains(m.as_str()))
                    || text.contains(&format!(
                        "{of} = asyncio.get_running_loop().create_future()"
                    ))
                    || text.contains(&format!("{of} = asyncio.get_event_loop().create_future()")));
        }
        if n.kind() == "await" {
            let mut of = n.named_child(0);
            let mut limited = false;
            for _ in 0..4 {
                let Some(call) = of.filter(|of| of.kind() == "call") else {
                    break;
                };
                if !matches!(last_name(call, source), "wait_for" | "shield") {
                    break;
                }
                limited |= last_name(call, source) == "wait_for";
                let args = call.child_by_field_name("arguments");
                of = args.and_then(|a| a.named_child(0));
            }
            found = of.is_some_and(|of| match of.kind() {
                "identifier" => !held(node_text(of, source)),
                "call" => {
                    let method = last_name(of, source);
                    // What the other end writes, and no longer than that.
                    let reads = limited
                        && matches!(
                            method,
                            "read" | "readline" | "readexactly" | "readuntil" | "recv" | "receive"
                        );
                    (reads || matches!(method, "wait" | "get" | "join" | "acquire"))
                        && !of_futures(of, source)
                }
                _ => false,
            });
        }
        crate::walk::Visit::Descend
    });
    found
}

/// The calls of a file whose functions are lost so: see [`unread`].
pub(crate) fn lost(root: Node<'_>, source: &str) -> HashSet<Span> {
    let mut out = HashSet::new();
    crate::walk::preorder(root, |n, _| {
        if n.kind() != "function_definition" {
            return crate::walk::Visit::Descend;
        }
        if let Some(body) = n.child_by_field_name("body") {
            out.extend(unread(body, source).1);
        }
        // What is written in it was read with it.
        crate::walk::Visit::Skip
    });
    out
}

/// `gather` of `asyncio.gather(…)`.
fn last_name<'s>(call: Node<'_>, source: &'s str) -> &'s str {
    callee(call).map_or("", |f| tail(f, source).rsplit('.').next().unwrap_or(""))
}

/// `pool` of `pool.submit(…)`.
fn object_of(call: Node<'_>) -> Option<Node<'_>> {
    callee(call)?.child_by_field_name("object")
}

/// Whether a function of this name is that of `asyncio` or
/// `concurrent.futures`: a task group's `create_task` raises by itself, and
/// an event has a `wait`, too.
fn of_futures(call: Node<'_>, source: &str) -> bool {
    let Some(of) = object_of(call) else {
        return imported(last_name(call, source), source);
    };
    let of = short(of, source).unwrap_or("");
    matches!(of, "asyncio" | "futures" | "concurrent.futures")
        || of.trim_end_matches("()").ends_with("loop")
}

/// Whether the file has `from asyncio import … name …`.
fn imported(name: &str, source: &str) -> bool {
    thread_local!(static LAST: Last<HashSet<String>> = const { RefCell::new(None) });
    LAST.with(|last| of_file(last, source, read_imported))
        .contains(name)
}

fn read_imported(source: &str) -> HashSet<String> {
    ["from asyncio import", "from concurrent.futures import"]
        .iter()
        .flat_map(|from| source.split(from).skip(1))
        .flat_map(|rest| {
            let end = if rest.trim_start().starts_with('(') {
                ')'
            } else {
                '\n'
            };
            let names = rest.split(end).next().unwrap_or("");
            placed_words(names).map(|(_, w)| w.to_string())
        })
        .collect()
}

/// Whether what fails in this is kept, though it is awaited, and by what:
/// `gather(…, return_exceptions=True)`, `asyncio.wait(…)`, also below an
/// `await`, `wait_for(…)` or `loop.run_until_complete(…)`.
pub(crate) fn keeps_failures(n: Node<'_>, source: &str) -> Option<&'static str> {
    let mut n = n;
    for _ in 0..8 {
        if matches!(n.kind(), "await" | "parenthesized_expression") {
            n = n.named_child(0)?;
            continue;
        }
        if n.kind() != "call" {
            return None;
        }
        let args = named(n.child_by_field_name("arguments")?);
        n = match last_name(n, source) {
            "wait" => return of_futures(n, source).then_some("wait"),
            "gather" => {
                let keeps = args.iter().any(|a| {
                    let is = |field, text| {
                        a.child_by_field_name(field)
                            .is_some_and(|p| node_text(p, source) == text)
                    };
                    is("name", "return_exceptions") && is("value", "True")
                });
                return keeps.then_some("gather");
            }
            "run" | "run_until_complete" | "wait_for" | "shield" => *args.first()?,
            _ => return None,
        };
    }
    None
}
