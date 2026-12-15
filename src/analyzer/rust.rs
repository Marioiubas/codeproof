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
    let h = &crate::dataflow::helpers::rust_file_helpers(root, source).with_package(package);
    walk(root, source, file, is_test_file, false, h, out);
}

fn walk(
    node: Node<'_>,
    source: &str,
    file: &str,
    in_test_context: bool,
    in_trait_item: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    match node.kind() {
        "mod_item" => {
            let is_cfg_test = has_cfg_test_attribute(node, source);
            let next_test_ctx = in_test_context || is_cfg_test;
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                walk(child, source, file, next_test_ctx, false, h, out);
            }
            return;
        }
        "trait_item" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                walk(child, source, file, in_test_context, true, h, out);
            }
            return;
        }
        "macro_invocation" => {
            let tests = super::decl::rust_macro_tests(node, source);
            if !tests.is_empty() {
                for t in tests {
                    let mut req_ids = extract_requirement_ids(&t.name);
                    for id in extract_requirement_ids(node_text(t.body, source)) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                    // A quickcheck property's `bool` result is its oracle.
                    let assertions =
                        super::decl::rust_token_assertions(t.body, source) + usize::from(t.returns);
                    if t.ignored {
                        out.findings.push(make_finding(
                            FindingKind::SkippedTest,
                            Severity::High,
                            file,
                            t.start,
                            &t.name,
                            format!("Property test `{}` is skipped via #[ignore]", t.name),
                            source,
                        ));
                    } else if assertions == 0 {
                        out.findings.push(make_finding(
                            FindingKind::AssertionlessTest,
                            Severity::High,
                            file,
                            t.start,
                            &t.name,
                            format!(
                                "Property test `{}` executes without any non-tautological assertions",
                                t.name
                            ),
                            source,
                        ));
                    }
                    out.tests.push(TestCase {
                        name: t.name,
                        file: file.to_string(),
                        line: t.start.start_position().row + 1,
                        end_line: t.body.end_position().row + 1,
                        assertions,
                        skipped: t.ignored,
                        requirement_ids: req_ids,
                        kind: crate::model::TestKind::Parameterised,
                    });
                }
                return;
            }
        }
        "function_item" => {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).to_string())
                .unwrap_or_else(|| "<anonymous>".to_string());

            let attrs = collect_preceding_attributes(node, source);
            let test_kind = attrs
                .iter()
                .find_map(|a| super::decl::rust_test_attribute(a));
            let is_test_fn = test_kind.is_some();
            let is_ignored = attrs.iter().any(|a| super::decl::rust_ignore_attribute(a));
            let should_panic = attrs.iter().any(|a| a.contains("should_panic"));

            if is_test_fn {
                let mut req_ids = extract_requirement_ids(&fn_name);
                for comment in collect_preceding_comments(node, source) {
                    for id in extract_requirement_ids(&comment) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                }
                if let Some(body) = node.child_by_field_name("body") {
                    for id in extract_requirement_ids(node_text(body, source)) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                }

                if is_ignored {
                    out.findings.push(make_finding(
                        FindingKind::SkippedTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!(
                            "Test `{fn_name}` is marked #[ignore] and skipped during normal runs"
                        ),
                        source,
                    ));
                }

                // A `#[quickcheck]` property returning `bool`/`TestResult`
                // is checked through its result.
                // So is a `#[test_case(input => expected)]` result.
                let property_result = attrs.iter().any(|a| {
                    a.contains("quickcheck") || (a.contains("test_case") && a.contains("=>"))
                }) && node.child_by_field_name("return_type").is_some();
                let mut assertions = usize::from(should_panic) + usize::from(property_result);
                if let Some(body) = node.child_by_field_name("body") {
                    assertions +=
                        count_test_assertions_and_tautologies(body, source, file, &fn_name, h, out);
                }

                if !is_ignored && assertions == 0 {
                    out.findings.push(make_finding(
                        FindingKind::AssertionlessTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!(
                            "Test `{fn_name}` executes without any non-tautological assertions"
                        ),
                        source,
                    ));
                }

                out.tests.push(TestCase {
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped: is_ignored,
                    requirement_ids: req_ids,
                    kind: test_kind.unwrap_or_default(),
                });
                return;
            }

            if !in_test_context {
                // Check mocked production function names
                let lower_name = fn_name.to_ascii_lowercase();
                if lower_name.starts_with("mock_")
                    || lower_name.starts_with("fake_")
                    || lower_name.starts_with("stub_")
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

                // Check empty function block outside trait default methods
                if !in_trait_item
                    && !in_trait_impl(node)
                    && fn_name != "drop"
                    && let Some(body) = node.child_by_field_name("body")
                    && is_empty_block(body, source)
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
                        format!("Function `{fn_name}` has an empty body"),
                        source,
                    ));
                }
            }

            // Recurse into function body for macro placeholders / swallowed errors
            if let Some(body) = node.child_by_field_name("body") {
                walk_body_for_prod_issues(body, source, file, in_test_context, &fn_name, h, out);
            }
            return;
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(child, source, file, in_test_context, in_trait_item, h, out);
    }
}

