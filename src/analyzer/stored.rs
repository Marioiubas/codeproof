//! What a test leaves behind when it is through (`self.failed = True`,
//! `bad++`): it counts only where a hook that runs after the test fails by it.

use super::inert::{callee, is_closure, is_function, logs, named, span, stored, tail, words};
use super::{inert::Span, node_text};
use crate::dataflow::assertion::Family;
use crate::walk::preorder_with;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use tree_sitter::Node;

/// Hooks by their name, without `_` and in lower case; by their annotation;
/// and the calls that are given one.
const NAMED: &str = "teardown teardownclass teardownmethod teardownfunction teardownmodule asyncteardown teardowntest teardownsubtest teardownsuite";
const NOTED: &str = "After AfterEach AfterClass AfterAll AfterMethod AfterTest AfterSuite TearDown OneTimeTearDown TestCleanup ClassCleanup";
const GIVEN: &str = "after afterEach afterAll afterTest afterSpec teardown suiteTeardown onTestFinished Cleanup addCleanup";
const MEMBER: &str = "attribute member_expression member_access_expression field_access navigation_expression selector_expression";

#[derive(Debug, Clone, Default)]
struct Hook {
    at: Span,
    /// The class, the function or the file that it is a hook of.
    of: Span,
    /// A fixture that only the tests that name it have.
    fixture: Option<String>,
    /// Given to `addCleanup` by name, in these functions.
    given_in: Option<Vec<Span>>,
}

/// What the hooks of a file fail by, as it is written there.
#[derive(Debug, Clone, Default)]
pub struct Names {
    hooks: Vec<Hook>,
    asked: HashMap<String, Vec<usize>>,
}

/// A hook while it is read.
#[derive(Default)]
struct Reading<'s> {
    /// What is read, and where the hook fails if it does by that.
    reads: Vec<(&'s str, Span)>,
    fails: Vec<usize>,
    seen: HashSet<&'s str>,
    own: HashSet<&'s str>,
    /// Behind the `yield` of a fixture.
    from: usize,
}

#[derive(Clone, Copy, Default)]
struct At {
    of: Span,
    hook: Option<usize>,
    /// In what is given to `afterEach(…)`.
    given: bool,
    /// In an assertion, or in the condition of these lines.
    by: Option<Span>,
    binds: bool,
}

/// `this.x` is `x` where a field may be named so.
fn form(text: &str, family: Family) -> &str {
    let bare = matches!(family, Family::Java | Family::Kotlin | Family::CSharp);
    let own = text.strip_prefix("this.").filter(|_| bare);
    own.unwrap_or(text).trim()
}

/// The functions that are given to `addCleanup` by name, and where.
fn cleanups<'s>(root: Node<'_>, source: &'s str) -> HashMap<&'s str, Vec<Span>> {
    let mut out: HashMap<_, Vec<Span>> = HashMap::new();
    preorder_with(root, (0, usize::MAX), |n, of| {
        // One that no test calls is taken for what prepares each.
        let name = n.child_by_field_name("name");
        let test = name.is_some_and(|name| node_text(name, source).starts_with("test"));
        let to = callee(n).filter(|c| tail(*c, source).ends_with("addCleanup"));
        let given = to.and_then(|_| n.child_by_field_name("arguments")?.named_child(0));
        if let Some(name) = given.and_then(|g| words(tail(g, source)).last()) {
            out.entry(name).or_default().push(*of);
        }
        Some(if test && is_function(n.kind()) {
            span(n)
        } else {
            *of
        })
    });
    out
}

