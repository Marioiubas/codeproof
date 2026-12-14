use super::{contains_placeholder_phrase, extract_requirement_ids, make_finding, node_text};
use crate::dataflow::helpers::{FileHelpers, js_callee_asserts};
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
use std::collections::BTreeSet;
use tree_sitter::Node;

/// What a file's tests can assert through.
struct Ctx {
    helpers: FileHelpers,
    /// `test`/`it` declared as a local function: calls to it are not tests.
    shadowed: BTreeSet<String>,
}

pub fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    package: Option<&FileHelpers>,
    out: &mut FileAnalysis,
) {
    let helpers = crate::dataflow::helpers::js_file_helpers(root, source).with_package(package);
    let mut shadowed = BTreeSet::new();
    collect_local_functions(root, source, &mut shadowed);
    shadowed.retain(|n| matches!(n.as_str(), "test" | "it"));
    let ctx = Ctx { helpers, shadowed };
    walk(root, source, file, is_test_file, &ctx, out);
}

/// Names of functions declared in the file (declarations, and function or
/// arrow expressions bound to a variable).
fn collect_local_functions(node: Node<'_>, source: &str, out: &mut BTreeSet<String>) {
    let name = match node.kind() {
        "function_declaration" | "generator_function_declaration" => {
            node.child_by_field_name("name")
        }
        "variable_declarator" => node.child_by_field_name("name").filter(|_| {
            node.child_by_field_name("value").is_some_and(|v| {
                matches!(
                    v.kind(),
                    "arrow_function" | "function_expression" | "function"
                )
            })
        }),
        _ => None,
    };
    if let Some(n) = name {
        out.insert(node_text(n, source).trim().to_string());
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_local_functions(child, source, out);
    }
}

fn walk(
    node: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    ctx: &Ctx,
    out: &mut FileAnalysis,
) {
    match node.kind() {
        "call_expression" => {
            if let Some(test_case) = try_extract_js_test(node, source, file, ctx, out) {
                out.tests.push(test_case);
                return;
            }
        }
        "function_declaration" | "method_definition" => {
            if !is_test_file {
                let name = node
                    .child_by_field_name("name")
                    .map(|n| node_text(n, source).to_string())
                    .unwrap_or_else(|| "<anonymous>".to_string());
                let lower = name.to_ascii_lowercase();
                if lower.starts_with("mock")
                    || lower.starts_with("fake")
                    || lower.starts_with("stub")
                {
                    out.findings.push(make_finding(
                        FindingKind::MockedProduction,
                        Severity::High,
                        file,
                        node,
                        &name,
                        format!("Production function `{name}` appears to be a mock or stub"),
                        source,
                    ));
                }
                if let Some(body) = node.child_by_field_name("body")
                    && is_empty_statement_block(body)
                    && !node_text(body, source)
                        .to_ascii_lowercase()
                        .contains("intentionally empty")
                {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        node,
                        &name,
                        format!("Function `{name}` has an empty body"),
                        source,
                    ));
                }
            }
        }
        "throw_statement" => {
            if !is_test_file {
                let text = node_text(node, source);
                if contains_placeholder_phrase(text) {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        node,
                        "<throw>",
                        "Placeholder throw statement found in production code",
                        source,
                    ));
                }
            }
        }
        "catch_clause" => {
            if !is_test_file
                && let Some(body) = node.child_by_field_name("body")
                && is_empty_statement_block(body)
                && !super::has_explanatory_comment(body, source)
            {
                out.findings.push(make_finding(
                    FindingKind::SwallowedError,
                    Severity::Medium,
                    file,
                    node,
                    "catch",
                    "Empty catch block silently swallows exceptions",
                    source,
                ));
            }
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, source, file, is_test_file, ctx, out);
    }
}

