//! Functions that a pool or a future runs, where the test waits for what they
//! did: `executor.submit(check).result()`, `runAsync(this::check).join()`,
//! `await Task.WhenAll(rows.Select(Check))`.
//!
//! What fails in them reaches the test only where the result is read, so a
//! function given by name counts as called where the value of the call goes,
//! directly or through variables of the same function, to what raises it:
//! `.result()`, `.get()`, `.join()`, `await`, or, for the results of an
//! executor's `map`, whatever takes them all. Python's `partial(check, 3)()`
//! is a call of `check` too.
//!
//! Where the value goes anywhere else, nothing is said. (That a result is
//! certainly *not* read, `crate::analyzer::pools` finds.)

use super::assertion::Family;
use super::references::{arguments, named};
use crate::analyzer::node_text;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use tree_sitter::Node;

/// `.result()`, `.get()`, `.join()`, `.Wait()`.
const ASKED: u8 = 1;
/// Every element is taken.
const TAKEN: u8 = 2;
const AWAITED: u8 = 4;

/// Where the value of an expression goes.
#[derive(Clone, Default)]
struct Flow<'s> {
    /// What is done with it.
    done: u8,
    /// The variables that hold it, or a list with it, or one of it.
    into: Option<Rc<Vec<&'s str>>>,
}

#[derive(Clone)]
struct At<'s> {
    /// The function around, by its node.
    within: usize,
    flow: Flow<'s>,
    /// Where the value of single children goes, by their nodes.
    parts: Rc<Vec<(usize, Flow<'s>)>>,
}

type Name<'s> = (usize, &'s str);

/// One call that may run what it is given: by which of these it is waited for.
struct Pool<'t, 's> {
    call: Node<'t>,
    given: Vec<Node<'t>>,
    needs: u8,
    done: u8,
    into: Vec<Name<'s>>,
}

#[derive(Default)]
struct Reader<'t, 's> {
    pools: Vec<Pool<'t, 's>>,
    /// What is done with a variable.
    done: HashMap<Name<'s>, u8>,
    /// What is done with the first is done with the second.
    holds: HashMap<Name<'s>, Vec<Name<'s>>>,
    /// The executors, and the pools of `multiprocessing`.
    executors: HashSet<Name<'s>>,
    at_once: HashSet<Name<'s>>,
}

/// The functions that are certainly called so, with the name each is given by,
/// by the call they are given to.
pub(super) fn waited<'t>(
    root: Node<'t>,
    source: &str,
    family: Family,
) -> HashMap<usize, Vec<(Node<'t>, String)>> {
    let words: &[&str] = match family {
        Family::Python => &[
            ".submit(",
            ".map(",
            "to_thread(",
            "run_in_executor(",
            "_async(",
            "map(",
            "partial(",
        ],
        Family::Java | Family::Kotlin => &["submit(", "Async(", ".then"],
        Family::CSharp => &["Select(", "Task.Run(", "StartNew("],
        _ => &[],
    };
    if !words.iter().any(|w| source.contains(w)) {
        return HashMap::new();
    }
    let mut r = Reader::default();
    let start = At {
        within: root.id(),
        flow: Flow::default(),
        parts: Rc::default(),
    };
    crate::walk::preorder_with(root, start, |n, at| {
        let flow = at.parts.iter().find(|(id, _)| *id == n.id());
        let flow = flow.map_or_else(|| at.flow.clone(), |(_, f)| f.clone());
        let within = match n.kind() {
            "function_definition"
            | "method_declaration"
            | "constructor_declaration"
            | "function_declaration"
            | "local_function_statement" => n.id(),
            _ => at.within,
        };
        let (rest, parts) = r.read(n, flow, within, source, family);
        Some(At {
            within,
            flow: rest,
            parts: Rc::new(parts),
        })
    });
    r.settle()
        .into_iter()
        .map(|p| {
            // `submit(partial(check, 3))`
            let given = p
                .given
                .into_iter()
                .map(|g| of_partial(g, source).unwrap_or(g));
            let given = given.filter_map(|g| Some((g, named(g, source)?)));
            (p.call.id(), given.collect())
        })
        .collect()
}

/// The function called, its last name, and the object it is a method of.
fn callee<'t, 's>(call: Node<'t>, source: &'s str) -> Option<(&'s str, Option<Node<'t>>)> {
    if call.kind() == "method_invocation" {
        let name = call.child_by_field_name("name")?;
        return Some((node_text(name, source), call.child_by_field_name("object")));
    }
    let f = call
        .child_by_field_name("function")
        .or_else(|| call.named_child(0))?;
    match f.kind() {
        "identifier" | "simple_identifier" => Some((node_text(f, source), None)),
        "attribute" | "member_access_expression" | "navigation_expression" => {
            let mut w = f.walk();
            let last = f.named_children(&mut w).last()?;
            Some((node_text(last, source).trim(), f.named_child(0)))
        }
        _ => None,
    }
}

