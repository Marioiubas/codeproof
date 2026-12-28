//! Java `@Test` data-flow (CP009, CP012).

use super::*;

/// Runs conservative intraprocedural assertion data-flow analysis on Java `@Test` methods.
pub fn analyze_java_dataflow(root: Node<'_>, source: &str, file: &str, out: &mut FileAnalysis) {
    let h = helpers::java_file_helpers(root, source).with_package(None);
    analyze_java_dataflow_with_helpers(root, source, file, &h, out);
}

/// [`analyze_java_dataflow`] with the helpers the file sees, its
/// own and those of its package (see
/// [`helpers::package_scope`]): assertion helpers from sibling test
/// classes, and the repository's `void` methods, whose calls discard
/// nothing.
pub fn analyze_java_dataflow_with_helpers(
    root: Node<'_>,
    source: &str,
    file: &str,
    resolved: &helpers::FileHelpers,
    out: &mut FileAnalysis,
) {
    let mut asserting = resolved.clone();
    collect_java_assertion_helpers(root, source, &mut asserting.asserting);
    let void_methods: BTreeSet<String> = resolved
        .no_return
        .iter()
        .filter(|n| resolved.returns_nothing(n))
        .cloned()
        .collect();
    visit_java_tests(root, source, file, false, &asserting, &void_methods, out);
}

/// Names of non-test methods in this file whose body asserts. A test that
/// calls such a helper is asserting through it (e.g. `assertRoundTrip(x)`).
pub(super) fn collect_java_assertion_helpers(
    root: Node<'_>,
    source: &str,
    out: &mut BTreeSet<String>,
) {
    // Read once for the file: a body's own text holds its nested
    // methods' too, so reading each body would be quadratic in nesting.
    let words = helpers::WordsAt::new(source, &["assert", "fail(", "verify(", "expect("]);
    crate::walk::preorder(root, |node, _| {
        if node.kind() == "method_declaration" {
            let anns = collect_java_method_annotations(node, source);
            if !anns
                .iter()
                .any(|a| crate::analyzer::decl::java_test_annotation(a).is_some())
                && !crate::analyzer::decl::java_junit3_test(node, source)
                && let (Some(name), Some(body)) = (
                    node.child_by_field_name("name"),
                    node.child_by_field_name("body"),
                )
                && words.within(body)
            {
                out.insert(node_text(name, source).trim().to_string());
            }
        }
        Visit::Descend
    });
}

/// True for a call that is an assertion: a JUnit/TestNG/Hamcrest assert, a
/// custom `assert*`/`fail` helper, a same-file helper that asserts, or a
/// fluent chain rooted in `assertThat`/`assertWithMessage`/`verify`/`expect`
/// (Truth, AssertJ, Mockito), or in `expect.that(...)` (Truth's `Expect`
/// rule).
pub(super) fn is_java_assertion_call(
    call: Node<'_>,
    source: &str,
    helpers: &helpers::FileHelpers,
) -> bool {
    let mut cur = Some(call);
    // Further down the chain is a link that is not known to check nothing.
    let mut linked = false;
    while let Some(c) = cur.filter(|c| c.kind() == "method_invocation") {
        if let Some(n) = c.child_by_field_name("name") {
            let name = node_text(n, source).trim();
            // `verify`/`expect` are also common production method names
            // (`AuthService.verify(token)`): count them only when called
            // unqualified (static import), on a chain, or on a known
            // assertion library.
            let receiver_is_library = match c.child_by_field_name("object") {
                None => true,
                Some(o) if o.kind() == "method_invocation" => true,
                Some(o) => is_java_assertion_library(node_text(o, source).trim(), source),
            };
            // `thrown.expect(E.class)`, `inOrder.verify(mock).call()`,
            // `collector.checkThat(x, is(3))`.
            let on_checker = c.child_by_field_name("object").is_some_and(|o| {
                let o = node_text(o, source).trim();
                let o = o.strip_prefix("this.").unwrap_or(o);
                o.len() <= super::owners::LONGEST
                    && ((name.starts_with("verify") || name.starts_with("expect"))
                        && helpers.checkers.contains(o)
                        || helpers.checkers.contains(&format!("{o}.{name}")))
            });
            // BDDMockito's `then(mock).should().call()` and AssertJ's
            // `then(x).isEqualTo(y)`: not `then(x)` alone.
            let bdd = c.id() != call.id()
                && ((name == "should" && is_java_call_after(c, source, &["then"]))
                    || (name == "then"
                        && c.child_by_field_name("object").is_none()
                        && helpers.checkers.contains("then(")));
            // Truth's `Expect` rule: `expect.that(x).isTrue()`,
            // `expect.withMessage(m).that(x)...`.
            let on_expect_rule = matches!(name, "that" | "withMessage" | "about")
                && c.child_by_field_name("object").is_some_and(|o| {
                    o.kind() == "identifier" && node_text(o, source).trim() == "expect"
                });
            // The project's own, with nothing in its body that checks; and
            // what starts a chain of only such.
            let receiver = c.child_by_field_name("object");
            let verdict = helpers.verdict(c);
            if (verdict.is_some() || helpers.may_be_own(name))
                && receiver.is_none_or(|o| o.byte_range().len() <= super::owners::LONGEST)
            {
                let written = match receiver {
                    Some(o) => {
                        format!("{}.{name}", helpers::as_written(node_text(o, source)))
                    }
                    None => name.to_string(),
                };
                if helpers.hollow_at(&written, c) || !linked && helpers.starts_own_chain(&written) {
                    cur = receiver;
                    continue;
                }
            }
            linked = true;
            if is_java_assertion_name(name)
                || on_expect_rule
                || on_checker
                || bdd
                || name.starts_with("assert")
                || name == "fail"
                || ((name.starts_with("verify") || name.starts_with("expect"))
                    && receiver_is_library)
                || verdict.is_some_and(|v| v.asserts)
                || (verdict.is_none()
                    && helpers.asserting.contains(name)
                    && c.child_by_field_name("object").is_none_or(|o| {
                        helpers.reaches(&format!("{}.{name}", node_text(o, source).trim()))
                    }))
                || is_java_library_check(name, c, source)
            {
                return true;
            }
        }
        cur = c.child_by_field_name("object");
    }
    false
}

