//! What each name of a test file holds, and whether all that is done with it
//! is understood.
//!
//! An object of the tests can get a check in more ways than anybody can list:
//! by a member that is set, under another name, through what it is kept in, by
//! a helper that it is given to. So nothing here looks for such a way. The rule
//! goes the other way round: an object holds no check for certain only when
//! every place where its name stands, and the name of all that holds it or is
//! held by it, is one of the few that are understood: it is declared or given a
//! value, handed to something that is called, put into something else that is
//! followed in turn, or read. Every other place makes it *not known*
//! ([`Whole::odd`]).
//!
//! What is understood joins names: `const same = gateway`, `[gateway]`,
//! `for (const g of all)`, `register(gateway, check)` and `gateway.charge =
//! check` make one group of all that they name, in whatever order they run.
//! The group has every function that stands in one of these places
//! ([`Whole::values`]). It is said apart where a value only goes one way
//! ([`Way`]): what a helper is given comes from who calls it, and an object of
//! a class has what the class has. What comes from another file is found by
//! [`super::subtest_certain`].

use super::inert::{Span, is_closure, named, span};
use super::subtest_changes::{FILE, is_environment};
use super::subtest_checks::Code;
use super::subtest_names as names;
use crate::language::Language;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

const NONE: u32 = u32::MAX;

/// What becomes of the value of an expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum To {
    /// It is looked at, and nobody keeps it.
    Read,
    /// It is, or is in, what this group stands for.
    Into(u32),
}

/// A function, or a class with its methods, that something holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Value {
    pub span: Span,
    /// The outermost function around it, whose names it knows.
    pub within: Span,
    /// The class or the literal that it is written in.
    pub owner: u32,
}

/// A name of another file, or of none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Far<'s> {
    pub name: &'s str,
    /// `fakes.never`: what of it is meant.
    pub member: Option<&'s str>,
    pub is: Is,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Is {
    /// What it stands for is one of the group.
    Same,
    /// It is called with what is in the group.
    Called,
    /// A field that the class has from one that it extends.
    Field,
    /// A method that it has from there, which is called.
    Method,
    /// A type of which the group has an object.
    Type,
    /// Kotlin: it is called on what is in the group: `till.arm()`.
    Extends,
}

/// How one group comes to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Way {
    /// The first has what the second has: what a call gives, and what it was
    /// given; a class, and its fields.
    Has,
    /// The other way: the second may be changed through the first.
    In,
    /// The first is given to a function, or has what that gives back.
    Runs(u32),
    /// It has an object of a class.
    Of,
}

/// A function of a file.
#[derive(Debug, Clone)]
pub(super) struct Function<'s> {
    pub value: Value,
    /// What it is given and what it gives back.
    pub io: u32,
    /// It has a parameter that is no handle of a test.
    pub takes: bool,
    /// Its own bytes, or those of the class that it is a method of.
    home: Span,
    /// The groups that it is called with.
    pub callers: Vec<u32>,
    /// It is handed to something that then calls it.
    handed: bool,
    /// It is one that the runner of the tests calls, and not the tested code.
    of_runner: bool,
    /// What it, or the class it makes objects of, is called by the file.
    pub name: Option<&'s str>,
}

/// A call whose result is kept, or that is given the handle of a test.
#[derive(Debug, Clone, Copy)]
pub(super) struct Made<'s> {
    pub at: Span,
    /// `None` where what is called is no name of another file.
    pub far: Option<Far<'s>>,
    pub handle: bool,
}

/// What a file has by a name; see [`Held::known`].
pub(super) struct Known<'h> {
    pub group: u32,
    pub functions: &'h [u32],
    /// It has something else than those.
    pub other: bool,
    pub makers: Option<&'h [u32]>,
}

/// Names and values that belong together.
#[derive(Debug, Default)]
pub(super) struct Whole<'s> {
    /// Something is done with one of them that is not understood.
    pub odd: bool,
    pub values: Vec<Value>,
    pub made: Vec<Made<'s>>,
    pub ways: Vec<(u32, Way)>,
    pub far: Vec<Far<'s>>,
    /// The functions whose parameters are among them, or what they give back.
    pub runs: Vec<u32>,
    /// Something that may check is put into one of them later.
    filled: bool,
    /// From the first to the last byte in which its names are known.
    hull: Option<Span>,
    /// Those of its names that the whole file knows.
    pub outer: Vec<&'s str>,
}

/// A place where a name stands.
#[derive(Debug, Clone, Copy)]
pub(super) struct Use<'s> {
    pub at: usize,
    pub name: &'s str,
    pub member: Option<&'s str>,
    node: u32,
    how: How,
    /// A field of the object that the code is in: `this.gateway`.
    pub own: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Goes(To),
    Called(u32),
}

impl Use<'_> {
    /// Whether it means the function at `start` by what it is called in its
    /// object: `row.check`, of `{ check: () => … }`.
    pub fn is_of(&self, source: &str, start: usize) -> bool {
        let Some(member) = self.member else {
            return false;
        };
        let before = source.get(..start).unwrap_or("").trim_end();
        let key = before.trim_end_matches([':', '=']).trim_end();
        let key = key.trim_end_matches(['"', '\'']);
        let at = source.get(start..).unwrap_or("");
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let ends = |t: &str| {
            t.strip_suffix(member)
                .is_some_and(|t| !t.ends_with(is_word))
        };
        let begins = |t: &str| (t.strip_prefix(member)).is_some_and(|t| !t.starts_with(is_word));
        key.len() < before.len() && ends(key) || begins(at)
    }

    /// Whether it is called, or a method of it is.
    pub fn is_called(&self) -> bool {
        matches!(self.how, How::Called(_))
    }
}

/// Where to look for what a name in a body holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Start<'s> {
    /// Nothing that can hold a check: a number, a handle of a test, a function
    /// that is called there, or what the body declares itself.
    Nothing,
    Here(u32),
    There(Far<'s>),
}

#[derive(Default)]
struct Name<'s> {
    scope: Span,
    /// The file says what it is.
    declared: bool,
    /// It was given something else than a number or a text.
    holds: bool,
    /// The handle of a test.
    handle: bool,
    /// The functions of this name, and whether it was given anything else.
    functions: Vec<u32>,
    other: bool,
    /// A class of this name, and its fields.
    class: Option<Class<'s>>,
    /// A field of a class.
    field: bool,
}

#[derive(Default)]
struct Class<'s> {
    name: &'s str,
    span: Span,
    fields: Vec<u32>,
    /// One of its objects gives itself to someone.
    given: bool,
    makers: Vec<u32>,
}

/// The names of a file; see the top of this one.
#[derive(Default)]
pub(super) struct Held<'s> {
    names: HashMap<(&'s str, Span), u32>,
    /// What is known of each group that is a name.
    of: HashMap<u32, Name<'s>>,
    /// Each group's first, and at the end its place in `wholes`.
    group: Vec<u32>,
    uses: Vec<Use<'s>>,
    pub functions: Vec<Function<'s>>,
    by_start: HashMap<usize, u32>,
    wholes: Vec<Whole<'s>>,
    makers: HashMap<u32, Vec<u32>>,
    /// Where the names of fields are known: Java and Kotlin have them for the
    /// whole file, as they are used like any other name there.
    fields: Span,
    /// Where something that may check is put into an object, and the group of
    /// both.
    filled: Vec<(u32, usize)>,
    /// What others can take from the file, by the name that it has there.
    exports: HashMap<&'s str, u32>,
    /// The types that the classes of the file extend.
    pub bases: Vec<&'s str>,
    /// `await import("./fakes.js")`: its name here, that there, and the path.
    pub brought: Vec<(&'s str, Option<&'s str>, &'s str)>,
    /// Java and Kotlin: what is imported, by its name here, or `*`, and with
    /// all that stands before it.
    pub imports: Vec<(&'s str, &'s str)>,
    /// Java and Kotlin: the package that the file is of, if it says so.
    pub package: Option<&'s str>,
    // Until all is read:
    odd: Vec<u32>,
    values: Vec<(u32, Value)>,
    made: Vec<(u32, Made<'s>)>,
    ways: Vec<(u32, u32, Way)>,
    far: Vec<(u32, Far<'s>)>,
    calls: HashMap<u32, Call>,
    /// Kotlin: what is called on something, by the group of the call.
    called_on: Vec<(u32, &'s str)>,
    /// Kotlin: the functions that extend a type.
    pub extensions: HashMap<&'s str, Vec<u32>>,
}

/// A call, by its group.
struct Call {
    at: Span,
    /// The use of the name that is called.
    of: Option<usize>,
    /// What becomes of what it gives.
    to: Option<u32>,
    /// It makes an object: `new Fake()`.
    made: bool,
    handle: bool,
}

/// What is done with a function that a call is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Runs {
    /// It may be kept.
    No,
    /// It is only run: `rows.forEach(…)`.
    Now,
    /// And what it is called on is `this` in it: `till.apply { … }`.
    On,
}

/// A node to read, and what is around it.
#[derive(Clone, Copy)]
struct Step<'t> {
    node: Node<'t>,
    to: To,
    /// Where `return` goes.
    back: u32,
    /// What `this` is, and Kotlin's `it`.
    own: u32,
    it: u32,
    /// The literal that it is a member of.
    literal: u32,
    /// The outermost function.
    within: Span,
    /// The class.
    class: u32,
    runs: Runs,
}

/// What reads a file.
struct Reader<'a, 's, 't> {
    language: Language,
    source: &'s str,
    code: &'a Code<'s>,
    out: Held<'s>,
    open: Vec<Step<'t>>,
    /// The calls on whose result something is called that gets a function.
    through: HashSet<usize>,
    /// What stands in a declaration of a field, or is decorated, and whether an
    /// annotation is on it. To ask each for what is around it takes long.
    marked: HashMap<usize, bool>,
}

fn is_identifier(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "identifier"
            | "simple_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
    )
}

/// Whether a value is a number, a text, or nothing at all, whatever the names
/// in it hold.
fn is_plain(language: Language, mut n: Node<'_>, source: &str) -> bool {
    for _ in 0..8 {
        let kind = n.kind();
        let text = || text(n, source);
        match kind {
            "parenthesized_expression" | "expression_list" | "as_expression" => match &named(n)[..]
            {
                [one] => n = *one,
                [one, _] if kind == "as_expression" => n = *one,
                _ => return false,
            },
            "true" | "false" | "none" | "null" | "nil" | "undefined" | "number" | "integer"
            | "float" | "boolean_literal" | "null_literal" | "iota" => return true,
            "identifier" => return matches!(text(), "undefined" | "NaN" | "null" | "true"),
            _ if kind.contains("string") || kind == "char_literal" => return true,
            _ if kind.ends_with("_literal") && n.named_child_count() == 0 => {
                return !matches!(kind, "lambda_literal" | "object_literal" | "func_literal");
            }
            "comparison_operator"
            | "not_operator"
            | "instanceof_expression"
            | "equality_expression"
            | "comparison_expression"
            | "class_literal" => return true,
            // `[1] + more` is a list in Python and in Kotlin.
            "binary_expression" | "binary_operator" => {
                let joins = joins_values(n, source);
                let adds = matches!(language, Language::Python | Language::Kotlin);
                return !joins && !(adds && operator(n, source) == "+");
            }
            "unary_expression" | "unary_operator" => {
                return !matches!(operator(n, source), "&" | "*" | "<-" | "!!");
            }
            _ => return false,
        }
    }
    false
}

