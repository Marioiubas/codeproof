//! Whether the body of a subtest can reach something that fails it, where
//! the analysis credits no assertion there: the function it calls may be a
//! closure of the test around it, a value that holds one, or a helper that
//! nobody can look into. Only a body that surely reaches nothing is held
//! against a subtest.

use super::ScannedFile;
use super::inert::{Span, callee, is_closure, named, short, span};
use super::subtests::{Named, has_word, literal};
use crate::language::Language;
use regex::Regex;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;
use tree_sitter::Node;

/// Calls looked at for one subtest at most; with more it is not known.
const MOST_CALLS: usize = 4_000;
/// The most of a helper's body that is read.
const MOST_BYTES: usize = 20_000;
/// The most functions that are looked into for one helper.
const MOST_FUNCTIONS: usize = 200;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// What a file says of the calls in it, by their places.
#[derive(Default)]
pub(super) struct Code<'s> {
    calls: Vec<Call<'s>>,
    /// What each name of a function's own stands for, by where it is given.
    names: HashMap<&'s str, Vec<(usize, Value)>>,
    /// Where something is thrown.
    throws: Vec<usize>,
    /// Fields and keys that hold a function.
    holders: HashSet<&'s str>,
    /// The names that a test's own handle has: `t`, `tb`.
    pub handles: HashSet<&'s str>,
    /// Those that the receiver of a method has, which can be a suite.
    pub suites: HashSet<&'s str>,
    /// Those of every parameter.
    pub parameters: HashSet<&'s str>,
    /// The names that a loop or a function takes a row apart into.
    patterns: Vec<(usize, Vec<&'s str>)>,
    /// Those that are taken from the key of the same name.
    taken: HashSet<&'s str>,
    /// The strings that names hold; `None` for one that can change.
    texts: HashMap<&'s str, Option<String>>,
    /// The fields of Go's structs, in order.
    structs: HashMap<&'s str, Vec<&'s str>>,
}

struct Call<'s> {
    at: usize,
    /// The first name of what is called, and the last: `c.check`.
    root: &'s str,
    name: &'s str,
    /// The names among its arguments.
    given: Vec<&'s str>,
    /// What is called has no name: `row["check"](x)`, `make(t)(x)`.
    unnamed: bool,
}

#[derive(Clone, Copy)]
enum Value {
    Function(Span),
    /// A parameter or the variable of a loop.
    Given,
    /// Anything else, and whether it was made with the test's handle.
    Other(bool),
}

/// Whether a parameter in Go is the handle of a test, by its type.
pub(super) fn is_handle(n: Node<'_>, source: &str) -> bool {
    let kind = n.child_by_field_name("type").map(|t| short(t, source));
    kind.is_some_and(|k| {
        matches!(
            k.trim_start_matches('*'),
            "testing.T" | "testing.B" | "testing.TB" | "testing.F" | "qt.C"
        )
    })
}

impl<'s> Code<'s> {
    /// Notes what `n` says; called for every node in document order.
    pub fn note(&mut self, language: Language, n: Node<'_>, source: &'s str) {
        let kind = n.kind();
        if let Some(f) = callee(n) {
            self.note_call(language, n, f, source);
            return;
        }
        let name = |c: Node<'_>| -> Option<&'s str> {
            matches!(
                c.kind(),
                "identifier" | "simple_identifier" | "field_identifier" | "property_identifier"
            )
            .then(|| text(c, source))
        };
        match kind {
            "throw_statement" | "raise_statement" | "throw_expression" => {
                self.throws.push(n.start_byte());
            }
            // Kotlin's `throw` is a jump.
            "jump_expression" if short(n, source).starts_with("throw") => {
                self.throws.push(n.start_byte());
            }
            "method_declaration" if language == Language::Go => {
                let receiver = n.child_by_field_name("receiver").map(named);
                let first = receiver.and_then(|r| r.first()?.child_by_field_name("name"));
                self.suites.extend(first.map(|r| text(r, source)));
            }
            "parameter_declaration" | "variadic_parameter_declaration" => {
                let handle = is_handle(n, source);
                let mut w = n.walk();
                for c in n.children_by_field_name("name", &mut w) {
                    self.give(c, Value::Given, source);
                    if handle {
                        self.handles.insert(text(c, source));
                    }
                }
            }
            "formal_parameters" | "parameters" | "lambda_parameters" | "inferred_parameters" => {
                for c in named(n) {
                    self.give_all(c, Value::Given, source);
                }
            }
            "array_pattern" | "tuple_pattern" | "pattern_list" => self.note_pattern(n, source),
            "shorthand_property_identifier_pattern" => {
                self.taken.insert(text(n, source));
            }
            "type_spec" => {
                let of = n.child_by_field_name("type").filter(is_struct);
                if let Some((name, of)) = n.child_by_field_name("name").zip(of) {
                    self.structs.insert(text(name, source), fields(of, source));
                }
            }
            "for_in_statement" | "for_statement" | "range_clause" | "enhanced_for_statement" => {
                let left = n
                    .child_by_field_name("left")
                    .or_else(|| n.child_by_field_name("name"));
                if let Some(left) = left {
                    if left.kind() == "expression_list" {
                        self.note_pattern(left, source);
                    }
                    self.give_all(left, Value::Given, source);
                }
            }
            "arrow_function" | "lambda_expression" => {
                let one = n
                    .child_by_field_name("parameter")
                    .or_else(|| n.child_by_field_name("parameters"));
                if let Some(one) = one.filter(|o| o.kind() == "identifier") {
                    self.give(one, Value::Given, source);
                }
            }
            "field_declaration" => {
                let function = |t: Node<'_>| t.kind() == "function_type";
                if n.child_by_field_name("type").is_some_and(function) {
                    let mut w = n.walk();
                    let all = n.children_by_field_name("name", &mut w);
                    self.holders.extend(all.filter_map(name));
                }
            }
            "pair" | "keyed_element" => {
                let parts = named(n);
                if let [key, .., value] = parts[..] {
                    let value = bare(value);
                    let key = bare(key);
                    let holds = is_closure(value, source)
                        || matches!(value.kind(), "identifier" | "selector_expression");
                    if holds {
                        let key = short(key, source);
                        self.holders.insert(key.trim_matches(['"', '\'']));
                    }
                }
            }
            "function_declaration" | "function_definition" | "generator_function_declaration" => {
                if let Some(c) = n.child_by_field_name("name") {
                    self.give(c, Value::Function(span(n)), source);
                }
            }
            "variable_declarator"
            | "assignment"
            | "assignment_expression"
            | "named_expression"
            | "short_var_declaration"
            | "assignment_statement"
            | "var_spec"
            | "const_spec"
            | "property_declaration" => self.note_value(n, source),
            _ => {}
        }
    }

