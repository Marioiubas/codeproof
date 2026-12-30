use super::{contains_placeholder_phrase, extract_requirement_ids, make_finding, node_text};
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
use crate::walk::{Visit, preorder, preorder_with};
use tree_sitter::Node;

/// The syntax rules over `root`, with `h`, the helpers the file sees.
pub(crate) fn analyze<'t>(
    root: Node<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    let links = crate::walk::Links::new(root);
    preorder_with(root, false, |node, in_interface| {
        walk(
            node,
            &links,
            source,
            file,
            is_test_file,
            *in_interface,
            h,
            out,
        )
    });
    // What those have to say is known; only their places are asked for.
    let findings = out.findings.len();
    let body_of = |f: Node<'t>| f.child_by_field_name("body");
    for (_, body) in super::reading::others(root, source, body_of) {
        count_java_assertions(body, source, file, "", h, out);
    }
    out.findings.truncate(findings);
}

/// Reads one node; returns whether its children are in an interface, or
/// `None` to skip them.
#[allow(clippy::too_many_arguments)]
fn walk<'t>(
    node: Node<'t>,
    links: &crate::walk::Links<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    in_interface: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> Option<bool> {
    match node.kind() {
        "interface_declaration" => {
            return Some(true);
        }
        "method_declaration" => {
            let method_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).to_string())
                .unwrap_or_else(|| "<anonymous>".to_string());

            let annotations = collect_java_annotations(node, source);
            let test_kind = annotations
                .iter()
                .find_map(|a| super::decl::java_test_annotation(a))
                .or_else(|| {
                    super::decl::java_junit3_test(node, source)
                        .then_some(crate::model::TestKind::Normal)
                });
            let is_test_method = test_kind.is_some();
            let is_skipped = test_kind == Some(crate::model::TestKind::Skipped)
                || annotations.iter().any(|a| {
                    // `@Disabled` and `@Ignore` always skip; `@DisabledOnOs`,
                    // `@DisabledIf...` and the like are conditions.
                    super::decl::annotation_skips("java", a)
                })
                // `@Disabled`/`@Ignore` on the class skips all its tests.
                || (is_test_method
                    && super::decl::jvm_enclosing_class_skip(node, links, source, "java").is_some());

            if is_test_method {
                if is_skipped {
                    out.findings.push(make_finding(
                        FindingKind::SkippedTest,
                        Severity::High,
                        file,
                        node,
                        &method_name,
                        format!(
                            "Test `{method_name}` is skipped via @Disabled/@Ignore or `enabled = false`"
                        ),
                        source,
                    ));
                }

                // JUnit 4 `@Test(expected = E.class)` fails unless E is
                // thrown: the annotation is the test's oracle.
                let expects_throw = annotations.iter().any(|a| {
                    let c: String = a.chars().filter(|c| !c.is_whitespace()).collect();
                    (c.starts_with("@Test(") || c.starts_with("@org.junit.Test("))
                        && c.contains("expected=")
                });
                // jqwik fails a `boolean` property that returns `false`.
                let returns_check = annotations.iter().any(|a| {
                    let name = a.trim_start_matches('@').split('(').next().unwrap_or(a);
                    name.rsplit('.').next() == Some("Property")
                }) && node
                    .child_by_field_name("type")
                    .is_some_and(|t| matches!(node_text(t, source).trim(), "boolean" | "Boolean"))
                    && node.child_by_field_name("body").is_some_and(|b| {
                        super::common::descendants(b).into_iter().any(|r| {
                            r.kind() == "return_statement"
                                && r.named_child(0)
                                    .is_some_and(|v| !matches!(v.kind(), "true" | "false"))
                        })
                    });
                let others = usize::from(expects_throw) + usize::from(returns_check);
                let (counted, by_keyword) = (node.child_by_field_name("body"))
                    .map_or((0, false), |body| {
                        count_java_assertions(body, source, file, &method_name, h, out)
                    });
                let assertions = others + counted;
                if by_keyword && others == 0 && !is_skipped {
                    out.by_keyword.push(node.start_position().row + 1);
                }

                if !is_skipped && assertions == 0 {
                    out.findings.push(make_finding(
                        FindingKind::AssertionlessTest,
                        Severity::High,
                        file,
                        node,
                        &method_name,
                        format!("JUnit test `{method_name}` has no non-tautological assertions"),
                        source,
                    ));
                }

                out.tests.push(TestCase {
                    only_stand_ins: false,
                    reported_as: Vec::new(),
                    scope: Vec::new(),
                    titles: Vec::new(),
                    requirement_ids: extract_requirement_ids(&method_name),
                    name: method_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped: is_skipped,
                    kind: test_kind.unwrap_or_default(),
                });
                return None;
            }

            if !is_test_file && !in_interface {
                // An override fulfils a contract: an empty body is a
                // deliberate no-op (`flush()` on an in-memory writer) and
                // `UnsupportedOperationException` a deliberately unsupported
                // operation (`Iterator.remove()`).
                let is_override = annotations.iter().any(|a| a == "@Override");
                if super::common::is_mock_name(&method_name) {
                    out.findings.push(make_finding(
                        FindingKind::MockedProduction,
                        Severity::High,
                        file,
                        node,
                        &method_name,
                        format!(
                            "Production Java method `{method_name}` appears to be a mock or stub"
                        ),
                        source,
                    ));
                }

                if let Some(body) = node.child_by_field_name("body") {
                    if is_empty_java_block(body)
                        && !is_override
                        && !node_text(body, source)
                            .to_ascii_lowercase()
                            .contains("intentionally empty")
                    {
                        out.findings.push(make_finding(
                            FindingKind::PlaceholderImpl,
                            Severity::Critical,
                            file,
                            node,
                            &method_name,
                            format!("Java method `{method_name}` has an empty body"),
                            source,
                        ));
                    } else if is_generated_stub(body, source) {
                        out.findings.push(make_finding(
                            FindingKind::PlaceholderImpl,
                            Severity::Critical,
                            file,
                            node,
                            &method_name,
                            format!(
                                "Java method `{method_name}` only contains the stub its IDE generated"
                            ),
                            source,
                        ));
                    } else {
                        // The method of an anonymous class overrides one, too.
                        let mut inner = 0;
                        preorder(body, |n, _| {
                            if n.kind() == "class_body" {
                                inner = inner.max(n.end_byte());
                            }
                            let overrides = is_override || n.start_byte() < inner;
                            prod_issues_at(n, source, file, &method_name, overrides, out);
                            Visit::Descend
                        });
                    }
                }
                return None;
            }
        }
        _ => {}
    }
    Some(in_interface)
}