fn text<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    source.get(n.byte_range()).unwrap_or("")
}

/// The sign of an expression with one or two sides.
fn operator<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    if let Some(o) = n.child_by_field_name("operator") {
        return text(o, source);
    }
    let mut w = n.walk();
    let mut signs = n.children(&mut w).filter(|c| !c.is_named());
    signs.next().map_or("", |c| text(c, source))
}

/// Whether an expression is one of its sides: `given || fallback`.
fn joins_values(n: Node<'_>, source: &str) -> bool {
    matches!(
        operator(n, source),
        "||" | "&&" | "??" | "?:" | "or" | "and"
    )
}

/// What is called: `kit.gateway.pay` has the root `kit` and the name `pay`.
struct Callee<'s, 't> {
    /// What it is a method of.
    on: Option<Node<'t>>,
    name: &'s str,
    root: &'s str,
    root_at: Node<'t>,
    /// Where the name stands.
    last: Option<Node<'t>>,
    /// Something else that gives a function: `make(4)(5)`.
    other: Option<Node<'t>>,
    args: Vec<Node<'t>>,
}

/// Whether a call only looks at what it is given, or runs a test with it.
fn only_reads(language: Language, c: &Callee<'_, '_>, is_handle: bool, declared: bool) -> bool {
    #[rustfmt::skip]
    const RUNNERS: &[&str] = &[
        "test", "it", "describe", "suite", "context", "specify", "before", "after", "beforeEach",
        "afterEach", "beforeAll", "afterAll", "setup", "teardown", "todo", "skip", "only",
        "subtest", "concurrent", "dynamicTest", "dynamicContainer", "subTest", "xit", "xtest", "fit",
    ];
    let (root, name) = (c.root, c.name);
    let bare = c.on.is_none();
    let go = language == Language::Go;
    if bare {
        // A helper of the tests can have any of these names.
        return !declared
            && (!go && RUNNERS.contains(&name)
                || reads(language, name, c.args.len())
                || names::is_known_assertion(name));
    }
    if is_handle {
        return go
            || RUNNERS.contains(&name)
            || names::NO_HANDLE_CHECKS.contains(&name)
            || names::is_script_assertion(name) && c.on.is_some_and(is_identifier);
    }
    matches!(root, "assert" | "expect" | "should")
        || go && root == "require"
        || matches!(root, "console" | "logger" | "logging" | "log")
        || root == "System" && name.starts_with("print")
        || root == "JSON" && name == "stringify"
        || go && root == "fmt" && !name.starts_with("Fscan") && !name.starts_with("Sscan")
        || matches!(root, "self" | "this")
            && (names::is_known_assertion(name) || matches!(name, "subTest" | "skipTest"))
            && !declared
        || root == "subtests"
        || RUNNERS.contains(&root) && RUNNERS.contains(&name)
        || names::is_known_assertion(name) && !declared
}

/// Whether a function of the language only looks at what it is given.
fn reads(language: Language, name: &str, args: usize) -> bool {
    match language {
        Language::Python => match name {
            // `type("Fake", (), { "charge": check })` makes a class.
            "type" => args == 1,
            _ => {
                let all = [
                    "print",
                    "len",
                    "str",
                    "int",
                    "float",
                    "bool",
                    "repr",
                    "isinstance",
                    "id",
                    "hash",
                    "abs",
                    "sum",
                    "round",
                    "callable",
                ];
                all.contains(&name)
            }
        },
        Language::Go => matches!(
            name,
            "len" | "cap" | "panic" | "delete" | "close" | "print" | "println"
        ),
        Language::Kotlin => matches!(name, "print" | "println"),
        Language::Java => false,
        _ => matches!(
            name,
            "String" | "Number" | "Boolean" | "parseInt" | "parseFloat" | "isNaN"
        ),
    }
}

/// Kinds of nodes that say nothing of a value.
fn is_passed_over(kind: &str) -> bool {
    kind.contains("comment")
        || kind.starts_with("import")
        || kind.starts_with("package_")
        || kind.ends_with("_type") && kind != "literal_type"
        || kind.ends_with("_modifier")
        || kind.ends_with("annotation")
        || matches!(
            kind,
            "type_annotation"
                | "type_arguments"
                | "type_parameters"
                | "type_parameter_list"
                | "type_identifier"
                | "scoped_type_identifier"
                | "type"
                | "modifiers"
                | "annotation_type_declaration"
                | "type_alias_declaration"
                | "type_alias"
                | "type_alias_statement"
                | "future_import_statement"
                | "property_identifier"
                | "private_property_identifier"
                | "field_identifier"
                | "statement_identifier"
                | "label_name"
                | "label"
                | "break_statement"
                | "continue_statement"
                | "global_statement"
                | "nonlocal_statement"
                | "super"
                | "super_expression"
                | "super_interfaces"
                | "extends_interfaces"
                | "meta_property"
                | "dimensions"
                | "optional_chain"
                | "function_signature"
                | "abstract_method_signature"
                | "method_signature"
                | "ambient_declaration"
                | "dimensions_expr"
                | "type_test"
                | "case_pattern"
                | "identifier_reference"
                | "hash_bang_line"
        )
}

/// Statements, and expressions that look at what is in them.
fn is_understood(kind: &str) -> bool {
    kind.contains("string")
        || kind.ends_with("_statement")
        || kind.ends_with("_clause")
        || matches!(
            kind,
            "program"
                | "module"
                | "source_file"
                | "statement_list"
                | "statements"
                | "block"
                | "statement_block"
                | "constructor_body"
                | "control_structure_body"
                | "function_body"
                | "expression_case"
                | "type_case"
                | "default_case"
                | "communication_case"
                | "switch_body"
                | "switch_case"
                | "switch_default"
                | "switch_block"
                | "switch_block_statement_group"
                | "switch_label"
                | "resource_specification"
                | "finally_block"
                | "catch_block"
                | "when_subject"
                | "when_condition"
                | "range_test"
                | "static_initializer"
                | "class_static_block"
                | "anonymous_initializer"
                | "lexical_declaration"
                | "variable_declaration"
                | "local_variable_declaration"
                | "var_declaration"
                | "const_declaration"
                | "var_spec_list"
                | "type_declaration"
                | "internal_module"
                | "computed_property_name"
                | "interpolation"
                | "template_substitution"
                | "format_specifier"
                | "comparison_operator"
                | "not_operator"
                | "instanceof_expression"
                | "comparison_expression"
                | "equality_expression"
                | "check_expression"
                | "is_expression"
                | "in_expression"
                | "range_expression"
                | "update_expression"
                | "class_literal"
                | "slice"
                | "jump_expression"
                | "throw_expression"
                | "void_expression"
        )
}

/// Expressions whose value is, or has in it, that of what they are made of.
fn passes_on(kind: &str) -> bool {
    matches!(
        kind,
        "parenthesized_expression"
            | "await_expression"
            | "await"
            | "non_null_expression"
            | "type_assertion"
            | "spread_element"
            | "spread_expression"
            | "list_splat"
            | "dictionary_splat"
            | "list_splat_pattern"
            | "dictionary_splat_pattern"
            | "array"
            | "object"
            | "list"
            | "tuple"
            | "set"
            | "dictionary"
            | "collection_literal"
            | "expression_list"
            | "variadic_argument"
            | "literal_value"
            | "literal_element"
            | "array_initializer"
            | "array_creation_expression"
            | "object_pattern"
            | "array_pattern"
            | "rest_pattern"
            | "assignment_pattern"
            | "object_assignment_pattern"
            | "pattern_list"
            | "tuple_pattern"
            | "list_pattern"
            | "as_pattern"
            | "as_pattern_target"
            | "variable_declaration"
            | "multi_variable_declaration"
            | "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression"
            | "resource"
            | "value_arguments"
            | "value_argument"
            | "annotated_lambda"
            | "property_delegate"
            | "export_clause"
    )
}

/// `shop.pay` of `package shop.pay;`
fn package_of(source: &str) -> Option<&str> {
    let mut lines = source.lines().map(str::trim_start);
    let name = lines.find_map(|l| l.strip_prefix("package "))?;
    name.split([';', ' ', '/']).next().map(str::trim)
}

impl<'s> Held<'s> {
    pub fn read(language: Language, root: Node<'_>, source: &'s str, code: &Code<'s>) -> Self {
        let mut r = Reader {
            language,
            source,
            code,
            out: Held {
                fields: match language {
                    Language::Java | Language::Kotlin => FILE,
                    _ => (usize::MAX, usize::MAX),
                },
                package: match language {
                    Language::Java | Language::Kotlin => package_of(source),
                    _ => None,
                },
                ..Held::default()
            },
            open: Vec::new(),
            through: HashSet::new(),
            marked: HashMap::new(),
        };
        r.open.push(Step {
            node: root,
            to: To::Read,
            back: NONE,
            own: NONE,
            it: NONE,
            literal: NONE,
            within: (0, 0),
            class: NONE,
            runs: Runs::No,
        });
        while let Some(s) = r.open.pop() {
            r.visit(s);
        }
        r.finish()
    }

    fn fresh(&mut self) -> u32 {
        let new = self.group.len() as u32;
        self.group.push(new);
        new
    }

    /// A name, by where it is known.
    fn name(&mut self, name: &'s str, scope: Span) -> u32 {
        if let Some(known) = self.names.get(&(name, scope)) {
            return *known;
        }
        let new = self.fresh();
        self.names.insert((name, scope), new);
        let is = Name {
            scope,
            ..Name::default()
        };
        self.of.insert(new, is);
        new
    }

    fn first(&mut self, mut n: u32) -> u32 {
        while self.group[n as usize] != n {
            let up = self.group[self.group[n as usize] as usize];
            self.group[n as usize] = up;
            n = up;
        }
        n
    }

    fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.first(a), self.first(b));
        // The later one goes to the earlier: the paths stay short enough as
        // they are halved with each look.
        self.group[a.max(b) as usize] = a.min(b);
    }

    pub fn whole(&self, group: u32) -> &Whole<'s> {
        &self.wholes[group as usize]
    }

    /// The names that it has for others.
    pub fn exports(&self) -> impl Iterator<Item = &'s str> + '_ {
        self.exports.keys().copied()
    }

    /// What the file has as `name`, for others where `outside`: its group, its
    /// functions, and those that make an object when it is a class.
    pub fn known(&self, name: &str, outside: bool) -> Option<Known<'_>> {
        let node = match outside {
            true => self.exports.get(name),
            false => self.names.get(&(name, FILE)),
        };
        self.known_of(*node?)
    }

    /// Whether the file has something of its own by that name.
    pub fn is_declared(&self, name: &str) -> bool {
        self.known(name, false).is_some()
    }

    /// The same for a field or a method of its classes.
    pub fn member(&self, name: &str) -> Option<Known<'_>> {
        self.known_of(*self.names.get(&(name, self.fields))?)
    }

    fn known_of(&self, node: u32) -> Option<Known<'_>> {
        let of = self.of.get(&node);
        if of.is_some_and(|n| !n.declared) {
            return None;
        }
        Some(Known {
            group: self.group[node as usize],
            functions: of.map_or(&[], |n| &n.functions),
            other: of.is_none_or(|n| n.other),
            makers: of.and_then(|n| Some(&n.class.as_ref()?.makers[..])),
        })
    }

    /// What makes the objects of a class, by its group.
    pub fn makers(&self, class: u32) -> &[u32] {
        self.makers.get(&class).map_or(&[], Vec::as_slice)
    }

    pub fn function_at(&self, start: usize) -> Option<&Function<'s>> {
        let i = self.by_start.get(&start)?;
        Some(&self.functions[*i as usize])
    }

    /// Where something that may check is put into an object, by the group.
    pub fn filled(&self) -> impl Iterator<Item = (u32, usize)> + '_ {
        let all = self.filled.iter();
        all.map(|(g, at)| (self.group[*g as usize], *at))
    }

    /// Whether something is put into the object that a use is of, or it is
    /// given to a function, which may do that.
    pub fn is_filled(&self, u: &Use<'s>) -> bool {
        let of = self.group[self.meant(u) as usize];
        let w = &self.wholes[of as usize];
        w.filled || w.ways.iter().any(|(_, way)| matches!(way, Way::Runs(_)))
    }

    /// All groups with something of another file in them.
    pub fn with_far(&self) -> impl Iterator<Item = (u32, &Far<'s>)> {
        let all = self.wholes.iter().enumerate();
        all.flat_map(|(i, w)| w.far.iter().map(move |f| (i as u32, f)))
    }

    /// The names that stand in `span`, in order.
    pub fn uses(&self, span: Span) -> &[Use<'s>] {
        let from = self.uses.partition_point(|u| u.at < span.0);
        let to = self.uses.partition_point(|u| u.at < span.1);
        &self.uses[from..to.max(from)]
    }

    /// What a name that stands in the code at `part` is, seen from there.
    pub fn start(&self, u: &Use<'s>, part: Span) -> Start<'s> {
        let node = self.meant(u);
        let of = &self.of[&node];
        let own = part.0 <= of.scope.0 && of.scope.1 <= part.1;
        if own || of.handle {
            return Start::Nothing;
        }
        let called = matches!(u.how, How::Called(_));
        // It is followed where it is called.
        let followed = called && !of.functions.is_empty() && !of.other;
        if of.declared && (followed || !of.holds) {
            return Start::Nothing;
        }
        match u.how {
            How::Goes(To::Read) => Start::Nothing,
            How::Goes(To::Into(g)) => Start::Here(self.group[g as usize]),
            _ if of.declared => Start::Here(self.group[node as usize]),
            _ => Start::There(Far {
                name: u.name,
                member: u.member,
                is: match called {
                    true if u.own => Is::Method,
                    true => Is::Called,
                    false if u.own => Is::Field,
                    false => Is::Same,
                },
            }),
        }
    }

    /// The name that a use is about: `Fakes.NEVER` is a field.
    fn meant(&self, u: &Use<'s>) -> u32 {
        let class = self.of.get(&u.node).is_some_and(|n| n.class.is_some());
        let member = u.member.filter(|m| class && *m != "prototype");
        let field = member.and_then(|m| self.names.get(&(m, self.fields)));
        field.copied().unwrap_or(u.node)
    }

    /// Whether what a function is given can have come from another call than
    /// the one that is looked at: it is put where others put theirs.
    pub fn leaks(&self, function: u32, group: u32) -> bool {
        let home = self.functions[function as usize].home;
        let hull = self.wholes[group as usize].hull;
        hull.is_some_and(|h| h.0 < home.0 || home.1 < h.1)
    }

    /// Whether nobody is seen to call a function, nor to be given it, so that
    /// what its parameters are is not known. A method of an object that is
    /// handed over is called by the tested code, with what that has.
    pub fn is_called_by_nobody(&self, function: u32) -> bool {
        let f = &self.functions[function as usize];
        let method = f.value.owner != NONE && !f.of_runner;
        f.callers.is_empty() && !f.handed && !method
    }
}