fn try_extract_js_test(
    node: Node<'_>,
    source: &str,
    file: &str,
    ctx: &Ctx,
    out: &mut FileAnalysis,
) -> Option<TestCase> {
    let callee = node.child_by_field_name("function")?;
    let callee_text = node_text(callee, source).trim();
    let root_name = callee_text.split('.').next().unwrap_or(callee_text);
    if ctx.shadowed.contains(root_name) {
        return None;
    }

    let (is_test_call, skipped) = match callee_text {
        "test" | "it" | "test.only" | "it.only" => (true, false),
        "test.skip" | "it.skip" | "xit" | "xtest" => (true, true),
        "describe.skip" | "xdescribe" => {
            out.findings.push(make_finding(
                FindingKind::SkippedTest,
                Severity::High,
                file,
                node,
                callee_text,
                format!("Test suite skipped via `{callee_text}`"),
                source,
            ));
            return None;
        }
        _ => (false, false),
    };

    if !is_test_call {
        return None;
    }

    let args = node.child_by_field_name("arguments")?;
    let mut named_args = Vec::new();
    let mut cursor = args.walk();
    for child in args.named_children(&mut cursor) {
        named_args.push(child);
    }

    let test_name = named_args
        .first()
        .map(|n| {
            node_text(*n, source)
                .trim()
                .trim_matches(|c| c == '"' || c == '\'' || c == '`')
                .to_string()
        })
        .unwrap_or_else(|| "<unnamed test>".to_string());

    let mut req_ids = extract_requirement_ids(&test_name);
    let mut prev_anchor = node.prev_sibling();
    while let Some(prev) = prev_anchor {
        if prev.kind() == "comment" {
            for id in extract_requirement_ids(node_text(prev, source)) {
                if !req_ids.contains(&id) {
                    req_ids.push(id);
                }
            }
            prev_anchor = prev.prev_sibling();
        } else {
            break;
        }
    }
    if let Some(parent) = node.parent()
        && parent.kind() == "expression_statement"
    {
        let mut prev_stmt = parent.prev_sibling();
        while let Some(prev) = prev_stmt {
            if prev.kind() == "comment" {
                for id in extract_requirement_ids(node_text(prev, source)) {
                    if !req_ids.contains(&id) {
                        req_ids.push(id);
                    }
                }
                prev_stmt = prev.prev_sibling();
            } else {
                break;
            }
        }
    }

    if skipped {
        out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            node,
            &test_name,
            format!("Test `{test_name}` is skipped via `{callee_text}`"),
            source,
        ));
    }

    let mut assertions = 0;
    if let Some(callback) = named_args.get(1) {
        for id in extract_requirement_ids(node_text(*callback, source)) {
            if !req_ids.contains(&id) {
                req_ids.push(id);
            }
        }
        let mut builders = BTreeSet::new();
        collect_request_builders(*callback, source, &mut builders);
        assertions = count_js_assertions(*callback, source, file, &test_name, ctx, &builders, out);
        assertions += count_completion_handoffs(*callback, source);
        let mock_calls = count_js_mock_calls(*callback, source);
        if !skipped && mock_calls >= 2 && mock_calls >= assertions {
            out.findings.push(make_finding(
                FindingKind::ExcessiveMocking,
                Severity::Medium,
                file,
                node,
                &test_name,
                format!(
                    "Test `{test_name}` uses {mock_calls} mock call(s) vs {assertions} assertion(s)"
                ),
                source,
            ));
        }
    }

    if !skipped && assertions == 0 {
        out.findings.push(make_finding(
            FindingKind::AssertionlessTest,
            Severity::High,
            file,
            node,
            &test_name,
            format!("Test `{test_name}` has no non-tautological assertions"),
            source,
        ));
    }

    Some(TestCase {
        name: test_name,
        file: file.to_string(),
        line: node.start_position().row + 1,
        end_line: node.end_position().row + 1,
        assertions,
        skipped,
        requirement_ids: req_ids,
    })
}