/// Whether `call` is made on what one of `starts` returned, however far down
/// the chain.
fn is_java_call_after(call: Node<'_>, source: &str, starts: &[&str]) -> bool {
    let mut cur = call.child_by_field_name("object");
    while let Some(c) = cur.filter(|c| c.kind() == "method_invocation") {
        if c.child_by_field_name("name")
            .is_some_and(|n| starts.contains(&node_text(n, source).trim()))
        {
            return true;
        }
        cur = c.child_by_field_name("object");
    }
    false
}

/// The checks of libraries whose assertions are not named `assert*`:
/// MockMvc's `andExpect`, REST Assured's `then().statusCode(200)`,
/// Awaitility's `await().until(…)` and ArchUnit's `should()….check(classes)`.
/// Each needs the library's own call earlier in the chain.
fn is_java_library_check(name: &str, call: Node<'_>, source: &str) -> bool {
    let after = |starts: &[&str]| is_java_call_after(call, source, starts);
    match name {
        "shouldHaveNoInteractions"
        | "shouldHaveNoMoreInteractions"
        | "shouldHaveZeroInteractions" => after(&["then"]),
        "andExpect" | "andExpectAll" => after(&["perform"]),
        "statusCode" | "body" | "header" | "contentType" | "time" => after(&["then"]),
        "until" | "untilAsserted" | "untilTrue" | "untilFalse" => {
            after(&["await", "given", "with"])
        }
        // `server.verify(getRequestedFor(urlEqualTo("/pay")))`, on a server
        // of WireMock's.
        "verify" => {
            imports_from(source, "com.github.tomakehurst.wiremock.")
                && call
                    .child_by_field_name("arguments")
                    .is_some_and(|a| node_text(a, source).contains("RequestedFor("))
        }
        // `rule.check(classes)` on an `ArchRule` made before.
        "check" => after(&["should"]) || imports_from(source, "com.tngtech.archunit."),
        // Selenide's `$("#price").shouldHave(text("100"))`.
        _ if name.starts_with("should") => {
            ["should", "shouldBe", "shouldHave", "shouldNot"]
                .iter()
                .filter_map(|p| name.strip_prefix(p))
                .any(|rest| rest.is_empty() || matches!(rest, "Be" | "Have" | "Size"))
                && call.child_by_field_name("object").is_some()
                && imports_from(source, "com.codeborne.selenide.")
        }
        _ => false,
    }
}

/// Whether a Java file imports something from a package.
fn imports_from(source: &str, package: &str) -> bool {
    // Imports come before the first class.
    let end = source.find("class ").unwrap_or(source.len());
    ["import ", "import static "]
        .iter()
        .any(|i| source[..end].contains(&format!("{i}{package}")))
}

