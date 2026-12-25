use super::decl::RustIgnored;
use super::{contains_placeholder_phrase, extract_requirement_ids, make_finding, node_text};
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
use crate::walk::Links;
use std::collections::HashSet;
use tree_sitter::Node;

/// The syntax rules over `root`, with `h`, the helpers the file sees.
pub(crate) fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    // One heap stack drives both walkers, in the pre-order a recursive
    // descent would take: `Item` frames read items, `Body` frames read a
    // function body for production issues.
    let mut stack = vec![Frame::Item {
        node: root,
        in_test_context: is_test_file,
        in_trait_item: false,
    }];
    let mut kids = Vec::new();
    let fam = &Links::new(root);
    while let Some(frame) = stack.pop() {
        let at = stack.len();
        match frame {
            Frame::Item {
                node,
                in_test_context,
                in_trait_item,
            } => walk(
                node,
                fam,
                source,
                file,
                in_test_context,
                in_trait_item,
                h,
                out,
                &mut stack,
            ),
            Frame::Body {
                node,
                in_test_context,
                fn_name,
            } => walk_body_for_prod_issues(
                node,
                source,
                file,
                in_test_context,
                &fn_name,
                out,
                &mut stack,
            ),
        }
        // Children were pushed in document order: reverse them so the
        // first is visited first.
        kids.clear();
        kids.extend(stack.drain(at..));
        stack.extend(kids.drain(..).rev());
    }
}

/// A pending visit of the Rust walker.
enum Frame<'t> {
    Item {
        node: Node<'t>,
        in_test_context: bool,
        in_trait_item: bool,
    },
    Body {
        node: Node<'t>,
        in_test_context: bool,
        fn_name: std::rc::Rc<str>,
    },
}

/// Reads one item-level node; schedules its children on `stack`, in
/// document order.
#[allow(clippy::too_many_arguments)]
fn walk<'t>(
    node: Node<'t>,
    fam: &Links<'t>,
    source: &str,
    file: &str,
    in_test_context: bool,
    in_trait_item: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
    stack: &mut Vec<Frame<'t>>,
) {
    let item = |node: Node<'t>, in_test_context: bool, in_trait_item: bool| Frame::Item {
        node,
        in_test_context,
        in_trait_item,
    };
    match node.kind() {
        "mod_item" => {
            let is_cfg_test = has_cfg_test_attribute(node, fam, source);
            let next_test_ctx = in_test_context || is_cfg_test;
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                stack.push(item(child, next_test_ctx, false));
            }
            return;
        }
        "trait_item" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                stack.push(item(child, in_test_context, true));
            }
            return;
        }
        "macro_invocation" => {
            let tests = super::decl::rust_macro_tests(node, source);
            if !tests.is_empty() {
                for t in tests {
                    // A quickcheck property's `bool` result is its oracle.
                    let (checks, always) = super::decl::rust_token_assertions(t.body, source);
                    let assertions = checks + usize::from(t.returns);
                    always_holds(&always, source, file, &t.name, out);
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
                        reported_as: Vec::new(),
                        scope: Vec::new(),
                        titles: Vec::new(),
                        requirement_ids: extract_requirement_ids(&t.name),
                        name: t.name,
                        file: file.to_string(),
                        line: t.start.start_position().row + 1,
                        end_line: t.body.end_position().row + 1,
                        assertions,
                        skipped: t.ignored,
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

            let attrs = collect_preceding_attributes(node, fam, source);
            let test_kind = attrs
                .iter()
                .find_map(|a| super::decl::rust_test_attribute(a));
            let is_test_fn = test_kind.is_some();
            let ignored = super::decl::rust_ignored(&attrs);
            let is_ignored = ignored == RustIgnored::All;
            let should_panic = attrs.iter().any(|a| a.contains("should_panic"));

            if is_test_fn {
                let left_out = match ignored {
                    RustIgnored::Nothing => None,
                    RustIgnored::Cases(n) => Some(format!(
                        "Test `{fn_name}` has {n} case(s) marked #[ignore] and skipped during normal runs"
                    )),
                    RustIgnored::All => Some(format!(
                        "Test `{fn_name}` is marked #[ignore] and skipped during normal runs"
                    )),
                };
                if let Some(why) = left_out {
                    out.findings.push(make_finding(
                        FindingKind::SkippedTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        why,
                        source,
                    ));
                }

                // A `#[quickcheck]` property returning `bool`/`TestResult`
                // is checked through its result.
                // So is a `#[test_case(input => expected)]` result.
                let returns = node.child_by_field_name("return_type").is_some();
                let property_result = attrs.iter().any(|a| attribute_checks(a, returns));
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
                    reported_as: Vec::new(),
                    scope: Vec::new(),
                    titles: Vec::new(),
                    requirement_ids: extract_requirement_ids(&fn_name),
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped: is_ignored,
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
                    && !in_trait_impl(node, fam)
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

            // Visit the function body for macro placeholders / swallowed errors
            if let Some(body) = node.child_by_field_name("body") {
                if !in_test_context
                    && super::only_says_unwritten(
                        body,
                        source,
                        &["Err(", "bail!(", "anyhow!(", "eyre!("],
                    )
                {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        node,
                        &fn_name,
                        format!("Function `{fn_name}` only returns \"not implemented\""),
                        source,
                    ));
                }
                stack.push(Frame::Body {
                    node: body,
                    in_test_context,
                    fn_name: fn_name.into(),
                });
            }
            return;
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        stack.push(item(child, in_test_context, in_trait_item));
    }
}

