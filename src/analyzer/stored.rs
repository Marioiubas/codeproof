//! A failure that a test only stores (`self.failed = True`, `errors.append(e)`)
//! and does not ask for itself. Whether a hook that runs after the test fails
//! by it is not judged: where one names it, or a function of the file that the
//! hook names does, the test earns no more than `traced`. Else it is lost.
//! Nor is it judged what a function does that is not known, or a fixture of
//! another file, with what it is given (`inert/kept.rs`).

use super::inert::{Inert, Reaches, callee, is_closure, is_function, logs, named, tail, words};
use super::node_text;
use crate::dataflow::{assertion::Family, helpers::FileHelpers};
use crate::language::Language;
use crate::model::{FileAnalysis, Finding, FindingKind};
use crate::walk::preorder_with;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use tree_sitter::Node;

/// Hooks by their name, without `_` and in lower case; by their annotation;
/// and the calls that are given one.
const NAMED: &str =
    "teardown teardownclass teardownmethod teardownfunction teardownmodule asyncteardown";
const NOTED: &str = "After AfterEach AfterClass AfterAll AfterMethod AfterTest AfterSuite TearDown OneTimeTearDown TestCleanup ClassCleanup";
const GIVEN: &str = "after afterEach afterAll afterTest afterSpec teardown suiteTeardown onTestFinished addCleanup addfinalizer";

thread_local! {
    /// The assertions of the file that is read that count: the line of each,
    /// and whether its failure is only stored; and those that do not since it
    /// is caught and goes no further.
    pub(super) static COUNTED: RefCell<Vec<(usize, Option<bool>)>> = const { RefCell::new(Vec::new()) };
    /// The functions, not known, that a failure is given to, and where.
    pub(super) static TOLD: RefCell<Vec<(usize, String)>> = const { RefCell::new(Vec::new()) };
}

/// Whether a call is given what runs after the test.
pub(super) fn gives_hook(n: Node<'_>, source: &str) -> bool {
    let to = callee(n).and_then(|c| words(tail(c, source)).last());
    to.is_some_and(|to| words(GIVEN).any(|w| w == to))
}

fn is_hook(n: Node<'_>, source: &str, family: Family) -> bool {
    let name = n.child_by_field_name("name");
    let name = name.map_or("", |name| node_text(name, source));
    let lower = name.replace('_', "").to_ascii_lowercase();
    let noted = |c: &Node<'_>| {
        matches!(c.kind(), "modifiers" | "attribute_list")
            && words(node_text(*c, source)).any(|a| words(NOTED).any(|w| w == a))
    };
    match family {
        Family::Python | Family::Ruby => words(NAMED).any(|w| w == lower),
        Family::CSharp if matches!(&*lower, "dispose" | "disposeasync") => true,
        _ => named(n).iter().any(noted),
    }
}

/// The words of the hooks of a file, and of the functions there that they name;
/// and its fixtures, each as `def name`.
fn read(root: Node<'_>, source: &str, family: Family) -> HashSet<String> {
    let (mut hooks, mut more) = (HashSet::new(), HashSet::new());
    let said = |n: Node<'_>| !["string", "comment"].iter().any(|k| n.kind().contains(k));
    let leaf = |n: Node<'_>| (n.child_count() == 0).then(|| words(node_text(n, source)));
    // Of a fixture, what is behind the first `yield`, and its name.
    let (mut fixture, mut yielded) = ("", false);
    let mut fixtures = Vec::new();
    preorder_with(root, (false, false), |n, &(hook, fixed)| {
        if hook && said(n) && (!fixed || yielded) {
            hooks.extend(leaf(n).into_iter().flatten());
        }
        if fixed && n.kind() == "yield" {
            yielded = true;
            more.insert(fixture);
        }
        let says = |d: &Node<'_>| words(node_text(*d, source)).any(|w| w == "fixture");
        let by = |d: &Node<'_>| d.kind() == "decorator" && says(d);
        if !hook && n.kind() == "decorated_definition" && named(n).iter().any(by) {
            let name = n.child_by_field_name("definition");
            let name = name.and_then(|f| f.child_by_field_name("name"));
            (fixture, yielded) = (name.map_or("", |name| node_text(name, source)), false);
            fixtures.push(format!("def {fixture}"));
            return Some((true, true));
        }
        let given = gives_hook(n, source);
        let own = is_function(n.kind()) && is_hook(n, source, family);
        said(n).then_some((hook || own || given, fixed && !given))
    });
    preorder_with(root, false, |n, &inside| {
        if inside && said(n) {
            more.extend(leaf(n).into_iter().flatten());
        }
        let field = |f| n.child_by_field_name(f);
        let makes = || field("value").is_some_and(|v| is_closure(v, source));
        let name = field("name").filter(|_| is_function(n.kind()) || makes());
        let named = name.is_some_and(|name| hooks.contains(node_text(name, source)));
        said(n).then_some(inside || named)
    });
    let words = hooks.union(&more).map(ToString::to_string);
    words.chain(fixtures).collect()
}

