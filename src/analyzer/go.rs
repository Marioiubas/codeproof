use super::{contains_placeholder_phrase, extract_requirement_ids, make_finding, node_text};
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
use crate::walk::{Visit, preorder};
use tree_sitter::Node;

pub fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    package: Option<&FileHelpers>,
    out: &mut FileAnalysis,
) {
    let h = &crate::dataflow::helpers::go_file_helpers(root, source).with_package(package);
    analyze_with(root, source, file, is_test_file, h, out);
}

/// The syntax rules over `root` with the file's helpers already built.
pub(crate) fn analyze_with(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    let links = crate::walk::Links::new(root);
    let names = super::decl::GoFileNames::new(root, source);
    preorder(root, |node, _| {
        walk(node, &links, &names, source, file, is_test_file, h, out)
    });
}

/// Reads one node; says whether to read its children.
#[allow(clippy::too_many_arguments)]
fn walk<'t>(
    node: Node<'t>,
    links: &crate::walk::Links<'t>,
    go_names: &super::decl::GoFileNames,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> Visit {
    match node.kind() {
        "function_declaration" | "method_declaration" => {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).to_string())
                .unwrap_or_else(|| "<anonymous>".to_string());

            let in_test_file = is_test_file || file.ends_with("_test.go");
            // A testify suite method (`func (s *MySuite) TestX()`) is a test
            // that `suite.Run` runs; `s` asserts.
            let suite_receiver = in_test_file
                .then(|| super::decl::go_suite_test_receiver(node, source, &h.go_suites))
                .flatten();
            let is_go_test = in_test_file
                && fn_name.starts_with("Test")
                && (suite_receiver.is_some()
                    || node
                        .child_by_field_name("parameters")
                        .is_some_and(|p| node_text(p, source).contains("testing.T")));

            if in_test_file && fn_name == "TestMain" && drops_test_result(node, source) {
                out.findings.push(make_finding(
                    FindingKind::AssertionlessTest,
                    Severity::High,
                    file,
                    node,
                    &fn_name,
                    "`TestMain` exits 0 whatever `m.Run` returns: no test of the package can fail"
                        .to_string(),
                    source,
                ));
            }

            if is_go_test {
                let mut req_ids = extract_requirement_ids(&fn_name);
                for comment in collect_preceding_comments(node, links, source) {
                    for id in extract_requirement_ids(&comment) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                }
                let mut skipped = false;
                let mut assertions = 0;
                let suite_type = suite_receiver
                    .as_ref()
                    .and_then(|_| node.child_by_field_name("receiver")?.named_child(0))
                    .and_then(|r| r.child_by_field_name("type"))
                    .map(|t| node_text(t, source).trim().trim_start_matches('*').trim());

                if let Some(body) = node.child_by_field_name("body") {
                    for id in extract_requirement_ids(node_text(body, source)) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                    let mut receivers = go_test_handles(node, source);
                    if let Some(r) = &suite_receiver {
                        // `s.T().Skip()`.
                        receivers.push(format!("{r}.T()"));
                    }
                    skipped = has_go_skip_call(body, source, &receivers);
                    if skipped {
                        out.findings.push(make_finding(
                            FindingKind::SkippedTest,
                            Severity::High,
                            file,
                            node,
                            &fn_name,
                            format!("Go test `{fn_name}` invokes t.Skip"),
                            source,
                        ));
                    }
                    // A suite no `suite.Run` of the package names never runs.
                    // One file alone does not say.
                    let never_run = suite_type.filter(|t| {
                        !skipped
                            && h.in_package
                            && file.ends_with("_test.go")
                            && !h.go_suites_run.contains(*t)
                            && !h.go_suites_run.contains("*")
                    });
                    if let Some(suite) = never_run {
                        skipped = true;
                        out.findings.push(make_finding(
                            FindingKind::SkippedTest,
                            Severity::High,
                            file,
                            node,
                            &fn_name,
                            format!(
                                "Go test `{fn_name}` never runs: no `suite.Run` of the package is given `{suite}`"
                            ),
                            source,
                        ));
                    }
                    let names = go_names.of(node, source, suite_receiver.clone(), h);
                    assertions = count_go_assertions(body, source, file, &fn_name, h, &names, out);
                }

                if !skipped && assertions == 0 {
                    out.findings.push(make_finding(
                        FindingKind::AssertionlessTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!("Go test `{fn_name}` has no non-tautological assertions"),
                        source,
                    ));
                }

                out.tests.push(TestCase {
                    scope: Vec::new(),
                    titles: Vec::new(),
                    reported_as: suite_type
                        .map(|t| h.go_suite_test_names(t, &fn_name))
                        .unwrap_or_default(),
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped,
                    requirement_ids: req_ids,
                    kind: crate::model::TestKind::Normal,
                });
                return Visit::Skip;
            }

            if !is_test_file {
                if super::common::is_mock_name(&fn_name) {
                    out.findings.push(make_finding(
                        FindingKind::MockedProduction,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!("Production Go function `{fn_name}` appears to be a mock or stub"),
                        source,
                    ));
                }

                if let Some(body) = node.child_by_field_name("body") {
                    if is_empty_go_block(body)
                        && !node_text(body, source)
                            .to_ascii_lowercase()
                            .contains("intentionally empty")
                    {
                        out.findings.push(make_finding(
                            FindingKind::PlaceholderImpl,
                            Severity::Critical,
                            file,
                            node,
                            &fn_name,
                            format!("Go function `{fn_name}` has an empty body"),
                            source,
                        ));
                    } else {
                        // `func errNotImplemented() error` makes the error
                        // that others return.
                        let names_it = fn_name.to_lowercase().contains("implemented");
                        if !names_it
                            && super::only_says_unwritten(
                                body,
                                source,
                                &["errors.New(", "fmt.Errorf("],
                            )
                        {
                            out.findings.push(make_finding(
                                FindingKind::PlaceholderImpl,
                                Severity::Critical,
                                file,
                                node,
                                &fn_name,
                                format!("Go function `{fn_name}` only returns \"not implemented\""),
                                source,
                            ));
                        }
                        preorder(body, |n, _| {
                            prod_issues_at(n, source, file, &fn_name, out);
                            Visit::Descend
                        });
                    }
                }
                return Visit::Skip;
            }
        }
        _ => {}
    }
    Visit::Descend
}

