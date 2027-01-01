use super::decl::{JsDeclaration, JsFile, js_declaration};
use super::per_file::{Last, of_file, placed_words};
use super::{extract_requirement_ids, make_finding, node_text};
use crate::dataflow::assertion::{self, Family};
use crate::dataflow::helpers::{FileHelpers, js_callee, js_callee_asserts, without_types};
use crate::model::{FileAnalysis, Finding, FindingKind, Severity, TestCase, TestKind};
use crate::walk::{Visit, preorder, preorder_with};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use tree_sitter::Node;

/// What a file's tests can assert through.
struct Ctx<'t> {
    helpers: FileHelpers,
    /// Parent and sibling links of the file's tree, built once.
    links: crate::walk::Links<'t>,
    /// Declaration roots the file binds itself, at the top level or around
    /// a call: calls to them are not tests.
    js: JsFile,
    /// Whether an `expect` of the file may wait for an async function: Bun's
    /// does, and of the project's own it is not known.
    may_wait: bool,
    /// The variables of a test, for what a promise is said of.
    variables: std::cell::RefCell<super::js_promises::Variables<'t>>,
}

pub fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    package: Option<&FileHelpers>,
    out: &mut FileAnalysis,
) {
    let mut helpers = crate::dataflow::helpers::js_file_helpers(root, source);
    let own = std::mem::take(&mut helpers.coroutines);
    let mut helpers = helpers.with_package(package);
    helpers.coroutines = super::js_promises::certain(own, &helpers.coroutines, source);
    analyze_with(root, source, file, is_test_file, helpers, out);
}

/// The syntax rules over `root` with the file's helpers already built.
pub(crate) fn analyze_with(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    helpers: FileHelpers,
    out: &mut FileAnalysis,
) {
    let ctx = Ctx {
        helpers,
        links: crate::walk::Links::new(root),
        js: JsFile::new(root, source),
        may_wait: super::setup::current().bun || own_expect(root, source),
        variables: Default::default(),
    };
    let first = out.tests.len();
    let mut state = Focus {
        // The markers and rows of TypeScript are those of JavaScript.
        tags: super::tags::Tags::new(crate::language::Language::JavaScript, root, source),
        ..Focus::default()
    };
    preorder_with(root, Scope::default(), |node, scope| {
        walk(
            node,
            source,
            file,
            is_test_file,
            &ctx,
            *scope,
            &mut state,
            out,
        )
    });
    // What those have to say is known; only their places are asked for.
    let findings = out.findings.len();
    for (f, _) in super::reading::others(root, source, Some) {
        let mut builders = BTreeSet::new();
        collect_request_builders(f, source, &mut builders);
        let (lost, handed) = (&mut Vec::new(), &mut Handed::default());
        count_js_assertions(f, f, source, file, "", &ctx, &builders, lost, handed, out);
    }
    out.findings.truncate(findings);
    // A focused test or suite stops every other test in the file from
    // running: those are skipped for traceability, whatever they assert.
    if state.any {
        for (tc, focused) in out.tests[first..].iter_mut().zip(&state.per_test) {
            if !focused {
                tc.skipped = true;
            }
        }
    }
    super::scope::attach_spans(state.suites, &mut out.tests[first..]);
}

/// The `describe` blocks a node sits in.
#[derive(Clone, Copy, Default)]
struct Scope {
    focused: bool,
    skipped: bool,
    /// In a loop, so what is declared here may be there several times.
    repeated: bool,
}

/// Focus seen so far in the file, and whether each extracted test is in it.
#[derive(Default)]
struct Focus<'s> {
    tags: super::tags::Tags<'s>,
    any: bool,
    per_test: Vec<bool>,
    /// The suites of the file, in document order.
    suites: Vec<super::scope::Span>,
}

