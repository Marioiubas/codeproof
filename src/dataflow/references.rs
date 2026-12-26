//! Functions that a call is given by their name: `orders.forEach(this::check)`,
//! `rows.forEach(expectPaid)`, `each(rows, assert_paid)`.
//!
//! Such a call checks what the function checks, where two things are certain:
//! which definition the name means, and that the call runs it. The first is
//! resolved like the callee of any call ([`super::nearest`]), never read from
//! the name. The second holds for the iterators of the standard libraries that
//! run what they are given at once ([`runs_now`]), and for a function of the
//! project whose body calls the parameter that receives it ([`super::defs`]).
//!
//! A stream or a `map` that nobody reads runs nothing, and what a library's own
//! function does with a check is not known: neither counts.

use super::assertion::Family;
use super::defs::LAMBDA;
use super::helpers::as_written;
use crate::analyzer::node_text;
use tree_sitter::Node;

/// A function that a call is given by name.
pub(crate) struct Reference<'t> {
    pub node: Node<'t>,
    /// The function, as a call of it would be written.
    pub name: String,
    /// What it is given to: a function of the project perhaps, or [`LAMBDA`]
    /// for what runs it at once.
    pub to: String,
    pub nth: u8,
}

/// The languages whose references are read here. Go's are values of their own
/// (see `Defs::values`).
pub(crate) fn reads(family: Family) -> bool {
    matches!(
        family,
        Family::Python | Family::JavaScript | Family::Java | Family::Kotlin | Family::CSharp
    )
}

/// Whether `method`, called on an object, runs what it is given before it
/// returns. JavaScript's `then` does not: whether anything waits for it is
/// decided where the promise is followed.
fn runs_now(family: Family, method: &str) -> bool {
    match family {
        Family::JavaScript => matches!(
            method,
            "forEach" | "each" | "map" | "flatMap" | "filter" | "find" | "every" | "some" | "then"
        ),
        Family::Java => matches!(
            method,
            "forEach" | "forEachOrdered" | "forEachRemaining" | "ifPresent" | "ifPresentOrElse"
        ),
        Family::Kotlin => matches!(
            method,
            "forEach" | "forEachIndexed" | "also" | "let" | "apply" | "run"
        ),
        Family::CSharp => matches!(method, "ForAll" | "ForEach"),
        _ => false,
    }
}

/// The callee of a call, and the object it is a method of.
fn callee<'t>(call: Node<'t>, source: &str) -> Option<(String, bool)> {
    let text = |n: Node<'_>| as_written(node_text(n, source)).replace("?.", ".");
    if call.kind() == "method_invocation" {
        let name = node_text(call.child_by_field_name("name")?, source).trim();
        return Some(match call.child_by_field_name("object") {
            Some(o) if matches!(o.kind(), "identifier" | "this" | "field_access") => {
                (format!("{}.{name}", text(o)), true)
            }
            // What it is called on is no name.
            Some(_) => (format!("….{name}"), true),
            None => (name.to_string(), false),
        });
    }
    let f = call
        .child_by_field_name("function")
        .or_else(|| call.named_child(0))?;
    match f.kind() {
        "identifier" | "simple_identifier" => Some((text(f), false)),
        "attribute"
        | "member_expression"
        | "member_access_expression"
        | "navigation_expression" => {
            let mut w = f.walk();
            let last = f.named_children(&mut w).last()?;
            let object = f.named_child(0)?;
            let name = node_text(last, source).trim();
            let plain = object.byte_range().len() < 120
                && !node_text(object, source).contains(['(', '[', '{', '"', '\'']);
            Some(match plain {
                true => (format!("{}.{name}", text(object)), true),
                false => (format!("….{name}"), true),
            })
        }
        _ => None,
    }
}

/// The arguments of a call that have a place, by it.
pub(super) fn arguments<'t>(call: Node<'t>) -> Vec<Node<'t>> {
    let mut w = call.walk();
    let list = call.child_by_field_name("arguments").or_else(|| {
        call.named_children(&mut w)
            .find(|c| c.kind() == "value_arguments")
    });
    let Some(list) = list else { return Vec::new() };
    let mut w = list.walk();
    list.named_children(&mut w)
        .filter(|a| !a.is_extra())
        .map(|a| match a.kind() {
            // One with a name stays what it is, and is none.
            "argument" | "value_argument" if a.named_child_count() == 1 => {
                a.named_child(0).unwrap_or(a)
            }
            _ => a,
        })
        .collect()
}