    fn note_value(&mut self, n: Node<'_>, source: &'s str) {
        let field = |names: &[&str]| names.iter().find_map(|f| n.child_by_field_name(f));
        let parts = named(n);
        let Some(left) = field(&["left", "name"]).or_else(|| parts.first().copied()) else {
            return;
        };
        let right = field(&["right", "value"]).or_else(|| parts.last().copied());
        let Some(right) = right.filter(|r| r.start_byte() >= left.end_byte()) else {
            return;
        };
        let lists = ["expression_list", "pattern_list", "tuple_pattern"];
        if lists.contains(&left.kind()) {
            let to = named(left);
            let from = if right.kind() == "expression_list" {
                named(right)
            } else {
                Vec::new()
            };
            for (i, name) in to.iter().enumerate() {
                let own = from.get(i).filter(|_| from.len() == to.len());
                self.note_text(*name, own.copied(), source);
                let value = match from.get(i) {
                    Some(v) if from.len() == to.len() => self.value(*v, source),
                    _ => Value::Other(self.has_handle(right, source)),
                };
                self.give(*name, value, source);
            }
            return;
        }
        // Go has the one value in a list.
        let one = match (right.kind(), &named(right)[..]) {
            ("expression_list", [one]) => *one,
            _ => right,
        };
        self.note_text(left, Some(one), source);
        let value = self.value(right, source);
        self.give_all(left, value, source);
    }

    fn note_pattern(&mut self, n: Node<'_>, source: &'s str) {
        let of = named(n).into_iter().take(64).map(|c| match c.kind() {
            "identifier" => text(c, source),
            _ => "",
        });
        self.patterns.push((n.start_byte(), of.collect()));
    }

    /// The name that the row `n` of `table` gives to the subtest at `at`,
    /// which is named `by`, as far as the source writes it.
    pub fn name_in_row(
        &self,
        n: Node<'_>,
        table: Node<'_>,
        by: Named<'s>,
        at: usize,
        source: &'s str,
    ) -> Option<String> {
        // A variable can have been given something else since.
        if let Named::Variable(name) = by {
            let all = self.names.get(name)?;
            let before = all.partition_point(|(p, _)| *p < at);
            let last = all[..before].last()?;
            if !matches!(last.1, Value::Given) {
                return None;
            }
        }
        let place = |name: &str| {
            let to = self.patterns.partition_point(|(p, _)| *p < at);
            let mut near = self.patterns[..to].iter().rev().take(64);
            near.find_map(|(_, of)| of.iter().position(|n| *n == name))
        };
        let mut row = bare(n);
        // `"refund": {…}` with `for name, c := range`.
        if let ("keyed_element" | "pair", [key, .., value]) = (row.kind(), &named(row)[..]) {
            let key = bare(*key);
            match by {
                Named::Variable(name) if place(name) == Some(0) => {
                    let written = matches!(key.kind(), "property_identifier" | "number")
                        .then(|| text(key, source).to_string());
                    return written.or_else(|| self.string(key, source));
                }
                _ => row = bare(*value),
            }
        }
        let mut of = None;
        if row.kind() == "composite_literal" {
            of = row.child_by_field_name("type");
            row = row.child_by_field_name("body")?;
        }
        if row.kind() == "call" {
            row = row.child_by_field_name("arguments")?;
        }
        let parts = named(row);
        let (Named::Field(name) | Named::Variable(name)) = by;
        // `({ name, amount }) =>` takes the field of that name.
        let keyed = matches!(by, Named::Field(_)) || self.taken.contains(name);
        for p in parts.iter().filter(|_| keyed) {
            if let ("keyed_element" | "pair" | "keyword_argument", [key, .., value]) =
                (p.kind(), &named(*p)[..])
                && text(bare(*key), source).trim_matches(['"', '\'']) == name
            {
                return self.string(bare(*value), source);
            }
        }
        // Go gives a field that the row does not name its zero value.
        let is_keyed = |p: &Node<'_>| p.kind() == "keyed_element";
        if keyed && row.kind() == "literal_value" && parts.iter().all(is_keyed) {
            return Some(String::new());
        }
        let i = match (by, row.kind()) {
            (Named::Field(name), "literal_value") => {
                // `[]struct{…}`, `map[string]testCase`, `[]*testCase`.
                let mut of = of.or_else(|| table.child_by_field_name("type"))?;
                while let Some(inner) = of
                    .child_by_field_name("element")
                    .or_else(|| of.child_by_field_name("value"))
                    .or_else(|| (of.kind() == "pointer_type").then(|| of.named_child(0))?)
                {
                    of = inner;
                }
                let own = is_struct(&of).then(|| fields(of, source));
                let all = own
                    .as_ref()
                    .or_else(|| self.structs.get(text(of, source)))?;
                all.iter().position(|f| *f == name)?
            }
            (Named::Variable(name), "array" | "tuple" | "list") => place(name)?,
            _ => return None,
        };
        if parts.iter().any(|p| p.kind() == "keyed_element") {
            return None;
        }
        self.string(bare(*parts.get(i)?), source)
    }

