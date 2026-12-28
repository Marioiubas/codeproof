//! Python: what a test method is worth to an override that calls it:
//! `super().test_total()`, `Base.test_total(self)`.
//!
//! The rule: an override earns something only where the test above is sure to
//! check, whoever runs it. It has no decorator but a mark of pytest's, is no
//! coroutine and no generator, and has a check that is not in a loop, a
//! branch, or a `try`, of something that comes from outside of the test: from
//! what it calls, or from a fixture. A value that the test wrote itself, one
//! of a stand-in (`Mock()`), and one the class may give otherwise
//! (`self.rows`, `self.get()`) are none. Everything else stays what it was: an
//! override that checks nothing itself.

use super::node_text;
use crate::walk::{Links, Visit, preorder};
use std::collections::BTreeSet;
use tree_sitter::Node;

/// The names of a test: each is one of these at most.
#[derive(Default)]
struct Names<'s> {
    /// They hold what comes from outside.
    given: BTreeSet<&'s str>,
    /// What the test wrote itself, and stand-ins.
    own: BTreeSet<&'s str>,
}

/// Whether `decorator` leaves the test as it is: `@pytest.mark.slow`.
fn harmless(decorator: &str) -> bool {
    let name = decorator.trim().trim_start_matches('@');
    name.strip_prefix("pytest.mark.")
        .is_some_and(|m| !m.starts_with("skip") && !m.starts_with("xfail"))
}

/// Whether all decorators of a function are [`harmless`].
pub(crate) fn plainly_decorated(function: Node<'_>, fam: &Links<'_>, source: &str) -> bool {
    let Some(p) = fam
        .parent(function)
        .filter(|p| p.kind() == "decorated_definition")
    else {
        return true;
    };
    let mut w = p.walk();
    p.children(&mut w)
        .filter(|c| c.kind() == "decorator")
        .all(|d| harmless(node_text(d, source)))
}

/// The names of tests that a file gives another value: `Base.test_x = None`.
pub(super) fn replaced<'s>(root: Node<'_>, source: &'s str) -> BTreeSet<&'s str> {
    let mut out = BTreeSet::new();
    if !source.contains("class ") {
        return out;
    }
    preorder(root, |n, _| {
        if n.kind() == "assignment"
            && let Some(l) = n.child_by_field_name("left")
            && let Some(name) = match l.kind() {
                "attribute" => l.child_by_field_name("attribute"),
                "identifier" => Some(l),
                _ => None,
            }
        {
            let name = node_text(name, source);
            out.extend(name.starts_with("test").then_some(name));
        }
        Visit::Descend
    });
    out
}

/// Whether an override may count on what `test` checks. `foreign` are the
/// names of modules that are not the project's.
pub(super) fn dependable(
    test: Node<'_>,
    fam: &Links<'_>,
    source: &str,
    foreign: &BTreeSet<String>,
) -> bool {
    let (Some(body), Some(params)) = (
        test.child_by_field_name("body"),
        test.child_by_field_name("parameters"),
    ) else {
        return false;
    };
    let outer = fam
        .parent(test)
        .filter(|p| p.kind() == "decorated_definition");
    // The class, which a decorator may change as it likes.
    let class = fam
        .parent(outer.unwrap_or(test))
        .and_then(|block| fam.parent(block))
        .filter(|c| c.kind() == "class_definition");
    let plain = class.is_some_and(|c| {
        fam.parent(c)
            .is_none_or(|p| p.kind() != "decorated_definition")
    });
    if !plain
        || !plainly_decorated(test, fam, source)
        || test.child(0).is_some_and(|c| c.kind() == "async")
    {
        return false;
    }
    let mut yields = false;
    preorder(body, |n, _| {
        yields |= n.kind() == "yield" && n.is_named();
        Visit::Descend
    });
    if yields {
        return false;
    }
    let mut names = Names::default();
    let mut w = params.walk();
    for p in params.named_children(&mut w).skip(1) {
        let name = identifiers(p, source).into_iter().next();
        let stand_in = name.is_some_and(makes_stand_in);
        match name {
            Some(n) if stand_in => drop(names.own.insert(n)),
            // `n=0`: a value of its own.
            Some(n) if p.kind().contains("default") => drop(names.own.insert(n)),
            Some(n) => drop(names.given.insert(n)),
            None => {}
        }
    }
    checks(body, source, foreign, &mut names)
}

