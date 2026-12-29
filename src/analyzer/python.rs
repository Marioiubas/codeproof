use super::{
    contains_placeholder_phrase, extract_requirement_ids, make_finding, node_text, unwritten,
};
use crate::dataflow::assertion::{self, Family};
use crate::dataflow::helpers::FileHelpers;
use crate::dataflow::py_base_tests;
use crate::model::{FileAnalysis, FindingKind, Severity, TestCase};
use crate::walk::{Visit, preorder};
use std::collections::BTreeSet;
use tree_sitter::Node;

/// The syntax rules over `root`, with `h`, the helpers the file sees.
pub(crate) fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    mut h: FileHelpers,
    out: &mut FileAnalysis,
) {
    use crate::dataflow::helpers as hp;
    h.imported_asserting
        .extend(hp::python_testing_imports(root, source));
    // Overrides within this file (the package index has the rest).
    let classes = hp::python_classes(root, source);
    h.overridden.extend(hp::python_overridden(&classes));
    h.plain_cases.extend(hp::python_plain_cases(&classes));
    h.test_cases.extend(hp::python_test_cases(&classes, None));
    hp::python_steady_here(&classes, &mut h.steady);
    let own = py_base_tests::Module::new(root, source).fixtures;
    py_base_tests::nearer(&mut h.fixtures, own);
    if super::setup::current().prepared {
        h.steady.clear();
    }
    h.test_mixins
        .extend(hp::python_test_mixins(&classes, &h.test_cases));
    analyze_with(root, source, file, is_test_file, &h, out);
}

/// The syntax rules over `root` with the file's helpers already built.
pub(crate) fn analyze_with<'t>(
    root: Node<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) {
    let fam = crate::walk::Links::new(root);
    preorder(root, |node, _| {
        walk(node, &fam, source, file, is_test_file, h, out)
    });
    // What those have to say is known; only their places are asked for.
    let findings = out.findings.len();
    let body_of = |f: Node<'t>| f.child_by_field_name("body");
    for (_, body) in super::reading::others(root, source, body_of) {
        let plain = BTreeSet::new();
        count_python_assertions(body, source, file, "", h, &plain, out);
    }
    out.findings.truncate(findings);
}