/// Reports a placeholder panic or a swallowed error at one node of a
/// production function body.
fn prod_issues_at(node: Node<'_>, source: &str, file: &str, fn_name: &str, out: &mut FileAnalysis) {
    match node.kind() {
        "call_expression" => {
            if let Some(func) = node.child_by_field_name("function")
                && node_text(func, source).trim() == "panic"
                && contains_placeholder_phrase(node_text(node, source))
            {
                out.findings.push(make_finding(
                    FindingKind::PlaceholderImpl,
                    Severity::Critical,
                    file,
                    node,
                    fn_name,
                    format!("Placeholder panic() found in `{fn_name}`"),
                    source,
                ));
            }
        }
        "if_statement" => {
            if let Some(cond) = node.child_by_field_name("condition")
                && node_text(cond, source)
                    .replace(' ', "")
                    .contains("err!=nil")
                && let Some(consequence) = node.child_by_field_name("consequence")
                && is_empty_go_block(consequence)
                && !super::has_explanatory_comment(consequence, source)
            {
                out.findings.push(make_finding(
                    FindingKind::SwallowedError,
                    Severity::Medium,
                    file,
                    node,
                    fn_name,
                    format!("Empty `if err != nil {{}}` block in `{fn_name}` swallows error"),
                    source,
                ));
            }
        }
        _ => {}
    }
}

/// The names of a function's parameters (`t` in `func TestX(t *testing.T)`).
fn go_param_names(func: Node<'_>, source: &str) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(params) = func.child_by_field_name("parameters") {
        let mut c = params.walk();
        for p in params.named_children(&mut c) {
            let mut pc = p.walk();
            for n in p.children_by_field_name("name", &mut pc) {
                names.push(node_text(n, source).to_string());
            }
        }
    }
    names
}

/// The test's handles: its parameters, the parameters of nested function
/// literals typed `*testing.T`, `*testing.B`, `*testing.F` or `testing.TB`
/// (`t.Run("case", func(st *testing.T) { .. })`), and locals bound from a
/// handle (`tb := testing.TB(t)`, `tt := t`).
fn go_test_handles(func: Node<'_>, source: &str) -> Vec<String> {
    let mut names = go_param_names(func, source);
    if let Some(body) = func.child_by_field_name("body") {
        collect_go_handles(body, source, &mut names);
    }
    names
}