/// Reads one node; returns the scope its children are in, or `None` to
/// skip them.
#[allow(clippy::too_many_arguments)]
fn walk<'t>(
    node: Node<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    ctx: &Ctx<'t>,
    scope: Scope,
    focus: &mut Focus<'_>,
    out: &mut FileAnalysis,
) -> Option<Scope> {
    match node.kind() {
        "call_expression" => {
            // `describe.todo("x")` has nothing in it: it is a test that is to
            // be written, like `it.todo("x")`.
            let bare =
                |d: &JsDeclaration<'_>| d.suite && d.kind == TestKind::Todo && d.body.is_none();
            let decl = js_declaration(node, source, &ctx.js);
            if let Some(decl) = decl.filter(|d| is_test_file || !bare(d)) {
                if decl.suite && !bare(&decl) {
                    return Some(suite_scope(node, &decl, scope, focus, source, file, out));
                }
                let mut tc = extract_js_test(node, &decl, scope, source, file, ctx, out)?;
                if scope.repeated && tc.kind == TestKind::Normal {
                    tc.kind = TestKind::Parameterised;
                }
                let focused = scope.focused || decl.kind == TestKind::Focused;
                focus.any |= focused;
                focus.per_test.push(focused);
                out.tests.push(tc);
                return None;
            }
            let loops = node.child_by_field_name("function").is_some_and(|f| {
                f.child_by_field_name("property").is_some_and(|p| {
                    ["forEach", "map", "each", "times"].contains(&node_text(p, source))
                })
            });
            if loops {
                return Some(Scope {
                    repeated: true,
                    ..scope
                });
            }
        }
        "for_statement" | "for_in_statement" | "while_statement" | "do_statement" => {
            return Some(Scope {
                repeated: true,
                ..scope
            });
        }
        "function_declaration" | "method_definition" => {
            if !is_test_file {
                let name = node
                    .child_by_field_name("name")
                    .map(|n| node_text(n, source).to_string())
                    .unwrap_or_else(|| "<anonymous>".to_string());
                if super::common::is_mock_name(&name) {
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
                    && !declares_parameter_properties(node)
                    && !(name == "constructor" && is_closed(node, source))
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
            if !is_test_file
                && (super::is_unwritten_failure(node, source) || is_bare_stub(node, source))
            {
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
    Some(scope)
}

/// Reports a skipped or focused `describe` and returns the scope its body
/// runs in.
fn suite_scope(
    node: Node<'_>,
    decl: &JsDeclaration<'_>,
    scope: Scope,
    focus: &mut Focus<'_>,
    source: &str,
    file: &str,
    out: &mut FileAnalysis,
) -> Scope {
    let callee = &decl.callee;
    focus.suites.push(super::scope::Span {
        start: node.start_position().row + 1,
        end: node.end_position().row + 1,
        names: vec![decl.name.clone()],
        tags: focus.tags.above(node.start_position().row),
    });
    match decl.kind {
        TestKind::Skipped => out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            node,
            callee,
            format!("Test suite skipped via `{callee}`"),
            source,
        )),
        TestKind::Todo => out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            node,
            callee,
            format!(
                "Test suite `{}` is a placeholder (`{callee}`): what is in it does not run, or cannot fail",
                decl.name
            ),
            source,
        )),
        TestKind::Focused => {
            focus.any = true;
            out.findings.push(make_finding(
                FindingKind::FocusedTest,
                Severity::High,
                file,
                node,
                &decl.name,
                format!(
                    "Suite `{}` is focused via `{callee}`: tests outside it do not run",
                    decl.name
                ),
                source,
            ));
        }
        _ => {}
    }
    Scope {
        repeated: scope.repeated,
        focused: scope.focused || decl.kind == TestKind::Focused,
        skipped: scope.skipped || !decl.active(),
    }
}

fn extract_js_test<'t>(
    node: Node<'t>,
    decl: &JsDeclaration<'t>,
    scope: Scope,
    source: &str,
    file: &str,
    ctx: &Ctx<'t>,
    out: &mut FileAnalysis,
) -> Option<TestCase> {
    let callee_text = decl.callee.as_str();
    let test_name = decl.name.clone();
    let skipped = scope.skipped || !decl.active();
    let mut req_ids = extract_requirement_ids(&test_name);
    let links = &ctx.links;

    match decl.kind {
        TestKind::Skipped => out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            node,
            &test_name,
            format!("Test `{test_name}` is skipped via `{callee_text}`"),
            source,
        )),
        TestKind::Todo => out.findings.push(make_finding(
            FindingKind::SkippedTest,
            Severity::High,
            file,
            node,
            &test_name,
            format!("Test `{test_name}` is a placeholder (`{callee_text}`) and never runs"),
            source,
        )),
        TestKind::Focused => out.findings.push(make_finding(
            FindingKind::FocusedTest,
            Severity::High,
            file,
            node,
            &test_name,
            format!(
                "Test `{test_name}` is focused via `{callee_text}`: the other tests in this file do not run"
            ),
            source,
        )),
        TestKind::Normal | TestKind::Parameterised => {}
    }

    let mut assertions = 0;
    // Assertions in a promise nobody waits for.
    let mut lost = Vec::new();
    let mut handed = Handed::default();
    let findings_before = out.findings.len();
    let body = decl
        .body
        .map(|b| resolve_function_reference(b, links.root(), source));
    if let Some(callback) = body.as_ref() {
        // The comments of the test itself are read for every language alike.
        if !(node.start_byte()..node.end_byte()).contains(&callback.start_byte()) {
            // Any number of tests may be given the one function.
            let ids = super::tags::ids_under(*callback, source);
            for id in ids.into_iter().take(super::scope::MAX_TAKEN_OVER) {
                if !req_ids.contains(&id) {
                    req_ids.push(id);
                }
            }
        }
        let mut builders = BTreeSet::new();
        collect_request_builders(*callback, source, &mut builders);
        assertions = count_js_assertions(
            *callback,
            *callback,
            source,
            file,
            &test_name,
            ctx,
            &builders,
            &mut lost,
            &mut handed,
            out,
        );
        if assertions == 0 && decl.table {
            assertions = count_in_rows(
                node,
                *callback,
                source,
                file,
                &test_name,
                ctx,
                &builders,
                &mut lost,
                &mut handed,
                out,
            );
        }
        // The project's own `test(name, f)` may check what `f` returns.
        if assertions == 0
            && decl
                .wrapper
                .as_deref()
                .is_some_and(|w| ctx.helpers.is_asserting_call(w))
        {
            assertions = 1;
        }
        // What a runner's module hands to a test is no callback: to give it on
        // checks nothing.
        if !decl.table && ctx.js.by_module(decl).is_none() {
            assertions += count_completion_handoffs(*callback, links, source);
        }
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

    let checks_nothing =
        assertions == 0 && lost.is_empty() && out.findings.len() == findings_before;
    if checks_nothing && !skipped && ctx.js.may_be_hook(decl) {
        return None;
    }
    // A test whose only checks are unawaited already has CP017, which
    // names the fix; CP003 would report the same gap twice.
    let only_unawaited = out.findings[findings_before..]
        .iter()
        .any(|f| f.kind == FindingKind::UnawaitedAssertion);
    let message = match lost.first() {
        Some((first, why)) if assertions == 0 => Some(format!(
            "Test `{test_name}` has no assertion that can fail it: `{}` (line {}) runs in {why}",
            first.snippet, first.line
        )),
        _ if assertions == 0 && !only_unawaited && handed.dropped.is_some() => Some(format!(
            "Test `{test_name}` has no assertion that can fail it: {}. Return or await the promise without that handler, or let the handler throw",
            handed.dropped.as_deref().unwrap_or("")
        )),
        _ if assertions == 0 && !only_unawaited => Some(format!(
            "Test `{test_name}` has no non-tautological assertions"
        )),
        _ => None,
    };
    if let Some(message) = message.filter(|_| !skipped) {
        out.findings.push(make_finding(
            FindingKind::AssertionlessTest,
            Severity::High,
            file,
            node,
            &test_name,
            message,
            source,
        ));
    }
    if assertions > 0 && handed.unread == assertions && !skipped {
        out.unread_handlers.push(node.start_position().row + 1);
    }
    // The test checks something else: these are the checks it lost.
    if assertions > 0 {
        out.findings.extend(lost.into_iter().map(|(f, _)| f));
    }

    Some(TestCase {
        only_stand_ins: false,
        reported_as: Vec::new(),
        scope: Vec::new(),
        titles: Vec::new(),
        name: test_name,
        file: file.to_string(),
        line: node.start_position().row + 1,
        end_line: node.end_position().row + 1,
        assertions,
        skipped,
        requirement_ids: req_ids,
        kind: decl.kind,
    })
}

