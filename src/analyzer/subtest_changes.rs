//! Which names a file of tests declares and where each is known, and what the
//! file changes that is none of its own.
//!
//! A name belongs to the innermost function or block that declares it, so that
//! the `g` of one test is not that of another. What is no name of the tests
//! (`price.notify = check`, `globalThis.fetch = …`) can be reached by whatever
//! is tested, so where a file changes such a thing it is not known whether a
//! subtest that runs tested code checks something. What goes in is known to do
//! nothing when it is plain data: `config.limit = 4`. What is changed under a
//! name of the tests is read in `subtest_held`.

use super::inert::{Span, callee, is_closure, named, span};
use crate::language::Language;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// The scope of what is declared outside of every function.
pub(super) const FILE: Span = (0, usize::MAX);

/// Spans of which one can be inside another, in order.
#[derive(Default)]
pub(super) struct Nested {
    all: Vec<Span>,
    /// The place of the one around each.
    around: Vec<Option<usize>>,
}

impl Nested {
    pub fn new(mut all: Vec<Span>) -> Self {
        all.sort_unstable_by_key(|s| (s.0, std::cmp::Reverse(s.1)));
        all.dedup();
        let mut around = Vec::with_capacity(all.len());
        let mut open: Vec<usize> = Vec::new();
        for (i, s) in all.iter().enumerate() {
            while open.last().is_some_and(|o| all[*o].1 <= s.0) {
                open.pop();
            }
            around.push(open.last().copied());
            open.push(i);
        }
        Nested { all, around }
    }

    /// The innermost one that begins at `from` or before it and ends at `to`
    /// or later.
    pub fn innermost(&self, from: usize, to: usize) -> Option<Span> {
        let mut at = self.all.partition_point(|s| s.0 <= from).checked_sub(1);
        while let Some(i) = at {
            if to <= self.all[i].1 {
                return Some(self.all[i]);
            }
            at = self.around[i];
        }
        None
    }
}

/// The changes that the source of a file makes.
#[derive(Default)]
pub(super) struct Changes<'s> {
    /// The functions and blocks around the node that is read.
    open: Vec<Span>,
    /// Those that declare a name: as they are met, and then in order.
    met: HashMap<&'s str, Vec<Span>>,
    scopes: HashMap<&'s str, Nested>,
    /// The names that are declared anywhere, and those of parameters by the
    /// functions that have them.
    declared: HashSet<&'s str>,
    methods: HashSet<&'s str>,
    parameters: HashSet<(usize, &'s str)>,
    /// Python: `global gateway`.
    outer: HashSet<(usize, &'s str)>,
    /// Where a name is changed; in the end those that the file declares not.
    reached: Vec<(&'s str, usize)>,
}

fn text<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    source.get(n.byte_range()).unwrap_or("")
}

fn is_function(n: Node<'_>) -> bool {
    n.is_named()
        && matches!(
            n.kind(),
            "function_declaration"
                | "generator_function_declaration"
                | "function_expression"
                | "generator_function"
                | "arrow_function"
                | "function_definition"
                | "method_definition"
                | "method_declaration"
                | "constructor_declaration"
                | "func_literal"
                | "lambda"
                | "lambda_expression"
                | "lambda_literal"
                | "anonymous_function"
        )
}

fn is_name(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "identifier"
            | "simple_identifier"
            | "type_identifier"
            | "shorthand_property_identifier_pattern"
    )
}

/// What an object is reached by.
struct Root<'s> {
    name: &'s str,
    /// Something of it is meant: `nested.api["x"]`.
    inside: bool,
    /// It is a field of the object that the code is in: `this.gateway.api`.
    own: bool,
}

fn root<'s>(mut n: Node<'_>, source: &'s str) -> Option<Root<'s>> {
    // The member next to the name, and how many there are.
    let (mut member, mut members) = (None, 0);
    for _ in 0..32 {
        let own = matches!(n.kind(), "this" | "this_expression" | "self")
            || is_name(n) && matches!(text(n, source), "self" | "this");
        if own {
            let name = text(member?, source);
            let inside = members > 1;
            return Some(Root { name, inside, own });
        }
        if is_name(n) {
            let name = text(n, source);
            let inside = members > 0;
            return Some(Root { name, inside, own });
        }
        match n.kind() {
            "member_expression"
            | "subscript_expression"
            | "attribute"
            | "subscript"
            | "selector_expression"
            | "index_expression"
            | "field_access"
            | "array_access"
            | "navigation_expression" => {
                let parts = named(n);
                member = parts.last().copied();
                members += 1;
                n = *parts.first()?;
            }
            "parenthesized_expression"
            | "unary_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "postfix_expression"
            | "expression_list"
            | "value_argument" => n = n.named_child(0)?,
            _ => return None,
        }
    }
    None
}