/// Reads one node; says whether to read its children.
fn walk<'t>(
    node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> Visit {
    match node.kind() {
        "function_definition" => {
            let fn_name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).to_string())
                .unwrap_or_else(|| "<anonymous>".to_string());

            let decorators = collect_python_decorators(node, fam, source);
            let is_test_fn = crate::dataflow::helpers::python_is_test_function(
                node,
                fam,
                source,
                file,
                &h.test_mixins,
                &h.test_cases,
            );
            let skip_reason = if is_test_fn {
                crate::dataflow::helpers::python_unconditional_skip(node, fam, source).or_else(
                    || has_no_cases(node, fam, source, h).then_some("an empty list of parameters"),
                )
            } else {
                None
            };
            let is_skipped = skip_reason.is_some();

            if is_test_fn {
                let mut req_ids = extract_requirement_ids(&fn_name);
                // A docstring is prose about the test, as a comment is.
                let docstring = node
                    .child_by_field_name("body")
                    .and_then(|b| b.named_child(0))
                    .filter(|s| s.kind() == "expression_statement")
                    .and_then(|s| s.named_child(0))
                    .filter(|s| s.kind() == "string");
                if let Some(doc) = docstring {
                    for id in super::tags::ids_in_prose(node_text(doc, source), true) {
                        if !req_ids.contains(&id) {
                            req_ids.push(id);
                        }
                    }
                }

                if let Some(reason) = skip_reason {
                    out.findings.push(make_finding(
                        FindingKind::SkippedTest,
                        Severity::High,
                        file,
                        node,
                        &fn_name,
                        format!("Test `{fn_name}` is marked skipped via {reason}"),
                        source,
                    ));
                }

                // Nothing in it runs, whatever it asserts.
                let unawaited = !is_skipped && is_never_awaited(node, fam, &decorators, source, h);
                let assertions = if unawaited {
                    0
                } else if let Some(body) = node.child_by_field_name("body") {
                    let plain = py_base_tests::relays(node, fam, source, h);
                    let count =
                        count_python_assertions(body, source, file, &fn_name, h, &plain, out);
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
                        if unawaited {
                            format!(
                                "Test `{fn_name}` never runs its body: `unittest.TestCase` calls it and drops the coroutine or generator it returns (use `unittest.IsolatedAsyncioTestCase`)"
                            )
                        } else {
                            let body = node.child_by_field_name("body");
                            let (named, lambdas) = body
                                .map(|b| super::pools::unread(b, source))
                                .unwrap_or_default();
                            let pool = !(named.is_empty() && lambdas.is_empty());
                            format!(
                                "Test `{fn_name}` has no non-tautological assertions{}{}",
                                if pool { ": " } else { "" },
                                if pool { super::pools::ADVICE } else { "" },
                            )
                        },
                        source,
                    ));
                }

                out.tests.push(TestCase {
                    only_stand_ins: false,
                    reported_as: Vec::new(),
                    scope: Vec::new(),
                    titles: Vec::new(),
                    name: fn_name,
                    file: file.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    assertions,
                    skipped: is_skipped,
                    requirement_ids: req_ids,
                    kind: crate::model::TestKind::Normal,
                });
                return Visit::Skip;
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
                // A base-class default that a subclass overrides is meant
                // to be replaced (`JSONProvider.dumps`, `BaseAdapter.send`).
                let overridden =
                    crate::dataflow::helpers::python_enclosing_class(node, fam, source)
                        .is_some_and(|c| h.overridden.contains(&format!("{c}.{fn_name}")));
                if let Some(body) = node.child_by_field_name("body")
                    && is_placeholder_python_block(body, source)
                    && !is_interface_declaration(node, fam, source)
                    && !overridden
                    && !unwritten::is_for_types(node, fam, source)
                    && !is_deliberate_python_default(&fn_name, body, source)
                    && !is_whole_by_its_decorator(node, body, fam, source)
                    && (!unwritten::only_documented(body)
                        || !file.ends_with(".pyi")
                            && unwritten::should_do_more(node, body, fam, &h.used, source))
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
                && !super::has_explanatory_comment(node, source)
                && !catches_only_expected_python_exceptions(node, source)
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
    Visit::Descend
}

/// `@pytest.mark.parametrize("a, b", [])`: pytest skips the test.
fn has_no_cases<'t>(
    test: Node<'t>,
    fam: &crate::walk::Links<'t>,
    source: &str,
    h: &FileHelpers,
) -> bool {
    let Some(whole) = fam
        .parent(test)
        .filter(|p| p.kind() == "decorated_definition")
    else {
        return false;
    };
    let mut w = whole.walk();
    whole
        .named_children(&mut w)
        .filter(|d| d.kind() == "decorator")
        .filter_map(|d| d.named_child(0).filter(|c| c.kind() == "call"))
        .filter(|c| {
            c.child_by_field_name("function")
                .is_some_and(|f| node_text(f, source).ends_with("mark.parametrize"))
        })
        .filter_map(|c| c.child_by_field_name("arguments"))
        .any(|args| {
            let mut w = args.walk();
            let given: Vec<Node<'_>> = args
                .named_children(&mut w)
                .filter(|a| a.kind() != "comment")
                .collect();
            let values = given
                .iter()
                .filter(|a| a.kind() == "keyword_argument")
                .find(|a| {
                    a.child_by_field_name("name")
                        .is_some_and(|n| node_text(n, source) == "argvalues")
                })
                .and_then(|a| a.child_by_field_name("value"))
                .or_else(|| {
                    given
                        .get(1)
                        .copied()
                        .filter(|a| a.kind() != "keyword_argument")
                });
            values.is_some_and(|v| super::idle::holds_nothing(v, source, &h.empty_tables))
        })
}