impl<'s, 't> Reader<'_, 's, 't> {
    fn text(&self, n: Node<'_>) -> &'s str {
        text(n, self.source)
    }

    fn is_kotlin(&self) -> bool {
        self.language == Language::Kotlin
    }

    /// Reads `n` later, but before what was put there earlier.
    fn push(&mut self, s: Step<'t>, n: Node<'t>, to: To) {
        self.open.push(Step {
            node: n,
            to,
            literal: NONE,
            runs: Runs::No,
            ..s
        });
    }

    fn push_all(&mut self, s: Step<'t>, all: &[Node<'t>], to: To) {
        for c in all {
            self.push(s, *c, to);
        }
    }

    /// A group of what is done with a value in a way that is not understood.
    fn odd(&mut self) -> To {
        let g = self.out.fresh();
        self.out.odd.push(g);
        To::Into(g)
    }

    /// The name that an identifier is, where it stands.
    fn node(&mut self, s: Step<'t>, n: Node<'_>) -> u32 {
        let name = self.text(n);
        if name == "it" && s.it != NONE {
            return s.it;
        }
        // JavaScript: all that the function is given.
        if name == "arguments" && s.back != NONE && self.language != Language::Python {
            self.out.odd.push(s.back);
        }
        let scope = self.code.changes.scope(name, n.start_byte());
        self.out.name(name, scope)
    }

    fn know(&mut self, node: u32) -> &mut Name<'s> {
        self.out.of.entry(node).or_default()
    }

    /// Declares `n`, and says whether it can hold more than a number.
    fn declare(&mut self, s: Step<'t>, n: Node<'_>, holds: bool) -> u32 {
        let node = self.node(s, n);
        let of = self.know(node);
        of.declared = true;
        of.holds |= holds;
        of.other |= holds;
        node
    }

    fn field(&mut self, s: Step<'t>, name: &'s str) -> u32 {
        let node = self.out.name(name, self.out.fields);
        self.know(node).field = true;
        if s.class != NONE {
            let class = self.know(s.class).class.get_or_insert_default();
            if class.fields.last() != Some(&node) {
                class.fields.push(node);
            }
        }
        node
    }

    fn note_use(
        &mut self,
        s: Step<'t>,
        n: Node<'_>,
        member: Option<&'s str>,
        how: How,
    ) -> Option<usize> {
        let name = self.text(n);
        let plain = ["undefined", "null", "nil", "true", "false", "None", "NaN"];
        if plain.contains(&name) || name == "_" {
            return None;
        }
        let own = matches!(name, "self" | "cls") && self.language == Language::Python;
        if own || matches!(n.kind(), "this" | "this_expression") {
            self.itself(s, how);
            return None;
        }
        let node = self.node(s, n);
        self.out.uses.push(Use {
            at: n.start_byte(),
            name,
            member,
            node,
            how,
            own: false,
        });
        Some(self.out.uses.len() - 1)
    }

    /// An object that gives itself to someone.
    fn itself(&mut self, s: Step<'t>, how: How) {
        let (How::Goes(To::Into(g)) | How::Called(g)) = how else {
            return;
        };
        if s.own == NONE {
            return;
        }
        self.out.join(s.own, g);
        if let Some(class) = self.out.of.get_mut(&s.own).and_then(|n| n.class.as_mut()) {
            class.given = true;
        }
    }

    /// Java and Kotlin: `import static shop.Fakes.gateway`,
    /// `import shop.gateway as never`.
    fn import(&mut self, text: &'s str) {
        let words = text.trim_end_matches(';').split_whitespace();
        let mut words = words.filter(|w| !matches!(*w, "import" | "static"));
        let Some(path) = words.next() else { return };
        let last = path.rsplit('.').next().unwrap_or(path);
        let name = words.next_back().unwrap_or(last);
        self.out.imports.push((name, path));
    }

    fn visit(&mut self, s: Step<'t>) {
        let n = s.node;
        let kind = n.kind();
        if n.is_named() && matches!(kind, "import_declaration" | "import" | "import_header") {
            self.import(self.text(n));
        }
        if !n.is_named() || is_passed_over(kind) {
            return;
        }
        let field = |f: &str| n.child_by_field_name(f);
        match kind {
            _ if is_identifier(n) || matches!(kind, "this" | "this_expression") => {
                self.note_use(s, n, None, How::Goes(s.to));
            }
            "import_statement" | "import_from_statement" => {}
            "export_statement" => self.export(s),
            "class_declaration"
            | "abstract_class_declaration"
            | "class"
            | "class_definition"
            | "object_declaration"
            | "companion_object"
            | "object_literal"
            | "record_declaration"
            | "enum_declaration" => self.class(s),
            // Java: it can have methods that do something.
            "interface_declaration" if self.language == Language::Java => self.class(s),
            "interface_declaration" => {}
            "type_spec" => {
                if let Some(name) = field("name") {
                    let class = self.class_of_go(self.text(name));
                    self.embeds(class, n, field("type"));
                }
            }
            _ if self.is_function(n) => self.function(s, None),
            "member_expression"
            | "selector_expression"
            | "attribute"
            | "field_access"
            | "navigation_expression" => self.member(s),
            "subscript_expression"
            | "subscript"
            | "index_expression"
            | "array_access"
            | "slice_expression" => {
                let parts = named(n);
                if let Some((of, rest)) = parts.split_first() {
                    self.push_all(s, rest, To::Read);
                    self.push(s, *of, s.to);
                }
            }
            "method_reference" | "callable_reference" => self.reference(s),
            "call_expression"
            | "call"
            | "method_invocation"
            | "new_expression"
            | "object_creation_expression"
            | "explicit_constructor_invocation"
            | "constructor_invocation"
            | "constructor_delegation_call" => self.call(s),
            "infix_expression" => {
                if let [left, name, right] = named(n)[..] {
                    let read = names::is_assertion(self.text(name));
                    let to = match read {
                        true => To::Read,
                        false => To::Into(self.result(s)),
                    };
                    self.push_all(s, &[right, left], to);
                }
            }
            "type_conversion_expression" => {
                field("operand")
                    .into_iter()
                    .for_each(|v| self.push(s, v, s.to));
            }
            "type_assertion_expression"
            | "as_expression"
            | "satisfies_expression"
            | "cast_expression" => {
                let of = field("value").or(field("operand")).or(n.named_child(0));
                of.into_iter().for_each(|v| self.push(s, v, s.to));
            }
            "binary_expression"
            | "boolean_operator"
            | "binary_operator"
            | "elvis_expression"
            | "conjunction_expression"
            | "disjunction_expression"
            | "additive_expression" => {
                let plain = is_plain(self.language, n, self.source);
                let to = if plain { To::Read } else { s.to };
                self.push_all(s, &named(n), to);
            }
            "unary_expression"
            | "unary_operator"
            | "postfix_expression"
            | "postfix_unary_expression" => {
                let sign = operator(n, self.source);
                let same = matches!(sign, "&" | "*" | "<-" | "!!");
                let to = if same { s.to } else { To::Read };
                self.push_all(s, &named(n), to);
            }
            "ternary_expression" | "conditional_expression" | "if_expression"
                if named(n).len() > 1 =>
            {
                let test = field("condition");
                for c in named(n).into_iter().rev() {
                    // Python has the test in the middle.
                    let is_test = match kind {
                        "conditional_expression" => {
                            Some(c.id()) == n.named_child(1).map(|c| c.id())
                        }
                        _ => Some(c.id()) == test.map(|t| t.id()),
                    };
                    let to = if is_test { To::Read } else { s.to };
                    self.push(s, c, to);
                }
            }
            "sequence_expression" => {
                let parts = named(n);
                if let Some((last, before)) = parts.split_last() {
                    self.push(s, *last, s.to);
                    self.push_all(s, before, To::Read);
                }
            }
            "named_expression" => {
                let g = self.out.fresh();
                if let To::Into(to) = s.to {
                    self.out.join(to, g);
                }
                self.give(s, field("name"), field("value"), g);
            }
            "composite_literal" => {
                if let To::Into(g) = s.to {
                    let ty = field("type").filter(|t| t.kind() == "type_identifier");
                    ty.into_iter().for_each(|t| self.of_type(self.text(t), g));
                }
                field("body")
                    .into_iter()
                    .for_each(|b| self.push(s, b, s.to));
            }
            "object" => self.object(s),
            "pair" | "keyed_element" | "pair_pattern" | "keyword_argument" => {
                let parts = named(n);
                if let [key, .., value] = parts[..] {
                    let named = matches!(kind, "keyword_argument" | "pair_pattern")
                        || self.language == Language::Go;
                    self.open.push(Step {
                        node: value,
                        runs: Runs::No,
                        ..s
                    });
                    if !named {
                        self.push(s, key, To::Read);
                    }
                }
            }
            "method_definition" => self.function(s, None),
            "assignment"
            | "assignment_expression"
            | "assignment_statement"
            | "augmented_assignment"
            | "augmented_assignment_expression" => self.assignment(s),
            "variable_declarator"
            | "short_var_declaration"
            | "var_spec"
            | "const_spec"
            | "property_declaration"
            | "field_definition"
            | "public_field_definition" => self.declaration(s),
            "enum_assignment" | "enum_constant" | "enum_entry" => {
                let g = self.out.fresh();
                let parts = named(n);
                if let Some((name, rest)) = parts.split_first() {
                    let of = self.field(s, self.text(*name));
                    let known = self.know(of);
                    (known.declared, known.holds) = (true, true);
                    self.out.join(of, g);
                    if s.class != NONE {
                        self.out.ways.push((g, s.class, Way::Of));
                    }
                    self.push_all(s, rest, To::Into(g));
                }
            }
            // `@fills(gateway)`: what it gives gets the function below it.
            "decorator" => {
                for c in named(n) {
                    let args = c
                        .child_by_field_name("arguments")
                        .map_or_else(Vec::new, named);
                    let odd = self.odd();
                    self.push_all(s, &args, odd);
                }
            }
            "for_in_statement"
            | "for_statement"
            | "enhanced_for_statement"
            | "range_clause"
            | "for_in_clause" => self.repeat(s),
            "return_statement" | "yield" | "yield_statement" => {
                let to = match s.back {
                    NONE => To::Read,
                    back => To::Into(back),
                };
                self.push_all(s, &named(n), to);
            }
            // Kotlin before its last grammar: `return x`.
            "return_expression" => {
                let to = match s.back {
                    NONE => To::Read,
                    back => To::Into(back),
                };
                self.push_all(s, &named(n), to);
            }
            "send_statement" => {
                let g = To::Into(self.out.fresh());
                self.push_all(s, &named(n), g);
            }
            "receive_statement" | "type_switch_statement" => {
                let left = field("left").or(field("alias"));
                let right = field("right").or(field("value"));
                for c in named(n).into_iter().rev() {
                    if ![left, right].iter().flatten().any(|f| f.id() == c.id()) {
                        self.push(s, c, To::Read);
                    }
                }
                let g = self.out.fresh();
                self.give(s, left, right, g);
            }
            "class_body"
            | "interface_body"
            | "enum_body"
            | "enum_body_declarations"
            | "enum_class_body" => {
                self.push_all(s, &rev(named(n)), To::Read);
            }
            "expression_statement"
            | "switch_rule"
            | "when_entry"
            | "when_expression"
            | "switch_expression"
            | "try_expression" => {
                // The last of a branch is what it gives.
                let value = matches!(s.to, To::Into(_));
                let first = named(n).first().map(|c| c.id());
                let of = field("condition").or(field("value")).map(|c| c.id());
                for c in named(n).into_iter().rev() {
                    let test = kind == "when_entry" && Some(c.id()) == first && value
                        || kind == "switch_expression" && Some(c.id()) == of;
                    let to = if test { To::Read } else { s.to };
                    self.push(s, c, to);
                }
            }
            // What stands around it is told to what is in it.
            "decorated_definition" | "field_declaration" => {
                let given = self.text(n).trim_start().starts_with('@');
                let all = named(n);
                self.marked.extend(all.iter().map(|c| (c.id(), given)));
                self.push_all(s, &rev(all), To::Read);
            }
            // Kotlin: `val gateway get() = Fake(check)`
            "getter" => {
                for c in named(n) {
                    let block = c.named_child(0).is_some_and(|b| b.kind() == "block");
                    match c.kind() == "function_body" && !block {
                        true => self.push_all(s, &rev(named(c)), s.to),
                        false => self.push(s, c, To::Read),
                    }
                }
            }
            // What was begun before ends here: `await later`.
            "await_expression" | "await" if s.to == To::Read => {
                let to = To::Into(self.out.fresh());
                self.push_all(s, &named(n), to);
            }
            _ if passes_on(kind) => {
                let same = matches!(kind, "annotated_lambda" | "value_argument");
                let runs = if same { s.runs } else { Runs::No };
                let all = named(n);
                // `f(cents = 4)`
                let all = match (kind, &all[..]) {
                    ("value_argument", [_, value]) => vec![*value],
                    _ => rev(all),
                };
                let literal = match kind {
                    "array" | "list" | "tuple" | "set" | "dictionary" | "literal_value"
                    | "array_initializer" | "collection_literal" => self.out.fresh(),
                    "literal_element" | "parenthesized_expression" => s.literal,
                    _ => NONE,
                };
                for c in all {
                    self.open.push(Step {
                        node: c,
                        literal,
                        runs,
                        ..s
                    });
                }
            }
            _ if is_understood(kind) => {
                let all = named(n);
                let last = all.last().map(|c| c.id());
                let block = self.is_kotlin()
                    && matches!(
                        kind,
                        "block" | "statements" | "control_structure_body" | "catch_block"
                    );
                for c in rev(all) {
                    let value = block && Some(c.id()) == last;
                    self.push(s, c, if value { s.to } else { To::Read });
                }
            }
            _ if n.named_child_count() == 0 => {}
            _ => {
                let odd = self.odd();
                self.push_all(s, &rev(named(n)), odd);
            }
        }
    }

    fn is_function(&self, n: Node<'_>) -> bool {
        is_closure(n, self.source)
            || matches!(
                n.kind(),
                "function_declaration"
                    | "generator_function_declaration"
                    | "generator_function"
                    | "function_definition"
                    | "method_declaration"
                    | "method_definition"
                    | "constructor_declaration"
                    | "compact_constructor_declaration"
                    | "secondary_constructor"
                    | "lambda_literal"
                    | "anonymous_function"
            )
    }

    /// A test, a hook or a fixture, whose parameters somebody fills:
    /// `def test_pay(gateway)`, `@ParameterizedTest void pays(Gateway g)`.
    fn is_of_runner(&self, n: Node<'_>) -> bool {
        let marked = self.text(n).trim_start();
        let name = n.child_by_field_name("name").map_or("", |c| self.text(c));
        match self.language {
            Language::Python => {
                let decorated = self.marked.contains_key(&n.id());
                name.starts_with("test") || name.starts_with("setup") || decorated
            }
            Language::Java | Language::Kotlin => {
                marked.starts_with('@') && !marked.starts_with("@Override")
            }
            _ => false,
        }
    }

    /// `gateway.calls`, `this.gateway`, `fakes.never`.
    fn member(&mut self, s: Step<'t>) {
        let n = s.node;
        let parts = named(n);
        let (Some(of), Some(name)) = (parts.first().copied(), parts.last().copied()) else {
            return;
        };
        self.member_of(s, of, name, How::Goes(s.to));
    }

    fn member_of(&mut self, s: Step<'t>, of: Node<'t>, name: Node<'t>, how: How) -> Option<usize> {
        let to = match how {
            How::Goes(to) => to,
            How::Called(g) => To::Into(g),
        };
        let member = self.text(name);
        if names::names_an_assertion(self.text(s.node))
            && let How::Goes(To::Into(g)) = how
        {
            self.out.odd.push(g);
        }
        let own = matches!(of.kind(), "this" | "this_expression")
            || self.language == Language::Python && matches!(self.text(of), "self" | "cls");
        if own {
            // In a literal it is what that has.
            if s.own != NONE && s.own != s.class {
                self.push(s, of, to);
                return None;
            }
            let node = self.field(s, member);
            self.out.uses.push(Use {
                at: name.start_byte(),
                name: member,
                member: None,
                node,
                how,
                own: true,
            });
            return Some(self.out.uses.len() - 1);
        }
        if is_identifier(of) {
            return self.note_use(s, of, Some(member), how);
        }
        self.push(s, of, to);
        None
    }

    /// `this::check`, `Fakes::check`, `::check`, `Four::new`.
    fn reference(&mut self, s: Step<'t>) {
        let To::Into(g) = s.to else { return };
        let all = self.text(s.node);
        let (of, name) = all.rsplit_once("::").unwrap_or(("", all));
        let (of, name) = (of.trim(), name.trim());
        if names::names_an_assertion(name) || of.contains(['(', '.', '[']) {
            self.out.odd.push(g);
            return;
        }
        if name == "new" {
            self.of_type(of, g);
            return;
        }
        let at = s.node.start_byte();
        if !matches!(of, "" | "this") {
            let scope = self.code.changes.scope(of, at);
            let node = self.out.name(of, scope);
            self.out.uses.push(Use {
                at,
                name: of,
                member: Some(name),
                node,
                how: How::Goes(s.to),
                own: false,
            });
            return;
        }
        let node = self.out.name(name, FILE);
        self.out.uses.push(Use {
            at,
            name,
            member: None,
            node,
            how: How::Goes(s.to),
            own: false,
        });
    }

    /// The group has an object of the type `name`.
    fn of_type(&mut self, name: &'s str, g: u32) {
        let node = self.out.name(name, FILE);
        self.out.uses.push(Use {
            at: usize::MAX,
            name,
            member: None,
            node,
            how: How::Called(g),
            own: false,
        });
    }

    /// `{ gateway, charge: check, pay(n) { … } }`
    fn object(&mut self, s: Step<'t>) {
        let g = match s.to {
            To::Into(g) => g,
            To::Read => self.out.fresh(),
        };
        let literal = self.out.fresh();
        for c in rev(named(s.node)) {
            let methods = c.kind() == "method_definition";
            self.open.push(Step {
                node: c,
                to: To::Into(g),
                own: if methods { g } else { s.own },
                literal,
                runs: Runs::No,
                ..s
            });
        }
    }

    /// Gives `value` to what stands left of it; both are in the group `g`.
    fn give(&mut self, s: Step<'t>, left: Option<Node<'t>>, value: Option<Node<'t>>, g: u32) {
        let holds = value.is_some_and(|v| !is_plain(self.language, v, self.source));
        // `const check = (n) => …` is a function by that name.
        let function = value.filter(|v| self.is_function(*v));
        // Python: `gateway = Gateway()` in a class is `self.gateway`.
        let in_class = s.class != NONE && s.back == NONE && self.language == Language::Python;
        if let Some(name) = left.filter(|l| in_class && is_identifier(*l)) {
            let node = self.field(s, self.text(name));
            let of = self.know(node);
            of.declared = true;
            of.holds |= holds;
            if let Some(f) = function {
                self.function(Step { node: f, ..s }, Some(node));
                return;
            }
            of.other |= holds;
            self.out.join(node, g);
        }
        if let (Some(name), Some(f)) = (left.filter(|l| is_identifier(*l)), function) {
            let node = self.declare(s, name, false);
            self.know(node).holds = true;
            let of = Step { node: f, ..s };
            self.function(of, Some(node));
            return;
        }
        if let Some(v) = value {
            self.push(s, v, To::Into(g));
        }
        if let Some(left) = left {
            self.declare_all(s, left, holds);
            self.push(s, left, To::Into(g));
        }
    }

    /// Declares the names of a pattern, but not what a member is of.
    fn declare_all(&mut self, s: Step<'t>, left: Node<'t>, holds: bool) {
        if is_identifier(left) {
            self.declare(s, left, holds);
            return;
        }
        let mut open = vec![left];
        while let Some(n) = open.pop() {
            match n.kind() {
                _ if is_identifier(n) => {
                    self.declare(s, n, true);
                }
                "pair_pattern" => open.extend(n.child_by_field_name("value")),
                "assignment_pattern" | "object_assignment_pattern" => {
                    open.extend(n.child_by_field_name("left"));
                }
                "variable_declaration" => open.extend(n.named_child(0)),
                kind if passes_on(kind) => open.extend(named(n)),
                _ => {}
            }
        }
    }

    fn assignment(&mut self, s: Step<'t>) {
        let n = s.node;
        let parts = named(n);
        let left = n.child_by_field_name("left").or(parts.first().copied());
        let right = n.child_by_field_name("right");
        let right = right.or_else(|| parts.last().copied().filter(|r| Some(*r) != left));
        let Some(left) = left else { return };
        let g = self.out.fresh();
        if let To::Into(to) = s.to {
            self.out.join(to, g);
        }
        let Some(right) = right.filter(|r| r.kind() != "type") else {
            // Python: `gateway: Gateway`
            self.declare_all(s, left, false);
            return;
        };
        let place = self.text(left);
        // What the environment has is text.
        if is_environment(place) {
            self.push(s, right, To::Read);
            return;
        }
        let script = matches!(
            self.language,
            Language::JavaScript | Language::TypeScript | Language::Tsx
        );
        if script && place == "module.exports" {
            self.exports(s, right);
            return;
        }
        let export = place.strip_prefix("module.").unwrap_or(place);
        if let Some(name) = export.strip_prefix("exports.").filter(|_| script) {
            let name = name.split(['.', '[']).next().unwrap_or(name);
            let to = self.export_as(name);
            self.push(s, right, To::Into(to));
            return;
        }
        // `a, b = one, two`
        let lists = |n: Node<'t>| match n.kind() {
            "expression_list" | "pattern_list" | "tuple_pattern" | "tuple" => named(n),
            _ => vec![n],
        };
        let (to, from) = (lists(left), lists(right));
        let sign = self.source.get(left.end_byte()..right.start_byte());
        let adds = sign.is_some_and(|b| b.contains("+=") || b.contains("|="));
        if to.len() == from.len() && !adds {
            let one = to.len() == 1;
            for (l, r) in to.into_iter().zip(from) {
                let g = if one { g } else { self.out.fresh() };
                self.assign(s, l, r, g);
            }
            return;
        }
        self.assign(s, left, right, g);
    }

    /// Gives a value to a name, or to a member of something.
    fn assign(&mut self, s: Step<'t>, left: Node<'t>, right: Node<'t>, g: u32) {
        if is_identifier(left) {
            // `till.apply { on = check }`: whether that is a name of its own
            // is not seen.
            if self.is_kotlin() && s.own != NONE && s.own != s.class {
                self.out.join(s.own, g);
            }
            if self.language == Language::Python {
                self.give(s, Some(left), Some(right), g);
                return;
            }
            // Where it is declared is said elsewhere, or in another file.
            let node = self.node(s, left);
            let holds = !is_plain(self.language, right, self.source);
            let of = self.know(node);
            of.holds |= holds;
            of.other = true;
            self.push(s, right, To::Into(g));
            self.push(s, left, To::Into(g));
            return;
        }
        // `this.gateway = …` says that there is one.
        let parts = named(left);
        let of_own = parts.first().is_some_and(|o| {
            matches!(o.kind(), "this" | "this_expression")
                || self.language == Language::Python && self.text(*o) == "self"
        });
        if of_own && parts.len() == 2 && s.own == s.class {
            let node = self.field(s, self.text(parts[1]));
            let holds = !is_plain(self.language, right, self.source);
            let of = self.know(node);
            of.declared = true;
            of.holds |= holds;
            if self.is_function(right) {
                self.function(Step { node: right, ..s }, Some(node));
                return;
            }
            self.know(node).other = true;
        }
        if !is_plain(self.language, right, self.source) {
            self.out.filled.push((g, left.start_byte()));
        }
        // `Gateway.prototype = { … }`: it is more than the function it was.
        let mut root = left;
        while let Some(of) = root.named_child(0).filter(|_| !is_identifier(root)) {
            root = of;
        }
        if is_identifier(root) {
            let node = self.node(s, root);
            let holds = !is_plain(self.language, right, self.source);
            let of = self.know(node);
            of.other |= holds;
            of.holds |= holds;
        }
        self.push(s, right, To::Into(g));
        self.push(s, left, To::Into(g));
    }

    fn declaration(&mut self, s: Step<'t>) {
        let n = s.node;
        let field = |f: &str| n.child_by_field_name(f);
        let g = self.out.fresh();
        match n.kind() {
            "short_var_declaration" | "var_spec" | "const_spec" => {
                let mut w = n.walk();
                let left = match field("left") {
                    Some(l) => named(l),
                    None => n.children_by_field_name("name", &mut w).collect(),
                };
                let right = field("right").or(field("value"));
                let values = right.map(named).unwrap_or_default();
                if let Some(ty) = field("type") {
                    let ty = self.text(ty).trim_start_matches('*');
                    for name in &left {
                        let node = self.declare(s, *name, true);
                        self.of_type(ty, node);
                    }
                }
                if values.len() == left.len() {
                    for (l, r) in left.into_iter().zip(values) {
                        let one = self.out.fresh();
                        self.give(s, Some(l), Some(r), one);
                    }
                    return;
                }
                for l in left {
                    self.declare_all(s, l, right.is_some());
                    self.push(s, l, To::Into(g));
                }
                right.into_iter().for_each(|r| self.push(s, r, To::Into(g)));
            }
            "property_declaration" if self.is_kotlin() => {
                let parts = named(n);
                let name = parts.iter().copied().find(|c| {
                    matches!(
                        c.kind(),
                        "variable_declaration" | "multi_variable_declaration"
                    )
                });
                let Some(name) = name else { return };
                let own = s.back == NONE && s.class != NONE;
                let one = name
                    .named_child(0)
                    .filter(|_| name.kind() == "variable_declaration");
                if let Some(one) = one.filter(|_| own) {
                    let node = self.field(s, self.text(one));
                    self.know(node).declared = true;
                }
                let after = parts.into_iter().filter(|c| {
                    c.start_byte() > name.start_byte()
                        && !matches!(c.kind(), "setter" | "type_constraints")
                        && !is_passed_over(c.kind())
                });
                let after: Vec<_> = after.collect();
                let late = self.text(n).contains("lateinit") && self.text(n).starts_with('@');
                if late {
                    self.out.odd.push(g);
                }
                match after[..] {
                    [value] if !matches!(value.kind(), "getter" | "property_delegate") => {
                        self.give(s, one.or(Some(name)), Some(value), g);
                    }
                    _ => {
                        self.declare_all(s, name, true);
                        self.push(s, name, To::Into(g));
                        for c in after {
                            self.open.push(Step {
                                node: c,
                                to: To::Into(g),
                                back: g,
                                literal: NONE,
                                runs: Runs::No,
                                ..s
                            });
                        }
                    }
                }
            }
            "field_definition" | "public_field_definition" => {
                let Some(name) = field("name").or(field("property")) else {
                    return;
                };
                let node = self.field(s, self.text(name));
                let value = field("value");
                let holds = value.is_some_and(|v| !is_plain(self.language, v, self.source));
                let of = self.know(node);
                of.declared = true;
                of.holds |= holds;
                match value.filter(|v| self.is_function(*v)) {
                    Some(f) => self.function(Step { node: f, ..s }, Some(node)),
                    None => {
                        self.out.join(node, g);
                        value.into_iter().for_each(|v| self.push(s, v, To::Into(g)));
                    }
                }
            }
            _ => {
                let (name, value) = (field("name"), field("value"));
                // `const mail = require("../src/mail")` is an import.
                if value.is_some_and(|v| self.brings(name, v)) {
                    return;
                }
                let java = self.marked.remove(&n.id());
                if let (Some(given), Some(name)) = (java, name) {
                    let node = self.field(s, self.text(name));
                    self.know(node).declared = true;
                    // `@Mock Gateway gateway;`: somebody else gives it one.
                    if value.is_none() && given {
                        self.know(node).holds = true;
                        self.out.odd.push(node);
                    }
                }
                self.give(s, name, value, g);
            }
        }
    }

    /// Whether a value is another file: `require("./fakes.js")`.
    fn brings(&mut self, name: Option<Node<'t>>, mut value: Node<'t>) -> bool {
        while matches!(
            value.kind(),
            "await_expression" | "parenthesized_expression"
        ) {
            let Some(of) = value.named_child(0) else {
                return false;
            };
            value = of;
        }
        if value.kind() != "call_expression" {
            return false;
        }
        let of = value.child_by_field_name("function").map(|f| self.text(f));
        let args = value.child_by_field_name("arguments").map(named);
        let path = args.and_then(|a| a.first().copied());
        let Some(path) = path.filter(|p| p.kind() == "string") else {
            return false;
        };
        match of {
            // The index has it.
            Some("require") => return true,
            Some("import") => {}
            _ => return false,
        }
        let path = self.text(path).trim_matches(['"', '\'', '`']);
        let Some(name) = name else { return true };
        if is_identifier(name) {
            self.out.brought.push((self.text(name), None, path));
            return true;
        }
        for c in named(name) {
            let (there, here) = match c.kind() {
                "pair_pattern" => (c.child_by_field_name("key"), c.child_by_field_name("value")),
                _ => (Some(c), Some(c)),
            };
            if let Some((there, here)) = there.zip(here) {
                let there = Some(self.text(there));
                self.out.brought.push((self.text(here), there, path));
            }
        }
        true
    }

    /// `for (const row of rows)`, `for _, tt := range tests`, `for r in rows`.
    fn repeat(&mut self, s: Step<'t>) {
        let n = s.node;
        let field = |f: &str| n.child_by_field_name(f);
        let parts = named(n);
        let kotlin = self.is_kotlin() && n.kind() == "for_statement";
        let (left, right) = match kotlin {
            true => (parts.first().copied(), parts.get(1).copied()),
            false => (
                field("left").or_else(|| field("name").filter(|_| field("init").is_none())),
                field("right").or(field("value")),
            ),
        };
        for c in rev(parts) {
            if ![left, right].iter().flatten().any(|f| f.id() == c.id()) {
                self.push(s, c, To::Read);
            }
        }
        let g = self.out.fresh();
        if let Some(right) = right {
            self.push(s, right, To::Into(g));
        }
        if let Some(left) = left {
            // Go has the place first.
            let all = match left.kind() {
                "expression_list" => named(left),
                _ => vec![left],
            };
            let place = all.len() > 1 && self.language == Language::Go;
            for (i, l) in all.into_iter().enumerate() {
                let index = place && i == 0;
                match is_identifier(l) {
                    true => {
                        self.declare(s, l, !index);
                    }
                    false => self.declare_all(s, l, true),
                }
                self.push(s, l, To::Into(g));
            }
        }
    }

    /// A function: its names and its body. `name` is what it is known by, where
    /// that does not stand in it.
    fn function(&mut self, s: Step<'t>, name: Option<u32>) {
        let n = s.node;
        let field = |f: &str| n.child_by_field_name(f);
        let at = span(n);
        let within = if s.within.1 > n.start_byte() {
            s.within
        } else {
            at
        };
        let method = matches!(
            n.kind(),
            "method_definition"
                | "method_declaration"
                | "constructor_declaration"
                | "compact_constructor_declaration"
                | "secondary_constructor"
        ) || s.class != NONE && s.back == NONE;
        let io = self.out.fresh();
        let (mut own, mut owner, mut home) = (s.own, s.literal, at);
        let receiver = field("receiver").map(named);
        let receiver = receiver.and_then(|r| r.first().copied());
        let mut known = name;
        if let Some(r) = receiver.filter(|_| self.language == Language::Go) {
            let ty = r.child_by_field_name("type").map_or("", |t| self.text(t));
            let ty = ty.trim_start_matches(['*', '(', ' ']);
            let ty = ty.split(['[', ')']).next().unwrap_or(ty);
            let class = self.class_of_go(ty);
            if let Some(name) = r.child_by_field_name("name") {
                let node = self.declare(s, name, true);
                self.out.join(node, class);
            }
            owner = class;
            let value = Value {
                span: at,
                within: at,
                owner,
            };
            self.out.values.push((class, value));
            if let Some(name) = field("name") {
                let node = self.field(s, self.text(name));
                let of = self.know(node);
                (of.declared, of.holds) = (true, true);
                known = Some(node);
            }
        } else if method && s.literal == NONE && s.class != NONE {
            owner = s.class;
            let i = self.out.functions.len() as u32;
            let source = self.source;
            let of = self.know(s.class).class.get_or_insert_default();
            home = of.span;
            let constructor = n.kind().contains("constructor");
            let name = field("name").map(|c| text(c, source));
            if constructor || name.is_some_and(|n| matches!(n, "constructor" | "__init__")) {
                of.makers.push(i);
            } else if let Some(name) = name.filter(|_| known.is_none()) {
                let node = self.field(s, name);
                let of = self.know(node);
                (of.declared, of.holds) = (true, true);
                known = Some(node);
            }
        } else if known.is_none()
            && s.literal == NONE
            && let Some(name) = field("name").filter(|c| is_identifier(*c))
        {
            // Its name is known around it.
            let scope = match n.kind() {
                "function_expression" => at,
                _ => self
                    .code
                    .changes
                    .scope(self.text(name), n.start_byte().saturating_sub(1)),
            };
            let scope = if n.start_byte() == 0 { FILE } else { scope };
            let node = self.out.name(self.text(name), scope);
            let of = self.know(node);
            (of.declared, of.holds) = (true, true);
            known = Some(node);
        }
        let value = Value {
            span: at,
            within,
            owner,
        };
        let i = self.out.functions.len() as u32;
        self.out.by_start.insert(at.0, i);
        let step = Step {
            to: To::Into(io),
            back: io,
            own,
            within,
            literal: NONE,
            runs: Runs::No,
            ..s
        };
        // Kotlin: `fun Till.arm() { on = check }`, `till.apply { … }`.
        let lambda = n.kind() == "lambda_literal";
        let extends = self.is_kotlin() && !lambda && receiver_of_kotlin(n).is_some();
        if extends || lambda && s.runs == Runs::On {
            own = io;
        }
        let parts = named(n);
        let has_names = parts.iter().any(|c| c.kind() == "lambda_parameters");
        let mut it = s.it;
        if lambda && !has_names && matches!(s.to, To::Into(_)) {
            it = self.out.fresh();
            self.out.join(it, io);
            let of = Name {
                scope: at,
                declared: true,
                holds: true,
                ..Name::default()
            };
            self.out.of.insert(it, of);
        }
        if extends && let Some(name) = field("name") {
            let name = self.text(name);
            let all = self.out.extensions.entry(name).or_default();
            all.push(self.out.functions.len() as u32);
        }
        let mut takes = extends;
        for c in &parts {
            let params = matches!(
                c.kind(),
                "formal_parameters"
                    | "parameters"
                    | "lambda_parameters"
                    | "inferred_parameters"
                    | "function_value_parameters"
            ) || field("parameters").is_some_and(|p| p.id() == c.id())
                || field("parameter").is_some_and(|p| p.id() == c.id());
            if params {
                takes |= self.parameters(step, *c, io);
            }
        }
        // Go: `func bell() (b *Bell)`
        if let Some(r) = field("result").filter(|r| r.kind() == "parameter_list") {
            self.parameters(step, r, io);
        }
        self.out.functions.push(Function {
            value,
            io,
            takes,
            home,
            callers: Vec::new(),
            handed: false,
            of_runner: self.is_of_runner(n),
            name: None,
        });
        match (known, s.to) {
            (Some(node), _) => self.know(node).functions.push(i),
            (None, To::Into(g)) => {
                self.out.functions[i as usize].handed = true;
                self.out.join(g, io);
                if s.runs == Runs::No {
                    self.out.values.push((g, value));
                }
            }
            (None, To::Read) => {}
        }
        let step = Step { own, it, ..step };
        let body = field("body");
        for c in rev(parts) {
            let is_body = body.is_some_and(|b| b.id() == c.id()) || c.kind() == "function_body";
            let head = field("name").is_some_and(|x| x.id() == c.id())
                || field("parameters").is_some_and(|x| x.id() == c.id())
                || field("parameter").is_some_and(|x| x.id() == c.id())
                || field("receiver").is_some_and(|x| x.id() == c.id())
                || field("result").is_some_and(|x| x.id() == c.id())
                || c.kind().contains("parameters");
            if head {
                continue;
            }
            let expression = match n.kind() {
                "arrow_function" | "lambda_expression" | "lambda" => {
                    is_body && !matches!(c.kind(), "statement_block" | "block")
                }
                // `fun total() = 4`, but not `fun total() { … }`.
                _ if is_body && self.is_kotlin() => {
                    c.named_child(0).is_some_and(|b| b.kind() != "block")
                }
                _ => lambda && c.end_byte() == last_end(n),
            };
            if expression && c.kind() == "function_body" {
                self.push_all(step, &rev(named(c)), To::Into(io));
            } else {
                let to = if expression { To::Into(io) } else { To::Read };
                self.push(step, c, to);
            }
        }
    }

    /// Declares the parameters in `n`; whether one of them is no handle.
    fn parameters(&mut self, s: Step<'t>, n: Node<'t>, io: u32) -> bool {
        let mut open = vec![n];
        let mut takes = false;
        while let Some(n) = open.pop() {
            let field = |f: &str| n.child_by_field_name(f);
            match n.kind() {
                _ if is_identifier(n) => {
                    let name = self.text(n);
                    if self.language == Language::Python && matches!(name, "self" | "cls") {
                        continue;
                    }
                    let node = self.declare(s, n, true);
                    if self.code.is_handle(name) {
                        self.know(node).handle = true;
                    } else {
                        takes = true;
                        self.out.join(node, io);
                    }
                }
                kind if is_passed_over(kind) => {}
                "parameter_declaration" | "variadic_parameter_declaration" => {
                    let mut w = n.walk();
                    open.extend(n.children_by_field_name("name", &mut w));
                }
                "pair_pattern" => open.extend(field("value")),
                "parameter" | "class_parameter" | "variable_declaration" | "typed_parameter" => {
                    let mut of = named(n).into_iter();
                    open.extend(of.find(|c| !is_passed_over(c.kind())));
                }
                "required_parameter"
                | "optional_parameter"
                | "default_parameter"
                | "typed_default_parameter"
                | "assignment_pattern"
                | "object_assignment_pattern"
                | "formal_parameter"
                | "spread_parameter"
                | "variable_declarator" => {
                    let name = field("pattern").or(field("name")).or(field("left"));
                    let name = name.or_else(|| named(n).pop());
                    // `constructor(private gateway: Gateway)`
                    let mut w = n.walk();
                    let kept = n
                        .children(&mut w)
                        .any(|c| c.kind() == "accessibility_modifier" || c.kind() == "readonly");
                    if let Some(name) = name.filter(|_| kept) {
                        let node = self.field(s, self.text(name));
                        let of = self.know(node);
                        (of.declared, of.holds) = (true, true);
                        self.out.join(node, io);
                    }
                    open.extend(name);
                    if let Some(v) = field("value").or(field("right")) {
                        self.push(s, v, To::Into(io));
                    }
                }
                "function_value_parameters" => {
                    for c in named(n) {
                        match c.kind() {
                            "parameter" => open.push(c),
                            // What it is when it is left out.
                            _ => self.push(s, c, To::Into(io)),
                        }
                    }
                }
                _ => open.extend(named(n)),
            }
        }
        takes
    }

    fn class_of_go(&mut self, name: &'s str) -> u32 {
        let node = self.out.name(name, FILE);
        let of = self.know(node);
        (of.declared, of.holds) = (true, true);
        of.class.get_or_insert_default().name = name;
        node
    }

    /// Go: a struct has the methods of each type that is in it without a name.
    fn embeds(&mut self, class: u32, n: Node<'t>, ty: Option<Node<'t>>) {
        let Some(ty) = ty.filter(|t| t.kind() == "struct_type") else {
            return;
        };
        for f in named(ty).into_iter().flat_map(named) {
            let has_name = f.child_by_field_name("name").is_some();
            let ty = f.child_by_field_name("type").filter(|_| !has_name);
            let Some(ty) = ty.filter(|_| f.kind() == "field_declaration") else {
                continue;
            };
            let name = self.text(ty).trim_start_matches('*');
            self.of_type(name, class);
            let value = Value {
                span: span(n),
                within: span(n),
                owner: class,
            };
            self.out.values.push((class, value));
        }
    }

    /// A class: its name, what it extends, and what is in it.
    fn class(&mut self, s: Step<'t>) {
        let n = s.node;
        let parts = named(n);
        let body = |c: &Node<'t>| {
            c.kind().ends_with("class_body")
                || matches!(c.kind(), "enum_body" | "interface_body" | "block")
        };
        if n.kind() == "companion_object" {
            let all: Vec<_> = parts.into_iter().filter(body).collect();
            self.push_all(s, &all, To::Read);
            return;
        }
        let head = |c: &Node<'t>| is_identifier(*c) || c.kind() == "type_identifier";
        let name = n.child_by_field_name("name");
        let name = name.or_else(|| parts.iter().copied().find(head));
        let name = name.filter(|_| n.kind() != "object_literal");
        let class = match name {
            Some(name) => {
                let name = self.text(name);
                let scope = self.code.changes.scope(name, n.start_byte());
                let node = self.out.name(name, scope);
                self.know(node).class.get_or_insert_default().name = name;
                node
            }
            None => self.out.fresh(),
        };
        self.fill_class(s, class, span(n));
        if let To::Into(g) = s.to {
            self.out.join(g, class);
        }
        let inside = Step {
            to: To::Read,
            back: NONE,
            own: class,
            class,
            it: NONE,
            literal: NONE,
            ..s
        };
        for c in rev(parts) {
            match c.kind() {
                _ if body(&c) => self.push(inside, c, To::Read),
                // An interface can have methods that do something, too.
                "class_heritage"
                | "superclass"
                | "delegation_specifiers"
                | "argument_list"
                | "super_interfaces"
                | "extends_interfaces" => {
                    self.bases(inside, c);
                }
                "primary_constructor" | "formal_parameters" => self.primary(inside, c),
                _ => {}
            }
        }
    }

    fn fill_class(&mut self, s: Step<'t>, class: u32, at: Span) {
        let within = if s.within.1 > at.0 { s.within } else { at };
        let of = self.know(class);
        (of.declared, of.holds) = (true, true);
        of.class.get_or_insert_default().span = at;
        let value = Value {
            span: at,
            within,
            owner: class,
        };
        self.out.values.push((class, value));
    }

    /// What a class extends, which its objects have as well.
    fn bases(&mut self, s: Step<'t>, n: Node<'t>) {
        let mut open = named(n);
        while let Some(c) = open.pop() {
            match c.kind() {
                "extends_clause" | "delegation_specifier" | "type_list" => open.extend(named(c)),
                "implements_clause" | "type_arguments" => {}
                "constructor_invocation" => {
                    for of in named(c) {
                        match of.kind() {
                            "value_arguments" => self.push(s, of, To::Into(s.class)),
                            _ => open.push(of),
                        }
                    }
                }
                "identifier"
                | "type_identifier"
                | "user_type"
                | "generic_type"
                | "scoped_type_identifier"
                | "attribute"
                | "member_expression" => {
                    let name = self.text(c).split(['<', '(', ' ']).next().unwrap_or("");
                    let last = name.rsplit('.').next().unwrap_or(name);
                    let plain = ["object", "Protocol", "ABC", "Generic", "Exception"];
                    if plain.contains(&last) {
                        continue;
                    }
                    self.out.bases.push(name);
                    self.of_type(name, s.class);
                }
                _ => self.push(s, c, To::Into(s.class)),
            }
        }
    }

    /// Kotlin and Java's records: the parameters of a class are its fields.
    fn primary(&mut self, s: Step<'t>, n: Node<'t>) {
        let io = self.out.fresh();
        let at = span(n);
        let i = self.out.functions.len() as u32;
        let class = self.know(s.class).class.get_or_insert_default();
        class.makers.push(i);
        let home = class.span;
        let mut takes = false;
        for c in named(n).into_iter().flat_map(|c| match c.kind() {
            "class_parameters" => named(c),
            _ => vec![c],
        }) {
            let mut of = named(c).into_iter();
            let Some(name) = of.find(|c| is_identifier(*c)) else {
                continue;
            };
            takes = true;
            let node = self.field(s, self.text(name));
            let known = self.know(node);
            (known.declared, known.holds, known.other) = (true, true, true);
            self.out.join(node, io);
            of.for_each(|v| self.push(s, v, To::Into(io)));
        }
        self.out.functions.push(Function {
            value: Value {
                span: at,
                within: at,
                owner: s.class,
            },
            io,
            takes,
            home,
            callers: Vec::new(),
            handed: false,
            of_runner: self.is_of_runner(n),
            name: None,
        });
    }

    /// A group for what a call or an operator is given. What it gives has it.
    fn result(&mut self, s: Step<'t>) -> u32 {
        let g = self.out.fresh();
        if let To::Into(to) = s.to {
            self.out.ways.push((to, g, Way::Has));
            self.out.ways.push((g, to, Way::In));
        }
        g
    }

    fn callee(&self, n: Node<'t>) -> Option<Callee<'s, 't>> {
        let field = |f: &str| n.child_by_field_name(f);
        let mut args = field("arguments").map_or_else(Vec::new, |a| match a.kind() {
            // `` arm`all of ${gateway}` ``
            "template_string" => named(a).into_iter().flat_map(named).collect(),
            _ => named(a),
        });
        let mut of = field("function").or(field("constructor")).or(field("type"));
        let mut on = field("object");
        let mut name = field("name").filter(|_| n.kind() == "method_invocation");
        if self.is_kotlin() {
            let mut n = n;
            // `f(4) { … }` is a call of the call.
            for _ in 0..4 {
                let parts = named(n);
                let (first, rest) = parts.split_first()?;
                for c in rest {
                    match c.kind() {
                        "value_arguments" | "call_suffix" => args.extend(named(*c)),
                        "annotated_lambda" | "lambda_literal" => args.push(*c),
                        _ => {}
                    }
                }
                of = Some(*first);
                let only = rest.iter().all(|c| c.kind() == "annotated_lambda");
                if first.kind() != "call_expression" || !only {
                    break;
                }
                n = *first;
            }
        }
        let mut other = None;
        if name.is_none() {
            let of = of?;
            match of.kind() {
                "member_expression"
                | "selector_expression"
                | "attribute"
                | "navigation_expression" => {
                    let parts = named(of);
                    on = parts.first().copied();
                    name = parts.last().copied();
                }
                _ if is_identifier(of) => name = Some(of),
                _ => other = Some(of),
            }
        }
        let mut root = on.or(name).or(other)?;
        for _ in 0..32 {
            if is_identifier(root) || root.kind().starts_with("this") {
                break;
            }
            match named(root).first() {
                Some(c) => root = *c,
                None => break,
            }
        }
        Some(Callee {
            on,
            name: name.map_or("", |n| self.text(n)),
            root: text(root, self.source),
            root_at: root,
            last: name,
            other,
            args,
        })
    }

    fn call(&mut self, s: Step<'t>) {
        let n = s.node;
        let kind = n.kind();
        // `super(gateway)`, `this(gateway)`: for the object itself.
        if matches!(
            kind,
            "explicit_constructor_invocation" | "constructor_delegation_call"
        ) || self.text(n).starts_with("super")
        {
            let to = match s.class {
                NONE => self.odd(),
                class => To::Into(class),
            };
            for c in rev(named(n)) {
                let args = c.kind().contains("argument");
                let all = if args { rev(named(c)) } else { vec![] };
                self.push_all(s, &all, to);
            }
            return;
        }
        let Some(c) = self.callee(n) else { return };
        let made = matches!(kind, "new_expression" | "object_creation_expression");
        let handle = is_identifier(c.root_at) && {
            let node = self.node(s, c.root_at);
            self.know(node).handle
        };
        let declared = self.code.changes.is_declared(c.name);
        if !made && only_reads(self.language, &c, handle, declared) {
            // `setup(gateway)`: whether that is the runner's is not seen.
            let runs = c.on.is_none() && !names::is_known_assertion(c.name);
            let runs = runs && !reads(self.language, c.name, c.args.len());
            for a in rev(c.args) {
                let to = match runs && is_identifier(a) {
                    true => self.odd(),
                    false => To::Read,
                };
                self.push(s, a, to);
            }
            c.on.into_iter().for_each(|o| self.push(s, o, To::Read));
            return;
        }
        let g = self.result(s);
        // `Promise.resolve(gateway).then((g) => { g.charge = check; })`: what
        // a function gets from a call can be what that was given.
        let gets = |a: &Node<'t>| {
            is_identifier(*a) || self.is_function(*a) || a.kind() == "annotated_lambda"
        };
        let any = c.args.iter().any(gets);
        let through = self.through.remove(&n.id());
        if through || any {
            self.through.extend(c.on.map(|on| on.id()));
        }
        if let (true, To::Into(to)) = (through, s.to) {
            self.out.ways.push((g, to, Way::Has));
        }
        // `arm.call(gateway)`: it is `this` there.
        let script = matches!(
            self.language,
            Language::JavaScript | Language::TypeScript | Language::Tsx
        );
        if script && c.on.is_some() && matches!(c.name, "call" | "apply" | "bind") {
            self.out.odd.push(g);
        }
        let path = c.args.first().filter(|a| a.kind() == "string");
        if let Some(path) = path.filter(|_| matches!(c.name, "require" | "import")) {
            // `require("./fakes.js").never`
            let name = self.text(n);
            let path = self.text(*path).trim_matches(['"', '\'', '`']);
            self.out.brought.push((name, None, path));
            let far = Far {
                name,
                member: None,
                is: Is::Same,
            };
            self.out.far.push((g, far));
            return;
        }
        // `test.each(rows)("…", (row) => …)`
        let each = c.other.and_then(|o| self.callee(o));
        let each = each.is_some_and(|c| c.name == "each");
        let runs = match c.name {
            "apply" | "run" | "with" if self.is_kotlin() => Runs::On,
            // It fails who waits for it, whenever that is.
            "then" | "catch" | "finally" => Runs::No,
            "forEachIndexed" | "mapIndexed" | "mapNotNull" | "mapToObj" | "onEach"
            | "associate" | "associateWith" | "associateBy" | "peek" | "anyMatch" | "allMatch"
            | "sortBy" => Runs::Now,
            name if each || c.on.is_some() && names::runs_what_it_gets(name) => Runs::Now,
            _ => Runs::No,
        };
        // `Object.assign(all.gateway, { charge: check })`
        if matches!(
            c.name,
            "assign"
                | "defineProperty"
                | "defineProperties"
                | "setPrototypeOf"
                | "setattr"
                | "object"
                | "method"
                | "getter"
                | "setter"
                | "spyOn"
                | "stub"
                | "replace"
        ) && c.args.len() > 1
        {
            self.out.filled.push((g, n.start_byte()));
        }
        for a in rev(c.args) {
            self.open.push(Step {
                node: a,
                to: To::Into(g),
                literal: NONE,
                runs,
                ..s
            });
        }
        if self.is_kotlin() && !c.name.is_empty() {
            // `till.apply { arm() }`
            let inside = c.on.is_none() && s.own != NONE && s.own != s.class;
            if inside {
                self.out.join(s.own, g);
            }
            if inside || c.on.is_some() {
                self.out.called_on.push((g, c.name));
            }
        }
        let how = How::Called(g);
        let of = match (c.on, c.last, c.other) {
            (Some(on), Some(name), _) => self.member_of(s, on, name, how),
            (_, Some(name), _) => self.note_use(s, name, None, how),
            (_, _, Some(ty)) if made && kind != "new_expression" => {
                let name = self.text(ty).split('<').next().unwrap_or("").trim();
                self.of_type(name, g);
                Some(self.out.uses.len() - 1)
            }
            (_, _, Some(other)) => {
                self.push(s, other, To::Into(g));
                None
            }
            _ => None,
        };
        let body = named(n).into_iter().find(|c| c.kind() == "class_body");
        if let Some(body) = body.filter(|_| made) {
            let class = self.out.fresh();
            self.fill_class(s, class, span(body));
            self.out.join(class, g);
            let inside = Step {
                back: NONE,
                own: class,
                class,
                ..s
            };
            self.push(inside, body, To::Read);
        }
        let call = Call {
            at: span(n),
            of,
            to: match s.to {
                To::Into(to) => Some(to),
                To::Read => None,
            },
            made,
            handle: false,
        };
        self.out.calls.insert(g, call);
    }

    fn export_as(&mut self, name: &'s str) -> u32 {
        if let Some(known) = self.out.exports.get(name) {
            return *known;
        }
        let new = self.out.fresh();
        self.out.exports.insert(name, new);
        new
    }

    /// `module.exports = { gateway, charge: check }`
    fn exports(&mut self, s: Step<'t>, value: Node<'t>) {
        let whole = self.export_as("*");
        if value.kind() != "object" {
            self.push(s, value, To::Into(whole));
            return;
        }
        for c in rev(named(value)) {
            let key = c
                .child_by_field_name("key")
                .or(c.child_by_field_name("name"));
            let key = key.or(Some(c)).filter(|k| k.kind() != "spread_element");
            let to = match key {
                Some(k) => self.export_as(self.text(k).trim_matches(['"', '\''])),
                None => whole,
            };
            let of = c.child_by_field_name("value").unwrap_or(c);
            self.push(s, of, To::Into(to));
        }
    }

    fn export(&mut self, s: Step<'t>) {
        let n = s.node;
        let field = |f: &str| n.child_by_field_name(f);
        // `export { never } from "./fakes.js"` is an import.
        if field("source").is_some() {
            return;
        }
        let default = self.text(n).trim_start_matches("export").trim_start();
        let default = default.starts_with("default");
        if let Some(value) = field("value") {
            let to = self.export_as("default");
            self.push(s, value, To::Into(to));
            return;
        }
        for c in rev(named(n)) {
            if c.kind() == "export_clause" {
                for e in named(c) {
                    let Some(name) = e.child_by_field_name("name") else {
                        continue;
                    };
                    let alias = e.child_by_field_name("alias").unwrap_or(name);
                    let to = self.export_as(self.text(alias));
                    self.push(s, name, To::Into(to));
                }
            } else if Some(c) == field("declaration") {
                self.push(s, c, To::Read);
                let all = match field("declaration").map(|d| d.kind()) {
                    Some("lexical_declaration" | "variable_declaration") => named(c),
                    _ => vec![c],
                };
                for d in all {
                    let Some(name) = d.child_by_field_name("name") else {
                        continue;
                    };
                    let mut open = vec![name];
                    while let Some(name) = open.pop() {
                        if is_identifier(name) || name.kind() == "type_identifier" {
                            let name = self.text(name);
                            let node = self.out.name(name, FILE);
                            let name = if default { "default" } else { name };
                            self.out.exports.insert(name, node);
                        } else {
                            open.extend(named(name));
                        }
                    }
                }
            } else {
                // TypeScript: `export = fakes`.
                let to = self.export_as("*");
                self.push(s, c, To::Into(to));
            }
        }
    }

    /// To be called when all was read: what each use says, and the groups.
    fn finish(self) -> Held<'s> {
        let mut out = self.out;
        let uses = std::mem::take(&mut out.uses);
        for u in &uses {
            out.settle(u);
        }
        out.uses = uses;
        out.settle_calls();
        let classes = out
            .of
            .iter()
            .filter_map(|(n, of)| Some((*n, of.class.as_ref()?)));
        let mut ways = Vec::new();
        for (class, of) in classes {
            for f in &of.fields {
                ways.push((class, *f, Way::Has));
                if of.given {
                    ways.push((*f, class, Way::In));
                }
            }
        }
        out.ways.extend(ways);
        out.uses.sort_by_key(|u| u.at);
        out.divide();
        out
    }
}

