//! What a subtest runs when that is not written in its call.
//!
//! The rule: a body that is handed over (`t.Run("refund", testRefund)`,
//! `cases.refund`, `s.refund`, `quiet(testRefund)`, `this::refund`, the field
//! of a table's row) is followed to where it is written, and judged there as
//! if it were written in the call. Where that is the project's and checks
//! nothing, a tag on the subtest is no evidence. Where it cannot be said for
//! certain which function runs (another module's, a generated one, one that is
//! written twice or given anew), nothing is held against the subtest, and the
//! report says that its body was not read.

use super::inert::{Span, brief, callee, head, is_closure, named, span, tail};
use super::subtest_checks::Code;
use super::subtests::literal;
use crate::dataflow::js_names;
use crate::language::Language;
use std::collections::HashMap;
use tree_sitter::Node;

/// How deep an expression is read, and how many steps it is followed.
const DEEPEST: usize = 12;
/// How many values of one name are told apart.
const NAMESAKES: usize = 64;
/// How many elements of tables are looked at for one subtest, and of what a
/// call in it is given.
const MOST_ROWS: usize = 5_000;
const MOST_GIVEN: usize = 200;

/// The body of a subtest.
#[derive(Debug, Clone)]
pub(super) enum Body<'s> {
    /// It is written in the call.
    Here,
    /// It is what this stands for.
    Given(Expr<'s>),
}

