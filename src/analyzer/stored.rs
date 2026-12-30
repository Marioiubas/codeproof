//! A failure that a test only stores (`self.failed = True`, `errors.append(e)`)
//! and does not ask for itself. Whether a hook that runs after the test fails
//! by it is not judged: where one names it, or a function of the file that the
//! hook names does, the test earns no more than `traced`. Else it is lost.

use super::inert::{callee, is_closure, is_function, named, tail, words};
use super::node_text;
use crate::dataflow::assertion::Family;
use crate::walk::preorder_with;
use std::cell::RefCell;
use std::collections::HashSet;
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
    /// and whether its failure is only stored.
    pub(super) static COUNTED: RefCell<Vec<(usize, bool)>> = const { RefCell::new(Vec::new()) };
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

/// The words of the hooks of a file, and of the functions there that they name.
fn read(root: Node<'_>, source: &str, family: Family) -> HashSet<String> {
    let (mut hooks, mut more) = (HashSet::new(), HashSet::new());
    let said = |n: Node<'_>| !["string", "comment"].iter().any(|k| n.kind().contains(k));
    let leaf = |n: Node<'_>| (n.child_count() == 0).then(|| words(node_text(n, source)));
    // Of a fixture, what is behind the first `yield`, and its name.
    let (mut fixture, mut yielded) = ("", false);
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
    hooks.union(&more).map(ToString::to_string).collect()
}

/// Whether a hook names what `body` stores in `name`. `names` are those of the
/// file, read when a test first needs them.
pub(super) fn asked(
    names: &OnceLock<HashSet<String>>,
    body: Node<'_>,
    source: &str,
    family: Family,
    name: &str,
) -> bool {
    if names.get().is_none() {
        let mut around = std::iter::successors(Some(body), |n| n.parent()).take(512);
        // One that is deeper has no hook that is known.
        let Some(root) = around.find(|n| n.parent().is_none()) else {
            return false;
        };
        let _ = names.set(read(root, source, family));
    }
    let all = names.get().zip(words(name).last());
    all.is_some_and(|(all, name)| all.contains(name))
}