/// The names a test fails through: its handles, what another library makes
/// of one (`c := qt.New(t)`), and a suite's receiver.
pub(crate) fn failing_handles(func: Node<'_>, source: &str) -> Vec<String> {
    let mut names = go_test_handles(func, source);
    if let Some(r) = func
        .child_by_field_name("receiver")
        .and_then(|r| r.named_child(0))
        .and_then(|d| d.child_by_field_name("name"))
    {
        names.push(node_text(r, source).trim().to_string());
    }
    if let Some(body) = func.child_by_field_name("body") {
        preorder(body, |n, _| {
            if n.kind() == "short_var_declaration"
                && let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                )
            {
                let made: String = node_text(r, source)
                    .chars()
                    .take(80)
                    .filter(|c| !c.is_whitespace())
                    .collect();
                let from_handle = made
                    .split_once(".New(")
                    .and_then(|(_, a)| a.strip_suffix(')'))
                    .is_some_and(|a| names.iter().any(|n| n == a));
                if from_handle {
                    names.push(node_text(l, source).trim().to_string());
                }
            }
            Visit::Descend
        });
    }
    names
}

fn collect_go_handles(body: Node<'_>, source: &str, names: &mut Vec<String>) {
    // Named nodes only, as `named_children` would descend.
    preorder(body, |node, depth| {
        if depth > 0 && !node.is_named() {
            return Visit::Skip;
        }
        go_handles_at(node, source, names);
        Visit::Descend
    });
}

fn go_handles_at(node: Node<'_>, source: &str, names: &mut Vec<String>) {
    match node.kind() {
        "func_literal" => {
            if let Some(params) = node.child_by_field_name("parameters") {
                let mut c = params.walk();
                for p in params.named_children(&mut c) {
                    let ty = p
                        .child_by_field_name("type")
                        .map(|t| node_text(t, source).replace(' ', ""))
                        .unwrap_or_default();
                    if matches!(
                        ty.as_str(),
                        "*testing.T" | "*testing.B" | "*testing.F" | "testing.TB"
                    ) {
                        let mut pc = p.walk();
                        for n in p.children_by_field_name("name", &mut pc) {
                            names.push(node_text(n, source).to_string());
                        }
                    }
                }
            }
        }
        "short_var_declaration" | "assignment_statement" => {
            let right = node
                .child_by_field_name("right")
                .map(|r| node_text(r, source).replace(' ', ""))
                .unwrap_or_default();
            let inner = right
                .strip_prefix("testing.TB(")
                .and_then(|r| r.strip_suffix(')'))
                .unwrap_or(&right);
            if names.iter().any(|n| n == inner)
                && let Some(left) = node.child_by_field_name("left")
            {
                let text = node_text(left, source).trim().to_string();
                if !text.contains(',') {
                    names.push(text);
                }
            }
        }
        _ => {}
    }
}

/// Whether `receiver` is the test's own handle: one of its parameters, or a
/// suite's `s.T()`. `lexer.Skip()` on a production value is not a skip.
fn is_go_test_handle(receiver: &str, params: &[String]) -> bool {
    params.iter().any(|p| p == receiver) || receiver.ends_with(".T()") || receiver == "T()"
}

/// True if the test body always skips. A skip inside an `if`, `switch` or
/// `select` (`if runtime.GOOS == "windows" { t.Skip(...) }`) guards an
/// environment; the test runs everywhere else.
fn has_go_skip_call(body: Node<'_>, source: &str, receivers: &[String]) -> bool {
    let mut found = false;
    preorder(body, |node, _| {
        // `if true { t.Skip() }` is no condition.
        let always = node.kind() == "if_statement"
            && node
                .child_by_field_name("condition")
                .is_some_and(|c| c.kind() == "true");
        if !always
            && matches!(
                node.kind(),
                "if_statement"
                    | "expression_switch_statement"
                    | "type_switch_statement"
                    | "select_statement"
            )
        {
            return Visit::Skip;
        }
        if node.kind() == "call_expression"
            && let Some(func) = node.child_by_field_name("function")
        {
            let fn_txt = node_text(func, source).trim();
            if let Some((receiver, method)) = fn_txt.rsplit_once('.')
                && crate::packs::is_skip("go", method)
                && is_go_test_handle(receiver.trim(), receivers)
            {
                found = true;
                return Visit::Stop;
            }
        }
        Visit::Descend
    });
    found
}