/// The variables that a pattern binds.
fn bound<'s>(left: Node<'_>, source: &'s str) -> Vec<&'s str> {
    let is = |n: Node<'_>| matches!(n.kind(), "identifier" | "simple_identifier");
    if is(left) {
        return vec![node_text(left, source)];
    }
    let mut w = left.walk();
    match left.kind() {
        "pattern_list"
        | "tuple_pattern"
        | "list_pattern"
        | "variable_declaration"
        | "tuple_expression" => left
            .named_children(&mut w)
            .filter(|c| is(*c))
            .map(|c| node_text(c, source))
            .collect(),
        _ => Vec::new(),
    }
}

impl<'t, 's> Reader<'t, 's> {
    /// Reads `n`, whose value goes to `flow`: where the values of its children
    /// go, but for the ones named.
    #[allow(clippy::type_complexity)]
    fn read(
        &mut self,
        n: Node<'t>,
        flow: Flow<'s>,
        within: usize,
        source: &'s str,
        family: Family,
    ) -> (Flow<'s>, Vec<(usize, Flow<'s>)>) {
        let nowhere = Flow::default();
        let done = |done| Flow { done, into: None };
        let into = |names: Vec<&'s str>, done| Flow {
            done,
            into: (!names.is_empty()).then(|| Rc::new(names)),
        };
        let part = |field: &str| n.child_by_field_name(field);
        match n.kind() {
            "identifier" | "simple_identifier" => {
                let me = (within, node_text(n, source));
                if flow.done != 0 {
                    *self.done.entry(me).or_default() |= flow.done;
                }
                for v in flow.into.iter().flat_map(|v| v.iter()) {
                    self.holds.entry((within, v)).or_default().push(me);
                }
                (nowhere, Vec::new())
            }
            "parenthesized_expression"
            | "list"
            | "tuple"
            | "set"
            | "list_splat"
            | "dictionary"
            | "pair"
            | "argument_list"
            | "argument"
            | "value_arguments"
            | "value_argument"
            | "cast_expression"
            | "array_initializer"
            | "initializer_expression"
            | "implicit_array_creation_expression"
            | "array_creation_expression"
            | "collection_expression"
            | "expression_element" => (flow, Vec::new()),
            // What `gather(…, return_exceptions=True)` and `wait(…)` keep is
            // seen where the results are read.
            "await"
                if n.named_child(0).is_some_and(|of| {
                    crate::analyzer::pools::keeps_failures(of, source).is_some()
                }) =>
            {
                (flow, Vec::new())
            }
            "await" | "await_expression" => (done(AWAITED), Vec::new()),
            "assignment" | "assignment_expression" => {
                let names = part("left").map_or(Vec::new(), |l| bound(l, source));
                if let Some(r) = part("right") {
                    self.note_executor(&names, r, within, source);
                    return (nowhere, vec![(r.id(), into(names, 0))]);
                }
                (nowhere, Vec::new())
            }
            "as_pattern" => {
                if let (Some(value), Some(target)) = (n.named_child(0), part("alias")) {
                    let name = target.named_child(0).unwrap_or(target);
                    self.note_executor(&bound(name, source), value, within, source);
                }
                (nowhere, Vec::new())
            }
            "variable_declarator" => {
                let name = part("name").or_else(|| n.named_child(0));
                let names = name.map_or(Vec::new(), |l| bound(l, source));
                let last = n.named_child_count().saturating_sub(1);
                let value = part("value").or_else(|| n.named_child(last));
                let value = value.filter(|v| name.is_none_or(|l| l.id() != v.id()));
                let parts = value.map(|v| (v.id(), into(names, 0)));
                (nowhere, parts.into_iter().collect())
            }
            "property_declaration" => {
                let mut w = n.walk();
                let name = n
                    .named_children(&mut w)
                    .find(|c| c.kind() == "variable_declaration");
                let names = name.map_or(Vec::new(), |l| bound(l, source));
                (into(names, 0), Vec::new())
            }
            "for_statement" | "foreach_statement" | "enhanced_for_statement" | "for_in_clause" => {
                let of = part("left").or_else(|| part("name"));
                let names = of.map_or(Vec::new(), |l| bound(l, source));
                let from = part("right").or_else(|| part("value"));
                // A generator takes nothing until it is read.
                let takes = match n.kind() == "for_in_clause" {
                    true => flow.done & TAKEN,
                    false => TAKEN,
                };
                let parts = from.map(|f| (f.id(), into(names, takes)));
                (nowhere, parts.into_iter().collect())
            }
            "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression" => {
                let lazy = n.kind() == "generator_expression";
                let body = part("body").map(|b| (b.id(), flow.clone()));
                let clauses = done(if lazy { flow.done & TAKEN } else { TAKEN });
                (clauses, body.into_iter().collect())
            }
            // `a.b` as the callee of `a.b(…)`: where that lets `a` go.
            "attribute" | "navigation_expression" => {
                let of = n.named_child(0).map(|o| (o.id(), flow));
                (nowhere, of.into_iter().collect())
            }
            "member_access_expression"
                if part("name").is_some_and(|m| node_text(m, source) == "Result") =>
            {
                (done(ASKED | AWAITED), Vec::new())
            }
            "member_access_expression" => {
                let of = n.named_child(0).map(|o| (o.id(), flow));
                (nowhere, of.into_iter().collect())
            }
            "call" | "method_invocation" | "invocation_expression" | "call_expression" => {
                self.call(n, flow, within, source, family)
            }
            _ => (nowhere, Vec::new()),
        }
    }

    /// `with ThreadPoolExecutor() as pool`, `pool = Pool(4)`
    fn note_executor(&mut self, names: &[&'s str], value: Node<'_>, within: usize, source: &str) {
        let made = (value.kind() == "call")
            .then(|| callee(value, source))
            .flatten()
            .map_or("", |(f, _)| f);
        let kept = match made {
            m if m.ends_with("Executor") => &mut self.executors,
            "Pool" | "ThreadPool" => &mut self.at_once,
            _ => return,
        };
        kept.extend(names.iter().map(|v| (within, *v)));
    }

    #[allow(clippy::type_complexity)]
    fn call(
        &mut self,
        n: Node<'t>,
        flow: Flow<'s>,
        within: usize,
        source: &'s str,
        family: Family,
    ) -> (Flow<'s>, Vec<(usize, Flow<'s>)>) {
        let nowhere = Flow::default();
        let asked = |done| Flow { done, into: None };
        let args = arguments(n);
        let list = n.child_by_field_name("arguments").or_else(|| {
            let mut w = n.walk();
            n.named_children(&mut w)
                .find(|c| c.kind() == "value_arguments")
        });
        let Some((name, object)) = callee(n, source) else {
            // `partial(check, 3)()`
            let f = n.child_by_field_name("function");
            if let Some(f) = f.filter(|f| f.kind() == "call" && family == Family::Python)
                && let Some(g) = of_partial(f, source)
            {
                self.pool(n, vec![g], 0, &flow, within);
            }
            return (nowhere, Vec::new());
        };
        // To the arguments, and to the object it is a method of.
        let on = |args: Flow<'s>, object_to: Flow<'s>| {
            let list = list.map(|l| (l.id(), args));
            let mut parts: Vec<_> = list.into_iter().collect();
            if object.is_some() {
                // `a.b` of `a.b(…)` is a node of its own.
                let of = match n.kind() {
                    "method_invocation" => object,
                    _ => n
                        .child_by_field_name("function")
                        .or_else(|| n.named_child(0)),
                };
                parts.extend(of.map(|o| (o.id(), object_to)));
            }
            (Flow::default(), parts)
        };
        let first = || args.first().copied().into_iter().collect::<Vec<_>>();
        let var = object.filter(|o| matches!(o.kind(), "identifier" | "simple_identifier"));
        let var = var.map(|o| (within, node_text(o, source)));
        match family {
            Family::Python => {
                let text = || node_text(n, source);
                match name {
                    "result" | "get" if object.is_some() => on(nowhere, asked(ASKED)),
                    "submit" if object.is_some() => {
                        self.pool(n, first(), ASKED, &flow, within);
                        (nowhere, Vec::new())
                    }
                    "apply_async" | "map_async" | "starmap_async" => {
                        self.pool(n, first(), ASKED, &flow, within);
                        (nowhere, Vec::new())
                    }
                    "map" | "starmap" | "imap" | "imap_unordered" if var.is_some() => {
                        let var = var.unwrap_or_default();
                        let whole = matches!(name, "map" | "starmap");
                        if self.at_once.contains(&var) {
                            self.pool(n, first(), if whole { 0 } else { TAKEN }, &flow, within);
                        } else if self.executors.contains(&var) {
                            self.pool(n, first(), TAKEN, &flow, within);
                        }
                        (nowhere, Vec::new())
                    }
                    "to_thread" => {
                        self.pool(n, first(), AWAITED | ASKED, &flow, within);
                        (nowhere, Vec::new())
                    }
                    "run_in_executor" => {
                        let second = args.get(1).copied().into_iter().collect();
                        self.pool(n, second, AWAITED | ASKED, &flow, within);
                        (nowhere, Vec::new())
                    }
                    "list" | "tuple" | "set" | "sorted" | "sum" | "deque" | "dict"
                        if object.is_none() =>
                    {
                        let done = flow.done | TAKEN;
                        on(Flow { done, ..flow }, nowhere)
                    }
                    "as_completed" | "enumerate" | "reversed" | "iter" | "tqdm" | "wait"
                    | "shield" | "wait_for" | "create_task" | "ensure_future" => on(flow, nowhere),
                    "gather" if !text().contains("return_exceptions") => on(flow, nowhere),
                    "run" | "run_until_complete" if object.is_some() => on(asked(AWAITED), nowhere),
                    "append" | "add" if var.is_some() => {
                        let list = var.map(|(_, v)| Rc::new(vec![v]));
                        on(
                            Flow {
                                done: 0,
                                into: list,
                            },
                            nowhere,
                        )
                    }
                    "items" | "keys" | "values" => on(nowhere, flow),
                    _ => (nowhere, Vec::new()),
                }
            }
            Family::Java | Family::Kotlin => match name {
                "get" | "join" | "resultNow" => on(nowhere, asked(ASKED)),
                "submit" | "runAsync" | "supplyAsync" => {
                    self.pool(n, first(), ASKED, &flow, within);
                    (nowhere, Vec::new())
                }
                "thenAccept" | "thenApply" | "thenRun" | "thenCompose" | "thenAcceptAsync"
                | "thenApplyAsync" | "thenRunAsync" | "thenComposeAsync" => {
                    self.pool(n, first(), ASKED, &flow, within);
                    on(nowhere, flow)
                }
                "whenComplete" | "orTimeout" => on(nowhere, flow),
                "allOf" | "of" | "asList" | "listOf" | "arrayOf" => on(flow, nowhere),
                "add" if var.is_some() => {
                    let list = var.map(|(_, v)| Rc::new(vec![v]));
                    on(
                        Flow {
                            done: 0,
                            into: list,
                        },
                        nowhere,
                    )
                }
                _ => (nowhere, Vec::new()),
            },
            Family::CSharp => {
                let waits = asked(ASKED | AWAITED);
                match name {
                    "Wait" | "GetResult" => on(nowhere, waits),
                    "GetAwaiter" | "ConfigureAwait" | "ToArray" | "ToList" | "WaitAsync" => {
                        on(nowhere, flow)
                    }
                    "WhenAll" => on(flow, nowhere),
                    "WaitAll" => on(waits, nowhere),
                    "Select" => {
                        self.pool(n, first(), AWAITED, &flow, within);
                        (nowhere, Vec::new())
                    }
                    "Run" | "StartNew"
                        if object.is_some_and(|o| node_text(o, source).contains("Task")) =>
                    {
                        self.pool(n, first(), AWAITED, &flow, within);
                        (nowhere, Vec::new())
                    }
                    "Add" if var.is_some() => {
                        let list = var.map(|(_, v)| Rc::new(vec![v]));
                        on(
                            Flow {
                                done: 0,
                                into: list,
                            },
                            nowhere,
                        )
                    }
                    _ => (nowhere, Vec::new()),
                }
            }
            _ => (nowhere, Vec::new()),
        }
    }

    fn pool(
        &mut self,
        call: Node<'t>,
        given: Vec<Node<'t>>,
        needs: u8,
        flow: &Flow<'s>,
        within: usize,
    ) {
        let into = flow.into.iter().flat_map(|v| v.iter());
        self.pools.push(Pool {
            call,
            given,
            needs,
            done: flow.done,
            into: into.map(|v| (within, *v)).collect(),
        });
    }

    /// The calls that are waited for.
    fn settle(mut self) -> Vec<Pool<'t, 's>> {
        let mut todo: Vec<Name<'s>> = self.done.keys().copied().collect();
        while let Some(v) = todo.pop() {
            let done = self.done.get(&v).copied().unwrap_or(0);
            for of in self.holds.get(&v).into_iter().flatten() {
                let has = self.done.entry(*of).or_default();
                if *has | done != *has {
                    *has |= done;
                    todo.push(*of);
                }
            }
        }
        let done = self.done;
        self.pools.retain(|p| {
            let all = p.into.iter().filter_map(|v| done.get(v));
            p.needs == 0 || all.fold(p.done, |a, b| a | b) & p.needs != 0
        });
        self.pools
    }
}

/// `check` of `partial(check, 3)`.
fn of_partial<'t>(call: Node<'t>, source: &str) -> Option<Node<'t>> {
    let (name, _) = callee(call, source).filter(|_| call.kind() == "call")?;
    (name == "partial")
        .then(|| arguments(call).first().copied())
        .flatten()
}