/// Reads one node of a function body; schedules its children on `stack`,
/// in document order (a nested item goes back to the item walker).
fn walk_body_for_prod_issues<'t>(
    node: Node<'t>,
    source: &str,
    file: &str,
    in_test_context: bool,
    shared: &std::rc::Rc<str>,
    out: &mut FileAnalysis,
    stack: &mut Vec<Frame<'t>>,
) {
    let fn_name: &str = shared;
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
                    } else if matches!(macro_name, "panic" | "unreachable") {
                        let full = node_text(node, source);
                        if contains_placeholder_phrase(full) {
                            out.findings.push(make_finding(
                                FindingKind::PlaceholderImpl,
                                Severity::Critical,
                                file,
                                node,
                                fn_name,
                                format!("Placeholder {macro_name}!() found in `{fn_name}`"),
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
            stack.push(Frame::Item {
                node: child,
                in_test_context,
                in_trait_item: false,
            });
        } else {
            stack.push(Frame::Body {
                node: child,
                in_test_context,
                fn_name: shared.clone(),
            });
        }
    }
}

fn count_test_assertions_and_tautologies(
    body: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;
    let inert = super::inert::Inert::of(body, source, crate::dataflow::assertion::Family::Rust, h);
    let given_back = errors_given_back(body, source);
    // Whether the node is in the body of a branch (a `match` arm, the block
    // of an `if` or its `else`, the `else` block of a `let ... else`): a
    // `panic!` there fails the test when its check does not hold, and is
    // its oracle. A condition, a `let` initialiser and a closure or nested
    // function are not branch bodies: a panic there checks nothing (it is
    // caught, runs on another thread, or never runs).
    #[derive(Clone, Copy)]
    struct Ctx {
        branched: bool,
        /// Inside a closure, nested function or async block: nothing below
        /// fails the test itself, however it branches.
        nested: bool,
        /// The children of the parent that are branch bodies.
        bodies: [Option<usize>; 2],
    }
    let top = Ctx {
        branched: false,
        nested: false,
        bodies: [None, None],
    };
    crate::walk::preorder_with(body, top, |node, ctx| {
        let nested = ctx.nested
            || matches!(
                node.kind(),
                "closure_expression" | "function_item" | "async_block"
            );
        let here = !nested
            && (node.kind() == "match_arm"
                || ctx.branched
                || ctx.bodies.contains(&Some(node.id())));
        let own = assertions_at(node, source, file, fn_name, h, out)
            + usize::from(here && (is_failing_macro(node, source) || returns_err(node, source)))
            + usize::from(given_back.contains(&node.id()))
            + usize::from(demands_an_error(node, source));
        count += inert.credit(node, own);
        let field = |f: &str| node.child_by_field_name(f).map(|c| c.id());
        let bodies = match node.kind() {
            "if_expression" => [field("consequence"), field("alternative")],
            "let_declaration" => [field("alternative"), None],
            // `else { .. }` or `else if ..`: its child is the branch body.
            "else_clause" => [node.named_child(0).map(|c| c.id()), None],
            _ => [None, None],
        };
        Some(Ctx {
            branched: here,
            nested,
            bodies,
        })
    });
    count
}

/// Fails a test that returns a `Result` where it stands: `return Err(…)`,
/// `Err(…)?` and `bail!(…)`.
fn returns_err(node: Node<'_>, source: &str) -> bool {
    match node.kind() {
        "return_expression" | "try_expression" => {
            node.named_child(0).is_some_and(|c| is_err(c, source))
        }
        "macro_invocation" => node.child_by_field_name("macro").is_some_and(|m| {
            let name = node_text(m, source).trim();
            name.rsplit("::").next().unwrap_or(name) == "bail"
        }),
        _ => false,
    }
}

/// `Err(…)`.
fn is_err(node: Node<'_>, source: &str) -> bool {
    node.kind() == "call_expression"
        && node
            .child_by_field_name("function")
            .is_some_and(|f| matches!(node_text(f, source).trim(), "Err" | "Result::Err"))
}

/// The errors that `body` gives back as its value, in a branch of it: `Err(…)`
/// at the end of a `match` arm or of an `if`, where that is the last thing in
/// the body or what a `return` returns. A test fails by them as it does by
/// `return Err(…)`. One that is kept, dropped or the value of a closure is
/// none of them.
fn errors_given_back(body: Node<'_>, source: &str) -> HashSet<usize> {
    let mut found = HashSet::new();
    let mut open = vec![(body, false)];
    // What a `return` returns, wherever it stands.
    crate::walk::preorder(body, |n, _| match n.kind() {
        "closure_expression" | "function_item" | "async_block" => crate::walk::Visit::Skip,
        "return_expression" => {
            open.extend(n.named_child(0).map(|v| (v, false)));
            crate::walk::Visit::Descend
        }
        _ => crate::walk::Visit::Descend,
    });
    let last = |n: Node<'_>| {
        let mut w = n.walk();
        n.named_children(&mut w)
            .filter(|c| !matches!(c.kind(), "line_comment" | "block_comment"))
            .last()
            .map(|c| c.id())
    };
    while let Some((n, branched)) = open.pop() {
        let mut w = n.walk();
        match n.kind() {
            "block"
            | "unsafe_block"
            | "expression_statement"
            | "parenthesized_expression"
            | "else_clause" => {
                // `match … { … };` is dropped.
                if n.kind() == "expression_statement" && node_text(n, source).ends_with(';') {
                    continue;
                }
                // `let r = match … { … };`, and then `r`: what it was given.
                let end = last(n);
                let mut before = None;
                let mut end_at = None;
                for c in n.named_children(&mut w) {
                    if Some(c.id()) == end {
                        end_at = Some(c);
                    } else if !c.kind().ends_with("_comment") {
                        before = Some(c);
                    }
                }
                let kept = end_at
                    .filter(|e| e.kind() == "identifier")
                    .and_then(|e| Some((e, before.filter(|b| b.kind() == "let_declaration")?)))
                    .filter(|(e, b)| {
                        let name = b.child_by_field_name("pattern");
                        name.is_some_and(|p| node_text(p, source) == node_text(*e, source))
                    })
                    .and_then(|(_, b)| b.child_by_field_name("value"));
                open.extend(kept.or(end_at).map(|c| (c, branched)));
            }
            "if_expression" => {
                let ways = ["consequence", "alternative"];
                let ways = ways.iter().filter_map(|f| n.child_by_field_name(f));
                open.extend(ways.map(|c| (c, true)));
            }
            "match_expression" => {
                if let Some(arms) = n.child_by_field_name("body") {
                    let arms = arms.named_children(&mut w);
                    // `Err(e) => Err(e)` is a long way to write `?`.
                    let handed_on = |a: &Node<'_>, v: Node<'_>| {
                        let of = a.child_by_field_name("pattern");
                        of.is_some_and(|p| node_text(p, source) == node_text(v, source))
                    };
                    let values = arms.filter_map(|a| {
                        a.child_by_field_name("value")
                            .filter(|v| !handed_on(&a, *v))
                    });
                    open.extend(values.map(|v| (v, true)));
                }
            }
            _ if branched && is_err(n, source) => {
                found.insert(n.id());
            }
            _ => {}
        }
    }
    found
}

