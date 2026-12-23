//! Calls that look like an assertion and check nothing as they are written:
//! `pytest.raises(E)` with nothing to run, `assertThat(x);` with nothing said
//! about `x`, `with pytest.raises(Exception)` around an assertion whose own
//! failure it takes for the expected one.

use super::inert::{callee, named, short, tail};
use super::node_text;
use crate::dataflow::assertion::Family;
use crate::dataflow::helpers::FileHelpers;
use crate::dataflow::py_names::canonical;
use crate::walk::{Visit, preorder};
use tree_sitter::Node;

/// Whether nothing under `n` checks anything. `statement` when its value is
/// dropped.
pub(super) fn is_hollow(
    n: Node<'_>,
    statement: bool,
    source: &str,
    family: Family,
    helpers: &FileHelpers,
) -> bool {
    match (family, n.kind()) {
        (Family::Python, "expression_statement") => n
            .named_child(0)
            .is_some_and(|c| c.kind() == "call" && expects_of_nothing(c, source, helpers)),
        (Family::Python, "with_statement") => takes_its_own_failure(n, source, helpers),
        (Family::Python, "assert_statement") => helpers.uses_mocks && asserts_on_a_mock(n, source),
        (Family::Java, "expression_statement") => n
            .named_child(0)
            .is_some_and(|c| c.kind() == "method_invocation" && says_nothing(c, source, helpers)),
        (Family::Kotlin, "call_expression") if statement => {
            says_nothing(n, source, helpers) || drops_result(n, source)
        }
        _ => false,
    }
}

/// The arguments given by position, and whether any is given by name.
fn arguments(call: Node<'_>) -> (Vec<Node<'_>>, bool) {
    let all = call
        .child_by_field_name("arguments")
        .map(named)
        .unwrap_or_default();
    let by_name = all.iter().any(|a| a.kind() == "keyword_argument");
    let by_position = all
        .into_iter()
        .filter(|a| a.kind() != "keyword_argument")
        .collect();
    (by_position, by_name)
}

/// `pytest.raises(ValueError)` and `self.assertRaises(ValueError)` as a
/// statement: a context manager nobody enters.
fn expects_of_nothing(call: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let Some(f) = call.child_by_field_name("function") else {
        return false;
    };
    let takes = match &*canonical(&helpers.py_names, node_text(f, source)) {
        "pytest.raises" | "pytest.warns" | "pytest.RaisesGroup" | "self.assertRaises"
        | "self.assertWarns" => 1,
        "self.assertRaisesRegex" | "self.assertWarnsRegex" => 2,
        "pytest.deprecated_call" => 0,
        // The logger and the level: never something to run.
        "self.assertLogs" | "self.assertNoLogs" => 2,
        _ => return false,
    };
    let given = call
        .child_by_field_name("arguments")
        .map(named)
        .unwrap_or_default();
    // `*args` may hold the function to call.
    given.iter().all(|a| !a.kind().contains("splat"))
        && !given.iter().any(|a| {
            a.kind() == "keyword_argument"
                && a.child_by_field_name("name").is_some_and(|k| {
                    matches!(node_text(k, source), "func" | "callable" | "callable_obj")
                })
        })
        && arguments(call).0.len() <= takes
}

/// `with pytest.raises(Exception): assert price() == 100` passes when the
/// assertion fails: an `AssertionError` is an `Exception` too.
fn takes_its_own_failure(with: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let any = named(with)
        .into_iter()
        .filter(|c| c.kind() == "with_clause")
        .flat_map(named)
        .filter_map(|item| {
            let v = item.child_by_field_name("value").unwrap_or(item);
            // `pytest.raises(Exception) as e`
            if v.kind() == "as_pattern" {
                v.named_child(0)
            } else {
                Some(v)
            }
        })
        .any(|call| {
            let Some(f) = call
                .child_by_field_name("function")
                .filter(|_| call.kind() == "call")
            else {
                return false;
            };
            let (types, by_name) = arguments(call);
            matches!(
                &*canonical(&helpers.py_names, node_text(f, source)),
                "pytest.raises" | "self.assertRaises"
            ) && !by_name
                && types.len() == 1
                && short(types[0], source)
                    .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                    .any(|t| matches!(t, "Exception" | "BaseException"))
        });
    if !any {
        return false;
    }
    let Some(body) = with.child_by_field_name("body") else {
        return false;
    };
    let mut asserts = false;
    preorder(body, |n, _| {
        match n.kind() {
            "function_definition" | "lambda" => return Visit::Skip,
            "assert_statement" => asserts = true,
            "call" => {
                asserts |= n
                    .child_by_field_name("function")
                    .is_some_and(|f| node_text(f, source).starts_with("self.assert"));
            }
            _ => {}
        }
        if asserts { Visit::Stop } else { Visit::Descend }
    });
    asserts
}

