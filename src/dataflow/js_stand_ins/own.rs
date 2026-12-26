//! What of a JavaScript test is its own: whether nothing of the code can run
//! in a function that takes the place of one, or in a value it gives back.
//! The rule is that of the Python one: each name in it has to be known.

use super::super::node_text;
use super::super::stand_in::{Kind, LOCAL};
use super::{Bound, DEEP, FileStandIns, Scope, bare, is_function};
use crate::walk::{Visit, preorder};
use std::collections::BTreeSet;
use std::rc::Rc;
use tree_sitter::Node;

/// What the language and its hosts have that runs nothing it is not given.
const GLOBALS: &[&str] = &[
    "Array",
    "BigInt",
    "Boolean",
    "Buffer",
    "Date",
    "Error",
    "Infinity",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Promise",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "clearTimeout",
    "console",
    "document",
    "isNaN",
    "parseFloat",
    "parseInt",
    "performance",
    "queueMicrotask",
    "setImmediate",
    "setTimeout",
    "structuredClone",
    "undefined",
];

/// The tools of a test.
const TOOLS: &[&str] = &[
    "expect", "jasmine", "jest", "sandbox", "sinon", "td", "vi", "vitest",
];

/// Methods of text, which no class of the code is likely to have.
const OF_TEXT: &[&str] = &[
    "endsWith",
    "includes",
    "join",
    "padEnd",
    "padStart",
    "replace",
    "slice",
    "split",
    "startsWith",
    "toFixed",
    "toLowerCase",
    "toString",
    "toUpperCase",
    "trim",
];

fn is_one_value(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "number" | "string" | "true" | "false" | "null" | "undefined" | "regex"
    )
}

fn is_class_name(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

/// Whether a call of `name` is one a test makes of its tools or the language,
/// and not of what it tests.
pub(super) fn is_no_code(name: &str) -> bool {
    GLOBALS.contains(&name) || TOOLS.contains(&name) || matches!(name, "assert" | "mock" | "t")
}

struct Around<'a, 't, 's> {
    scope: &'a Scope<'t, 's>,
    at: usize,
    depth: usize,
    /// Set within it: parameters, variables, functions.
    set: BTreeSet<&'s str>,
    /// Those of them that only hold data: `const out = []`.
    data: BTreeSet<&'s str>,
    functions: BTreeSet<&'s str>,
}

impl<'t, 's> FileStandIns<'t, 's> {
    /// Whether nothing of the code runs in `n`, a function or a value:
    /// `Some(true)` when it is always the same, `Some(false)` when it may
    /// depend on what was done before.
    pub(super) fn own(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        depth: usize,
    ) -> Option<bool> {
        let n = bare(n);
        if depth > DEEP {
            return None;
        }
        if is_one_value(n) {
            return Some(true);
        }
        if let Some((known, made)) = self.owns.borrow().get(&n.id()) {
            self.made.borrow_mut().join(made);
            return *known;
        }
        // For one that calls itself.
        let none = (Some(true), Rc::default());
        self.owns.borrow_mut().insert(n.id(), none);
        let outer = self.made.take();
        let found = self.judge(n, scope, at, depth);
        let made = Rc::new(self.made.replace(outer));
        self.made.borrow_mut().join(&made);
        self.owns.borrow_mut().insert(n.id(), (found, made));
        found
    }