/// An `async def` test, or one that yields, in a class that is a
/// `unittest.TestCase` and no more: calling it only makes a coroutine or a
/// generator, which nobody runs. A decorator of the project's own may.
fn is_never_awaited<'t>(
    test: Node<'t>,
    fam: &crate::walk::Links<'t>,
    decorators: &[String],
    source: &str,
    h: &FileHelpers,
) -> bool {
    let plain = !h.plain_cases.is_empty()
        && crate::dataflow::helpers::python_enclosing_class(test, fam, source)
            .is_some_and(|c| h.plain_cases.contains(&c));
    if !plain
        || !decorators.iter().all(|d| {
            let d = d.trim_start_matches('@').trim_start();
            [
                "pytest.mark.",
                "unittest.",
                "mock.",
                "patch",
                "skip",
                "expectedFailure",
            ]
            .iter()
            .any(|own| d.starts_with(own))
        })
    {
        return false;
    }
    if test.child(0).is_some_and(|c| c.kind() == "async") {
        return true;
    }
    let mut yields = false;
    if let Some(body) = test.child_by_field_name("body") {
        preorder(body, |n, _| {
            yields |= n.kind() == "yield" && n.is_named();
            if yields || matches!(n.kind(), "function_definition" | "lambda") {
                Visit::Skip
            } else {
                Visit::Descend
            }
        });
    }
    yields
}

fn count_python_assertions(
    body: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    plain: &BTreeSet<usize>,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;
    let inert = super::inert::Inert::of(body, source, Family::Python, h);
    preorder(body, |node, _| {
        let (mut here, inside) = python_assertions_at(node, source, file, fn_name, h, out);
        // `super().test_total()`: see `py_base_tests`.
        if here > 0
            && !plain.contains(&node.id())
            && h.verdict(node).is_some_and(|v| v.test.is_some())
        {
            here = 0;
        }
        count += inert.credit(node, here);
        if inside { Visit::Descend } else { Visit::Skip }
    });
    inert.note(body, count, out);
    count
}

/// The assertions `node` itself makes, reporting a tautological one, and
/// whether its children may hold more.
fn python_assertions_at(
    node: Node<'_>,
    source: &str,
    file: &str,
    fn_name: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> (usize, bool) {
    let mut count = 0;
    if h.runs_check(node) {
        return (1, false);
    }
    let called = node
        .child_by_field_name("function")
        .map_or("", |f| node_text(f, source).trim());
    if let Some((subject, value)) =
        super::hollow::misplaced(node, called, source, Family::Python, h)
    {
        out.findings.push(make_finding(
            FindingKind::TautologicalAssertion,
            Severity::High,
            file,
            node,
            fn_name,
            format!(
                "`{}` in `{fn_name}` only checks whether `{subject}` is truthy: `{value}` is its message, not the value to compare with",
                super::clip_chars(node_text(node, source).trim(), 120)
            ),
            source,
        ));
        return (0, false);
    }

    match node.kind() {
        "assert_statement" => {
            let text = node_text(node, source).trim();
            // `assert lambda: …`: a function is true, and so are a generator
            // and a list with something in it.
            let object = crate::dataflow::asserted(node, source).is_some_and(|e| match e.kind() {
                "lambda" | "generator_expression" => true,
                "list" | "tuple" | "dictionary" | "set" => {
                    let mut w = e.walk();
                    e.named_children(&mut w).any(|c| {
                        !c.is_extra() && !matches!(c.kind(), "list_splat" | "dictionary_splat")
                    })
                }
                _ => false,
            });
            if object || assertion::is_tautological(Family::Python, text) {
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
        // `raise AssertionError("...")`: the test fails explicitly.
        "raise_statement"
            if node.named_child(0).is_some_and(|e| {
                node_text(e, source)
                    .trim_start()
                    .starts_with("AssertionError")
            }) =>
        {
            count += 1;
            return (count, false);
        }
        "call" => {
            let text = node_text(node, source);
            let helper = node
                .child_by_field_name("function")
                .is_some_and(|f| h.asserts_at(node_text(f, source).trim(), node));
            // `self.assertPaid(x)` is the class's own, not unittest's.
            let own = h.verdict(node).is_some();
            if helper
                || !own && crate::dataflow::helpers::python_call_asserts(node, source, &h.py_names)
            {
                if !helper && (assertion::is_tautological(Family::Python, text)) {
                    out.findings.push(make_finding(
                        FindingKind::TautologicalAssertion,
                        Severity::High,
                        file,
                        node,
                        fn_name,
                        format!("Tautological assertion `{}` in `{fn_name}`", text.trim()),
                        source,
                    ));
                    // Its arguments hold nothing further to count.
                    return (count, false);
                }
                count += 1;
            }
        }
        _ => {}
    }
    (count, true)
}

fn collect_python_decorators<'t>(
    fn_node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    source: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(parent) = fam.parent(fn_node)
        && parent.kind() == "decorated_definition"
    {
        let mut cursor = parent.walk();
        for child in parent.children(&mut cursor) {
            if child.kind() == "decorator" {
                out.push(crate::dataflow::helpers::python_decorator(child, source).to_string());
            }
        }
    }
    out
}

/// A placeholder body is the declaration itself, not missing code, for
/// `@abstractmethod` / `@overload` methods and for any method of a `Protocol`
/// or `ABC` class.
fn is_interface_declaration<'t>(
    fn_node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    source: &str,
) -> bool {
    let decorators = collect_python_decorators(fn_node, fam, source);
    if decorators.iter().any(|d| {
        let d = d.trim_start_matches('@').trim();
        let name = d.rsplit('.').next().unwrap_or(d);
        matches!(
            name,
            "abstractmethod"
                | "abstractproperty"
                | "abstractclassmethod"
                | "abstractstaticmethod"
                | "overload"
        )
    }) {
        return true;
    }
    let mut cur = fam.parent(fn_node);
    while let Some(n) = cur {
        if n.kind() == "class_definition" {
            let Some(supers) = n.child_by_field_name("superclasses") else {
                return false;
            };
            let txt = node_text(supers, source);
            return txt
                .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '='))
                .filter(|t| !t.is_empty())
                .any(|t| {
                    let t = t.trim_start_matches("metaclass=");
                    let base = t.rsplit('.').next().unwrap_or(t);
                    matches!(base, "Protocol" | "ABC" | "ABCMeta")
                });
        }
        cur = fam.parent(n);
    }
    false
}

