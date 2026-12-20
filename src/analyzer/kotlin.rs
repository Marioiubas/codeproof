//! Kotlin: JUnit 4/5 and `kotlin.test` methods, Kotest specs, and the
//! production rules (placeholders, swallowed exceptions, mocks).

use super::common::{self, Assertion, FoundTest};
use super::{make_finding, node_text};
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
    let tests = analyze_with(root, source, file, is_test_file, h, out);
    crate::dataflow::analyze_kotlin_tests(root, source, file, h, &tests, out);
}

/// The syntax rules over `root` with the file's helpers already built;
/// returns the tests for the data-flow pass.
pub(crate) fn analyze_with<'t>(
    root: Node<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> Vec<crate::dataflow::DfTest<'t>> {
    let mut tests = Vec::new();
    crate::walk::preorder_with(root, Ctx::default(), |node, ctx| {
        walk(node, source, file, is_test_file, *ctx, h, out, &mut tests)
    });
    tests
}

#[derive(Clone, Copy, Default)]
struct Ctx {
    in_interface: bool,
    /// Inside a Kotest spec (`class S : FunSpec({ … })`).
    in_spec: bool,
    spec_skipped: bool,
    spec_focused: bool,
}

/// The name a call goes by and the receiver it goes through, as written:
/// `assertEquals`, `foo.bar().shouldBe` → (`shouldBe`, `foo.bar()`).
pub(crate) fn call_parts<'s>(
    call: Node<'_>,
    source: &'s str,
) -> Option<(&'s str, Option<&'s str>)> {
    if call.kind() != "call_expression" {
        return None;
    }
    let callee = call.child(0)?;
    match callee.kind() {
        "identifier" => Some((node_text(callee, source).trim(), None)),
        "navigation_expression" => {
            let mut w = callee.walk();
            let name = callee
                .named_children(&mut w)
                .filter(|c| c.kind() == "identifier")
                .last()?;
            let recv = callee.child(0).filter(|r| r.id() != name.id());
            Some((
                node_text(name, source).trim(),
                recv.map(|r| node_text(r, source).trim()),
            ))
        }
        _ => None,
    }
}

/// A call as written, for helper lookup (`check`, `this.check`).
pub(crate) fn written_callee(n: Node<'_>, source: &str) -> Option<String> {
    let (name, recv) = call_parts(n, source)?;
    Some(match recv {
        Some(r) => format!("{}.{name}", crate::dataflow::helpers::as_written(r)),
        None => name.to_string(),
    })
}

pub(crate) fn is_assertion_name(name: &str) -> bool {
    // `expect*`: Strikt (`expectThat`), Kotest, Android Lint
    // (`.expect(…)`, `.expectClean()`).
    name.starts_with("assert")
        || name.starts_with("should")
        // … but not `expectedTotal()`, a value for the test to compare.
        || (name.starts_with("expect") && !name.starts_with("expected"))
        || matches!(
            name,
            "fail"
                | "verify"
                | "coVerify"
                | "verifyAll"
                | "verifyOrder"
                | "verifySequence"
                | "coVerifyAll"
                | "coVerifyOrder"
                | "confirmVerified"
        )
}

/// `check(…)`, `require(…)`, `error(…)`: the standard library's
/// preconditions throw, so in a test body they fail the test.
fn is_stdlib_check(name: &str) -> bool {
    matches!(
        name,
        "check" | "require" | "checkNotNull" | "requireNotNull" | "error"
    )
}

/// A call whose chain contains a library assertion, or a Kotest infix
/// matcher (`x shouldBe y`).
pub(crate) fn assertion_at(n: Node<'_>, source: &str) -> Assertion {
    match n.kind() {
        "infix_expression" => {
            let op = n.child(1).map(|o| node_text(o, source)).unwrap_or("");
            if op.starts_with("should") {
                return Assertion::Yes;
            }
        }
        // The grammar reads `assertFailsWith<E> { … }` (type arguments and
        // a trailing lambda, no parentheses) as `assertFailsWith < E > {…}`.
        "binary_expression" => {
            let mut left = n;
            while let Some(l) = left.child_by_field_name("left") {
                left = l;
            }
            let op = left
                .next_sibling()
                .map(|o| node_text(o, source))
                .unwrap_or("");
            if left.kind() == "identifier"
                && op == "<"
                && is_assertion_name(node_text(left, source))
            {
                return Assertion::Yes;
            }
        }
        "call_expression" => {
            if let Some((name, None)) = call_parts(n, source)
                && is_stdlib_check(name)
            {
                return Assertion::Yes;
            }
            let mut cur = Some(n);
            while let Some(c) = cur.filter(|c| c.kind() == "call_expression") {
                if let Some((name, recv)) = call_parts(c, source)
                    && (is_assertion_name(name) || is_chained_check(name, recv))
                {
                    return Assertion::Yes;
                }
                // Down the chain: `assertThat(x).isEqualTo(y)`.
                cur = c
                    .child(0)
                    .filter(|f| f.kind() == "navigation_expression")
                    .and_then(|f| f.child(0));
            }
        }
        _ => {}
    }
    Assertion::No
}

