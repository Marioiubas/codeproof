//! Kotlin: JUnit 4/5 and `kotlin.test` methods, Kotest specs, and the
//! production rules (placeholders, swallowed exceptions, mocks).

use super::common::{self, Assertion, ChainMemo, FoundTest, Link};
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
    let links = crate::walk::Links::new(root);
    // What the production rules read in each function body.
    let hits = if is_test_file {
        Default::default()
    } else {
        common::subtree_hits(
            root,
            |n| {
                (n.kind() == "function_declaration")
                    .then(|| fun_body(n))
                    .flatten()
            },
            |n| production_candidate(n, source),
        )
    };
    crate::walk::preorder_with(root, Ctx::default(), |node, ctx| {
        walk(
            node,
            &links,
            &hits,
            source,
            file,
            is_test_file,
            *ctx,
            h,
            out,
            &mut tests,
        )
    });
    // What those have to say is known; only their places are asked for.
    let findings = out.findings.len();
    let body_of = |f: Node<'t>| match f.kind() {
        "function_declaration" => fun_body(f),
        _ => Some(f),
    };
    for (_, body) in super::reading::others(root, source, body_of) {
        with_rules(source, h, |is_assertion, call_name| {
            common::count_assertions(
                body,
                source,
                file,
                "",
                Family::Kotlin,
                is_assertion,
                h,
                call_name,
                out,
            )
        });
    }
    out.findings.truncate(findings);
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
        Some(r) => format!(
            "{}.{name}",
            crate::dataflow::helpers::receiver_as_written(r)
        ),
        None => name.to_string(),
    })
}

/// Whether `n` calls a function of the project that checks nothing:
/// `assertPaid(x)`, `x shouldBePaid 1`, or the `assertThat(x)` a chain
/// starts with.
pub(crate) fn is_hollow(n: Node<'_>, source: &str, h: &FileHelpers) -> bool {
    if h.hollow.is_empty() && h.verdict(n).is_none() {
        return false;
    }
    let callee = match n.kind() {
        "infix_expression" => n.child(1).map(|o| node_text(o, source).to_string()),
        _ => written_callee(n, source),
    };
    callee.is_some_and(|c| h.hollow_at(&c, n) || h.starts_own_chain(&c))
}