/// Places where a test hands its completion callback (mocha's `done`) to
/// the code under test: `router.handle(req, res, done)`, `{ end: done }`,
/// `server.close(done)`. The test then fails if that code reports an error
/// through the callback, or never calls it. Calling `done()` directly, or
/// passing it to a timer, asserts nothing.
fn count_completion_handoffs<'t>(
    callback: Node<'t>,
    links: &crate::walk::Links<'t>,
    source: &str,
) -> usize {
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
            && let Some(call) = links.parent(n)
            && let Some(func) = call.child_by_field_name("function")
        {
            let callee = node_text(func, source).trim();
            let timer = matches!(
                callee,
                "setTimeout" | "setImmediate" | "process.nextTick" | "queueMicrotask"
            );
            // A promise's `finally` gives it no error, and what a `catch`
            // returned is none: `done` then only says the promise settled.
            let settled = callee.ends_with(".finally")
                || (callee.ends_with(".then")
                    && callee.contains(".catch(")
                    && n.named_child_count() == 1);
            // `t.diagnostic.bind(t)` runs nothing.
            let bound = callee.ends_with(".bind");
            if callee != param && !timer && !settled && !bound {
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
fn collect_request_builders(root: Node<'_>, source: &str, out: &mut BTreeSet<String>) {
    preorder(root, |node, _| {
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
        Visit::Descend
    });
}

/// The assertions whose failure a promise hands to a function.
#[derive(Default)]
struct Handed {
    /// How many go to one that is not known.
    unread: usize,
    /// What is said of the first that goes to one that drops it.
    dropped: Option<String>,
}

/// Why an assertion cannot fail its test, as the findings say it.
const DROPPED: &str = "a promise that is neither awaited, returned nor passed on";
const SETTLED: &str = "`Promise.allSettled`, which never rejects, and nothing reads what it gives back (use `Promise.all`)";

/// The assertions in the functions of a table's rows that the test calls by
/// the name of a parameter: `test.each([["full", () => { expect(…) }]])("%s",
/// (_name, run) => run())`. The most that one row has.
#[allow(clippy::too_many_arguments)]
fn count_in_rows<'t>(
    node: Node<'t>,
    callback: Node<'t>,
    source: &str,
    file: &str,
    test_name: &str,
    ctx: &Ctx<'t>,
    builders: &BTreeSet<String>,
    lost: &mut Vec<(Finding, &'static str)>,
    handed: &mut Handed,
    out: &mut FileAnalysis,
) -> usize {
    use super::inert::{is_closure, named};
    let table = super::subtest_bodies::each_table(node, source);
    let Some((table, _)) = table.filter(|(_, to)| to.id() == callback.id()) else {
        return 0;
    };
    let all = callback.child_by_field_name("parameters").map(named);
    let names = all.unwrap_or_default().into_iter().map(|p| {
        let name = p.child_by_field_name("pattern").unwrap_or(p);
        (name.kind() == "identifier").then(|| node_text(name, source))
    });
    let names: Vec<Option<&str>> = names.collect();
    let inert = super::inert::Inert::of(callback, source, Family::JavaScript, &ctx.helpers);
    let mut called = BTreeSet::new();
    preorder(callback, |n, _| {
        let f = (n.kind() == "call_expression")
            .then(|| n.child_by_field_name("function"))
            .flatten()
            .filter(|f| f.kind() == "identifier");
        let of = f.and_then(|f| {
            let name = Some(node_text(f, source));
            names.iter().position(|n| *n == name)
        });
        called.extend(of.filter(|_| inert.credit(n, 1) > 0));
        Visit::Descend
    });
    if called.is_empty() {
        return 0;
    }
    let mut most = 0;
    for row in named(table).into_iter().filter(|r| r.kind() == "array") {
        let parts = named(row);
        let mut count = 0;
        for part in called.iter().filter_map(|i| parts.get(*i)) {
            if is_closure(*part, source) {
                count += count_js_assertions(
                    *part, *part, source, file, test_name, ctx, builders, lost, handed, out,
                );
            } else if part.kind() == "identifier" {
                let name = node_text(*part, source);
                count += usize::from(ctx.helpers.is_asserting_call(name));
            }
        }
        most = most.max(count);
    }
    most
}

#[allow(clippy::too_many_arguments)]
fn count_js_assertions<'t>(
    node: Node<'t>,
    callback: Node<'t>,
    source: &str,
    file: &str,
    test_name: &str,
    ctx: &Ctx<'t>,
    builders: &BTreeSet<String>,
    lost: &mut Vec<(Finding, &'static str)>,
    handed: &mut Handed,
    out: &mut FileAnalysis,
) -> usize {
    let mut count = 0;
    // Where the last `Promise.allSettled(…)` that was met ends.
    let mut settled = 0;
    let inert = super::inert::Inert::of(callback, source, Family::JavaScript, &ctx.helpers);
    preorder(node, |n, _| {
        if inert.ends_dropped(n, source) {
            return Visit::Descend;
        }
        let (here, inside) =
            js_assertions_at(n, callback, source, file, test_name, ctx, builders, out);
        let credited = inert.credit(n, here);
        count += credited;
        if credited > 0 && inert.is_unread(n) {
            handed.unread += credited;
        }
        if here > credited
            && handed.dropped.is_none()
            && let Some((from, to)) = inert.dropped_by(n)
        {
            handed.dropped = Some(format!(
                "`{}` (line {}) fails inside a promise, and `{}` drops what it is given",
                super::clip_chars(node_text(n, source), 120),
                n.start_position().row + 1,
                super::clip_chars(source.get(from..to).unwrap_or(""), 60),
            ));
        }
        if super::chains::settles(n, source) {
            settled = settled.max(n.end_byte());
        }
        if here > credited && super::decl::encloses(&ctx.helpers.lost, n, false) {
            let why = if n.start_byte() < settled {
                SETTLED
            } else {
                DROPPED
            };
            let finding = make_finding(
                FindingKind::UnawaitedAssertion,
                Severity::Medium,
                file,
                n,
                test_name,
                format!(
                    "Assertion `{}` in `{test_name}` runs in {why}, so its failure does not reach the test",
                    super::clip_chars(node_text(n, source), 120)
                ),
                source,
            );
            lost.push((finding, why));
        }
        if inside { Visit::Descend } else { Visit::Skip }
    });
    count
}

/// `t.throws` for `t['throws']`, of a name.
fn literal_member(func: Node<'_>, source: &str) -> Option<String> {
    let on = func.child_by_field_name("object")?;
    let key = func.child_by_field_name("index")?;
    let name = node_text(key, source).trim_matches(['"', '\'']);
    let is_name = name.chars().all(|c| c.is_alphanumeric() || c == '_');
    (on.kind() == "identifier" && key.kind() == "string" && is_name && name.len() < 40)
        .then(|| format!("{}.{name}", node_text(on, source)))
}

/// Whether the function `f` is what `t.test("refund", f)` runs.
fn is_body_of_subtest<'t>(f: Node<'t>, links: &crate::walk::Links<'t>, source: &str) -> bool {
    let Some(args) = links.parent(f).filter(|a| a.kind() == "arguments") else {
        return false;
    };
    let last = args.named_child(args.named_child_count().saturating_sub(1));
    last.is_some_and(|l| l.id() == f.id())
        && links
            .parent(args)
            .and_then(|call| call.child_by_field_name("function"))
            .and_then(|callee| callee.child_by_field_name("property"))
            .is_some_and(|name| node_text(name, source) == "test")
}

/// The assertions `node` itself makes, reporting a tautological or
/// unawaited one, and whether its children may hold more (an assertion is
/// not searched for nested ones).
#[allow(clippy::too_many_arguments)]
fn js_assertions_at<'t>(
    node: Node<'t>,
    callback: Node<'t>,
    source: &str,
    file: &str,
    test_name: &str,
    ctx: &Ctx<'t>,
    builders: &BTreeSet<String>,
    out: &mut FileAnalysis,
) -> (usize, bool) {
    let mut count = 0;

    if ctx.helpers.runs_check(node) {
        return (1, false);
    }
    if node.kind() == "call_expression"
        && let Some(func) = js_callee(node)
    {
        // `t['throws'](…)` is `t.throws(…)`.
        let by_text = (func.kind() == "subscript_expression")
            .then(|| literal_member(func, source))
            .flatten();
        let raw_fn_text = match &by_text {
            Some(name) => name.as_str(),
            None => &*without_types(node_text(func, source)),
        };
        // `await same<number>(a, b)`: the call is what is awaited.
        let awaited = (node_text(node, source).strip_prefix("await"))
            .is_some_and(|rest| rest.starts_with(char::is_whitespace));
        if (raw_fn_text.starts_with("assert") || raw_fn_text.starts_with("expect"))
            && ctx.helpers.emptied(node)
        {
            return (0, true);
        }
        // `equal(a, b)` destructured from `node:assert` reads as
        // `assert.equal(a, b)`.
        let fn_text_owned =
            crate::dataflow::helpers::js_dealias(&ctx.helpers.js_names.aliases, raw_fn_text);
        let whole = match &by_text {
            Some(name) => format!("{name}{}", &source[func.end_byte()..node.end_byte()]),
            None => node_text(node, source).to_string(),
        };
        let full_owned =
            crate::dataflow::helpers::js_dealias(&ctx.helpers.js_names.aliases, &whole);
        // `expect.soft(x).toBe(y)` checks what `expect(x).toBe(y)` does.
        let plain = |t: String| match t.strip_prefix("expect.soft(") {
            Some(rest) => format!("expect({rest}"),
            None => t,
        };
        let (fn_text_owned, full_owned) = (
            plain(fn_text_owned.to_string()),
            plain(full_owned.to_string()),
        );
        let fn_text: &str = &fn_text_owned;
        let is_expect_chain = fn_text.starts_with("expect(");
        let is_builder_expect = fn_text
            .strip_suffix(".expect")
            .is_some_and(|recv| builders.contains(recv));
        // A helper from this file or its test directory that asserts. Only
        // a plain or `this.`-qualified name, or a module-qualified one
        // (`utils.shouldHaveBody`): a method of some other object is not.
        let is_helper_call = matches!(func.kind(), "identifier" | "member_expression")
            && ctx.helpers.asserts_at(raw_fn_text, node);
        // Vitest's type tests (`add.test-d.ts`): the compiler checks these,
        // and at run time they do nothing.
        let is_type_check = (file.contains(".test-d.") || file.contains(".spec-d."))
            && (fn_text.starts_with("expectTypeOf(") || fn_text == "assertType");
        let is_assert_call = js_callee_asserts(fn_text)
            || ctx.helpers.js_names.checks(node)
            || is_builder_expect
            || is_helper_call
            || is_type_check;

        if let Some((subject, value)) =
            super::hollow::misplaced(node, fn_text, source, Family::JavaScript, &ctx.helpers)
        {
            out.findings.push(make_finding(
                FindingKind::TautologicalAssertion,
                Severity::High,
                file,
                node,
                test_name,
                format!(
                    "`{}` in `{test_name}` only checks whether `{subject}` is truthy: `{value}` is its message, not the value to compare with",
                    super::clip_chars(node_text(node, source).trim(), 120)
                ),
                source,
            ));
            return (count, false);
        }

        // fast-check fails a property whose function returns `false`.
        if raw_fn_text == "fc.assert" && returns_a_check(node, source) {
            return (1, true);
        }

        if !ctx.may_wait && never_throws(node, func, fn_text, &ctx.helpers.coroutines, source) {
            out.findings.push(make_finding(
                FindingKind::TautologicalAssertion,
                Severity::High,
                file,
                node,
                test_name,
                format!(
                    "`{}` in `{test_name}` can never fail: an async function throws nothing, it gives a promise that is rejected. Await the call itself, or write `await expect(…).resolves` with the promise",
                    super::clip_chars(node_text(node, source).trim(), 120)
                ),
                source,
            ));
            return (count, false);
        }

        if is_expect_chain || is_assert_call {
            let mut variables = ctx.variables.borrow_mut();
            let asked = (node, fn_text);
            if variables.says_nothing(callback, asked, &ctx.helpers.coroutines, source) {
                out.findings
                    .push(of_a_promise(node, source, file, test_name));
                return (count, false);
            }
        }

        if is_expect_chain {
            let full: &str = &full_owned;
            let dropped = !awaited
                && is_dropped(node, &ctx.links)
                && fn_text.contains("eventually")
                && !fn_text.ends_with(".notify");
            if dropped
                || (settles_later(fn_text)
                    && !awaited
                    && !is_awaited_or_returned(node, callback, &ctx.links)
                    && !is_awaited_by_name(node, callback, &ctx.links, source))
            {
                // Jest/Vitest check `.resolves`/`.rejects` only when the
                // test waits for them; otherwise the test ends first.
                out.findings.push(make_finding(
                    FindingKind::UnawaitedAssertion,
                    Severity::Medium,
                    file,
                    node,
                    test_name,
                    format!(
                        "Assertion `{}` in `{test_name}` is neither awaited nor returned, so the test ends before it is checked",
                        super::clip_chars(full, 120)
                    ),
                    source,
                ));
                return (count, false);
            }
            if assertion::is_tautological(Family::JavaScript, full) {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    test_name,
                    format!(
                        "Tautological assertion `{}` in `{test_name}`",
                        node_text(node, source)
                    ),
                    source,
                ));
            } else {
                count += 1;
            }
            return (count, false);
        } else if is_assert_call {
            let full: &str = &full_owned;
            // Node's `assert.rejects(p)` gives a promise as well.
            if matches!(fn_text, "assert.rejects" | "assert.doesNotReject")
                && !awaited
                && is_dropped(node, &ctx.links)
            {
                out.findings.push(make_finding(
                    FindingKind::UnawaitedAssertion,
                    Severity::Medium,
                    file,
                    node,
                    test_name,
                    format!(
                        "Assertion `{}` in `{test_name}` is neither awaited nor returned, so the test ends before it is checked",
                        super::clip_chars(full, 120)
                    ),
                    source,
                ));
                return (count, false);
            }
            let literal = asserts_literal_true(node, fn_text);
            if literal && says_that_none_failed(node, callback, source, &ctx.links) {
                return (count, false);
            }
            if literal || (!is_helper_call && assertion::is_tautological(Family::JavaScript, full))
            {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    test_name,
                    format!(
                        "Tautological assertion `{}` in `{test_name}`",
                        node_text(node, source)
                    ),
                    source,
                ));
            } else {
                count += 1;
            }
            return (count, false);
        }
    }

    // `if (got !== want) throw new Error(...)`: a test that fails
    // explicitly when its check does not hold. A throw outside any branch
    // always fails and checks nothing.
    if node.kind() == "throw_statement" {
        let mut cur = ctx.links.parent(node);
        let mut branched = false;
        while let Some(p) = cur {
            if p.id() == callback.id() {
                if branched {
                    return (count + 1, false);
                }
                break;
            }
            // A throw inside a nested function (a mock's implementation, a
            // callback) fails only that function's caller, if it runs, even
            // when it is inside a branch of that function.
            if matches!(
                p.kind(),
                "function_expression"
                    | "function"
                    | "arrow_function"
                    | "function_declaration"
                    | "generator_function"
                    | "generator_function_declaration"
                    | "method_definition"
                    | "class_body"
            ) {
                // That of `t.test("refund", () => { … })` fails the test.
                if branched && is_body_of_subtest(p, &ctx.links, source) {
                    return (count + 1, false);
                }
                break;
            }
            // `if (!isAllowed("root")) throw …`: a promise is there. With an
            // `else` that is what checks.
            if p.kind() == "if_statement"
                && p.child_by_field_name("alternative").is_none()
                && let Some(c) = p
                    .child_by_field_name("condition")
                    .map(super::rejected::bare)
                && c.kind() == "unary_expression"
                && node_text(c, source).starts_with('!')
                && let Some(of) = c.child_by_field_name("argument")
                && (ctx.variables.borrow_mut()).gives(callback, of, &ctx.helpers.coroutines, source)
            {
                out.findings.push(of_a_promise(p, source, file, test_name));
                return (count, false);
            }
            if matches!(p.kind(), "if_statement" | "else_clause" | "switch_case") {
                branched = true;
            }
            cur = ctx.links.parent(p);
        }
    }

    // Chai property assertions: `expect(x).to.be.true;` is a statement
    // with no call at its end.
    if node.kind() == "expression_statement"
        && let Some(expr) = node.named_child(0)
        && expr.kind() == "member_expression"
    {
        let text = node_text(expr, source).trim();
        let last = text.rsplit('.').next().unwrap_or("");
        // `expect(x).to.be.true`, or should-style `x.should.be.true`.
        let should = crate::dataflow::assertion::js_should_split(text).is_some();
        if (text.starts_with("expect(") || should)
            && matches!(
                last,
                "true" | "false" | "ok" | "null" | "undefined" | "exist" | "empty" | "NaN"
                    // sinon-chai.
                    | "called" | "calledOnce" | "calledTwice" | "calledThrice"
            )
        {
            let mut variables = ctx.variables.borrow_mut();
            let asked = (expr, text);
            if variables.says_nothing(callback, asked, &ctx.helpers.coroutines, source) {
                out.findings
                    .push(of_a_promise(node, source, file, test_name));
            } else if assertion::is_tautological(Family::JavaScript, text) {
                out.findings.push(make_finding(
                    FindingKind::TautologicalAssertion,
                    Severity::High,
                    file,
                    node,
                    test_name,
                    format!("Tautological assertion `{text}` in `{test_name}`"),
                    source,
                ));
            } else {
                count += 1;
            }
            return (count, false);
        }
    }

    (count, true)
}