/// The parts of a pattern or of a parameter that declare names: not what it is
/// when it is left out, nor its type.
fn declares(n: Node<'_>) -> Vec<Node<'_>> {
    let field = |f: &str| n.child_by_field_name(f).map(|c| c.id());
    let not = match n.kind() {
        "member_expression"
        | "attribute"
        | "subscript"
        | "selector_expression"
        | "subscript_expression"
        | "navigation_expression" => return Vec::new(),
        // `{ gateway: { charge } }`
        "pair_pattern" => return n.child_by_field_name("value").into_iter().collect(),
        _ => [field("right"), field("value"), field("type")],
    };
    let is_type = |c: &Node<'_>| {
        c.kind().contains("type")
            && !matches!(c.kind(), "typed_parameter" | "typed_default_parameter")
    };
    // Kotlin has what a parameter is when it is left out beside it.
    let only = (n.kind() == "function_value_parameters").then_some("parameter");
    let mut all = named(n);
    all.retain(|c| {
        let kind = c.kind();
        !not.contains(&Some(c.id()))
            && !is_type(c)
            && !is_function(*c)
            && only.is_none_or(|k| kind.starts_with(k))
    });
    all
}

impl<'s> Changes<'s> {
    /// Notes what `n` declares and changes; called for every node in document
    /// order.
    pub fn note(&mut self, language: Language, n: Node<'_>, source: &'s str) {
        let at = n.start_byte();
        while self.open.last().is_some_and(|s| s.1 <= at) {
            self.open.pop();
        }
        let field = |f: &str| n.child_by_field_name(f);
        if is_function(n) {
            if let Some(name) = field("name").filter(|c| is_name(*c)) {
                self.declare(name, source);
            } else if let Some(name) = field("name") {
                self.methods.insert(text(name, source));
            }
            self.open.push(span(n));
            for f in ["parameters", "parameter", "receiver"] {
                if let Some(p) = field(f) {
                    self.parameters(p, source);
                }
            }
            return;
        }
        // Python has no other scopes.
        let is_block = matches!(
            n.kind(),
            "block" | "statement_block" | "control_structure_body"
        ) || n.kind().starts_with("for_")
            || n.kind() == "enhanced_for_statement";
        if is_block && language != Language::Python {
            self.open.push(span(n));
        }
        let again = match n.kind() {
            "function_value_parameters" | "lambda_parameters" => {
                self.parameters(n, source);
                return;
            }
            "class_declaration" | "class_definition" | "type_spec" | "object_declaration"
            | "enum_declaration" | "record_declaration" => {
                let own = field("name").or_else(|| named(n).into_iter().find(|c| is_name(*c)));
                own.into_iter().for_each(|c| self.declare(c, source));
                return;
            }
            "variable_declarator"
            | "short_var_declaration"
            | "range_clause"
            | "for_in_statement"
            | "for_statement"
            | "enhanced_for_statement"
            | "for_in_clause" => {
                let left = field("left").or_else(|| field("name"));
                // `const mail = require("../src/mail")`: what is tested has it.
                let value = field("value").map_or("", |v| text(v, source));
                if ["require(", "await import("]
                    .iter()
                    .any(|r| value.starts_with(r))
                {
                    return;
                }
                left.into_iter().for_each(|c| self.declare(c, source));
                return;
            }
            "var_spec" | "const_spec" => {
                let mut w = n.walk();
                let all: Vec<_> = n.children_by_field_name("name", &mut w).collect();
                all.into_iter().for_each(|c| self.declare(c, source));
                return;
            }
            "variable_declaration" if language == Language::Kotlin => {
                named(n)
                    .first()
                    .iter()
                    .for_each(|c| self.declare(**c, source));
                return;
            }
            "catch_formal_parameter" | "catch_clause" => {
                let name = field("name").or_else(|| field("parameter"));
                name.into_iter().for_each(|c| self.declare(c, source));
                return;
            }
            "global_statement" | "nonlocal_statement" => {
                let of = self.open.last().map_or(0, |s| s.0);
                let names = named(n).into_iter().map(|c| (of, text(c, source)));
                self.outer.extend(names);
                return;
            }
            "assignment" | "assignment_expression" | "assignment_statement" => {
                language != Language::Python
            }
            _ => {
                if let Some(f) = callee(n) {
                    self.call(n, f, source);
                }
                return;
            }
        };
        let kids = named(n);
        let left = field("left").or_else(|| kids.first().copied());
        let right = field("right").or_else(|| kids.last().copied());
        let Some((left, right)) = left.zip(right).filter(|(l, r)| l != r) else {
            return;
        };
        // `total += n` makes no function.
        let between = source.get(left.end_byte()..right.start_byte());
        let sets = between.is_some_and(|b| {
            let sign = b.rsplit([' ', '\n', '\t']).find(|w| !w.is_empty());
            sign.is_none_or(|s| matches!(s, "=" | "||=" | "&&=" | "??="))
        });
        if !sets {
            return;
        }
        let to = match left.kind() {
            "expression_list" | "pattern_list" | "tuple_pattern" => named(left),
            _ => vec![left],
        };
        let from = match right.kind() {
            "expression_list" => named(right),
            _ => vec![right],
        };
        for (i, name) in to.iter().enumerate() {
            let value = match from.len() == to.len() {
                true => from[i],
                false => right,
            };
            if text(*name, source) == "_" {
                continue;
            }
            if is_name(*name) {
                if !again {
                    let of = self.open.last().map_or(0, |s| s.0);
                    if !self.outer.contains(&(of, text(*name, source))) {
                        self.declare(*name, source);
                    }
                } else if can_check(value, source, &|_| false) {
                    // Another value of a name is followed like its first one,
                    // where the tests declare it.
                    self.reached.push((text(*name, source), at));
                }
                continue;
            }
            // What the environment has is text.
            let place = text(*name, source);
            if can_check(value, source, &|_| false) && !is_environment(place) {
                self.change(*name, at, source);
            }
        }
    }

