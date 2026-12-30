//! JavaScript: what a call of an `async` function gives when nobody awaits it.
//!
//! The rule: it is a promise, so it is truthy, defined, and no plain value,
//! whatever the function does. An assertion that says only that checks nothing.
//! This is said only where the name certainly means a function that the project
//! declares `async`: nothing else in its file has that name, the file that uses
//! it imports it from there and binds the name once, and nothing is mocked.
//! A variable stands for the promise where only such assertions name it.

use super::inert::{named, short};
use super::node_text;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeSet, HashMap};
use tree_sitter::Node;

fn is_async(f: Node<'_>) -> bool {
    let mut w = f.walk();
    f.children(&mut w).take(4).any(|c| c.kind() == "async")
}

fn is_closure(n: Node<'_>) -> bool {
    matches!(n.kind(), "arrow_function" | "function_expression")
}

/// The names that are `async` functions of the file and nothing else in it:
/// `load`, `Repo.load` for a method of a class or of an object. Whatever else
/// binds or sets the name (a parameter, another function) may be what is meant.
pub(crate) fn promising(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let (mut found, mut other) = (BTreeSet::new(), BTreeSet::new());
    if !source.contains("async") {
        return found;
    }
    let mut note = |name: String, sure: bool| {
        if !sure || !found.insert(name.clone()) {
            other.insert(name);
        }
    };
    preorder(root, |n, _| {
        let field = |f| n.child_by_field_name(f);
        let (names, sure) = match n.kind() {
            "function_declaration" => (field("name"), is_async(n)),
            "variable_declarator" => {
                let value = field("value");
                if let (Some(of), Some(v)) = (field("name"), value.filter(|v| v.kind() == "object"))
                {
                    members(node_text(of, source), v, source, &mut note);
                }
                let made = value.filter(|v| is_closure(*v));
                (field("name"), made.is_some_and(is_async))
            }
            "class_declaration" => {
                if let (Some(of), Some(body)) = (field("name"), field("body")) {
                    members(node_text(of, source), body, source, &mut note);
                }
                return Visit::Descend;
            }
            // `exports.load = async (n) => …`
            "assignment_expression" => {
                let value = field("right").filter(|v| is_closure(*v) && is_async(*v));
                let to = field("left").and_then(|l| short(l, source)).unwrap_or("");
                let name = to.strip_prefix("module.").unwrap_or(to);
                match name.strip_prefix("exports.").filter(|_| value.is_some()) {
                    Some(name) => {
                        note(name.to_string(), true);
                        return Visit::Descend;
                    }
                    None => (field("left"), false),
                }
            }
            "formal_parameters" | "import_clause" => (Some(n), false),
            "arrow_function" => (field("parameter"), false),
            _ => return Visit::Descend,
        };
        let Some(names) = names else {
            return Visit::Descend;
        };
        if sure && names.kind() == "identifier" {
            note(node_text(names, source).to_string(), true);
        } else {
            preorder(names, |i, _| {
                if matches!(
                    i.kind(),
                    "identifier" | "shorthand_property_identifier_pattern"
                ) {
                    note(node_text(i, source).to_string(), false);
                }
                Visit::Descend
            });
            // What is in them was read just now.
            if n.kind() == "formal_parameters" {
                return Visit::Skip;
            }
        }
        Visit::Descend
    });
    let of = |n: &str| n.split('.').next().unwrap_or("").to_string();
    found.retain(|n| !other.contains(n) && (!n.contains('.') || !other.contains(&of(n))));
    found
}

/// Of the names that a file imports, `imported`, and its own, those that a call
/// certainly means: with `vi.mock("./shop")` or `jest.spyOn(shop, "load")` none
/// of the former.
pub(super) fn certain(
    own: BTreeSet<String>,
    imported: &BTreeSet<String>,
    source: &str,
) -> BTreeSet<String> {
    let mocks = ["mock", "Mock", "spyOn", "stub"];
    match mocks.iter().any(|w| source.contains(w)) {
        true => own,
        false => own.union(imported).cloned().collect(),
    }
}

fn members(of: &str, body: Node<'_>, source: &str, note: &mut dyn FnMut(String, bool)) {
    for m in named(body) {
        let key = m.child_by_field_name("name");
        let key = key.or_else(|| m.child_by_field_name("key"));
        let key = key.or_else(|| m.child_by_field_name("property"));
        let is = match m.child_by_field_name("value") {
            Some(v) => is_closure(v) && is_async(v),
            None => m.kind() == "method_definition" && is_async(m),
        };
        if let Some(key) = key {
            note(format!("{of}.{}", node_text(key, source)), is);
        }
    }
}

/// What a variable of a test is given where it is declared, and how often it is
/// named: anywhere, and as what an assertion is about.
#[derive(Clone, Copy, Default)]
struct Held<'t> {
    value: Option<Node<'t>>,
    declared: usize,
    named: usize,
    asserted: usize,
}

/// The variables of the test that was asked about last, by its function.
#[derive(Default)]
pub(super) struct Variables<'t>(usize, HashMap<String, Held<'t>>);