fn walk_body_for_prod_issues(
    node: Node<'_>,
    source: &str,
    file: &str,
    in_test_context: bool,
    fn_name: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    if !in_test_context {
        match node.kind() {
            "macro_invocation" => {
                if let Some(macro_node) = node.child_by_field_name("macro") {
                    let macro_name = node_text(macro_node, source);
                    if macro_name == "todo" || macro_name == "unimplemented" {
                        out.findings.push(make_finding(
                            FindingKind::PlaceholderImpl,
                            Severity::Critical,
                            file,
                            node,
                            fn_name,
                            format!("Placeholder macro `{macro_name}!` found in `{fn_name}`"),
                            source,
                        ));
                    } else if macro_name == "panic" {
                        let full = node_text(node, source);
                        if contains_placeholder_phrase(full) {
                            out.findings.push(make_finding(
                                FindingKind::PlaceholderImpl,
                                Severity::Critical,
                                file,
                                node,
                                fn_name,
                                format!("Placeholder panic!() found in `{fn_name}`"),
                                source,
                            ));
                        }
                    }
                }
            }
            "match_arm" => {
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    let pat_text = node_text(pattern, source).trim();
                    if pat_text.starts_with("Err(")
                        && let Some(value) = node.child_by_field_name("value")
                    {
                        let val_text = node_text(value, source).trim();
                        let swallowed = val_text == "()"
                            || (value.kind() == "block" && is_empty_block(value, source));
                        if swallowed {
                            out.findings.push(make_finding(
                                FindingKind::SwallowedError,
                                Severity::Medium,
                                file,
                                node,
                                fn_name,
                                format!("Error arm `{pat_text}` silently discarded in `{fn_name}`"),
                                source,
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "mod_item" || child.kind() == "function_item" {
            walk(child, source, file, in_test_context, false, h, out);
        } else {
            walk_body_for_prod_issues(child, source, file, in_test_context, fn_name, h, out);
        }
    }
}

fn count_test_assertions_and_tautologies(
    node: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;

    if node.kind() == "macro_invocation"
        && let Some(macro_node) = node.child_by_field_name("macro")
    {
        let macro_name = node_text(macro_node, source);
        let is_assert = matches!(
            macro_name,
            "assert"
                | "assert_eq"
                | "assert_ne"
                | "debug_assert"
                | "debug_assert_eq"
                | "debug_assert_ne"
        );
        if !is_assert && h.asserting_macros.contains(macro_name) {
            count += 1;
        }
        if is_assert {
            if is_tautological_rust_assert(macro_name, node, source) {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    fn_name,
                    format!("Tautological assertion in test `{fn_name}` always passes"),
                    source,
                ));
            } else {
                count += 1;
            }
        }
    }

    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
        && h.is_asserting_call(node_text(func, source).trim())
    {
        count += 1;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        count += count_test_assertions_and_tautologies(child, source, file, fn_name, h, out);
    }
    count
}

fn is_tautological_rust_assert(macro_name: &str, node: Node<'_>, source: &str) -> bool {
    let mut cursor = node.walk();
    let Some(tt) = node
        .children(&mut cursor)
        .find(|c| c.kind() == "token_tree")
        .or_else(|| node.child_by_field_name("token_tree"))
    else {
        return false;
    };
    let raw = node_text(tt, source).trim();
    let inner = raw
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .or_else(|| raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
        .unwrap_or(raw)
        .trim();

    if macro_name == "assert" || macro_name == "debug_assert" {
        let first_arg = split_top_level_comma(inner)
            .first()
            .copied()
            .unwrap_or(inner)
            .trim();
        return first_arg == "true";
    }

    if macro_name == "assert_eq" || macro_name == "debug_assert_eq" {
        let parts = split_top_level_comma(inner);
        if parts.len() >= 2 {
            let lhs = parts[0].trim();
            let rhs = parts[1].trim();
            return super::is_pure_repeat(lhs) && lhs == rhs;
        }
    }

    false
}

fn split_top_level_comma(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth_paren = 0usize;
    let mut depth_bracket = 0usize;
    let mut depth_brace = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let mut start = 0usize;

    for (idx, ch) in input.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' => depth_paren += 1,
            ')' => depth_paren = depth_paren.saturating_sub(1),
            '[' => depth_bracket += 1,
            ']' => depth_bracket = depth_bracket.saturating_sub(1),
            '{' => depth_brace += 1,
            '}' => depth_brace = depth_brace.saturating_sub(1),
            ',' if depth_paren == 0 && depth_bracket == 0 && depth_brace == 0 => {
                parts.push(&input[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start <= input.len() {
        parts.push(&input[start..]);
    }
    parts
}

fn is_empty_block(block: Node<'_>, source: &str) -> bool {
    let mut cursor = block.walk();
    for child in block.children(&mut cursor) {
        let kind = child.kind();
        if kind != "{" && kind != "}" && kind != "line_comment" && kind != "block_comment" {
            return false;
        }
    }
    let _ = source;
    true
}

fn collect_preceding_attributes(node: Node<'_>, source: &str) -> Vec<String> {
    let mut attrs = Vec::new();
    let mut cur = node.prev_sibling();
    while let Some(prev) = cur {
        match prev.kind() {
            "attribute_item" => attrs.push(node_text(prev, source).to_string()),
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        cur = prev.prev_sibling();
    }
    attrs
}

fn collect_preceding_comments(node: Node<'_>, source: &str) -> Vec<String> {
    let mut comments = Vec::new();
    let mut cur = node.prev_sibling();
    while let Some(prev) = cur {
        match prev.kind() {
            "line_comment" | "block_comment" => {
                comments.push(node_text(prev, source).to_string());
            }
            "attribute_item" => {}
            _ => break,
        }
        cur = prev.prev_sibling();
    }
    comments
}

fn has_cfg_test_attribute(node: Node<'_>, source: &str) -> bool {
    collect_preceding_attributes(node, source)
        .into_iter()
        .any(|attr| crate::language::rust_cfg_is_test(&attr))
}

/// True for a function in an `impl Trait for Type` block. The trait fixes
/// the method's signature, so an empty body is a choice the trait allows
/// (`fn flush(&self) {}` on a logger that never buffers), not a stub.
fn in_trait_impl(func: Node<'_>) -> bool {
    let mut p = func.parent();
    while let Some(n) = p {
        match n.kind() {
            "impl_item" => return n.child_by_field_name("trait").is_some(),
            "function_item" | "source_file" => return false,
            _ => p = n.parent(),
        }
    }
    false
}