/// `throw new NotImplementedError()` as all that a function does. That of a
/// class may be left to those that extend it, in whatever file.
fn is_bare_stub(throw: Node<'_>, source: &str) -> bool {
    let thrown = node_text(throw, source).trim_start_matches("throw").trim();
    let thrown = thrown.trim_end_matches(';').strip_suffix("()");
    let class = thrown.and_then(|t| t.strip_prefix("new "));
    let class = class.and_then(|c| c.rsplit('.').next()).map(str::trim);
    matches!(
        class,
        Some("NotImplementedError" | "NotImplementedException")
    ) && super::does_only(throw).is_some_and(|f| f.kind() != "method_definition")
}

/// What is said of an assertion that holds for a promise whatever it gives.
fn of_a_promise(n: Node<'_>, source: &str, file: &str, test_name: &str) -> Finding {
    make_finding(
        FindingKind::TautologicalAssertion,
        Severity::High,
        file,
        n,
        test_name,
        format!(
            "`{}` in `{test_name}` holds whatever the async function gives: without `await` its call is a promise, which is always truthy and equal to no plain value. Await the call",
            super::clip_chars(node_text(n, source).trim(), 120)
        ),
        source,
    )
}

/// `it("x", checkAdd)`: the body of a function the file declares at the
/// top level under that name, or the identifier itself when there is none.
fn resolve_function_reference<'a>(body: Node<'a>, root: Node<'a>, source: &str) -> Node<'a> {
    if body.kind() != "identifier" {
        return body;
    }
    let name = node_text(body, source).trim();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        let item = if item.kind() == "export_statement" {
            item.child_by_field_name("declaration").unwrap_or(item)
        } else {
            item
        };
        match item.kind() {
            "function_declaration" | "generator_function_declaration"
                if item
                    .child_by_field_name("name")
                    .is_some_and(|n| node_text(n, source).trim() == name) =>
            {
                return item;
            }
            "lexical_declaration" | "variable_declaration" => {
                let mut w2 = item.walk();
                for d in item.named_children(&mut w2) {
                    if d.kind() == "variable_declarator"
                        && d.child_by_field_name("name")
                            .is_some_and(|n| node_text(n, source).trim() == name)
                        && let Some(v) = d.child_by_field_name("value")
                        && matches!(
                            v.kind(),
                            "arrow_function" | "function_expression" | "function"
                        )
                    {
                        return v;
                    }
                    // AVA's `const same = test.macro((t, a, b) => { … })`.
                    if d.child_by_field_name("name")
                        .is_some_and(|n| node_text(n, source).trim() == name)
                        && let Some(run) = d
                            .child_by_field_name("value")
                            .and_then(|v| macro_function(v, source))
                    {
                        return run;
                    }
                }
            }
            _ => {}
        }
    }
    body
}