fn count_go_assertions(
    body: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    names: &super::decl::GoTestNames,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;
    let inert = super::inert::Inert::of(body, source, crate::dataflow::assertion::Family::Go, h);
    let unverified = unverified_mocks(body, source);
    preorder(body, |node, _| {
        let here = go_assertions_at(node, source, file, fn_name, h, names, &unverified, out);
        count += inert.credit(node, here);
        Visit::Descend
    });
    count
}

/// Whether `.AnyTimes()`, `.Maybe()` or `.MinTimes(0)` is chained on `expectation`.
fn allows_no_call(expectation: Node<'_>, source: &str) -> bool {
    let called = |call: Node<'_>| {
        call.child_by_field_name("function")
            .and_then(|f| f.child_by_field_name("field"))
            .map(|f| node_text(f, source))
    };
    let mut cur = expectation.parent();
    while let Some(n) = cur {
        match n.kind() {
            "selector_expression" => {
                if n.child_by_field_name("field")
                    .is_some_and(|f| matches!(node_text(f, source), "AnyTimes" | "Maybe"))
                {
                    return true;
                }
            }
            "call_expression" => {
                if node_text(n, source).ends_with("(0)") && called(n) == Some("MinTimes") {
                    return true;
                }
            }
            _ => return false,
        }
        cur = n.parent();
    }
    false
}

/// The mocks a test makes itself as plain values (`m := &MockStore{}`) and
/// never asks about: without a constructor that takes the test handle or a
/// controller, only `AssertExpectations` would check them.
fn unverified_mocks<'s>(body: Node<'_>, source: &'s str) -> std::collections::BTreeSet<&'s str> {
    let mut made = std::collections::BTreeSet::new();
    if node_text(body, source).contains("AssertExpectations") {
        return made;
    }
    preorder(body, |n, _| {
        if n.kind() == "short_var_declaration"
            && let (Some(l), Some(r)) = (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            )
            && l.named_child_count() == 1
            && let Some(value) = r.named_child(0)
        {
            let text = node_text(value, source);
            if value.kind() == "composite_literal"
                || (value.kind() == "unary_expression" && text.starts_with('&'))
                || text.starts_with("new(")
            {
                made.insert(node_text(l, source).trim());
            }
        }
        Visit::Descend
    });
    made
}

/// The assertions `node` itself makes, reporting a tautological one.
#[allow(clippy::too_many_arguments)]
fn go_assertions_at(
    node: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    names: &super::decl::GoTestNames,
    unverified: &std::collections::BTreeSet<&str>,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;

    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
    {
        let fn_txt = node_text(func, source).trim();
        let is_testing_failure = names.is_failure_call(fn_txt);
        let is_assert_lib = names.is_assert_call(fn_txt);
        let first_arg = node
            .child_by_field_name("arguments")
            .and_then(|a| a.named_child(0))
            .map(|a| node_text(a, source));

        // gomock: the controller fails the test when the expectation is not
        // met (`m.EXPECT().Save(x).Times(1)`).
        // `AnyTimes()` allows none, so it expects nothing.
        let expects = func.kind() == "selector_expression"
            && func
                .child_by_field_name("operand")
                .and_then(|o| o.child_by_field_name("function"))
                .and_then(|f| f.child_by_field_name("field"))
                .is_some_and(|f| node_text(f, source) == "EXPECT")
            && !fn_txt
                .split_once('.')
                .is_some_and(|(mock, _)| unverified.contains(mock.trim()))
            && !allows_no_call(node, source);
        if is_testing_failure
            || expects
            || h.is_asserting_call(fn_txt)
            || is_library_check(fn_txt, source)
            || names.is_suite_run(fn_txt, first_arg)
        {
            count += 1;
        } else if is_assert_lib {
            let full = node_text(node, source);
            if crate::dataflow::assertion::is_tautological(
                crate::dataflow::assertion::Family::Go,
                &names.canonical_assert_text(full),
            ) {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    fn_name,
                    format!("Tautological assertion `{full}` in `{fn_name}`"),
                    source,
                ));
            } else {
                count += 1;
            }
        }
    }

    count
}