impl<'s> Held<'s> {
    /// What a use of a name says of the groups.
    fn settle(&mut self, u: &Use<'s>) {
        let node = self.meant(u);
        let Some(of) = self.of.get(&node) else { return };
        if of.handle {
            if let How::Goes(To::Into(g)) = u.how
                && let Some(call) = self.calls.get_mut(&g)
            {
                call.handle = true;
            }
            return;
        }
        let functions = of.functions.clone();
        let (declared, other) = (of.declared, of.other);
        let class = of.class.as_ref().map(|c| c.makers.clone());
        let (g, called) = match u.how {
            How::Goes(To::Read) => return,
            How::Goes(To::Into(g)) => (g, false),
            How::Called(g) => (g, true),
        };
        if !declared {
            let library = names::names_an_assertion(u.name) || u.name.starts_with("Assertion");
            if library && !called {
                self.odd.push(g);
            }
            let is = match called {
                true if u.at == usize::MAX => Is::Type,
                true if u.own => Is::Method,
                true => Is::Called,
                false if u.own => Is::Field,
                false => Is::Same,
            };
            let far = Far {
                name: u.name,
                member: u.member,
                is,
            };
            self.far.push((g, far));
            // The class has it from another, but it is one for all of it.
            if u.own && !called {
                self.join(g, node);
            }
            return;
        }
        if let (true, Some(makers)) = (called, class) {
            self.ways.push((g, node, Way::Of));
            for m in makers {
                self.functions[m as usize].callers.push(g);
            }
            return;
        }
        for i in &functions {
            let f = &mut self.functions[*i as usize];
            let io = f.io;
            if called {
                f.callers.push(g);
                self.ways.push((g, io, Way::Runs(*i)));
            } else {
                f.handed = true;
                let value = f.value;
                self.values.push((g, value));
                self.join(g, io);
            }
        }
        if functions.is_empty() || other || !called {
            let holds = self.of[&node].holds;
            if holds {
                self.join(g, node);
            }
        }
    }

