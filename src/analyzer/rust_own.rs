//! Rust: assertions of a library that say nothing of the code under test.
//!
//! What a library's `assert_…` looks at is not known, so its arguments are
//! judged as those of `assert_eq!`: it checks something where one of them may
//! come from the code. It checks nothing where it is given no value at all
//! (`assert_send::<Order>()`), twice the same, or only values that the test
//! made itself: literals, and locals that hold nothing else.

use super::inert::{Span, span};
use super::node_text;
use crate::dataflow::assertion::{Family, is_tautological};
use crate::dataflow::helpers::FileHelpers;
use crate::walk::{Visit, preorder};
use std::collections::HashMap;
use tree_sitter::Node;

/// The calls in `body` of an assertion of a library's that check nothing.
pub(super) fn empty_checks(body: Node<'_>, source: &str, helpers: &FileHelpers) -> Vec<Span> {
    if helpers.crates.is_empty() {
        return Vec::new();
    }
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut calls = Vec::new();
    // The names that are given a value, and by what: `None` for something
    // that is not read.
    let mut given: Vec<(&str, Option<Node<'_>>)> = Vec::new();
    preorder(body, |n, _| {
        let part = |field: &str| n.child_by_field_name(field);
        let mut bind = |names: Option<Node<'_>>, value| {
            let Some(names) = names else { return };
            preorder(names, |c, _| {
                if c.kind() == "identifier" {
                    given.push((node_text(c, source), value));
                }
                Visit::Descend
            });
        };
        match n.kind() {
            "let_declaration" | "for_expression" => bind(part("pattern"), part("value")),
            "const_item" | "static_item" => bind(part("name"), part("value")),
            "let_condition" | "match_arm" => bind(part("pattern"), None),
            "assignment_expression" | "compound_assignment_expr" => {
                bind(part("left"), part("right"));
            }
            "reference_expression" if has_mut(n) => bind(part("value"), None),
            "call_expression" => {
                let f = part("function");
                if let Some(f) = f
                    && helpers.is_library_assertion(text(f))
                    && helpers.verdict(n).is_none()
                {
                    calls.push(n);
                }
                // `rows.push(refund(10, 4))`
                let method = f.and_then(called_method);
                if let Some((on, name)) = method
                    && !leaves(text(name))
                {
                    bind(Some(on), None);
                }
            }
            _ => {}
        }
        Visit::Descend
    });
    if calls.is_empty() {
        return Vec::new();
    }
    // What is lost to something else at one place is so at every other.
    let mut own: HashMap<&str, bool> = HashMap::new();
    for (name, _) in given.iter().filter(|(_, v)| v.is_none()) {
        own.insert(name, false);
    }
    for (name, value) in given {
        let Some(value) = value else { continue };
        let is = own.get(name) != Some(&false) && is_own(value, source, &own);
        own.insert(name, is);
    }
    let nothing = |call: &Node<'_>| {
        let Some(args) = call.child_by_field_name("arguments") else {
            return false;
        };
        let mut w = args.walk();
        let mut values = args.named_children(&mut w).filter(|a| !a.is_extra());
        values.all(|a| is_own(a, source, &own))
            || is_tautological(Family::Rust, &format!("assert_eq!{}", text(args)))
    };
    calls
        .iter()
        .filter(|c| nothing(c))
        .map(|c| span(*c))
        .collect()
}

fn has_mut(n: Node<'_>) -> bool {
    let mut w = n.walk();
    n.children(&mut w).any(|c| c.kind() == "mutable_specifier")
}

/// The receiver and the name of the method that a call names.
fn called_method(function: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    let f = match function.kind() {
        "generic_function" => function.child_by_field_name("function")?,
        _ => function,
    };
    let of = f.child_by_field_name("value")?;
    f.child_by_field_name("field").map(|name| (of, name))
}

/// A method that changes nothing, and gives what was there.
fn leaves(method: &str) -> bool {
    matches!(
        method,
        "as_ref"
            | "as_slice"
            | "as_str"
            | "clone"
            | "cloned"
            | "copied"
            | "enumerate"
            | "into"
            | "into_iter"
            | "is_empty"
            | "iter"
            | "len"
            | "rev"
            | "to_owned"
            | "to_string"
            | "to_vec"
    )
}

/// Whether an expression holds only what the test wrote, going by the locals
/// that do.
fn is_own(value: Node<'_>, source: &str, own: &HashMap<&str, bool>) -> bool {
    let mut left = vec![value];
    while let Some(n) = left.pop() {
        let part = |field: &str| n.child_by_field_name(field);
        let known = |n: Node<'_>| match node_text(n, source) {
            "None" => true,
            name => own.get(name) == Some(&true),
        };
        let mut w = n.walk();
        match n.kind() {
            kind if kind.ends_with("_literal") || n.is_extra() => {}
            "identifier" if known(n) => {}
            "reference_expression" if has_mut(n) => return false,
            "reference_expression" | "field_expression" | "type_cast_expression" => {
                left.extend(part("value"));
            }
            "parenthesized_expression"
            | "unary_expression"
            | "binary_expression"
            | "tuple_expression"
            | "array_expression"
            | "range_expression"
            | "index_expression"
            | "arguments" => left.extend(n.named_children(&mut w)),
            "macro_invocation" if part("macro").is_some_and(|m| node_text(m, source) == "vec") => {
                let mut all = true;
                preorder(n, |c, depth| {
                    all &= depth < 2 || c.kind() != "identifier" || known(c);
                    Visit::Descend
                });
                if !all {
                    return false;
                }
            }
            "call_expression" => {
                let Some(f) = part("function") else {
                    return false;
                };
                let name = node_text(f, source).split("::<").next().unwrap_or("");
                match called_method(f) {
                    Some((on, name)) if leaves(node_text(name, source)) => left.push(on),
                    None if matches!(
                        name,
                        "Some" | "Ok" | "Err" | "String::from" | "String::new" | "Vec::new"
                    ) => {}
                    _ => return false,
                }
                left.extend(part("arguments"));
            }
            _ => return false,
        }
    }
    true
}