/// An expression, as far as it can stand for a function.
#[derive(Debug, Clone)]
pub(super) enum Expr<'s> {
    /// A function that is written there.
    Function(Span),
    /// `testRefund`, and where that stands.
    Name(&'s str, usize),
    /// `s.refund`: what it is of, the name, where it stands and all of it.
    Member(Box<Expr<'s>>, &'s str, Span, Box<str>),
    /// `this::refund`, by what the function is called where it stands.
    Method(Box<str>),
    /// `cases["refund"]`, `row[1]`; without a key where that is worked out.
    Index(Box<Expr<'s>>, Option<Box<str>>),
    /// What a call gives back: where it stands, and what it is given.
    Call(Span, Vec<Expr<'s>>),
    /// `[]func(*testing.T){a, b}`, `{ refund: a }`.
    List(List<'s>),
    /// One of what is in it: the variable of a loop.
    Each(Box<Expr<'s>>),
    /// `Object.entries(cases)`: pairs of a key and what it has.
    Entries(Box<Expr<'s>>),
    /// One or the other: `quick ? a : b`.
    Either(Vec<Expr<'s>>),
    /// A string or a number: no function.
    Data,
    /// A parameter of the function that starts there.
    Param(usize),
    /// Not known.
    Open,
}

/// The elements of a list, a map or a struct.
#[derive(Debug, Clone)]
pub(super) struct List<'s> {
    /// Go: the type that it is one of, and that of what is in it.
    own: Type<'s>,
    of: Type<'s>,
    /// By where they stand, with their keys.
    items: Vec<(Span, Option<Box<str>>, Expr<'s>)>,
    /// It has more than is written there.
    more: bool,
}

/// A struct of Go's, by which its fields have an order.
#[derive(Debug, Clone, Default)]
enum Type<'s> {
    #[default]
    None,
    Named(&'s str),
    Fields(Vec<&'s str>),
}

/// What a name stands for.
#[derive(Debug)]
struct Value<'s> {
    at: usize,
    /// Where it is known.
    within: Span,
    /// `None` for a declaration without a value.
    is: Option<Expr<'s>>,
    /// It was declared before: `refund = other`.
    again: bool,
}

/// What the names of a file stand for.
#[derive(Debug, Default)]
pub(super) struct Values<'s> {
    of: HashMap<&'s str, Vec<Value<'s>>>,
    /// The scopes around the node that is read.
    open: Vec<Span>,
    /// Functions that are run for each element of something, by where they
    /// start: `cases.forEach(c => …)`.
    each: HashMap<usize, Expr<'s>>,
    /// The same where each element is a list of what the parameters are:
    /// `test.each([[1, 2]])("…", (a, b) => …)`.
    spread: HashMap<usize, Expr<'s>>,
}

/// What a name comes to at a place.
enum Known<'c, 's> {
    /// And whether it is a variable of the whole file.
    Is(&'c Expr<'s>, bool),
    /// Nothing in the file declares it there.
    Nothing,
    /// More than one, or a parameter.
    Unclear,
}

impl<'s> Values<'s> {
    /// Notes what `n` declares; called for every node in document order.
    pub fn note(&mut self, language: Language, n: Node<'_>, source: &'s str) {
        let at = n.start_byte();
        while self.open.last().is_some_and(|s| s.1 <= at) {
            self.open.pop();
        }
        let field = |f: &str| n.child_by_field_name(f);
        let go = language == Language::Go;
        // A function's own name is known around it.
        if matches!(
            n.kind(),
            "function_declaration" | "generator_function_declaration"
        ) && !go
            && let Some(name) = field("name")
        {
            self.give(name, Some(Expr::Function(span(n))), false, source);
        }
        if opens_scope(n.kind()) {
            self.open.push(span(n));
        }
        match n.kind() {
            "short_var_declaration" | "assignment_statement" => {
                let (Some(left), Some(right)) = (field("left"), field("right")) else {
                    return;
                };
                let again = n.kind() == "assignment_statement";
                let (left, right) = (named(left), named(right));
                for (i, name) in left.iter().enumerate() {
                    let value = right.get(i).filter(|_| right.len() == left.len());
                    let value = value.map_or(Expr::Open, |v| read(language, *v, source, 0));
                    self.give(*name, Some(value), again, source);
                }
            }
            "var_spec" | "const_spec" => {
                let values = field("value").map(named).unwrap_or_default();
                let mut w = n.walk();
                let names: Vec<Node<'_>> = n.children_by_field_name("name", &mut w).collect();
                for (i, name) in names.iter().enumerate() {
                    let value = match values.get(i).filter(|_| values.len() == names.len()) {
                        Some(v) => Some(read(language, *v, source, 0)),
                        None => (!values.is_empty()).then_some(Expr::Open),
                    };
                    self.give(*name, value, false, source);
                }
            }
            "range_clause" => {
                let over = field("right").map_or(Expr::Open, |r| read(language, r, source, 0));
                let left = field("left").map(named).unwrap_or_default();
                if let [key, rest @ ..] = &left[..] {
                    self.give(*key, Some(Expr::Data), false, source);
                    for value in rest {
                        let each = Expr::Each(Box::new(over.clone()));
                        self.give(*value, Some(each), false, source);
                    }
                }
            }
            "parameter_declaration" | "variadic_parameter_declaration" => {
                let mut w = n.walk();
                for name in n.children_by_field_name("name", &mut w) {
                    self.give(name, Some(self.param()), false, source);
                }
            }
            // `const { price } = require("./shop")` holds nothing: it is what
            // the definitions say.
            "variable_declarator" if js_names::is_import(n, source) => {}
            "variable_declarator" => {
                let value = field("value").map(|v| read(language, v, source, 0));
                if let Some(name) = field("name") {
                    self.take_apart(name, value, source);
                }
            }
            "property_declaration" if language == Language::Kotlin => {
                let parts = named(n);
                let name = parts.iter().find(|c| c.kind() == "variable_declaration");
                let value = parts.last().filter(|v| {
                    !v.kind().contains("declaration") && !v.kind().contains("modifier")
                });
                if let Some(name) = name.and_then(|d| d.named_child(0)) {
                    // A property can have a delegate or a getter.
                    let value = value.map(|v| read(language, *v, source, 0));
                    self.give(name, value, false, source);
                }
            }
            "for_in_statement" => {
                let over = field("right").map_or(Expr::Open, |r| read(language, r, source, 0));
                let of = field("operator").is_some_and(|o| o.kind() == "of");
                let one = if of { each(over) } else { Expr::Data };
                if let Some(left) = field("left") {
                    self.take_apart(left, Some(one), source);
                }
            }
            "enhanced_for_statement" => {
                let over = field("value").map_or(Expr::Open, |r| read(language, r, source, 0));
                if let Some(name) = field("name") {
                    self.give(name, Some(each(over)), false, source);
                }
            }
            "assignment_expression" => {
                if let Some(left) = field("left") {
                    let value = field("right").map_or(Expr::Open, |r| read(language, r, source, 0));
                    if matches!(left.kind(), "identifier") {
                        self.give(left, Some(value), true, source);
                    }
                }
            }
            "formal_parameter" => {
                if let Some(name) = field("name") {
                    self.give(name, Some(self.param()), false, source);
                }
            }
            "function_value_parameters" | "lambda_parameters" => {
                for p in named(n) {
                    let name = p.named_child(0).filter(|_| p.kind() != "identifier");
                    self.give(name.unwrap_or(p), Some(self.param()), false, source);
                }
            }
            "arrow_function" | "function_expression" | "function" | "lambda_expression" => {
                self.parameters(n, source);
            }
            "call_expression" if is_script(language) => self.note_each(n, source),
            _ => {}
        }
        if matches!(
            n.kind(),
            "function_declaration" | "generator_function_declaration" | "method_definition"
        ) && !go
        {
            self.parameters(n, source);
        }
    }

    /// `cases.forEach((c) => …)`: the first parameter is each of them.
    fn note_each(&mut self, n: Node<'_>, source: &'s str) {
        if let Some((table, to)) = each_table(n, source) {
            let over = read(Language::JavaScript, table, source, 0);
            let is_list = |e: &Expr<'_>| matches!(e, Expr::List(l) if l.items.iter().all(|(_, k, _)| k.is_none()));
            let lists = match &over {
                Expr::List(l) => l.items.iter().filter(|(_, _, e)| is_list(e)).count(),
                _ => 0,
            };
            match &over {
                Expr::List(l) if lists == l.items.len() => {
                    self.spread.insert(to.start_byte(), each(over));
                }
                Expr::List(_) if lists == 0 => {
                    self.each.insert(to.start_byte(), each(over));
                }
                _ => {}
            }
            return;
        }
        let Some(f) = callee(n).filter(|f| f.kind() == "member_expression") else {
            return;
        };
        let name = f.child_by_field_name("property");
        if !name.is_some_and(|p| matches!(brief(p, source), "forEach" | "map" | "flatMap")) {
            return;
        }
        let args = n.child_by_field_name("arguments").map(named);
        let first = args.and_then(|a| a.first().copied());
        let on = f.child_by_field_name("object");
        if let (Some(first), Some(on)) = (first.filter(|a| is_closure(*a, source)), on) {
            let over = read(Language::JavaScript, on, source, 0);
            self.each.insert(first.start_byte(), each(over));
        }
    }

    /// The parameters of a function of JavaScript's, or of a lambda.
    fn parameters(&mut self, n: Node<'_>, source: &'s str) {
        let mut first = self.each.remove(&n.start_byte());
        let spread = self.spread.remove(&n.start_byte());
        let one = n.child_by_field_name("parameter");
        let all = n.child_by_field_name("parameters").map(|p| match p.kind() {
            "identifier" => vec![p],
            _ => named(p),
        });
        for (i, p) in one.into_iter().chain(all.into_iter().flatten()).enumerate() {
            // TypeScript has them in a node of their own.
            let p = p.child_by_field_name("pattern").unwrap_or(p);
            let part =
                |of: &Expr<'s>| Expr::Index(Box::new(of.clone()), Some(i.to_string().into()));
            let value = spread.as_ref().map(part).or_else(|| first.take());
            let value = value.unwrap_or(self.param());
            self.take_apart(p, Some(value), source);
        }
    }

    /// Gives a value to a name, or its parts to those of a pattern.
    fn take_apart(&mut self, name: Node<'_>, value: Option<Expr<'s>>, source: &'s str) {
        let mut open = vec![(name, value, 0)];
        while let Some((n, value, depth)) = open.pop() {
            let part = |key: Option<&str>| {
                let of = value.clone().filter(|v| !matches!(v, Expr::Open));
                Some(of.map_or(Expr::Open, |v| {
                    Expr::Index(Box::new(v), key.map(Into::into))
                }))
            };
            // `const { price } = shop;` is `shop.price`.
            let member = |key: &'s str, at: Node<'_>| match &value {
                Some(v @ (Expr::Name(on, _) | Expr::Member(_, on, ..))) => {
                    let on = match v {
                        Expr::Member(.., written) => written,
                        _ => *on,
                    };
                    let whole = (!on.is_empty()).then(|| format!("{on}.{key}"));
                    let whole = whole.unwrap_or_default().into_boxed_str();
                    Some(Expr::Member(Box::new(v.clone()), key, span(at), whole))
                }
                _ => part(Some(key)),
            };
            match n.kind() {
                "identifier" | "shorthand_property_identifier_pattern" | "simple_identifier" => {
                    let value = match n.kind() {
                        "shorthand_property_identifier_pattern" => member(brief(n, source), n),
                        _ => value,
                    };
                    self.give(n, value, false, source);
                }
                _ if depth > 3 => {}
                "array_pattern" => {
                    for (i, c) in named(n).into_iter().take(NAMESAKES).enumerate() {
                        open.push((c, part(Some(&i.to_string())), depth + 1));
                    }
                }
                "object_pattern" => {
                    for c in named(n).into_iter().take(NAMESAKES) {
                        let key = c.child_by_field_name("key");
                        match (key, c.child_by_field_name("value")) {
                            (Some(k), Some(v)) => {
                                let key = brief(k, source).trim_matches(['"', '\'']);
                                open.push((v, member(key, k), depth + 1));
                            }
                            // `run = fallback`
                            _ if c.kind() == "object_assignment_pattern" => {
                                if let Some(name) = c.named_child(0) {
                                    self.give(name, Some(Expr::Open), false, source);
                                }
                            }
                            _ if c.kind() == "shorthand_property_identifier_pattern" => {
                                open.push((c, value.clone(), depth + 1));
                            }
                            _ => open.push((c, Some(Expr::Open), depth + 1)),
                        }
                    }
                }
                _ => {
                    for c in named(n).into_iter().take(NAMESAKES) {
                        open.push((c, Some(Expr::Open), depth + 1));
                    }
                }
            }
        }
    }

    fn param(&self) -> Expr<'s> {
        Expr::Param(self.open.last().map_or(0, |s| s.0))
    }

    fn give(&mut self, name: Node<'_>, is: Option<Expr<'s>>, again: bool, source: &'s str) {
        let plain = matches!(
            name.kind(),
            "identifier" | "simple_identifier" | "shorthand_property_identifier_pattern"
        );
        let Some(text) = source.get(name.start_byte()..name.end_byte()) else {
            return;
        };
        // `tt := tt`
        if !plain || text == "_" || matches!(&is, Some(Expr::Name(of, _)) if *of == text) {
            return;
        }
        let within = self.open.last().copied().unwrap_or((0, source.len()));
        let at = name.start_byte();
        let all = self.of.entry(text).or_default();
        all.push(Value {
            at,
            within,
            is,
            again,
        });
    }

    /// To be called when every node was noted.
    pub fn finish(&mut self) {
        for all in self.of.values_mut() {
            all.sort_by_key(|v| v.at);
        }
    }

    /// Whether the file gives a variable something that it does not declare.
    pub fn changes(&self, name: &str) -> bool {
        self.of
            .get(name)
            .is_some_and(|all| all.iter().any(|v| v.again))
    }

    /// The function that a variable of the whole file is.
    pub fn function(&self, name: &str) -> Option<Span> {
        let outer = |v: &&Value<'_>| v.within.0 == 0 && !v.again;
        let first = self.of.get(name)?.iter().find(outer)?;
        match self.at(name, first.at) {
            Known::Is(Expr::Function(span), true) => Some(*span),
            _ => None,
        }
    }

    /// What `name` stands for at `at`: the value of its nearest declaration,
    /// when it is given no other.
    fn at(&self, name: &str, at: usize) -> Known<'_, 's> {
        let Some(all) = self.of.get(name) else {
            return Known::Nothing;
        };
        let holds = |v: &Value<'_>| v.within.0 <= at && at < v.within.1;
        let to = all.partition_point(|v| v.at <= at);
        // Those before come from further and further out; what is declared
        // later is known too: `function refund() {}`.
        let before = all[..to].iter().rev();
        let mut near = before.chain(&all[to..]).filter(|v| !v.again);
        let mut near = near.by_ref().take(4 * NAMESAKES);
        let Some(found) = near.find(|v| holds(v)) else {
            return match all.len() > 4 * NAMESAKES {
                true => Known::Unclear,
                false => Known::Nothing,
            };
        };
        let from = all.partition_point(|v| v.at < found.within.0);
        let to = all.partition_point(|v| v.at < found.within.1);
        let (mut given, mut twice) = (None, false);
        for v in all[from..to].iter().take(4 * NAMESAKES) {
            twice |= !v.again && v.within == found.within && v.at != found.at;
            if v.again {
                twice |= given.is_some();
                given = v.is.as_ref();
            }
        }
        if twice || to - from > 4 * NAMESAKES {
            return Known::Unclear;
        }
        match (&found.is, given) {
            (Some(is), None) | (None, Some(is)) => Known::Is(is, found.within.0 == 0),
            _ => Known::Unclear,
        }
    }
}

/// The table of `test.each([…])("…", (row) => …)`, and the function that is run
/// for each row of it.
pub(super) fn each_table<'t>(n: Node<'t>, source: &str) -> Option<(Node<'t>, Node<'t>)> {
    if n.kind() != "call_expression" {
        return None;
    }
    let inner = callee(n).filter(|f| f.kind() == "call_expression")?;
    let of = callee(inner).filter(|f| f.kind() == "member_expression")?;
    if brief(of.child_by_field_name("property")?, source) != "each" {
        return None;
    }
    let mut table = named(inner.child_by_field_name("arguments")?)
        .into_iter()
        .next()?;
    // `[…] as const`
    while matches!(
        table.kind(),
        "as_expression" | "satisfies_expression" | "parenthesized_expression"
    ) {
        table = named(table).into_iter().next()?;
    }
    let args = named(n.child_by_field_name("arguments")?);
    let to = args.into_iter().find(|a| is_closure(*a, source))?;
    (table.kind() == "array").then_some((table, to))
}

fn opens_scope(kind: &str) -> bool {
    (kind.contains("function") && !kind.contains("type") && !kind.contains("parameters")
        || kind.starts_with("for") && !kind.starts_with("formal"))
        || matches!(
            kind,
            "func_literal"
                | "lambda_expression"
                | "lambda_literal"
                | "method_declaration"
                | "method_definition"
                | "constructor_declaration"
                | "block"
                | "statement_block"
                | "class_body"
                | "enhanced_for_statement"
                | "if_statement"
                | "catch_clause"
                | "communication_case"
                | "expression_case"
                | "default_case"
        )
}

pub(super) fn is_script(language: Language) -> bool {
    matches!(
        language,
        Language::JavaScript | Language::TypeScript | Language::Tsx
    )
}

/// One of what is in `over`.
fn each(over: Expr<'_>) -> Expr<'_> {
    match over {
        Expr::Open => Expr::Open,
        over => Expr::Each(Box::new(over)),
    }
}

/// Reads an expression.
pub(super) fn read<'s>(
    language: Language,
    mut n: Node<'_>,
    source: &'s str,
    depth: usize,
) -> Expr<'s> {
    for _ in 0..DEEPEST {
        let inner = match n.kind() {
            "literal_element"
            | "parenthesized_expression"
            | "await_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "expression_list"
            | "value_argument" => {
                // `refund = refund` of Kotlin's arguments: the value is last.
                let of = named(n);
                match n.kind() {
                    "value_argument" => of.last().copied(),
                    "expression_list" if of.len() != 1 => None,
                    _ => of.first().copied(),
                }
            }
            "unary_expression" if head(n, source).starts_with(['&', '*']) => n.named_child(0),
            _ => None,
        };
        let Some(inner) = inner else { break };
        n = inner;
    }
    if depth > DEEPEST {
        return Expr::Open;
    }
    let next = |c: Node<'_>| read(language, c, source, depth + 1);
    let text = |c: Node<'_>| source.get(c.start_byte()..c.end_byte()).unwrap_or("");
    let written = |c: Node<'_>| match c.end_byte() - c.start_byte() {
        ..=400 => crate::dataflow::helpers::as_written(text(c)).into_boxed_str(),
        _ => Box::default(),
    };
    if is_closure(n, source) {
        return Expr::Function(span(n));
    }
    match n.kind() {
        "nil" | "true" | "false" | "null" | "undefined" | "number" | "regex" | "integer"
        | "null_literal" | "unary_expression" => Expr::Data,
        k if k != "composite_literal"
            && k != "literal_value"
            && k != "lambda_literal"
            && (k.contains("literal") || k.contains("string")) =>
        {
            Expr::Data
        }
        "identifier" | "simple_identifier" | "shorthand_property_identifier" => match text(n) {
            "nil" | "null" | "undefined" | "true" | "false" => Expr::Data,
            name => Expr::Name(name, n.start_byte()),
        },
        // The grammar has both for `this::refund`.
        "callable_reference" | "navigation_expression"
            if n.kind() == "callable_reference" || text(n).contains("::") =>
        {
            match text(n).split_once("::") {
                Some(("", name)) => Expr::Method(name.trim().into()),
                Some((of, name)) => Expr::Method(format!("{}.{}", of.trim(), name.trim()).into()),
                None => Expr::Open,
            }
        }
        "selector_expression" | "member_expression" | "field_access" | "navigation_expression" => {
            let of = ["operand", "object"]
                .iter()
                .find_map(|f| n.child_by_field_name(f))
                .or_else(|| n.named_child(0));
            let name = ["field", "property"]
                .iter()
                .find_map(|f| n.child_by_field_name(f))
                .or_else(|| named(n).last().copied());
            let (Some(of), Some(name)) = (of, name) else {
                return Expr::Open;
            };
            Expr::Member(Box::new(next(of)), text(name), span(n), written(n))
        }
        "method_reference" => {
            let parts = named(n);
            let whole = text(n);
            match (parts.first(), whole.rsplit_once("::")) {
                (Some(of), Some((_, name))) if name.trim() != "new" => {
                    let of = written(*of);
                    Expr::Method(format!("{of}.{}", name.trim()).into())
                }
                _ => Expr::Open,
            }
        }
        "index_expression" | "subscript_expression" | "array_access" => {
            let of = ["operand", "object", "array"]
                .iter()
                .find_map(|f| n.child_by_field_name(f));
            let key = n.child_by_field_name("index");
            let (Some(of), Some(key)) = (of, key) else {
                return Expr::Open;
            };
            let number = text(key).chars().all(|c| c.is_ascii_digit());
            let key = literal(key, source).or_else(|| number.then(|| text(key).into()));
            Expr::Index(Box::new(next(of)), key.map(Into::into))
        }
        "ternary_expression" => {
            let of = ["consequence", "alternative"];
            let all = of.iter().filter_map(|f| n.child_by_field_name(f));
            Expr::Either(all.map(next).collect())
        }
        "binary_expression" if is_script(language) => {
            let sides = [
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            ];
            match (n.child_by_field_name("operator").map(text), sides) {
                (Some("||" | "??" | "&&"), [Some(a), Some(b)]) => {
                    Expr::Either(vec![next(a), next(b)])
                }
                _ => Expr::Data,
            }
        }
        "binary_expression" => Expr::Data,
        "call_expression" | "method_invocation" => read_call(language, n, source, depth),
        // An object of a class that is written there.
        "object_creation_expression"
            if named(n).last().is_some_and(|c| c.kind() == "class_body") =>
        {
            Expr::Function(span(n))
        }
        "composite_literal" | "literal_value" | "array" | "object" | "array_initializer" => {
            Expr::List(read_list(language, n, source, depth))
        }
        _ => Expr::Open,
    }
}

fn read_call<'s>(language: Language, n: Node<'_>, source: &'s str, depth: usize) -> Expr<'s> {
    let next = |c: Node<'_>| read(language, c, source, depth + 1);
    let args = n.child_by_field_name("arguments").or_else(|| {
        let mut w = n.walk();
        n.named_children(&mut w)
            .find(|c| c.kind() == "value_arguments")
    });
    let args = args.map(named).unwrap_or_default();
    let object = n.child_by_field_name("object");
    let f = callee(n);
    let name = match (n.kind(), f) {
        ("method_invocation", _) => n.child_by_field_name("name"),
        (_, f) => f,
    };
    let name = name.map_or("", |f| tail(f, source));
    let list = |all: &[Node<'_>]| {
        let items = all.iter().map(|a| (span(*a), None, next(*a)));
        Expr::List(List {
            own: Type::None,
            of: Type::None,
            items: items.take(MOST_ROWS).collect(),
            more: all.len() > MOST_ROWS,
        })
    };
    if is_script(language)
        && let Some(f) = f.filter(|f| f.kind() == "member_expression")
        && let Some(on) = f.child_by_field_name("object")
    {
        match (name, &args[..]) {
            ("Object.values", [of]) => return next(*of),
            ("Object.entries", [of]) => return Expr::Entries(Box::new(next(*of))),
            _ if name.ends_with(".bind") => return next(on),
            _ => {}
        }
    }
    if language == Language::Java
        && let Some(on) = object
        && matches!(
            (brief(on, source), name),
            ("List" | "Set" | "Stream", "of") | ("Arrays", "asList")
        )
    {
        return list(&args);
    }
    if args.len() > NAMESAKES {
        return Expr::Open;
    }
    Expr::Call(span(n), args.iter().map(|a| next(*a)).collect())
}

fn read_list<'s>(language: Language, n: Node<'_>, source: &'s str, depth: usize) -> List<'s> {
    let next = |c: Node<'_>| read(language, c, source, depth + 1);
    let key = |c: Node<'_>| -> Option<Box<str>> {
        let c = match c.kind() {
            "literal_element" => c.named_child(0).unwrap_or(c),
            _ => c,
        };
        let plain = matches!(
            c.kind(),
            "identifier" | "property_identifier" | "field_identifier" | "number"
        );
        literal(c, source)
            .or_else(|| plain.then(|| brief(c, source).to_string()))
            .map(Into::into)
    };
    let mut out = List {
        own: Type::None,
        of: Type::None,
        items: Vec::new(),
        more: false,
    };
    let mut body = n;
    if n.kind() == "composite_literal" {
        if let Some(t) = n.child_by_field_name("type") {
            match element_of(t) {
                Some(of) => out.of = type_of(of, source),
                None => out.own = type_of(t, source),
            }
        }
        body = n.child_by_field_name("body").unwrap_or(n);
    }
    let items = named(body);
    out.more = items.len() > MOST_ROWS;
    for c in items.into_iter().take(MOST_ROWS) {
        let item = match c.kind() {
            "keyed_element" | "pair" => match &named(c)[..] {
                [k, .., v] => (span(c), key(*k), next(*v)),
                _ => continue,
            },
            "method_definition" => {
                let name = c.child_by_field_name("name").and_then(key);
                (span(c), name, Expr::Function(span(c)))
            }
            "shorthand_property_identifier" => (span(c), Some(brief(c, source).into()), next(c)),
            "spread_element" => {
                out.more = true;
                continue;
            }
            _ => (span(c), None, next(c)),
        };
        out.items.push(item);
    }
    out
}

