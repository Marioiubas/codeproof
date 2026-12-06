use super::{contains_placeholder_phrase, extract_requirement_ids, make_finding, node_text};
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
use tree_sitter::Node;

pub fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    out: &mut FileAnalysis,
) {
    walk(root, source, file, is_test_file, out);
}

fn walk(node: Node<'_>, source: &str, file: &str, is_test_file: bool, out: &mut FileAnalysis) {
    match node.kind() {
        "function_definition" => {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).to_string())
                .unwrap_or_else(|| "<anonymous>".to_string());

            let decorators = collect_python_decorators(node, source);
            let is_test_fn = fn_name.starts_with("test_");
            let is_skipped = decorators
                .iter()
                .any(|d| d.contains("pytest.mark.skip") || d.contains("unittest.skip"));

            if is_test_fn {
                let mut req_ids = extract_requirement_ids(&fn_name);
                if let Some(body) = node.child_by_field_name("body") {
                    for id in extract_requirement_ids(node_text(body, source)) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                }

                if is_skipped {
                    out.findings.push(make_finding(
                        FindingKind::SkippedTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!("Test `{fn_name}` is marked skipped via decorator"),
                        source,
                    ));
                }

                let assertions = if let Some(body) = node.child_by_field_name("body") {
                    let count = count_python_assertions(body, source, file, &fn_name, out);
                    let decorator_mocks = decorators.iter().filter(|d| d.contains("patch")).count();
                    let body_mocks = count_python_mocks(body, source);
                    let total_mocks = decorator_mocks + body_mocks;
                    if !is_skipped && total_mocks >= 2 && total_mocks >= count {
                        out.findings.push(make_finding(
                            FindingKind::ExcessiveMocking,
                            Severity::Medium,
                            file,
                            node,
                            &fn_name,
                            format!(
                                "Test `{fn_name}` uses {total_mocks} mock(s) vs {count} assertion(s)"
                            ),
                            source,
                        ));
                    }
                    count
                } else {
                    0
                };

                if !is_skipped && assertions == 0 {
                    out.findings.push(make_finding(
                        FindingKind::AssertionlessTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!("Test `{fn_name}` has no non-tautological assertions"),
                        source,
                    ));
                }

                out.tests.push(TestCase {
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped: is_skipped,
                    requirement_ids: req_ids,
                });
                return;
            }

            if !is_test_file {
                let lower = fn_name.to_ascii_lowercase();
                if lower.starts_with("mock_")
                    || lower.starts_with("fake_")
                    || lower.starts_with("stub_")
                {
                    out.findings.push(make_finding(
                        FindingKind::MockedProduction,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!("Production function `{fn_name}` appears to be a mock or stub"),
                        source,
                    ));
                }
                if let Some(body) = node.child_by_field_name("body")
                    && is_placeholder_python_block(body, source)
                {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        node,
                        &fn_name,
                        format!("Function `{fn_name}` only contains a placeholder body"),
                        source,
                    ));
                }
            }
        }
        "except_clause" if !is_test_file => {
            let mut cursor = node.walk();
            let body = node
                .child_by_field_name("body")
                .or_else(|| node.children(&mut cursor).find(|c| c.kind() == "block"));
            if let Some(body) = body
                && is_only_pass(body)
            {
                out.findings.push(make_finding(
                    FindingKind::SwallowedError,
                    Severity::Medium,
                    file,
                    node,
                    "except",
                    "Bare `pass` inside except block silently swallows errors",
                    source,
                ));
            }
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, source, file, is_test_file, out);
    }
}

fn count_python_assertions(
    node: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;

    match node.kind() {
        "assert_statement" => {
            let text = node_text(node, source).trim();
            let expr = text.strip_prefix("assert").unwrap_or("").trim();
            let expr = expr.split(',').next().unwrap_or(expr).trim();
            let tautological = expr == "True"
                || expr
                    .split_once("==")
                    .is_some_and(|(lhs, rhs)| !lhs.trim().is_empty() && lhs.trim() == rhs.trim());
            if tautological {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    fn_name,
                    format!("Tautological assertion `{text}` in `{fn_name}`"),
                    source,
                ));
            } else {
                count += 1;
            }
        }
        "call" => {
            let text = node_text(node, source);
            if text.starts_with("self.assert") || text.starts_with("pytest.raises") {
                count += 1;
            }
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        count += count_python_assertions(child, source, file, fn_name, out);
    }
    count
}

fn collect_python_decorators(fn_node: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(parent) = fn_node.parent()
        && parent.kind() == "decorated_definition"
    {
        let mut cursor = parent.walk();
        for child in parent.children(&mut cursor) {
            if child.kind() == "decorator" {
                out.push(node_text(child, source).to_string());
            }
        }
    }
    out
}

fn is_only_pass(block: Node<'_>) -> bool {
    let mut cursor = block.walk();
    let stmts: Vec<Node<'_>> = block
        .named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .collect();
    stmts.len() == 1 && stmts[0].kind() == "pass_statement"
}

fn is_placeholder_python_block(block: Node<'_>, source: &str) -> bool {
    let mut cursor = block.walk();
    let stmts: Vec<Node<'_>> = block
        .named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .collect();
    if stmts.is_empty() {
        return true;
    }
    // Skip optional docstring
    let meaningful: Vec<Node<'_>> = stmts
        .into_iter()
        .filter(|s| {
            !(s.kind() == "expression_statement"
                && s.named_child(0).is_some_and(|c| c.kind() == "string"))
        })
        .collect();
    if meaningful.len() != 1 {
        return false;
    }
    let only = meaningful[0];
    match only.kind() {
        "pass_statement" => true,
        "expression_statement" => node_text(only, source).trim() == "...",
        "raise_statement" => {
            let txt = node_text(only, source);
            txt.contains("NotImplementedError") || contains_placeholder_phrase(txt)
        }
        _ => false,
    }
}

fn count_python_mocks(node: Node<'_>, source: &str) -> usize {
    let mut count = 0;
    if node.kind() == "call"
        && let Some(func) = node.child_by_field_name("function")
    {
        let txt = node_text(func, source);
        if txt.ends_with("MagicMock")
            || txt == "Mock"
            || txt.ends_with(".Mock")
            || txt.contains("monkeypatch.setattr")
            || txt == "patch"
            || txt.ends_with(".patch")
        {
            count += 1;
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        count += count_python_mocks(child, source);
    }
    count
}