/// True if a lambda passed to this call (or to any call of its chain)
/// asserts.
fn java_lambda_asserts(call: Node<'_>, source: &str, helpers: &helpers::FileHelpers) -> bool {
    let mut stack = vec![call];
    while let Some(n) = stack.pop() {
        if n.kind() == "lambda_expression" {
            let mut inner = vec![n];
            while let Some(m) = inner.pop() {
                if m.kind() == "method_invocation" && is_java_assertion_call(m, source, helpers) {
                    return true;
                }
                let mut w = m.walk();
                inner.extend(m.children(&mut w));
            }
            continue;
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    false
}

/// Receivers whose `verify*`/`expect*` methods are assertions.
fn is_java_assertion_library(receiver: &str, source: &str) -> bool {
    let base = receiver.rsplit('.').next().unwrap_or(receiver);
    // ApprovalTests' `Approvals`, `JsonApprovals`, `CombinationApprovals`:
    // not the project's `orderApprovals`.
    (base.ends_with("Approvals")
        && base.starts_with(char::is_uppercase)
        && (receiver.starts_with("org.approvaltests.")
            || imports_from(source, "org.approvaltests.")))
        || matches!(
            base,
            "Mockito"
                | "BDDMockito"
                | "EasyMock"
                | "PowerMockito"
                | "Truth"
                | "Truth8"
                | "Assertions"
                | "Assert"
                | "Assume"
                | "StepVerifier"
                | "WireMock"
                | "MockMvcResultMatchers"
        )
}

/// The local that `a`, an argument, hands over: by itself, or as the object
/// of a method (`bus.subscribe(seen::add)`), which its receiver can then call.
fn handed_local<'s>(a: Node<'_>, source: &'s str) -> Option<&'s str> {
    let of = match a.kind() {
        "identifier" => Some(a),
        "method_reference" => a.named_child(0).filter(|o| o.kind() == "identifier"),
        _ => None,
    };
    of.map(|n| node_text(n, source).trim())
}

/// Collects identifiers that escape or are mutated within a test body.
pub(super) fn collect_java_escaped_locals(
    node: Node<'_>,
    source: &str,
    helpers: &helpers::FileHelpers,
    out: &mut BTreeSet<String>,
) {
    let mark_ids = |n: Node<'_>, out: &mut BTreeSet<String>| {
        let mut ids = Vec::new();
        collect_java_identifiers(n, source, &mut ids);
        out.extend(ids);
    };
    // Iterative, never bounded: a write missed here would leave a local
    // looking constant (a CP009 false positive).
    //
    // The receivers of a chain that is no assertion: asked about again, each
    // would be read to its start.
    let mut denied = std::collections::HashSet::new();
    crate::walk::preorder(node, |node, _| {
        // Calls inside an assertion only read their operands
        // (`assertEquals(3, s.length())`); they do not make a local escape.
        if node.kind() == "method_invocation" {
            if !denied.remove(&node.id()) && is_java_assertion_call(node, source, helpers) {
                return Visit::Skip;
            }
            denied.extend(node.child_by_field_name("object").map(|o| o.id()));
        }
        match node.kind() {
            "assert_statement" => return Visit::Skip,
            "update_expression" => mark_ids(node, out),
            "assignment_expression" => {
                let op = node
                    .child_by_field_name("operator")
                    .map(|o| node_text(o, source).trim())
                    .unwrap_or("=");
                if op != "="
                    && let Some(left) = node.child_by_field_name("left")
                {
                    mark_ids(left, out);
                }
            }
            // Every identifier of the lambda is marked: nothing below it
            // can add one (and descending would mark nested lambdas again,
            // quadratic in their depth).
            "lambda_expression" => {
                mark_ids(node, out);
                return Visit::Skip;
            }
            "method_invocation" => {
                if let Some(obj) = node.child_by_field_name("object")
                    && obj.kind() == "identifier"
                {
                    out.insert(node_text(obj, source).trim().to_string());
                }
                if let Some(args) = node.child_by_field_name("arguments") {
                    let mut w = args.walk();
                    for a in args.named_children(&mut w) {
                        out.extend(handed_local(a, source).map(str::to_string));
                    }
                }
            }
            "object_creation_expression" => {
                if let Some(args) = node.child_by_field_name("arguments") {
                    let mut w = args.walk();
                    for a in args.named_children(&mut w) {
                        out.extend(handed_local(a, source).map(str::to_string));
                    }
                }
            }
            _ => {}
        }
        Visit::Descend
    });
}

/// True when the call (or the root of its fluent chain) is a known assertion
/// library entry point rather than a project-specific helper.
pub(super) fn is_java_library_assertion(call: Node<'_>, source: &str) -> bool {
    let mut cur = Some(call);
    while let Some(c) = cur.filter(|c| c.kind() == "method_invocation") {
        if let Some(n) = c.child_by_field_name("name") {
            let name = node_text(n, source).trim();
            if is_java_assertion_name(name)
                || matches!(
                    name,
                    "assertWithMessage" | "assertAbout" | "verify" | "expect"
                )
            {
                return true;
            }
        }
        cur = c.child_by_field_name("object");
    }
    false
}

/// Joins the origins of the arguments of every call in a fluent chain, so
/// `assertThat(actual).isEqualTo("x")` depends on `actual`, not just `"x"`.
pub(super) fn eval_java_chain_args(
    call: Node<'_>,
    source: &str,
    state: &JavaTestState<'_>,
) -> ValueOrigin {
    let mut out = ValueOrigin::LocalPure;
    let mut cur = Some(call);
    while let Some(c) = cur {
        match c.kind() {
            "method_invocation" => {
                out = out.join(eval_java_args(c, source, state));
                cur = c.child_by_field_name("object");
            }
            _ => {
                out = out.join(eval_java_expr(c, source, state));
                cur = None;
            }
        }
    }
    out
}

/// Analyses every `@Test` method under `root`, in document order; methods
/// of an interface are not tests. Iterative: a test is not searched for
/// nested tests.
pub(super) fn visit_java_tests(
    root: Node<'_>,
    source: &str,
    file: &str,
    in_interface: bool,
    helpers: &helpers::FileHelpers,
    void_methods: &BTreeSet<String>,
    out: &mut FileAnalysis,
) {
    let mut classes = java_mocks::Classes::default();
    let mut unclear = BTreeSet::new();
    // The classes around the node that is read.
    let mut around: Vec<Node<'_>> = Vec::new();
    // (in an interface, in a class skipped as a whole)
    crate::walk::preorder_with(
        root,
        (in_interface, false),
        |node, &(in_interface, class_skipped)| {
            if node.kind() == "interface_declaration" {
                return Some((true, class_skipped));
            }
            if node.kind() == "class_declaration" {
                around.retain(|c| c.end_byte() > node.start_byte());
                around.push(node);
                let skipped = class_skipped
                    || crate::analyzer::decl::jvm_annotations(node, source)
                        .iter()
                        .any(|a| crate::analyzer::decl::annotation_skips("java", a));
                return Some((in_interface, skipped));
            }
            if !in_interface && node.kind() == "method_declaration" {
                let anns = collect_java_method_annotations(node, source);
                let is_test = anns
                    .iter()
                    .any(|a| crate::analyzer::decl::java_test_annotation(a).is_some())
                    || crate::analyzer::decl::java_junit3_test(node, source);
                let is_skipped = anns.iter().any(|a| {
                    a.starts_with("@Disabled")
                        || a.starts_with("@Ignore")
                        || crate::analyzer::decl::java_test_annotation(a)
                            == Some(crate::model::TestKind::Skipped)
                }) || (is_test && class_skipped);
                if is_test && !is_skipped {
                    let method_name = node
                        .child_by_field_name("name")
                        .map(|n| node_text(n, source).trim())
                        .unwrap_or("<anonymous>");
                    if let Some(body) = node.child_by_field_name("body") {
                        analyze_java_test_body(
                            body,
                            source,
                            file,
                            method_name,
                            helpers,
                            void_methods,
                            out,
                        );
                        around.retain(|c| c.end_byte() > node.start_byte());
                        match classes.judge(node, body, &around, source, helpers) {
                            Some(java_mocks::Of::Only(at, asks)) => {
                                out.findings
                                    .push(only_mocks(at, asks, method_name, file, source));
                            }
                            Some(java_mocks::Of::Unclear) => {
                                unclear.insert(node.start_position().row + 1);
                            }
                            None => {}
                        }
                    }
                    return None;
                }
            }
            Some((in_interface, class_skipped))
        },
    );
    super::unclear::note(&unclear, out);
}

fn only_mocks(
    at: Node<'_>,
    asks: bool,
    test: &str,
    file: &str,
    source: &str,
) -> crate::model::Finding {
    let mut finding = make_finding(
        FindingKind::CriticalBehaviorHiddenBehindMocks,
        Severity::High,
        file,
        at,
        test,
        format!(
            "Java test `{test}` {}: call the real code, and mock only what it depends on",
            super::plain::what(asks)
        ),
        source,
    );
    finding.confidence = Confidence::High;
    finding
}

pub(super) fn collect_java_method_annotations(method: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = method.walk();
    for ch in method.children(&mut w) {
        if ch.kind() == "modifiers" {
            let mut mw = ch.walk();
            for m in ch.children(&mut mw) {
                if m.kind() == "marker_annotation" || m.kind() == "annotation" {
                    out.push(node_text(m, source).trim().to_string());
                }
            }
        }
    }
    out
}

pub(super) struct JavaTestState<'a> {
    helpers: &'a helpers::FileHelpers,
    /// See [`java_made`].
    made: BTreeSet<&'a str>,
    /// Locals that are mutated in place or handed to other code, so their
    /// final value may come from production code even if initialised from a
    /// literal (`count++`, `list.add(x)`, `new Writer(buffer)`, lambdas).
    escaped: BTreeSet<String>,
    env: BTreeMap<String, ValueOrigin>,
    /// What each variable was last set to, as written.
    written: super::outcome::Written<'a>,
    asserted_identifiers: BTreeSet<String>,
    assertions: Vec<AssertionRecord<'a>>,
    ignored_calls: Vec<(Node<'a>, String, Vec<String>)>,
    budget: Budget,
}

pub(super) fn analyze_java_test_body<'a>(
    body: Node<'a>,
    source: &'a str,
    file: &str,
    method_name: &str,
    helpers: &'a helpers::FileHelpers,
    void_methods: &BTreeSet<String>,
    out: &mut FileAnalysis,
) {
    let mut escaped = BTreeSet::new();
    collect_java_escaped_locals(body, source, helpers, &mut escaped);
    let mut state = JavaTestState {
        helpers,
        made: java_made(body, source),
        escaped,
        env: BTreeMap::new(),
        written: BTreeMap::new(),
        asserted_identifiers: BTreeSet::new(),
        assertions: Vec::new(),
        ignored_calls: Vec::new(),
        budget: Budget::default(),
    };
    analyze_java_block(body, source, &mut state);
    // Too deep to evaluate (see `MAX_EVAL_DEPTH`): not judged.
    if state.budget.exceeded() {
        return;
    }
    // A `void` method returns nothing to discard.
    state.ignored_calls.retain(|(call, sym, _)| {
        let base = sym.rsplit('.').next().unwrap_or(sym);
        let call = call.named_child(0).unwrap_or(*call);
        match helpers.verdict(call) {
            Some(_) => !helpers.nothing_at(base, call),
            None => !void_methods.contains(base),
        }
    });

    let mut emitted_disconnected = false;
    let mut has_non_pure_assertion = false;
    for rec in &state.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                if is_constant_java_text(rec.text) {
                    continue;
                }
                emitted_disconnected = true;
                let mut finding = make_finding(
                    FindingKind::DisconnectedAssertion,
                    Severity::High,
                    file,
                    rec.node,
                    method_name,
                    format!(
                        "Java assertion `{}` in `{method_name}` checks only local constants/literals with no data-flow dependency on production code",
                        rec.text.lines().next().unwrap_or("").trim()
                    ),
                    source,
                );
                finding.confidence = Confidence::High;
                out.findings.push(finding);
            }
            ValueOrigin::ProductionDerived
            | ValueOrigin::MockedProduction
            | ValueOrigin::Unknown => {
                has_non_pure_assertion = true;
            }
        }
    }

    if !state.ignored_calls.is_empty()
        && !has_non_pure_assertion
        && !super::counted_more_than_seen(out, method_name, body, source, state.assertions.len())
    {
        for (stmt_node, sym, captures) in &state.ignored_calls {
            if captures
                .iter()
                .any(|id| state.asserted_identifiers.contains(id))
            {
                continue;
            }
            let mut finding = make_finding(
                FindingKind::IgnoredProductionReturn,
                Severity::Medium,
                file,
                *stmt_node,
                sym,
                format!(
                    "Java test `{method_name}` invokes `{sym}` but discards its return value without asserting production-derived state"
                ),
                source,
            );
            finding.confidence = if emitted_disconnected || state.assertions.is_empty() {
                Confidence::High
            } else {
                Confidence::Medium
            };
            out.findings.push(finding);
        }
    }
}