    /// The string that `n` is, or that the constant holds that it names.
    fn string(&self, n: Node<'_>, source: &str) -> Option<String> {
        if n.kind() != "identifier" {
            return literal(n, source);
        }
        let name = text(n, source);
        let known = self.texts.get(name)?.clone();
        known.filter(|_| !self.parameters.contains(name))
    }

    fn value(&self, n: Node<'_>, source: &str) -> Value {
        if is_closure(n, source) {
            Value::Function(span(n))
        } else {
            Value::Other(self.has_handle(n, source))
        }
    }

    /// Whether the test's handle stands in a value: `is.New(t)`, `t.Errorf`.
    fn has_handle(&self, n: Node<'_>, source: &str) -> bool {
        let n = if n.kind() == "expression_list" {
            n.named_child(0).unwrap_or(n)
        } else {
            n
        };
        let handle = |c: Node<'_>| {
            let name = short(c, source);
            self.handles.contains(name) || name == "self" || name.ends_with(".T()")
        };
        match n.kind() {
            "call_expression" | "call" => n.child_by_field_name("arguments").is_some_and(|a| {
                let mut w = a.walk();
                a.named_children(&mut w).take(8).any(handle)
            }),
            "selector_expression" | "member_expression" | "attribute" => {
                n.named_child(0).is_some_and(handle)
            }
            _ => false,
        }
    }

    /// Notes the string that a variable is given.
    fn note_text(&mut self, name: Node<'_>, value: Option<Node<'_>>, source: &'s str) {
        if name.kind() == "identifier" {
            let value = value.and_then(|v| literal(v, source));
            let of = self.texts.entry(text(name, source));
            of.and_modify(|v| *v = None).or_insert(value);
        }
    }

    fn give(&mut self, name: Node<'_>, value: Value, source: &'s str) {
        if matches!(name.kind(), "identifier" | "simple_identifier") {
            if matches!(value, Value::Given) {
                self.parameters.insert(text(name, source));
            }
            let at = name.start_byte();
            self.names
                .entry(text(name, source))
                .or_default()
                .push((at, value));
        }
    }

    /// Gives a value to a name, or to each of a pattern.
    fn give_all(&mut self, n: Node<'_>, value: Value, source: &'s str) {
        let mut open = vec![(n, 0)];
        while let Some((n, depth)) = open.pop() {
            match n.kind() {
                "identifier" | "simple_identifier" => self.give(n, value, source),
                "shorthand_property_identifier_pattern" => {
                    let at = n.start_byte();
                    let of = self.names.entry(text(n, source)).or_default();
                    of.push((at, value));
                }
                "object_pattern"
                | "array_pattern"
                | "pair_pattern"
                | "required_parameter"
                | "optional_parameter"
                | "assignment_pattern"
                | "expression_list"
                | "pattern_list"
                | "tuple_pattern"
                | "default_parameter"
                | "typed_parameter"
                | "typed_default_parameter"
                | "formal_parameter"
                | "variable_declaration"
                | "parameter"
                    if depth < 4 =>
                {
                    let all = named(n).into_iter().take(64);
                    open.extend(all.map(|c| (c, depth + 1)));
                }
                _ => {}
            }
        }
    }

    fn note_call(&mut self, language: Language, n: Node<'_>, f: Node<'_>, source: &'s str) {
        // Java and Kotlin have what is called apart from its object.
        let object = n
            .child_by_field_name("object")
            .or_else(|| n.child_by_field_name("receiver"));
        let mut root = object.unwrap_or(f);
        let mut steps = 0;
        while !matches!(
            root.kind(),
            "identifier" | "simple_identifier" | "self" | "this"
        ) {
            match root.named_child(0) {
                Some(c) if steps < 32 && c.kind() != "comment" => root = c,
                _ => break,
            }
            steps += 1;
        }
        let member = ["field", "property", "attribute", "name"]
            .iter()
            .find_map(|x| f.child_by_field_name(x))
            .or_else(|| {
                (f.kind() == "navigation_expression")
                    .then(|| named(f).pop())
                    .flatten()
            });
        let last = member.unwrap_or(f);
        let unnamed = matches!(
            f.kind(),
            "subscript" | "subscript_expression" | "index_expression" | "call_expression" | "call"
        );
        let args = n.child_by_field_name("arguments").or_else(|| {
            let mut w = n.walk();
            let mut all = n.named_children(&mut w);
            all.find(|c| matches!(c.kind(), "value_arguments" | "call_suffix"))
        });
        let mut given = Vec::new();
        if let Some(args) = args {
            let mut w = args.walk();
            for a in args.named_children(&mut w).take(64) {
                let a = if a.kind() == "keyword_argument" || a.kind() == "value_argument" {
                    named(a).pop().unwrap_or(a)
                } else {
                    a
                };
                match a.kind() {
                    "identifier" | "simple_identifier" | "self" => given.push(text(a, source)),
                    // `s.T()` of testify.
                    "call_expression" if short(a, source).ends_with(".T()") => {
                        given.push("t");
                        self.handles.insert("t");
                    }
                    _ => {}
                }
            }
        }
        let is_name = matches!(
            root.kind(),
            "identifier" | "simple_identifier" | "self" | "this"
        );
        let name = if unnamed { "" } else { text(last, source) };
        // `test("a", async (t) => …)`, `await t.test("b", (t) => …)`.
        let scripts = [Language::JavaScript, Language::TypeScript, Language::Tsx];
        if scripts.contains(&language)
            && matches!(name, "test" | "it" | "only" | "skip" | "todo" | "subtest")
            && let Some(f) =
                args.and_then(|a| named(a).into_iter().rfind(|a| is_closure(*a, source)))
        {
            let one = f.child_by_field_name("parameter").or_else(|| {
                let all = f.child_by_field_name("parameters")?;
                let first = *named(all).first()?;
                Some(first.child_by_field_name("pattern").unwrap_or(first))
            });
            if let Some(one) = one.filter(|o| o.kind() == "identifier") {
                self.handles.insert(text(one, source));
            }
        }
        self.calls.push(Call {
            at: n.start_byte(),
            root: if is_name { text(root, source) } else { "" },
            name,
            given,
            unnamed,
        });
    }

    /// To be called when every node was noted.
    pub fn finish(&mut self) {
        for of in self.names.values_mut() {
            of.sort_by_key(|(at, _)| *at);
        }
        self.calls.sort_by_key(|c| c.at);
        self.patterns.sort_by_key(|(at, _)| *at);
    }

    /// What `name` stands for in the function at `within`: the last value
    /// it is given before `at`, or the first when a later one is hoisted.
    fn value_of(&self, name: &str, within: Span, at: usize) -> Option<Value> {
        let all = self.names.get(name)?;
        let from = all.partition_point(|(p, _)| *p < within.0);
        let to = all.partition_point(|(p, _)| *p < within.1);
        let here = &all[from..to];
        let before = here.partition_point(|(p, _)| *p < at);
        here.get(before.saturating_sub(1)).map(|(_, v)| *v)
    }

    /// Whether the code at `span` of the test at `test`, without that at
    /// `without`, can fail it for all that is known. `credited` says which
    /// places of the file have an assertion that counts.
    pub fn may_check(
        &self,
        span: Span,
        without: &[Span],
        test: Span,
        helpers: &Helpers<'_>,
        credited: &dyn Fn(Span) -> bool,
    ) -> bool {
        let mut open = vec![span];
        let mut done: HashSet<Span> = HashSet::new();
        let mut left = MOST_CALLS;
        while let Some(part) = open.pop() {
            if !done.insert(part) {
                continue;
            }
            // The body itself was judged by the analysis.
            if part != span && credited(part) {
                return true;
            }
            let out = |at: usize| {
                let i = without.partition_point(|s| s.1 <= at);
                without.get(i).is_some_and(|s| s.0 <= at)
            };
            let first = self.throws.partition_point(|t| *t < part.0);
            let thrown = self.throws[first..].iter().take_while(|t| **t < part.1);
            if thrown.copied().any(|t| !out(t)) {
                return true;
            }
            let first = self.calls.partition_point(|c| c.at < part.0);
            for c in self.calls[first..].iter().take_while(|c| c.at < part.1) {
                if out(c.at) {
                    continue;
                }
                left -= 1;
                if left == 0 || c.unnamed {
                    return true;
                }
                let of = |name: &str| self.value_of(name, test, c.at);
                // A function that is handed on: `rows.forEach(check)`.
                for name in &c.given {
                    match of(name) {
                        Some(Value::Function(at)) => open.push(at),
                        None if helpers.can_fail(name) == Some(Says::Fails) => return true,
                        _ => {}
                    }
                }
                if self.handles.contains(c.root) && c.root != c.name {
                    // In a closure the analysis may not have seen it run.
                    let fails = ["Error", "Fatal", "Fail"];
                    if part != span && fails.iter().any(|f| c.name.starts_with(f)) {
                        return true;
                    }
                    continue;
                }
                // Judged by the analysis where they stand.
                if part == span && matches!(c.root, "assert" | "expect" | "require" | "should") {
                    continue;
                }
                if self.suites.contains(c.root) && c.name == "Run" {
                    continue;
                }
                let bare = c.root == c.name;
                let given_handle = c
                    .given
                    .iter()
                    .any(|g| self.handles.contains(g) || *g == "self");
                let value = of(c.root);
                if bare {
                    match value {
                        Some(Value::Function(at)) => {
                            open.push(at);
                            continue;
                        }
                        Some(_) => return true,
                        None => {}
                    }
                } else if self.holders.contains(c.name) && value.is_some() {
                    return true;
                }
                let of_test = c.root == "self" && !NO_CHECKS.contains(&c.name);
                let holds_handle = matches!(value, Some(Value::Other(true)));
                // Go's functions fail no test but through its handle.
                let of_suite = self.suites.contains(c.root);
                if helpers.language == Language::Go && !(given_handle || holds_handle || of_suite) {
                    // `g.kit.Balance(3)`: what holds it is not always seen.
                    if !bare && helpers.holds_a_check(c.name) {
                        return true;
                    }
                    continue;
                }
                match helpers.can_fail(c.name) {
                    Some(Says::Fails | Says::Unknown) => return true,
                    Some(Says::Nothing) => {}
                    None if given_handle || of_test || sounds_like_a_check(c.name) => return true,
                    None if holds_handle => return true,
                    // From a library: what it does is not known.
                    None if bare && !BUILT_IN.contains(&c.name) => return true,
                    // Go's would need the handle, which it was not given.
                    None if !bare
                        && helpers.language != Language::Go
                        && c.root != "subtests"
                        && !NO_CHECKS.contains(&c.name)
                        && !BUILT_IN_OBJECTS.contains(&c.root)
                        && !BUILT_IN_METHODS.contains(&c.name) =>
                    {
                        return true;
                    }
                    None => {}
                }
            }
        }
        false
    }
}