    /// The calls of which it has to be asked what they give.
    fn settle_calls(&mut self) {
        for (g, name) in std::mem::take(&mut self.called_on) {
            for i in self.extensions.get(name).into_iter().flatten() {
                let f = &mut self.functions[*i as usize];
                f.callers.push(g);
                self.ways.push((g, f.io, Way::Runs(*i)));
            }
            let far = Far {
                name,
                member: None,
                is: Is::Extends,
            };
            self.far.push((g, far));
        }
        for (g, c) in std::mem::take(&mut self.calls) {
            let of = c.of.map(|i| self.uses[i]);
            let node = of.map(|u| self.meant(&u));
            let known = node.and_then(|n| self.of.get(&n));
            let is_far = known.is_some_and(|n| !n.declared);
            // One of the file is followed.
            let here = known.is_some_and(|n| !n.functions.is_empty() || n.class.is_some());
            if here {
                continue;
            }
            let made = |handle| Made {
                at: c.at,
                far: of.filter(|_| is_far).map(|u| Far {
                    name: u.name,
                    member: u.member,
                    is: if u.own { Is::Method } else { Is::Called },
                }),
                handle,
            };
            if let Some(to) = c.to.filter(|_| is_far && !c.made) {
                self.made.push((to, made(false)));
            }
            if c.handle {
                self.made.push((g, made(true)));
            }
        }
    }