/// `// TODO Auto-generated method stub` with `return null;`, as Eclipse
/// writes it. A method that returns nothing may be meant to do nothing.
fn is_generated_stub(body: Node<'_>, source: &str) -> bool {
    let mut w = body.walk();
    let (comments, code): (Vec<_>, Vec<_>) = body
        .named_children(&mut w)
        .partition(|c| c.kind().contains("comment"));
    code.len() == 1
        && code[0].kind() == "return_statement"
        && code[0].named_child(0).is_some_and(|v| {
            matches!(node_text(v, source), "null" | "false" | "true" | "''")
                || node_text(v, source).parse::<f64>().is_ok()
        })
        && comments
            .iter()
            .any(|c| node_text(*c, source).contains("Auto-generated method stub"))
}

/// Reports a placeholder throw or a swallowed exception at one node of a
/// production method body.
fn prod_issues_at(
    node: Node<'_>,
    source: &str,
    file: &str,
    method_name: &str,
    is_override: bool,
    out: &mut FileAnalysis,
) {
    match node.kind() {
        "throw_statement" => {
            let txt = node_text(node, source);
            // `throw new UnsupportedOperationException()` with no message is
            // the classic stub. With a message that says why ("String value
            // is empty", the runtime type's name), or in an override, it is
            // a deliberate refusal.
            let compact: String = txt.chars().filter(|c| !c.is_whitespace()).collect();
            let bare_unsupported = compact.contains("UnsupportedOperationException()");
            // Of Commons Lang: it has no other use.
            let thrown = compact.split('(').next().unwrap_or("");
            let thrown = thrown.trim_start_matches("thrownew").rsplit('.').next();
            let not_written = thrown == Some("NotImplementedException");
            // NetBeans writes `"Not supported yet."` into the methods it generates.
            let netbeans = compact.contains("UnsupportedOperationException(\"Notsupportedyet");
            if contains_placeholder_phrase(txt)
                || netbeans
                || not_written
                || (bare_unsupported && !is_override)
            {
                out.findings.push(make_finding(
                    FindingKind::PlaceholderImpl,
                    Severity::Critical,
                    file,
                    node,
                    method_name,
                    format!("Placeholder throw statement found in `{method_name}`"),
                    source,
                ));
            }
        }
        "catch_clause" => {
            // An exception caught on purpose says so: in a comment (`//
            // Fall back to parse as a double below.`) or in the name of
            // the variable that holds it (`catch (ParseException ignored)`).
            let named_ignored = {
                let mut w = node.walk();
                node.named_children(&mut w)
                    .find(|c| c.kind() == "catch_formal_parameter")
                    .and_then(|p| p.child_by_field_name("name"))
                    .is_some_and(|n| {
                        matches!(
                            node_text(n, source).trim(),
                            "ignored" | "ignore" | "expected" | "unused" | "_"
                        )
                    })
            };
            if let Some(body) = node.child_by_field_name("body")
                && is_empty_java_block(body)
                && !named_ignored
                && !super::has_explanatory_comment(body, source)
            {
                out.findings.push(make_finding(
                    FindingKind::SwallowedError,
                    Severity::Medium,
                    file,
                    node,
                    method_name,
                    format!("Empty catch block in `{method_name}` silently swallows exceptions"),
                    source,
                ));
            }
        }
        _ => {}
    }
}

