//! Ruby: RSpec examples, Minitest methods and `test "…" do` blocks, and
//! the production rules (placeholders, swallowed exceptions, mocks).

use super::common::{self, Assertion, FoundTest};
use super::{contains_placeholder_phrase, make_finding, node_text};
use crate::dataflow::assertion::Family;
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestKind};
use tree_sitter::Node;

pub fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    package: Option<&FileHelpers>,
    out: &mut FileAnalysis,
) {
    let h = &file_helpers(root, source).with_package(package);
    walk(root, source, file, is_test_file, Scope::default(), h, out);
}

#[derive(Clone, Copy, Default)]
struct Scope {
    skipped: bool,
    focused: bool,
    /// Inside a Minitest / Test::Unit / ActiveSupport test class.
    test_class: bool,
    /// A `before`/`around` hook of an enclosing group asserts (mock
    /// expectations set up for every example).
    hook_asserts: bool,
}

/// The method a call invokes and its receiver: `expect(x).to` →
/// (`to`, `expect(x)`).
fn call_parts<'t, 's>(n: Node<'t>, source: &'s str) -> Option<(&'s str, Option<Node<'t>>)> {
    if n.kind() != "call" {
        return None;
    }
    let m = n.child_by_field_name("method")?;
    Some((
        node_text(m, source).trim(),
        n.child_by_field_name("receiver"),
    ))
}

fn written_callee(n: Node<'_>, source: &str) -> Option<String> {
    let (m, recv) = call_parts(n, source)?;
    Some(match recv {
        Some(r) => format!(
            "{}.{m}",
            crate::dataflow::helpers::as_written(node_text(r, source))
        ),
        None => m.to_string(),
    })
}

/// `expect(x).to …`, `is_expected.to …`, `x.should …`, Minitest
/// `assert_*`/`refute_*`/`flunk`, minitest/spec `_(x).must_*`.
fn assertion_at(n: Node<'_>, source: &str) -> Assertion {
    let Some((m, recv)) = call_parts(n, source) else {
        return Assertion::No;
    };
    if m.starts_with("assert")
        || m.starts_with("refute")
        || m == "flunk"
        || m.starts_with("must_")
        || m.starts_with("wont_")
        || m == "should"
        || m == "should_not"
    {
        return Assertion::Yes;
    }
    if matches!(m, "to" | "not_to" | "to_not")
        && let Some(r) = recv
    {
        let root = match r.kind() {
            "call" => call_parts(r, source).map(|(rm, _)| rm),
            "identifier" => Some(node_text(r, source).trim()),
            _ => None,
        };
        if root.is_some_and(|rm| {
            matches!(
                rm,
                "expect" | "is_expected" | "expect_any_instance_of" | "are_expected"
            )
        }) {
            return Assertion::Yes;
        }
    }
    Assertion::No
}

fn string_arg(call: Node<'_>, source: &str) -> Option<String> {
    let args = call.child_by_field_name("arguments")?;
    let first = args.named_child(0)?;
    Some(
        node_text(first, source)
            .trim()
            .trim_matches(['"', '\''])
            .to_string(),
    )
}

/// RSpec metadata on a call: `focus: true`, `:focus`, `skip: "…"`.
fn metadata(call: Node<'_>, source: &str) -> (bool, bool) {
    let Some(args) = call.child_by_field_name("arguments") else {
        return (false, false);
    };
    let text: String = node_text(args, source)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let focus = text.contains("focus:true") || text.contains(",:focus");
    let skip = text.contains("skip:") && !text.contains("skip:false")
        || text.contains("pending:") && !text.contains("pending:false");
    (focus, skip)
}