pub(super) fn analyze_java_block<'a>(
    block: Node<'a>,
    source: &'a str,
    state: &mut JavaTestState<'a>,
) {
    let mut w = block.walk();
    for stmt in block.children(&mut w) {
        analyze_java_stmt(stmt, source, state);
    }
}

/// Analyses one statement, following nested statements within the test's
/// [`Budget`].
pub(super) fn analyze_java_stmt<'a>(
    stmt: Node<'a>,
    source: &'a str,
    state: &mut JavaTestState<'a>,
) {
    if !state.budget.enter() {
        return;
    }
    java_stmt(stmt, source, state);
    state.budget.leave();
}

fn java_stmt<'a>(stmt: Node<'a>, source: &'a str, state: &mut JavaTestState<'a>) {
    match stmt.kind() {
        "local_variable_declaration" => {
            let mut w = stmt.walk();
            for ch in stmt.named_children(&mut w) {
                if ch.kind() == "variable_declarator"
                    && let Some(name_node) = ch.child_by_field_name("name")
                {
                    let name = node_text(name_node, source).trim().to_string();
                    state.written.insert(
                        node_text(name_node, source).trim(),
                        ch.child_by_field_name("value")
                            .map_or("", |v| node_text(v, source).trim()),
                    );
                    let origin = ch
                        .child_by_field_name("value")
                        .map(|v| eval_java_expr(v, source, state))
                        .unwrap_or(ValueOrigin::LocalPure);
                    state.env.insert(name, origin);
                }
            }
        }
        "expression_statement" => {
            let mut w = stmt.walk();
            if let Some(expr) = stmt.named_children(&mut w).next() {
                match expr.kind() {
                    "assignment_expression" => {
                        if let (Some(left), Some(right)) = (
                            expr.child_by_field_name("left"),
                            expr.child_by_field_name("right"),
                        ) {
                            let origin = eval_java_expr(right, source, state);
                            let name = node_text(left, source).trim().to_string();
                            state.written.insert(
                                node_text(left, source).trim(),
                                node_text(right, source).trim(),
                            );
                            state.env.insert(name, origin);
                        }
                    }
                    "method_invocation" if expr.child_by_field_name("name").is_some() => {
                        if is_java_assertion_call(expr, source, state.helpers) {
                            let mut ids = Vec::new();
                            collect_java_identifiers(expr, source, &mut ids);
                            for id in ids {
                                state.asserted_identifiers.insert(id);
                            }
                            // A custom helper (`assertRoundTrip("[1]")`) exercises
                            // production code inside itself; literal arguments do not
                            // make it disconnected.
                            let origin = if is_java_library_assertion(expr, source) {
                                eval_java_chain_args(expr, source, state)
                            } else {
                                ValueOrigin::Unknown
                            };
                            state.assertions.push(AssertionRecord {
                                node: stmt,
                                origin,
                                text: node_text(expr, source).trim(),
                            });
                        } else if java_lambda_asserts(expr, source, state.helpers) {
                            // `outputs.forEach((k, v) -> assertThat(...))`:
                            // the call exists to run the assertions in its
                            // lambda, not for a return value.
                        } else if let Some(sym) = java_ignored_prod_call(expr, source) {
                            let mut captures = Vec::new();
                            collect_java_identifiers(expr, source, &mut captures);
                            state.ignored_calls.push((stmt, sym, captures));
                        }
                    }
                    _ => {}
                }
            }
        }
        // `assert total == 6 : "total";`
        "assert_statement" => {
            let Some(asked) = stmt.named_child(0) else {
                return;
            };
            if !java_keyword_checks(stmt, source, &state.made) {
                return;
            }
            let mut ids = Vec::new();
            collect_java_identifiers(asked, source, &mut ids);
            state.asserted_identifiers.extend(ids);
            state.assertions.push(AssertionRecord {
                node: stmt,
                origin: eval_java_expr(asked, source, state),
                text: node_text(stmt, source).trim(),
            });
        }
        "if_statement"
        | "for_statement"
        | "enhanced_for_statement"
        | "while_statement"
        | "try_statement"
        | "try_with_resources_statement"
        | "block" => {
            let before = state.env.clone();
            // `thrown`, set where the calls of the `try` threw, is theirs.
            let told = if stmt.kind().starts_with("try") {
                super::outcome::told(stmt, source, &state.written)
            } else {
                Vec::new()
            };
            let decided = if told.is_empty() {
                ValueOrigin::LocalPure
            } else {
                java_try_origin(stmt, source, state)
            };
            let mut w = stmt.walk();
            for ch in stmt.named_children(&mut w) {
                if ch.kind() == "block" {
                    analyze_java_block(ch, source, state);
                } else {
                    analyze_java_stmt(ch, source, state);
                }
            }
            for (k, prev) in before {
                if let Some(cur) = state.env.get_mut(&k)
                    && *cur != prev
                {
                    *cur = prev.join(*cur);
                }
            }
            for name in told {
                if let Some(cur) = state.env.get_mut(name) {
                    *cur = cur.join(decided);
                }
            }
        }
        _ => {}
    }
}

