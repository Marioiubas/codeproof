//! What of a Python test is its own: whether nothing of the code can run in
//! a function that takes the place of one, or in a value it gives back.
//!
//! Each name in it has to be known: a parameter, a variable of its own, a
//! builtin, something of the standard library, a class, or something of the
//! test for which the same holds. `real(i)` with `real = service.get` is
//! not, and no more is a call of anything not known.

use super::super::node_text;
use super::super::stand_in::{Kind, LOCAL};
use super::{Bound, DEEP, FileStandIns, Scope, is_class_name};
use crate::walk::{Visit, preorder};
use std::collections::BTreeSet;
use std::rc::Rc;
use tree_sitter::Node;

/// Builtins that run nothing they are not given.
pub(super) const BUILTINS: &[&str] = &[
    "abs",
    "all",
    "any",
    "bool",
    "bytes",
    "dict",
    "enumerate",
    "filter",
    "float",
    "frozenset",
    "hash",
    "id",
    "int",
    "isinstance",
    "iter",
    "len",
    "list",
    "map",
    "max",
    "min",
    "next",
    "object",
    "print",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
    "type",
    "zip",
];

/// Methods of text, which no class of the code is likely to have.
const OF_TEXT: &[&str] = &[
    "casefold",
    "decode",
    "encode",
    "endswith",
    "join",
    "lower",
    "lstrip",
    "removeprefix",
    "removesuffix",
    "replace",
    "rsplit",
    "rstrip",
    "split",
    "splitlines",
    "startswith",
    "strip",
    "title",
    "upper",
    "zfill",
];

fn is_one_value(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "integer" | "float" | "string" | "true" | "false" | "none" | "concatenated_string"
    )
}

/// The names that are set within `n`: parameters, variables, what a loop, a
/// `with` or an `except` names, functions.
fn set_within<'s>(n: Node<'_>, source: &'s str) -> BTreeSet<&'s str> {
    let mut out = BTreeSet::new();
    let mut shared = Vec::new();
    let all = |n: Node<'_>, out: &mut BTreeSet<&'s str>| {
        preorder(n, |n, _| match n.kind() {
            "identifier" => {
                out.insert(node_text(n, source).trim());
                Visit::Skip
            }
            "attribute" | "subscript" | "type" => Visit::Skip,
            _ => Visit::Descend,
        });
    };
    preorder(n, |n, _| {
        let set = match n.kind() {
            "parameters" | "lambda_parameters" => {
                let mut w = n.walk();
                for p in n.named_children(&mut w) {
                    all(p.child_by_field_name("name").unwrap_or(p), &mut out);
                }
                None
            }
            "assignment" | "for_statement" | "for_in_clause" | "augmented_assignment" => {
                n.child_by_field_name("left")
            }
            "named_expression" | "function_definition" | "class_definition" => {
                n.child_by_field_name("name")
            }
            "as_pattern_target" => Some(n),
            "nonlocal_statement" | "global_statement" => {
                shared.push(n);
                None
            }
            _ => None,
        };
        if let Some(s) = set {
            all(s, &mut out);
        }
        Visit::Descend
    });
    let mut not = BTreeSet::new();
    for s in shared {
        all(s, &mut not);
    }
    out.retain(|n| !not.contains(n));
    out
}