/// `parse("x").unwrap_err()`, `.expect_err("…")`: fails the test unless the
/// code does. That a call succeeds (`.unwrap()`, `?`) is what every test of
/// it needs, and no check of what it does: a test with no more than that is a
/// smoke test. An error made of a literal says nothing about the code.
fn demands_an_error(node: Node<'_>, source: &str) -> bool {
    let method = |n: Node<'_>| {
        let f = n
            .child_by_field_name("function")
            .filter(|f| n.kind() == "call_expression" && f.kind() == "field_expression")?;
        source.get(f.child_by_field_name("field")?.byte_range())
    };
    if !method(node).is_some_and(|name| matches!(name, "unwrap_err" | "expect_err")) {
        return false;
    }
    let mut on = node;
    for _ in 0..32 {
        let next = match on.kind() {
            "call_expression" => match on.child_by_field_name("function") {
                Some(f) if f.kind() == "generic_function" => f.child_by_field_name("function"),
                f => f,
            },
            "field_expression" => on.child_by_field_name("value"),
            "await_expression"
            | "try_expression"
            | "parenthesized_expression"
            | "reference_expression" => on.named_child(0),
            _ => break,
        };
        match next {
            Some(n) => on = n,
            None => break,
        }
    }
    let text = node_text(on, source);
    let own = matches!(text, "Err" | "Ok")
        || ["std::", "core::", "Err::", "Result::"]
            .iter()
            .any(|p| text.starts_with(p));
    !on.kind().ends_with("_literal") && !own
}