/// Fluent checks that fail the test, by their chain: MockMvc
/// `.andExpect(…)`, Espresso `onView(…).check(matches(…))`, RestAssured
/// `….then().statusCode(200)`.
fn is_chained_check(name: &str, recv: Option<&str>) -> bool {
    let Some(chain) = recv else { return false };
    match name {
        "andExpect" | "andExpectAll" => true,
        "check" => chain.contains("onView(") || chain.contains("onData("),
        "statusCode" | "body" | "contentType" | "header" | "time" => chain.contains(".then()"),
        _ => false,
    }
}

fn annotations(fun: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = fun.walk();
    for c in fun.children(&mut w) {
        if c.kind() == "modifiers" {
            let mut w2 = c.walk();
            for m in c.children(&mut w2) {
                if m.kind() == "annotation" {
                    out.push(node_text(m, source).trim().to_string());
                }
            }
        }
    }
    out
}

fn has_modifier(fun: Node<'_>, source: &str, word: &str) -> bool {
    let mut w = fun.walk();
    fun.children(&mut w).any(|c| {
        c.kind() == "modifiers"
            && node_text(c, source)
                .split(|ch: char| !ch.is_alphanumeric())
                .any(|t| t == word)
    })
}

fn fun_name(fun: Node<'_>, source: &str) -> String {
    fun.child_by_field_name("name")
        .map(|n| node_text(n, source).trim().trim_matches('`').to_string())
        .unwrap_or_else(|| "<anonymous>".into())
}

fn fun_body(fun: Node<'_>) -> Option<Node<'_>> {
    let mut w = fun.walk();
    fun.children(&mut w).find(|c| c.kind() == "function_body")
}

/// `@Test`, `@ParameterizedTest`…, read as in Java; `@Disabled`/`@Ignore`
/// skip.
fn junit_test(fun: Node<'_>, source: &str) -> Option<(TestKind, String)> {
    let anns = annotations(fun, source);
    let kind = anns
        .iter()
        .find_map(|a| super::decl::java_test_annotation(a))?;
    if let Some(skip) = anns
        .iter()
        .find(|a| super::decl::annotation_skips("kotlin", a))
    {
        return Some((TestKind::Skipped, skip.clone()));
    }
    let via = anns.first().cloned().unwrap_or_default();
    Some((kind, via))
}

/// Kotest: `test("…") { }` and friends, `"…" { }` (StringSpec, FreeSpec).
fn kotest_leaf<'t>(call: Node<'t>, source: &str) -> Option<(String, String, Node<'t>)> {
    let inner = call.child(0)?;
    let lambda = {
        let mut w = call.walk();
        call.children(&mut w)
            .find(|c| c.kind() == "annotated_lambda")?
    };
    let body = lambda.named_child(0).unwrap_or(lambda);
    if inner.kind() == "string_literal" {
        let name = node_text(inner, source).trim_matches('"').to_string();
        return Some((name, "string".into(), body));
    }
    if inner.kind() != "call_expression" {
        return None;
    }
    let (fname, recv) = call_parts(inner, source)?;
    if recv.is_some() {
        return None;
    }
    let leaf = matches!(
        fname,
        "test"
            | "it"
            | "should"
            | "scenario"
            | "then"
            | "Then"
            | "ftest"
            | "fit"
            | "fshould"
            | "fscenario"
            | "xtest"
            | "xit"
            | "xshould"
            | "xscenario"
            | "xthen"
            | "xThen"
    );
    if !leaf {
        return None;
    }
    let mut w = inner.walk();
    let args = inner
        .children(&mut w)
        .find(|c| c.kind() == "value_arguments")?;
    let first = args.named_child(0)?;
    let name = node_text(first, source)
        .trim()
        .trim_matches('"')
        .to_string();
    Some((name, fname.to_string(), body))
}

fn kotest_kind(callee: &str, name: &str) -> TestKind {
    if callee.starts_with('x') || name.starts_with('!') {
        TestKind::Skipped
    } else if (callee.starts_with('f') && callee != "fun") || name.starts_with("f:") {
        TestKind::Focused
    } else {
        TestKind::Normal
    }
}