/// Counts the assertions in a test body: library assertions (any
/// `assert*`, `fail`, Mockito-style `verify`, fluent chains rooted in one),
/// the keyword `assert` where it is sure to be reached (not after a `return`,
/// nor in a method of a class inside of the test) and switched on
/// ([`super::setup::FileSetup::asserts_on`]),
/// and calls to helpers that assert, from this file or its package. A
/// fluent chain (`assertThat(x).isEqualTo(y)`) counts once. And whether all of
/// them are the keyword.
fn count_java_assertions(
    body: Node<'_>,
    source: &str,
    file: &str,
    method_name: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> (usize, bool) {
    let (mut count, mut keywords) = (0, 0);
    let inert = super::inert::Inert::of(body, source, crate::dataflow::assertion::Family::Java, h);
    // Each node is handed its parent by the traversal: `Node::parent`
    // searches down from the root, which would make a deep body quadratic.
    // The body's own parent is the method, never a call.
    let mut returns = usize::MAX;
    let asserts_on = super::setup::current().asserts_on;
    preorder_with(
        body,
        (None, false),
        |node, &(parent, in_class): &(Option<Node<'_>>, bool)| {
            let mut here = java_assertions_at(node, parent, source, file, method_name, h, out);
            let keyword = node.kind() == "assert_statement";
            if keyword && (in_class || node.start_byte() > returns || !asserts_on) {
                here = 0;
            }
            here = inert.credit(node, here);
            count += here;
            keywords += if keyword { here } else { 0 };
            if node.kind() == "return_statement" {
                returns = returns.min(node.start_byte());
            }
            Some((Some(node), in_class || node.kind() == "class_body"))
        },
    );
    (count, count > 0 && count == keywords)
}

/// The assertions `node` itself makes, reporting a tautological one.
fn java_assertions_at(
    node: Node<'_>,
    parent: Option<Node<'_>>,
    source: &str,
    file: &str,
    method_name: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;
    if h.runs_check(node) {
        return 1;
    }

    let is_chain_inner = parent.is_some_and(|p| {
        p.kind() == "method_invocation"
            && p.child_by_field_name("object")
                .is_some_and(|o| o.id() == node.id())
    });
    let counts = match node.kind() {
        "assert_statement" => true,
        "method_invocation" => {
            !is_chain_inner
                && (crate::dataflow::helpers::java_counts_as_assertion(node, source, h)
                    || java_calls_imported_asserting(node, source, h))
        }
        _ => false,
    };
    if counts {
        let full = node_text(node, source);
        if crate::dataflow::assertion::is_tautological(
            crate::dataflow::assertion::Family::Java,
            full,
        ) {
            out.findings.push(make_finding(
                FindingKind::TautologicalAssertion,
                Severity::High,
                file,
                node,
                method_name,
                format!("Tautological assertion `{full}` in `{method_name}`"),
                source,
            ));
        } else {
            count += 1;
        }
    }

    count
}

fn collect_java_annotations(method_node: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cursor = method_node.walk();
    for child in method_node.children(&mut cursor) {
        if child.kind() == "modifiers" {
            let mut m_cursor = child.walk();
            for m_child in child.children(&mut m_cursor) {
                if m_child.kind() == "marker_annotation" || m_child.kind() == "annotation" {
                    out.push(node_text(m_child, source).trim().to_string());
                }
            }
        }
    }
    out
}

fn is_empty_java_block(block: Node<'_>) -> bool {
    if block.kind() != "block" {
        return false;
    }
    let mut cursor = block.walk();
    for child in block.children(&mut cursor) {
        let kind = child.kind();
        if kind != "{" && kind != "}" && kind != "line_comment" && kind != "block_comment" {
            return false;
        }
    }
    true
}

/// True if this call, or one of its chain, is a call the symbol index
/// resolved to an asserting helper, exactly as written: `Checks.positive`
/// for an imported class, `positive` for a static import.
fn java_calls_imported_asserting(call: Node<'_>, source: &str, h: &FileHelpers) -> bool {
    if h.imported_asserting.is_empty() {
        return false;
    }
    let mut cur = Some(call);
    while let Some(c) = cur.filter(|c| c.kind() == "method_invocation") {
        if let Some(n) = c.child_by_field_name("name") {
            let name = node_text(n, source).trim();
            let callee = match c.child_by_field_name("object") {
                Some(o) => format!(
                    "{}.{name}",
                    node_text(o, source)
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect::<String>()
                ),
                None => name.to_string(),
            };
            if h.asserts_at(&callee, c) && h.imported_asserting.contains(&callee) {
                return true;
            }
        }
        cur = c.child_by_field_name("object");
    }
    false
}