/// What `test.macro(…)` is given to run: a function, or the `exec` of an
/// object.
fn macro_function<'t>(made: Node<'t>, source: &str) -> Option<Node<'t>> {
    let called = made.child_by_field_name("function")?;
    if made.kind() != "call_expression" || node_text(called, source) != "test.macro" {
        return None;
    }
    let given = made.child_by_field_name("arguments")?.named_child(0)?;
    if given.kind() != "object" {
        return matches!(given.kind(), "arrow_function" | "function_expression").then_some(given);
    }
    let mut w = given.walk();
    given.named_children(&mut w).find_map(|p| {
        let named = |field: &str| {
            p.child_by_field_name(field)
                .is_some_and(|k| node_text(k, source) == "exec")
        };
        match p.kind() {
            "method_definition" if named("name") => Some(p),
            "pair" if named("key") => p.child_by_field_name("value"),
            _ => None,
        }
    })
}

/// What the statements of a block await by name, and where each begins.
#[derive(Default)]
struct Awaited {
    names: HashMap<String, Vec<usize>>,
    /// Those that return, and those that may: `if (x) return;`.
    ends: Vec<usize>,
    may_end: Vec<usize>,
    /// Where the test gives a name something: `p = …`.
    given: HashMap<String, Vec<usize>>,
}

