//! A failure that a test only stores (`self.failed = True`, `errors.append(e)`)
//! and does not ask for itself. Whether a hook that runs after the test fails
//! by it is not judged: where one names it, or a function of the file that the
//! hook names does, the test earns no more than `traced`. Else it is lost.
//! Nor is it judged what a function does that is not known, or a fixture of
//! another file, with what it is given (`inert/kept.rs`).

use super::inert::{Inert, callee, is_closure, is_function, named, tail, words};
use super::node_text;
use crate::dataflow::{assertion::Family, helpers::FileHelpers};
use crate::language::Language;
use crate::model::{FileAnalysis, Finding, FindingKind};
use crate::walk::preorder_with;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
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
    /// is caught and goes no further. With where each stands.
    pub(super) static COUNTED: RefCell<Vec<Counted>> = const { RefCell::new(Vec::new()) };
    /// The functions that a failure is given to and that are not seen to fail by
    /// it: the first of each line.
    pub(super) static TOLD: RefCell<BTreeMap<usize, String>> = const { RefCell::new(BTreeMap::new()) };
    /// The helpers of the file whose assertions only store that they fail.
    pub(super) static STORING: RefCell<HashSet<String>> = RefCell::default();
}

pub(super) type Counted = (usize, Option<bool>, (u32, u32));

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
        let mut around = std::iter::successors(Some(body), |n| n.parent()).take(512);
        // One that is deeper has no hook that is known.
        let Some(root) = around.find(|n| n.parent().is_none()) else {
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

/// Makes a doubt of the finding that a test of Python or Java has no assertion,
/// where it calls a function of the file (`self.verify(2, total)`) whose
/// assertion only stores that it fails, in what a hook names.
pub(super) fn doubt_callers(
    root: Node<'_>,
    source: &str,
    language: Language,
    analysis: &mut FileAnalysis,
) {
    let family = match language {
        Language::Python => Family::Python,
        Language::Java => Family::Java,
        _ => return,
    };
    let lines = analysis.findings.iter().filter(|f| is_bare(f));
    let lines: HashSet<usize> = lines.map(|f| f.line).collect();
    let helpers = FileHelpers::default();
    let reading = |body| Inert::read(body, source, family, &helpers, false);
    let (mut storing, mut found) = (HashSet::new(), Vec::new());
    preorder_with(root, (), |n, ()| {
        let body = n.child_by_field_name("body");
        let Some(body) = body.filter(|_| is_function(n.kind())) else {
            return (!lines.is_empty()).then_some(());
        };
        let line = n.start_position().row + 1;
        if lines.contains(&line) {
            found.push((line, body));
        } else if reading(body).stores {
            let name = n.child_by_field_name("name");
            storing.extend(name.map(|name| node_text(name, source)));
        }
        None
    });
    found.retain(|(_, body)| {
        let (inert, mut calls) = (reading(*body), false);
        preorder_with(*body, (), |n, ()| {
            let name = callee(n).and_then(|c| words(tail(c, source)).last());
            calls |= name.is_some_and(|name| storing.contains(name)) && !inert.covers(n);
            Some(())
        });
        calls
    });
    let found: HashSet<usize> = found.into_iter().map(|(line, _)| line).collect();
    let findings = &mut analysis.findings;
    findings.retain(|f| !found.contains(&f.line) || !is_bare(f));
    let tests = analysis.tests.iter_mut();
    for t in tests.filter(|t| found.contains(&t.line)) {
        t.assertions += 1;
        analysis.rebound.push((t.line, 0));
    }
}

/// Notes that all that the helper with `body` asserts only stores that it fails.
pub(super) fn note_storing(body: Node<'_>, source: &str) {
    let mut around = std::iter::successors(Some(body), |n| n.parent()).take(3);
    let name = around.find_map(|n| n.child_by_field_name("name"));
    let name = name.map(|name| node_text(name, source).to_string());
    STORING.with_borrow_mut(|all| all.extend(name));
}

/// Whether `n` is no more than a call of such a helper.
pub(super) fn calls_storing(mut n: Node<'_>, source: &str) -> bool {
    STORING.with_borrow(|all| {
        let bare =
            |n: Node<'_>| n.kind().starts_with("await") || n.kind() == "expression_statement";
        while !all.is_empty()
            && bare(n)
            && let Some(of) = n.named_child(0)
        {
            n = of;
        }
        let name = callee(n).filter(|_| !all.is_empty());
        let name = name.and_then(|c| words(tail(c, source)).last());
        name.is_some_and(|name| all.contains(name))
    })
}