    fn change(&mut self, of: Node<'_>, at: usize, source: &'s str) {
        let of = root(of, source).filter(|r| r.inside);
        if let Some(of) = of.filter(|r| !matches!(r.name, "module" | "exports")) {
            self.changed(of, at);
        }
    }

    fn changed(&mut self, of: Root<'s>, at: usize) {
        if of.own {
            self.declared.insert(of.name);
        } else {
            self.reached.push((of.name, at));
        }
    }

    /// Notes what a call changes.
    fn call(&mut self, n: Node<'_>, f: Node<'_>, source: &'s str) {
        let object = n.child_by_field_name("object");
        let name = match n.child_by_field_name("name").filter(|_| object.is_some()) {
            Some(name) => text(name, source),
            None => {
                let all = text(f, source);
                all.rsplit(['.', '\n', ' ']).next().unwrap_or(all)
            }
        };
        let args = n.child_by_field_name("arguments").or_else(|| {
            let mut all = named(n).into_iter();
            all.find(|c| matches!(c.kind(), "value_arguments" | "call_suffix"))
        });
        let args: Vec<_> = args.map(named).unwrap_or_default();
        let at = n.start_byte();
        let of = object.or_else(|| {
            let member = matches!(
                f.kind(),
                "member_expression" | "attribute" | "selector_expression" | "navigation_expression"
            );
            f.named_child(0).filter(|_| member)
        });
        let on = of.map_or("", |o| text(o, source));
        let is_on = |all: &[&str]| all.iter().any(|o| on == *o || on.ends_with(o));
        let first_of = match name {
            "assign" | "defineProperty" | "defineProperties" | "setPrototypeOf" | "set" => {
                matches!(on, "Object" | "Reflect")
            }
            "setattr" => on.is_empty() || is_on(&["monkeypatch", "patch"]),
            "object" => is_on(&["patch"]),
            "method" | "getter" | "setter" => is_on(&["mock"]),
            "spyOn" => true,
            "stub" | "replace" => is_on(&["sinon", "sandbox"]),
            // `patch("price.notify", check)`, `jest.mock("../src/mail", …)`
            "patch" | "mock" | "doMock" => {
                on.is_empty() || is_on(&["mock", "mocker", "jest", "vi"])
            }
            "module" => is_on(&["mock"]),
            _ => false,
        };
        let nothing = |_: &str| false;
        if first_of && let Some((first, rest)) = args.split_first() {
            let fills = matches!(name, "spyOn" | "stub")
                || rest.iter().any(|a| can_check(*a, source, &nothing));
            if fills && first.kind().contains("string") {
                self.reached.push(("", at));
            } else if let Some(of) = root(*first, source).filter(|_| fills) {
                self.changed(of, at);
            }
            return;
        }
        // `hooks.push(check)`: what a function is given by the tested code is
        // no function of the tests (`seen.push(n)`).
        let keeps = matches!(
            name,
            "push"
                | "unshift"
                | "append"
                | "add"
                | "insert"
                | "put"
                | "set"
                | "update"
                | "extend"
                | "on"
                | "once"
                | "addListener"
                | "addEventListener"
                | "subscribe"
        );
        let is_given = |name: &str| {
            let mut around = self.open.iter();
            around.any(|s| self.parameters.contains(&(s.0, name)))
        };
        if keeps
            && let Some(of) = of.and_then(|o| root(o, source))
            && args.iter().any(|a| can_check(*a, source, &is_given))
        {
            self.changed(of, at);
        }
    }