/// The type of the elements of a slice, an array or a map in Go.
fn element_of(t: Node<'_>) -> Option<Node<'_>> {
    t.child_by_field_name("element")
        .or_else(|| t.child_by_field_name("value"))
}

fn type_of<'s>(mut t: Node<'_>, source: &'s str) -> Type<'s> {
    if t.kind() == "pointer_type" {
        t = t.named_child(0).unwrap_or(t);
    }
    match t.kind() {
        "struct_type" => Type::Fields(super::subtest_checks::fields(t, source)),
        "type_identifier" => Type::Named(brief(t, source)),
        _ => Type::None,
    }
}

/// The functions that an expression can stand for.
#[derive(Debug, Default)]
pub(super) struct Runs<'c> {
    /// Those written in the file itself.
    pub here: Vec<Span>,
    /// Those to be looked up: by their name where the subtest is, or by the
    /// call that gives them back; and where that is written, for one that is
    /// named.
    pub named: Vec<(&'c str, Option<Span>)>,
    pub called: Vec<Span>,
    /// The variables of the whole file that it goes through.
    pub outer: Vec<&'c str>,
    /// It can be something else too.
    pub open: bool,
    /// It is one of what is in a table, or what a function was given.
    pub of_row: bool,
    /// Not each of them runs for the row, or one is of another row.
    pub doubt: bool,
}

impl Runs<'_> {
    /// Whether it is no function for certain.
    pub fn is_data(&self) -> bool {
        !self.open && self.here.is_empty() && self.named.is_empty() && self.called.is_empty()
    }
}

