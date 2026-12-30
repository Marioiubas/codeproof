//! Rust: what panics where `catch_unwind` or the `join()` of a thread gives it
//! as an error. The branch for that is a handler as in the other languages.

use super::inert::{callee, logs, named, tail};
use super::node_text;
use tree_sitter::Node;

/// The code whose panic `n` has a branch for, where that is no value which
/// something may read, and the name that it gives the error.
pub(super) fn handled<'t>(n: Node<'t>, source: &str) -> Option<(Node<'t>, Option<Node<'t>>)> {
    let of = |field| n.child_by_field_name(field);
    let on = |call| callee(call)?.child_by_field_name("value");
    let text = |n| node_text(n, source);
    let (mut code, pattern, does) = match n.kind() {
        "if_expression" => {
            let asked = of("condition")?;
            let pattern = asked.child_by_field_name("pattern");
            let has = pattern.map_or(text(asked).ends_with(".is_err()"), |p| {
                text(p).starts_with("Err")
            });
            let code = asked.child_by_field_name("value").or_else(|| on(asked));
            (code.filter(|_| has)?, pattern, of("consequence")?)
        }
        "match_expression" => {
            let mut arms = named(of("body")?);
            arms.retain(|a| a.kind() == "match_arm" && !text(*a).starts_with("Ok"));
            let [arm] = arms[..] else { return None };
            let pattern = arm.child_by_field_name("pattern")?.named_child(0);
            (of("value")?, pattern, arm.child_by_field_name("value")?)
        }
        // `let _ = r.map_err(|e| eprintln!("{e:?}"));`
        "expression_statement" | "let_declaration" => {
            let call = of("value").or(n.named_child(0))?;
            let name = tail(callee(call)?, source);
            let takes = name.ends_with(".unwrap_or_else") || name.ends_with(".map_err");
            let takes = takes && of("pattern").is_none_or(|p| text(p) == "_");
            let handler = call.child_by_field_name("arguments")?.named_child(0)?;
            let does = handler.child_by_field_name("body").filter(|_| takes)?;
            (on(call)?, handler.child_by_field_name("parameters"), does)
        }
        _ => return None,
    };
    let mut by = "catch_unwind";
    if tail(callee(code)?, source).ends_with(".join") {
        (code, by) = (on(code)?, "spawn");
    }
    let by = tail(callee(code)?, source).ends_with(by);
    let last = (does.kind() == "block").then(|| named(does).last().copied());
    let drops = last.unwrap_or(Some(does)).is_none_or(|n| {
        logs(n, source) || ["expression_statement", "unit_expression"].contains(&n.kind())
    });
    // `|e: Box<dyn Any>|` is not read.
    let error = pattern.and_then(|p| named(p).last().copied());
    let error = error.filter(|e| e.kind() == "identifier");
    let known = error.is_some() || pattern.is_none_or(|p| text(p).contains('_'));
    (by && drops && known).then_some((code, error))
}
