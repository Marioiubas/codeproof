//! C#: xUnit, NUnit and MSTest test methods, and the production rules
//! (placeholders, swallowed exceptions, mocks).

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
    for n in common::descendants(root) {
        if n.kind() != "method_declaration" {
            continue;
        }
        let name = method_name(n, source);
        if let Some((kind, via)) = test_attribute(n, source) {
            let mut extra = common::preceding_comments(n, source);
            extra.extend(attributes(n, source));
            let t = FoundTest {
                name,
                node: n,
                body: method_body(n),
                kind,
                via,
                extra_text: extra,
                hook_asserts: false,
            };
            common::record_test(
                t,
                source,
                file,
                Family::CSharp,
                &|x| assertion_at(x, source),
                h,
                &|x| written_callee(x, source),
                out,
            );
        } else if !is_test_file && !in_interface(n) {
            production_method(n, &name, source, file, out);
        }
    }
}

fn in_interface(n: Node<'_>) -> bool {
    let mut cur = n.parent();
    while let Some(p) = cur {
        match p.kind() {
            "interface_declaration" => return true,
            "class_declaration" | "struct_declaration" | "record_declaration" => return false,
            _ => cur = p.parent(),
        }
    }
    false
}

fn method_name(n: Node<'_>, source: &str) -> String {
    n.child_by_field_name("name")
        .map(|x| node_text(x, source).trim().to_string())
        .unwrap_or_else(|| "<anonymous>".into())
}