    /// Puts all that was noted to its group.
    fn divide(&mut self) {
        let mut place: HashMap<u32, u32> = HashMap::new();
        let mut of = Vec::with_capacity(self.group.len());
        for n in 0..self.group.len() as u32 {
            let first = self.first(n);
            let next = place.len() as u32;
            of.push(*place.entry(first).or_insert(next));
        }
        self.group = of;
        let group = &self.group;
        let at = |n: u32| group[n as usize];
        let mut all: Vec<Whole<'s>> = Vec::new();
        all.resize_with(place.len(), Whole::default);
        let mut put = |n: u32, f: &mut dyn FnMut(&mut Whole<'s>)| f(&mut all[at(n) as usize]);
        self.odd.iter().for_each(|n| put(*n, &mut |w| w.odd = true));
        for (n, v) in &self.values {
            put(*n, &mut |w| w.values.push(*v));
        }
        for (n, m) in &self.made {
            put(*n, &mut |w| w.made.push(*m));
        }
        for (a, b, way) in &self.ways {
            let to = at(*b);
            put(*a, &mut |w| w.ways.push((to, *way)));
        }
        for (n, f) in &self.far {
            put(*n, &mut |w| w.far.push(*f));
        }
        for (i, f) in self.functions.iter_mut().enumerate() {
            f.callers.iter_mut().for_each(|c| *c = at(*c));
            f.callers.sort_unstable();
            f.callers.dedup();
            put(f.io, &mut |w| w.runs.push(i as u32));
            f.io = at(f.io);
        }
        for (n, of) in self.of.iter().filter(|(_, of)| of.declared) {
            let named = of.class.is_some() || !of.functions.is_empty() && !of.other;
            put(*n, &mut |w| {
                if !named && !of.field {
                    let h = w.hull.get_or_insert(of.scope);
                    *h = (h.0.min(of.scope.0), h.1.max(of.scope.1));
                }
            });
        }
        for ((name, scope), n) in &self.names {
            if *scope == FILE && self.of[n].declared {
                put(*n, &mut |w| w.outer.push(name));
            }
        }
        for (name, n) in &self.exports {
            put(*n, &mut |w| w.outer.push(name));
        }
        for (n, _) in &self.filled {
            put(*n, &mut |w| w.filled = true);
        }
        for w in &mut all {
            let mut known = HashSet::new();
            w.ways.retain(|x| known.insert(*x));
            let mut known = HashSet::new();
            w.far.retain(|x| known.insert(*x));
            let mut known = HashSet::new();
            w.values.retain(|x| known.insert(*x));
        }
        self.wholes = all;
        for (n, of) in &self.of {
            if let Some(class) = &of.class {
                let all = self.makers.entry(self.group[*n as usize]).or_default();
                all.extend(&class.makers);
            }
        }
        let names = self.names.iter().map(|((name, _), n)| (name, n));
        for (name, n) in self.exports.iter().chain(names) {
            let Some(of) = self.of.get(n) else { continue };
            let makers = of.class.iter().flat_map(|c| &c.makers);
            for f in of.functions.iter().chain(makers) {
                self.functions[*f as usize].name = Some(name);
            }
        }
        (self.odd, self.values, self.made) = Default::default();
        (self.ways, self.far) = Default::default();
    }
}

/// The type that a function of Kotlin's extends: `fun Till.arm()`.
fn receiver_of_kotlin(n: Node<'_>) -> Option<Node<'_>> {
    let name = n.child_by_field_name("name")?;
    let mut all = named(n).into_iter();
    all.find(|c| c.kind() == "user_type" && c.end_byte() <= name.start_byte())
}

/// Where the last thing in a lambda ends.
fn last_end(n: Node<'_>) -> usize {
    named(n).last().map_or(0, |c| c.end_byte())
}

fn rev<T>(mut all: Vec<T>) -> Vec<T> {
    all.reverse();
    all
}