/// Works out what an expression stands for, in the file with `code`.
pub(super) struct Follow<'c, 's> {
    code: &'c Code<'s>,
    /// The row of a table that is asked about.
    row: Option<Span>,
    /// The function that starts there is given nothing that is not followed
    /// where it is called.
    params: Option<usize>,
    left: usize,
    out: Runs<'c>,
}

/// Whether the element at `at` of a table is in the row that is asked about.
fn row_is(at: Span, row: Span) -> bool {
    row.0 < at.1 && at.0 < row.1
}

fn is_struct(own: &Type<'_>, of: Option<&Type<'_>>) -> bool {
    let known = |t: &Type<'_>| !matches!(t, Type::None);
    known(own) || of.is_some_and(known)
}

/// An element of a table, with what its type is by that.
type Element<'c, 's> = (&'c Expr<'s>, Option<&'c Type<'s>>);

impl<'c, 's> Follow<'c, 's> {
    pub fn all(code: &'c Code<'s>, row: Option<Span>, of: &'c Expr<'s>) -> Runs<'c> {
        Follow::of(code, row, None, std::slice::from_ref(of), false)
    }

    /// What `all` stand for; `given`: they are the arguments of a call.
    pub fn of(
        code: &'c Code<'s>,
        row: Option<Span>,
        params: Option<usize>,
        all: &'c [Expr<'s>],
        given: bool,
    ) -> Runs<'c> {
        let mut f = Follow {
            code,
            row,
            params,
            left: if given { MOST_GIVEN } else { MOST_ROWS },
            out: Runs::default(),
        };
        for e in all {
            f.follow(e, given, 0);
        }
        f.out
    }

    /// What `name` stands for at `at`; `None` where the file does not say.
    pub fn name(
        code: &'c Code<'s>,
        row: Option<Span>,
        params: Option<usize>,
        name: &'c str,
        member: Option<&str>,
        at: usize,
    ) -> Option<Runs<'c>> {
        let Known::Is(is, outer) = code.values.at(name, at) else {
            return None;
        };
        let mut f = Follow {
            code,
            row,
            params,
            left: MOST_ROWS,
            out: Runs::default(),
        };
        f.out.outer.extend(outer.then_some(name));
        match member {
            None => f.follow(is, false, 0),
            Some(m) => {
                let on = f.elements(is, 0)?;
                let of = f.members(on, m)?;
                f.follow_each(of, false, 0);
            }
        }
        Some(f.out)
    }

    /// What a call of `whole`, or of `member` of `name`, runs where that is a
    /// function of a table's row, or one that was given: `c.run()`, `run()`
    /// after `const { run } = c`, `cases[i].run()`. `None` for anything else.
    pub fn row(
        code: &'c Code<'s>,
        row: Option<Span>,
        params: Option<usize>,
        (name, member, at): (&'c str, Option<&str>, usize),
        whole: Option<&'c Expr<'s>>,
    ) -> Option<Runs<'c>> {
        let mut f = Follow {
            code,
            row,
            params,
            left: MOST_ROWS,
            out: Runs::default(),
        };
        let found = match (whole, code.values.at(name, at)) {
            (Some(whole), _) => {
                f.follow(whole, false, 0);
                // `({ ...c }).run()`
                if let Expr::Member(of, ..) = whole
                    && let Expr::List(l) = &**of
                {
                    f.out.of_row |= l.more;
                }
                true
            }
            (None, Known::Is(is, outer)) => {
                f.out.outer.extend(outer.then_some(name));
                match member {
                    None => {
                        f.follow(is, false, 0);
                        true
                    }
                    Some(m) => match f.elements(is, 0).and_then(|on| f.members(on, m)) {
                        Some(of) => {
                            f.follow_each(of, false, 0);
                            true
                        }
                        None => false,
                    },
                }
            }
            _ => return None,
        };
        f.out.open |= !found;
        // `const d = { ...c }; d.run()`
        if let (false, Known::Is(is, _)) = (found, code.values.at(name, at)) {
            match is {
                Expr::List(l) => f.out.of_row |= l.more,
                Expr::Call(..) => f.follow(is, true, 0),
                _ => {}
            }
        }
        f.out.of_row.then_some(f.out)
    }

    fn follow_each(&mut self, of: Vec<Element<'c, 's>>, given: bool, depth: usize) {
        for (e, _) in of {
            self.follow(e, given, depth + 1);
        }
    }

    /// `given`: it is handed to a call, and need be no function.
    fn follow(&mut self, e: &'c Expr<'s>, given: bool, depth: usize) {
        if self.left == 0 || depth > DEEPEST {
            self.out.open = true;
            return;
        }
        self.left -= 1;
        match e {
            Expr::Function(at) => self.out.here.push(*at),
            Expr::Data => {}
            Expr::Param(of) => {
                self.out.of_row = true;
                self.out.open |= self.params != Some(*of);
            }
            Expr::Open => self.out.open = true,
            // The handle that a helper is given is no function.
            Expr::Name(name, _)
                if given
                    && (self.code.handles.contains(name) || self.code.fails.contains(name)) => {}
            Expr::Name(name, at) => match self.code.values.at(name, *at) {
                Known::Is(is, outer) => {
                    self.out.outer.extend(outer.then_some(*name));
                    self.follow(is, given, depth + 1);
                }
                Known::Nothing => {
                    let span = (*at, *at + name.len());
                    self.out.named.push((name, Some(span)));
                }
                Known::Unclear => self.out.open = true,
            },
            Expr::Method(name) => self.out.named.push((name, None)),
            Expr::Member(of, name, at, written) => {
                let on = self.elements(of, depth + 1);
                // A method of a parameter is found by its type; what a field
                // of one holds was followed with what is given for it.
                let of_param = (on.iter().flatten()).any(|(e, _)| match e {
                    Expr::Param(of) => {
                        self.params != Some(*of) || !self.code.holders.contains(name)
                    }
                    _ => false,
                });
                let on = on.filter(|_| !of_param);
                match on.and_then(|on| self.members(on, name)) {
                    Some(all) => self.follow_each(all, given, depth),
                    None if written.is_empty() => self.out.open = true,
                    None => self.out.named.push((written, Some(*at))),
                }
            }
            Expr::Index(..) | Expr::Each(_) => match self.elements(e, depth + 1) {
                Some(all) => self.follow_each(all, given, depth),
                None => self.out.open = true,
            },
            Expr::Either(all) => {
                self.out.doubt = true;
                for e in all {
                    self.follow(e, given, depth + 1);
                }
            }
            Expr::Call(at, args) => {
                self.out.called.push(*at);
                for a in args {
                    self.follow(a, true, depth + 1);
                }
            }
            // As an argument it can hold functions.
            Expr::List(l) if given => {
                self.out.open |= l.more;
                for (_, _, e) in &l.items {
                    self.follow(e, true, depth + 1);
                }
            }
            Expr::List(_) | Expr::Entries(_) => self.out.open = true,
        }
    }

    /// The values that `e` can be, as far as they are written: `None` where
    /// one of them is not.
    fn elements(&mut self, e: &'c Expr<'s>, depth: usize) -> Option<Vec<Element<'c, 's>>> {
        if depth > DEEPEST {
            return None;
        }
        match e {
            Expr::Name(name, at) => match self.code.values.at(name, *at) {
                Known::Is(is, outer) => {
                    self.out.outer.extend(outer.then_some(*name));
                    self.elements(is, depth + 1)
                }
                _ => None,
            },
            Expr::Each(of) => {
                self.out.of_row = true;
                let mut out = Vec::new();
                for (l, t) in self.elements(of, depth + 1)? {
                    match l {
                        Expr::List(l) => out.extend(self.rows(l)?),
                        Expr::Param(_) => out.push((l, t)),
                        _ => return None,
                    }
                }
                Some(out)
            }
            Expr::Member(of, name, ..) => {
                let on = self.elements(of, depth + 1)?;
                self.members(on, name)
            }
            Expr::Index(of, key) => {
                // `for (const [name, run] of Object.entries(cases))`
                if let (Expr::Each(over), Some(key)) = (&**of, key.as_deref())
                    && let Some(over) = self.elements(over, depth + 1)
                    && let [(Expr::Entries(over), _)] = over[..]
                {
                    let mut out = Vec::new();
                    for (l, _) in self.elements(over, depth + 1)? {
                        let Expr::List(l) = l else { return None };
                        if key != "0" {
                            out.extend(self.rows(l)?);
                        }
                    }
                    return Some(out);
                }
                let on = self.elements(of, depth + 1)?;
                if let Some(key) = key {
                    // `cases[1].run()`, whatever row runs.
                    if let (Some(row), [(Expr::List(l), _)]) = (self.row, &on[..])
                        && let Some(i) = l.items.iter().position(|(at, ..)| at.0 == row.0)
                    {
                        self.out.of_row = true;
                        self.out.doubt |= key.parse() != Ok(i);
                    }
                    return self.members(on, key);
                }
                self.out.of_row = true;
                let mut out = Vec::new();
                for (l, _) in on {
                    let Expr::List(l) = l else { return None };
                    out.extend(self.rows(l)?);
                }
                Some(out)
            }
            Expr::Either(all) => {
                self.out.doubt = true;
                let mut out = Vec::new();
                for e in all {
                    out.extend(self.elements(e, depth + 1)?);
                }
                Some(out)
            }
            Expr::Open => None,
            _ => Some(vec![(e, None)]),
        }
    }

    /// The elements of a table: the row that is asked about, if it is there.
    fn rows(&mut self, l: &'c List<'s>) -> Option<Vec<Element<'c, 's>>> {
        if let Some(row) = self.row {
            let i = l.items.partition_point(|(at, ..)| at.1 <= row.0);
            let item = l.items.get(i).filter(|(at, ..)| row_is(*at, row));
            if let Some((_, _, e)) = item {
                return Some(vec![(e, Some(&l.of))]);
            }
        }
        if l.more || l.items.len() > self.left {
            return None;
        }
        self.left -= l.items.len();
        Some(l.items.iter().map(|(_, _, e)| (e, Some(&l.of))).collect())
    }

    /// The field, or the element, of that name of each.
    fn members(&mut self, on: Vec<Element<'c, 's>>, name: &str) -> Option<Vec<Element<'c, 's>>> {
        let mut out = Vec::new();
        for (e, of) in on {
            if let Expr::Param(_) = e {
                self.out.of_row = true;
                out.push((e, of));
                continue;
            }
            let Expr::List(l) = e else { return None };
            let keyed = l.items.iter().any(|(_, k, _)| k.is_some());
            if keyed {
                let mut all = l.items.iter();
                let item = all.rfind(|(_, k, _)| k.as_deref() == Some(name));
                match item {
                    Some((_, _, e)) => out.push((e, Some(&l.of))),
                    // A field of a struct that is left out has nothing.
                    None if !l.more && is_struct(&l.own, of) => {}
                    None => return None,
                }
                continue;
            }
            let order = |t: &'c Type<'s>| match t {
                Type::None => None,
                Type::Fields(all) => Some(all),
                Type::Named(name) => self.code.structs.get(name),
            };
            let fields = order(&l.own).or_else(|| order(of?));
            let i = match fields {
                Some(all) => all.iter().position(|f| *f == name)?,
                None => name.parse().ok()?,
            };
            if l.more {
                return None;
            }
            out.push((&l.items.get(i)?.2, Some(&l.of)));
        }
        Some(out)
    }
}