fn read(root: Node<'_>, source: &str, family: Family, fails: &dyn Fn(Node<'_>) -> bool) -> Names {
    let mut names = Names::default();
    let mut all: Vec<Reading<'_>> = Vec::new();
    let mut cleanups = match source.contains("addCleanup") {
        true => cleanups(root, source),
        false => HashMap::new(),
    };
    let mut fixtures = HashMap::new();
    let (mut binding, mut conditions) = (HashSet::new(), HashMap::new());
    let top = At {
        of: (0, usize::MAX),
        ..At::default()
    };
    preorder_with(root, top, |n, at| {
        let (mut at, kind, text) = (*at, n.kind(), node_text(n, source));
        let field = |f| n.child_by_field_name(f);
        let Some(i) = at.hook else {
            let block =
                is_closure(n, source) || n.is_named() && matches!(kind, "do_block" | "block");
            let name = field("name").map_or("", |name| node_text(name, source));
            let mut hook = (at.given && block).then(Hook::default);
            let mut from = 0;
            if kind == "decorated_definition" {
                let says = |d: &Node<'_>| words(node_text(*d, source)).any(|w| w == "fixture");
                let by = |d: &Node<'_>| d.kind() == "decorator" && says(d);
                let by = named(n)
                    .into_iter()
                    .find(by)
                    .map(|by| node_text(by, source));
                fixtures.extend(by.zip(field("definition")).map(|(by, f)| (f.id(), by)));
            } else if is_function(kind) {
                let lower = name.replace('_', "").to_ascii_lowercase();
                let noted = |c: &Node<'_>| {
                    let says = words(node_text(*c, source)).any(|a| words(NOTED).any(|w| w == a));
                    says && matches!(c.kind(), "modifiers" | "attribute_list")
                };
                let known = match family {
                    Family::Python | Family::Ruby | Family::Go => words(NAMED).any(|w| w == lower),
                    Family::CSharp if matches!(&*lower, "dispose" | "disposeasync") => true,
                    _ => named(n).iter().any(noted),
                };
                let by = fixtures.remove(&n.id());
                let given_in = cleanups.remove(name);
                if known || by.is_some() || given_in.is_some() {
                    from = by.map_or(0, |_| usize::MAX);
                    let one = by.filter(|by| !by.replace(' ', "").contains("autouse=True"));
                    let fixture = one.map(|_| name.to_string());
                    hook = Some(Hook {
                        fixture,
                        given_in,
                        ..Hook::default()
                    });
                }
            }
            if let Some(hook) = hook {
                at.hook = Some(all.len());
                names.hooks.push(Hook {
                    at: span(n),
                    of: at.of,
                    ..hook
                });
                all.push(Reading {
                    from,
                    ..Reading::default()
                });
            } else if block || kind.starts_with("class") {
                at.of = span(n);
            }
            let to = callee(n).and_then(|c| words(tail(c, source)).last());
            at.given = to.map_or(at.given && !block, |to| words(GIVEN).any(|w| w == to));
            return Some(at);
        };
        let hook = &mut all[i];
        let start = n.start_byte();
        if kind == "yield" {
            hook.from = hook.from.min(n.end_byte());
        }
        // What is caught there fails nothing.
        let catches = |k: &str| words("catch except rescue").any(|w| k.starts_with(w));
        let caught = named(n).iter().any(|c| catches(c.kind()));
        if caught || logs(n, source) || is_function(kind) || kind == "global_statement" {
            return None;
        }
        at.binds |= kind.contains("parameter") || binding.contains(&n.id());
        at.by = at.by.or_else(|| conditions.remove(&n.id()));
        if start >= hook.from && fails(n) {
            hook.fails.push(start);
            at.by = Some((start, start + 1));
        }
        if let Some(to) = stored(n, source).map(|to| form(to, family))
            && start >= hook.from
            && !hook.seen.contains(to)
        {
            hook.own.insert(to);
        }
        let member = text.len() < 200 && words(MEMBER).any(|k| k == kind);
        let leaf = n.child_count() == 0 && n.is_named() && !source[..start].ends_with('.');
        if member || leaf {
            let name = form(text, family);
            if at.binds {
                hook.own.insert(name);
            } else {
                hook.seen.insert(name);
                hook.reads.extend(at.by.map(|by| (name, by)));
            }
            at.binds &= leaf;
            return Some(at);
        }
        let first = n.named_child(0);
        let given = kind.starts_with("for") || kind.contains("range") || kind.contains("short_var");
        let left = field("left").filter(|_| given);
        let declares = first.filter(|f| kind == "variable_declaration" && f.child_count() == 0);
        let names = ["name", "pattern", "alias", "parameter", "parameters"].map(field);
        let names = names.iter().chain([&left, &declares]).flatten();
        binding.extend(names.map(|n| n.id()));
        let on = field("condition").or(first.filter(|_| kind.starts_with("if")));
        conditions.extend(on.map(|c| (c.id(), span(n))));
        Some(at)
    });
    for (i, hook) in all.into_iter().enumerate() {
        for (name, by) in hook.reads {
            let next = hook.fails.partition_point(|at| *at < by.0);
            if hook.fails.get(next).is_some_and(|at| *at < by.1) && !hook.own.contains(name) {
                let all = names.asked.entry(name.to_string()).or_default();
                if all.last() != Some(&i) {
                    all.push(i);
                }
            }
        }
    }
    names
}

/// Where in the file a part of its text is.
pub(super) fn place(part: &str, source: &str) -> usize {
    part.as_ptr() as usize - source.as_ptr() as usize
}

/// Whether a hook that runs after `body` fails by what is stored in `to`, which
/// the body declares or not.
pub(super) fn asked(
    names: &OnceLock<Names>,
    body: Node<'_>,
    source: &str,
    (to, outside): (&str, bool),
    family: Family,
    fails: &dyn Fn(Node<'_>) -> bool,
) -> bool {
    if names.get().is_none() {
        let mut around = std::iter::successors(Some(body), |n| n.parent()).take(512);
        // One that is deeper has no hook that is known.
        let Some(root) = around.find(|n| n.parent().is_none()) else {
            return false;
        };
        let _ = names.set(read(root, source, family, fails));
    }
    let Some(names) = names.get() else {
        return false;
    };
    let within = |of: &Span| of.0 <= body.start_byte() && body.end_byte() <= of.1;
    let hooks = names.asked.get(form(to, family)).into_iter().flatten();
    let mut hooks = hooks.take(4096).map(|i| &names.hooks[*i]);
    hooks.any(|h| {
        let inside = body.start_byte() <= h.at.0 && h.at.1 <= body.end_byte();
        let given = h.given_in.as_ref();
        let named = h.fixture.as_ref().is_none_or(|fixture| {
            let given = body
                .parent()
                .and_then(|f| f.child_by_field_name("parameters"));
            given.is_some_and(|g| words(node_text(g, source)).any(|w| w == fixture))
        });
        inside
            || outside && within(&h.of) && named && given.is_none_or(|all| all.iter().any(within))
    })
}
