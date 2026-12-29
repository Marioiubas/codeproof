//! C#: calls of methods that return a task, where nothing waits for the task.
//!
//! What fails in an `async` method is kept in the task it returns, so a check
//! in one reaches the test only through what becomes of that task. The rule:
//! such a call checks something where its value, directly or through variables
//! of the same body, is awaited, returned, waited for (`.Wait()`, `.Result`,
//! `.GetAwaiter().GetResult()`) or handed to anything that may do so. It checks
//! nothing where the value is dropped: as a statement, in `_ = …`, in a
//! variable that nobody reads, in a `Task.WhenAll` that is dropped itself.
//! `async void` gives nobody anything to wait for, and so does an `async`
//! lambda that `ForEach` calls. NUnit's `Assert.ThrowsAsync`, `CatchAsync` and
//! `DoesNotThrowAsync` wait themselves and give no task. A method that is not `async`
//! and asserts outside of its lambdas fails where it is called, and is no such
//! method. A local function or an
//! `async` lambda in a variable is read in the same way: what it checks counts
//! where a call of it does.
//!
//! Which methods give a task is known by their names alone, so a call of a
//! library's assertion ([`super::csharp::is_of_library`]) is none of them,
//! whatever methods of that name the project has.

use super::common::{Assertion, ChainMemo, Link};
use super::csharp::{assertion_in, is_of_library};
use super::inert::{Span, callee, short, span};
use super::node_text;
use crate::dataflow::helpers::FileHelpers;
use crate::walk::preorder_with;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// Before the name of an `async void` method in
/// [`crate::dataflow::helpers::FileHelpers::coroutines`].
pub(super) const VOID: &str = "void ";

/// Where a value goes.
#[derive(Clone, Copy)]
enum To<'t> {
    Nowhere,
    /// Into a variable, or a list under that name.
    Kept(&'t str),
    /// To something that waits for it, or may.
    Read,
    /// To an `await` whose own value is dropped.
    Awaited,
}

/// Where the value of a node goes, and those of its children for which that is
/// somewhere else.
type At<'t> = (To<'t>, Vec<(usize, To<'t>)>);

/// Whether a method gives a task, by the type it is declared to return.
pub(super) fn is_task(returns: &str) -> bool {
    let of = returns.split('<').next().unwrap_or(returns).trim();
    matches!(
        of.rsplit(['.', ':']).next().unwrap_or(of),
        "Task" | "ValueTask"
    )
}

/// What to do about the first call in a body whose task is dropped.
pub(super) fn advice(body: Node<'_>, source: &str, helpers: &FileHelpers) -> Option<String> {
    let first = (dropped(body, source, helpers).into_iter()).min_by_key(|d| d.at)?;
    if first.name.is_empty() {
        let why = "; nothing waits for its `async` lambda, so what fails in that is not seen: `await` it, in a `foreach` for each";
        return Some(why.to_string());
    }
    Some(format!(
        "; nothing waits for `{}(…)`, so what fails in it is not seen: {}`await` it",
        super::clip_chars(first.name, 80),
        if first.void {
            "let it return a `Task` and "
        } else {
            ""
        }
    ))
}

/// A call whose task is dropped, or a function in the body all of whose calls
/// are such.
pub(super) struct Dropped<'t> {
    pub at: Span,
    name: &'t str,
    /// It is `async void`.
    void: bool,
}

/// Whether a function takes something and does nothing with it: `t => { }`.
fn ignores(function: Node<'_>, source: &str) -> bool {
    let parts = (
        function.child_by_field_name("parameters"),
        function.child_by_field_name("body"),
    );
    let (Some(given), Some(body)) = parts else {
        return false;
    };
    // `(t, state) => …`: the task is the first.
    let given = node_text(given, source).trim_matches(['(', ')', ' ']);
    let name = given.split(',').next().unwrap_or(given).trim();
    let name = name.rsplit(' ').next().unwrap_or(name);
    let mut words = node_text(body, source).split(|c: char| !c.is_alphanumeric() && c != '_');
    function.kind() == "lambda_expression" && !words.any(|w| w == name)
}

/// `Assert.ThrowsAsync<…>`, in a file with NUnit's `Assert`.
fn nunit_waits(callee: Option<Node<'_>>, name: &str, source: &str) -> bool {
    let of = callee.and_then(|f| f.child_by_field_name("expression"));
    let of = of.map_or("", |of| node_text(of, source).trim());
    matches!(name, "ThrowsAsync" | "CatchAsync" | "DoesNotThrowAsync")
        && of.rsplit(['.', ':']).next() == Some("Assert")
}