/// Functions that every file has and that check nothing.
#[rustfmt::skip]
const BUILT_IN: &[&str] = &[
    // Python
    "print", "len", "str", "int", "float", "bool", "bytes", "list", "dict", "set", "tuple",
    "range", "sorted", "reversed", "enumerate", "zip", "map", "filter", "open", "repr", "type",
    "isinstance", "getattr", "setattr", "hasattr", "min", "max", "sum", "abs", "round", "iter",
    "next", "super", "vars", "id", "hash", "input", "any", "all", "format",
    // JavaScript
    "String", "Number", "Boolean", "Array", "Object", "Promise", "Symbol", "BigInt", "Date",
    "Map", "Set", "RegExp", "Buffer", "URL", "setTimeout", "setImmediate", "setInterval",
    "clearTimeout", "clearInterval", "queueMicrotask", "structuredClone", "parseInt",
    "parseFloat", "fetch", "import", "alert",
    // Java and Kotlin
    "println", "listOf", "mapOf", "setOf", "arrayOf", "mutableListOf", "to", "let", "run",
    "apply", "also", "with", "runBlocking", "lazy", "of", "dynamicTest", "dynamicContainer",
];

/// Objects of a language or its library with methods that check nothing, and
/// such methods whatever they are of.
#[rustfmt::skip]
const BUILT_IN_OBJECTS: &[&str] = &[
    "console", "Math", "JSON", "Object", "Array", "Promise", "Number", "String", "Date",
    "Symbol", "Reflect", "process", "performance", "fs", "path", "os", "sys", "time", "json",
    "math", "random", "re", "logging", "logger", "log", "asyncio", "datetime", "shutil",
    "tempfile", "System", "Thread", "Arrays", "List", "Map", "Set", "Collections",
];
#[rustfmt::skip]
const BUILT_IN_METHODS: &[&str] = &[
    "append", "extend", "insert", "remove", "pop", "push", "shift", "add", "put", "get", "set",
    "has", "update", "clear", "copy", "sort", "reverse", "slice", "splice", "concat", "keys",
    "values", "items", "entries", "join", "split", "strip", "trim", "lower", "upper",
    "toLowerCase", "toUpperCase", "replace", "format", "encode", "decode", "toString", "size",
    "startswith", "endswith", "startsWith", "endsWith", "includes", "contains", "indexOf",
    "map", "filter", "forEach", "reduce", "find", "some", "every", "flat", "flatMap", "of",
    "then", "catch", "finally", "log", "debug", "info", "warn", "warning", "print", "println",
    "printf", "write", "read", "close", "flush", "sleep", "now", "stream", "collect", "toList",
];