/// What the calls in the body of a `try` come from.
fn java_try_origin(stmt: Node<'_>, source: &str, state: &JavaTestState<'_>) -> ValueOrigin {
    let mut origin = ValueOrigin::LocalPure;
    let parts = [
        stmt.child_by_field_name("resources"),
        stmt.child_by_field_name("body"),
    ];
    for part in parts.into_iter().flatten() {
        crate::walk::preorder(part, |n, _| match n.kind() {
            "object_creation_expression" => {
                origin = origin.join(eval_java_expr(n, source, state));
                Visit::Skip
            }
            // An assertion's operands are what it is about.
            "method_invocation" if !is_java_assertion_call(n, source, state.helpers) => {
                origin = origin.join(eval_java_expr(n, source, state));
                Visit::Skip
            }
            "throw_statement" => Visit::Skip,
            _ => Visit::Descend,
        });
    }
    origin
}

pub(super) fn is_java_assertion_name(name: &str) -> bool {
    matches!(
        name,
        "assertEquals"
            | "assertNotEquals"
            | "assertTrue"
            | "assertFalse"
            | "assertNotNull"
            | "assertNull"
            | "assertSame"
            | "assertNotSame"
            | "assertThrows"
            | "assertDoesNotThrow"
            | "assertArrayEquals"
            | "assertThat"
    )
}

