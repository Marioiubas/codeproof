//! Java tests of nothing but their own Mockito mocks (CP013).
//!
//! A test is judged only when all that it calls is on a list: it makes mocks,
//! tells them what to give, calls them, builds what the language has, and
//! asserts. In such a test none of the project's code runs, so what it asserts
//! is what it told a mock. Any other call (of the code, of a helper, of a spy,
//! an answer that is computed, a mock that is handed on) ends the reading, and
//! nothing is said.
//!
//! Where the reading comes to the end, but something of the project may still
//! have run (an object that the test made, a method nobody stubbed, which may
//! be final), the report says that it cannot be told.

use super::*;
use crate::analyzer::decl::jvm_annotations;
use crate::analyzer::inert::{named, short};
use std::collections::{HashMap, HashSet};

/// Whose static methods and constructors are not the project's.
#[rustfmt::skip]
const LIBRARY: &[&str] = &[
    "ArrayList", "Arrays", "AtomicInteger", "AtomicLong", "BigDecimal", "BigInteger",
    "Boolean", "Collections", "CompletableFuture", "Date", "Double", "Duration", "Flux",
    "HashMap", "HashSet", "Instant", "Integer", "LinkedList", "List", "LocalDate",
    "LocalDateTime", "Long", "Map", "Math", "Mono", "Object", "Objects", "Optional",
    "OptionalInt", "Set", "Stream", "String", "TimeUnit", "UUID",
];

/// Its exceptions that need no import. Any other is the project's.
#[rustfmt::skip]
const THROWN: &[&str] = &[
    "ArithmeticException", "Error", "Exception", "IllegalArgumentException",
    "IllegalStateException", "IndexOutOfBoundsException", "NullPointerException",
    "NumberFormatException", "RuntimeException", "UnsupportedOperationException",
];

/// What is asked of a value of the language.
#[rustfmt::skip]
const OF_VALUES: &[&str] = &[
    "block", "contains", "containsKey", "doubleValue", "equals", "get", "getCause",
    "getMessage", "intValue", "isEmpty", "isPresent", "join", "length", "longValue",
    "orElse", "orElseThrow", "size", "toString",
];

/// Matchers of arguments and values, and how often something is expected.
#[rustfmt::skip]
const MATCHERS: &[&str] = &[
    "atLeast", "atLeastOnce", "atMost", "closeTo", "contains", "endsWith", "eq", "equalTo",
    "hasItem", "hasItems", "hasSize", "instanceOf", "is", "isA", "isNull", "never", "not",
    "notNull", "notNullValue", "nullValue", "only", "same", "startsWith", "times",
];

/// How far a class is looked for around a test, and links in a chain.
const NEAR: usize = 8;

type Member<'s> = (&'s str, &'s str);

/// What is known of a class: its mocks, and what its set-up does.
#[derive(Default)]
struct Class<'s> {
    mocks: HashSet<&'s str>,
    stubs: HashSet<Member<'s>>,
    statics: bool,
    /// Its set-up runs something else, or may: it extends another class.
    open: bool,
}

/// The classes of a file, by their node, each read once.
pub(super) struct Classes<'s> {
    read: HashMap<usize, Class<'s>>,
    imports: Imports<'s>,
}

/// What a file imports by name, and whether from a library.
struct Imports<'s>(HashMap<&'s str, bool>);

impl<'s> Imports<'s> {
    fn new(root: Node<'_>, source: &'s str) -> Self {
        let all = named(root).into_iter();
        let all = all.filter(|n| n.kind() == "import_declaration");
        Self(
            all.filter_map(|n| {
                let path = text(n, source).strip_prefix("import")?;
                let path = path.trim().trim_end_matches(';').trim();
                let library = ["java.", "javax.", "jakarta.", "reactor."];
                let library = library.iter().any(|l| path.starts_with(l));
                Some((path.rsplit('.').next()?, library))
            })
            .collect(),
        )
    }

    /// Whether the class `name` is not the project's.
    fn is_library(&self, name: &str) -> bool {
        let listed = LIBRARY.contains(&name) || THROWN.contains(&name);
        let imported = self.0.get(name).copied();
        imported.map_or(listed, |library| {
            library && (listed || name.ends_with("Exception"))
        })
    }
}

fn text<'s>(n: Node<'_>, source: &'s str) -> &'s str {
    short(n, source).unwrap_or("")
}