impl Awaited {
    fn read(block: Node<'_>, callback: Node<'_>, source: &str) -> Self {
        let mut out = Self::default();
        let whole = node_text(callback, source);
        for (at, name) in placed_words(whole) {
            let sets = whole[at + name.len()..].trim_start().strip_prefix('=');
            if sets.is_some_and(|rest| !rest.starts_with(['=', '>'])) && !whole[..at].ends_with('.')
            {
                let of = out.given.entry(name.to_string()).or_default();
                of.push(callback.start_byte() + at);
            }
        }
        let text = |n: Node<'_>| node_text(n, source);
        let mut w = block.walk();
        for s in block.named_children(&mut w) {
            let value = match s.kind() {
                "return_statement" => {
                    out.ends.push(s.start_byte());
                    s.named_child(0)
                }
                "expression_statement" => s
                    .named_child(0)
                    .filter(|a| a.kind() == "await_expression")
                    .and_then(|a| a.named_child(0)),
                _ => None,
            };
            if s.kind() != "return_statement"
                && text(s).contains("return")
                && placed_words(text(s)).any(|(_, w)| w == "return")
            {
                out.may_end.push(s.start_byte());
            }
            let Some(value) = value else { continue };
            let all = value
                .child_by_field_name("function")
                .is_some_and(|f| text(f) == "Promise.all");
            let list = value
                .child_by_field_name("arguments")
                .filter(|_| all)
                .and_then(|a| a.named_child(0))
                .filter(|a| a.kind() == "array");
            let mut w = list.unwrap_or(value).walk();
            let names: Vec<Node<'_>> = match list {
                Some(list) => list.named_children(&mut w).collect(),
                None => vec![value],
            };
            for n in names.into_iter().filter(|n| n.kind() == "identifier") {
                let of = out.names.entry(text(n).to_string()).or_default();
                of.push(s.start_byte());
            }
        }
        out
    }
}

/// `const p = expect(load()).resolves.toBe(3); await p;`: whether the test
/// itself waits for the variable that holds the assertion `node`, or returns
/// it, by itself or in `Promise.all([p, q])`.
fn is_awaited_by_name<'t>(
    node: Node<'t>,
    callback: Node<'t>,
    links: &crate::walk::Links<'t>,
    source: &str,
) -> bool {
    let Some(name) = links
        .parent(node)
        .filter(|d| d.kind() == "variable_declarator")
        .and_then(|d| d.child_by_field_name("name"))
        .filter(|n| n.kind() == "identifier")
    else {
        return false;
    };
    let text = node_text(name, source);
    let own = |n: Node<'t>| {
        let mut at = links.parent(n);
        while let Some(p) = at {
            if p.id() == callback.id() {
                return true;
            }
            if p.kind().contains("function") || p.kind() == "method_definition" {
                return false;
            }
            at = links.parent(p);
        }
        false
    };
    // In the same function as the `await`, so that this is surely reached
    // where the assertion is: not under a condition.
    if !own(node) {
        return false;
    }
    let Some(block) = links
        .parent(node)
        .and_then(|d| links.parent(links.parent(d)?))
    else {
        return false;
    };
    type Blocks = RefCell<HashMap<(usize, usize), Rc<Awaited>>>;
    thread_local!(static LAST: Last<Blocks> = const { RefCell::new(None) });
    let known = LAST.with(|last| of_file(last, source, |_| RefCell::default()));
    let read = || Rc::new(Awaited::read(block, callback, source));
    let at = (callback.start_byte(), block.start_byte());
    let block = known.borrow_mut().entry(at).or_insert_with(read).clone();
    // `p = other()` would be what is awaited then.
    let given = block.given.get(text).map_or(&[][..], Vec::as_slice);
    if given.iter().any(|at| *at != name.start_byte()) {
        return false;
    }
    let first = |all: &[usize]| {
        let after = all.partition_point(|at| *at <= node.end_byte());
        all.get(after).copied().unwrap_or(usize::MAX)
    };
    // Up to where the test may have ended.
    let at = first(block.names.get(text).map_or(&[][..], Vec::as_slice));
    at != usize::MAX && at < first(&block.may_end) && at <= first(&block.ends)
}