fn block_body(call: Node<'_>) -> Option<Node<'_>> {
    let b = call.child_by_field_name("block")?;
    Some(b.child_by_field_name("body").unwrap_or(b))
}

const LEAVES: &[&str] = &["it", "specify", "example", "scenario", "its", "test"];
const SKIP_LEAVES: &[&str] = &[
    "xit",
    "xspecify",
    "xexample",
    "xscenario",
    "skip",
    "pending",
];
const FOCUS_LEAVES: &[&str] = &["fit", "fspecify", "fexample", "fscenario", "focus"];
const CONTAINERS: &[&str] = &[
    "describe",
    "context",
    "feature",
    "shared_examples",
    "shared_examples_for",
    "shared_context",
];

fn walk(
    node: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    scope: Scope,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    let mut scope = scope;
    match node.kind() {
        "class" => {
            let sup = node
                .child_by_field_name("superclass")
                .map(|s| node_text(s, source))
                .unwrap_or("");
            scope.test_class = sup.contains("Test") || sup.contains("Spec");
        }
        "call" => {
            if let Some((m, recv)) = call_parts(node, source) {
                let on_rspec = recv.is_none_or(|r| node_text(r, source).trim() == "RSpec");
                let (meta_focus, meta_skip) = metadata(node, source);
                let container = CONTAINERS.contains(&m)
                    || ((m.starts_with('x') || m.starts_with('f'))
                        && CONTAINERS.contains(&&m[1..]));
                if on_rspec && container {
                    if block_body(node).is_some_and(|b| hook_asserts(b, source)) {
                        scope.hook_asserts = true;
                    }
                    if m.starts_with('x') || meta_skip {
                        scope.skipped = true;
                    }
                    if m.starts_with('f') || meta_focus {
                        out.findings.push(make_finding(
                            FindingKind::FocusedTest,
                            Severity::High,
                            file,
                            node,
                            m,
                            format!("Group `{m}` is focused: examples outside it do not run"),
                            source,
                        ));
                        scope.focused = true;
                    }
                } else if recv.is_none()
                    && (LEAVES.contains(&m)
                        || SKIP_LEAVES.contains(&m)
                        || FOCUS_LEAVES.contains(&m))
                    && is_test_file
                    && (m != "test" || scope.test_class)
                    && declares_example(node, m, source)
                {
                    let body = block_body(node);
                    let name = string_arg(node, source).unwrap_or_else(|| m.to_string());
                    let kind = if body.is_none() {
                        TestKind::Todo
                    } else if SKIP_LEAVES.contains(&m) || meta_skip || scope.skipped {
                        TestKind::Skipped
                    } else if FOCUS_LEAVES.contains(&m) || meta_focus {
                        TestKind::Focused
                    } else if body.is_some_and(|b| skips_itself(b, source)) {
                        TestKind::Skipped
                    } else {
                        TestKind::Normal
                    };
                    let via = if body.is_none() {
                        format!("`{m}` without a block")
                    } else {
                        m.to_string()
                    };
                    record(
                        FoundTest {
                            name,
                            node,
                            body,
                            kind,
                            via,
                            extra_text: common::preceding_comments(node, source),
                            hook_asserts: scope.hook_asserts,
                        },
                        source,
                        file,
                        h,
                        out,
                    );
                    return;
                }
            }
        }
        "method" if scope.test_class => {
            let name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).trim().to_string())
                .unwrap_or_default();
            if name.starts_with("test_") {
                let body = node.child_by_field_name("body");
                let kind = if body.is_some_and(|b| skips_itself(b, source)) {
                    TestKind::Skipped
                } else {
                    TestKind::Normal
                };
                record(
                    FoundTest {
                        name,
                        node,
                        body: body.or(Some(node)),
                        kind,
                        via: "skip".into(),
                        extra_text: common::preceding_comments(node, source),
                        hook_asserts: false,
                    },
                    source,
                    file,
                    h,
                    out,
                );
                return;
            }
        }
        "method" | "singleton_method" if !is_test_file => {
            production_method(node, source, file, out);
        }
        _ => {}
    }
    let mut w = node.walk();
    for c in node.children(&mut w) {
        walk(c, source, file, is_test_file, scope, h, out);
    }
}

/// True when this `it`/`skip`/… call declares an example: not a wrapper
/// forwarding its arguments (`it(*args)`), not `skip`/`pending` used as a
/// statement inside an example, and not another DSL's `skip { … }`
/// (SimpleCov filters).
fn declares_example(call: Node<'_>, m: &str, source: &str) -> bool {
    let first = call
        .child_by_field_name("arguments")
        .and_then(|a| a.named_child(0));
    if first.is_some_and(|f| {
        matches!(
            f.kind(),
            "splat_argument" | "hash_splat_argument" | "block_argument" | "forward_argument"
        )
    }) {
        return false;
    }
    if matches!(m, "skip" | "pending") {
        // `skip "reason" do … end` declares a skipped example.
        return block_body(call).is_some()
            && first.is_some_and(|f| matches!(f.kind(), "string" | "simple_symbol"));
    }
    let _ = source;
    true
}