/// `assert m.called_once_with(3)`: any attribute of a mock is a mock, and
/// true. The method is `assert_called_once_with`.
fn asserts_on_a_mock(assert: Node<'_>, source: &str) -> bool {
    let Some(mut said) = assert.named_child(0) else {
        return false;
    };
    let called = said.kind() == "call";
    if called {
        match said.child_by_field_name("function") {
            Some(f) => said = f,
            None => return false,
        }
    }
    let Some(name) = said
        .child_by_field_name("attribute")
        .filter(|_| said.kind() == "attribute")
    else {
        return false;
    };
    matches!(
        node_text(name, source),
        "called_once_with"
            | "called_with"
            | "called_once"
            | "not_called"
            | "has_calls"
            | "any_call"
            | "awaited_with"
            | "awaited_once"
            | "awaited_once_with"
            | "not_awaited"
            | "has_awaits"
            | "any_await"
    )
}

/// `assertThat(x);`, `assertThatCode(() -> …);` and Strikt's
/// `expectThat(x)`, with nothing after them.
fn says_nothing(call: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    let Some(f) = callee(call) else {
        return false;
    };
    let name = tail(f, source).rsplit('.').next().unwrap_or("").trim();
    let package = match name {
        "assertThat" | "assertThatCode" | "assertThatObject" | "assertThatIterable"
        | "assertWithMessage" => &["org.assertj.", "com.google.common.truth."][..],
        "expectThat" => &["strikt."][..],
        _ => return false,
    };
    let arguments = call
        .child_by_field_name("arguments")
        .or_else(|| {
            named(call)
                .into_iter()
                .find(|c| c.kind() == "value_arguments")
        })
        .map(named)
        .unwrap_or_default();
    let object = call
        .child_by_field_name("object")
        .map_or("", |o| short(o, source));
    // Imports come before the first class.
    let header = &source[..source.find("class ").unwrap_or(source.len())];
    arguments.len() == 1
        && matches!(object, "" | "Assertions" | "Truth")
        && !helpers.asserting.contains(name)
        && named(call)
            .last()
            .is_none_or(|l| l.kind() != "annotated_lambda")
        && package.iter().any(|p| header.contains(p))
}

/// `runCatching { assertEquals(…) }.getOrNull()` as a statement: what the
/// block threw is asked for and dropped. `repeat(0) { … }` never runs it.
fn drops_result(call: Node<'_>, source: &str) -> bool {
    if callee(call).is_some_and(|c| short(c, source) == "repeat(0)") {
        return true;
    }
    let mut n = call;
    let mut asked = false;
    while let Some(f) = callee(n) {
        if f.kind() != "navigation_expression" {
            return asked && short(f, source) == "runCatching";
        }
        let method = tail(f, source).rsplit('.').next().unwrap_or("").trim();
        let drops = match method {
            "getOrNull" | "exceptionOrNull" | "getOrDefault" | "onSuccess" => true,
            // `.onFailure { println(it) }`, but not `{ throw it }`.
            "onFailure" | "getOrElse" => {
                let handler = named(n).last().map_or("", |l| node_text(*l, source));
                !["throw", "fail", "assert", "error(", "should", "exit"]
                    .iter()
                    .any(|w| handler.contains(w))
            }
            _ => false,
        };
        let Some(receiver) = f.named_child(0).filter(|_| drops) else {
            return false;
        };
        asked = true;
        n = receiver;
    }
    false
}

/// `self.assertTrue(price(), 100)`, `assert.ok(price(), 100)`: the second
/// operand is the message, so this only checks that the first is truthy.
/// Gives what is checked, and what is not.
pub(super) fn misplaced<'s>(
    n: Node<'_>,
    callee_text: &str,
    source: &'s str,
    family: Family,
) -> Option<(&'s str, &'s str)> {
    let operands = match (family, n.kind()) {
        (Family::Python, "assert_statement") => named(n),
        (Family::Python, "call")
            if matches!(callee_text, "self.assertTrue" | "self.assertFalse") =>
        {
            arguments(n).0
        }
        (Family::JavaScript, "call_expression")
            if matches!(callee_text, "assert" | "assert.ok") =>
        {
            n.child_by_field_name("arguments").map(named)?
        }
        _ => return None,
    };
    let [subject, message] = operands[..] else {
        return None;
    };
    // A test's own yes or no, with an odd message.
    let is_condition = matches!(
        subject.kind(),
        "comparison_operator" | "not_operator" | "boolean_operator" | "true" | "false"
    ) || (subject.kind() == "unary_expression"
        && node_text(subject, source).starts_with('!'))
        || (subject.kind() == "binary_expression"
            && subject.child_by_field_name("operator").is_some_and(|o| {
                node_text(o, source).contains(['=', '<', '>', '&', '|'])
                    || matches!(node_text(o, source), "in" | "instanceof")
            }));
    let is_value = matches!(
        message.kind(),
        "integer"
            | "float"
            | "number"
            | "true"
            | "false"
            | "list"
            | "tuple"
            | "dictionary"
            | "set"
            | "array"
    );
    (is_value && !is_condition).then(|| (short(subject, source), short(message, source)))
}