/// `expect(p).resolves.…` and `.rejects.…`: assertions on a promise.
fn settles_later(callee: &str) -> bool {
    let compact: String = callee.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains(").resolves.") || compact.contains(").rejects.")
}

/// Whether what `node` gives is all a statement does.
fn is_dropped<'t>(node: Node<'t>, links: &crate::walk::Links<'t>) -> bool {
    links
        .parent(node)
        .is_some_and(|p| p.kind() == "expression_statement")
}

/// True when the test waits for `node`: it sits under an `await`, is
/// returned, or is the expression body of the test's own arrow function,
/// before the enclosing statement or function ends. An inner arrow's
/// value (`xs.forEach((x) => expect(p).resolves...)`) is dropped.
fn is_awaited_or_returned<'t>(
    node: Node<'t>,
    callback: Node<'t>,
    links: &crate::walk::Links<'t>,
) -> bool {
    let mut child = node;
    let mut cur = links.parent(node);
    while let Some(p) = cur {
        match p.kind() {
            "await_expression" | "return_statement" => return true,
            "arrow_function" => {
                return p.id() == callback.id()
                    && p.child_by_field_name("body")
                        .is_some_and(|b| b.id() == child.id());
            }
            "expression_statement"
            | "lexical_declaration"
            | "variable_declaration"
            | "statement_block"
            | "function_expression"
            | "function_declaration"
            | "function"
            | "method_definition" => return false,
            _ => {}
        }
        child = p;
        cur = links.parent(p);
    }
    false
}

/// Whether the file has its `expect` or `assert` from elsewhere than from a
/// library that is known here.
fn own_expect(root: Node<'_>, source: &str) -> bool {
    const KNOWN: &str = "@jest/globals @playwright/test assert assert/strict chai vitest";
    let named = |n: &str| matches!(n, "expect" | "assert");
    let mut w = root.walk();
    root.named_children(&mut w).any(|item| {
        let from = crate::dataflow::js_names::from_modules(item, source);
        let text = node_text(item, source);
        let mut head = text
            .split(['=', '('])
            .next()
            .unwrap_or("")
            .split(|c: char| !c.is_alphanumeric());
        let makes = matches!(
            item.kind(),
            "function_declaration" | "lexical_declaration" | "variable_declaration"
        );
        makes && from.is_empty() && !text.contains("chai") && head.any(named)
            || from.iter().filter(|of| named(of.local)).any(|of| {
                let spec = of.spec.strip_prefix("node:").unwrap_or(of.spec);
                !KNOWN.split(' ').any(|k| k == spec)
            })
    })
}

/// `expect(async () => …).not.toThrow()`, Chai's `.to.not.throw()` and Node's
/// `assert.doesNotThrow(async () => …)`: nothing waits for the promise. Not
/// `.resolves.not.toThrow()`, which does. The same for `() => load(1)` and
/// `load`, where that is one of `promising`.
fn never_throws(
    call: Node<'_>,
    callee: Node<'_>,
    fn_text: &str,
    promising: &BTreeSet<String>,
    source: &str,
) -> bool {
    let of = if fn_text == "assert.doesNotThrow" {
        call
    } else {
        // What comes after `expect(…)`.
        let words = fn_text.rsplit(')').next().unwrap_or("").split('.');
        let mut words: Vec<&str> = words.map(str::trim).filter(|w| !w.is_empty()).collect();
        let throws = matches!(
            words.pop(),
            Some("toThrow" | "toThrowError" | "throw" | "throws" | "Throw")
        );
        words.retain(|w| !matches!(*w, "to" | "be" | "does"));
        if !fn_text.starts_with("expect(") || !throws || words != ["not"] {
            return false;
        }
        let mut of = callee;
        while let Some(object) = of.child_by_field_name("object") {
            of = object;
        }
        of
    };
    let mut given = of
        .child_by_field_name("arguments")
        .and_then(|a| a.named_child(0));
    while let Some(n) = given.filter(|n| n.kind() == "parenthesized_expression") {
        given = n.named_child(0);
    }
    let known = |n: Node<'_>| n.kind() == "identifier" && promising.contains(node_text(n, source));
    given.is_some_and(|n| {
        let gives = n
            .child_by_field_name("body")
            .filter(|b| b.kind() == "call_expression")
            .and_then(|b| b.child_by_field_name("function"));
        known(n)
            || matches!(n.kind(), "arrow_function" | "function_expression")
                && (n.child(0).is_some_and(|c| c.kind() == "async") || gives.is_some_and(known))
    })
}