/// Methods of Go's `testing.T` that fail nothing.
#[rustfmt::skip]
const OF_HANDLES: &[&str] = &[
    "Helper", "Log", "Logf", "Name", "TempDir", "Setenv", "Chdir", "Context", "Parallel", "Run",
    "Skip", "Skipf", "SkipNow", "Skipped", "Cleanup", "Deadline", "Output", "Attr",
];

/// Words that stand before a bracket and call nothing.
#[rustfmt::skip]
const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "with", "return", "function", "await", "async",
    "typeof", "void", "delete", "and", "or", "not", "in", "is", "of", "lambda", "elif", "except",
    "yield", "new", "super", "this", "func", "go", "defer", "select", "case", "when", "fun", "try",
    "synchronized", "constructor", "init", "__init__", "else", "do", "from",
];

/// Methods of a Python test case that check nothing.
const NO_CHECKS: &[&str] = &[
    "subTest",
    "skipTest",
    "id",
    "shortDescription",
    "addCleanup",
    "enterContext",
];

fn text<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    source.get(n.start_byte()..n.end_byte()).unwrap_or("")
}

/// What stands in brackets, behind a `&` or, in Go's literals, in a
/// `literal_element`.
fn bare(mut n: Node<'_>) -> Node<'_> {
    for _ in 0..8 {
        let inner = match n.kind() {
            "literal_element" | "parenthesized_expression" | "unary_expression" => n.named_child(0),
            _ => None,
        };
        let Some(inner) = inner else { break };
        n = inner;
    }
    n
}

fn is_struct(n: &Node<'_>) -> bool {
    n.kind() == "struct_type"
}

/// The names of a Go struct's fields, in order.
fn fields<'s>(n: Node<'_>, source: &'s str) -> Vec<&'s str> {
    let mut out = Vec::new();
    for f in n.named_child(0).map(named).unwrap_or_default() {
        let mut w = f.walk();
        let before = out.len();
        let names = f.children_by_field_name("name", &mut w);
        out.extend(names.map(|c| text(c, source)));
        // One that is embedded has a place too.
        if out.len() == before {
            out.push("");
        }
    }
    out
}

/// A function that nobody can look into is taken at its name.
fn sounds_like_a_check(name: &str) -> bool {
    static CHECK: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^_*(?i:assert|expect|verify|check|should|ensure|must|fail|validate|panic|throw|confirm)|^_*require.",
        )
    });
    CHECK.is_match(name)
}

