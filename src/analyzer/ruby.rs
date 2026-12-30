//! Ruby: RSpec examples, Minitest methods and `test "…" do` blocks, and
//! the production rules (placeholders, swallowed exceptions, mocks).

use super::common::{self, Assertion, FoundTest};
use super::{make_finding, node_text};
use crate::dataflow::assertion::Family;
use crate::dataflow::helpers::FileHelpers;
use crate::model::{FileAnalysis, FindingKind, Severity, TestKind};
use tree_sitter::Node;

pub fn analyze(
    root: Node<'_>,
    source: &str,
    file: &str,
    is_test_file: bool,
    package: Option<&FileHelpers>,
    out: &mut FileAnalysis,
) {
    let h = &file_helpers(root, source).with_package(package);
    let tests = analyze_with(root, source, file, is_test_file, h, out);
    crate::dataflow::analyze_ruby_tests(root, source, file, h, &tests, out);
}

/// The syntax rules over `root` with the file's helpers already built;
/// returns the tests for the data-flow pass.
pub(crate) fn analyze_with<'t>(
    root: Node<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    h: &FileHelpers,
    out: &mut FileAnalysis,
) -> Vec<crate::dataflow::DfTest<'t>> {
    let mut tests = Vec::new();
    // What the production rules read in each method.
    let hits = if is_test_file {
        Default::default()
    } else {
        common::subtree_hits(
            root,
            |n| matches!(n.kind(), "method" | "singleton_method").then_some(n),
            |n| production_candidate(n, source),
        )
    };
    crate::walk::preorder_with(root, Scope::default(), |node, scope| {
        walk(
            node,
            &hits,
            source,
            file,
            is_test_file,
            *scope,
            h,
            out,
            &mut tests,
        )
    });
    tests
}

#[derive(Clone, Copy, Default)]
struct Scope {
    skipped: bool,
    focused: bool,
    /// Inside a Minitest / Test::Unit / ActiveSupport test class.
    test_class: bool,
    /// A `before`/`around` hook of an enclosing group asserts (mock
    /// expectations set up for every example).
    hook_asserts: bool,
}

/// The method a call invokes and its receiver: `expect(x).to` →
/// (`to`, `expect(x)`).
pub(crate) fn call_parts<'t, 's>(
    n: Node<'t>,
    source: &'s str,
) -> Option<(&'s str, Option<Node<'t>>)> {
    if n.kind() != "call" {
        return None;
    }
    let m = n.child_by_field_name("method")?;
    Some((
        node_text(m, source).trim(),
        n.child_by_field_name("receiver"),
    ))
}

pub(crate) fn written_callee(n: Node<'_>, source: &str) -> Option<String> {
    let (m, recv) = call_parts(n, source)?;
    Some(match recv {
        Some(r) => format!(
            "{}.{m}",
            crate::dataflow::helpers::receiver_as_written(node_text(r, source))
        ),
        None => m.to_string(),
    })
}

/// `expect(x).to …`, `is_expected.to …`, `x.should …`, Minitest
/// `assert_*`/`refute_*`/`flunk`, minitest/spec `_(x).must_*`.
pub(crate) fn assertion_at(n: Node<'_>, source: &str) -> Assertion {
    let Some((m, recv)) = call_parts(n, source) else {
        return Assertion::No;
    };
    if m.starts_with("assert")
        || m.starts_with("refute")
        || m == "flunk"
        || m.starts_with("must_")
        || m.starts_with("wont_")
        || m == "should"
        || m == "should_not"
        // RSpec's old syntax and mocha set expectations checked at teardown.
        || m == "should_receive"
        || m == "should_not_receive"
        // RuboCop's, for the tests of a cop.
        || matches!(
            m,
            "expect_offense" | "expect_no_offenses" | "expect_correction" | "expect_no_corrections"
        )
        || (recv.is_some() && matches!(m, "expects" | "verify"))
    {
        return Assertion::Yes;
    }
    if matches!(m, "to" | "not_to" | "to_not")
        && let Some(r) = recv
    {
        let root = match r.kind() {
            "call" => call_parts(r, source).map(|(rm, _)| rm),
            "identifier" => Some(node_text(r, source).trim()),
            _ => None,
        };
        if root.is_some_and(|rm| {
            matches!(
                rm,
                "expect"
                    | "is_expected"
                    | "expect_any_instance_of"
                    | "are_expected"
                    // rspec-wait
                    | "wait_for"
            )
        }) || is_wait(r, source)
        {
            return Assertion::Yes;
        }
    }
    Assertion::No
}