pub(crate) fn is_assertion_name(name: &str) -> bool {
    // `expect*`: Strikt (`expectThat`), Kotest, Android Lint
    // (`.expect(…)`, `.expectClean()`).
    name.starts_with("assert")
        // Kluent's `should be equal to`, in backticks.
        || name.trim_start_matches('`').starts_with("should")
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
/// matcher (`x shouldBe y`). Chain walks are shared through `memo` (see
/// [`ChainMemo`]), as the rules ask about every node of a body.
pub(crate) fn assertion_in(n: Node<'_>, source: &str, memo: &ChainMemo) -> Assertion {
    match n.kind() {
        "infix_expression" => {
            let op = n.child(1).map(|o| node_text(o, source)).unwrap_or("");
            if op.trim_start_matches('`').starts_with("should") {
                return Assertion::Yes;
            }
        }
        // The grammar reads `assertFailsWith<E> { … }` (type arguments and
        // a trailing lambda, no parentheses) as `assertFailsWith < E > {…}`.
        "binary_expression" => {
            // The innermost left operand: every operator of a left-nested
            // chain (`a < b > c + d`) shares it.
            let leaf_asserts = |leaf: Node<'_>, op: Option<Node<'_>>| {
                leaf.kind() == "identifier"
                    && op.map(|o| node_text(o, source)) == Some("<")
                    && (is_assertion_name(node_text(leaf, source))
                        || (node_text(leaf, source) == "forAll" && forall_checks(source)))
            };
            let leftmost_asserts = memo.resolve(0, n, |x| match x.child_by_field_name("left") {
                Some(l) if l.child_by_field_name("left").is_some() => Link::Next(l),
                // The token after the leaf, read from the node holding it
                // rather than climbing back up to it.
                Some(l) => {
                    let mut w = x.walk();
                    let op = x.children(&mut w).skip_while(|c| *c != l).nth(1);
                    Link::Done(leaf_asserts(l, op))
                }
                None => Link::Done(leaf_asserts(x, x.next_sibling())),
            });
            if leftmost_asserts {
                return Assertion::Yes;
            }
        }
        "call_expression" => {
            if let Some((name, None)) = call_parts(n, source)
                && (is_stdlib_check(name)
                    || (name == "forAll" && forall_checks(source))
                    || (awaits_an_event(name) && imports(source, "app.cash.turbine.")))
            {
                return Assertion::Yes;
            }
            let chain_asserts = memo.resolve(1, n, |c| {
                if let Some((name, recv)) = call_parts(c, source)
                    && (is_assertion_name(name) || is_chained_check(name, recv))
                {
                    return Link::Done(true);
                }
                // Down the chain: `assertThat(x).isEqualTo(y)`.
                match c
                    .child(0)
                    .filter(|f| f.kind() == "navigation_expression")
                    .and_then(|f| f.child(0))
                    .filter(|r| r.kind() == "call_expression")
                {
                    Some(r) => Link::Next(r),
                    None => Link::Done(false),
                }
            });
            if chain_asserts {
                return Assertion::Yes;
            }
        }
        _ => {}
    }
    Assertion::No
}

/// Whether `forAll { a, b -> a + b == b + a }` is Kotest's, which fails when
/// its function returns `false`: not the inspector `list.forAll { … }`.
fn forall_checks(source: &str) -> bool {
    imports(source, "io.kotest.property.")
}

fn imports(source: &str, package: &str) -> bool {
    // Imports come before the first class.
    let end = source.find("class ").unwrap_or(source.len());
    let mut lines = source[..end].lines();
    lines.any(|l| {
        let of = l.trim().strip_prefix("import ");
        of.is_some_and(|l| l.trim_start().starts_with(package))
    })
}

/// Turbine's `flow.test { awaitItem() }`: fails where the flow gives none
/// in time, or something else.
fn awaits_an_event(name: &str) -> bool {
    matches!(name, "awaitItem" | "awaitComplete" | "awaitError")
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
    out.extend(super::decl::kotlin_detached_annotations(fun, source));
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
/// The last is whether its `.config(enabled = false)` disables it.
fn kotest_leaf<'t>(call: Node<'t>, source: &str) -> Option<(String, String, Node<'t>, bool)> {
    let (inner, disabled) = kotest_config(call.child(0)?, source);
    let lambda = {
        let mut w = call.walk();
        call.children(&mut w)
            .find(|c| c.kind() == "annotated_lambda")?
    };
    let body = lambda.named_child(0).unwrap_or(lambda);
    if inner.kind() == "string_literal" {
        let name = node_text(inner, source).trim_matches('"').to_string();
        return Some((name, "string".into(), body, disabled));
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
            | "expect"
            | "fexpect"
            | "xexpect"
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
    Some((name, fname.to_string(), body, disabled))
}

/// What `.config(…)` is called on (`test("…").config(enabled = false)`), and
/// whether it disables the test; `inner` itself without one.
fn kotest_config<'t>(inner: Node<'t>, source: &str) -> (Node<'t>, bool) {
    if call_parts(inner, source).is_some_and(|(f, r)| f == "config" && r.is_some())
        && let Some(on) = inner.child(0).and_then(|n| n.child(0))
    {
        let mut w = inner.walk();
        let disabled = inner
            .children(&mut w)
            .filter(|c| c.kind() == "value_arguments")
            .any(|a| {
                let a: String = node_text(a, source)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                a.contains("enabled=false")
            });
        return (on, disabled);
    }
    (inner, false)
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
    let (inner, disabled) = kotest_config(call.child(0)?, source);
    let (fname, recv) = call_parts(inner, source)?;
    if recv.is_some() {
        return None;
    }
    match fname {
        "context" | "describe" | "given" | "Given" | "when" | "When" | "feature" | "and"
            if disabled =>
        {
            Some("skip")
        }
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
    links: &crate::walk::Links<'t>,
    hits: &common::SubtreeHits<'t>,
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
            ctx.spec_skipped |= ctx.in_spec
                && annotations(node, source).iter().any(|a| {
                    let name = a
                        .trim_start_matches('@')
                        .split('(')
                        .next()
                        .unwrap_or(a)
                        .trim();
                    name.rsplit('.').next() == Some("Ignored")
                });
        }
        "call_expression" if ctx.in_spec => {
            if let Some((name, callee, body, disabled)) = kotest_leaf(node, source) {
                let mut kind = kotest_kind(&callee, &name);
                if disabled || (ctx.spec_skipped && kind != TestKind::Focused) {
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
                    extra_text: Vec::new(),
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
            if let Some((kind, via)) = junit_test(node, source).map(|(kind, via)| {
                // `@Disabled`/`@Ignore` on the class skips every test it
                // declares.
                match super::decl::jvm_enclosing_class_skip(node, links, source, "kotlin") {
                    Some(skip) if kind != TestKind::Skipped => (TestKind::Skipped, skip),
                    _ => (kind, via),
                }
            }) {
                let anns = annotations(node, source);
                // JUnit 4 `@Test(expected = E::class)` fails unless E is thrown.
                let expects_throw = anns.iter().any(|a| {
                    let c: String = a.chars().filter(|c| !c.is_whitespace()).collect();
                    c.starts_with("@Test(") && c.contains("expected=")
                });
                let t = FoundTest {
                    name,
                    node,
                    body: fun_body(node),
                    kind,
                    via,
                    extra_text: anns,
                    hook_asserts: expects_throw,
                };
                record(t, source, file, h, out, tests);
                return None;
            }
            if !is_test_file && !ctx.in_interface {
                production_fun(node, &name, hits, source, file, out);
            }
        }
        // One within a function is read with it.
        "property_declaration"
            if !is_test_file
                && !ctx.in_interface
                && links.parent(node).is_none_or(|p| p.kind() != "block") =>
        {
            production_property(node, source, file, out);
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
    with_rules(source, h, |is_assertion, call_name| {
        common::record_test(
            t,
            source,
            file,
            Family::Kotlin,
            is_assertion,
            h,
            call_name,
            out,
        )
    });
}

/// Gives `read` what says of a node whether it is an assertion, and what it
/// calls.
fn with_rules<T>(
    source: &str,
    h: &FileHelpers,
    read: impl FnOnce(&dyn Fn(Node<'_>) -> Assertion, &dyn Fn(Node<'_>) -> Option<String>) -> T,
) -> T {
    let memo = ChainMemo::default();
    let is_assertion = |n: Node<'_>| {
        // `throw AssertionError("...")`: the test fails explicitly.
        if matches!(n.kind(), "jump_expression" | "throw_expression") {
            let t = node_text(n, source).trim();
            if let Some(rest) = t.strip_prefix("throw")
                && rest.trim_start().starts_with("AssertionError")
            {
                return Assertion::Yes;
            }
        }
        if is_hollow(n, source, h) {
            return Assertion::No;
        }
        assertion_in(n, source, &memo)
    };
    read(&is_assertion, &|n| written_callee(n, source))
}

/// A node [`production_fun`] may report: a `TODO()` call, a throw, a
/// catch block.
fn production_candidate(n: Node<'_>, source: &str) -> bool {
    match n.kind() {
        "call_expression" => call_parts(n, source).is_some_and(|(f, r)| f == "TODO" && r.is_none()),
        "jump_expression" | "throw_expression" | "catch_block" => true,
        _ => false,
    }
}

/// A property whose value nobody has written: `val total: Int get() = TODO()`,
/// `by lazy { TODO() }`, `= TODO()`.
fn production_property(n: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    if !node_text(n, source).contains("TODO") {
        return;
    }
    let mut w = n.walk();
    let name = n
        .named_children(&mut w)
        .find(|c| c.kind() == "variable_declaration")
        .and_then(|v| v.named_child(0))
        .map_or("", |v| node_text(v, source).trim_matches('`'));
    crate::walk::preorder(n, |c, _| {
        match c.kind() {
            // Read by themselves.
            "class_body" | "function_declaration" => return crate::walk::Visit::Skip,
            "call_expression" if production_candidate(c, source) => {
                out.findings.push(make_finding(
                    FindingKind::PlaceholderImpl,
                    Severity::Critical,
                    file,
                    c,
                    name,
                    format!("`TODO()` placeholder in `{name}`"),
                    source,
                ));
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
}

fn production_fun<'t>(
    fun: Node<'t>,
    name: &str,
    hits: &common::SubtreeHits<'t>,
    source: &str,
    file: &str,
    out: &mut FileAnalysis,
) {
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
    if super::only_says_unwritten(
        block.or(body.named_child(0)).unwrap_or(body),
        source,
        &["error("],
    ) {
        out.findings.push(make_finding(
            FindingKind::PlaceholderImpl,
            Severity::Critical,
            file,
            fun,
            name,
            format!("Kotlin function `{name}` only says \"not implemented\""),
            source,
        ));
    }
    let all;
    let nodes = match hits.get(&body.id()) {
        Some(h) => h,
        None => {
            all = common::descendants(body);
            &all
        }
    };
    for &n in nodes {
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
                let bare = compact.starts_with("throwNotImplementedE") && compact.contains('(')
                    || (compact.ends_with("UnsupportedOperationException()") && !is_override);
                if bare || common::is_placeholder_message(n, source, true) {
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
    let (lost, unsettled) = super::chains_jvm::lost(root, source);
    let mut h = FileHelpers {
        lost,
        unsettled,
        ..FileHelpers::default()
    };
    let memo = ChainMemo::default();
    let funs: Vec<Node<'_>> = common::descendants(root)
        .into_iter()
        .filter(|n| n.kind() == "function_declaration" && junit_test(*n, source).is_none())
        .collect();
    // Every body read in one walk: a function nested in another is read
    // once, and what it calls added to the outer one's.
    let bodies: std::collections::HashSet<usize> = funs
        .iter()
        .filter_map(|n| fun_body(*n))
        .map(|b| b.id())
        .collect();
    let none = FileHelpers {
        lost: h.lost.clone(),
        constants: super::inert::constants(root, source),
        ..FileHelpers::default()
    };
    let reach = super::inert::Reach::new(
        funs.iter().filter_map(|n| fun_body(*n)).collect(),
        source,
        Family::Kotlin,
        &none,
    );
    let guards = super::guards::Guards::new(root, source);
    let summaries = crate::walk::fold_subtrees(
        root,
        &bodies,
        |c, s: &mut common::CallSummary| {
            if matches!(c.kind(), "jump_expression" | "throw_expression")
                && node_text(c, source).trim_start().starts_with("throw")
                && reach.counts(c)
            {
                s.throws(c, &guards, source);
            }
            // `order!!` throws when there is none.
            if c.kind() == "unary_expression"
                && c.child(1).is_some_and(|o| o.kind() == "!!")
                && reach.counts(c)
            {
                s.fails();
            }
            let call = call_parts(c, source);
            let asserts = matches!(assertion_in(c, source, &memo), Assertion::Yes);
            if (call.is_none() && !asserts) || !reach.counts(c) {
                return;
            }
            // Only an assertion that is not tautological
            // (`assertEquals(v, v)`) checks something; a chain is read at
            // its end.
            let checks = crate::dataflow::helpers::checks_something(c, source, Family::Kotlin);
            if asserts && !crate::dataflow::helpers::is_chain_receiver(c, source) && checks {
                s.asserts = true;
            }
            if let Some((f, _)) = call {
                s.callees.insert(f.to_string());
            } else if checks {
                // `x shouldBe y`.
                s.fails();
                s.asserts_itself |= asserts;
            }
            if let Some(w) = written_callee(c, source) {
                // `PayAssert(got)` makes one; its methods assert.
                let name = w.rsplit('.').next().unwrap_or(&w);
                if checks && !name.starts_with(char::is_uppercase) {
                    s.may_fail(&w, asserts);
                }
                let (args, _) = crate::dataflow::defs::kotlin_args(c);
                s.calls.insert((w.clone(), args));
                s.hands_over(c, source, Family::Kotlin);
                s.sites.insert(w);
            }
        },
        common::CallSummary::merge,
    );
    let (owners, within) = crate::dataflow::owners::Owners::read(root, source, |n| {
        n.kind() == "function_declaration" && junit_test(n, source).is_some()
    });
    h.owners = owners;
    let mut judged = std::collections::BTreeMap::new();
    for n in funs {
        let name = fun_name(n, source);
        if returns_nothing(n, source) {
            h.no_return.insert(name.clone());
        } else {
            h.returns_value.insert(name.clone());
        }
        let Some(body) = fun_body(n) else { continue };
        let s = &summaries[&body.id()];
        let owner = within.get(&n.id());
        h.note_calls(owner, &name, s);
        let given = n
            .child_by_field_name("parameters")
            .or_else(|| {
                let mut w = n.walk();
                n.children(&mut w)
                    .find(|c| c.kind() == "function_value_parameters")
            })
            .map_or("", |p| node_text(p, source));
        // One that returns something leaves the check to its caller, and one
        // that calls its parameter (`block()`) runs what the test passed.
        let given = |c: &String| {
            given
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|w| w == c)
        };
        let given = s.callees.iter().any(given);
        let returns_this = return_type(n, source).is_some_and(|t| owner.is_some_and(|o| o == t));
        let leaves = given
            || !leaves_nothing_to_check(n, source)
                && crate::dataflow::helpers::leaves_something(s, returns_this);
        judged.insert(
            body.start_byte(),
            s.judged(body, source, leaves, |c| h.owners.imports(c)),
        );
        if given {
            h.note_ways(&name, [crate::dataflow::helpers::BY_ITSELF.to_string()]);
        } else if !leaves_nothing_to_check(n, source) {
            h.note_returned(&name, s, returns_this);
        }
        if s.is_check(body, source) {
            // Kept as well: `assertPaid` may turn out to check nothing.
            h.record_calls(&name, s.callees.clone());
            h.asserting.insert(name);
        } else {
            h.record_call_sites(&name, s.sites.clone());
            h.record_calls(&name, s.callees.clone());
        }
    }
    crate::dataflow::helpers::note_receivers(&mut h, root, source);
    h.collection.extended = super::collected::extended_classes(root, source);
    h.library_values = crate::dataflow::library_types::values(root, source, Family::Kotlin);
    h.defs = crate::dataflow::defs::Defs::read(Family::Kotlin, root, source, judged);
    h
}

/// A comparison, or a yes or no made of some.
fn compares(value: Node<'_>) -> bool {
    value.kind() == "binary_expression"
        && value.child(1).is_some_and(|o| {
            matches!(
                o.kind(),
                "==" | "!=" | "===" | "!==" | "<" | ">" | "<=" | ">=" | "&&" | "||"
            )
        })
}

/// One that returns nothing, or a boolean that a caller of an `assertPaid`
/// would not look at.
fn leaves_nothing_to_check(fun: Node<'_>, source: &str) -> bool {
    returns_nothing(fun, source)
        || return_type(fun, source) == Some("Boolean")
        // `private fun check(a: Int, b: Int) = a == b`
        || return_type(fun, source).is_none()
            && fun_body(fun).and_then(|b| b.named_child(0)).is_some_and(compares)
        // `fun assertPaid(x: Int) = Unit`
        || fun_body(fun).is_some_and(|b| node_text(b, source).trim_start_matches(['=', ' ']) == "Unit")
}

/// The return type a function declares.
fn return_type<'s>(fun: Node<'_>, source: &'s str) -> Option<&'s str> {
    let mut w = fun.walk();
    let kids: Vec<Node<'_>> = fun.children(&mut w).collect();
    let ty = kids
        .iter()
        .skip_while(|c| c.kind() != "function_value_parameters")
        .skip(1)
        .take_while(|c| c.kind() != "function_body")
        .skip_while(|c| c.kind() != ":")
        .nth(1)?;
    Some(node_text(*ty, source).trim())
}

/// A function declared with no return value: a block body with no return
/// type, or `: Unit`. An expression body (`fun f() = x`) returns `x`.
pub(crate) fn returns_nothing(fun: Node<'_>, source: &str) -> bool {
    match return_type(fun, source) {
        Some(t) => t == "Unit",
        None => {
            fun_body(fun).is_some_and(|b| b.named_child(0).is_some_and(|c| c.kind() == "block"))
        }
    }
}