impl<'t> Variables<'t> {
    fn read(&mut self, test: Node<'t>, source: &str) {
        if self.0 == test.id() {
            return;
        }
        *self = Self(test.id(), HashMap::new());
        preorder(test, |n, _| {
            if n.kind() == "variable_declarator"
                && let Some(name) = n.child_by_field_name("name")
                && name.kind() == "identifier"
            {
                let held = self
                    .1
                    .entry(node_text(name, source).to_string())
                    .or_default();
                held.declared += 1;
                held.value = n.child_by_field_name("value");
            } else if n.kind() == "identifier" {
                self.1
                    .entry(node_text(n, source).to_string())
                    .or_default()
                    .named += 1;
            } else if n.kind() == "call_expression"
                && let Some(f) = n.child_by_field_name("function")
                && ["assert", "expect"]
                    .iter()
                    .any(|a| node_text(f, source).starts_with(a))
                && let Some(first) = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0))
                && first.kind() == "identifier"
            {
                self.1
                    .entry(node_text(first, source).to_string())
                    .or_default()
                    .asserted += 1;
            }
            Visit::Descend
        });
    }

    fn one(&self, name: &str) -> Option<&Held<'t>> {
        self.1.get(name).filter(|h| h.declared == 1)
    }

    /// Whether `n` is a promise of one of `promising` that nobody awaits.
    fn is_promise(&self, n: Node<'_>, promising: &BTreeSet<String>, source: &str) -> bool {
        let mut n = super::rejected::bare(n);
        if n.kind() == "identifier" {
            let held = self.one(node_text(n, source));
            // Its declaration names it once.
            let held = held.filter(|h| h.named == h.asserted + 1);
            let Some(value) = held.and_then(|h| h.value) else {
                return false;
            };
            n = super::rejected::bare(value);
        }
        let Some(f) = n
            .child_by_field_name("function")
            .filter(|_| n.kind() == "call_expression")
        else {
            return false;
        };
        if f.kind() == "identifier" {
            return promising.contains(node_text(f, source));
        }
        let (Some(of), Some(method)) = (
            f.child_by_field_name("object").map(super::rejected::bare),
            f.child_by_field_name("property"),
        ) else {
            return false;
        };
        // `new Repo().load(1)`, or `repo` with `const repo = new Repo();`.
        let made = |n: Node<'_>| {
            let class = n.child_by_field_name("constructor")?;
            (n.kind() == "new_expression").then(|| node_text(class, source).to_string())
        };
        let own = short(of, source).unwrap_or("");
        let of = made(of).or_else(|| match self.1.get(own).filter(|h| h.declared > 0) {
            Some(_) => made(self.one(own)?.value?),
            None => Some(own.to_string()),
        });
        of.is_some_and(|of| promising.contains(&format!("{of}.{}", node_text(method, source))))
    }

    /// Whether the assertion `text`, of the function `callee`, says only what
    /// holds for each promise, and is about one that nobody awaits.
    pub(super) fn says_nothing(
        &mut self,
        test: Node<'t>,
        (assertion, callee): (Node<'t>, &str),
        promising: &BTreeSet<String>,
        source: &str,
    ) -> bool {
        let given = |n: Node<'t>| {
            n.child_by_field_name("arguments")
                .map(named)
                .unwrap_or_default()
        };
        // Of `expect(p).not.toBe(5)`: `not`, `toBe`; `p`; and `5`.
        let (words, about, other) = if callee.starts_with("expect(") {
            let words = callee
                .rsplit(')')
                .next()
                .unwrap_or("")
                .split('.')
                .map(str::trim);
            let filler = ["", "to", "be", "been", "is", "that", "deep", "a", "an"];
            let words: Vec<&str> = words.filter(|w| !filler.contains(w)).collect();
            let mut of = assertion;
            while let Some(inner) =
                (of.child_by_field_name("function")).or_else(|| of.child_by_field_name("object"))
            {
                if inner.kind() == "identifier" {
                    break;
                }
                of = inner;
            }
            let other = given(assertion)
                .first()
                .copied()
                .filter(|_| of != assertion);
            (words.join(" "), given(of).first().copied(), other)
        } else {
            let all = given(assertion);
            let word = callee.strip_prefix("assert.").unwrap_or(callee);
            (word.to_string(), all.first().copied(), all.get(1).copied())
        };
        let is_plain = |n: Node<'_>| {
            let n = super::rejected::bare(n);
            matches!(
                n.kind(),
                "number" | "string" | "true" | "false" | "null" | "undefined"
            ) || short(n, source).is_some_and(|t| t == "undefined" || t.parse::<f64>().is_ok())
        };
        let holds = match &*words {
            "assert" | "ok" | "isOk" | "exists" | "isDefined" | "isNotNull" | "exist"
            | "toBeTruthy" | "toBeDefined" | "not toBeNull" | "not toBeUndefined"
            | "not toBeFalsy" | "not null" | "not undefined" | "not false" => true,
            "notEqual" | "notStrictEqual" | "notDeepEqual" | "notDeepStrictEqual" | "not toBe"
            | "not toEqual" | "not toStrictEqual" | "not equal" | "not eql" | "not eq" => {
                other.is_some_and(is_plain)
            }
            _ => false,
        };
        about.is_some_and(|n| holds && self.gives(test, n, promising, source))
    }

    /// Whether `n` in `test` is a promise that nobody awaits.
    pub(super) fn gives(
        &mut self,
        test: Node<'t>,
        n: Node<'_>,
        promising: &BTreeSet<String>,
        source: &str,
    ) -> bool {
        if promising.is_empty() {
            return false;
        }
        self.read(test, source);
        self.is_promise(n, promising, source)
    }
}