/// The block body, or the expression of `=> expr;`.
fn method_body(n: Node<'_>) -> Option<Node<'_>> {
    n.child_by_field_name("body").or_else(|| {
        let mut w = n.walk();
        n.children(&mut w)
            .find(|c| c.kind() == "arrow_expression_clause")
    })
}

fn attributes(n: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = n.walk();
    for list in n.children(&mut w).filter(|c| c.kind() == "attribute_list") {
        let mut w2 = list.walk();
        for a in list
            .named_children(&mut w2)
            .filter(|c| c.kind() == "attribute")
        {
            out.push(node_text(a, source).trim().to_string());
        }
    }
    out
}

/// The attribute's class name: `Xunit.FactAttribute(Skip = "x")` → `Fact`.
fn attribute_name(a: &str) -> &str {
    let path = a.split('(').next().unwrap_or(a).trim();
    let last = path.rsplit('.').next().unwrap_or(path);
    last.strip_suffix("Attribute").unwrap_or(last)
}

/// The test kind from the method's attributes, and the attribute that
/// decides it.
fn test_attribute(n: Node<'_>, source: &str) -> Option<(TestKind, String)> {
    let attrs = attributes(n, source);
    let mut kind = None;
    let mut via = String::new();
    for a in &attrs {
        let k = match attribute_name(a) {
            "Fact" | "Test" | "TestMethod" | "SkippableFact" => TestKind::Normal,
            "Theory" | "TestCase" | "TestCaseSource" | "DataTestMethod" | "SkippableTheory"
            | "InlineData" | "MemberData" => TestKind::Parameterised,
            _ => continue,
        };
        // `[Theory]` with `[InlineData]` rows is parameterised whatever
        // order the attributes come in.
        if kind.is_none() || k == TestKind::Parameterised {
            kind = Some(k);
            via = format!("[{a}]");
        }
    }
    let kind = kind?;
    for a in &attrs {
        let name = attribute_name(a);
        // xUnit `[Fact(Skip = "…")]`; NUnit/MSTest `[Ignore]`, NUnit
        // `[Explicit]` (runs only when named).
        let compact: String = a.chars().filter(|c| !c.is_whitespace()).collect();
        let skip_arg = matches!(name, "Fact" | "Theory") && compact.contains("Skip=");
        if skip_arg || matches!(name, "Ignore" | "Explicit") {
            return Some((TestKind::Skipped, format!("[{a}]")));
        }
    }
    Some((kind, via))
}

/// `Assert.Equal`, `Assert.That`, `x.Should().Be(…)` (FluentAssertions),
/// `x.ShouldBe(…)` (Shouldly), `mock.Verify(…)` (Moq),
/// `sub.Received().Send(…)` (NSubstitute), `Verify(result)` (snapshots).
fn assertion_at(n: Node<'_>, source: &str) -> Assertion {
    if n.kind() != "invocation_expression" {
        return Assertion::No;
    }
    let mut cur = Some(n);
    while let Some(c) = cur.filter(|c| c.kind() == "invocation_expression") {
        let Some(f) = c.child_by_field_name("function") else {
            break;
        };
        let (name, recv) = match f.kind() {
            "member_access_expression" => (
                f.child_by_field_name("name")
                    .map(|x| node_text(x, source))
                    .unwrap_or(""),
                f.child_by_field_name("expression"),
            ),
            "identifier" | "generic_name" => (node_text(f, source), None),
            _ => break,
        };
        let name = name.split('<').next().unwrap_or(name).trim();
        let class = recv.map(|r| node_text(r, source).trim()).unwrap_or("");
        let class_last = class.rsplit('.').next().unwrap_or(class);
        if matches!(
            class_last,
            "Assert"
                | "ClassicAssert"
                | "CollectionAssert"
                | "StringAssert"
                | "FileAssert"
                | "DirectoryAssert"
                // Shouldly: `Should.Throw<T>(…)`, `Should.NotThrow(…)`.
                | "Should"
        ) {
            return Assertion::Yes;
        }
        if name == "Should"
            || (name.starts_with("Should") && recv.is_some())
            || matches!(
                name,
                "Verify"
                    | "VerifyAll"
                    | "VerifyNoOtherCalls"
                    | "Received"
                    | "DidNotReceive"
                    | "ReceivedWithAnyArgs"
                    | "DidNotReceiveWithAnyArgs"
            )
        {
            return Assertion::Yes;
        }
        // Down the chain: `x.Should().Be(y)`, `sub.Received().Send(m)`.
        cur = recv
            .filter(|r| r.kind() == "invocation_expression")
            .or_else(|| {
                recv.filter(|r| r.kind() == "member_access_expression")
                    .and_then(|r| r.child_by_field_name("expression"))
            });
    }
    Assertion::No
}

fn written_callee(n: Node<'_>, source: &str) -> Option<String> {
    if n.kind() != "invocation_expression" {
        return None;
    }
    let f = n.child_by_field_name("function")?;
    let text = node_text(f, source);
    let text = text.split('<').next().unwrap_or(text);
    Some(crate::dataflow::helpers::as_written(text))
}

fn has_modifier(n: Node<'_>, source: &str, word: &str) -> bool {
    let mut w = n.walk();
    n.children(&mut w)
        .any(|c| c.kind() == "modifier" && node_text(c, source).trim() == word)
}

fn production_method(m: Node<'_>, name: &str, source: &str, file: &str, out: &mut FileAnalysis) {
    let is_override = has_modifier(m, source, "override");
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("mock") || lower.starts_with("fake") || lower.starts_with("stub") {
        out.findings.push(make_finding(
            FindingKind::MockedProduction,
            Severity::High,
            file,
            m,
            name,
            format!("Production C# method `{name}` appears to be a mock or stub"),
            source,
        ));
    }
    let Some(body) = method_body(m) else { return };
    if body.kind() == "block"
        && common::is_empty_block(body)
        && !is_override
        && !has_modifier(m, source, "virtual")
        && !has_modifier(m, source, "partial")
        && !super::has_explanatory_comment(body, source)
    {
        out.findings.push(make_finding(
            FindingKind::PlaceholderImpl,
            Severity::Critical,
            file,
            m,
            name,
            format!("C# method `{name}` has an empty body"),
            source,
        ));
        return;
    }
    for n in common::descendants(body) {
        match n.kind() {
            "throw_statement" | "throw_expression" => {
                let txt = node_text(n, source);
                // `NotImplementedException` is the generated stub;
                // `NotSupportedException` a deliberate refusal unless its
                // message says otherwise.
                if txt.contains("NotImplementedException") || contains_placeholder_phrase(txt) {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        n,
                        name,
                        format!("Placeholder throw in `{name}`"),
                        source,
                    ));
                }
            }
            "catch_clause" => {
                let var = {
                    let mut w = n.walk();
                    n.named_children(&mut w)
                        .find(|c| c.kind() == "catch_declaration")
                        .and_then(|d| d.child_by_field_name("name"))
                        .map(|x| node_text(x, source).to_string())
                        .unwrap_or_default()
                };
                let filtered = {
                    let mut w = n.walk();
                    n.named_children(&mut w)
                        .any(|c| c.kind() == "catch_filter_clause")
                };
                if let Some(b) = n.child_by_field_name("body")
                    && common::is_empty_block(b)
                    && !filtered
                    && !common::is_ignored_name(&var)
                    && !super::has_explanatory_comment(b, source)
                {
                    out.findings.push(make_finding(
                        FindingKind::SwallowedError,
                        Severity::Medium,
                        file,
                        n,
                        name,
                        format!("Empty catch block in `{name}` silently swallows exceptions"),
                        source,
                    ));
                }
            }
            _ => {}
        }
    }
}

/// Helpers this file defines: non-test methods whose body asserts, and
/// what the others call.
pub fn file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut h = FileHelpers::default();
    for n in common::descendants(root) {
        if n.kind() != "method_declaration" || test_attribute(n, source).is_some() {
            continue;
        }
        let name = method_name(n, source);
        let Some(body) = method_body(n) else { continue };
        let mut asserts = false;
        let mut callees = std::collections::BTreeSet::new();
        for c in common::descendants(body) {
            if matches!(assertion_at(c, source), Assertion::Yes) {
                asserts = true;
            }
            if let Some(w) = written_callee(c, source) {
                callees.insert(w.rsplit('.').next().unwrap_or(&w).to_string());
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