/// The functions that the sources of one language declare.
pub(super) struct Helpers<'f> {
    language: Language,
    files: &'f [ScannedFile],
    heads: OnceCell<Heads<'f>>,
    asked: RefCell<HashMap<String, Option<Says>>>,
    /// Those that were looked into, by their place and whether they are what
    /// is tested.
    bodies: RefCell<HashMap<(usize, usize, bool), Rc<Body<'f>>>>,
    /// What Go's files import, and the functions that surely check something.
    packages: RefCell<HashMap<usize, Rc<HashSet<&'f str>>>>,
    held: RefCell<HashMap<String, bool>>,
}

/// Where each name is declared: the file, and the end of the name.
#[derive(Default)]
struct Heads<'f> {
    functions: HashMap<&'f str, Vec<(usize, usize)>>,
    classes: HashMap<&'f str, Vec<(usize, usize)>>,
}

/// What a function can do to a test that calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    /// Something in it can fail the test.
    Fails,
    /// It calls something that nobody can look into, or too much.
    Unknown,
    Nothing,
}

struct Body<'f> {
    says: Says,
    /// The functions and classes of the project that it uses.
    calls: Vec<&'f str>,
}

impl<'f> Helpers<'f> {
    pub fn new(language: Language, files: &'f [ScannedFile]) -> Self {
        Self {
            language,
            files,
            heads: OnceCell::new(),
            asked: RefCell::default(),
            bodies: RefCell::default(),
            packages: RefCell::default(),
            held: RefCell::default(),
        }
    }

    /// What the functions of this name can do to a test, with all that they
    /// call; `None` when none is declared here.
    fn can_fail(&self, name: &str) -> Option<Says> {
        if let Some(said) = self.asked.borrow().get(name) {
            return *said;
        }
        let heads = self.heads();
        let known = heads.functions.get_key_value(name);
        let said = known.map(|(name, _)| self.follow(name));
        self.asked.borrow_mut().insert(name.to_string(), said);
        said
    }

    /// Whether a function of this name surely can fail a test, in a file
    /// that has to do with tests: Go's product code has no handle.
    fn holds_a_check(&self, name: &str) -> bool {
        if let Some(known) = self.held.borrow().get(name) {
            return *known;
        }
        let of_tests = |&(file, _): &(usize, usize)| self.packages(file).contains("testing");
        let all = self.heads().functions.get(name);
        let is = all.is_some_and(|all| all.iter().any(of_tests))
            && self.can_fail(name) == Some(Says::Fails);
        self.held.borrow_mut().insert(name.to_string(), is);
        is
    }

    /// The names of the packages that a Go file imports.
    fn packages(&self, file: usize) -> Rc<HashSet<&'f str>> {
        static PATH: LazyLock<Regex> = LazyLock::new(|| regex(r#"(\w*)[ \t]*"([^"\s]+)""#));
        let mut known = self.packages.borrow_mut();
        let of = known.entry(file).or_insert_with(|| {
            let source = &self.files[file].source;
            // They stand before everything else.
            let end = source.find("\nfunc ").unwrap_or(source.len());
            let head = &source[..end];
            let names = PATH.captures_iter(head).flat_map(|c| {
                let of = |n: usize| c.get(n).map_or("", |m| &head[m.range()]);
                [of(1), of(2).rsplit('/').next().unwrap_or_default()]
            });
            Rc::new(names.filter(|n| !n.is_empty()).collect())
        });
        of.clone()
    }

    fn heads(&self) -> &Heads<'f> {
        self.heads.get_or_init(|| self.read())
    }