/// Kotest containers (`context`, `describe`, `xcontext`…).
fn kotest_container(call: Node<'_>, source: &str) -> Option<&'static str> {
    let inner = call.child(0)?;
    let (fname, recv) = call_parts(inner, source)?;
    if recv.is_some() {
        return None;
    }
    match fname {
        "context" | "describe" | "given" | "Given" | "when" | "When" | "feature" | "and" => {
            Some("normal")
        }
        "xcontext" | "xdescribe" | "xgiven" | "xGiven" | "xwhen" | "xWhen" | "xfeature" => {
            Some("skip")
        }
        "fcontext" | "fdescribe" | "fgiven" | "fwhen" | "ffeature" => Some("focus"),
        _ => None,
    }
}

/// Reads one node; returns the context of its children, or `None` to skip
/// them.
#[allow(clippy::too_many_arguments)]
fn walk<'t>(
    node: Node<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    ctx: Ctx,
    h: &FileHelpers,
    out: &mut FileAnalysis,
    tests: &mut Vec<crate::dataflow::DfTest<'t>>,
) -> Option<Ctx> {
    let mut ctx = ctx;
    match node.kind() {
        "class_declaration" | "object_declaration" => {
            let text = node_text(node, source);
            ctx.in_interface = text.trim_start().starts_with("interface")
                || node
                    .child(0)
                    .is_some_and(|c| node_text(c, source) == "interface")
                || {
                    let mut w = node.walk();
                    node.children(&mut w).any(|c| c.kind() == "interface")
                };
            let mut w = node.walk();
            ctx.in_spec = node.children(&mut w).any(|c| {
                c.kind() == "delegation_specifiers"
                    && node_text(c, source)
                        .split(['(', '<', ' ', '{'])
                        .next()
                        .is_some_and(|t| t.trim().ends_with("Spec"))
            });
        }
        "call_expression" if ctx.in_spec => {
            if let Some((name, callee, body)) = kotest_leaf(node, source) {
                let mut kind = kotest_kind(&callee, &name);
                if ctx.spec_skipped && kind != TestKind::Focused {
                    kind = TestKind::Skipped;
                } else if ctx.spec_focused && kind == TestKind::Normal {
                    kind = TestKind::Normal; // the focus is reported on the container
                }
                let t = FoundTest {
                    name,
                    node,
                    body: Some(body),
                    via: callee,
                    kind,
                    extra_text: common::preceding_comments(node, source),
                    hook_asserts: false,
                };
                record(t, source, file, h, out, tests);
                return None;
            }
            if let Some(c) = kotest_container(node, source) {
                match c {
                    "skip" => ctx.spec_skipped = true,
                    "focus" => {
                        let name = node_text(node.child(0).unwrap_or(node), source);
                        out.findings.push(make_finding(
                            FindingKind::FocusedTest,
                            Severity::High,
                            file,
                            node,
                            name,
                            format!(
                                "Kotest container `{name}` is focused: tests outside it do not run"
                            ),
                            source,
                        ));
                        ctx.spec_focused = true;
                    }
                    _ => {}
                }
            }
        }
        "function_declaration" => {
            let name = fun_name(node, source);
            if let Some((kind, via)) = junit_test(node, source) {
                let mut extra = common::preceding_comments(node, source);
                let anns = annotations(node, source);
                // JUnit 4 `@Test(expected = E::class)` fails unless E is thrown.
                let expects_throw = anns.iter().any(|a| {
                    let c: String = a.chars().filter(|c| !c.is_whitespace()).collect();
                    c.starts_with("@Test(") && c.contains("expected=")
                });
                extra.extend(anns);
                let t = FoundTest {
                    name,
                    node,
                    body: fun_body(node),
                    kind,
                    via,
                    extra_text: extra,
                    hook_asserts: expects_throw,
                };
                record(t, source, file, h, out, tests);
                return None;
            }
            if !is_test_file && !ctx.in_interface {
                production_fun(node, &name, source, file, out);
            }
        }
        _ => {}
    }
    Some(ctx)
}

fn record<'t>(
    t: FoundTest<'t>,
    source: &str,
    file: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
    tests: &mut Vec<crate::dataflow::DfTest<'t>>,
) {
    if let (Some(body), TestKind::Normal | TestKind::Parameterised | TestKind::Focused) =
        (t.body, t.kind)
    {
        tests.push(crate::dataflow::DfTest {
            name: t.name.clone(),
            node: t.node,
            body,
            checked_outside: t.hook_asserts,
        });
    }
    common::record_test(
        t,
        source,
        file,
        Family::Kotlin,
        &|n| assertion_at(n, source),
        h,
        &|n| written_callee(n, source),
        out,
    );
}

