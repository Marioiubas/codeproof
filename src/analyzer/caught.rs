//! Rust: what panics where `catch_unwind`, or the end of a thread or a task,
//! gives it as an error.
//!
//! The rule: such a panic counts only if its result is judged. It is not where
//! a statement leaves the result (`r.ok();`, `drop(r)`, `r.unwrap_or(0);`),
//! where the branch for the error only logs it, or where a variable has the
//! result and is only used in these ways. What unwraps it, what is no method
//! of `Result` or `Option`, other code that is given it, and a second variable
//! that is made of it count as a judge. A result that only a branch or a
//! closure for the error drops is told of any code, the others only where that
//! starts no thread of its own.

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
    /// The variable that gets the result: it is left if that is.
    pub to: Option<Node<'t>>,
    /// The result was asked for: a thread that nobody waits for has none.
    pub ended: bool,
}

/// The methods of `Result` and `Option` that do not panic, and what waits for
/// a thread; those of them that take a value first.
const PASSES: &str = "ok err is_ok is_err is_ok_and is_err_and is_some is_none is_some_and is_none_or map map_err map_or map_or_else unwrap_or unwrap_or_default unwrap_or_else and and_then or or_else inspect inspect_err as_ref as_mut iter copied cloned clone flatten transpose filter take join";
const GIVEN: &str = "map_or unwrap_or and or";

/// What starts a thread or a task.
const STARTS: [&str; 3] = ["spawn", "spawn_blocking", "spawn_local"];

/// What `n` leaves, if it is the end of a result; `holds` says of a variable
/// that it has one.
pub(super) fn handled<'t>(
    n: Node<'t>,
    source: &str,
    holds: &dyn Fn(&str) -> bool,
) -> Option<Left<'t>> {
    let of = |field| n.child_by_field_name(field);
    let text = |n| node_text(n, source);
    let (mut to, mut errors, mut does) = (None, Vec::new(), Vec::new());
    let mut value = match n.kind() {
        "if_expression" => {
            let asked = of("condition")?;
            let pattern = asked.child_by_field_name("pattern");
            let fails = pattern.map_or(text(asked).ends_with(".is_err()"), |p| {
                text(p).starts_with("Err")
            });
            names_in(pattern, source, &mut errors);
            does.push(of("consequence").filter(|_| fails)?);
            asked.child_by_field_name("value").unwrap_or(asked)
        }
        "match_expression" => {
            let arms = named(of("body")?).into_iter();
            for arm in arms.filter(|a| a.kind() == "match_arm" && !text(*a).starts_with("Ok")) {
                let pattern = arm.child_by_field_name("pattern")?.named_child(0);
                names_in(pattern, source, &mut errors);
                does.push(arm.child_by_field_name("value")?);
            }
            of("value")?
        }
        "expression_statement" => n.named_child(0)?,
        "let_declaration" => {
            to = of("pattern").filter(|p| text(*p) != "_");
            of("value").filter(|_| to.is_none_or(|p| p.kind() == "identifier"))?
        }
        _ => return None,
    };
    let mut logged = !does.is_empty();
    if !does.into_iter().all(|does| drops(does, source)) {
        return None;
    }
    let mut ended = false;
    loop {
        value = match value.kind() {
            "await_expression" => {
                ended = true;
                value.named_child(0)?
            }
            "parenthesized_expression" => value.named_child(0)?,
            "reference_expression" => value.child_by_field_name("value")?,
            "identifier" => {
                holds(text(value)).then_some(())?;
                break;
            }
            "call_expression" => {
                let by = callee(value)?;
                let name = tail(by, source);
                ended |= name.ends_with("catch_unwind");
                if name.ends_with("catch_unwind") || STARTS.iter().any(|s| name.ends_with(s)) {
                    // What a scope starts in there, the scope waits for.
                    let given = value.child_by_field_name("arguments")?;
                    (logged || !text(given).contains("spawn")).then_some(())?;
                    break;
                }
                let last = name.rsplit(['.', ':']).next().unwrap_or(name);
                let given = value.child_by_field_name("arguments").map(named)?;
                if let ("drop" | "forget", [one]) = (last, &given[..]) {
                    *one
                } else {
                    ended |= last == "join";
                    logged |= matches!(last, "map_err" | "unwrap_or_else");
                    let unwraps = ended && matches!(last, "unwrap" | "expect");
                    (unwraps || words(PASSES).any(|w| w == last)).then_some(())?;
                    let takes = unwraps || words(GIVEN).any(|w| w == last);
                    for given in given {
                        match given.kind() {
                            "closure_expression" => {
                                let of = given.child_by_field_name("parameters");
                                names_in(of, source, &mut errors);
                            }
                            _ if takes || text(given) == "drop" => {}
                            _ => return None,
                        }
                    }
                    by.child_by_field_name("value")?
                }
            }
            _ => return None,
        };
    }
    (ended || to.is_some() || value.kind() == "identifier").then_some(Left {
        code: value,
        errors,
        to,
        ended,
    })
}

/// Whether a branch has no value.
fn drops(does: Node<'_>, source: &str) -> bool {
    let last = (does.kind() == "block").then(|| named(does).last().copied());
    last.unwrap_or(Some(does)).is_none_or(|n| {
        logs(n, source) || ["expression_statement", "unit_expression"].contains(&n.kind())
    })
}

/// Adds the names in a pattern.
fn names_in<'t>(pattern: Option<Node<'t>>, source: &str, out: &mut Vec<Node<'t>>) {
    if let Some(p) = pattern {
        preorder_with(p, (), |n, ()| {
            let is_name = n.kind() == "identifier"
                && node_text(n, source).starts_with(|c: char| c.is_lowercase() || c == '_');
            out.extend(is_name.then_some(n));
            // Not what a type is made of: `|e: Box<dyn Any>|`.
            (!n.kind().ends_with("_type")).then_some(())
        });
    }
}