    /// Looks into a function and those that it calls, each once.
    fn follow(&self, name: &'f str) -> Says {
        let heads = self.heads();
        // What a function of the product calls is of the product.
        let mut all = vec![(name, false)];
        let mut done: HashSet<(&str, bool)> = all.iter().copied().collect();
        let mut said = Says::Nothing;
        let mut at = 0;
        while let Some(&(name, tested)) = all.get(at) {
            at += 1;
            if at > MOST_FUNCTIONS {
                return Says::Unknown;
            }
            let declared = [&heads.functions, &heads.classes];
            let of = declared.into_iter().filter_map(|h| h.get(name)).flatten();
            for (n, &(file, end)) in of.enumerate() {
                if n == MOST_FUNCTIONS {
                    return Says::Unknown;
                }
                // What the project ships is what is tested: an error that it
                // raises is no check of it.
                let tested = tested
                    || self.language != Language::Go && !is_support(&self.files[file].rel_path);
                let body = self.look(file, end, tested);
                match body.says {
                    Says::Fails => return Says::Fails,
                    Says::Unknown if !tested => said = Says::Unknown,
                    _ => {}
                }
                for &name in &body.calls {
                    if done.insert((name, tested)) {
                        all.push((name, tested));
                    }
                }
            }
        }
        if said == Says::Nothing {
            // Then so do those that it calls.
            let mut asked = self.asked.borrow_mut();
            let of_tests = all.iter().filter(|(_, tested)| !tested);
            for (name, _) in of_tests.filter(|(n, _)| heads.functions.contains_key(n)) {
                asked.insert(name.to_string(), Some(said));
            }
        }
        said
    }