    fn judge(&self, n: Node<'t>, scope: &Scope<'t, 's>, at: usize, depth: usize) -> Option<bool> {
        let source = self.source;
        let text = |n: Node<'_>| node_text(n, source).trim();
        let mut around = Around {
            scope,
            at,
            depth,
            set: BTreeSet::new(),
            data: BTreeSet::new(),
            functions: BTreeSet::new(),
        };
        preorder(n, |c, _| {
            let set = match c.kind() {
                "variable_declarator" => {
                    let name = c.child_by_field_name("name");
                    if let (Some(name), Some(value)) = (name, c.child_by_field_name("value")) {
                        if is_function(bare(value)) {
                            around.functions.insert(text(name));
                        } else if self.is_data(value) {
                            around.data.insert(text(name));
                        }
                    }
                    name
                }
                "function_declaration" => {
                    let name = c.child_by_field_name("name");
                    around.functions.extend(name.map(text));
                    name
                }
                "catch_clause" => c.child_by_field_name("parameter"),
                "for_in_statement" => c.child_by_field_name("left"),
                _ if is_function(c) => c
                    .child_by_field_name("parameters")
                    .or_else(|| c.child_by_field_name("parameter")),
                _ => None,
            };
            if let Some(s) = set {
                let all = super::unpacked(s, source);
                around.set.extend(all.into_iter().map(|(_, local)| local));
            }
            Visit::Descend
        });
        let mut steady = true;
        let mut ok = true;
        let mut called = usize::MAX;
        preorder(n, |c, _| {
            let is_called = called == c.id();
            let says = match c.kind() {
                "type_annotation" | "type_arguments" | "type_parameters" | "comment" => {
                    return Visit::Skip;
                }
                "call_expression" => {
                    called = c.child_by_field_name("function").map_or(called, |f| f.id());
                    return Visit::Descend;
                }
                "new_expression" => {
                    if self.code.contains(self.root(c)) {
                        let mut made = self.made.borrow_mut();
                        made.add(c);
                        made.since = made.since.min(c.end_byte());
                    }
                    return Visit::Descend;
                }
                "assignment_expression"
                | "update_expression"
                | "augmented_assignment_expression" => {
                    let of = c
                        .child_by_field_name("left")
                        .or_else(|| c.child_by_field_name("argument"));
                    steady &= of.is_some_and(|o| around.set.contains(text(o)));
                    return Visit::Descend;
                }
                "this" => Some(false),
                "super" | "import" => None,
                "member_expression" => {
                    let mut of = c;
                    while let Some(o) = of.child_by_field_name("object").filter(|_| {
                        matches!(of.kind(), "member_expression" | "subscript_expression")
                    }) {
                        of = bare(o);
                    }
                    let name = c.child_by_field_name("property").map_or("", text);
                    match of.kind() {
                        "identifier" => match self.member(text(of), name, is_called, &around) {
                            Some(s) => {
                                steady &= s;
                                return Visit::Skip;
                            }
                            None => None,
                        },
                        "this" if is_called => None,
                        // `new Service().get`, called or not
                        "call_expression" | "new_expression" => {
                            let root = self.root(of);
                            match self.code.contains(root) {
                                true => None,
                                false => return Visit::Descend,
                            }
                        }
                        _ => return Visit::Descend,
                    }
                }
                "identifier" | "shorthand_property_identifier" => self.name(c, is_called, &around),
                _ if is_called && !is_function(bare(c)) => None,
                _ => return Visit::Descend,
            };
            match says {
                Some(s) => {
                    steady &= s;
                    Visit::Skip
                }
                None => {
                    ok = false;
                    Visit::Stop
                }
            }
        });
        ok.then_some(steady)
    }