pub(super) fn is_constant_java_text(text: &str) -> bool {
    super::assertion::is_constant(super::assertion::Family::Java, text)
}

/// The locals of a test that are given `new X()` and nothing else.
pub(crate) fn java_made<'s>(body: Node<'_>, source: &'s str) -> BTreeSet<&'s str> {
    let (mut made, mut other) = (BTreeSet::new(), BTreeSet::new());
    crate::walk::preorder(body, |n, _| {
        let (name, value) = match n.kind() {
            "variable_declarator" => ("name", "value"),
            "assignment_expression" => ("left", "right"),
            _ => return crate::walk::Visit::Descend,
        };
        if let (Some(name), Some(value)) =
            (n.child_by_field_name(name), n.child_by_field_name(value))
        {
            let new = value.kind() == "object_creation_expression";
            let to = if new { &mut made } else { &mut other };
            to.insert(node_text(name, source).trim());
        }
        crate::walk::Visit::Descend
    });
    &made - &other
}

/// Whether the keyword `assert` can fail for what is tested: Surefire and
/// Gradle switch it on for tests, if the build does not say otherwise; and what
/// it asks has another answer than one that the language gives (`new X() !=
/// null`, `o.equals(o)`). `made` are the locals that [`java_made`] found.
pub(crate) fn java_keyword_checks(stmt: Node<'_>, source: &str, made: &BTreeSet<&str>) -> bool {
    fn bare(mut n: Node<'_>) -> Node<'_> {
        while n.kind() == "parenthesized_expression" {
            match n.named_child(0) {
                Some(inner) => n = inner,
                None => break,
            }
        }
        n
    }
    let text = |n: Node<'_>| node_text(n, source).trim();
    let Some(asked) = stmt.named_child(0).map(bare) else {
        return false;
    };
    if crate::analyzer::setup::current().asserts_off {
        return false;
    }
    let new = |n: Option<Node<'_>>| {
        n.is_some_and(|n| n.kind() == "object_creation_expression" || made.contains(text(n)))
    };
    let field = |name| asked.child_by_field_name(name).map(bare);
    match asked.kind() {
        "binary_expression" => {
            let sides = [field("left"), field("right")];
            let null = |n: &Option<Node<'_>>| n.is_some_and(|n| n.kind() == "null_literal");
            !(sides.iter().any(null) && sides.into_iter().any(new))
        }
        "instanceof_expression" => !new(field("left")),
        "method_invocation" => {
            let mut w = asked.walk();
            let args = asked.child_by_field_name("arguments");
            let args: Vec<_> = args
                .map(|a| a.named_children(&mut w).map(text).collect())
                .unwrap_or_default();
            match (field("name").map_or("", text), field("object"), &args[..]) {
                ("equals", Some(o), [a]) => text(o) != *a && !text(o).starts_with("Objects"),
                ("equals", _, [a, b]) => a != b,
                _ => true,
            }
        }
        _ => true,
    }
}