/// What is known of the names around the node that is judged.
struct Around<'a, 't, 's> {
    scope: &'a Scope<'t, 's>,
    at: usize,
    depth: usize,
    /// Set within it.
    set: BTreeSet<&'s str>,
    /// Those of them that only hold data: `out = []`.
    data: BTreeSet<&'s str>,
    /// The functions it defines, itself included.
    functions: BTreeSet<&'s str>,
    /// `self` is one of the test's own classes.
    of_own: bool,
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
        if depth > DEEP {
            return None;
        }
        if is_one_value(n) && !node_text(n, self.source).contains('{') {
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
        let mut around = Around {
            scope,
            at,
            depth,
            set: set_within(n, source),
            data: BTreeSet::new(),
            functions: BTreeSet::new(),
            of_own: n.kind() == "class_definition" && !self.is_of_code(n, 0),
        };
        if n.kind() == "class_definition" && !around.of_own {
            return None;
        }
        // Asked for once a function, not in the walk.
        if matches!(n.kind(), "class_definition" | "function_definition")
            && let Some(above) = n.parent().filter(|p| p.kind() == "decorated_definition")
        {
            let mut w = above.walk();
            let mut all = above.named_children(&mut w);
            if !all.all(|d| d.kind() != "decorator" || self.is_known_decorator(d)) {
                return None;
            }
        }
        preorder(n, |c, _| {
            if matches!(c.kind(), "function_definition" | "class_definition")
                && let Some(name) = c.child_by_field_name("name")
            {
                around.functions.insert(node_text(name, source).trim());
            }
            if c.kind() == "assignment"
                && let (Some(l), Some(r)) = (
                    c.child_by_field_name("left"),
                    c.child_by_field_name("right"),
                )
                && l.kind() == "identifier"
                && self.is_data(r)
            {
                around.data.insert(node_text(l, source).trim());
            }
            Visit::Descend
        });
        let mut steady = n.kind() != "class_definition";
        let mut ok = true;
        // The function of the call that is read, and the names of members.
        let mut called = usize::MAX;
        let mut skip: BTreeSet<usize> = BTreeSet::new();
        preorder(n, |c, _| {
            if skip.remove(&c.id()) {
                return Visit::Skip;
            }
            let is_called = called == c.id();
            let says = match c.kind() {
                "type" | "comment" => return Visit::Skip,
                // What it makes of a function is not known, but for these.
                "decorator" => match self.is_known_decorator(c) {
                    true => return Visit::Skip,
                    false => None,
                },
                "nonlocal_statement" | "global_statement" => {
                    steady = false;
                    return Visit::Skip;
                }
                "import_statement" | "import_from_statement" => None,
                "call" => {
                    let f = c.child_by_field_name("function");
                    called = f.map_or(called, |f| f.id());
                    if f.is_some_and(|f| self.code.contains(self.roots.of(f, source))) {
                        let mut made = self.made.borrow_mut();
                        made.add(c);
                        made.since = made.since.min(c.end_byte());
                    }
                    return Visit::Descend;
                }
                "keyword_argument" => {
                    skip.extend(c.child_by_field_name("name").map(|n| n.id()));
                    return Visit::Descend;
                }
                "attribute" => {
                    let mut of = c;
                    while let Some(o) = of
                        .child_by_field_name("object")
                        .filter(|_| of.kind() == "attribute")
                    {
                        of = o;
                    }
                    skip.extend(c.child_by_field_name("attribute").map(|n| n.id()));
                    let name = c
                        .child_by_field_name("attribute")
                        .map_or("", |a| node_text(a, source).trim());
                    match of.kind() {
                        "identifier" => {
                            let says =
                                self.member(node_text(of, source).trim(), name, is_called, &around);
                            match says {
                                Some(s) => {
                                    steady &= s;
                                    return Visit::Skip;
                                }
                                None => None,
                            }
                        }
                        // `User(1).name` is of the code, called or not,
                        // `"".join(x)` not.
                        "call" => {
                            let f = of.child_by_field_name("function");
                            let root = self.roots.of(f.unwrap_or(of), source);
                            match self.code.contains(root) {
                                true => None,
                                false => return Visit::Descend,
                            }
                        }
                        _ => return Visit::Descend,
                    }
                }
                "identifier" => self.name(c, is_called, &around),
                _ if is_called => None,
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

    /// Whether a decorator leaves a function what it is: one of Python's own.
    fn is_known_decorator(&self, n: Node<'t>) -> bool {
        let Some(d) = n.named_child(0) else {
            return false;
        };
        let root = self.roots.of(d, self.source);
        matches!(root, "classmethod" | "property" | "staticmethod")
            || node_text(d, self.source).trim().ends_with(".setter")
            || (self.imports.contains_key(root)
                && !self.code.contains(root)
                && !self.of_tests.contains(root))
    }

    /// Whether a value is one that nothing can change: a number, a text, a
    /// member of an enumeration, but no list and no object.
    pub(super) fn is_fixed(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        depth: usize,
    ) -> bool {
        if depth > DEEP {
            return false;
        }
        let all = |n: Node<'t>| {
            let mut w = n.walk();
            let mut all = n.named_children(&mut w);
            all.all(|c| self.is_fixed(c, scope, at, depth + 1))
        };
        let text = |n: Node<'_>| node_text(n, self.source).trim();
        match n.kind() {
            "comparison_operator" | "not_operator" | "ellipsis" | "comment" => true,
            "tuple"
            | "expression_list"
            | "unary_operator"
            | "binary_operator"
            | "parenthesized_expression" => all(n),
            "identifier" if is_class_name(text(n)) => true,
            "identifier" => match self.bound(n, scope, at) {
                Some((when, Bound::Is(v))) => self.is_fixed(*v, scope, *when, depth + 1),
                Some(_) => false,
                None if scope.params.contains(text(n)) => false,
                None => self
                    .vars
                    .get(text(n))
                    .is_some_and(|v| self.is_fixed(*v, &Scope::default(), 0, depth + 1)),
            },
            // `Status.OK`
            "attribute" => n
                .child_by_field_name("object")
                .map(|o| o.child_by_field_name("attribute").unwrap_or(o))
                .is_some_and(|o| is_class_name(text(o))),
            "call" => {
                let Some(f) = n.child_by_field_name("function") else {
                    return false;
                };
                let name = f.child_by_field_name("attribute").unwrap_or(f);
                matches!(
                    text(name),
                    "Decimal"
                        | "Fraction"
                        | "Path"
                        | "PurePath"
                        | "UUID"
                        | "bool"
                        | "bytes"
                        | "date"
                        | "datetime"
                        | "encode"
                        | "float"
                        | "format"
                        | "frozenset"
                        | "int"
                        | "len"
                        | "round"
                        | "str"
                        | "time"
                        | "timedelta"
                )
            }
            _ => is_one_value(n),
        }
    }

    /// Something written out, or made by a builtin or the standard library.
    fn is_data(&self, n: Node<'t>) -> bool {
        match n.kind() {
            "list"
            | "dictionary"
            | "set"
            | "tuple"
            | "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension" => true,
            "call" => {
                let Some(f) = n.child_by_field_name("function") else {
                    return false;
                };
                let root = self.roots.of(f, self.source);
                BUILTINS.contains(&root) && f.kind() == "identifier"
                    || (self.imports.contains_key(root)
                        && !self.code.contains(root)
                        && !self.of_tests.contains(root))
            }
            _ => is_one_value(n),
        }
    }

    /// Whether a class of the tests extends one of the code.
    pub(super) fn is_of_code(&self, class: Node<'t>, depth: usize) -> bool {
        let Some(bases) = class.child_by_field_name("superclasses") else {
            return false;
        };
        if depth > DEEP {
            return true;
        }
        let mut found = false;
        preorder(bases, |n, _| {
            if n.kind() == "identifier" {
                let name = node_text(n, self.source).trim();
                found |= self.code.contains(name)
                    || self.of_tests.contains(name)
                    || self
                        .classes
                        .get(name)
                        .is_some_and(|c| c.id() != class.id() && self.is_of_code(*c, depth + 1));
            }
            if found { Visit::Stop } else { Visit::Descend }
        });
        found
    }

    fn name(&self, n: Node<'t>, called: bool, around: &Around<'_, 't, 's>) -> Option<bool> {
        let name = node_text(n, self.source).trim();
        if around.set.contains(name) {
            // A function in it is read with it, any other is not known.
            return (!called || around.functions.contains(name)).then_some(true);
        }
        let deeper = around.depth + 1;
        if let Some((when, held)) = self.bound(n, around.scope, around.at) {
            return match held {
                Bound::Is(v) => {
                    self.keeps(*v, around.scope, *when);
                    self.held(*v, around.scope, *when, called, deeper)
                }
                Bound::Other => {
                    let own = around.scope.local(name, *when);
                    let mock = around.scope.index.is_open(&own).is_some();
                    (!called || mock).then_some(false)
                }
                _ => None,
            };
        }
        if around.scope.params.contains(name) {
            let mock = around
                .scope
                .index
                .is_open(&format!("{LOCAL}{name}"))
                .is_some();
            return (!called || mock).then_some(false);
        }
        let empty = Scope::default();
        if let Some(f) = self.functions.get(name).or_else(|| self.classes.get(name)) {
            return self.own(*f, &empty, 0, deeper);
        }
        if let Some(v) = self.vars.get(name) {
            self.keeps(*v, &empty, 0);
            return self.held(*v, &empty, 0, called, deeper);
        }
        if self.code.contains(name) {
            return is_class_name(name).then_some(true);
        }
        if self.of_tests.contains(name) {
            return (!called || is_class_name(name)).then_some(false);
        }
        // `from shop.service import *` may have brought any but Python's own.
        let error = ["Error", "Exception", "Warning", "Exit", "Interrupt"];
        let known = BUILTINS.contains(&name)
            || self.imports.contains_key(name)
            || is_class_name(name) && (!self.stars || error.iter().any(|e| name.ends_with(e)));
        (known || !called).then_some(known)
    }

    /// A variable holds `v` from `at` on: what can be changed, the code may
    /// change from there.
    fn keeps(&self, v: Node<'t>, scope: &Scope<'t, 's>, at: usize) {
        if !self.is_fixed(v, scope, at, 0) && !matches!(v.kind(), "lambda") {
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
        let steady = self.own(v, scope, at, depth)?;
        match v.kind() {
            "lambda" | "function_definition" | "class_definition" => Some(steady),
            _ if is_one_value(v) => Some(true),
            // What it makes is called: only a mock is known to run nothing.
            "call" if called => self.kind_of_mock(v, scope, at).map(|_| false),
            "identifier" | "attribute" => Some(steady),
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
        if matches!(root, "self" | "cls") {
            return (around.of_own || !called).then_some(false);
        }
        if around.set.contains(root) {
            let own = !called || OF_TEXT.contains(&name) || around.data.contains(root);
            return own.then_some(true);
        }
        let deeper = around.depth + 1;
        // One the code made has the code's methods.
        let of = |v: Node<'t>, scope: &Scope<'t, 's>, at: usize| {
            self.own(v, scope, at, deeper)?;
            let own = self.is_data(v)
                || self.kind_of_mock(v, scope, at).is_some()
                || v.kind() == "class_definition";
            own.then_some(false)
        };
        let held = around.scope.locals.get(root).and_then(|all| {
            let i = all.partition_point(|(when, _)| *when <= around.at);
            all.get(i.checked_sub(1)?)
        });
        if let Some((when, held)) = held {
            return match held {
                Bound::Is(v) => of(*v, around.scope, *when),
                Bound::Other => {
                    let own = around.scope.local(root, *when);
                    around.scope.index.is_open(&own).map(|_| false)
                }
                _ => None,
            };
        }
        if around.scope.params.contains(root) {
            return None;
        }
        let known = self.vars.get(root).or_else(|| self.classes.get(root));
        if let Some(v) = known {
            return of(*v, &Scope::default(), 0);
        }
        // `raise shop.errors.Denied()`, `shop.auth.LIMIT`.
        if self.code.contains(root) || self.of_tests.contains(root) {
            self.made.borrow_mut().of_class |= !called;
            return is_class_name(name).then_some(true);
        }
        (self.imports.contains_key(root) || BUILTINS.contains(&root)).then_some(true)
    }

    /// What the `side_effect` of a mock makes of it: `None` where the code
    /// may run in it.
    pub(super) fn does(
        &self,
        n: Node<'t>,
        scope: &Scope<'t, 's>,
        at: usize,
        depth: usize,
    ) -> Option<Kind> {
        if depth > DEEP {
            return None;
        }
        let kind = |steady: bool| match steady {
            true => Kind::Whole,
            false => Kind::Fake,
        };
        let name = |n: Node<'t>| {
            let of = n.child_by_field_name("attribute").unwrap_or(n);
            node_text(of, self.source).trim()
        };
        match n.kind() {
            "none" => Some(Kind::Whole),
            // An error, or its class, is raised, wherever it comes from.
            "identifier" | "attribute" if is_class_name(name(n)) => Some(Kind::Whole),
            "call"
                if n.child_by_field_name("function")
                    .is_some_and(|f| is_class_name(name(f))) =>
            {
                Some(Kind::Whole)
            }
            // One after the other: which, says how often it was called.
            "list" | "tuple" => self.own(n, scope, at, depth + 1).map(|_| Kind::Whole),
            "lambda" | "function_definition" => self.own(n, scope, at, depth + 1).map(kind),
            "parenthesized_expression" => self.does(n.named_child(0)?, scope, at, depth + 1),
            "identifier" => {
                if let Some((when, held)) = self.bound(n, scope, at) {
                    return match held {
                        Bound::Is(v) => self.does(*v, scope, *when, depth + 1),
                        _ => None,
                    };
                }
                if scope.params.contains(name(n)) {
                    return None;
                }
                let known = self
                    .functions
                    .get(name(n))
                    .or_else(|| self.vars.get(name(n)));
                self.does(*known?, &Scope::default(), 0, depth + 1)
            }
            "attribute" => match self.of_self(n, scope) {
                Some(m) => self.does(m, scope, at, depth + 1),
                None => self.own(n, scope, at, depth + 1).map(|_| Kind::Fake),
            },
            "call" => self.own(n, scope, at, depth + 1).map(|_| Kind::Fake),
            _ => None,
        }
    }

    /// `self._fake`: the method or attribute of the class it is in.
    pub(super) fn of_self(&self, n: Node<'t>, scope: &Scope<'t, 's>) -> Option<Node<'t>> {
        let of = node_text(n.child_by_field_name("object")?, self.source).trim();
        let name = node_text(n.child_by_field_name("attribute")?, self.source).trim();
        match matches!(of, "self" | "cls") {
            true => {
                let class = scope.class?;
                self.has(&self.methods, class, name)
                    .or_else(|| self.has(&self.attributes, class, name))
            }
            false => {
                let class = self.classes.get(of)?;
                self.has(&self.methods, class.start_byte(), name)
            }
        }
    }
}