fn root_of(body: Node<'_>) -> Option<Node<'_>> {
    let mut around = std::iter::successors(Some(body), |n| n.parent()).take(512);
    around.find(|n| n.parent().is_none())
}

/// Whether the function `name` of the file of `body` fails by what it is given
/// (`inert/kept.rs`): each that has the name does.
pub(super) fn fails(
    helpers: &FileHelpers,
    body: Node<'_>,
    source: &str,
    family: Family,
    name: &str,
) -> bool {
    let own = name.trim_start_matches("::");
    let own = ["this.", "self.", "cls.", "this::"]
        .iter()
        .find_map(|p| own.strip_prefix(p))
        .unwrap_or(own);
    let all = helpers.failing.get_or_init(|| {
        // Of a function that one of them calls in turn nothing is said.
        let none = FileHelpers::default();
        let _ = (
            none.names.set(HashSet::new()),
            none.failing.set(HashSet::new()),
        );
        let (mut all, mut other) = (HashSet::new(), HashSet::new());
        let Some(root) = root_of(body) else {
            return all;
        };
        // One in a test counts too, but not one that is in many others.
        preorder_with(root, 0, |n, &around| {
            let (Some(name), Some(body)) = (n.child_by_field_name("name"), body_in(n, source))
            else {
                return Some(around);
            };
            let head = source.get(name.end_byte()..body.start_byte()).unwrap_or("");
            let given = words(head).collect();
            let read = Inert::read_with(body, source, family, &none, true, &given);
            let fails = read.given == Reaches::Test;
            let of = if fails { &mut all } else { &mut other };
            of.insert(node_text(name, source).to_string());
            (around < 2).then_some(around + 1)
        });
        &all - &other
    });
    all.contains(own)
}

/// Whether a hook names what `body` stores in `name`, a field of `of`, or that
/// is given to the test by a fixture of another file. `names` are those of the
/// file, read when a test first needs them.
pub(super) fn asked(
    names: &OnceLock<HashSet<String>>,
    body: Node<'_>,
    source: &str,
    family: Family,
    (of, name): (Option<&str>, &str),
) -> bool {
    if names.get().is_none() {
        // One that is deeper has no hook that is known.
        let Some(root) = root_of(body) else {
            return false;
        };
        let _ = names.set(read(root, source, family));
    }
    let Some((all, name)) = names.get().zip(words(name).last()) else {
        return false;
    };
    let given = of.unwrap_or(name);
    let elsewhere = || {
        let test = body.parent().filter(|_| family == Family::Python);
        let list = test.and_then(|t| t.child_by_field_name("parameters"));
        let mut list = list.map(named).unwrap_or_default().into_iter();
        list.any(|p| words(node_text(p, source)).next() == Some(given))
            && !matches!(given, "self" | "cls")
            && !all.contains(&format!("def {given}"))
    };
    all.contains(name) || elsewhere()
}

/// The finding that a test has no assertion, where no better reason is known.
pub(super) fn is_bare(f: &Finding) -> bool {
    f.kind == FindingKind::AssertionlessTest && f.message.contains("no non-tautological")
}

/// Makes a doubt of the finding that a test has no assertion, where it calls a
/// function of the file (`self.verify(2, total)`) whose assertion only stores
/// that it fails, in what a hook names, or gives that back. A test that only
/// prints what it is given asks nothing.
pub(super) fn doubt_callers(
    root: Node<'_>,
    source: &str,
    language: Language,
    analysis: &mut FileAnalysis,
) {
    let family = match language {
        Language::Python => Family::Python,
        Language::Java => Family::Java,
        Language::Kotlin => Family::Kotlin,
        Language::JavaScript | Language::TypeScript | Language::Tsx => Family::JavaScript,
        _ => return,
    };
    let lines = analysis.findings.iter().filter(|f| is_bare(f));
    let lines: HashSet<usize> = lines.map(|f| f.line).collect();
    if lines.is_empty() {
        return;
    }
    let helpers = FileHelpers::default();
    let (mut storing, mut giving, mut found) = (HashSet::new(), HashSet::new(), Vec::new());
    preorder_with(root, (), |n, ()| {
        let is_test = lines.contains(&(n.start_position().row + 1));
        let body = match n.kind() {
            // `it("adds", () => { … })`
            "call_expression" if is_test => closure_in(n, source),
            _ => body_in(n, source),
        };
        let Some(body) = body else { return Some(()) };
        if is_test {
            found.push((n.start_position().row + 1, body));
        } else if let Some(name) = n.child_by_field_name("name") {
            let read = Inert::read(body, source, family, &helpers, true);
            let name = node_text(name, source);
            storing.extend(read.stores.then_some(name));
            giving.extend(read.gives.then_some(name));
        }
        None
    });
    let mut judged = HashMap::new();
    for (line, body) in found {
        let inert = Inert::read_with(body, source, family, &helpers, false, &giving);
        let mut calls = inert.given;
        preorder_with(body, false, |n, &logged| {
            let name = callee(n).and_then(|c| words(tail(c, source)).last());
            if !logged && name.is_some_and(|w| storing.contains(w)) && !inert.covers(n) {
                calls = calls.max(Reaches::CannotTell);
            }
            Some(logged || logs(n, source))
        });
        if calls > Reaches::Nothing {
            judged.insert(line, calls);
        }
    }
    let findings = &mut analysis.findings;
    findings.retain(|f| !judged.contains_key(&f.line) || !is_bare(f));
    for t in &mut analysis.tests {
        let Some(calls) = judged.get(&t.line) else {
            continue;
        };
        t.assertions += 1;
        if *calls < Reaches::Test {
            analysis.rebound.push((t.line, 0));
        }
    }
}

/// What a function, or a variable that is one, runs.
fn body_in<'t>(n: Node<'t>, source: &str) -> Option<Node<'t>> {
    let made = || {
        n.child_by_field_name("value")
            .filter(|v| is_closure(*v, source))
    };
    let of = if is_function(n.kind()) {
        Some(n)
    } else {
        made()
    };
    of.and_then(body_of)
}

/// What a function runs. Kotlin's grammar does not name it.
fn body_of(f: Node<'_>) -> Option<Node<'_>> {
    let last = || named(f).into_iter().rfind(|c| c.kind() == "function_body");
    f.child_by_field_name("body").or_else(last)
}

/// What the function runs that the call `n` is given.
fn closure_in<'t>(n: Node<'t>, source: &str) -> Option<Node<'t>> {
    let mut found = None;
    preorder_with(n, (), |c, ()| {
        if found.is_none() && is_closure(c, source) {
            found = Some(body_of(c).unwrap_or(c));
        }
        found.is_none().then_some(())
    });
    found
}