    /// The name that an expression begins with.
    pub(super) fn root(&self, n: Node<'t>) -> &'s str {
        let mut n = bare(n);
        // The calls of a chain begin at one place, and with one name.
        let at = n.start_byte();
        let links = matches!(n.kind(), "call_expression" | "member_expression");
        if let Some((_, end)) = self.rooted.get().filter(|(last, _)| links && *last == at) {
            return &self.source[at..end];
        }
        while let Some(o) = match n.kind() {
            "member_expression" | "subscript_expression" => n.child_by_field_name("object"),
            "call_expression" => n.child_by_field_name("function"),
            "new_expression" => n.child_by_field_name("constructor"),
            _ => None,
        } {
            n = bare(o);
        }
        let root = match n.kind() {
            "identifier" => node_text(n, self.source).trim(),
            _ => "",
        };
        if links {
            // In brackets it begins elsewhere, and is asked for again.
            if n.start_byte() == at {
                self.rooted.set(Some((at, at + root.len())));
            }
        }
        root
    }

    /// Whether a value is one that nothing can change: a number, a text, a
    /// member of an enumeration, but no array and no object.
    pub(super) fn is_fixed(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        depth: usize,
    ) -> bool {
        let n = bare(n);
        if depth > DEEP {
            return false;
        }
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        let side = |f| {
            let of = n.child_by_field_name(f);
            of.is_none_or(|c| self.is_fixed(c, scope, at, depth + 1))
        };
        match n.kind() {
            "template_string" | "unary_expression" => true,
            "binary_expression" => side("left") && side("right"),
            "ternary_expression" => side("consequence") && side("alternative"),
            "identifier" if is_class_name(text(n)) => true,
            "identifier" => match self.bound(n, scope, at) {
                Some((when, Bound::Is(v))) => self.is_fixed(*v, scope, *when, depth + 1),
                Some(_) => false,
                None => self
                    .vars
                    .get(text(n))
                    .is_some_and(|v| self.is_fixed(*v, &Scope::default(), 0, depth + 1)),
            },
            // `Status.OK`
            "member_expression" => n
                .child_by_field_name("object")
                .map(|o| o.child_by_field_name("property").unwrap_or(o))
                .is_some_and(|o| is_class_name(text(o))),
            // An error is thrown as it is.
            "new_expression" => n
                .child_by_field_name("constructor")
                .is_some_and(|c| text(c).ends_with("Error")),
            _ => is_one_value(n),
        }
    }

    /// Something written out, or made by the language or a tool of the test.
    fn is_data(&self, n: Node<'t>) -> bool {
        let n = bare(n);
        match n.kind() {
            "array" | "object" | "template_string" => true,
            "call_expression" | "new_expression" => {
                let root = self.root(n);
                GLOBALS.contains(&root) || TOOLS.contains(&root)
            }
            _ => is_one_value(n),
        }
    }

    fn name(&self, n: Node<'t>, called: bool, around: &Around<'_, 't, 's>) -> Option<bool> {
        let name = node_text(n, self.source).trim();
        if around.set.contains(name) {
            return (!called || around.functions.contains(name)).then_some(true);
        }
        let deeper = around.depth + 1;
        let held = around.scope.locals.get(name).and_then(|all| {
            let i = all.partition_point(|(when, _)| *when <= around.at);
            all.get(i.checked_sub(1)?)
        });
        if let Some((when, held)) = held {
            return match held {
                Bound::Is(v) => {
                    self.keeps(*v, around.scope, *when);
                    self.held(*v, around.scope, *when, called, deeper)
                }
                Bound::Other => {
                    let own = super::local(name, *when);
                    let mock = around.scope.index.is_open(&own).is_some();
                    (!called || mock).then_some(false)
                }
                _ => None,
            };
        }
        let known = self.functions.get(name).or_else(|| self.vars.get(name));
        if let Some(v) = known {
            self.keeps(*v, &Scope::default(), 0);
            return self.held(*v, &Scope::default(), 0, called, deeper);
        }
        if self.code.contains(name) {
            return (!called && is_class_name(name)).then_some(true);
        }
        let known = is_no_code(name) || is_class_name(name);
        (known || !called).then_some(known)
    }

    /// A variable holds `v` from `at` on: what can be changed, the code may
    /// change from there.
    fn keeps(&self, v: Node<'t>, scope: &Scope<'t, 's>, at: usize) {
        if !is_function(bare(v)) && !self.is_fixed(v, scope, at, 0) {
            let mut made = self.made.borrow_mut();
            made.since = made.since.min(at);
        }
    }

    /// For a variable that holds `v`.
    fn held(
        &self,
        v: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        called: bool,
        depth: usize,
    ) -> Option<bool> {
        let v = bare(v);
        let steady = self.own(v, scope, at, depth)?;
        match v.kind() {
            _ if is_function(v) || v.kind() == "class_declaration" => Some(steady),
            _ if is_one_value(v) => Some(true),
            // What it makes is called: only a mock is known to run nothing.
            "call_expression" if called => self.kind_of_mock(v, scope, at).map(|_| false),
            "identifier" | "member_expression" => Some(steady),
            _ => Some(false),
        }
    }

    /// `root.….name` within what is judged.
    fn member(
        &self,
        root: &'s str,
        name: &'s str,
        called: bool,
        around: &Around<'_, 't, 's>,
    ) -> Option<bool> {
        if around.set.contains(root) {
            let own = !called || OF_TEXT.contains(&name) || around.data.contains(root);
            return own.then_some(true);
        }
        let deeper = around.depth + 1;
        let of = |v: Node<'t>, scope: &Scope<'t, 's>, at: usize| {
            self.own(v, scope, at, deeper)?;
            self.is_data(v).then_some(false)
        };
        let held = around.scope.locals.get(root).and_then(|all| {
            let i = all.partition_point(|(when, _)| *when <= around.at);
            all.get(i.checked_sub(1)?)
        });
        if let Some((when, held)) = held {
            return match held {
                Bound::Is(v) => of(*v, around.scope, *when),
                Bound::Other => {
                    let own = super::local(root, *when);
                    around.scope.index.is_open(&own).map(|_| false)
                }
                _ => None,
            };
        }
        if let Some(v) = self.vars.get(root) {
            return of(*v, &Scope::default(), 0);
        }
        if self.code.contains(root) {
            self.made.borrow_mut().of_class |= !called;
            return (!called && is_class_name(name)).then_some(true);
        }
        // `jest.requireActual("./auth").verify`
        let real = name.contains("Actual") || name.contains("Original");
        (is_no_code(root) && !real).then_some(true)
    }

    /// What a function that a mock runs makes of it: `None` where the code
    /// may run in it.
    pub(super) fn does(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        depth: usize,
    ) -> Option<Kind> {
        let n = bare(n);
        if depth > DEEP {
            return None;
        }
        if is_function(n) {
            let steady = self.own(n, scope, at, depth)?;
            return Some(if steady { Kind::Whole } else { Kind::Fake });
        }
        match n.kind() {
            "identifier" => {
                let name = node_text(n, self.source).trim();
                if let Some((when, held)) = self.bound(n, scope, at) {
                    return match held {
                        Bound::Is(v) => self.does(*v, scope, *when, depth + 1),
                        _ => scope
                            .index
                            .is_open(&format!("{LOCAL}{name}@{when}"))
                            .map(|_| Kind::Fake),
                    };
                }
                let known = self.functions.get(name).or_else(|| self.vars.get(name));
                self.does(*known?, &Scope::default(), 0, depth + 1)
            }
            // `store.get`
            "member_expression" => self.own(n, scope, at, depth + 1).map(|_| Kind::Fake),
            "call_expression" => self.kind_of_mock(n, scope, at).map(|_| Kind::Fake),
            _ if is_one_value(n) || n.kind() == "object" => {
                self.own(n, scope, at, depth + 1).map(|_| Kind::Whole)
            }
            _ => None,
        }
    }
}
