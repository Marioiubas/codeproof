use super::{contains_placeholder_phrase, extract_requirement_ids, make_finding, node_text};
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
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
    walk(root, source, file, is_test_file, h, out);
}

fn walk(
    node: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    match node.kind() {
        "function_declaration" | "method_declaration" => {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).to_string())
                .unwrap_or_else(|| "<anonymous>".to_string());

            let is_go_test = (is_test_file || file.ends_with("_test.go"))
                && fn_name.starts_with("Test")
                && node
                    .child_by_field_name("parameters")
                    .is_some_and(|p| node_text(p, source).contains("testing.T"));

            if is_go_test {
                let mut req_ids = extract_requirement_ids(&fn_name);
                for comment in collect_preceding_comments(node, source) {
                    for id in extract_requirement_ids(&comment) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                }
                let mut skipped = false;
                let mut assertions = 0;

                if let Some(body) = node.child_by_field_name("body") {
                    for id in extract_requirement_ids(node_text(body, source)) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                    skipped = has_go_skip_call(body, source);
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
                    let names = super::decl::GoTestNames::of(node, source);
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
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped,
                    requirement_ids: req_ids,
                    kind: crate::model::TestKind::Normal,
                });
                return;
            }

            if !is_test_file {
                let lower = fn_name.to_ascii_lowercase();
                if lower.starts_with("mock")
                    || lower.starts_with("fake")
                    || lower.starts_with("stub")
                {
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
                        walk_prod_body(body, source, file, &fn_name, out);
                    }
                }
                return;
            }
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, source, file, is_test_file, h, out);
    }
}

fn walk_prod_body(node: Node<'_>, source: &str, file: &str, fn_name: &str, out: &mut FileAnalysis) {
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

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_prod_body(child, source, file, fn_name, out);
    }
}

/// True if the test body always skips. A skip inside an `if`, `switch` or
/// `select` (`if runtime.GOOS == "windows" { t.Skip(...) }`) guards an
/// environment; the test runs everywhere else.
fn has_go_skip_call(node: Node<'_>, source: &str) -> bool {
    if matches!(
        node.kind(),
        "if_statement"
            | "expression_switch_statement"
            | "type_switch_statement"
            | "select_statement"
    ) {
        return false;
    }
    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
    {
        let fn_txt = node_text(func, source).trim();
        if fn_txt.ends_with(".Skip") || fn_txt.ends_with(".SkipNow") || fn_txt.ends_with(".Skipf") {
            return true;
        }
    }
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| has_go_skip_call(child, source))
}

fn count_go_assertions(
    node: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    names: &super::decl::GoTestNames,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;

    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
    {
        let fn_txt = node_text(func, source).trim();
        let is_testing_failure = names.is_failure_call(fn_txt);
        let is_assert_lib = names.is_assert_call(fn_txt);

        if is_testing_failure || h.is_asserting_call(fn_txt) {
            count += 1;
        } else if is_assert_lib {
            let full = node_text(node, source);
            if is_tautological_go_assert(&names.canonical_assert_text(full)) {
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

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        count += count_go_assertions(child, source, file, fn_name, h, names, out);
    }
    count
}

/// `compact` is the call in package form (`GoTestNames::canonical_assert_text`).
fn is_tautological_go_assert(compact: &str) -> bool {
    let callee = compact.split('(').next().unwrap_or("");
    if callee.ends_with(".True") && compact.ends_with(",true)") {
        return true;
    }
    if callee.ends_with(".Equal")
        && let Some(start) = compact.find('(')
        && let Some(end) = compact.rfind(')')
    {
        let args: Vec<&str> = compact[start + 1..end].split(',').collect();
        if args.len() >= 3 && super::is_pure_repeat(args[1]) && args[1] == args[2] {
            return true;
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

fn collect_preceding_comments(node: Node<'_>, source: &str) -> Vec<String> {
    let mut comments = Vec::new();
    let mut cur = node.prev_sibling();
    while let Some(prev) = cur {
        if prev.kind() == "comment" {
            comments.push(node_text(prev, source).to_string());
            cur = prev.prev_sibling();
        } else {
            break;
        }
    }
    comments
}