/// Places where a test hands its completion callback (mocha's `done`) to
/// the code under test: `router.handle(req, res, done)`, `{ end: done }`,
/// `server.close(done)`. The test then fails if that code reports an error
/// through the callback, or never calls it. Calling `done()` directly, or
/// passing it to a timer, asserts nothing.
fn count_completion_handoffs(callback: Node<'_>, source: &str) -> usize {
    if !matches!(
        callback.kind(),
        "function_expression" | "function" | "arrow_function"
    ) {
        return 0;
    }
    let param = callback
        .child_by_field_name("parameters")
        .and_then(|p| {
            let mut w = p.walk();
            p.named_children(&mut w).next()
        })
        .or_else(|| callback.child_by_field_name("parameter"))
        .map(|p| node_text(p, source).trim().to_string());
    let Some(param) = param.filter(|p| !p.is_empty() && !p.contains(['{', '[', '='])) else {
        return 0;
    };
    let Some(body) = callback.child_by_field_name("body") else {
        return 0;
    };
    let mut count = 0;
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        if n.kind() == "arguments"
            && let Some(call) = n.parent()
            && let Some(func) = call.child_by_field_name("function")
        {
            let callee = node_text(func, source).trim();
            let timer = matches!(
                callee,
                "setTimeout" | "setImmediate" | "process.nextTick" | "queueMicrotask"
            );
            if callee != param && !timer {
                let mut w = n.walk();
                for arg in n.named_children(&mut w) {
                    let hands_off = match arg.kind() {
                        "identifier" => node_text(arg, source).trim() == param,
                        // `{ end: done }`
                        "object" => {
                            let mut w2 = arg.walk();
                            arg.named_children(&mut w2).any(|pair| {
                                pair.kind() == "pair"
                                    && pair
                                        .child_by_field_name("value")
                                        .is_some_and(|v| node_text(v, source).trim() == param)
                            })
                        }
                        _ => false,
                    };
                    if hands_off {
                        count += 1;
                    }
                }
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    count
}

/// Locals bound to a supertest-style request builder
/// (`var test = request(app).post('/')`), whose `.expect(...)` asserts.
fn collect_request_builders(node: Node<'_>, source: &str, out: &mut BTreeSet<String>) {
    if node.kind() == "variable_declarator"
        && let (Some(name), Some(value)) = (
            node.child_by_field_name("name"),
            node.child_by_field_name("value"),
        )
    {
        let value = node_text(value, source).trim_start();
        if ["request(", "supertest(", "request.agent(", "chai.request("]
            .iter()
            .any(|p| value.starts_with(p))
        {
            out.insert(node_text(name, source).trim().to_string());
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_request_builders(child, source, out);
    }
}

fn count_js_assertions(
    node: Node<'_>,
    source: &str,
    file: &str,
    test_name: &str,
    ctx: &Ctx,
    builders: &BTreeSet<String>,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;

    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
    {
        let fn_text = node_text(func, source).trim();
        let is_expect_chain = fn_text.starts_with("expect(");
        let is_builder_expect = fn_text
            .strip_suffix(".expect")
            .is_some_and(|recv| builders.contains(recv));
        // A helper from this file or its test directory that asserts. Only
        // a plain or `this.`-qualified name, or a module-qualified one
        // (`utils.shouldHaveBody`): a method of some other object is not.
        let is_helper_call = matches!(func.kind(), "identifier" | "member_expression")
            && ctx.helpers.is_asserting_call(fn_text);
        let is_assert_call = js_callee_asserts(fn_text) || is_builder_expect || is_helper_call;

        if is_expect_chain {
            let full = node_text(node, source);
            if is_tautological_expect(full) {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    test_name,
                    format!("Tautological assertion `{full}` in `{test_name}`"),
                    source,
                ));
            } else {
                count += 1;
            }
            return count;
        } else if is_assert_call {
            let full = node_text(node, source);
            if full.replace(' ', "").contains("assert(true") {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    test_name,
                    format!("Tautological assertion `{full}` in `{test_name}`"),
                    source,
                ));
            } else {
                count += 1;
            }
            return count;
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        count += count_js_assertions(child, source, file, test_name, ctx, builders, out);
    }
    count
}

fn is_tautological_expect(expr: &str) -> bool {
    let compact: String = expr.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some(after) = compact.strip_prefix("expect(")
        && let Some((actual, rest)) = after.split_once(").")
    {
        for matcher in ["toBe(", "toEqual(", "toStrictEqual("] {
            if let Some(m_rest) = rest.strip_prefix(matcher)
                && let Some(expected) = m_rest.strip_suffix(')')
            {
                return (super::is_pure_repeat(actual) && actual == expected)
                    || (actual == "true" && expected == "true");
            }
        }
    }
    false
}

fn is_empty_statement_block(block: Node<'_>) -> bool {
    if block.kind() != "statement_block" {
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

fn count_js_mock_calls(node: Node<'_>, source: &str) -> usize {
    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
    {
        let txt = node_text(func, source);
        if txt.contains("jest.mock")
            || txt.contains("vi.mock")
            || txt.contains("jest.fn")
            || txt.contains("vi.fn")
            || txt.contains("sinon.stub")
            || txt.ends_with(".mockReturnValue")
            || txt.ends_with(".mockResolvedValue")
            || txt.ends_with(".mockImplementation")
        {
            // Count a chained setup like `jest.fn().mockReturnValue(5)` once.
            return 1;
        }
    }
    let mut count = 0;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        count += count_js_mock_calls(child, source);
    }
    count
}