/// rspec-wait's `wait(3).for { … }`.
fn is_wait(n: Node<'_>, source: &str) -> bool {
    let waits = |r| call_parts(r, source).is_some_and(|(m, on)| m == "wait" && on.is_none());
    call_parts(n, source).is_some_and(|(m, on)| m == "for" && on.is_some_and(waits))
}

fn string_arg(call: Node<'_>, source: &str) -> Option<String> {
    let args = call.child_by_field_name("arguments")?;
    let first = args.named_child(0)?;
    Some(
        node_text(first, source)
            .trim()
            .trim_matches(['"', '\''])
            .to_string(),
    )
}

/// What `describe Calculator, "#add" do` is reported as, `None` when the
/// call opens no group.
pub(super) fn group_description(call: Node<'_>, source: &str) -> Option<String> {
    let (m, recv) = call_parts(call, source)?;
    let group =
        CONTAINERS.contains(&m) || (m.starts_with(['x', 'f']) && CONTAINERS.contains(&&m[1..]));
    if !group || recv.is_some_and(|r| node_text(r, source).trim() != "RSpec") {
        return None;
    }
    let args = call.child_by_field_name("arguments")?;
    let mut c = args.walk();
    let parts: Vec<String> = args
        .named_children(&mut c)
        .filter(|a| matches!(a.kind(), "string" | "constant" | "scope_resolution"))
        .map(|a| {
            node_text(a, source)
                .trim()
                .trim_matches(['"', '\''])
                .to_string()
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// RSpec metadata on a call: `focus: true`, `:focus`, `skip: "…"`,
/// `:skip`, `pending: true`, `:pending`, and `if: false`. Only symbol and pair arguments
/// count: the example's description is never read as metadata.
fn metadata(call: Node<'_>, source: &str) -> (bool, bool) {
    let Some(args) = call.child_by_field_name("arguments") else {
        return (false, false);
    };
    let (mut focus, mut skip) = (false, false);
    let mut c = args.walk();
    for arg in args.named_children(&mut c) {
        let (key, on) = match arg.kind() {
            "simple_symbol" => (node_text(arg, source).trim_start_matches(':'), true),
            "pair" => {
                let Some(k) = arg.child_by_field_name("key") else {
                    continue;
                };
                let key = node_text(k, source)
                    .trim()
                    .trim_start_matches(':')
                    .trim_end_matches(':')
                    .trim_matches(['"', '\'']);
                let value = arg
                    .child_by_field_name("value")
                    .map(|v| node_text(v, source).trim())
                    .unwrap_or("");
                (key, !matches!(value, "false" | "nil"))
            }
            _ => continue,
        };
        match key {
            "focus" | "fit" => focus |= on,
            "skip" | "pending" => skip |= on,
            // RSpec leaves the example out.
            "if" => skip |= !on,
            "unless" => {
                skip |= arg
                    .child_by_field_name("value")
                    .is_some_and(|v| node_text(v, source).trim() == "true");
            }
            _ => {}
        }
    }
    (focus, skip)
}

fn block_body(call: Node<'_>) -> Option<Node<'_>> {
    let b = call.child_by_field_name("block")?;
    Some(b.child_by_field_name("body").unwrap_or(b))
}

const LEAVES: &[&str] = &["it", "specify", "example", "scenario", "its", "test"];
/// Examples that skip (`xit`, `pending`) or focus (`fit`) come from the
/// framework packs.
fn skip_leaf(m: &str) -> bool {
    crate::packs::is_skip("ruby", m)
}

fn focus_leaf(m: &str) -> bool {
    crate::packs::is_focus("ruby", m)
}
const CONTAINERS: &[&str] = &[
    "describe",
    "context",
    "feature",
    "shared_examples",
    "shared_examples_for",
    "shared_context",
];

/// Reads one node; returns the scope of its children, or `None` to skip
/// them.
#[allow(clippy::too_many_arguments)]
fn walk<'t>(
    node: Node<'t>,
    hits: &common::SubtreeHits<'t>,
    source: &str,
    file: &str,
    is_test_file: bool,
    scope: Scope,
    h: &FileHelpers,
    out: &mut FileAnalysis,
    tests: &mut Vec<crate::dataflow::DfTest<'t>>,
) -> Option<Scope> {
    let mut scope = scope;
    match node.kind() {
        "class" => {
            let sup = node
                .child_by_field_name("superclass")
                .map(|s| node_text(s, source))
                .unwrap_or("");
            scope.test_class = sup.contains("Test") || sup.contains("Spec");
        }
        "call" => {
            if let Some((m, recv)) = call_parts(node, source) {
                let on_rspec = recv.is_none_or(|r| node_text(r, source).trim() == "RSpec");
                let (meta_focus, meta_skip) = metadata(node, source);
                // `xdescribe`/`fcontext`: the rest of the name must itself be
                // a container (`feature` is not `f`+`eature`).
                let prefix = ((m.starts_with('x') || m.starts_with('f'))
                    && CONTAINERS.contains(&&m[1..]))
                .then(|| m.as_bytes()[0]);
                let container = CONTAINERS.contains(&m) || prefix.is_some();
                if on_rspec && container {
                    if block_body(node).is_some_and(|b| hook_asserts(b, source)) {
                        scope.hook_asserts = true;
                    }
                    if prefix == Some(b'x') || meta_skip {
                        scope.skipped = true;
                    }
                    if prefix == Some(b'f') || meta_focus {
                        out.findings.push(make_finding(
                            FindingKind::FocusedTest,
                            Severity::High,
                            file,
                            node,
                            m,
                            format!("Group `{m}` is focused: examples outside it do not run"),
                            source,
                        ));
                        scope.focused = true;
                    }
                } else if recv.is_none()
                    && (LEAVES.contains(&m) || skip_leaf(m) || focus_leaf(m))
                    && is_test_file
                    && (m != "test" || scope.test_class)
                    && declares_example(node, m, source)
                {
                    let body = block_body(node);
                    let name = string_arg(node, source).unwrap_or_else(|| m.to_string());
                    let kind = if body.is_none() {
                        TestKind::Todo
                    } else if skip_leaf(m) || meta_skip || scope.skipped {
                        TestKind::Skipped
                    } else if focus_leaf(m) || meta_focus {
                        TestKind::Focused
                    } else if body.is_some_and(|b| skips_itself(b, source)) {
                        TestKind::Skipped
                    } else {
                        TestKind::Normal
                    };
                    let via = if body.is_none() {
                        format!("`{m}` without a block")
                    } else {
                        m.to_string()
                    };
                    record(
                        FoundTest {
                            name,
                            node,
                            body,
                            kind,
                            via,
                            extra_text: Vec::new(),
                            hook_asserts: scope.hook_asserts,
                        },
                        source,
                        file,
                        h,
                        out,
                        tests,
                    );
                    return None;
                }
            }
        }
        "method" if scope.test_class => {
            let name = node
                .child_by_field_name("name")
                .map(|n| node_text(n, source).trim().to_string())
                .unwrap_or_default();
            if name.starts_with("test_") {
                let body = node.child_by_field_name("body");
                let kind = if body.is_some_and(|b| skips_itself(b, source)) {
                    TestKind::Skipped
                } else {
                    TestKind::Normal
                };
                record(
                    FoundTest {
                        name,
                        node,
                        body: body.or(Some(node)),
                        kind,
                        via: "skip".into(),
                        extra_text: Vec::new(),
                        hook_asserts: false,
                    },
                    source,
                    file,
                    h,
                    out,
                    tests,
                );
                return None;
            }
        }
        "method" | "singleton_method" if !is_test_file => {
            production_method(node, hits, source, file, out);
        }
        _ => {}
    }
    Some(scope)
}

/// True when this `it`/`skip`/… call declares an example: not a wrapper
/// forwarding its arguments (`it(*args)`), not `skip`/`pending` used as a
/// statement inside an example, and not another DSL's `skip { … }`
/// (SimpleCov filters).
fn declares_example(call: Node<'_>, m: &str, source: &str) -> bool {
    let first = call
        .child_by_field_name("arguments")
        .and_then(|a| a.named_child(0));
    if first.is_some_and(|f| {
        matches!(
            f.kind(),
            "splat_argument" | "hash_splat_argument" | "block_argument" | "forward_argument"
        )
    }) {
        return false;
    }
    if matches!(m, "skip" | "pending") {
        // `skip "reason" do … end` declares a skipped example.
        return block_body(call).is_some()
            && first.is_some_and(|f| matches!(f.kind(), "string" | "simple_symbol"));
    }
    let _ = source;
    true
}

/// A `before`/`around` hook directly in this group whose block asserts.
fn hook_asserts(body: Node<'_>, source: &str) -> bool {
    let mut w = body.walk();
    body.named_children(&mut w).any(|c| {
        call_parts(c, source)
            .is_some_and(|(m, r)| r.is_none() && matches!(m, "before" | "around" | "after"))
            && common::descendants(c)
                .into_iter()
                .any(|d| matches!(assertion_at(d, source), Assertion::Yes))
    })
}

/// A `skip` or `pending` statement at the top level of the body.
fn skips_itself(body: Node<'_>, source: &str) -> bool {
    let mut w = body.walk();
    body.named_children(&mut w).any(|c| {
        let name = match c.kind() {
            "identifier" => node_text(c, source).trim(),
            "call" => call_parts(c, source)
                .filter(|(_, r)| r.is_none())
                .map(|(m, _)| m)
                .unwrap_or(""),
            _ => "",
        };
        matches!(name, "skip" | "pending")
    })
}

fn record<'t>(
    t: FoundTest<'t>,
    source: &str,
    file: &str,
    h: &FileHelpers,
    out: &mut FileAnalysis,
    tests: &mut Vec<crate::dataflow::DfTest<'t>>,
) {
    if let (Some(body), TestKind::Normal | TestKind::Parameterised | TestKind::Focused) =
        (t.body, t.kind)
    {
        tests.push(crate::dataflow::DfTest {
            name: t.name.clone(),
            node: t.node,
            body,
            checked_outside: t.hook_asserts,
        });
    }
    common::record_test(
        t,
        source,
        file,
        Family::Ruby,
        &|n| {
            if written_callee(n, source).is_some_and(|c| h.hollow_at(&c, n)) {
                return Assertion::No;
            }
            assertion_at(n, source)
        },
        h,
        &|n| written_callee(n, source),
        out,
    );
}

/// A node [`production_method`] may report: a `raise`/`fail`, a rescue.
fn production_candidate(n: Node<'_>, source: &str) -> bool {
    match n.kind() {
        "call" => {
            call_parts(n, source).is_some_and(|(f, r)| r.is_none() && matches!(f, "raise" | "fail"))
        }
        "rescue" => n.is_named(),
        _ => false,
    }
}

fn production_method<'t>(
    m: Node<'t>,
    hits: &common::SubtreeHits<'t>,
    source: &str,
    file: &str,
    out: &mut FileAnalysis,
) {
    let name = m
        .child_by_field_name("name")
        .map(|n| node_text(n, source).trim().to_string())
        .unwrap_or_default();
    if common::is_mock_name(&name) {
        out.findings.push(make_finding(
            FindingKind::MockedProduction,
            Severity::High,
            file,
            m,
            &name,
            format!("Production Ruby method `{name}` appears to be a mock or stub"),
            source,
        ));
    }
    let all;
    let nodes = match hits.get(&m.id()) {
        Some(h) => h,
        None => {
            all = common::descendants(m);
            &all
        }
    };
    for &n in nodes {
        match n.kind() {
            "call" => {
                // `raise NotImplementedError` alone is Ruby's abstract
                // method; a message that says the work is unfinished is
                // a placeholder.
                if let Some((f, None)) = call_parts(n, source)
                    && matches!(f, "raise" | "fail")
                    && is_unfinished_message(node_text(n, source))
                {
                    out.findings.push(make_finding(
                        FindingKind::PlaceholderImpl,
                        Severity::Critical,
                        file,
                        n,
                        &name,
                        format!("Placeholder raise in `{name}`"),
                        source,
                    ));
                }
            }
            "rescue" if n.is_named() => {
                let exceptions = n
                    .child_by_field_name("exceptions")
                    .map(|e| node_text(e, source))
                    .unwrap_or("");
                let var = n
                    .child_by_field_name("variable")
                    .map(|v| node_text(v, source).trim_start_matches("=>").trim())
                    .unwrap_or("");
                let has_comment = {
                    let mut w = n.walk();
                    n.children(&mut w).any(|c| c.kind() == "comment")
                };
                // An optional dependency (`rescue LoadError`) is skipped on
                // purpose.
                if n.child_by_field_name("body").is_none()
                    && !has_comment
                    && !exceptions.contains("LoadError")
                    && !common::is_ignored_name(var)
                {
                    out.findings.push(make_finding(
                        FindingKind::SwallowedError,
                        Severity::Medium,
                        file,
                        n,
                        &name,
                        format!("Empty rescue in `{name}` silently swallows exceptions"),
                        source,
                    ));
                }
            }
            _ => {}
        }
    }
}

/// A raise that says the work is unfinished (`TODO`, "not implemented
/// yet"). `NotImplementedError` naming what is unsupported ("has not
/// implemented a parser for #{format}") is a deliberate dispatch error.
fn is_unfinished_message(text: &str) -> bool {
    // An interpolated message (`"#{kind} is not implemented by #{self.class}"`)
    // is an abstract method's dispatch error, not unfinished work.
    common::is_placeholder_message(text, !text.contains("#{"))
}

/// Other names for a library's assertions, unless the file has written its own
/// before that: `alias old_equal assert_equal`.
fn other_names(
    nodes: &[Node<'_>],
    methods: &[(Node<'_>, String)],
    source: &str,
) -> std::collections::BTreeSet<String> {
    let mut written = std::collections::HashMap::new();
    for (n, name) in methods.iter().rev() {
        written.insert(name.as_str(), n.start_byte());
    }
    let name = |n: Node<'_>| node_text(n, source).trim_matches([':', '"', '\'']);
    let mut all = std::collections::BTreeSet::new();
    for n in nodes {
        let (new, old) = match n.kind() {
            "alias" => (
                n.child_by_field_name("name"),
                n.child_by_field_name("alias"),
            ),
            "call" if call_parts(*n, source).is_some_and(|c| c == ("alias_method", None)) => {
                let args = n.child_by_field_name("arguments");
                let nth = |i| args.and_then(|a| a.named_child(i));
                (nth(0), nth(1))
            }
            _ => continue,
        };
        if let (Some(new), Some(old)) = (new.map(name), old.map(name))
            && (old.starts_with("assert") || old.starts_with("refute"))
            && written.get(old).is_none_or(|at| *at > n.start_byte())
        {
            all.insert(new.to_string());
        }
    }
    all
}

/// Helpers this file defines: methods (other than `test_*`) whose body
/// asserts, and what the others call.
pub fn file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut h = FileHelpers::default();
    let nodes = common::descendants(root);
    let methods: Vec<(Node<'_>, String)> = nodes
        .iter()
        .copied()
        .filter(|n| n.kind() == "method")
        .map(|n| {
            let name = n
                .child_by_field_name("name")
                .map(|x| node_text(x, source).trim().to_string())
                .unwrap_or_default();
            (n, name)
        })
        .filter(|(_, name)| !name.starts_with("test_"))
        .collect();
    h.asserting = other_names(&nodes, &methods, source);
    let renamed = h.asserting.clone();
    // Every method read in one walk: a method nested in another is read
    // once, and what it calls added to the outer one's.
    let targets: std::collections::HashSet<usize> = methods.iter().map(|(n, _)| n.id()).collect();
    let none = FileHelpers::default();
    let reach = super::inert::Reach::new(
        methods
            .iter()
            .filter_map(|(n, _)| n.child_by_field_name("body"))
            .collect(),
        source,
        Family::Ruby,
        &none,
    );
    let summaries = crate::walk::fold_subtrees(
        root,
        &targets,
        |c, s: &mut common::CallSummary| {
            // A block the test passed, what an override replaces, and
            // Ruby's bare `raise`.
            if matches!(c.kind(), "yield" | "super")
                || (c.kind() == "identifier" && matches!(node_text(c, source), "raise" | "flunk"))
            {
                if reach.counts(c) {
                    s.fails();
                    if c.kind() == "super" {
                        s.calls.insert(("super".into(), crate::dataflow::defs::ANY));
                    }
                }
                return;
            }
            let Some(w) = written_callee(c, source) else {
                return;
            };
            if !reach.counts(c) {
                return;
            }
            let other = renamed.contains(&w);
            if other || crate::dataflow::helpers::checks_something(c, source, Family::Ruby) {
                let asserts = other || matches!(assertion_at(c, source), Assertion::Yes);
                s.asserts |= asserts;
                s.may_fail(&w, asserts);
            }
            if let Some((f, None)) = call_parts(c, source) {
                s.callees.insert(f.to_string());
            }
            s.calls.insert((w.clone(), crate::dataflow::defs::ANY));
            s.sites.insert(w);
        },
        common::CallSummary::merge,
    );
    let (owners, within) = crate::dataflow::owners::Owners::read(root, source, |n| {
        matches!(n.kind(), "method")
            && n.child_by_field_name("name")
                .is_some_and(|x| node_text(x, source).starts_with("test_"))
    });
    h.owners = owners;
    let mut judged = std::collections::BTreeMap::new();
    for (n, name) in methods {
        let s = &summaries[&n.id()];
        let mut does = s.judged(n, source, false, |c| h.owners.imports(c));
        // `super` is the method of this name, one class up.
        let above = ("super".to_string(), crate::dataflow::defs::ANY);
        if does.calls.remove(&above) {
            does.calls.insert((format!("super.{name}"), above.1));
        }
        judged.insert(n.start_byte(), does);
        h.note_calls(within.get(&n.id()), &name, s);
        if s.asserts {
            // Kept as well: `assert_paid` may turn out to check nothing.
            h.record_calls(&name, s.callees.clone());
            h.asserting.insert(name);
        } else {
            h.record_call_sites(&name, s.sites.clone());
            h.record_calls(&name, s.callees.clone());
        }
    }
    h.ruby_constants = super::hollow::ruby_constants(root, source);
    crate::dataflow::helpers::note_receivers(&mut h, root, source);
    h.defs = crate::dataflow::defs::Defs::read(Family::Ruby, root, source, judged);
    h
}