    fn declare(&mut self, n: Node<'_>, source: &'s str) {
        let mut open = vec![n];
        while let Some(n) = open.pop() {
            if is_name(n) {
                let name = text(n, source);
                self.declared.insert(name);
                if let Some(of) = self.open.last() {
                    let all = self.met.entry(name).or_default();
                    if all.last() != Some(of) {
                        all.push(*of);
                    }
                }
            } else {
                open.extend(declares(n));
            }
        }
    }

    /// Declares the parameters in `n` for the function that is read.
    fn parameters(&mut self, n: Node<'_>, source: &'s str) {
        let Some(of) = self.open.last().map(|s| s.0) else {
            return;
        };
        let mut open = vec![n];
        while let Some(n) = open.pop() {
            if is_name(n) {
                self.parameters.insert((of, text(n, source)));
            } else {
                open.extend(declares(n));
            }
        }
        self.declare(n, source);
    }

    /// To be called when every node was noted.
    pub fn finish(&mut self) {
        let met = std::mem::take(&mut self.met).into_iter();
        self.scopes = met.map(|(name, all)| (name, Nested::new(all))).collect();
        let declared = &self.declared;
        // Kotlin declares its `it` nowhere.
        let is_known = |name: &str| name == "it" || declared.contains(name);
        self.reached.retain(|(name, _)| !is_known(name));
        self.reached.sort_unstable_by_key(|(_, at)| *at);
    }

    /// The function or block that `name` belongs to where it stands at `at`.
    pub fn scope(&self, name: &str, at: usize) -> Span {
        let all = self.scopes.get(name);
        all.and_then(|all| all.innermost(at, at + 1))
            .unwrap_or(FILE)
    }

    /// Whether the file declares `name` anywhere.
    pub fn is_declared(&self, name: &str) -> bool {
        self.declared.contains(name) || self.methods.contains(name)
    }

    /// What is changed that the file does not declare.
    pub fn reached(&self) -> &[(&'s str, usize)] {
        &self.reached
    }
}

/// Whether something is, or is of, what a process has as its environment.
pub(super) fn is_environment(place: &str) -> bool {
    let all = ["process.env", "os.environ", "import.meta.env"];
    let rest = all.iter().find_map(|e| place.strip_prefix(e));
    rest.is_some_and(|r| r.is_empty() || r.starts_with(['.', '[']))
}

/// Whether a value can have a function of the tests in it: it has one, or it
/// is not seen what it is. `is_given` says which names are no such.
fn can_check(value: Node<'_>, source: &str, is_given: &dyn Fn(&str) -> bool) -> bool {
    const MOST: usize = 400;
    let mut open = vec![value];
    let mut left = MOST;
    while let Some(n) = open.pop() {
        left -= 1;
        if left == 0 {
            return true;
        }
        let kind = n.kind();
        match kind {
            _ if is_closure(n, source) => return true,
            "true" | "false" | "none" | "null" | "nil" | "undefined" | "comment" => {}
            // What is worked out of others is a number, a text or a yes.
            "binary_expression" | "additive_expression" | "multiplicative_expression"
                if !text(n, source).contains("||") && !text(n, source).contains("??") => {}
            "binary_operator" | "comparison_operator" | "not_operator" | "unary_operator" => {}
            "update_expression" | "comparison_expression" | "equality_expression" => {}
            _ if kind.contains("string") || kind == "char_literal" => {}
            "object"
            | "array"
            | "list"
            | "tuple"
            | "set"
            | "dictionary"
            | "expression_list"
            | "composite_literal"
            | "literal_value"
            | "literal_element"
            | "array_initializer"
            | "parenthesized_expression"
            | "unary_expression"
            | "as_expression"
            | "satisfies_expression"
            | "value_argument" => {
                let ty = n.child_by_field_name("type");
                // `Hooks{}` is empty; which methods its type has is not asked.
                if kind == "composite_literal" && ty.is_some_and(|t| t.kind() == "type_identifier")
                {
                    return true;
                }
                open.extend(named(n).into_iter().filter(|c| Some(*c) != ty));
            }
            "pair" | "keyed_element" | "keyword_argument" => open.extend(named(n).pop()),
            _ if is_name(n) || kind == "shorthand_property_identifier" => {
                let name = text(n, source);
                let plain = matches!(
                    name,
                    "undefined" | "null" | "nil" | "true" | "false" | "NaN"
                );
                if !plain && !is_given(name) {
                    return true;
                }
            }
            _ if kind.contains("literal") && n.named_child_count() == 0 => {}
            "number" | "integer" | "float" | "regex" | "ellipsis" => {}
            // Kotlin has a literal in more than one node.
            _ if kind.ends_with("_literal") && kind != "object_literal" => {}
            _ => return true,
        }
    }
    false
}
