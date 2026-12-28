//! What a `try` tells the test: a variable whose value after the `try` ran
//! through differs from its value after a handler ran (`thrown = true`,
//! `err = e`) says whether the calls in the `try` threw. Asserting on it
//! checks them, although only literals are ever assigned to it.
//!
//! A flag set the same way on both paths, or after the `try`, or in a `try`
//! that always throws by itself, says nothing.

use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::BTreeMap;
use tree_sitter::Node;

/// The last value assigned to each variable, as written.
pub(super) type Written<'a> = BTreeMap<&'a str, &'a str>;

fn is_function(kind: &str) -> bool {
    matches!(
        kind,
        "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "method_definition"
            | "lambda_expression"
            | "class_body"
    )
}

/// The plain assignments under a node, outside nested functions.
fn assignments<'a>(node: Node<'a>, source: &'a str) -> Vec<(&'a str, Node<'a>)> {
    let mut out = Vec::new();
    preorder(node, |n, _| {
        if is_function(n.kind()) {
            return Visit::Skip;
        }
        if n.kind() == "assignment_expression"
            && let (Some(left), Some(right)) = (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            )
            && left.kind() == "identifier"
        {
            out.push((node_text(left, source).trim(), right));
        }
        Visit::Descend
    });
    out
}

/// The variables that something is added to under a node after `from`:
/// `seen.push("ok")`, `n += 1`.
fn added<'a>(node: Node<'a>, source: &'a str, from: usize) -> Vec<&'a str> {
    let mut out = Vec::new();
    preorder(node, |n, _| {
        if is_function(n.kind()) {
            return Visit::Skip;
        }
        let place = match n.kind() {
            "augmented_assignment_expression" => n.child_by_field_name("left"),
            "update_expression" => n.child_by_field_name("argument"),
            "call_expression" => n
                .child_by_field_name("function")
                .filter(|f| {
                    f.child_by_field_name("property")
                        .is_some_and(|p| super::ts::MUTATORS.contains(&node_text(p, source)))
                })
                .and_then(|f| f.child_by_field_name("object")),
            _ => None,
        };
        let place = place.filter(|p| p.kind() == "identifier" && p.start_byte() > from);
        out.extend(place.map(|p| node_text(p, source).trim()));
        Visit::Descend
    });
    out
}

/// The variables that tell how a `try` statement ended, given the values
/// they had before it.
pub(super) fn told<'a>(
    try_statement: Node<'a>,
    source: &'a str,
    before: &Written<'a>,
) -> Vec<&'a str> {
    let Some(body) = try_statement.child_by_field_name("body") else {
        return Vec::new();
    };
    let mut handlers = Vec::new();
    let mut settled: Vec<&str> = Vec::new();
    let mut w = try_statement.walk();
    for c in try_statement.named_children(&mut w) {
        match c.kind() {
            "catch_clause" => handlers.push(c),
            // What a `finally` sets is set either way.
            "finally_clause" => settled.extend(assignments(c, source).iter().map(|a| a.0)),
            _ => {}
        }
    }
    let mut first_call = None;
    preorder(body, |n, _| {
        if matches!(
            n.kind(),
            "call_expression"
                | "new_expression"
                | "method_invocation"
                | "object_creation_expression"
        ) {
            first_call = Some(n.start_byte());
            return Visit::Stop;
        }
        Visit::Descend
    });
    let Some(first_call) = first_call else {
        return Vec::new();
    };
    let throws = |block: Node<'_>| {
        let mut w = block.walk();
        block
            .named_children(&mut w)
            .any(|s| s.kind() == "throw_statement")
    };
    let always_throws = throws(body);
    // The values when the first call is made, and when the body is through.
    let mut at_call: Written<'a> = Written::new();
    let mut through: Written<'a> = Written::new();
    for (name, value) in assignments(body, source) {
        let text = node_text(value, source).trim();
        if value.end_byte() <= first_call {
            at_call.insert(name, text);
        }
        through.insert(name, text);
    }
    let mut out = Vec::new();
    if !handlers.is_empty() {
        out.extend(added(body, source, first_call));
        out.extend(handlers.iter().flat_map(|h| added(*h, source, 0)));
        out.sort_unstable();
        out.dedup();
    }
    for handler in handlers {
        let Some(block) = handler.child_by_field_name("body") else {
            continue;
        };
        // The test does not get past it.
        if throws(block) {
            continue;
        }
        // `catch (e)`, `catch (IOException e)`.
        let mut w = handler.walk();
        let caught = handler
            .named_children(&mut w)
            .find(|c| matches!(c.kind(), "identifier" | "catch_formal_parameter"))
            .map(|c| c.child_by_field_name("name").unwrap_or(c))
            .map_or("", |c| node_text(c, source).trim());
        let mut handled: BTreeMap<&str, Node<'_>> = BTreeMap::new();
        handled.extend(assignments(block, source));
        for name in handled.keys().chain(through.keys()) {
            let start = at_call.get(name).or_else(|| before.get(name)).copied();
            let normal = through.get(name).copied().or(start);
            let failed = handled
                .get(name)
                .map(|v| node_text(*v, source).trim())
                .or(start);
            // `msg = e.getMessage()`: what was thrown, whoever threw it.
            let tells_what = !caught.is_empty()
                && handled.get(name).is_some_and(|v| {
                    node_text(*v, source)
                        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                        .any(|t| t == caught)
                });
            if (normal != failed && !always_throws || tells_what)
                && !settled.contains(name)
                && !out.contains(name)
            {
                out.push(*name);
            }
        }
    }
    out
}