/// `assert(true)`, `assert.ok(true, "msg")`, `assert.isTrue(true)`: the
/// literal `true` as the checked value, read on the syntax tree so
/// `assert(true === isValid(x))` is a real check.
/// Whether the function of `fc.assert(fc.property(…, f))` returns a value
/// that is no literal, so that the property can fail.
fn returns_a_check(call: Node<'_>, source: &str) -> bool {
    fn argument<'t>(n: Node<'t>, last: bool) -> Option<Node<'t>> {
        let args = n.child_by_field_name("arguments")?;
        let mut w = args.walk();
        let mut named = args.named_children(&mut w).filter(|c| !c.is_extra());
        if last { named.last() } else { named.next() }
    }
    let mut property = argument(call, false);
    // `fc.property(…).beforeEach(…)`.
    while let Some(f) = property
        .filter(|p| p.kind() == "call_expression")
        .and_then(|p| p.child_by_field_name("function"))
        .filter(|f| {
            f.child_by_field_name("property")
                .is_some_and(|m| matches!(node_text(m, source), "beforeEach" | "afterEach"))
        })
    {
        property = f.child_by_field_name("object");
    }
    // A property or a predicate under a name: what it says is not read.
    if property.is_some_and(|p| p.kind() == "identifier") {
        return true;
    }
    let Some(property) = property.filter(|p| {
        p.kind() == "call_expression"
            && p.child_by_field_name("function").is_some_and(|f| {
                matches!(
                    node_text(f, source).trim(),
                    "fc.property" | "fc.asyncProperty"
                )
            })
    }) else {
        return false;
    };
    let predicate = argument(property, true);
    if predicate.is_some_and(|p| p.kind() == "identifier") {
        return true;
    }
    let Some(body) = predicate
        .filter(|f| matches!(f.kind(), "arrow_function" | "function_expression"))
        .and_then(|f| f.child_by_field_name("body"))
    else {
        return false;
    };
    let checks = |value: Node<'_>| !matches!(value.kind(), "true" | "false" | "undefined" | "null");
    if body.kind() != "statement_block" {
        return checks(body);
    }
    let mut found = false;
    preorder(body, |n, _| {
        if matches!(
            n.kind(),
            "arrow_function" | "function_expression" | "function_declaration"
        ) {
            return Visit::Skip;
        }
        found |= n.kind() == "return_statement" && n.named_child(0).is_some_and(checks);
        Visit::Descend
    });
    found
}

/// Whether `call` is the `t.ok(true)` of `if (passed) { t.ok(true) }` in a test
/// that calls `t.fail` as well: that one is the check.
fn says_that_none_failed<'t>(
    call: Node<'t>,
    callback: Node<'t>,
    source: &str,
    links: &crate::walk::Links<'t>,
) -> bool {
    let mut above = links.ancestors(call).take(3);
    if !above.any(|n| n.kind() == "if_statement") {
        return false;
    }
    let text = |n: Node<'_>| node_text(n, source);
    let member = |call: Node<'t>| {
        let f = call.child_by_field_name("function")?;
        let of = f.child_by_field_name("object")?;
        Some((text(of), text(f.child_by_field_name("property")?)))
    };
    let Some((handle, _)) = member(call) else {
        return false;
    };
    let mut fails = false;
    preorder(callback, |n, _| {
        fails |= member(n) == Some((handle, "fail"));
        if fails { Visit::Stop } else { Visit::Descend }
    });
    fails
}

fn asserts_literal_true(call: Node<'_>, callee: &str) -> bool {
    let last = callee.rsplit('.').next().unwrap_or(callee).trim();
    if !matches!(last, "assert" | "ok" | "isTrue") {
        return false;
    }
    call.child_by_field_name("arguments")
        .and_then(|a| {
            let mut w = a.walk();
            a.named_children(&mut w).next()
        })
        .is_some_and(|first| first.kind() == "true")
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

/// The mocks that a test sets up. Not `jest.fn()` that is told nothing, or
/// only to give back what it is called on: such a one takes the place of no
/// answer, and takes down how the code calls what it is given (`res` and
/// `next` of a middleware).
fn count_js_mock_calls(root: Node<'_>, source: &str) -> usize {
    let mut count = 0;
    // Up to where the text of a callee is known to name none of these: a
    // long chain is not searched again at each link.
    let mut none_until = 0;
    preorder(root, |node, _| {
        if node.kind() == "call_expression"
            && let Some(func) = node.child_by_field_name("function")
        {
            let txt = node_text(func, source);
            let named = func.end_byte() > none_until
                && ["jest.mock", "vi.mock", "jest.fn", "vi.fn", "sinon.stub"]
                    .iter()
                    .any(|m| txt.contains(m));
            if !named {
                none_until = none_until.max(func.end_byte());
            }
            if named
                || txt.ends_with(".mockReturnValue")
                || txt.ends_with(".mockResolvedValue")
                || txt.ends_with(".mockImplementation")
            {
                // Count a chained setup like `jest.fn().mockReturnValue(5)` once.
                count += usize::from(!only_records(node, source));
                return Visit::Skip;
            }
        }
        Visit::Descend
    });
    count
}

/// Whether `call` makes a mock with no answer of its own: `jest.fn()`,
/// `vi.fn().mockReturnThis()`.
fn only_records(call: Node<'_>, source: &str) -> bool {
    let mut n = call;
    while let Some(f) = n.child_by_field_name("function") {
        let given = n
            .child_by_field_name("arguments")
            .map_or(1, |a| a.named_child_count());
        let text = super::inert::short(f, source).unwrap_or("");
        if matches!(text, "jest.fn" | "vi.fn" | "sinon.stub") {
            return given == 0;
        }
        let (Some(of), Some(does)) = (
            f.child_by_field_name("object"),
            f.child_by_field_name("property"),
        ) else {
            break;
        };
        if !matches!(
            node_text(does, source),
            "mockReturnThis" | "returnsThis" | "mockName"
        ) {
            break;
        }
        n = of;
    }
    false
}

/// `private constructor() {}`: written to keep others from making one, and
/// whole without a body.
fn is_closed(func: tree_sitter::Node, source: &str) -> bool {
    let mut w = func.walk();
    func.children(&mut w).any(|m| {
        m.kind() == "accessibility_modifier"
            && matches!(node_text(m, source), "private" | "protected")
    })
}

/// A TypeScript constructor whose parameters carry `private`, `public`,
/// `protected` or `readonly` assigns them to fields: an empty body there is
/// not a placeholder.
fn declares_parameter_properties(func: tree_sitter::Node) -> bool {
    let Some(params) = func.child_by_field_name("parameters") else {
        return false;
    };
    let mut cursor = params.walk();
    params.named_children(&mut cursor).any(|p| {
        let mut c = p.walk();
        p.children(&mut c)
            .any(|m| matches!(m.kind(), "accessibility_modifier" | "readonly"))
    })
}