/// Checks a library makes without an assertion's name: assert_cmd's
/// `cmd.assert().success()`, mockall's `m.expect_save().times(1)` (checked
/// when the mock drops), wiremock's `Mock::given(…).expect(1)` (the same),
/// trybuild's `t.compile_fail(…)`, and what only the libraries the file
/// names (`libs`) mean by it: mockito's bare `m.assert()`.
pub(crate) fn is_library_check(
    call: Node<'_>,
    source: &str,
    libs: &std::collections::BTreeSet<String>,
) -> bool {
    fn method<'t>(c: Node<'t>, source: &str) -> Option<(String, Node<'t>)> {
        let f = c
            .child_by_field_name("function")
            .filter(|f| f.kind() == "field_expression")?;
        let name = node_text(f.child_by_field_name("field")?, source);
        Some((name.to_string(), f.child_by_field_name("value")?))
    }
    let Some((name, receiver)) = method(call, source) else {
        // `quickcheck(prop as fn(i32) -> bool)`.
        return libs.contains("quickcheck")
            && call.child_by_field_name("function").is_some_and(|f| {
                matches!(
                    node_text(f, source),
                    "quickcheck" | "quickcheck::quickcheck"
                )
            });
    };
    let named = |libraries: &[&str]| libraries.iter().any(|l| libs.contains(*l));
    let on = method(receiver, source).map(|(n, _)| n).unwrap_or_default();
    let args = call
        .child_by_field_name("arguments")
        .map(|a| node_text(a, source).trim());
    match name.as_str() {
        "success" | "failure" | "code" | "interrupted" | "stdout" | "stderr" => on == "assert",
        // `times(0..)` holds whatever happens.
        "times" => on.starts_with("expect_") && args.is_some_and(bounds),
        // `Mock::given(…).respond_with(…).expect(1).mount(&server)`.
        "expect" if named(&["wiremock"]) => {
            args.is_some_and(bounds) && {
                let mut link = Some(receiver);
                let mut found = false;
                for _ in 0..8 {
                    let Some((n, on)) = link.and_then(|l| method(l, source)) else {
                        break;
                    };
                    found |= n == "respond_with";
                    link = Some(on);
                }
                found
            }
        }
        // trybuild and trycmd name the files to run.
        "compile_fail" | "pass" => args.is_some_and(|a| a.ends_with(".rs\")")),
        "case" if named(&["trycmd"]) => true,
        "quickcheck" => named(&["quickcheck"]),
        // assert_cmd's `cmd.assert()` alone checks nothing.
        "assert" => {
            args == Some("()") && named(&["mockito", "httpmock"]) && !named(&["assert_cmd"])
        }
        "assert_async" | "assert_hits" | "assert_hits_async" | "assert_calls"
        | "assert_calls_async" => named(&["mockito", "httpmock"]),
        "assert_eq" | "assert_debug_eq" => named(&["expect_test"]),
        _ => false,
    }
}