/// A `before`/`around` hook directly in this group whose block asserts.
fn hook_asserts(body: Node<'_>, source: &str) -> bool {
    let mut w = body.walk();
    body.named_children(&mut w).any(|c| {
        call_parts(c, source)
            .is_some_and(|(m, r)| r.is_none() && matches!(m, "before" | "around" | "after"))
            && common::descendants(c)
                .into_iter()
                .any(|d| matches!(assertion_at(d, source), Assertion::Yes))
    })
}

/// A `skip` or `pending` statement at the top level of the body.
fn skips_itself(body: Node<'_>, source: &str) -> bool {
    let mut w = body.walk();
    body.named_children(&mut w).any(|c| {
        let name = match c.kind() {
            "identifier" => node_text(c, source).trim(),
            "call" => call_parts(c, source)
                .filter(|(_, r)| r.is_none())
                .map(|(m, _)| m)
                .unwrap_or(""),
            _ => "",
        };
        matches!(name, "skip" | "pending")
    })
}

fn record(t: FoundTest<'_>, source: &str, file: &str, h: &FileHelpers, out: &mut FileAnalysis) {
    common::record_test(
        t,
        source,
        file,
        Family::Ruby,
        &|n| assertion_at(n, source),
        h,
        &|n| written_callee(n, source),
        out,
    );
}

fn production_method(m: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    let name = m
        .child_by_field_name("name")
        .map(|n| node_text(n, source).trim().to_string())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("mock") || lower.starts_with("fake") || lower.starts_with("stub") {
        out.findings.push(make_finding(
            FindingKind::MockedProduction,
            Severity::High,
            file,
            m,
            &name,
            format!("Production Ruby method `{name}` appears to be a mock or stub"),
            source,
        ));
    }
    for n in common::descendants(m) {
        match n.kind() {
            "call" => {
                // `raise NotImplementedError` alone is Ruby's abstract
                // method; a message that says the work is unfinished is
                // a placeholder.
                if let Some((f, None)) = call_parts(n, source)
                    && matches!(f, "raise" | "fail")
                    && is_unfinished_message(node_text(n, source))
                {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        n,
                        &name,
                        format!("Placeholder raise in `{name}`"),
                        source,
                    ));
                }
            }
            "rescue" if n.is_named() => {
                let exceptions = n
                    .child_by_field_name("exceptions")
                    .map(|e| node_text(e, source))
                    .unwrap_or("");
                let var = n
                    .child_by_field_name("variable")
                    .map(|v| node_text(v, source).trim_start_matches("=>").trim())
                    .unwrap_or("");
                let has_comment = {
                    let mut w = n.walk();
                    n.children(&mut w).any(|c| c.kind() == "comment")
                };
                // An optional dependency (`rescue LoadError`) is skipped on
                // purpose.
                if n.child_by_field_name("body").is_none()
                    && !has_comment
                    && !exceptions.contains("LoadError")
                    && !common::is_ignored_name(var)
                {
                    out.findings.push(make_finding(
                        FindingKind::SwallowedError,
                        Severity::Medium,
                        file,
                        n,
                        &name,
                        format!("Empty rescue in `{name}` silently swallows exceptions"),
                        source,
                    ));
                }
            }
            _ => {}
        }
    }
}

/// A raise that says the work is unfinished (`TODO`, "not implemented
/// yet"). `NotImplementedError` naming what is unsupported ("has not
/// implemented a parser for #{format}") is a deliberate dispatch error.
fn is_unfinished_message(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "todo",
        "fixme",
        "not implemented yet",
        "not yet implemented",
        "implement me",
        "placeholder",
        "stub",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || (contains_placeholder_phrase(text) && !text.contains("#{"))
}

/// Helpers this file defines: methods (other than `test_*`) whose body
/// asserts, and what the others call.
pub fn file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut h = FileHelpers::default();
    for n in common::descendants(root) {
        if n.kind() != "method" {
            continue;
        }
        let name = n
            .child_by_field_name("name")
            .map(|x| node_text(x, source).trim().to_string())
            .unwrap_or_default();
        if name.starts_with("test_") {
            continue;
        }
        let mut asserts = false;
        let mut callees = std::collections::BTreeSet::new();
        for c in common::descendants(n) {
            if matches!(assertion_at(c, source), Assertion::Yes) {
                asserts = true;
            }
            if let Some((f, None)) = call_parts(c, source) {
                callees.insert(f.to_string());
            }
        }
        if asserts {
            h.asserting.insert(name);
        } else {
            h.record_calls(&name, callees);
        }
    }
    h
}