fn args(call: Node<'_>) -> Vec<Node<'_>> {
    let all = call.child_by_field_name("arguments").map(named);
    all.unwrap_or_default()
}

/// `mock(Repo.class)`, `Mockito.mock(Repo.class, "repo")`; not one with
/// answers of its own.
fn makes_mock(n: Node<'_>, source: &str) -> bool {
    n.kind() == "method_invocation"
        && matches!(
            text(n, source).split('(').next(),
            Some("mock" | "Mockito.mock" | "mockStatic" | "Mockito.mockStatic")
        )
        && args(n).len() <= 2
        && (args(n).iter()).all(|a| matches!(a.kind(), "class_literal" | "string_literal"))
}

/// What a body does, as far as it is on the list.
struct Reading<'a, 't, 's> {
    source: &'s str,
    helpers: &'a helpers::FileHelpers,
    imports: &'a Imports<'s>,
    /// Those of the classes around, which every test of them shares.
    outer: Vec<&'a HashSet<&'s str>>,
    /// What the body makes a mock, and what it makes none.
    own: HashMap<&'s str, bool>,
    stubs: HashSet<Member<'s>>,
    /// A static method was stubbed: of which class is not looked at.
    statics: bool,
    /// Everything is on the list.
    closed: bool,
    /// None of the project's own objects is made or used.
    plain: bool,
    /// Calls of a mock: which, where, and whether its value is dropped.
    calls: Vec<(Member<'s>, usize, bool)>,
    /// What is verified, where, and whether one call is what it asks for.
    verified: Vec<(Member<'s>, Node<'t>, bool)>,
    asserted: Vec<Node<'t>>,
    /// The variables, with where their values are written.
    locals: Vec<(&'s str, std::ops::Range<usize>)>,
    uses: Vec<(&'s str, usize)>,
    /// What was judged with a node further out.
    done: HashSet<usize>,
    /// Up to where a function is run by an assertion.
    runs: usize,
}

impl<'a, 't, 's> Reading<'a, 't, 's> {
    fn new(
        source: &'s str,
        helpers: &'a helpers::FileHelpers,
        imports: &'a Imports<'s>,
        outer: Vec<&'a HashSet<&'s str>>,
    ) -> Self {
        Self {
            source,
            helpers,
            imports,
            outer,
            own: HashMap::new(),
            stubs: HashSet::new(),
            statics: false,
            closed: true,
            plain: true,
            calls: Vec::new(),
            verified: Vec::new(),
            asserted: Vec::new(),
            locals: Vec::new(),
            uses: Vec::new(),
            done: HashSet::new(),
            runs: 0,
        }
    }

    fn body(mut self, body: Node<'t>) -> Self {
        crate::walk::preorder(body, |n, _| {
            self.closed = self.closed && (self.done.contains(&n.id()) || self.node(n));
            match self.closed {
                true => Visit::Descend,
                false => Visit::Stop,
            }
        });
        self
    }

    /// The mock that `n` names: `repo`, `this.repo`.
    fn mock(&self, n: Node<'_>) -> Option<&'s str> {
        let name = text(n, self.source);
        let name = name.strip_prefix("this.").unwrap_or(name);
        let own = self.own.get_key_value(name).map(|(m, is)| (*m, *is));
        let outer = || Some((*self.outer.iter().find_map(|all| all.get(name))?, true));
        own.or_else(outer).filter(|(_, is)| *is).map(|(m, _)| m)
    }

    fn take(&mut self, n: Node<'_>) {
        self.done.insert(n.id());
        self.done.extend(named(n).iter().map(Node::id));
    }

    /// Whether `n` is on the list.
    fn node(&mut self, n: Node<'t>) -> bool {
        match n.kind() {
            "variable_declarator" | "assignment_expression" => {
                let name =
                    (n.child_by_field_name("name")).or_else(|| n.child_by_field_name("left"));
                let value = n.child_by_field_name("value");
                let value = value.or_else(|| n.child_by_field_name("right"));
                let Some(name) = name else { return false };
                self.take(name);
                let whole = text(name, self.source);
                let name = whole.strip_prefix("this.").unwrap_or(whole);
                let Some(value) = value else { return true };
                if makes_mock(value, self.source) {
                    self.is_mock(name, value);
                } else {
                    self.own.insert(name, false);
                    self.locals.push((name, value.byte_range()));
                }
                true
            }
            // `try (MockedStatic<Tax> tax = mockStatic(Tax.class)) { … }`
            "resource" => {
                let (name, value) = (
                    n.child_by_field_name("name"),
                    n.child_by_field_name("value"),
                );
                let (Some(name), Some(value)) = (name, value) else {
                    return false;
                };
                self.take(name);
                self.is_mock(text(name, self.source), value);
                makes_mock(value, self.source)
            }
            "expression_statement" => {
                if let Some(c) = n.named_child(0)
                    && self.is_call(c)
                {
                    self.done.insert(c.id());
                }
                true
            }
            "method_invocation" => self.call(n),
            "object_creation_expression" => {
                let of = n
                    .child_by_field_name("type")
                    .map_or("", |t| text(t, self.source));
                let of = of.split('<').next().unwrap_or(of);
                self.plain &= self.imports.is_library(of);
                !named(n).iter().any(|c| c.kind() == "class_body")
            }
            "lambda_expression" => n.start_byte() < self.runs,
            "method_reference" => {
                self.plain = false;
                n.start_byte() < self.runs
            }
            "assert_statement" => {
                self.asserted.push(n);
                true
            }
            "field_access" => {
                if let Some(f) = n.child_by_field_name("field") {
                    self.done.insert(f.id());
                }
                self.mock(n).is_none()
            }
            "identifier" => {
                let name = text(n, self.source);
                self.uses.push((name, n.start_byte()));
                // A mock that is handed on, or a field that is not known.
                let known = name.starts_with(char::is_uppercase)
                    || self.locals.iter().rev().take(64).any(|(l, _)| *l == name);
                self.plain &= known;
                self.mock(n).is_none() && (known || n.start_byte() >= self.runs)
            }
            "class_declaration" | "super" | "marker_annotation" | "annotation" => false,
            _ => true,
        }
    }

    fn is_mock(&mut self, name: &'s str, made: Node<'t>) {
        self.take(made);
        self.own.insert(name, true);
        if text(made, self.source).contains("mockStatic(") {
            let of = args(made).first().map_or("", |a| text(*a, self.source));
            self.own
                .extend(of.strip_suffix(".class").map(|m| (m, true)));
        }
    }

    /// Notes a call of a mock's method, whose value is dropped.
    fn is_call(&mut self, n: Node<'t>) -> bool {
        let of = n
            .child_by_field_name("object")
            .filter(|_| n.kind() == "method_invocation");
        let Some((of, mock)) = of.and_then(|of| Some((of, self.mock(of)?))) else {
            return false;
        };
        self.take(of);
        self.called(mock, n, true);
        true
    }

    fn name(&mut self, call: Node<'_>) -> &'s str {
        let name = call.child_by_field_name("name");
        self.done.extend(name.map(|n| n.id()));
        name.map_or("", |n| text(n, self.source))
    }

    fn called(&mut self, mock: &'s str, call: Node<'t>, dropped: bool) {
        let member = (mock, self.name(call));
        self.calls.push((member, call.start_byte(), dropped));
    }

    /// A call, with all those of the chain it ends.
    fn call(&mut self, n: Node<'t>) -> bool {
        let mut links = vec![n];
        let mut on = n.child_by_field_name("object");
        while let Some(o) = on.filter(|o| o.kind() == "method_invocation") {
            links.push(o);
            on = o.child_by_field_name("object");
        }
        self.done.extend(links.iter().map(Node::id));
        let mut names: Vec<&str> = Vec::new();
        for link in links.iter().rev() {
            names.push(self.name(*link));
        }
        links.reverse();
        if names.first() == Some(&"lenient") && names.len() > 1 {
            names.remove(0);
            links.remove(0);
        }
        let first = args(links[0]);
        let receiver = on.map_or("", |o| text(o, self.source));
        let mocks_of = matches!(receiver, "" | "Mockito" | "BDDMockito");
        if let Some(o) = on {
            if let Some(mock) = self.mock(o) {
                self.take(o);
                // `tax.when(Tax::rate).thenReturn(5)`
                if names[0] == "when" && first.first().is_some_and(|a| a.kind() != "identifier") {
                    self.runs = self.runs.max(links[0].end_byte());
                    // `tax.when(Tax::rate)`
                    if first[0].kind() == "method_reference" {
                        self.take(first[0]);
                    }
                    self.stubs.insert((mock, "*"));
                    self.statics = true;
                    return names.len() > 1 && names[1..].iter().all(|n| *n == "thenReturn");
                }
                self.calls
                    .push(((mock, names[0]), links[0].start_byte(), false));
                return names[1..].iter().all(|n| OF_VALUES.contains(n));
            }
            if o.kind() == "identifier" {
                self.done.insert(o.id());
                self.uses.push((receiver, o.start_byte()));
            }
        }
        // The mock that is given to `when(…)`, `verify(…)`.
        let given = first.first().and_then(|a| Some((*a, self.mock(*a)?)));
        match names[0] {
            "when" | "given" if mocks_of => {
                let told = |n: &&str| {
                    matches!(*n, "thenReturn" | "thenThrow" | "willReturn" | "willThrow")
                };
                let Some(call) = first.first().filter(|a| a.kind() == "method_invocation") else {
                    return false;
                };
                let of = call.child_by_field_name("object");
                let Some((of, mock)) = of.and_then(|o| Some((o, self.mock(o)?))) else {
                    return false;
                };
                self.take(of);
                self.done.insert(call.id());
                let member = (mock, self.name(*call));
                self.stubs.insert(member);
                names.len() > 1 && names[1..].iter().all(told)
            }
            "doReturn" | "doThrow" | "doNothing" | "willReturn" | "willThrow" | "willDoNothing"
                if mocks_of && names.len() == 3 && matches!(names[1], "when" | "given") =>
            {
                let of = args(links[1]).first().copied();
                let Some((of, mock)) = of.and_then(|o| Some((o, self.mock(o)?))) else {
                    return false;
                };
                self.take(of);
                self.stubs.insert((mock, names[2]))
            }
            "verify" if mocks_of && names.len() == 2 => {
                let Some((of, mock)) = given else {
                    return false;
                };
                self.take(of);
                let mode = first.get(1).map_or("", |m| text(*m, self.source));
                let once = matches!(mode, "" | "times(1)" | "atLeastOnce()");
                self.verified.push(((mock, names[1]), n, once));
                true
            }
            // BDDMockito's `then(repo).should().find(1)`.
            "then" if mocks_of && names.len() == 3 && names[1] == "should" => {
                let Some((of, mock)) = given else {
                    return false;
                };
                self.take(of);
                let once = args(links[1]).is_empty();
                self.verified.push(((mock, names[2]), n, once));
                true
            }
            "verifyNoMoreInteractions" | "verifyNoInteractions" if mocks_of => {
                first.iter().for_each(|a| self.take(*a));
                first.iter().all(|a| self.mock(*a).is_some())
            }
            "openMocks" | "initMocks" => receiver == "MockitoAnnotations",
            name if name.starts_with("assert")
                && java::is_java_library_assertion(n, self.source) =>
            {
                self.runs = self.runs.max(n.end_byte());
                self.asserted.push(n);
                // The project's own `assertPaid(order)` may do anything.
                self.helpers.verdict(links[0]).is_none()
                    && !self.helpers.may_be_own(name)
                    && matches!(
                        receiver,
                        "" | "Assert" | "Assertions" | "MatcherAssert" | "Truth" | "BDDAssertions"
                    )
            }
            name if (MATCHERS.contains(&name) || name.starts_with("any"))
                && matches!(
                    receiver,
                    "" | "Mockito" | "ArgumentMatchers" | "Matchers" | "CoreMatchers"
                ) =>
            {
                self.helpers.verdict(links[0]).is_none()
            }
            _ if LIBRARY.contains(&receiver) => {
                self.plain &= self.imports.is_library(receiver);
                true
            }
            // Of a value: `found.get()`.
            _ => {
                on.is_some_and(|o| o.kind() == "string_literal")
                    || (self.locals.iter().rev().take(64)).any(|(l, _)| *l == receiver)
                        && names.iter().all(|n| OF_VALUES.contains(n))
            }
        }
    }
}

/// What a test says of its mocks.
pub(super) enum Of<'t> {
    /// Nothing but them: where, and whether it only asks how they were called.
    Only(Node<'t>, bool),
    /// It cannot be told.
    Unclear,
}

impl<'s> Classes<'s> {
    pub(super) fn new(root: Node<'_>, source: &'s str) -> Self {
        Self {
            read: HashMap::new(),
            imports: Imports::new(root, source),
        }
    }

    /// Reads the fields and the set-up of a class.
    fn read(
        class: Node<'_>,
        source: &'s str,
        helpers: &helpers::FileHelpers,
        imports: &Imports<'s>,
    ) -> Class<'s> {
        let mut of = Class {
            open: class.child_by_field_name("superclass").is_some(),
            ..Class::default()
        };
        let members = class
            .child_by_field_name("body")
            .map(named)
            .unwrap_or_default();
        for f in members.iter().filter(|m| m.kind() == "field_declaration") {
            let marks = jvm_annotations(*f, source);
            let marked = marks.iter().any(|a| {
                let name = a.trim_start_matches('@').split('(').next().unwrap_or("");
                matches!(name.trim(), "Mock" | "MockBean" | "MockitoBean")
                    && !["CALLS_REAL", "RETURNS_", "answer"]
                        .iter()
                        .any(|w| a.contains(w))
            });
            for d in named(*f)
                .into_iter()
                .filter(|d| d.kind() == "variable_declarator")
            {
                let made = d.child_by_field_name("value");
                if marked || made.is_some_and(|v| makes_mock(v, source)) {
                    of.mocks
                        .extend(d.child_by_field_name("name").map(|n| text(n, source)));
                }
            }
        }
        for m in members.iter().filter(|m| m.kind() == "method_declaration") {
            let sets_up = jvm_annotations(*m, source)
                .iter()
                .any(|a| a.starts_with("@Before"))
                || m.child_by_field_name("name")
                    .is_some_and(|n| text(n, source) == "setUp");
            if let Some(body) = m.child_by_field_name("body").filter(|_| sets_up) {
                let r = Reading::new(source, helpers, imports, vec![&of.mocks]).body(body);
                of.open |= !(r.closed && r.plain && r.calls.is_empty());
                let (own, stubs, statics) = (r.own, r.stubs, r.statics);
                for (name, is) in own {
                    match is {
                        true => of.mocks.insert(name),
                        false => of.mocks.remove(name),
                    };
                }
                of.stubs.extend(stubs);
                of.statics |= statics;
            }
        }
        of
    }

    /// What the test `method`, in the class `around` it, says of its mocks.
    pub(super) fn judge<'t>(
        &mut self,
        method: Node<'t>,
        body: Node<'t>,
        around: &[Node<'t>],
        source: &'s str,
        helpers: &helpers::FileHelpers,
    ) -> Option<Of<'t>> {
        let near = around.iter().rev().take(NEAR);
        for class in near.clone() {
            (self.read.entry(class.id()))
                .or_insert_with(|| Self::read(*class, source, helpers, &self.imports));
        }
        let classes: Vec<_> = near.filter_map(|c| self.read.get(&c.id())).collect();
        let open = classes.iter().any(|c| c.open);
        let mocks = classes.iter().map(|c| &c.mocks).collect();
        let mut r = Reading::new(source, helpers, &self.imports, mocks);
        // The rows of a table are written out.
        let given = method.child_by_field_name("parameters").map(named);
        for p in given.unwrap_or_default() {
            let name = p.child_by_field_name("name").map(|n| text(n, source));
            match jvm_annotations(p, source)
                .iter()
                .any(|a| a.trim() == "@Mock")
            {
                true => r.own.extend(name.map(|n| (n, true))),
                false => r.locals.extend(name.map(|n| (n, 0..0))),
            }
        }
        let r = r.body(body);
        if !r.closed {
            return None;
        }
        // The variables that hold what a mock gave.
        let mut held: HashSet<&str> = HashSet::new();
        let has = |held: &HashSet<&str>, at: std::ops::Range<usize>| {
            let within = |all: &[(&'s str, usize)]| {
                let first = all.partition_point(|(_, p)| *p < at.start);
                let mut inside = all[first..].iter().take_while(|(_, p)| *p < at.end);
                inside.any(|(name, _)| held.contains(name))
            };
            let first = r.calls.partition_point(|(_, p, _)| *p < at.start);
            r.calls.get(first).is_some_and(|(_, p, _)| *p < at.end) || within(&r.uses)
        };
        for (name, at) in &r.locals {
            if has(&held, at.clone()) {
                held.insert(name);
            }
        }
        let of_mock = |n: &&Node<'t>| has(&held, n.byte_range());
        let value = r.asserted.iter().find(of_mock).copied();
        let told = |all: &HashSet<Member<'s>>, statics: bool, m: &Member<'s>| {
            let of_class = statics && m.0.starts_with(char::is_uppercase);
            of_class || all.contains(m) || all.contains(&(m.0, "*"))
        };
        let told_before = |m: &Member<'s>| classes.iter().any(|c| told(&c.stubs, c.statics, m));
        let mut known = r.plain;
        if value.is_some() {
            let asked = r.calls.iter().filter(|(_, _, dropped)| !dropped);
            let in_test = asked.clone().all(|(m, ..)| told(&r.stubs, r.statics, m));
            if !in_test && open {
                return None;
            }
            known &= in_test
                || asked
                    .clone()
                    .all(|(m, ..)| told(&r.stubs, r.statics, m) || told_before(m));
        }
        for (member, _, once) in &r.verified {
            // The test's own call is enough for it.
            let own = *once && r.calls.iter().any(|(m, ..)| m == member);
            if !own && open {
                return None;
            }
            known &= own;
        }
        let first = value.or_else(|| r.verified.first().map(|(_, n, _)| *n))?;
        Some(match known {
            true => Of::Only(first, value.is_none()),
            false => Of::Unclear,
        })
    }
}
