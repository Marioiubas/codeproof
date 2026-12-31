//! Rust: what panics where `catch_unwind`, or the end of a thread or a task,
//! gives it as an error.
//!
//! The rule: such a panic counts only if its result, or something made of it,
//! is judged. It is not where a statement leaves the result (`r.ok();`,
//! `drop(r)`, `r.unwrap_or(0);`), where a branch only logs it, or where a
//! variable has it that is only used in these ways. What unwraps it, what is
//! no method of `Result` or `Option`, and whatever is given to other code
//! judges it.

use super::inert::{callee, logs, named, tail, words};
use super::node_text;
use crate::walk::preorder_with;
use tree_sitter::Node;

/// Where the result of what panics is left.
pub(super) struct Left<'t> {
    /// The code that panics, or the variable that has the result.
    pub code: Node<'t>,
    /// The names that branches and closures give the error.
    pub errors: Vec<Node<'t>>,
    /// The variable that gets what is made of it: it is left if that is.
    pub to: Option<Node<'t>>,
    /// The result was asked for: a thread that nobody waits for has none.
    pub ended: bool,
}

/// The methods of `Result` and `Option` that do not panic, and what waits for
/// a thread; those of them that take a value first.
const PASSES: &str = "ok err is_ok is_err is_ok_and is_err_and is_some is_none is_some_and is_none_or map map_err map_or map_or_else unwrap_or unwrap_or_default unwrap_or_else and and_then or or_else inspect inspect_err as_ref as_mut iter copied cloned clone flatten transpose filter take join";
const GIVEN: &str = "map_or unwrap_or and or";

/// How many branches are looked at to say that none has a value.
const MOST_BRANCHES: usize = 64;

/// What starts a thread or a task.
const STARTS: [&str; 3] = ["spawn", "spawn_blocking", "spawn_local"];

/// What `n` leaves, if it is the end of a result; `holds` says of a variable
/// that it has one, and `alone` that nobody can use the value of `n`.
pub(super) fn handled<'t>(
    n: Node<'t>,
    source: &str,
    alone: bool,
    holds: &dyn Fn(&str) -> bool,
) -> Option<Left<'t>> {
    let (mut value, mut to) = (n, None);
    let branched = matches!(n.kind(), "if_expression" | "match_expression");
    match n.kind() {
        _ if branched => {}
        "expression_statement" => {
            value = n.named_child(0)?;
            if value.kind() == "assignment_expression" {
                let to = value.child_by_field_name("left")?;
                value = value.child_by_field_name("right")?;
                (node_text(to, source) == "_").then_some(())?;
            } else if matches!(value.kind(), "if_expression" | "match_expression") {
                return None;
            }
        }
        "let_declaration" => {
            value = n.child_by_field_name("value")?;
            to = n.child_by_field_name("pattern");
            to = to.filter(|p| node_text(*p, source) != "_");
            // `let Ok(()) = r else { return };`
            if let Some(other) = n.child_by_field_name("alternative") {
                to = to.filter(|_| !drops(other, source));
            }
            if to.is_some_and(|p| p.kind() != "identifier") {
                return None;
            }
        }
        _ => return None,
    }
    let (mut errors, mut ended) = (Vec::new(), false);
    loop {
        let of = |field| value.child_by_field_name(field);
        value = match value.kind() {
            "await_expression" => {
                ended = true;
                value.named_child(0)?
            }
            // `if !r.is_ok()`
            "parenthesized_expression" | "unary_expression" => value.named_child(0)?,
            "reference_expression" => of("value")?,
            // `Builder::new().spawn(…)?.join()`
            "try_expression" if ended => value.named_child(0)?,
            "if_expression" => {
                let asked = of("condition")?;
                errors.extend(of_pattern(asked.child_by_field_name("pattern"), source));
                match asked.kind() {
                    "let_condition" => asked.child_by_field_name("value")?,
                    _ => asked,
                }
            }
            "match_expression" => {
                for arm in arms(value, source) {
                    let pattern = arm.child_by_field_name("pattern");
                    errors.extend(of_pattern(pattern.and_then(|p| p.named_child(0)), source));
                }
                of("value")?
            }
            "identifier" => {
                holds(node_text(value, source)).then_some(())?;
                break;
            }
            "call_expression" => {
                let by = callee(value)?;
                let with = of("arguments").map(named).unwrap_or_default();
                let last = last(by, source);
                if last == "catch_unwind" {
                    ended = true;
                    break;
                }
                if STARTS.contains(&last) {
                    break;
                }
                if matches!(last, "drop" | "forget") && with.len() == 1 {
                    with[0]
                } else {
                    let passes = words(PASSES).any(|w| w == last);
                    let unwraps = ended && matches!(last, "unwrap" | "expect");
                    ended |= last == "join";
                    (passes || unwraps).then_some(())?;
                    for given in with {
                        if given.kind() == "closure_expression" {
                            errors.extend(of_pattern(of_closure(given), source));
                        } else if !unwraps
                            && !words(GIVEN).any(|w| w == last)
                            && node_text(given, source) != "drop"
                        {
                            return None;
                        }
                    }
                    by.child_by_field_name("value")?
                }
            }
            _ => return None,
        };
    }
    if branched && !alone {
        let ends = branches(n, source);
        if ends.len() > MOST_BRANCHES || !ends.into_iter().all(|does| drops(does, source)) {
            return None;
        }
    }
    (ended || to.is_some() || value.kind() == "identifier").then_some(Left {
        code: value,
        errors,
        to,
        ended,
    })
}