/// Whether a function that does nothing by itself is complete by what decorates
/// it: `@click.group()`, `@hookspec`. So may be any with a docstring alone
/// whose decorator is not one of Python's own; a `pass` under one that is not
/// known stays unwritten.
fn is_whole_by_its_decorator<'t>(
    fn_node: Node<'t>,
    body: Node<'_>,
    fam: &crate::walk::Links<'t>,
    source: &str,
) -> bool {
    const OWN: &[&str] = &[
        "cache",
        "cached_property",
        "classmethod",
        "deleter",
        "lru_cache",
        "property",
        "setter",
        "staticmethod",
        "wraps",
    ];
    if body.named_child_count() == 0 {
        return false;
    }
    let mut w = body.walk();
    let documented = body.named_children(&mut w).all(|s| {
        s.kind() == "comment"
            || s.kind() == "expression_statement"
                && s.named_child(0).is_some_and(|c| c.kind() == "string")
    });
    let nothing = is_only_nothing(body, source);
    collect_python_decorators(fn_node, fam, source)
        .iter()
        .any(|d| {
            let name = d.trim_start_matches('@').split('(').next().unwrap_or(d);
            let last = name.rsplit('.').next().unwrap_or(name).trim();
            nothing && matches!(last, "callback" | "group" | "hookspec")
                || documented && !OWN.contains(&last)
        })
}

/// Whether a body raises nothing: a docstring, `pass`, `...`.
fn is_only_nothing(body: Node<'_>, source: &str) -> bool {
    let mut w = body.walk();
    body.named_children(&mut w).all(|s| match s.kind() {
        "comment" | "pass_statement" => true,
        "expression_statement" => {
            s.named_child(0).is_some_and(|c| c.kind() == "string")
                || node_text(s, source).trim() == "..."
        }
        _ => false,
    })
}

