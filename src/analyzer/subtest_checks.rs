//! Whether the body of a subtest can reach something that fails it, where
//! the analysis credits no assertion there: the function it calls may be a
//! closure of the test around it, a value that holds one, or a helper that
//! nobody can look into. Only a body that surely reaches nothing is held
//! against a subtest.

use super::ScannedFile;
use super::inert::{Span, brief, callee, is_closure, named, short, span, tail};
use super::subtest_bodies::{Expr, Values, read as read_expr};
use super::subtest_changes::Changes;
use super::subtest_fakes::Made;
use super::subtest_held::Held;
use super::subtest_names::{
    BUILT_IN, BUILT_IN_METHODS, BUILT_IN_OBJECTS, NO_CHECKS, OF_HANDLES, is_std, names_an_assertion,
};
use super::subtests::{Named, has_word, literal};
use crate::dataflow::helpers::{GoHandle, go_handle};
use crate::dataflow::{js_names, py_names};
use crate::language::Language;
use regex::Regex;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;
use tree_sitter::Node;

/// The most of a helper's body that is read.
const MOST_BYTES: usize = 20_000;
/// The most functions of one name that are told apart.
const NAMESAKES: usize = 8;
/// The most functions that are looked into for one helper.
const MOST_FUNCTIONS: usize = 200;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// What a file says of the calls in it, by their places.
#[derive(Default)]
pub(super) struct Code<'s> {
    pub(super) calls: Vec<Call<'s>>,
    /// What each name of a function's own stands for, by where it is given.
    names: HashMap<&'s str, Vec<(usize, Value)>>,
    /// Where something is thrown, or the run is made to fail:
    /// `process.exitCode = 1`.
    pub(super) throws: Vec<usize>,
    /// Where something is asserted by a statement of the language.
    pub(super) asserts: Vec<usize>,
    /// What its names stand for, for a body that is handed over.
    pub(super) values: Values<'s>,
    /// Fields and keys that hold a function.
    pub(super) holders: HashSet<&'s str>,
    /// The names that a test's own handle has: `t`, `tb`.
    pub handles: HashSet<&'s str>,
    /// Go: those of parameters that fail a test like it by their type:
    /// `require.TestingT`, `interface{ Errorf(string, ...any) }`.
    pub fails: HashSet<&'s str>,
    /// Go: those of them that can be a logger as well.
    pub small: HashSet<&'s str>,
    /// Go: where a handle is put somewhere else than into a call:
    /// `Checker{T: t}`, `x := t`, `fail := t.Fatalf`.
    pub(super) loose: Vec<usize>,
    /// Go: where one is put into a field of a struct, and the struct's type.
    pub(super) fields: Vec<(usize, &'s str)>,
    /// Where it is not: in calls, and where it is declared.
    kept: HashSet<usize>,
    /// The functions that another one gives back: `return () => check(n)`.
    /// And whether it is an object with functions.
    pub(super) given_back: Vec<(Span, bool)>,
    /// What is tried by something that keeps what went wrong, and goes on.
    pub(super) tries: Vec<Span>,
    /// What of it can stand for something with methods.
    pub(super) made: Made<'s>,
    /// What is put into it apart from where it is made.
    pub(super) changes: Changes<'s>,
    /// What each name of the file holds.
    pub(super) held: Held<'s>,
    /// The same by their names, before it is known what those stand for.
    named_back: Vec<(&'s str, usize)>,
    /// The parameters of every function, in order.
    given: Vec<(&'s str, usize)>,
    /// Go: where the parameters stand that fail a test, in order.
    taken_by: Vec<usize>,
    /// Go: the type parameters of the function that is read, and its end.
    generic: (usize, Vec<&'s str>),
    /// Those that the receiver of a method has, which can be a suite.
    pub suites: HashSet<&'s str>,
    /// Where the receiver of each method stands.
    receivers: HashSet<usize>,
    /// Those of every parameter.
    pub parameters: HashSet<&'s str>,
    /// The call around each of `calls`, by its place among them.
    pub(super) around: Vec<Option<usize>>,
    /// What runs only as a condition says, with that: a branch, or what
    /// follows one that returns.
    branches: Vec<(Span, &'s str)>,
    /// The ends of the functions around what is read.
    ends: Vec<usize>,
    /// The names that a loop or a function takes a row apart into.
    patterns: Vec<(usize, Vec<&'s str>)>,
    /// Those that are taken from the key of the same name.
    taken: HashSet<&'s str>,
    /// The strings that names hold; `None` for one that can change.
    texts: HashMap<&'s str, Option<String>>,
    /// The fields of Go's structs, in order.
    pub(super) structs: HashMap<&'s str, Vec<&'s str>>,
}

pub(super) struct Call<'s> {
    pub at: usize,
    pub end: usize,
    /// The first name of what is called, and the last: `c.check`.
    pub root: &'s str,
    pub name: &'s str,
    /// There is nothing between the two.
    pub direct: bool,
    /// The names among its arguments.
    pub given: Vec<&'s str>,
    /// All of its arguments, and those that stand for a function.
    pub args: Vec<Expr<'s>>,
    /// What is called, where that has no name: `row["check"](x)`,
    /// `make(t)(x)`.
    pub unnamed: Option<Expr<'s>>,
    /// All of what is called, where more stands between its first name and its
    /// last: `cases[i].run()`, `c.run.call(null)`.
    pub whole: Option<Expr<'s>>,
    /// It makes an object: `new Checker(t)`.
    pub made: bool,
    /// An assertion about nothing but constants: `assert.True(t, true)`.
    pub vain: bool,
    /// It is given an assertion by its name.
    pub names_assertion: bool,
    /// JavaScript: an assertion under a name of the file's own: `eq(total, 6)`
    /// after `import { equal as eq } from "node:assert"`.
    pub alias: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Value {
    Function(Span),
    /// A parameter.
    Given,
    /// The variable of a loop.
    Each,
    /// Anything else, and whether it was made with the test's handle.
    Other(bool),
}

/// Whether a parameter in Go fails a test like its handle, by its type: one
/// of the small interfaces that assertion libraries take.
fn fails_a_test(n: Node<'_>, generic: &[&str], source: &str) -> Option<GoHandle> {
    let of = n.child_by_field_name("type")?;
    let generic = generic.contains(&brief(of, source));
    go_handle(of, source).filter(|_| !generic)
}

/// Whether a parameter in Go is the handle of a test, by its type.
pub(super) fn is_handle(n: Node<'_>, source: &str) -> bool {
    let kind = n.child_by_field_name("type").and_then(|t| short(t, source));
    kind.is_some_and(|k| {
        let of = k.trim_start_matches('*');
        matches!(
            of,
            "testing.T" | "testing.B" | "testing.TB" | "testing.F" | "qt.C"
        ) || super::decl::is_go_handle_type(k, source)
    })
}

/// How many branches of a function are looked at for one call in it.
const MOST_BRANCHES: usize = 200;

impl<'s> Code<'s> {
    /// Notes what `n` says; called for every node in document order.
    pub fn note(&mut self, language: Language, n: Node<'_>, source: &'s str) {
        let kind = n.kind();
        self.note_branch(n, source);
        self.values.note(language, n, source);
        self.made.note(language, n, source);
        self.changes.note(language, n, source);
        if let Some(f) = callee(n) {
            self.note_call(language, n, f, source);
            return;
        }
        let go = language == Language::Go;
        let jvm = matches!(language, Language::Java | Language::Kotlin);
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
            "try_statement" | "try_expression" => {
                let mut handlers = named(n).into_iter().filter(|c| {
                    matches!(c.kind(), "catch_clause" | "except_clause" | "catch_block")
                });
                let goes_on = |c: Node<'_>| {
                    let ends = ["throw", "raise", "fail", "reject", "assert"];
                    !ends.iter().any(|w| text(c, source).contains(w))
                };
                if handlers.any(goes_on)
                    && let Some(body) = n.child_by_field_name("body").or(n.named_child(0))
                {
                    self.tries.push(span(body));
                }
            }
            "assert_statement" => self.asserts.push(n.start_byte()),
            "new_expression" | "object_creation_expression" => self.note_new(language, n, source),
            // Kotlin's `total shouldBe 6`.
            "infix_expression" if language == Language::Kotlin => {
                if let [left, name, right] = named(n)[..] {
                    self.note_infix(n, left, name, read_expr(language, right, source, 0), source);
                }
            }
            "composite_literal" if go => self.note_fields(n, source),
            "identifier" if go && self.is_handle(brief(n, source)) => {
                if !self.kept.contains(&n.start_byte()) {
                    self.loose.push(n.start_byte());
                }
            }
            "function_declaration" if go => {
                let of = n.child_by_field_name("type_parameters").map(named);
                let names = of.into_iter().flatten().filter_map(|p| p.named_child(0));
                self.generic = (n.end_byte(), names.map(|c| text(c, source)).collect());
            }
            "return_statement" => {
                for c in named(n) {
                    let all = match c.kind() {
                        "expression_list" => named(c),
                        _ => vec![c],
                    };
                    all.into_iter().for_each(|c| self.note_back(c, source));
                }
            }
            // `fun check(n: Int) = { … }`
            "function_body" => {
                if let [one] = named(n)[..] {
                    self.note_back(one, source);
                }
            }
            // Kotlin's `Pay.find(4)!!`.
            "postfix_expression" | "postfix_unary_expression" | "unary_expression"
                if language == Language::Kotlin && tail(n, source).ends_with("!!") =>
            {
                self.throws.push(n.start_byte());
            }
            // `value as Int`, but not `as?`; `(Integer) value`.
            "as_expression" | "cast_expression" if jvm => {
                let safe = text(n, source).contains(" as? ");
                let of = n.child_by_field_name("type").map_or("", |t| t.kind());
                if !safe && !of.contains("integral") && !of.contains("floating") {
                    self.throws.push(n.start_byte());
                }
            }
            // `totals[refund(10, 4)]`
            "index_expression" | "array_access" if jvm => {
                let index = named(n).pop().map_or("", |i| text(i, source));
                if index.contains('(') {
                    self.throws.push(n.start_byte());
                }
            }
            // Kotlin's `throw` is a jump.
            "jump_expression" if text(n, source).starts_with("throw") => {
                self.throws.push(n.start_byte());
            }
            "method_declaration" if language == Language::Go => {
                let receiver = n.child_by_field_name("receiver").map(named);
                let first = receiver.and_then(|r| r.first()?.child_by_field_name("name"));
                self.receivers.extend(first.map(|r| r.start_byte()));
                self.suites.extend(first.map(|r| text(r, source)));
            }
            "parameter_declaration" | "variadic_parameter_declaration" => {
                let handle = is_handle(n, source);
                let generic = match self.generic.0 > n.start_byte() {
                    true => &self.generic.1[..],
                    false => &[],
                };
                let fails = fails_a_test(n, generic, source).filter(|_| !handle);
                let mut w = n.walk();
                for c in n.children_by_field_name("name", &mut w) {
                    self.give(c, Value::Given, source);
                    self.kept.insert(c.start_byte());
                    if handle || fails.is_some() {
                        self.taken_by.push(c.start_byte());
                    }
                    if handle {
                        self.handles.insert(text(c, source));
                    } else if let Some(is) = fails {
                        self.fails.insert(text(c, source));
                        if is == GoHandle::Small {
                            self.small.insert(text(c, source));
                        }
                    }
                }
            }
            "formal_parameters"
            | "parameters"
            | "lambda_parameters"
            | "inferred_parameters"
            | "function_value_parameters" => {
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
                    self.give_all(left, Value::Each, source);
                }
            }
            "arrow_function" | "lambda_expression" => {
                let body = n.child_by_field_name("body");
                if let Some(body) = body.filter(|b| b.kind() != "identifier") {
                    self.note_back(body, source);
                }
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
            // `{ run() { … } }`, `{ name, run }`
            "object" => {
                for c in named(n) {
                    let key = match c.kind() {
                        "method_definition" => c.child_by_field_name("name"),
                        "shorthand_property_identifier" => Some(c),
                        _ => None,
                    };
                    self.holders.extend(key.and_then(|k| short(k, source)));
                }
            }
            "pair" | "keyed_element" => {
                let parts = named(n);
                if let [key, .., value] = parts[..] {
                    let value = bare(value);
                    let key = bare(key);
                    let holds = is_closure(value, source)
                        || matches!(value.kind(), "identifier" | "selector_expression");
                    if holds && let Some(key) = short(key, source) {
                        self.holders.insert(key.trim_matches(['"', '\'']));
                    }
                }
            }
            "function_declaration" | "function_definition" | "generator_function_declaration" => {
                if let Some(c) = n.child_by_field_name("name") {
                    self.give(c, Value::Function(span(n)), source);
                }
            }
            "assignment_expression" | "assignment" if sets_exit_code(n, source) => {
                self.throws.push(n.start_byte());
            }
            // An import, in whatever form, holds no value: what it is called
            // for is what the definitions say.
            "variable_declarator" if js_names::is_import(n, source) => {}
            "assignment" if py_names::of_module(n, source).is_some() => {}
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

    /// Go: a handle that a struct of the package keeps, `&Kit{tb: tb}`, is used
    /// by its methods alone, and those are followed where they are called.
    fn note_fields(&mut self, n: Node<'_>, source: &'s str) {
        let parts = n
            .child_by_field_name("type")
            .zip(n.child_by_field_name("body"));
        let Some((ty, body)) = parts.filter(|(t, _)| t.kind() == "type_identifier") else {
            return;
        };
        for value in named(body) {
            let value = match named(value)[..] {
                [key, value] if value.kind() == "literal_element" => {
                    self.kept.insert(key.start_byte());
                    value
                }
                _ => value,
            };
            let value = bare(value);
            if value.kind() == "identifier" && self.is_handle(brief(value, source)) {
                self.kept.insert(value.start_byte());
                self.fields.push((value.start_byte(), text(ty, source)));
            }
        }
    }

    /// Go: whether `name` is, at `at`, what the method around it is called
    /// on. To be asked in document order.
    pub fn is_receiver(&self, name: &str, at: usize) -> bool {
        let last = self.names.get(name).and_then(|all| all.last());
        last.is_some_and(|(p, _)| *p < at && self.receivers.contains(p))
    }

    /// Whether the function at `span` has a parameter that fails a test.
    pub fn takes_handle(&self, span: Span) -> bool {
        let from = self.taken_by.partition_point(|at| *at < span.0);
        self.taken_by.get(from).is_some_and(|at| *at < span.1)
    }

    /// The parameters of the function at `span`, and of those in it, in order.
    pub fn given_in(&self, span: Span) -> &[(&'s str, usize)] {
        let first = self.given.partition_point(|(_, at)| *at < span.0);
        let last = self.given.partition_point(|(_, at)| *at < span.1);
        &self.given[first..last.max(first)]
    }

    /// Notes the function that `n` is or names, which is given back.
    fn note_back(&mut self, n: Node<'_>, source: &'s str) {
        let mut n = n;
        // Not one call within the other: there may be any number.
        while n.kind() == "parenthesized_expression"
            && let Some(inner) = named(n).into_iter().find(|c| !c.is_extra())
        {
            n = inner;
        }
        let object = matches!(
            n.kind(),
            "object" | "object_literal" | "object_creation_expression" | "composite_literal"
        );
        if object || is_closure(n, source) {
            self.given_back.push((span(n), object));
        } else if n.kind() == "identifier" {
            self.named_back.push((text(n, source), n.start_byte()));
        }
    }

    /// Whether a name is that of something that fails a test.
    pub fn is_handle(&self, name: &str) -> bool {
        self.handles.contains(name) || self.fails.contains(name)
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
        // `_ = t` hands it to nobody.
        if brief(left, source) == "_" {
            self.kept.insert(one.start_byte());
        }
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
            if !matches!(last.1, Value::Given | Value::Each) {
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
            let name = brief(c, source);
            self.is_handle(name) || name == "self" || name.ends_with(".T()")
        };
        match n.kind() {
            "call_expression" | "call" => n.child_by_field_name("arguments").is_some_and(|a| {
                let mut w = a.walk();
                a.named_children(&mut w).any(handle)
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
            if matches!(value, Value::Given | Value::Each) {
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
                    let all = named(n).into_iter();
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
        let given_here = |c: &Node<'_>| matches!(c.kind(), "value_arguments" | "call_suffix");
        // Kotlin's `dynamicTest("a") { … }` is a call of the call, which is
        // one in itself: the block is only one more argument.
        if language == Language::Kotlin
            && f.kind() == "call_expression"
            && !named(n).iter().any(given_here)
        {
            return;
        }
        let last = member.unwrap_or(f);
        let unnamed = matches!(
            f.kind(),
            "subscript" | "subscript_expression" | "index_expression" | "call_expression" | "call"
        ) || is_closure(bare(f), source);
        let args = n.child_by_field_name("arguments").or_else(|| {
            let mut w = n.walk();
            let mut all = n.named_children(&mut w);
            all.find(given_here)
        });
        // `t.Fatal(…)` and `check(t)` keep the handle where it is seen.
        if language == Language::Go {
            let member = f.kind() == "selector_expression";
            self.kept.extend(
                member
                    .then(|| f.named_child(0))
                    .flatten()
                    .map(|o| o.start_byte()),
            );
            let all = args.map(named).unwrap_or_default();
            self.kept.extend(all.iter().map(|a| a.start_byte()));
        }
        let mut given = Vec::new();
        let mut names_assertion = false;
        if let Some(args) = args {
            let mut w = args.walk();
            for a in args.named_children(&mut w) {
                let a = if a.kind() == "keyword_argument" || a.kind() == "value_argument" {
                    named(a).pop().unwrap_or(a)
                } else {
                    a
                };
                names_assertion |= names_an_assertion(text(a, source));
                match a.kind() {
                    "identifier" | "simple_identifier" | "self" => given.push(text(a, source)),
                    // `s.T()` of testify.
                    "call_expression" if tail(a, source).ends_with(".T()") => {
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
        let first = if is_name { text(root, source) } else { "" };
        let of = object.map_or(root.end_byte(), |o| o.end_byte());
        let handle = |w: &str| self.handles.contains(w);
        let direct = of == root.end_byte()
            && source
                .get(of..last.start_byte())
                .is_some_and(|b| matches!(b.trim(), "." | "?."));
        let way = source.get(root.start_byte()..last.start_byte());
        let has_whole = is_name && !unnamed && !direct && root.id() != last.id();
        let whole = has_whole && way.is_some_and(|w| w.len() < 200 && !w.contains('('));
        self.calls.push(Call {
            at: n.start_byte(),
            end: n.end_byte(),
            root: first,
            name,
            direct,
            whole: whole.then(|| read_expr(language, f, source, 0)),
            given,
            args: args_of(language, args, source),
            unnamed: unnamed.then(|| read_expr(language, f, source, 0)),
            made: false,
            names_assertion,
            alias: false,
            vain: is_known_assertion(first, name) && says_nothing(brief(n, source), handle),
        });
    }

    fn note_new(&mut self, language: Language, n: Node<'_>, source: &'s str) {
        let of = ["constructor", "type"];
        let Some(of) = of.iter().find_map(|f| n.child_by_field_name(f)) else {
            return;
        };
        let args = n.child_by_field_name("arguments");
        let names = args.map(named).unwrap_or_default().into_iter();
        let plain = |a: &Node<'_>| matches!(a.kind(), "identifier" | "this");
        self.calls.push(Call {
            at: n.start_byte(),
            end: n.end_byte(),
            root: text(of, source),
            name: text(of, source),
            direct: false,
            given: names.filter(plain).map(|a| text(a, source)).collect(),
            args: args_of(language, args, source),
            unnamed: None,
            whole: None,
            made: true,
            names_assertion: false,
            alias: false,
            vain: false,
        });
    }

    fn note_infix(
        &mut self,
        n: Node<'_>,
        left: Node<'_>,
        name: Node<'_>,
        right: Expr<'s>,
        source: &'s str,
    ) {
        self.calls.push(Call {
            at: n.start_byte(),
            end: n.end_byte(),
            // What it is called on is judged by itself.
            root: "",
            name: text(name, source),
            direct: left.kind() == "identifier",
            given: Vec::new(),
            args: vec![right],
            unnamed: None,
            whole: None,
            made: false,
            names_assertion: false,
            alias: false,
            vain: false,
        });
    }

    /// Notes which calls are assertions by what the file imports.
    pub fn note_aliases(&mut self, language: Language, root: Node<'_>, source: &str) {
        if !matches!(
            language,
            Language::JavaScript | Language::TypeScript | Language::Tsx
        ) {
            return;
        }
        let aliases = crate::dataflow::js_names::aliases(root, source);
        if aliases.is_empty() {
            return;
        }
        for c in &mut self.calls {
            let Some(of) = aliases.get(c.root).filter(|of| !of.is_empty()) else {
                continue;
            };
            let bare = c.root == c.name && c.unnamed.is_none();
            let name = match bare {
                true => of.rsplit('.').next().unwrap_or(of),
                false => c.name,
            };
            // `expect(total)` is only the beginning of one.
            if (bare || c.direct)
                && of.starts_with("assert")
                && super::subtest_names::is_script_assertion(name)
            {
                let text = source.get(c.at..c.end).unwrap_or("");
                c.vain = says_nothing(text, |w| self.handles.contains(w));
                c.alias = !c.vain;
            }
        }
    }

    /// To be called when every node was noted.
    fn note_branch(&mut self, n: Node<'_>, source: &'s str) {
        while self.ends.last().is_some_and(|end| *end <= n.start_byte()) {
            self.ends.pop();
        }
        match n.kind() {
            "if_statement" | "if_expression" | "ternary_expression" => {
                let of = n.child_by_field_name("condition").or(n.named_child(0));
                if let Some(of) = of {
                    let within = (of.end_byte(), n.end_byte());
                    self.branches.push((within, text(of, source)));
                }
            }
            "binary_expression" => {
                let is_and = |o: Node<'_>| matches!(text(o, source), "&&" | "||");
                let left = n.child_by_field_name("left");
                if n.child_by_field_name("operator").is_some_and(is_and)
                    && let Some(left) = left
                {
                    let within = (left.end_byte(), n.end_byte());
                    self.branches.push((within, text(left, source)));
                }
            }
            "return_statement" => {
                let at = n.start_byte();
                let holds = |(of, _): &&(Span, &str)| of.0 <= at && at < of.1;
                let end = self.ends.last().copied();
                let of = self.branches.iter().rev().take(MOST_BRANCHES).find(holds);
                if let Some((&(of, condition), end)) = of.zip(end).filter(|(b, e)| b.0.1 < *e) {
                    self.branches.push(((of.1, end), condition));
                }
            }
            _ if n.child_by_field_name("body").is_some() => self.ends.push(n.end_byte()),
            _ => {}
        }
    }

    /// Whether what is at `at` in `part` runs only if something else than
    /// `called`, that it is there, is so.
    pub fn is_decided(&self, part: Span, at: usize, called: &str) -> bool {
        let from = self.branches.partition_point(|(b, _)| b.0 < part.0);
        let to = self.branches.partition_point(|(b, _)| b.0 <= at);
        let all = self.branches.get(from..to).unwrap_or_default();
        crate::walk::count(all.len().min(MOST_BRANCHES));
        let holds = |(b, condition): &(Span, &str)| at < b.1 && !condition.contains(called);
        all.len() > MOST_BRANCHES || all.iter().any(holds)
    }

    pub fn finish(&mut self) {
        self.branches.sort_by_key(|(b, _)| *b);
        for of in self.names.values_mut() {
            of.sort_by_key(|(at, _)| *at);
        }
        self.calls.sort_by_key(|c| c.at);
        let mut open: Vec<usize> = Vec::new();
        for (i, c) in self.calls.iter().enumerate() {
            while open.last().is_some_and(|o| self.calls[*o].end <= c.at) {
                open.pop();
            }
            self.around.push(open.last().copied());
            open.push(i);
        }
        self.patterns.sort_by_key(|(at, _)| *at);
        let given = self.names.iter().flat_map(|(name, of)| {
            let of = of.iter().filter(|(_, v)| matches!(v, Value::Given));
            of.map(|(at, _)| (*name, *at))
        });
        let own = |(name, at): &(&str, usize)| {
            !matches!(*name, "self" | "cls") && !self.receivers.contains(at)
        };
        self.given = given.filter(own).collect();
        self.given.sort_by_key(|(_, at)| *at);
        for (name, at) in std::mem::take(&mut self.named_back) {
            if let Some(Value::Function(span)) = self.value_of(name, (0, usize::MAX), at) {
                self.given_back.push((span, false));
            }
        }
        self.given_back.sort_unstable();
        self.throws.sort_unstable();
        self.asserts.sort_unstable();
        self.loose.sort_unstable();
        self.fields.sort_unstable();
        self.values.finish();
        self.changes.finish();
        self.made.finish(&self.changes);
    }

    /// What `name` stands for in the function at `within`: the last value
    /// it is given before `at`, or the first when a later one is hoisted.
    pub(super) fn value_of(&self, name: &str, within: Span, at: usize) -> Option<Value> {
        let all = self.names.get(name)?;
        let from = all.partition_point(|(p, _)| *p < within.0);
        let to = all.partition_point(|(p, _)| *p < within.1);
        let here = &all[from..to];
        let before = here.partition_point(|(p, _)| *p < at);
        here.get(before.saturating_sub(1)).map(|(_, v)| *v)
    }
}

/// What a call is given, as far as it can stand for functions.
fn args_of<'s>(language: Language, args: Option<Node<'_>>, source: &'s str) -> Vec<Expr<'s>> {
    let all = args.map(named).unwrap_or_default();
    if all.len() > 64 {
        return vec![Expr::Open];
    }
    let of = all.into_iter().filter(|a| !a.kind().contains("comment"));
    of.map(|a| read_expr(language, a, source, 0)).collect()
}

/// JavaScript: `process.exitCode = 1`.
fn sets_exit_code(n: Node<'_>, source: &str) -> bool {
    let of = |f: &str| n.child_by_field_name(f).map_or("", |c| brief(c, source));
    of("left") == "process.exitCode" && of("right") != "0"
}

/// Words that stand before a bracket and call nothing.
#[rustfmt::skip]
const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "with", "return", "function", "await", "async",
    "typeof", "void", "delete", "and", "or", "not", "in", "is", "of", "lambda", "elif", "except",
    "yield", "new", "super", "this", "func", "go", "defer", "select", "case", "when", "fun", "try",
    "synchronized", "constructor", "init", "__init__", "else", "do", "from",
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
pub(super) fn fields<'s>(n: Node<'_>, source: &'s str) -> Vec<&'s str> {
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

/// Whether what is called is an assertion of a library, and not one that
/// always fails: `assert.Fail(t, "…")` is reached or it is not.
fn is_known_assertion(root: &str, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let fails = lower.contains("fail") || lower.contains("reach");
    let bare = matches!(
        name,
        "assertTrue"
            | "assertFalse"
            | "assertEquals"
            | "assertNotEquals"
            | "assertSame"
            | "assertNull"
            | "assertNotNull"
    );
    !fails && (matches!(root, "assert" | "expect" | "require") || bare)
}

/// Whether an assertion names nothing but itself, the test's handle and
/// constants: `assert.True(t, true, "refund")`, `expect(1).toBe(1)`.
fn says_nothing(call: &str, is_handle: impl Fn(&str) -> bool) -> bool {
    let mut quote = None;
    let (mut from, mut before, mut first) = (None, ' ', true);
    let mut escaped = false;
    // One more, for a name at the end.
    for (i, c) in call.char_indices().chain([(call.len(), ' ')]) {
        if let Some(q) = quote {
            let ends = c == q && !escaped;
            escaped = c == '\\' && !escaped;
            // `${total}` is something.
            if c == '{' && q == '`' {
                return false;
            }
            quote = (!ends).then_some(q);
            continue;
        }
        if c.is_alphanumeric() || c == '_' || c == '$' {
            from = from.or(Some(i));
            continue;
        }
        if let Some(at) = from.take() {
            let word = &call[at..i];
            let plain = std::mem::take(&mut first)
                || before == '.'
                || word.starts_with(|c: char| c.is_ascii_digit())
                || matches!(word, "true" | "false" | "nil" | "null" | "undefined")
                || is_handle(word);
            if !plain {
                return false;
            }
        }
        if matches!(c, '"' | '\'' | '`') {
            quote = Some(c);
        }
        if !c.is_whitespace() {
            before = c;
        }
    }
    !call.is_empty()
}

/// The functions that the sources of one language declare.
pub(super) struct Helpers<'f> {
    pub language: Language,
    files: &'f [ScannedFile],
    /// The files that are test code, for whole tests as for subtests.
    test_code: &'f BTreeSet<String>,
    heads: OnceCell<Heads<'f>>,
    operators: OnceCell<Vec<(&'static str, usize, Span)>>,
    asked: RefCell<HashMap<String, Option<Says>>>,
    /// Those that were looked into, by their place and whether they are what
    /// is tested.
    bodies: RefCell<HashMap<(usize, usize, bool), Rc<Body<'f>>>>,
    /// What Go's files import.
    packages: RefCell<HashMap<usize, Packages<'f>>>,
    /// What stands before a bracket in what is tested.
    tested: OnceCell<HashSet<&'f str>>,
}

type Packages<'f> = Rc<HashMap<&'f str, bool>>;

/// Where each name is declared: the file, and the end of the name.
#[derive(Default)]
struct Heads<'f> {
    functions: HashMap<&'f str, Vec<(usize, usize)>>,
    classes: HashMap<&'f str, Vec<(usize, usize)>>,
    /// Go's types.
    types: HashSet<&'f str>,
    /// The types and the values of whole files that the tests have, by the
    /// file, and whether it is a type.
    in_tests: HashMap<&'f str, Vec<(usize, bool)>>,
}

/// What a function can do to a test that calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Says {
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
    pub fn new(
        language: Language,
        files: &'f [ScannedFile],
        test_code: &'f BTreeSet<String>,
    ) -> Self {
        Self {
            language,
            files,
            test_code,
            heads: OnceCell::new(),
            operators: OnceCell::new(),
            asked: RefCell::default(),
            bodies: RefCell::default(),
            packages: RefCell::default(),
            tested: OnceCell::new(),
        }
    }

    /// Whether a file is there for the tests.
    pub fn is_test_code(&self, file: usize) -> bool {
        self.test_code.contains(&self.files[file].rel_path)
    }

    /// What the functions of this name can do to a test, with all that they
    /// call; `None` when none is declared here.
    pub fn can_fail(&self, name: &str) -> Option<Says> {
        if let Some(said) = self.asked.borrow().get(name) {
            return *said;
        }
        let heads = self.heads();
        let known = heads.functions.get_key_value(name);
        let said = known.map(|(name, _)| self.follow(name));
        self.asked.borrow_mut().insert(name.to_string(), said);
        said
    }

    /// Where the functions of this name are, when each is a part of what is
    /// tested, and there are few.
    pub fn product(&self, name: &str) -> Option<Vec<(usize, Span)>> {
        let all = self.heads().functions.get(name)?;
        let few = all.len() <= NAMESAKES;
        let tested = |(file, _): &(usize, usize)| !self.is_test_code(*file);
        (few && all.iter().all(tested)).then(|| {
            let of = all.iter().map(|&(file, end)| {
                let body = self.body(&self.files[file].source, end);
                (file, (end, end + body.len()))
            });
            of.collect()
        })
    }

    /// Whether a class of this name is there for the tests.
    pub fn is_class_of_tests(&self, name: &str) -> bool {
        let all = self.heads().classes.get(name).into_iter().flatten();
        all.into_iter().any(|(file, _)| self.is_test_code(*file))
    }

    /// Whether nothing of the project runs when an object of this class is
    /// made: there is one, which extends nothing, and has no constructor and
    /// no field with a value.
    pub fn makes_plainly(&self, name: &str) -> bool {
        let Some([(file, end)]) = self.heads().classes.get(name).map(Vec::as_slice) else {
            return false;
        };
        let source = &self.files[*file].source;
        let Some(rest) = source[*end..].trim_start().strip_prefix('{') else {
            return false;
        };
        // Up to the bracket that closes it, or further.
        let mut depth = 1;
        let closes = |c: char| {
            depth += i32::from(c == '{') - i32::from(c == '}');
            depth == 0
        };
        let Some(to) = rest.find(closes).filter(|to| *to <= MOST_BYTES) else {
            return false;
        };
        let body = &rest[..to];
        let sets = body.replace("==", "").replace("=>", "").contains('=');
        // A block or a constructor of its own, and what a string may hide.
        let own = format!("{name}(");
        let made = body.replace(&format!("new {own}"), "");
        !sets
            && !made.contains(&own)
            && !["constructor", "init", "static {", "static{", "\"", "'", "`"]
                .iter()
                .any(|w| body.contains(w))
    }

    /// The files of the tests that declare a type or a value of this name, and
    /// whether it is a type.
    pub fn declared_in_tests(&self, name: &str) -> &[(usize, bool)] {
        let all = &self.heads().in_tests;
        all.get(name).map_or(&[], Vec::as_slice)
    }

    /// Whether anything of the project is a function of this name.
    pub fn declares_function(&self, name: &str) -> bool {
        self.heads().functions.contains_key(name)
    }

    /// Whether what is tested declares or calls a function of this name.
    pub fn is_of_tested(&self, name: &str) -> bool {
        static CALL: LazyLock<Regex> = LazyLock::new(|| regex(r"(\w+)\s*(?:<[^<>()]*>)?\s*\("));
        let of = |i: &usize| self.files[*i].source.as_str();
        let all = self.tested.get_or_init(|| {
            let files = (0..self.files.len()).filter(|i| !self.is_test_code(*i));
            let calls = files.flat_map(|i| CALL.captures_iter(of(&i)));
            calls.filter_map(|c| Some(c.get(1)?.as_str())).collect()
        });
        all.contains(name)
    }

    /// The files of the tests that have a function of this name.
    pub fn functions_of_tests(&self, name: &str) -> impl Iterator<Item = usize> + '_ {
        let all = self.heads().functions.get(name).into_iter().flatten();
        all.map(|(file, _)| *file)
            .filter(|file| self.is_test_code(*file))
    }

    /// Kotlin: the operators that the tests define, by their signs.
    pub fn operators(&self) -> &[(&'static str, usize, Span)] {
        #[rustfmt::skip]
        const SIGNS: &[(&str, &str)] = &[
            ("plus", "+"), ("minus", "-"), ("times", "*"), ("div", "/"), ("rem", "%"),
            ("rangeTo", ".."), ("contains", " in "), ("get", "["), ("set", "["), ("invoke", "("),
            ("compareTo", "<"), ("compareTo", ">"), ("not", "!"), ("unaryMinus", "-"),
            ("unaryPlus", "+"), ("plusAssign", "+="), ("minusAssign", "-="), ("inc", "++"),
            ("dec", "--"), ("rangeUntil", "..<"), ("equals", "=="),
        ];
        if self.language != Language::Kotlin {
            return &[];
        }
        self.operators.get_or_init(|| {
            let all = &self.heads().functions;
            let of = SIGNS.iter().flat_map(|(name, sign)| {
                let of = all.get(name).into_iter().flatten();
                of.map(move |&(file, end)| (*sign, file, end))
            });
            let of = of.filter(|(_, file, end)| {
                let source = &self.files[*file].source;
                let line = source[..*end].rfind('\n').map_or(0, |i| i + 1);
                self.is_test_code(*file) && has_word(&source[line..*end], "operator")
            });
            let span = |file: usize, end: usize| {
                (end, end + self.body(&self.files[file].source, end).len())
            };
            of.map(|(sign, file, end)| (sign, file, span(file, end)))
                .collect()
        })
    }

    /// Whether what a class or a struct is made of is known: a type of the
    /// tests, which is read with it, or a class of what is tested.
    pub fn declares(&self, name: &str) -> bool {
        !self.declared_in_tests(name).is_empty() || self.heads().classes.contains_key(name)
    }

    /// The name of a file as others import it: `fakes` for `test/fakes.js`.
    pub fn stem(&self, file: usize) -> &'f str {
        let path = self.files[file].rel_path.as_str();
        let name = path.rsplit('/').next().unwrap_or(path);
        name.split('.').next().unwrap_or(name)
    }

    /// Go: whether the project has a type of this name.
    pub fn is_type(&self, name: &str) -> bool {
        self.heads().types.contains(name)
    }

    /// The names of the packages that a Go file imports, and whether each is
    /// one of Go's own.
    pub fn packages(&self, file: usize) -> Packages<'f> {
        static PATH: LazyLock<Regex> = LazyLock::new(|| regex(r#"(\w*)[ \t]*"([^"\s]+)""#));
        let mut known = self.packages.borrow_mut();
        let of = known.entry(file).or_insert_with(|| {
            let source = &self.files[file].source;
            // They stand before everything else.
            let end = source.find("\nfunc ").unwrap_or(source.len());
            let head = &source[..end];
            let names = PATH.captures_iter(head).flat_map(|c| {
                let of = |n: usize| c.get(n).map_or("", |m| &head[m.range()]);
                let path = of(2);
                // `math/rand/v2` is `rand`.
                let is_version = |p: &&str| {
                    p.strip_prefix('v')
                        .is_some_and(|n| n.parse::<u32>().is_ok())
                };
                let last = path.rsplit('/').find(|p| !is_version(p));
                let std = is_std(path);
                [(of(1), std), (last.unwrap_or_default(), std)]
            });
            Rc::new(names.filter(|(n, _)| !n.is_empty()).collect())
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
                let tested = tested || !self.is_test_code(file);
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
            return OF_HANDLES.contains(&name) || self.packages(file).contains_key(object);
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
        static MADE: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"(?m)\b(?:class|object|record|enum|interface)\s+(\w+)|^type\s+(?P<go>\w+)|^(?:export\s+)?(?:(?:private|internal|const|lateinit)\s+)?(?:const|let|var|val)\s+(\w+)|^(?P<py>\w+)\s*=[^=]",
            )
        });
        // Go: `var (`, and `var a, b = …`.
        static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"(?m)^(?:(var|const)|type)[ \t]*\(((?s:.*?))^\)|^(var|const)[ \t]+(\w+[ \t]*,.*)$",
            )
        });
        static NAMES: LazyLock<Regex> = LazyLock::new(|| {
            regex(r"(?m)^[ \t]*(\w+(?:[ \t]*,[ \t]*\w+)*)(?:[ \t]*=|[ \t]+[^\s:=]|[ \t]*$)")
        });
        static CLASS: LazyLock<Regex> = LazyLock::new(|| regex(r"\bclass\s+(\w+)"));
        static TYPE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?m)^type\s+(\w+)"));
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
        // `dynamicTest("a") { … }` is a call, not the head of a function.
        static KOTLIN: LazyLock<Regex> =
            LazyLock::new(|| regex(r"\bfun\s+(?:<[^>]*>\s*)?(?:[\w<>?]+\.)?(\w+)"));
        let pattern = match self.language {
            Language::Kotlin => &*KOTLIN,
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
            if self.is_test_code(i) {
                for c in MADE.captures_iter(&f.source) {
                    let is_type = c.get(1).or(c.name("go"));
                    let value = c.get(3).or(c.name("py"));
                    let Some(of) = is_type.or(value) else {
                        continue;
                    };
                    let is_type = is_type.is_some();
                    let all = out.in_tests.entry(&f.source[of.range()]).or_default();
                    all.push((i, is_type));
                }
            }
            if self.language == Language::Go && self.is_test_code(i) {
                for c in BLOCK.captures_iter(&f.source) {
                    let is_type = c.get(1).or(c.get(3)).is_none();
                    let inside = c.get(2).or(c.get(4)).map_or("", |m| m.as_str());
                    let lines = NAMES.captures_iter(inside).filter_map(|c| c.get(1));
                    for name in lines.flat_map(|m| m.as_str().split(',')) {
                        let all = out.in_tests.entry(name.trim()).or_default();
                        if all.last() != Some(&(i, is_type)) {
                            all.push((i, is_type));
                        }
                    }
                }
            }
            if self.language == Language::Go {
                let types = TYPE.captures_iter(&f.source).filter_map(|c| c.get(1));
                out.types.extend(types.map(|m| &f.source[m.range()]));
                continue;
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
                r"\.(?:Error|Fatal|Fail|Panic|Exit|Goexit)\w*\b|\bpanic\s*\(|\b(?i:assert|require|expect|check|verify|must|ensure|compare|want|equal)\w*\s*[.(]|[(,]\s*(?:t|tb)\s*[,)]",
            )
        });
        static OTHER: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"(?i:assert|expect|verify|check|should|ensure|\bmust|fail|\braise\b|\bthrow\b|validate|confirm|\bexit)|\brequire\w|\.equals?\(|\b[tT]\.is\(",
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
