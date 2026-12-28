//! Go and Rust: functions that give back a function.
//!
//! What such a function checks in the closure it gives back
//! (`func pays(want int) func(*testing.T)`) is checked where that is called.
//! A call whose value goes on, into `t.Run`, a variable that is used or the
//! caller's own result, counts as one that checks. One whose value is dropped
//! runs only what the function does before it gives the closure back.

use crate::analyzer::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

type Span = (usize, usize);

/// The only one of a list: Go has lists of names and of values.
fn only(n: Node<'_>) -> Option<Node<'_>> {
    match n.kind() {
        "expression_list" => n.named_child(0).filter(|_| n.named_child_count() == 1),
        _ => Some(n),
    }
}

/// What runs only when the value is called that the function with this body
/// gives back: closures, and in Rust, which gives back the last expression of
/// a body, the blocks that are `async`.
pub(crate) fn closures<'t>(body: Node<'t>, source: &str, rust: bool) -> Vec<Span> {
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
    let mut any = false;
    preorder(body, |n, _| {
        let part = |field: &str| n.child_by_field_name(field);
        let mut keep = |name: Option<Node<'t>>, value: Option<Node<'t>>| {
            if let (Some(name), Some(value)) = (name.and_then(only), value.and_then(only))
                && is_closure(value)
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
        any |= is_closure(n);
        // What a closure returns is not what the function does.
        match is_closure(n) || n.kind() == "function_item" {
            true => Visit::Skip,
            false => Visit::Descend,
        }
    });
    if !any {
        return Vec::new();
    }
    if rust {
        values.push(body);
    }
    let mut out = Vec::new();
    while let Some(n) = values.pop() {
        let mut w = n.walk();
        match n.kind() {
            _ if is_closure(n) => out.push((n.start_byte(), n.end_byte())),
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
                let name = text(f).rsplit("::").next().unwrap_or("");
                if matches!(name, "new" | "from" | "pin" | "Some" | "Ok" | "Err") {
                    values.extend(n.child_by_field_name("arguments"));
                }
                let on = f.child_by_field_name("value");
                values.extend(on.filter(|_| f.kind() == "field_expression"));
            }
            "function_item" | "await_expression" => {}
            _ => values.extend(n.named_children(&mut w)),
        }
    }
    out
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
            let at = (value.start_byte(), value.end_byte());
            match (value.kind(), into) {
                ("call_expression", "_") => _ = out.insert(at),
                ("call_expression", name) => {
                    let name = name.strip_prefix("mut ").unwrap_or(name).trim();
                    names.kept.entry(name).or_default().push(at);
                }
                // `_ = check` is no use of it.
                ("identifier", "_") => *names.uses.entry(text(value)).or_default() -= 1,
                _ => {}
            }
        }
        Visit::Descend
    });
    names.settle(&mut out);
    out
}

/// The variables of a function that hold what a call gave, and how often each
/// name stands in it.
#[derive(Default)]
struct Names<'s> {
    kept: HashMap<&'s str, Vec<Span>>,
    uses: HashMap<&'s str, isize>,
}

impl Names<'_> {
    fn settle(self, out: &mut HashSet<Span>) {
        for (name, calls) in self.kept {
            let uses = self.uses.get(name).copied().unwrap_or_default();
            if uses <= calls.len() as isize {
                out.extend(calls);
            }
        }
    }
}