/// Whether a count (`(1)`, `(2..)`) can fail to hold: `(0..)` cannot.
fn bounds(args: &str) -> bool {
    let a: String = args.chars().filter(|c| !c.is_whitespace()).collect();
    !matches!(a.as_str(), "(0..)" | "(..)")
}

/// The libraries whose checks have names too common to go by alone.
pub(crate) const NAMED_LIBRARIES: &[&str] = &[
    "assert2",
    "assert_cmd",
    "expect_test",
    "httpmock",
    "mockito",
    "quickcheck",
    "trycmd",
    "wiremock",
];

/// Whether an attribute of a test checks what the test returns or that it
/// panics: `#[quickcheck]`, `#[test_case(5 => -5)]`,
/// `#[test_case(-1 => panics "negative")]`.
pub(crate) fn attribute_checks(attr: &str, returns: bool) -> bool {
    let case = attr
        .contains("test_case")
        .then(|| attr.rsplit_once("=>"))
        .flatten();
    (returns && (attr.contains("quickcheck") || case.is_some()))
        || case.is_some_and(|(_, expected)| expected.trim_start().starts_with("panics"))
}

/// A macro that keeps what it is given as tokens or text: an assertion in it
/// is not run there.
fn only_quotes(last: &str) -> bool {
    matches!(
        last,
        "quote" | "quote_spanned" | "parse_quote" | "stringify" | "concat" | "compile_error"
    )
}

/// Whether the value of `node` goes nowhere: `verify_that!(…);`,
/// `let _ = verify_that!(…);`.
fn is_dropped(node: Node<'_>, source: &str) -> bool {
    let line = source[..node.start_byte()]
        .rsplit([';', '{', '}'])
        .next()
        .unwrap_or("")
        .trim();
    source[node.end_byte()..].trim_start().starts_with(';')
        && (line.is_empty() || line.replace(' ', "") == "let_=")
}

/// `panic!(...)`, `unreachable!(...)`.
fn is_failing_macro(node: Node<'_>, source: &str) -> bool {
    node.kind() == "macro_invocation"
        && node.child_by_field_name("macro").is_some_and(|m| {
            let m = node_text(m, source).trim();
            matches!(m.rsplit("::").next().unwrap_or(m), "panic" | "unreachable")
        })
}