/// The last name of what a call calls.
fn last<'t>(by: Node<'_>, source: &'t str) -> &'t str {
    let name = by.child_by_field_name("field");
    let name = name.map_or_else(|| tail(by, source), |name| node_text(name, source));
    name.rsplit("::").next().unwrap_or(name)
}

/// A thread or a task that is started and left: its panic is no result of the
/// one it is started in.
pub(super) fn loose<'t>(n: Node<'t>, source: &str) -> Option<Node<'t>> {
    let value = match n.kind() {
        "expression_statement" => n.named_child(0)?,
        "let_declaration" => {
            let name = n.child_by_field_name("pattern");
            let unread = name.is_none_or(|p| node_text(p, source).starts_with('_'));
            n.child_by_field_name("value").filter(|_| unread)?
        }
        _ => return None,
    };
    let by = callee(value).filter(|_| value.kind() == "call_expression")?;
    STARTS.contains(&last(by, source)).then_some(value)
}

fn of_closure(n: Node<'_>) -> Option<Node<'_>> {
    n.child_by_field_name("parameters")
}

/// The arms of a `match`, but for that of `Ok`.
fn arms<'t>(n: Node<'t>, source: &str) -> impl Iterator<Item = Node<'t>> {
    let all = n.child_by_field_name("body").map(named).unwrap_or_default();
    let all = all.into_iter().filter(|a| a.kind() == "match_arm");
    all.filter(|a| !node_text(*a, source).starts_with("Ok"))
}

/// What an `if` or a `match` does with an error, or may.
fn branches<'t>(n: Node<'t>, source: &str) -> Vec<Node<'t>> {
    let mut out: Vec<Node<'_>> = arms(n, source)
        .filter_map(|a| a.child_by_field_name("value"))
        .collect();
    let mut next = Some(n).filter(|n| n.kind() == "if_expression");
    while let Some(n) = next.filter(|_| out.len() <= MOST_BRANCHES) {
        out.extend(n.child_by_field_name("consequence"));
        let other = n.child_by_field_name("alternative");
        let other = other.and_then(|o| o.named_child(0));
        next = other.filter(|o| o.kind() == "if_expression");
        out.extend(other.filter(|o| o.kind() != "if_expression"));
    }
    out
}

/// Whether a branch has no value.
fn drops(does: Node<'_>, source: &str) -> bool {
    let last = (does.kind() == "block").then(|| named(does).last().copied());
    last.unwrap_or(Some(does)).is_none_or(|n| {
        let kinds = ["expression_statement", "unit_expression"];
        logs(n, source)
            || kinds.contains(&n.kind())
            || n.kind() == "return_expression" && n.named_child_count() == 0
    })
}

/// The names in a pattern.
fn of_pattern<'t>(pattern: Option<Node<'t>>, source: &str) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    if let Some(p) = pattern {
        preorder_with(p, (), |n, ()| {
            let is_name = n.kind() == "identifier"
                && node_text(n, source).starts_with(|c: char| c.is_lowercase() || c == '_');
            out.extend(is_name.then_some(n));
            // Not what a type is made of: `|e: Box<dyn Any>|`.
            (!n.kind().ends_with("_type")).then_some(())
        });
    }
    out
}
