//! Go and Rust: functions that give back a function.
//!
//! What such a function checks in the closure it gives back
//! (`func pays(want int) func(*testing.T)`) is checked where that is called.
//! A call whose value goes on, into `t.Run`, a variable that is used or the
//! caller's own result, counts as one that checks. One whose value is dropped,
//! alone or in a list that nobody uses, runs only what the function does before
//! it gives the closure back; so does one of a function that gives back what
//! another such function gave it.

use super::helpers::as_written;
use crate::analyzer::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeSet, HashMap, HashSet};
use tree_sitter::Node;

type Span = (usize, usize);

/// The only one of a list: Go has lists of names and of values.
fn only(n: Node<'_>) -> Option<Node<'_>> {
    match n.kind() {
        "expression_list" => n.named_child(0).filter(|_| n.named_child_count() == 1),
        _ => Some(n),
    }
}

/// What a function gives back.
pub(crate) struct Given {
    /// What runs only when that is called: closures, and in Rust the blocks
    /// that are `async`.
    pub closures: Vec<Span>,
    /// The functions, as written, that give what it gives back.
    pub calls: BTreeSet<String>,
}

/// What the function with this body gives back. In Rust that is also the last
/// expression of the body.
pub(crate) fn given<'t>(body: Node<'t>, source: &str, rust: bool) -> Given {
    let is_closure = |n: Node<'_>| {
        matches!(
            n.kind(),
            "func_literal" | "closure_expression" | "async_block"
        )
    };
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut values: Vec<Node<'_>> = Vec::new();
    // `check := func(…) { … }`, given back by its name.
    let mut named: HashMap<&str, Vec<Node<'t>>> = HashMap::new();
    preorder(body, |n, _| {
        let part = |field: &str| n.child_by_field_name(field);
        let mut keep = |name: Option<Node<'t>>, value: Option<Node<'t>>| {
            if let (Some(name), Some(value)) = (name.and_then(only), value.and_then(only))
                && (is_closure(value) || value.kind() == "call_expression")
            {
                named.entry(text(name)).or_default().push(value);
            }
        };
        match n.kind() {
            "return_statement" | "return_expression" => values.extend(n.named_child(0)),
            "short_var_declaration" | "assignment_statement" => keep(part("left"), part("right")),
            "let_declaration" => keep(part("pattern"), part("value")),
            _ => {}
        }
        // What a closure returns is not what the function does.
        match is_closure(n) || n.kind() == "function_item" {
            true => Visit::Skip,
            false => Visit::Descend,
        }
    });
    if rust {
        values.push(body);
    }
    let (mut closures, mut calls) = (Vec::new(), BTreeSet::new());
    while let Some(n) = values.pop() {
        let mut w = n.walk();
        match n.kind() {
            _ if is_closure(n) => closures.push((n.start_byte(), n.end_byte())),
            "identifier" => values.extend(named.remove(text(n)).into_iter().flatten()),
            "block" => {
                let last = n.named_children(&mut w).filter(|c| !c.is_extra()).last();
                values.extend(last.filter(|l| !text(*l).ends_with(';')));
            }
            // `Box::new(move || …)`, `Some(…)`; and `async { … }.boxed()`.
            "call_expression" => {
                let Some(f) = n.child_by_field_name("function") else {
                    continue;
                };
                match wraps(text(f)) {
                    true => values.extend(n.child_by_field_name("arguments")),
                    false => {
                        let f = as_written(text(f));
                        calls.extend(f.split("::<").next().map(str::to_string));
                    }
                }
                let on = f.child_by_field_name("value");
                values.extend(on.filter(|_| f.kind() == "field_expression"));
            }
            "function_item" | "await_expression" => {}
            _ => values.extend(n.named_children(&mut w)),
        }
    }
    Given { closures, calls }
}