/// The origin of a Java expression. Iterative over operators, brackets,
/// casts, array initialisers, lambda bodies, field and array accesses and
/// library calls (see [`eval_joined`]); a method of a local constant
/// recurses into its receiver, within the test's [`Budget`].
pub(super) fn eval_java_expr(
    node: Node<'_>,
    source: &str,
    state: &JavaTestState<'_>,
) -> ValueOrigin {
    eval_joined(&state.budget, node, ValueOrigin::join, |n, work| {
        eval_java_step(n, source, state, work)
    })
}

/// One node of [`eval_java_expr`]: its value, or [`ValueOrigin::LocalPure`]
/// after pushing the operands whose join it is.
fn eval_java_step<'t>(
    node: Node<'t>,
    source: &str,
    state: &JavaTestState<'_>,
    work: &mut Vec<Node<'t>>,
) -> ValueOrigin {
    // The join of a call's arguments; none is a constant (as in
    // `eval_java_args`).
    let join_args = |call: Node<'t>, work: &mut Vec<Node<'t>>| {
        if let Some(args) = call.child_by_field_name("arguments") {
            let mut w = args.walk();
            work.extend(args.named_children(&mut w));
        }
        ValueOrigin::LocalPure
    };
    match node.kind() {
        "decimal_integer_literal"
        | "hex_integer_literal"
        | "octal_integer_literal"
        | "binary_integer_literal"
        | "decimal_floating_point_literal"
        | "hex_floating_point_literal"
        | "true"
        | "false"
        | "character_literal"
        | "string_literal"
        | "text_block"
        | "null_literal"
        | "class_literal" => ValueOrigin::LocalPure,
        "binary_expression"
        | "unary_expression"
        | "parenthesized_expression"
        | "cast_expression"
        | "ternary_expression"
        | "array_initializer"
        | "array_creation_expression" => {
            let mut w = node.walk();
            work.extend(
                node.named_children(&mut w)
                    .filter(|ch| ch.kind() != "type_identifier"),
            );
            ValueOrigin::LocalPure
        }
        "lambda_expression" => {
            if let Some(body) = node.child_by_field_name("body") {
                work.push(body);
                ValueOrigin::LocalPure
            } else {
                ValueOrigin::Unknown
            }
        }
        "identifier" => {
            let name = node_text(node, source).trim();
            if state.escaped.contains(name) {
                return ValueOrigin::Unknown;
            }
            state.env.get(name).copied().unwrap_or(ValueOrigin::Unknown)
        }
        "field_access" | "array_access" => {
            if let Some(obj) = node
                .child_by_field_name("object")
                .or_else(|| node.child_by_field_name("array"))
            {
                work.push(obj);
                ValueOrigin::LocalPure
            } else {
                ValueOrigin::Unknown
            }
        }
        "object_creation_expression" => {
            let ty = node
                .child_by_field_name("type")
                .map(|n| node_text(n, source).trim())
                .unwrap_or("");
            let base_ty = ty.split('<').next().unwrap_or(ty).trim();
            if matches!(
                base_ty,
                "String"
                    | "StringBuilder"
                    | "StringBuffer"
                    | "Integer"
                    | "Long"
                    | "Double"
                    | "Float"
                    | "Boolean"
                    | "ArrayList"
                    | "LinkedList"
                    | "HashMap"
                    | "HashSet"
                    | "TreeMap"
                    | "TreeSet"
                    | "BigDecimal"
                    | "BigInteger"
            ) {
                join_args(node, work)
            } else {
                ValueOrigin::ProductionDerived
            }
        }
        "method_invocation" => {
            let method_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).trim())
                .unwrap_or("");
            if is_java_assertion_name(method_name) {
                return join_args(node, work);
            }
            if let Some(obj) = node.child_by_field_name("object") {
                let obj_txt = node_text(obj, source).trim();
                if matches!(
                    obj_txt,
                    "Math"
                        | "Objects"
                        | "Arrays"
                        | "Collections"
                        | "List"
                        | "Map"
                        | "Set"
                        | "Optional"
                        | "String"
                        | "Integer"
                        | "Long"
                        | "Double"
                        | "Boolean"
                        | "Assertions"
                        | "Assert"
                ) {
                    return join_args(node, work);
                }
                if matches!(
                    method_name,
                    "length"
                        | "size"
                        | "isEmpty"
                        | "equals"
                        | "toString"
                        | "charAt"
                        | "substring"
                        | "trim"
                        | "get"
                        | "contains"
                        | "toUpperCase"
                        | "toLowerCase"
                ) && eval_java_expr(obj, source, state) == ValueOrigin::LocalPure
                {
                    return join_args(node, work);
                }
            }
            ValueOrigin::ProductionDerived
        }
        _ => ValueOrigin::Unknown,
    }
}