    /// What the body behind the name that ends at `end` says by itself.
    fn look(&self, file: usize, end: usize, tested: bool) -> Rc<Body<'f>> {
        static ASSERTS: LazyLock<Regex> =
            LazyLock::new(|| regex(r"\bassert\w*\s*[.(]|\bexpect\s*[.(]|\.should\b|\.assert\w*\("));
        let key = (file, end, tested);
        if let Some(known) = self.bodies.borrow().get(&key) {
            return known.clone();
        }
        let text = self.body(&self.files[file].source, end);
        let mut out = Body {
            says: Says::Nothing,
            calls: Vec::new(),
        };
        let fails = if tested {
            ASSERTS.is_match(text)
        } else {
            text.len() >= MOST_BYTES || self.fails(text)
        };
        if fails {
            out.says = Says::Fails;
        } else {
            self.read_calls(file, text, &mut out);
        }
        let out = Rc::new(out);
        self.bodies.borrow_mut().insert(key, out.clone());
        out
    }

    /// Notes the functions that a body calls, and whether what one of them
    /// does is not known.
    fn read_calls(&self, file: usize, text: &'f str, out: &mut Body<'f>) {
        // Strings and comments are passed over.
        const CALL: &str = r"|(\bnew\s+)?(?:([\w$]+)\s*\??\.\s*|(\.)\s*)?([A-Za-z_$][\w$]*)\s*(?:<[\w\s,<>\[\]]*>\s*)?\(";
        const QUOTED: &str = r#""(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'"#;
        static CALLS: LazyLock<Regex> = LazyLock::new(|| regex(&format!("//.*|{QUOTED}{CALL}")));
        static PYTHON: LazyLock<Regex> = LazyLock::new(|| regex(&format!("#.*|{QUOTED}{CALL}")));
        let heads = self.heads();
        let python = self.language == Language::Python;
        let calls = if python { &*PYTHON } else { &*CALLS };
        // What it is given is judged where that is written.
        let given = parameters(text);
        for c in calls.captures_iter(text) {
            let get = |n: usize| c.get(n).map(|m| &text[m.range()]);
            let Some(name) = get(4) else { continue };
            let object = get(2).or(get(3));
            if KEYWORDS.contains(&name) || object.is_none() && has_word(given, name) {
                continue;
            }
            let made = get(1).is_some();
            let declared = if made {
                heads.classes.contains_key(name)
            } else {
                heads.functions.contains_key(name)
                    || object.is_none() && heads.classes.contains_key(name)
            };
            if declared {
                out.calls.push(name);
            } else if !made && !self.checks_nothing(object, name, file) {
                out.says = Says::Unknown;
            }
        }
    }

    /// Whether a function that is declared nowhere is known to check nothing.
    fn checks_nothing(&self, object: Option<&str>, name: &str, file: usize) -> bool {
        if NO_CHECKS.contains(&name) {
            return true;
        }
        let Some(object) = object else {
            return self.language == Language::Go || BUILT_IN.contains(&name);
        };
        if self.language == Language::Go {
            // A function of a package that is not given the handle.
            return OF_HANDLES.contains(&name) || self.packages(file).contains(object);
        }
        BUILT_IN_OBJECTS.contains(&object) || BUILT_IN_METHODS.contains(&name)
    }

    fn is_script(&self) -> bool {
        matches!(
            self.language,
            Language::JavaScript | Language::TypeScript | Language::Tsx
        )
    }

    fn read(&self) -> Heads<'f> {
        static CLASS: LazyLock<Regex> = LazyLock::new(|| regex(r"\bclass\s+(\w+)"));
        static GO: LazyLock<Regex> =
            LazyLock::new(|| regex(r"(?m)^func\s+(?:\([^()]*\)\s*)?(\w+)"));
        static PYTHON: LazyLock<Regex> =
            LazyLock::new(|| regex(r"(?m)^[ \t]*(?:async\s+)?def\s+(\w+)"));
        static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\bfunction\b\s*\*?\s*(\w+)|\b(\w+)\s*(?::[^=;(){}]+)?[=:]\s*(?:async\b\s*)?(?:function\b|\([^()]*\)\s*(?::[^=;{}]+)?=>|\w+\s*=>)|(?:(?m:^)|[{};])\s*(?:async\s+|static\s+)*(\w+)\s*\([^(){};]*\)\s*(?::[^=;{}]+)?\{",
            )
        });
        static JVM: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\bfun\s+(?:<[^>]*>\s*)?(?:[\w<>?]+\.)?(\w+)|\b(\w+)\s*\([^(){};]*\)\s*(?:throws\s[\w\s.,]+)?\{",
            )
        });
        let pattern = match self.language {
            Language::Go => &*GO,
            Language::Python => &*PYTHON,
            _ if self.is_script() => &*SCRIPT,
            _ => &*JVM,
        };
        let mut out = Heads::default();
        for (i, f) in self.files.iter().enumerate() {
            let scripts = |l| {
                matches!(
                    l,
                    Language::JavaScript | Language::TypeScript | Language::Tsx
                )
            };
            if f.language != self.language && !(self.is_script() && scripts(f.language)) {
                continue;
            }
            for c in pattern.captures_iter(&f.source) {
                let Some(m) = (1..c.len()).find_map(|g| c.get(g)) else {
                    continue;
                };
                let name = &f.source[m.range()];
                if !matches!(name, "if" | "for" | "while" | "switch" | "catch" | "with") {
                    let of = out.functions.entry(name).or_default();
                    of.push((i, m.end()));
                }
            }
            for c in CLASS.captures_iter(&f.source) {
                let at = c.get(1).expect("always there").range();
                let of = out.classes.entry(&f.source[at.clone()]).or_default();
                of.push((i, at.end));
            }
        }
        out
    }

    /// What follows the name of a function to the end of its body.
    fn body<'t>(&self, source: &'t str, at: usize) -> &'t str {
        let mut end = (at + MOST_BYTES).min(source.len());
        while !source.is_char_boundary(end) {
            end -= 1;
        }
        let rest = &source[at..end];
        if self.language == Language::Python {
            let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
            let line = &source[start..at];
            let indent = line.len() - line.trim_start().len();
            let mut to = 0;
            for (i, l) in rest.split_inclusive('\n').enumerate() {
                let own = l.len() - l.trim_start().len();
                // Parameters may close at the indentation of the `def`.
                let closes = l.trim_start().starts_with(')');
                if i > 0 && !l.trim().is_empty() && own <= indent && !closes {
                    break;
                }
                to += l.len();
            }
            return &rest[..to];
        }
        // To the bracket that closes the body, or the end of an expression.
        let (mut depth, mut braces) = (0usize, false);
        for (i, c) in rest.char_indices() {
            match c {
                '(' | '[' => depth += 1,
                '{' => {
                    braces |= depth == 0;
                    depth += 1;
                }
                ')' | ']' => depth = depth.saturating_sub(1),
                '}' => {
                    depth = depth.saturating_sub(1);
                    // `interface{}` closes before the body begins.
                    let more = rest[i + 1..].trim_start_matches([' ', '\t', '*']);
                    let goes_on = more.starts_with(['{', ',', ')', '=', '(']);
                    if depth == 0 && braces && !goes_on {
                        return &rest[..i];
                    }
                }
                ';' if depth == 0 => return &rest[..i],
                '\n' if depth == 0 && !braces => {
                    let before = rest[..i].trim_end();
                    if !before.ends_with(['>', '=', ',', '(', '|', '&']) && self.is_script() {
                        return &rest[..i];
                    }
                }
                _ => {}
            }
        }
        rest
    }

    fn fails(&self, body: &str) -> bool {
        static GO: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\.(?:Error|Fatal|Fail)\w*\b|\bpanic\s*\(|\b(?i:assert|require|expect|check|verify|must|ensure|compare|want|equal)\w*\s*[.(]|[(,]\s*(?:t|tb)\s*[,)]",
            )
        });
        static OTHER: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"(?i:assert|expect|verify|check|should|ensure|\bmust|fail|\braise\b|\bthrow\b|validate|confirm)|\brequire\w|\.equals?\(|\b[tT]\.is\(",
            )
        });
        match self.language {
            Language::Go => GO.is_match(body),
            _ => OTHER.is_match(body),
        }
    }
}

/// The text of a function's parameters; `text` begins behind its name.
fn parameters(text: &str) -> &str {
    let arrow = text.find("=>").unwrap_or(text.len());
    let Some(open) = text[..arrow].find('(') else {
        return &text[..arrow.min(200)];
    };
    let mut depth = 0usize;
    for (i, c) in text[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &text[open..open + i];
        }
    }
    ""
}

/// Whether a file is there for the tests, by its path.
fn is_support(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    Language::is_test_file(std::path::Path::new(&path))
        || [
            "test", "spec", "helper", "support", "fixture", "util", "assert", "check", "common",
        ]
        .iter()
        .any(|w| path.contains(w))
}