/// Whether a function of the library keeps what it is given: `Box::new`.
fn wraps(callee: &str) -> bool {
    let name = callee.rsplit("::").next().unwrap_or("");
    matches!(name, "new" | "from" | "pin" | "Some" | "Ok" | "Err")
}

/// The calls whose values a value is made of: of `[]check{pays(6), pays(7)}`
/// both, of `Some(mk(2))` that in it as well.
fn parts<'t>(value: Node<'t>, source: &str, out: &mut Vec<Node<'t>>) {
    let mut left = vec![value];
    while let Some(n) = left.pop() {
        let mut w = n.walk();
        match n.kind() {
            "call_expression" => {
                out.push(n);
                let f = n.child_by_field_name("function");
                if f.is_some_and(|f| wraps(node_text(f, source).trim())) {
                    left.extend(n.child_by_field_name("arguments"));
                }
            }
            "arguments"
            | "array_expression"
            | "tuple_expression"
            | "reference_expression"
            | "parenthesized_expression"
            | "composite_literal"
            | "literal_value"
            | "literal_element"
            | "keyed_element"
            | "unary_expression" => {
                left.extend(n.named_children(&mut w));
            }
            _ => {}
        }
    }
}

/// The calls in a file of Go or Rust whose value is dropped: a statement of
/// their own, given to `_` or to `drop`, or to a variable that the function
/// around does nothing with.
pub(crate) fn dropped(root: Node<'_>, source: &str) -> HashSet<Span> {
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut out = HashSet::new();
    let mut names = Names::default();
    let mut end = 0;
    preorder(root, |n, _| {
        let part = |field: &str| n.child_by_field_name(field);
        // Another function: the names in it are its own.
        let function = matches!(
            n.kind(),
            "function_item" | "function_declaration" | "method_declaration"
        );
        if function && n.start_byte() >= end {
            end = n.end_byte();
            std::mem::take(&mut names).settle(&mut out);
        }
        let (into, value) = match n.kind() {
            "identifier" => {
                *names.uses.entry(text(n)).or_default() += 1;
                return Visit::Skip;
            }
            "expression_statement" | "defer_statement" | "go_statement" => {
                (Some("_"), n.named_child(0))
            }
            "let_declaration" => (part("pattern").map(text), part("value")),
            "short_var_declaration" | "assignment_statement" => (
                part("left").and_then(only).map(text),
                part("right").and_then(only),
            ),
            "call_expression"
                if part("function").is_some_and(|f| {
                    matches!(text(f), "drop" | "mem::drop" | "std::mem::drop")
                }) =>
            {
                (Some("_"), part("arguments").and_then(|a| a.named_child(0)))
            }
            _ => return Visit::Descend,
        };
        if let (Some(into), Some(value)) = (into, value) {
            let mut calls = Vec::new();
            parts(value, source, &mut calls);
            let calls = calls.iter().map(|c| (c.start_byte(), c.end_byte()));
            match into {
                "_" => out.extend(calls),
                name => {
                    let name = name.strip_prefix("mut ").unwrap_or(name).trim();
                    names.kept.entry(name).or_default().push(calls.collect());
                }
            }
            // `_ = check` is no use of it.
            if (value.kind(), into) == ("identifier", "_") {
                *names.uses.entry(text(value)).or_default() -= 1;
            }
        }
        Visit::Descend
    });
    names.settle(&mut out);
    out
}

/// The variables of a function with the calls that gave their values, for each
/// value, and how often each name stands in it.
#[derive(Default)]
struct Names<'s> {
    kept: HashMap<&'s str, Vec<Vec<Span>>>,
    uses: HashMap<&'s str, isize>,
}

impl Names<'_> {
    fn settle(self, out: &mut HashSet<Span>) {
        for (name, values) in self.kept {
            let uses = self.uses.get(name).copied().unwrap_or_default();
            if uses <= values.len() as isize {
                out.extend(values.into_iter().flatten());
            }
        }
    }
}