/// The function `n` names without calling it, as a call would name it.
pub(super) fn named(n: Node<'_>, source: &str) -> Option<String> {
    let text = node_text(n, source).trim();
    if text.len() > 120 {
        return None;
    }
    match n.kind() {
        "identifier" | "simple_identifier" => Some(text.to_string()),
        "method_reference" | "callable_reference" | "navigation_expression" => {
            let (of, name) = text.rsplit_once("::")?;
            let name = name.trim();
            Some(match of.trim() {
                "" | "this" | "super" => name.to_string(),
                of if of.contains('(') => return None,
                of => format!("{}.{name}", as_written(of)),
            })
        }
        "attribute" | "member_expression" | "member_access_expression" => {
            if text.contains(['(', '[']) {
                return None;
            }
            Some(as_written(text))
        }
        _ => None,
    }
}

/// The functions `call` is given by name. Any variable reads like one: what it
/// names is for the caller to find out.
pub(crate) fn given<'t>(call: Node<'t>, source: &str, family: Family) -> Vec<Reference<'t>> {
    if !matches!(
        call.kind(),
        "call" | "call_expression" | "method_invocation" | "invocation_expression"
    ) {
        return Vec::new();
    }
    let args = arguments(call);
    if args.is_empty() {
        return Vec::new();
    }
    let Some((to, method)) = callee(call, source) else {
        return Vec::new();
    };
    // `list(map(check, rows))`: a `map` that is read to its end.
    const READS: &[&str] = &[
        "all", "any", "deque", "list", "max", "min", "set", "sorted", "sum", "tuple",
    ];
    if family == Family::Python
        && READS.contains(&to.rsplit('.').next().unwrap_or(&to))
        && args[0].kind() == "call"
        && callee(args[0], source).is_some_and(|(f, _)| f == "map")
    {
        let first = arguments(args[0]).into_iter().next();
        return first
            .and_then(|node| Some((node, named(node, source)?)))
            .map(|(node, name)| Reference {
                node,
                name,
                to: LAMBDA.to_string(),
                nth: 0,
            })
            .into_iter()
            .collect();
    }
    let last = to.rsplit('.').next().unwrap_or(&to);
    let to = match method && runs_now(family, last) {
        true => LAMBDA.to_string(),
        // A method of what has no name is none of the project's.
        false if to.starts_with('…') => return Vec::new(),
        false => to,
    };
    args.into_iter()
        .enumerate()
        .take(16)
        .filter_map(|(i, node)| {
            Some(Reference {
                node,
                name: named(node, source)?,
                to: to.clone(),
                nth: i as u8,
            })
        })
        .collect()
}

/// The lambdas that `call` runs at once, by their nodes.
pub(crate) fn inline(call: Node<'_>, source: &str, family: Family) -> Vec<usize> {
    let runs = callee(call, source)
        .is_some_and(|(f, m)| m && runs_now(family, f.rsplit('.').next().unwrap_or(&f)));
    if !runs {
        return Vec::new();
    }
    let mut out: Vec<usize> = arguments(call).iter().map(|a| a.id()).collect();
    // Kotlin: `rows.forEach { check(it) }`
    let mut w = call.walk();
    for c in call.named_children(&mut w) {
        if c.kind() == "annotated_lambda" {
            out.extend(c.named_child(0).map(|l| l.id()));
        }
    }
    out
}

/// The parameter that `callee` calls, if it is one: `check` of `check(row)`
/// and of `check.accept(row)`.
pub(crate) fn called(callee: &str) -> &str {
    let callee = callee.trim_end_matches('?');
    match callee.rsplit_once('.') {
        Some((of, "accept" | "apply" | "call" | "invoke" | "Invoke" | "run" | "test")) => {
            of.trim_end_matches('?')
        }
        _ => callee,
    }
}

/// The names of a function's parameters, by their places; empty for one that
/// is a pattern. Python's `self` has none.
pub(crate) fn parameters<'s>(function: Node<'_>, source: &'s str) -> Vec<&'s str> {
    if let Some(one) = function.child_by_field_name("parameter") {
        return vec![node_text(one, source).trim()];
    }
    let mut w = function.walk();
    let list = function.child_by_field_name("parameters").or_else(|| {
        function
            .named_children(&mut w)
            .find(|c| c.kind() == "function_value_parameters")
    });
    let Some(list) = list else { return Vec::new() };
    let mut w = list.walk();
    let mut out: Vec<&str> = list
        .named_children(&mut w)
        .filter(|p| !p.is_extra() && p.kind() != "parameter_modifiers")
        .map(|p| {
            let name = ["name", "pattern", "left"]
                .iter()
                .find_map(|f| p.child_by_field_name(f))
                .or_else(|| (p.kind() == "identifier").then_some(p))
                .or_else(|| p.named_child(0).filter(|c| c.kind() == "identifier"));
            name.filter(|n| n.kind() == "identifier")
                .map_or("", |n| node_text(n, source).trim())
        })
        .collect();
    if out.first().is_some_and(|p| matches!(*p, "self" | "cls")) {
        out.remove(0);
    }
    out
}