/// What of a body gives a task, of the project's or of its own, that is dropped.
pub(super) fn dropped<'t>(
    body: Node<'t>,
    source: &'t str,
    helpers: &FileHelpers,
) -> Vec<Dropped<'t>> {
    let tasks = &helpers.coroutines;
    let part = |n: Node<'t>, field: &str| n.child_by_field_name(field);
    let named = |n: Node<'t>| {
        (n.kind() == "identifier")
            .then(|| short(n, source))
            .flatten()
    };
    // `Check` of `helper.Check<int>`
    let last_name = |f: Node<'t>| {
        // `h?.Check`
        let f = match f.kind() {
            "conditional_access_expression" => {
                let last = f.named_child_count().checked_sub(1);
                last.and_then(|i| f.named_child(i)).unwrap_or(f)
            }
            _ => f,
        };
        let name = part(f, "name").unwrap_or(f);
        let name = short(name, source).unwrap_or("");
        name.split('<').next().unwrap_or(name).trim()
    };
    let memo = ChainMemo::default();
    let mut calls: Vec<(Dropped<'t>, To<'t>)> = Vec::new();
    let of = |n: Node<'t>, name: &'t str, void: bool| Dropped {
        at: span(n),
        name,
        void,
    };
    let is_async = |n: Node<'t>| {
        let mut w = n.walk();
        n.children(&mut w)
            .take_while(|c| c.kind() != "block")
            .any(|c| node_text(c, source) == "async")
    };
    let mut locals: HashSet<&str> = HashSet::new();
    let mut read: HashSet<&str> = HashSet::new();
    // What goes into the first goes where the second does.
    let mut holds: HashMap<&str, Vec<&str>> = HashMap::new();
    // `public void Pays() => CheckAsync();`
    let gives_nothing = |function: Option<Node<'t>>| {
        let ty = function.and_then(|f| part(f, "returns").or_else(|| part(f, "type")));
        ty.is_some_and(|t| node_text(t, source).trim() == "void")
    };
    // `public void Refuses() => Assert.ThrowsAsync<…>(…);`
    let arrow = (body.kind() == "arrow_expression_clause")
        .then(|| body.named_child(0).map(|e| e.id()))
        .flatten();
    let result = |nothing| if nothing { To::Nowhere } else { To::Read };
    let top = match body.kind() {
        "arrow_expression_clause" => result(gives_nothing(body.parent())),
        _ => To::Read,
    };
    let start: At<'t> = (top, Vec::new());
    preorder_with(body, start, |n, (to, parts): &At<'t>| {
        let own = parts.iter().find(|(id, _)| *id == n.id());
        let to = own.map_or(*to, |(_, to)| *to);
        Some(match n.kind() {
            "expression_statement" => (To::Nowhere, Vec::new()),
            "identifier" => {
                match (to, short(n, source)) {
                    (To::Read | To::Awaited, Some(name)) => _ = read.insert(name),
                    (To::Kept(by), Some(name)) => holds.entry(by).or_default().push(name),
                    _ => {}
                }
                (To::Read, Vec::new())
            }
            "assignment_expression" => {
                let (left, right) = (part(n, "left"), part(n, "right"));
                let into = match left.map(|l| (l, named(l))) {
                    Some((_, Some("_"))) => To::Nowhere,
                    Some((_, Some(name))) => To::Kept(name),
                    _ => To::Read,
                };
                let left = left.filter(|l| l.kind() == "identifier");
                let left = left.map(|l| (l.id(), To::Nowhere));
                let right = right.map(|r| (r.id(), into));
                (To::Read, left.into_iter().chain(right).collect())
            }
            "variable_declarator" => {
                let name = part(n, "name").or_else(|| n.named_child(0));
                let Some((at, name)) = name.and_then(|l| Some((l, named(l)?))) else {
                    return Some((To::Read, Vec::new()));
                };
                locals.insert(name);
                (To::Kept(name), vec![(at.id(), To::Nowhere)])
            }
            "foreach_statement" => {
                let (left, right) = (part(n, "left"), part(n, "right"));
                let name = left.and_then(named);
                locals.extend(name);
                let left = left.map(|l| (l.id(), To::Nowhere));
                let right = right.map(|r| (r.id(), name.map_or(To::Read, To::Kept)));
                (To::Read, left.into_iter().chain(right).collect())
            }
            "await_expression" => match to {
                To::Nowhere => (To::Awaited, Vec::new()),
                _ => (To::Read, Vec::new()),
            },
            // The value goes on through these.
            "parenthesized_expression"
            | "cast_expression"
            | "postfix_unary_expression"
            | "checked_expression"
            | "conditional_access_expression"
            | "argument_list"
            | "argument"
            | "equals_value_clause"
            | "array_creation_expression"
            | "implicit_array_creation_expression"
            | "initializer_expression"
            | "collection_expression"
            | "expression_element" => (to, Vec::new()),
            "conditional_expression" => {
                let asked = part(n, "condition").map(|c| (c.id(), To::Read));
                (to, asked.into_iter().collect())
            }
            "binary_expression" if part(n, "operator").is_some_and(|o| o.kind() == "??") => {
                (to, Vec::new())
            }
            // `rows.Select(r => CheckAsync(r))` gives what the lambda does.
            "lambda_expression" => {
                match to {
                    To::Kept(name) if is_async(n) => calls.push((of(n, name, false), to)),
                    To::Nowhere if is_async(n) => calls.push((of(n, "", true), to)),
                    _ => {}
                }
                let body = part(n, "body").filter(|b| b.kind() != "block");
                (To::Read, body.map(|b| (b.id(), to)).into_iter().collect())
            }
            "local_function_statement" => {
                let void = gives_nothing(Some(n));
                let arrow = part(n, "body").map(|b| (b.id(), result(void)));
                let ty = part(n, "type").map_or("", |t| node_text(t, source).trim());
                if let Some(name) = part(n, "name").and_then(named) {
                    if void && is_async(n) {
                        calls.push((of(n, name, true), To::Nowhere));
                    } else if is_task(ty) {
                        locals.insert(name);
                        calls.push((of(n, name, false), To::Kept(name)));
                    }
                }
                let own = part(n, "name").map(|n| (n.id(), To::Nowhere));
                (To::Read, own.into_iter().chain(arrow).collect())
            }
            "arrow_expression_clause" => (to, Vec::new()),
            // `t.Result`; the object of a call is told apart below.
            "member_access_expression" => {
                let name = part(n, "name").map_or("", |m| node_text(m, source));
                let waits = matches!(name, "Result" | "Exception");
                (if waits { To::Read } else { to }, Vec::new())
            }
            "invocation_expression" => {
                let f = callee(n);
                let name = f.map_or("", last_name);
                let object = f.filter(|f| f.kind() == "member_access_expression");
                let object = object.and_then(|f| part(f, "expression"));
                let first = || part(n, "arguments")?.named_child(0)?.named_child(0);
                // `Assert.Contains(…)` in a project with a `Contains` of its
                // own that gives a task.
                let library = is_of_library(n, source, &memo);
                let whole = f.map_or("", |f| node_text(f, source));
                // `await h?.Self()?.Check()` is read as `(await h)?.…`.
                let waits = f.is_some_and(|f| {
                    f.kind() == "conditional_access_expression"
                        && memo.resolve(2, f, |c| match (c.kind(), c.named_child(0)) {
                            ("await_expression", _) => Link::Done(true),
                            (
                                "conditional_access_expression"
                                | "invocation_expression"
                                | "member_access_expression",
                                Some(on),
                            ) => Link::Next(on),
                            _ => Link::Done(false),
                        })
                });
                let to = if waits { To::Read } else { to };
                if !library && tasks.contains(name) {
                    calls.push((of(n, whole, false), to));
                } else if !library && tasks.contains(&format!("{VOID}{name}")) {
                    calls.push((of(n, whole, true), To::Nowhere));
                } else if let To::Nowhere = to
                    && arrow == Some(n.id())
                    && name.ends_with("Async")
                    && !(helpers.records_failures && nunit_waits(f, name, source))
                    && matches!(assertion_in(n, source, &memo), Assertion::Yes)
                {
                    calls.push((of(n, whole, false), to));
                }
                let list = object.and_then(named);
                let (on, given) = match (name, object.is_some()) {
                    // `Check(6).ContinueWith(t => { })`: nobody asks how it went.
                    ("ContinueWith", true) if first().is_some_and(|f| ignores(f, source)) => {
                        (To::Nowhere, To::Read)
                    }
                    // Of `WhenAny` it is the task that was over first.
                    ("Unwrap", true) if matches!(to, To::Awaited) => (To::Read, To::Read),
                    (
                        "ConfigureAwait" | "GetAwaiter" | "AsTask" | "WaitAsync" | "Preserve"
                        | "Unwrap" | "ContinueWith" | "ToArray" | "ToList" | "ToImmutableArray",
                        true,
                    ) => (to, To::Read),
                    ("WhenAll", _) => (To::Read, to),
                    // It gives the first that is over, however that ended.
                    ("WhenAny", _) if matches!(to, To::Awaited | To::Nowhere) => {
                        (To::Read, To::Nowhere)
                    }
                    ("Select", true) => (to, to),
                    // It drops what each call gives; one that is awaited is
                    // the project's.
                    ("ForEach", true) if matches!(to, To::Awaited) => (To::Read, To::Read),
                    ("ForEach", true) => (To::Read, To::Nowhere),
                    ("Add" | "Enqueue" | "Push" | "AddRange", true) => match list {
                        Some(list) => (To::Nowhere, To::Kept(list)),
                        None => (To::Read, To::Read),
                    },
                    // `check();`, of a lambda in a variable.
                    (_, false) => (to, To::Read),
                    _ => (To::Read, To::Read),
                };
                let f = f.map(|f| (f.id(), on));
                let args = part(n, "arguments").map(|a| (a.id(), given));
                (To::Read, f.into_iter().chain(args).collect())
            }
            _ => (To::Read, Vec::new()),
        })
    });
    // A field may be awaited by another method.
    read.extend(holds.keys().filter(|k| !locals.contains(*k)));
    let mut todo: Vec<&str> = read.iter().copied().collect();
    while let Some(name) = todo.pop() {
        for of in holds.remove(name).unwrap_or_default() {
            if read.insert(of) {
                todo.push(of);
            }
        }
    }
    calls
        .into_iter()
        .filter(|(_, to)| match to {
            To::Nowhere => true,
            To::Kept(name) => locals.contains(name) && !read.contains(name),
            To::Read | To::Awaited => false,
        })
        .map(|(call, _)| call)
        .collect()
}