/// Gomega's `Expect(x).To(…)` and `Eventually(f).Should(…)`, on the package
/// or on a `NewWithT(t)`, and GoConvey's `So(x, …)`. `Expect(x)` alone
/// checks nothing.
pub(crate) fn is_library_check(callee: &str, source: &str) -> bool {
    let compact: String = callee.chars().filter(|c| !c.is_whitespace()).collect();
    // Imports come before the first function.
    let imports = |library: &str| {
        let end = source.find("\nfunc ").unwrap_or(source.len());
        source[..end].contains(library)
    };
    if compact == "So" || compact.ends_with(".So") {
        return imports("goconvey");
    }
    let Some((on, "To" | "ToNot" | "NotTo" | "Should" | "ShouldNot")) = compact.rsplit_once('.')
    else {
        return false;
    };
    // The calls of the chain: `NewWithT(t).Expect(x)`.
    let (mut depth, mut from, mut quote) = (0usize, 0, None);
    for (i, c) in on.char_indices() {
        match (quote, c) {
            (Some(q), _) => {
                if c == q && !on[..i].ends_with('\\') {
                    quote = None;
                }
            }
            (None, '"' | '`' | '\'') => quote = Some(c),
            (None, '(') => {
                let name = on[from..i].rsplit('.').next().unwrap_or("");
                if depth == 0
                    && (matches!(
                        name,
                        "Expect"
                            | "Ω"
                            | "ExpectWithOffset"
                            | "Eventually"
                            | "EventuallyWithOffset"
                            | "Consistently"
                            | "ConsistentlyWithOffset"
                    ) || (name == "expect" && imports("gomega")))
                {
                    return true;
                }
                depth += 1;
            }
            (None, ')') => {
                depth = depth.saturating_sub(1);
                from = i + 1;
            }
            _ => {}
        }
    }
    false
}

fn is_empty_go_block(block: Node<'_>) -> bool {
    if block.kind() != "block" {
        return false;
    }
    let mut cursor = block.walk();
    for child in block.children(&mut cursor) {
        let kind = child.kind();
        if kind != "{" && kind != "}" && kind != "comment" {
            return false;
        }
    }
    true
}

fn collect_preceding_comments<'t>(
    node: Node<'t>,
    links: &crate::walk::Links<'t>,
    source: &str,
) -> Vec<String> {
    let mut comments = Vec::new();
    let mut cur = links.prev_sibling(node);
    while let Some(prev) = cur {
        if prev.kind() == "comment" {
            comments.push(node_text(prev, source).to_string());
            cur = links.prev_sibling(prev);
        } else {
            break;
        }
    }
    comments
}

/// `func TestMain(m *testing.M) { m.Run(); os.Exit(0) }`: the process ends
/// as passed, whatever the tests did.
fn drops_test_result(main: Node<'_>, source: &str) -> bool {
    let Some(body) = main.child_by_field_name("body") else {
        return false;
    };
    let said: String = node_text(body, source)
        .lines()
        .map(|l| l.split("//").next().unwrap_or(l).trim())
        .collect::<Vec<_>>()
        .join("\n");
    if said.matches("os.Exit(").count() != 1 || !said.contains("os.Exit(0)") {
        return false;
    }
    // `if noDatabase { os.Exit(0) }` before the tests run skips them.
    let (Some(exit), Some(run)) = (said.find("os.Exit(0)"), said.rfind(".Run()")) else {
        return !said.contains(".Run()");
    };
    let open = said[..exit].matches('{').count();
    let deferred = said[..exit].trim_end().ends_with("defer");
    if (exit < run && !deferred) || open != said[..exit].matches('}').count() + 1 {
        return false;
    }
    // Its result read, `if code := m.Run(); code != 0 { panic(…) }`, may
    // fail the run another way.
    said.match_indices(".Run()").all(|(i, _)| {
        let line = said[..i].rsplit(['\n', ';', '{']).next().unwrap_or("");
        let before = line.trim().trim_start_matches("_ = ");
        let after = said[i + ".Run()".len()..].trim_start_matches([' ', '\t']);
        before.chars().all(|c| c.is_alphanumeric() || c == '_')
            && (after.is_empty() || after.starts_with(['\n', ';', '}']))
    })
}