/// True for a placeholder-shaped body that is a deliberate choice:
/// - a protocol method (`__enter__`, `__init__`) that has nothing to do;
/// - a no-op whose docstring says so (`"""As of v2.0 this does nothing by
///   default, but is left for overriding"""`);
/// - a refusal with an explanation (`raise NotImplementedError("Cookie
///   headers should be added with add_unredirected_header()")`).
fn is_deliberate_python_default(fn_name: &str, body: Node<'_>, source: &str) -> bool {
    let mut w = body.walk();
    let stmts: Vec<Node<'_>> = body
        .named_children(&mut w)
        .filter(|n| n.kind() != "comment")
        .collect();
    let docstring = stmts
        .iter()
        .find(|s| {
            s.kind() == "expression_statement"
                && s.named_child(0).is_some_and(|c| c.kind() == "string")
        })
        .map(|s| node_text(*s, source).to_ascii_lowercase());
    let Some(last) = stmts.last() else {
        return false;
    };
    match last.kind() {
        "pass_statement" | "expression_statement" => {
            let is_dunder =
                fn_name.len() > 4 && fn_name.starts_with("__") && fn_name.ends_with("__");
            let documented = docstring.is_some_and(|d| {
                // "Discards the value: a disabled cache keeps nothing."
                let nothing = d
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| !w.is_empty())
                    .fold(("", false), |(before, found), w| {
                        let said = w == "nothing" && !matches!(before, "return" | "returns");
                        (w, found || said)
                    })
                    .1;
                !contains_placeholder_phrase(&d)
                    && (nothing
                        || [
                            "no-op",
                            "noop",
                            "for overriding",
                            "subclasses",
                            "override",
                            "hook",
                            "called when",
                            "called before",
                            "called after",
                            "called by",
                            "intentionally",
                            "deliberately",
                            "on purpose",
                        ]
                        .iter()
                        .any(|p| d.contains(p)))
            });
            is_dunder || documented
        }
        "raise_statement" => {
            let txt = node_text(*last, source);
            // `raise NotImplementedError("...")` with a message that is not
            // itself a placeholder phrase.
            txt.contains("NotImplementedError(")
                && txt.contains(['"', '\''])
                && !contains_placeholder_phrase(txt.replace("NotImplementedError", "").as_str())
        }
        _ => false,
    }
}

/// True for an `except` clause that catches only exceptions that signal
/// an expected condition rather than a failure: an optional dependency
/// that is not installed (`ImportError`, `ModuleNotFoundError`) or the end
/// of an iterator (`StopIteration`).
fn catches_only_expected_python_exceptions(clause: Node<'_>, source: &str) -> bool {
    let text = node_text(clause, source);
    let Some(header) = text
        .strip_prefix("except")
        .and_then(|rest| rest.split(':').next())
    else {
        return false;
    };
    let header = header.split(" as ").next().unwrap_or(header);
    let names: Vec<&str> = header
        .split([',', '(', ')', ' ', '\t', '\n', '\r', '\\'])
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    !names.is_empty()
        && names.iter().all(|n| {
            matches!(
                n.rsplit('.').next().unwrap_or(n),
                "ImportError" | "ModuleNotFoundError" | "StopIteration" | "StopAsyncIteration"
            )
        })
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
    // `log.warning("not yet")` before `raise NotImplementedError` does not
    // make it an implementation.
    let is_log = |s: &Node<'_>| {
        s.kind() == "expression_statement"
            && s.named_child(0)
                .filter(|c| c.kind() == "call")
                .and_then(|c| c.child_by_field_name("function"))
                .is_some_and(|f| {
                    let f = node_text(f, source);
                    let from = f.split('.').next().unwrap_or("").trim_start_matches('_');
                    f == "print" || matches!(from, "log" | "logger" | "logging" | "LOG" | "LOGGER")
                })
    };
    // Whether a docstring alone is enough: see [`unwritten`].
    let Some((&only, before)) = meaningful.split_last() else {
        return true;
    };
    if !(before.is_empty() || only.kind() == "raise_statement" && before.iter().all(is_log)) {
        return false;
    }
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

fn count_python_mocks(root: Node<'_>, source: &str) -> usize {
    let mut count = 0;
    preorder(root, |node, _| {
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
        Visit::Descend
    });
    count
}