/// The assertions `node` itself makes (its descendants are counted
/// separately), reporting a tautological one.
fn assertions_at(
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
        // A path-qualified or library assertion macro (`insta::assert_snapshot!`,
        // `assert_matches!`, `prop_assert_eq!`): its last segment says so.
        let last = macro_name.rsplit("::").next().unwrap_or(macro_name);
        // googletest's `verify_that!` returns the outcome: dropped, it
        // checks nothing.
        let library_assert = (crate::dataflow::helpers::rust_assertion_macro(last)
            && !h.hollow_macro_at(last, node))
            || (last.starts_with("verify_") && !is_dropped(node, source));
        // `ensure!(got == 3)` returns the error the test then fails with.
        let ensures = last == "ensure"
            && !node_text(node, source)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .contains("ensure!(true");
        // What a macro is given is tokens to the grammar: the branches of
        // `tokio::select!`, the body of `proptest!(|(c in 0..9)| {…})` and of
        // `insta::with_settings!({…}, {…})`.
        if !is_assert && !library_assert && !only_quotes(last) && !h.macros_dropping.contains(last)
        {
            let mut w = node.walk();
            for given in node
                .named_children(&mut w)
                .filter(|c| c.kind() == "token_tree")
            {
                let (checks, always) = super::decl::rust_token_assertions(given, source);
                count += checks;
                always_holds(&always, source, file, fn_name, out);
            }
        }
        let assert2 = matches!(last, "check" | "let_assert")
            && h.rust_libs.contains("assert2")
            && !h.hollow_macro_at(last, node);
        let library_assert = library_assert || assert2;
        if ensures {
            count += 1;
        }
        let property = last.starts_with("prop_assert");
        if !is_assert && !property && (h.macro_asserts_at(macro_name, node) || library_assert) {
            count += 1;
        }
        if is_assert || property {
            if is_tautological_rust_assert(node, source) {
                always_holds(&[node], source, file, fn_name, out);
            } else {
                count += 1;
            }
        }
    }

    if node.kind() == "call_expression"
        && let Some(func) = node.child_by_field_name("function")
        && (h.asserts_at(node_text(func, source).trim(), node)
            || is_library_check(node, source, &h.rust_libs))
    {
        count += 1;
    }
    count
}

/// Reports the assertions `always` of a test, which hold whatever it does.
fn always_holds(always: &[Node<'_>], source: &str, file: &str, test: &str, out: &mut FileAnalysis) {
    for node in always {
        out.findings.push(make_finding(
            FindingKind::TautologicalAssertion,
            Severity::High,
            file,
            *node,
            test,
            format!("Tautological assertion in test `{test}` always passes"),
            source,
        ));
    }
}

fn is_tautological_rust_assert(node: Node<'_>, source: &str) -> bool {
    crate::dataflow::assertion::is_tautological(
        crate::dataflow::assertion::Family::Rust,
        node_text(node, source),
    )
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

fn collect_preceding_attributes<'t>(node: Node<'t>, fam: &Links<'t>, source: &str) -> Vec<String> {
    let mut attrs = Vec::new();
    let mut cur = fam.prev_sibling(node);
    while let Some(prev) = cur {
        match prev.kind() {
            "attribute_item" => attrs.push(node_text(prev, source).to_string()),
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        cur = fam.prev_sibling(prev);
    }
    attrs
}

fn has_cfg_test_attribute<'t>(node: Node<'t>, fam: &Links<'t>, source: &str) -> bool {
    collect_preceding_attributes(node, fam, source)
        .into_iter()
        .any(|attr| crate::language::rust_cfg_is_test(&attr))
}

/// True for a function in an `impl Trait for Type` block. The trait fixes
/// the method's signature, so an empty body is a choice the trait allows
/// (`fn flush(&self) {}` on a logger that never buffers), not a stub.
fn in_trait_impl<'t>(func: Node<'t>, fam: &Links<'t>) -> bool {
    fam.nearest(crate::walk::fact::RUST_IMPL_OR_FN, func, |n| {
        matches!(n.kind(), "impl_item" | "function_item" | "source_file")
    })
    .is_some_and(|n| n.kind() == "impl_item" && n.child_by_field_name("trait").is_some())
}
