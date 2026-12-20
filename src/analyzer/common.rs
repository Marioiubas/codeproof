//! The parts the Kotlin, C# and Ruby analyzers share: recording a test
//! with its skip/focus/assertion findings, and counting the assertions in
//! a test body against a per-language predicate.

use super::{extract_requirement_ids, make_finding, node_text};
use crate::dataflow::assertion::{Family, is_tautological};
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase, TestKind};
use tree_sitter::Node;

/// A test found by a language analyzer.
pub(crate) struct FoundTest<'t> {
    pub name: String,
    /// The node the findings point at (the method or the `it` call).
    pub node: Node<'t>,
    /// The code that runs as the test; `None` for a pending test with no body.
    pub body: Option<Node<'t>>,
    pub kind: TestKind,
    /// How the test is declared (`@Disabled`, `xit`, `Skip = "…"`), for messages.
    pub via: String,
    /// Comments and attribute text to read requirement IDs from.
    pub extra_text: Vec<String>,
    /// A hook that runs around the test asserts for it (RSpec
    /// `before { expect(x).to receive(:y) }`).
    pub hook_asserts: bool,
}

/// What a language tells the counter about one node.
pub(crate) enum Assertion {
    /// Not an assertion: look inside it.
    No,
    /// An assertion; its text is judged for tautology.
    Yes,
}

/// Records a test: CP002 for a skipped or pending test, CP016 for a
/// focused one, CP003 when it runs and asserts nothing, CP004 for each
/// assertion that cannot fail.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_test(
    t: FoundTest<'_>,
    source: &str,
    file: &str,
    family: Family,
    is_assertion: &dyn Fn(Node<'_>) -> Assertion,
    h: &FileHelpers,
    call_name: &dyn Fn(Node<'_>) -> Option<String>,
    out: &mut FileAnalysis,
) {
    let name = t.name.clone();
    let mut req_ids = extract_requirement_ids(&name);
    let push_ids = |text: &str, ids: &mut Vec<String>| {
        for id in extract_requirement_ids(text) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    };
    for text in &t.extra_text {
        push_ids(text, &mut req_ids);
    }
    if let Some(b) = t.body {
        push_ids(node_text(b, source), &mut req_ids);
    }
    let skipped = matches!(t.kind, TestKind::Skipped | TestKind::Todo);
    match t.kind {
        TestKind::Skipped => out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            t.node,
            &name,
            format!("Test `{name}` is skipped via `{}`", t.via),
            source,
        )),
        TestKind::Todo => out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            t.node,
            &name,
            format!("Test `{name}` is pending ({}) and never runs", t.via),
            source,
        )),
        TestKind::Focused => out.findings.push(make_finding(
            FindingKind::FocusedTest,
            Severity::High,
            file,
            t.node,
            &name,
            format!(
                "Test `{name}` is focused via `{}`: the other tests do not run",
                t.via
            ),
            source,
        )),
        TestKind::Normal | TestKind::Parameterised => {}
    }
    let counted = match t.body {
        Some(b) => count_assertions(
            b,
            source,
            file,
            &name,
            family,
            is_assertion,
            h,
            call_name,
            out,
        ),
        None => 0,
    };
    let assertions = if t.hook_asserts {
        counted.max(1)
    } else {
        counted
    };
    if !skipped && assertions == 0 {
        out.findings.push(make_finding(
            FindingKind::AssertionlessTest,
            Severity::High,
            file,
            t.node,
            &name,
            format!("Test `{name}` has no non-tautological assertions"),
            source,
        ));
    }
    out.tests.push(TestCase {
        name,
        file: file.to_string(),
        line: t.node.start_position().row + 1,
        end_line: t.node.end_position().row + 1,
        assertions,
        skipped,
        requirement_ids: req_ids,
        kind: t.kind,
    });
}

/// Counts assertions under `node`, outermost first: an assertion is not
/// searched for nested ones, so a fluent chain counts once. A call to a
/// helper that asserts (from this file or its package) counts too.
#[allow(clippy::too_many_arguments)]
pub(crate) fn count_assertions(
    node: Node<'_>,
    source: &str,
    file: &str,
    test_name: &str,
    family: Family,
    is_assertion: &dyn Fn(Node<'_>) -> Assertion,
    h: &FileHelpers,
    call_name: &dyn Fn(Node<'_>) -> Option<String>,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        match is_assertion(n) {
            Assertion::Yes => {
                let text = node_text(n, source);
                if is_tautological(family, text) {
                    out.findings.push(make_finding(
                        FindingKind::TautologicalAssertion,
                        Severity::High,
                        file,
                        n,
                        test_name,
                        format!("Tautological assertion `{}` in `{test_name}`", text.trim()),
                        source,
                    ));
                } else {
                    count += 1;
                }
                continue;
            }
            Assertion::No => {}
        }
        if let Some(callee) = call_name(n)
            && h.is_asserting_call(&callee)
        {
            count += 1;
            continue;
        }
        let mut w = n.walk();
        let children: Vec<Node<'_>> = n.children(&mut w).collect();
        stack.extend(children.into_iter().rev());
    }
    count
}