pub(super) fn eval_java_args(
    call: Node<'_>,
    source: &str,
    state: &JavaTestState<'_>,
) -> ValueOrigin {
    let Some(args) = call.child_by_field_name("arguments") else {
        return ValueOrigin::LocalPure;
    };
    let mut out = ValueOrigin::LocalPure;
    let mut w = args.walk();
    for ch in args.named_children(&mut w) {
        out = out.join(eval_java_expr(ch, source, state));
    }
    out
}

pub(super) fn java_ignored_prod_call(call: Node<'_>, source: &str) -> Option<String> {
    let name = call
        .child_by_field_name("name")
        .map(|n| node_text(n, source).trim())?;
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("set")
        || lower.starts_with("add")
        || lower.starts_with("put")
        || lower.starts_with("clear")
        || lower.starts_with("close")
        || lower.starts_with("reset")
        || lower.starts_with("register")
        || lower.starts_with("init")
        || matches!(name, "println" | "print" | "fail")
    {
        return None;
    }
    if let Some(obj) = call.child_by_field_name("object") {
        let obj_txt = node_text(obj, source).trim();
        if obj_txt.starts_with("System.")
            || obj_txt == "Mockito"
            || obj_txt == "Assertions"
            || obj_txt == "Assert"
        {
            return None;
        }
        return Some(format!("{obj_txt}.{name}"));
    }
    Some(name.to_string())
}

/// The distinct identifiers under `node`, in document order.
pub(super) fn collect_java_identifiers(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    crate::walk::preorder(node, |node, _| {
        if node.kind() != "identifier" {
            return Visit::Descend;
        }
        let name = node_text(node, source).trim();
        if !name.is_empty() && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
        Visit::Skip
    });
}