fn production_fun(fun: Node<'_>, name: &str, source: &str, file: &str, out: &mut FileAnalysis) {
    let is_override = has_modifier(fun, source, "override");
    if common::is_mock_name(name) {
        out.findings.push(make_finding(
            FindingKind::MockedProduction,
            Severity::High,
            file,
            fun,
            name,
            format!("Production Kotlin function `{name}` appears to be a mock or stub"),
            source,
        ));
    }
    let Some(body) = fun_body(fun) else { return };
    let block = body.named_child(0).filter(|b| b.kind() == "block");
    if let Some(b) = block
        && common::is_empty_block(b)
        && !is_override
        && !has_modifier(fun, source, "open")
        && !has_modifier(fun, source, "abstract")
        && !super::has_explanatory_comment(b, source)
    {
        out.findings.push(make_finding(
            FindingKind::PlaceholderImpl,
            Severity::Critical,
            file,
            fun,
            name,
            format!("Kotlin function `{name}` has an empty body"),
            source,
        ));
        return;
    }
    for n in common::descendants(body) {
        match n.kind() {
            "call_expression" => {
                // `TODO()` throws `NotImplementedError`.
                if call_parts(n, source).is_some_and(|(f, r)| f == "TODO" && r.is_none()) {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        n,
                        name,
                        format!("`TODO()` placeholder in `{name}`"),
                        source,
                    ));
                }
            }
            "jump_expression" | "throw_expression" => {
                let txt = node_text(n, source);
                if !txt.trim_start().starts_with("throw") {
                    continue;
                }
                let compact: String = txt.chars().filter(|c| !c.is_whitespace()).collect();
                let bare = compact.starts_with("throwNotImplementedError(")
                    || (compact.ends_with("UnsupportedOperationException()") && !is_override);
                if bare || common::is_placeholder_message(txt, true) {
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
            "catch_block" => {
                let mut w = n.walk();
                let children: Vec<Node<'_>> = n.named_children(&mut w).collect();
                let var = children
                    .iter()
                    .find(|c| c.kind() == "identifier")
                    .map(|c| node_text(*c, source))
                    .unwrap_or("");
                if let Some(b) = children.iter().rev().find(|c| c.kind() == "block")
                    && common::is_empty_block(*b)
                    && !common::is_ignored_name(var)
                    && !super::has_explanatory_comment(*b, source)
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

/// Helpers this file defines: non-test functions whose body asserts, and
/// what the others call.
pub fn file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut h = FileHelpers::default();
    for n in common::descendants(root) {
        if n.kind() != "function_declaration" || junit_test(n, source).is_some() {
            continue;
        }
        let name = fun_name(n, source);
        if returns_nothing(n, source) {
            h.no_return.insert(name.clone());
        } else {
            h.returns_value.insert(name.clone());
        }
        let Some(body) = fun_body(n) else { continue };
        let mut asserts = false;
        let mut callees = std::collections::BTreeSet::new();
        let mut sites = std::collections::BTreeSet::new();
        for c in common::descendants(body) {
            if matches!(assertion_at(c, source), Assertion::Yes) {
                asserts = true;
            }
            if let Some((f, _)) = call_parts(c, source) {
                callees.insert(f.to_string());
            }
            if let Some(w) = written_callee(c, source) {
                sites.insert(w);
            }
        }
        if asserts {
            h.asserting.insert(name);
        } else {
            h.record_call_sites(&name, sites);
            h.record_calls(&name, callees);
        }
    }
    h
}

/// A function declared with no return value: a block body with no return
/// type, or `: Unit`. An expression body (`fun f() = x`) returns `x`.
pub(crate) fn returns_nothing(fun: Node<'_>, source: &str) -> bool {
    let mut w = fun.walk();
    let kids: Vec<Node<'_>> = fun.children(&mut w).collect();
    let ty = kids
        .iter()
        .skip_while(|c| c.kind() != "function_value_parameters")
        .skip(1)
        .take_while(|c| c.kind() != "function_body")
        .skip_while(|c| c.kind() != ":")
        .nth(1);
    match ty {
        Some(t) => node_text(*t, source).trim() == "Unit",
        None => {
            fun_body(fun).is_some_and(|b| b.named_child(0).is_some_and(|c| c.kind() == "block"))
        }
    }
}