/// Every node under `root`, without recursion.
pub(crate) fn descendants(root: Node<'_>) -> Vec<Node<'_>> {
    let mut all = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        all.push(n);
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    all
}

/// True when the block holds nothing but its braces and comments.
pub(crate) fn is_empty_block(block: Node<'_>) -> bool {
    let mut w = block.walk();
    block
        .children(&mut w)
        .all(|c| matches!(c.kind(), "{" | "}") || c.kind().contains("comment"))
}

/// Comments directly before `node` (attributes and annotations skipped).
pub(crate) fn preceding_comments(node: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = node.prev_sibling();
    while let Some(p) = cur {
        if p.kind().contains("comment") {
            out.push(node_text(p, source).to_string());
        } else if !p.kind().contains("attribute") {
            break;
        }
        cur = p.prev_sibling();
    }
    out
}

/// A catch variable named to say the exception is dropped on purpose.
pub(crate) fn is_ignored_name(name: &str) -> bool {
    matches!(
        name.trim(),
        "ignored" | "ignore" | "expected" | "unused" | "_" | "_e" | "_ex" | "_ignored"
    )
}

/// The contents of the string literals in `text` (`"…"`, `'…'`, `` `…` ``,
/// with C# `$"…"`/`@"…"` reading as `"…"`).
fn string_literals(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if matches!(q, b'"' | b'\'' | b'`') {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j] != q {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            let end = j.min(bytes.len());
            out.push(&text[start..end]);
            i = end + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// True when a thrown or raised error's message says the code is
/// unfinished. Ordinary messages that merely mention a domain word
/// (`"Todo 5 not found"`, `"stub resolver offline"`) are not placeholders:
/// - `TODO`, `FIXME`, `TBD` or `XXX` written in capitals as a word;
/// - a message that is only `todo`, `stub`, `placeholder` or `fixme`, or
///   starts with one followed by `:` (`"todo: wire up"`);
/// - "not implemented", "not yet implemented", "unimplemented",
///   "implement me", "to be implemented" (unless `generic` is false, for
///   messages built by interpolation in abstract dispatch).
pub(crate) fn is_placeholder_message(text: &str, generic: bool) -> bool {
    string_literals(text).into_iter().any(|lit| {
        let words = lit.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        if words
            .clone()
            .any(|w| matches!(w, "TODO" | "FIXME" | "TBD" | "XXX"))
        {
            return true;
        }
        let lower = lit.trim().to_ascii_lowercase();
        let bare = lower.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        for marker in ["todo", "fixme", "stub", "placeholder", "tbd"] {
            if bare == marker || lower.starts_with(&format!("{marker}:")) {
                return true;
            }
        }
        generic
            && [
                "not implemented",
                "not yet implemented",
                "unimplemented",
                "implement me",
                "to be implemented",
            ]
            .iter()
            .any(|p| lower.contains(p))
    })
}

/// A name that says it is a mock, fake or stub: the prefix must end a word
/// (`mockUser`, `FakeClock`, `stub_api`, `Stub`), so `stubborn_retry` and
/// `faker` are not.
pub(crate) fn is_mock_name(name: &str) -> bool {
    let boundary = |rest: &str| {
        rest.chars()
            .next()
            .is_none_or(|c| c == '_' || c.is_ascii_uppercase() || c.is_ascii_digit())
    };
    ["mock", "fake", "stub"].iter().any(|p| {
        if name.len() < p.len()
            || !name.is_char_boundary(p.len())
            || !name[..p.len()].eq_ignore_ascii_case(p)
        {
            return false;
        }
        let rest = &name[p.len()..];
        // `mockedPayment`, `fakesRepo`, `stubbedClock`: an inflection still
        // names a double; `mockery` or `faker` does not end a word.
        boundary(rest)
            || ["ed", "s", "ing", "bed"]
                .iter()
                .any(|sfx| rest.starts_with(sfx) && boundary(&rest[sfx.len()..]))
    })
}