/// Whether a statement of `body` that is sure to run checks something given.
fn checks<'s>(
    body: Node<'_>,
    source: &'s str,
    foreign: &BTreeSet<String>,
    names: &mut Names<'s>,
) -> bool {
    let mut todo: Vec<Node<'_>> = statements(body);
    while let Some(s) = todo.pop() {
        match s.kind() {
            "assert_statement" if given(s, source, foreign, names) => return true,
            "return_statement" | "raise_statement" => return false,
            "with_statement" => {
                let head = s.named_child(0);
                let head_text = head.map_or("", |h| node_text(h, source));
                let Some(inside) = s.child_by_field_name("body") else {
                    continue;
                };
                // What fails in it may get no further.
                if head_text.contains("suppress") {
                    continue;
                }
                if ["raises", "Raises", "warns", "Warns"]
                    .iter()
                    .any(|w| head_text.contains(w))
                {
                    if given(inside, source, foreign, names) {
                        return true;
                    }
                    continue;
                }
                if let Some(head) = head {
                    let mut targets = Vec::new();
                    preorder(head, |n, _| {
                        if n.kind() == "as_pattern_target" {
                            targets.extend(identifiers(n, source));
                        }
                        Visit::Descend
                    });
                    let from = given(head, source, foreign, names);
                    names.set(targets, from && !makes_stand_in(head_text));
                }
                todo.extend(statements(inside));
            }
            "expression_statement" => {
                let Some(e) = s.named_child(0) else { continue };
                if let (Some(l), Some(r)) = (
                    e.child_by_field_name("left"),
                    e.child_by_field_name("right"),
                ) {
                    let from =
                        !makes_stand_in(node_text(r, source)) && given(r, source, foreign, names);
                    names.set(identifiers(l, source), from);
                } else if e.kind() == "call" && is_check(e, source, foreign, names) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// The statements of a block, the last first.
fn statements<'t>(block: Node<'t>) -> Vec<Node<'t>> {
    let mut w = block.walk();
    let mut all: Vec<_> = block.named_children(&mut w).collect();
    all.reverse();
    all
}

/// `self.assertEqual(price(2), 4)`, `check_total(total)`, `self.check()`.
fn is_check(call: Node<'_>, source: &str, foreign: &BTreeSet<String>, names: &Names<'_>) -> bool {
    let (Some(f), Some(args)) = (
        call.child_by_field_name("function"),
        call.child_by_field_name("arguments"),
    ) else {
        return false;
    };
    let f = node_text(f, source).trim();
    let last = f.rsplit('.').next().unwrap_or(f);
    let own = f.strip_prefix("self.").is_some_and(|m| !m.contains('.'));
    // A test above this one, which is looked at by itself.
    if last.starts_with("test") {
        return true;
    }
    // `self.assertRaises(ValueError, price, -1)`
    if last.contains("Raises") || last == "raises" {
        let what = args
            .named_child(1)
            .filter(|a| a.kind() != "keyword_argument");
        return what.is_some_and(|w| {
            let w = node_text(w, source);
            let root = w.split('.').next().unwrap_or(w);
            root != "self" && !names.own.contains(root) && !foreign.contains(root)
        });
    }
    let asserts = ["assert", "check", "verify", "expect"]
        .iter()
        .any(|w| last.to_ascii_lowercase().contains(w));
    // One of the class's own, which was looked at where it is.
    own && !last.starts_with("assert") || asserts && given(args, source, foreign, names)
}

/// Whether `text` makes a stand-in, or names one.
fn makes_stand_in(text: &str) -> bool {
    ["Mock", "mock", "patch", "autospec", "SimpleNamespace"]
        .iter()
        .any(|w| text.contains(w))
}

/// Functions of Python's own, whose value comes from what they are given.
fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "abs"
            | "all"
            | "any"
            | "bool"
            | "bytes"
            | "dict"
            | "enumerate"
            | "float"
            | "frozenset"
            | "getattr"
            | "hasattr"
            | "int"
            | "isinstance"
            | "issubclass"
            | "iter"
            | "len"
            | "list"
            | "map"
            | "max"
            | "min"
            | "next"
            | "object"
            | "range"
            | "repr"
            | "reversed"
            | "round"
            | "set"
            | "sorted"
            | "str"
            | "sum"
            | "super"
            | "tuple"
            | "type"
            | "zip"
            | "callable"
            | "dir"
            | "format"
            | "hash"
            | "id"
            | "open"
            | "vars"
            | "print"
    )
}

/// Whether something of `n` comes from outside the test.
fn given(n: Node<'_>, source: &str, foreign: &BTreeSet<String>, names: &Names<'_>) -> bool {
    let mut found = false;
    preorder(n, |c, _| {
        if found {
            return Visit::Skip;
        }
        match c.kind() {
            "identifier" => found |= names.given.contains(node_text(c, source)),
            "call" => {
                let f = c.child_by_field_name("function");
                let f = f.map_or("", |f| node_text(f, source).trim());
                let mut parts = f.split('.');
                let root = parts.next().unwrap_or(f);
                let own = root == "self" && parts.count() == 1;
                found |= !own
                    && root.starts_with(|c: char| c.is_alphabetic() || c == '_')
                    && !(is_builtin(root) && root == f)
                    && !names
                        .own
                        .contains(root.split(['(', '[']).next().unwrap_or(root))
                    && !foreign.contains(root)
                    && !makes_stand_in(f)
                    && !f.starts_with("super(");
            }
            _ => {}
        }
        Visit::Descend
    });
    found
}

fn identifiers<'s>(n: Node<'_>, source: &'s str) -> Vec<&'s str> {
    let mut out = Vec::new();
    preorder(n, |c, _| match c.kind() {
        "identifier" => {
            out.push(node_text(c, source));
            Visit::Skip
        }
        // `order.total = 3` sets no name.
        "attribute" | "subscript" => Visit::Skip,
        _ => Visit::Descend,
    });
    out
}

impl<'s> Names<'s> {
    fn set(&mut self, names: Vec<&'s str>, given: bool) {
        for n in names {
            let (to, from) = match given {
                true => (&mut self.given, &mut self.own),
                false => (&mut self.own, &mut self.given),
            };
            from.remove(n);
            to.insert(n);
        }
    }
}

/// The calls that are a statement of `body`, not in a block of it, by their
/// ids: only there does an override run the test above for sure, and with
/// nothing changed around it. None, if the override changes what checks:
/// `self.assertEqual = …`.
pub(crate) fn plain_calls(body: Node<'_>, source: &str) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    let mut w = body.walk();
    for s in body.named_children(&mut w) {
        if !matches!(s.kind(), "expression_statement" | "return_statement") {
            continue;
        }
        let Some(e) = s.named_child(0) else { continue };
        if e.kind() == "assignment" {
            let left = e.child_by_field_name("left");
            if left.is_some_and(|l| node_text(l, source).starts_with("self.assert")) {
                return BTreeSet::new();
            }
        } else if e.kind() == "call" {
            out.insert(e.id());
        }
    }
    out
}
