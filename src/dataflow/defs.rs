//! What one file defines and what it calls, by scope, so that a call can be
//! judged by the definition it names ([`super::nearest`]) and not by any
//! function of the package that shares its name.
//!
//! A file is a tree of scopes: the file, its types (classes, objects, Rust
//! modules, RSpec groups), its functions and Kotlin's lambdas. Each holds the
//! functions it declares, what a function does being worked out by the
//! language's own reader ([`Judged`]), and the variables whose type is shown.

use super::assertion::Family;
use super::helpers::{as_written, receiver_as_written};
use super::owners::{LONGEST, links};
use super::*;
use crate::language::{Builds, Has};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Any number of arguments, or a number that was not counted.
pub(crate) const ANY: u8 = u8::MAX;

/// What the reader of a language found in the body of a function.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Judged {
    /// It asserts by its own code.
    pub asserts: bool,
    /// What it calls that is an assertion going by its name: one unless the
    /// function it names is known, and cannot fail.
    pub named: BTreeSet<String>,
    /// How it can fail a test ([`super::helpers::FileHelpers::fails_by`]), as
    /// written; `None` where a language does not credit names.
    pub ways: Option<BTreeSet<String>>,
    /// What it calls, as written, and with how many arguments.
    pub calls: BTreeSet<(String, u8)>,
    /// Python: it catches what a function it wraps raises, and goes on.
    pub swallows: bool,
    /// Rust: it gives back a `Result` or an `Option`, by which the caller
    /// may fail (`check(a, b).unwrap()`).
    pub leaves: bool,
    /// Go: it asserts if its type has one of these methods of a testify suite
    /// (`.Equal` for `s.Equal(3, n)`), or if one of these fields of it holds
    /// an assertion object of testify's (`req` for `s.req.Equal(3, n)`).
    pub suite: BTreeSet<String>,
    /// Go: the functions it names without calling them, what it gives them
    /// to, and at which place there.
    pub gives: BTreeSet<Given>,
    /// Go: the places of its parameters whose type may have no more than
    /// `Errorf`, as that of a logger has: what fails through one is a check
    /// when a test's handle is given there. And whether it asserts by one.
    pub small: BTreeSet<u8>,
    pub by_small: bool,
    /// Go: what it gives a test's handle to, and at which place; or one of
    /// its own `small` parameters, and that one's place.
    pub passes: BTreeSet<(String, u8, Option<u8>)>,
    /// Python: all it asserts is that it was given arguments (`assert found`,
    /// of `*found`). That is about the call as it is written, except where
    /// they are spread from something else: `has_rows(*load())`.
    pub counts: bool,
    /// Python: what it calls with arguments spread like that.
    pub spreads: BTreeSet<String>,
    /// Go, Rust: what it does before it gives back a closure
    /// ([`super::given_back`]), which is all that a call runs whose value is
    /// dropped.
    pub first: Option<Box<Judged>>,
    /// Go, Rust: the calls whose value it gives back, as written.
    pub returns: BTreeSet<String>,
    /// Python: it is a test by itself, and has these parameters.
    pub test: Option<String>,
    /// Rust: a macro that expands to nothing it is given.
    pub drops: bool,
    /// Rust: what each arm of a macro does, where it has several.
    pub arms: Vec<Judged>,
    /// Rust: an arm that hands all it takes on to its macro.
    pub again: bool,
}

/// Go: the type of testify's assertion objects.
pub(crate) const ASSERTER: &str = "testify.Assertions";

/// `s.check` in `s.each(3, s.check)`: the function, `s.each`, and 1. Without
/// a callee for what is given to no call.
pub(crate) type Given = (String, String, u8);

impl Judged {
    /// For the languages where a name earns nothing: what is not known to
    /// assert has no `ways` to look into.
    pub(crate) fn plain(asserts: bool, sites: BTreeSet<String>) -> Self {
        Self {
            asserts,
            calls: sites.into_iter().map(|s| (s, ANY)).collect(),
            ..Self::default()
        }
    }

    /// Go: whether it asserts, or may by what it calls, when it is given a
    /// test's handle at a place for which `given` holds.
    pub(crate) fn checks_if_given(&self, given: &dyn Fn(u8) -> bool) -> bool {
        let through = || self.passes.iter().any(|(_, _, own)| own.is_some());
        self.small.iter().any(|p| given(*p)) && (self.by_small || through())
    }
}

/// The verdict on the definition a call names.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Verdict {
    /// Calling it checks something.
    pub asserts: bool,
    /// Something in it can fail a test: not for an `assertPaid` left empty.
    pub fails: bool,
    /// Python: it is a test by itself (see [`super::py_base_tests`]), and has
    /// these parameters.
    pub test: Option<String>,
    /// Rust: it goes by its name alone. It is, or may be, the project's, and
    /// what it does is not known.
    #[serde(default)]
    pub guess: bool,
    /// Rust: a macro that leaves out all it is given, assertions too.
    #[serde(default)]
    pub drops: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Kind {
    #[default]
    File,
    /// A class, an object, a trait, an RSpec group: its functions are
    /// members.
    Type,
    /// An inline Rust module: a scope that does not see the one around it.
    Module,
    Function,
    /// A lambda of Kotlin's, which may have a receiver.
    Lambda,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Scope {
    pub kind: Kind,
    /// The name of a type or a module.
    pub name: String,
    pub parent: u32,
    /// What a type extends, or a module opens; for a lambda, the callee it is
    /// given to and that call's first argument.
    pub bases: Vec<String>,
    pub names: BTreeMap<String, Vec<u32>>,
    /// Variables, and what shows their type: see [`shown`].
    pub vars: BTreeMap<String, String>,
    pub types: BTreeMap<String, Vec<u32>>,
    /// A type that is not all in what is written of it: it is defined under a
    /// condition, or something else has a hand in it (a decorator, a
    /// metaclass, a spread, `prepend`, `include_context`).
    pub unclear: bool,
    /// A base that is no name: `mix(Base)`.
    pub cut: bool,
    /// Attributes given to an object of the type by its own code (`self.check
    /// = …`): they come before the functions of that name.
    pub rebound: BTreeSet<String>,
    /// It has a say in what extends it, or in what making one gives: a
    /// metaclass, `__init_subclass__`, `included do`, a constructor that
    /// returns something else.
    pub hooked: bool,
    /// Go: it embeds testify's suite.
    pub suite: bool,
    /// Rust: which builds have what is written in it, and whether it has a
    /// condition of its own other than `test`.
    #[serde(default)]
    pub builds: Builds,
    #[serde(default)]
    pub under: bool,
}

/// A parameter that nothing is known of. Before a type, one of Python's that
/// says that type and is given by a fixture.
pub(crate) const PARAM: &str = "@";
/// Before the name of an object that is written out: `#page` for `const page =
/// { … }`. No other value can be meant.
pub(crate) const OBJECT: char = '#';
/// The name of the object that a JavaScript file gives out: `module.exports = {`.
pub(crate) const EXPORTS: &str = "#exports";
/// Before a type: a variable that is declared as one, and given a value later.
const LATER: char = '=';

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Def {
    /// The scope its body is in: for an alias, the one it is written in.
    pub scope: u32,
    /// The least and the most arguments it takes.
    pub takes: (u8, u8),
    pub judged: Option<Judged>,
    /// What shows the type of what it returns.
    pub returns: String,
    /// The same by its `return` statements, where it also says a type.
    pub gives_back: String,
    /// It is another name for this function: `same = check`.
    pub of: String,
    /// Python: its decorators.
    pub decorators: Vec<String>,
    /// Python: a generator, whose body runs only when it is asked for a value.
    /// JavaScript: it awaits an `expect`, which runs after what does not await
    /// the function.
    pub lazy: bool,
    /// Python: a pytest fixture.
    pub fixture: bool,
    /// Defined under a condition: `if`, `try`, `#if`, `#[cfg]`, a build tag.
    pub unsure: bool,
    /// It has a decorator, an annotation or an attribute that may make
    /// another function of it ([`leaves_as_is`]).
    pub opaque: bool,
    /// The functions it hands to something else: `d.addCallback(check)`.
    pub hands: BTreeSet<String>,
    /// An extension function: the type it is called on a value of.
    pub extends: Option<String>,
    /// Kotlin: the receiver of the function it takes, `Robot` in `f:
    /// Robot.() -> Unit`.
    pub gives: String,
    /// Go: which of its parameters it calls, or has a subtest call.
    pub runs: BTreeSet<u8>,
    /// Rust: only a test build has it, by a `#[cfg(test)]` on it or on what
    /// holds it. Whatever its file is, it is no code under test.
    pub for_tests: bool,
    /// Rust: which builds have it, by the `#[cfg]` on it and on what holds it,
    /// and whether it, or its `impl`, has one other than `test`. Python: what
    /// is written for a type checker is in none.
    #[serde(default)]
    pub builds: Builds,
    #[serde(default)]
    pub under: bool,
    /// Where the whole of it is written; `(0, 0)` for one without a body and
    /// for an alias.
    pub span: (u32, u32),
    /// The line it starts on.
    pub line: u32,
    /// It says that it does not check: it skips the test, raises or fails.
    pub stops: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Call {
    pub span: (u32, u32),
    pub callee: String,
    pub args: u8,
    pub scope: u32,
    /// A statement of its own: what it returns is dropped. Go, Rust: also for
    /// `_ = check(6)`, and in a variable that nothing uses.
    pub alone: bool,
    /// Python: what a `with` enters.
    pub entered: bool,
    /// Python: see [`spreads`].
    pub spreads: bool,
    /// The functions it is given; [`LAMBDA`] for one written there.
    pub hands: Vec<String>,
    /// Go: at which places it is given the test's handle.
    pub handles: Vec<u8>,
}

/// Whether a Python call is given as many arguments as something holds that is
/// not written there: `two(*rows())`, `complete(**fields)`.
pub(crate) fn spreads(call: Node<'_>) -> bool {
    let mut next: Vec<Node<'_>> = call.child_by_field_name("arguments").into_iter().collect();
    while let Some(n) = next.pop() {
        let mut w = n.walk();
        for c in n.named_children(&mut w) {
            if !matches!(c.kind(), "list_splat" | "dictionary_splat") {
                continue;
            }
            match c.named_child(0) {
                // `*[a, *b]`
                Some(v) if matches!(v.kind(), "list" | "tuple" | "set" | "dictionary") => {
                    next.push(v);
                }
                _ => return true,
            }
        }
    }
    false
}

/// The fixtures of a Playwright `test`.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Fixtures {
    /// The `test` it extends.
    pub base: String,
    /// By name, the value and the scope it is written in; empty for one that
    /// is given in several places.
    pub given: BTreeMap<String, (u32, String)>,
}

/// Before the `test` whose fixture a callback's parameter is, and the
/// fixture: `~test:cartPage`.
pub(crate) const FIXTURE: char = '~';

/// Stands in [`Defs::listed`] for names that are worked out.
pub(crate) const UNREAD: &str = "*";

/// A function that is written where it is handed over.
pub(crate) const LAMBDA: &str = "=>";

/// What a file defines and calls.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Defs {
    pub(crate) family: Option<Family>,
    pub(crate) scopes: Vec<Scope>,
    pub(crate) defs: Vec<Def>,
    pub(crate) calls: Vec<Call>,
    /// Rust: the scope of the `use` on each line.
    pub(crate) uses: BTreeMap<usize, u32>,
    /// Go: functions that are named without calling them: where, in which
    /// scope, and what they are given to.
    pub(crate) values: Vec<((u32, u32), u32, Given)>,
    /// JavaScript: what the module exports, where that is not a function of
    /// the file under its own name.
    pub(crate) exports: BTreeMap<String, Vec<u32>>,
    /// Playwright: what each fixture of a `const test = base.extend({ … })`
    /// hands to `use`, by that name.
    pub(crate) fixtures: BTreeMap<String, Fixtures>,
    /// Cypress: the scope of the commands it adds.
    pub(crate) commands: Option<u32>,
    /// Python: the names in `__all__`, if there is one; [`UNREAD`] among them
    /// where not all of it is written out.
    pub(crate) listed: Option<BTreeSet<String>>,
    /// Go: the package clause.
    pub(crate) clause: String,
    /// What the file replaces somewhere else: attributes it assigns (`page
    /// .check = …`), names it gives to `setattr`, `patch` or `spyOn`, modules
    /// it mocks.
    pub(crate) patched: BTreeSet<String>,
    /// Types, objects and modules that it gives attributes of a name that is
    /// worked out: `Page.prototype[k] = …`, `setattr(Page, name, f)`.
    pub(crate) remade: BTreeSet<String>,
    /// Names of its own that it gives another value by an assignment, in any
    /// scope; `*` for one that is worked out.
    pub(crate) reassigned: BTreeSet<String>,
    /// Python: parameters of tests that come from a table, and fixtures under
    /// another name than their function's; `*` as above.
    pub(crate) fed: BTreeSet<String>,
    /// Names of types in what the parser did not understand: something there
    /// may extend them.
    pub(crate) unread: BTreeSet<String>,
    /// Scopes in which something is called that has no name: `fns[0](x)`.
    pub(crate) unnamed: Vec<u32>,
    /// Ruby: it includes a module in every example group.
    pub(crate) everywhere: bool,
    /// Go: it says under which condition it is built. [`Defs::on_some`] is for
    /// who does not know that it is.
    pub(crate) conditional: bool,
}

impl Defs {
    /// Rust: the names of which each function the file has is one for tests
    /// ([`Def::for_tests`]): a second one, that is not, may be meant.
    pub(crate) fn only_for_tests(&self) -> BTreeSet<&str> {
        // `use super::check;` in a module stands for another function.
        let is = |ids: &Vec<u32>| {
            let mut own = ids.iter().map(|d| &self.defs[*d as usize]);
            own.all(|d| d.for_tests || !d.of.is_empty())
        };
        let all = || self.scopes.iter().flat_map(|s| s.names.iter());
        let mut out: BTreeSet<&str> = all()
            .filter(|(_, ids)| is(ids))
            .map(|(n, _)| n.as_str())
            .collect();
        for (n, _) in all().filter(|(_, ids)| !is(ids)) {
            out.remove(n.as_str());
        }
        out
    }
}

/// The key of a function in a table of [`Judged`]: where its body starts, or
/// where it does itself when it need not have one (Ruby).
pub(crate) fn key(function: Node<'_>, body: Option<Node<'_>>) -> usize {
    body.unwrap_or(function).start_byte()
}

/// How a type is written down for [`super::nearest`]: `:Robot`; an
/// expression that makes one is kept as it is.
fn shown(ty: &str) -> String {
    let ty = ty.trim().trim_start_matches([':', '&', '*', '?']).trim();
    let ty = ty.strip_prefix("mut ").unwrap_or(ty);
    if ty.is_empty() {
        String::new()
    } else {
        format!(":{}", short(ty))
    }
}

/// A value and the type it is declared as: what it is made as says more.
fn declared(ty: String, value: String) -> String {
    if ty.is_empty() || makes(&value) {
        return value;
    }
    // What is handed the class makes of it what it likes: `mock(Page.class)`,
    // `mockk<Page>()`.
    let name = ty.trim_start_matches(':');
    let handed = value.contains(".class") || value.contains("::class");
    match handed || value.contains(&format!("<{name}>")) {
        true => format!("?{ty}"),
        false => ty,
    }
}

/// Whether a value is an object that is made there: `new Page(x)`, `Page(x)`.
fn makes(value: &str) -> bool {
    if value.starts_with(FIXTURE) {
        return true;
    }
    let made = value.strip_prefix("new").unwrap_or(value);
    made.starts_with(char::is_uppercase) && matches!(links(value)[..], [(_, true)])
}

/// What an object is made of, without what it is given.
fn made_of(value: &str) -> &str {
    value.split('(').next().unwrap_or(value)
}

/// Whether a Go node names a function, or may: `testA`, `s.testA`.
pub(crate) fn is_go_value(v: Node<'_>) -> bool {
    v.kind() == "identifier"
        // A method value.
        || (v.kind() == "selector_expression"
            && v.child_by_field_name("operand")
                .is_some_and(|o| o.kind() == "identifier"))
}

/// The last name in a path: `check` in `page.check`.
fn last_word(text: &str) -> &str {
    text.rsplit(['.', ':', '/']).next().unwrap_or(text)
}

fn js_function(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "arrow_function" | "function_expression" | "function" | "generator_function"
    )
}

fn short(text: &str) -> String {
    if text.len() > LONGEST {
        String::new()
    } else {
        as_written(text)
    }
}

/// The types a list of supertypes names, with their packages.
fn supertypes(text: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '<' | '(' | '{' => depth += 1,
            '>' | ')' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    plain
        .split(|c: char| c == ',' || c == ':' || c.is_whitespace())
        .filter(|n| {
            let last = n.rsplit('.').next().unwrap_or(n);
            last.starts_with(char::is_uppercase)
        })
        .map(str::to_string)
        .collect()
}

#[derive(Clone)]
struct At {
    scope: u32,
    /// Under an `if` or a `try`.
    unsure: bool,
    /// The decorators of a Python function.
    decorators: Option<Rc<[String]>>,
    /// The name the next function or object gets from what holds it.
    given: Option<Rc<str>>,
    /// The scope it is declared in, when that is not the one it is in.
    into: Option<u32>,
    /// It is exported under `given`, not declared.
    exported: bool,
    /// So it is, whatever name it has itself.
    unnamed: bool,
    /// Kotlin: the call the next lambda is given to.
    call: Option<Rc<[String]>>,
    alone: bool,
    entered: bool,
    /// Directly in a function: its body.
    body: bool,
    /// Kotlin: in a declaration that has been read.
    declared: bool,
    /// Rust: in what only a test build has, which builds have what this is in,
    /// and whether it is in an `impl` with a condition.
    for_tests: bool,
    builds: Builds,
    under: bool,
}

/// A parameter of a Go function: that one, if it has a name, and the places it
/// stands for (`fs ...func()`).
type GoParam = (Option<u32>, std::ops::Range<u8>);

/// A function that is given by its name: where, and the name.
type ByName = ((u32, u32), String);

struct Reader<'s> {
    d: Defs,
    source: &'s str,
    judged: BTreeMap<usize, Judged>,
    family: Family,
    /// Scopes of functions whose calls are to be read from the walk.
    derived: BTreeMap<u32, u32>,
    /// The definition whose body each scope is.
    body_of: BTreeMap<u32, u32>,
    /// Attributes and decorators written before what they are for: from, to,
    /// and the text.
    pending: Vec<(usize, usize, &'s str)>,
    /// Objects that something else adds to: `Object.assign(page, …)`.
    blurred: BTreeSet<&'s str>,
    /// Python: the block of the last `if TYPE_CHECKING:`, which holds in no
    /// run.
    never: Option<usize>,
    /// JavaScript: the scopes of constructors.
    constructors: BTreeSet<u32>,
    /// Up to where [`Defs::unread`] is filled.
    unread_to: usize,
    /// Go: the parameters of the function each scope is of, and what goes
    /// through one of them (`for _, f := range fs`).
    params: BTreeMap<u32, Vec<(String, GoParam)>>,
    /// Go: what the file calls testify's suite, and its assertion objects.
    suite: Option<String>,
    asserters: Vec<String>,
    /// Playwright's fixtures and Cypress' commands still to come, by their
    /// functions: the `test` and the name of the one, the name of the other.
    fixtures: HashMap<usize, (String, String)>,
    commands: HashMap<usize, String>,
    /// The `test` whose callback a function is.
    tests: HashMap<usize, String>,
    /// The scope of each fixture, with what it calls to give its value.
    uses: BTreeMap<u32, (String, String, String)>,
    /// The lambdas still to come that run at once, by their nodes, and the
    /// scopes of those that came.
    inline: HashSet<usize>,
    at_once: HashSet<u32>,
    /// The functions given to calls whose result the test waits for, by those
    /// calls: see [`super::waited`].
    waited: HashMap<usize, Vec<ByName>>,
    /// Python: the calls that keep what fails in what they are given, where
    /// nobody asks for it.
    lost: HashSet<(usize, usize)>,
}

/// What a decorator, an annotation or an attribute is called: `gen.coroutine`
/// for `@gen.coroutine(x)`.
fn noted(text: &str) -> &str {
    let text = text.trim_start_matches(['@', '#', '[', '!', ' ']);
    let end = text.find(['(', ']', ' ', '\n', '<']).unwrap_or(text.len());
    text[..end].trim()
}

/// Whether calling a function (or making an object of a class) with this
/// decorator, annotation or attribute is still calling what is written. All
/// others are taken to change it: one may drive a generator, try again, or
/// do the asserting.
fn leaves_as_is(family: Family, text: &str) -> bool {
    let name = noted(text);
    let last = name.rsplit(['.', ':']).next().unwrap_or(name);
    match family {
        Family::Python => {
            name.contains("pytest.mark.")
                || name.starts_with("mark.")
                || matches!(
                    last,
                    "staticmethod"
                        | "classmethod"
                        | "abstractmethod"
                        | "contextmanager"
                        | "asynccontextmanager"
                        | "wraps"
                        | "fixture"
                        | "override"
                        | "final"
                        | "no_type_check"
                        | "dataclass"
                        | "define"
                        | "frozen"
                        | "attrs"
                        | "total_ordering"
                        | "runtime_checkable"
                )
        }
        // Playwright's own examples name such a decorator `step`: it reports
        // the call it makes.
        Family::JavaScript => matches!(last, "step" | "boxedStep" | "override"),
        Family::Java | Family::Kotlin => {
            matches!(
                last,
                "Override"
                    | "Deprecated"
                    | "SuppressWarnings"
                    | "Suppress"
                    | "SafeVarargs"
                    | "Step"
                    | "Nullable"
                    | "NonNull"
                    | "NotNull"
                    | "CheckReturnValue"
                    | "CanIgnoreReturnValue"
                    | "VisibleForTesting"
                    | "JvmStatic"
                    | "JvmOverloads"
                    | "JvmName"
                    | "Throws"
                    | "OptIn"
                    | "Test"
                    | "Before"
                    | "After"
                    | "BeforeEach"
                    | "AfterEach"
                    | "BeforeAll"
                    | "AfterAll"
                    | "BeforeTest"
                    | "AfterTest"
                    | "DisplayName"
                    | "Nested"
                    | "TestInstance"
                    | "Tag"
                    | "ExtendWith"
                    | "RunWith"
                    | "FunctionalInterface"
            ) || last.starts_with("Experimental")
        }
        Family::CSharp => matches!(
            last,
            "MethodImpl"
                | "Obsolete"
                | "DebuggerStepThrough"
                | "DebuggerHidden"
                | "StackTraceHidden"
                | "SuppressMessage"
                | "AssertionMethod"
                | "ContractAnnotation"
                | "ExcludeFromCodeCoverage"
                | "Fact"
                | "Theory"
                | "Test"
                | "TestCase"
                | "TestFixture"
                | "TestMethod"
                | "TestClass"
                | "SetUp"
                | "TearDown"
                | "Collection"
                | "Trait"
        ),
        Family::Rust => matches!(
            last,
            "test"
                | "cfg"
                | "allow"
                | "expect"
                | "warn"
                | "deny"
                | "doc"
                | "inline"
                | "cold"
                | "must_use"
                | "track_caller"
                | "derive"
                | "macro_export"
                | "macro_use"
                | "deprecated"
                | "rustfmt::skip"
                | "skip"
                | "non_exhaustive"
                | "repr"
        ),
        Family::Ruby | Family::Go => true,
    }
}

/// Whether one of the first statements of a function skips the test, raises or
/// fails: `def check(*_): pytest.skip("not here")`.
fn stops(mut body: Node<'_>, source: &str) -> bool {
    if let Some(all) = body.named_child(0).filter(|c| c.kind() == "statement_list") {
        body = all;
    }
    let ends = "skip Skip Skipf SkipNow skipTest fail Fatal Fatalf FailNow panic panic! compile_error! unimplemented! todo!";
    let mut w = body.walk();
    let runs = |s: &Node<'_>| s.kind() != "return_statement";
    let mut first = body.named_children(&mut w).take(8).take_while(runs);
    first.any(|s| {
        let text = node_text(s, source);
        let callee = text.split(['(', ' ', '\n']).next().unwrap_or("");
        let last = callee.rsplit(['.', ':']).next().unwrap_or("");
        matches!(callee, "raise" | "throw") || ends.split(' ').any(|e| e == last)
    })
}

/// Rust: whether one of these attributes sets a condition other than `test`.
fn under(notes: &[&str]) -> bool {
    notes.iter().any(|t| {
        let t = as_written(t);
        t.starts_with("#[cfg_attr(") || t.starts_with("#[cfg(") && !t.starts_with("#[cfg(test)")
    })
}

/// What is in something is there where both are.
fn both(a: Builds, b: Builds) -> Builds {
    [a[0].max(b[0]), a[1].max(b[1])]
}

/// Go: whether a file is built on some systems only.
pub(crate) fn go_on_some(path: &str) -> bool {
    let stem = path.rsplit('/').next().unwrap_or(path);
    let stem = stem.strip_suffix(".go").unwrap_or(stem);
    let stem = stem.strip_suffix("_test").unwrap_or(stem);
    let last = stem.rsplit_once('_').map_or("", |(_, l)| l);
    matches!(
        last,
        "aix"
            | "android"
            | "darwin"
            | "dragonfly"
            | "freebsd"
            | "illumos"
            | "ios"
            | "js"
            | "linux"
            | "netbsd"
            | "openbsd"
            | "plan9"
            | "solaris"
            | "wasip1"
            | "windows"
            | "unix"
            | "386"
            | "amd64"
            | "arm"
            | "arm64"
            | "loong64"
            | "mips"
            | "mips64"
            | "mips64le"
            | "mipsle"
            | "ppc64"
            | "ppc64le"
            | "riscv64"
            | "s390x"
            | "wasm"
    )
}

/// How many scopes out a name is looked for: none is nested deeper by hand.
pub(crate) const DEEPEST: usize = 256;

impl Defs {
    /// Reads a file, given what the reader of its language found in each
    /// function.
    pub(crate) fn read(
        family: Family,
        root: Node<'_>,
        source: &str,
        judged: BTreeMap<usize, Judged>,
    ) -> Self {
        let mut r = Reader {
            d: Defs {
                family: Some(family),
                scopes: vec![Scope::default()],
                ..Defs::default()
            },
            source,
            judged,
            family,
            derived: BTreeMap::new(),
            body_of: BTreeMap::new(),
            pending: Vec::new(),
            blurred: BTreeSet::new(),
            never: None,
            constructors: BTreeSet::new(),
            unread_to: 0,
            params: BTreeMap::new(),
            fixtures: HashMap::new(),
            commands: HashMap::new(),
            tests: HashMap::new(),
            uses: BTreeMap::new(),
            inline: HashSet::new(),
            at_once: HashSet::new(),
            lost: match family {
                Family::Python => crate::analyzer::pools::lost(root, source),
                _ => HashSet::new(),
            },
            waited: super::waited::waited(root, source, family)
                .into_iter()
                .map(|(call, given)| {
                    let span = |g: Node<'_>| (g.start_byte() as u32, g.end_byte() as u32);
                    let given = given.into_iter().map(|(g, name)| (span(g), name));
                    (call, given.collect())
                })
                .collect(),
            suite: (family == Family::Go)
                .then(|| crate::analyzer::decl::go_testify_suite_alias(root, source))
                .flatten()
                .map(|pkg| format!("{pkg}.Suite")),
            asserters: match family {
                Family::Go => crate::analyzer::decl::go_asserter_types(root, source),
                _ => Vec::new(),
            },
        };
        let start = At {
            scope: 0,
            unsure: false,
            decorators: None,
            given: None,
            into: None,
            exported: false,
            unnamed: false,
            call: None,
            alone: false,
            entered: false,
            body: false,
            declared: false,
            for_tests: false,
            builds: Builds::default(),
            under: false,
        };
        crate::walk::preorder_with(root, start, |n, at| r.node(n, at));
        let Reader {
            mut d,
            derived,
            blurred,
            ..
        } = r;
        if matches!(family, Family::Go | Family::Rust) {
            let dropped = super::given_back::dropped(root, source);
            for c in &mut d.calls {
                c.alone |= dropped.contains(&(c.span.0 as usize, c.span.1 as usize));
            }
        }
        for name in blurred {
            for i in 0..d.scopes.len() {
                if let Some(v) = d.scopes[i].vars.get_mut(name) {
                    v.clear();
                }
                for t in d.scopes[i].types.get(name).cloned().unwrap_or_default() {
                    d.scopes[t as usize].unclear = true;
                }
            }
        }
        let built = || {
            source
                .lines()
                .take_while(|l| !l.starts_with("package "))
                .any(|l| l.starts_with("//go:build") || l.starts_with("// +build"))
        };
        d.conditional = family == Family::Go && built();
        // Of what is handed over, functions: a variable is none of them.
        let functions: BTreeSet<String> = (d.scopes.iter())
            .flat_map(|s| s.names.keys().cloned())
            .collect();
        let variables: BTreeSet<String> = (d.scopes.iter())
            .flat_map(|s| s.vars.keys().cloned())
            .filter(|v| !functions.contains(v))
            .collect();
        let keep = |name: &String| !variables.contains(name);
        d.calls.iter_mut().for_each(|c| c.hands.retain(keep));
        d.defs.iter_mut().for_each(|f| f.hands.retain(keep));
        d.values.retain(|(_, _, (name, ..))| keep(name));
        // A lambda calls what is called in it.
        for c in &d.calls {
            if let Some(def) = derived.get(&c.scope)
                && let Some(j) = &mut d.defs[*def as usize].judged
            {
                j.calls.insert((c.callee.clone(), c.args));
            }
        }
        d
    }

    /// All of it may be there on some systems only.
    pub(crate) fn on_some(&mut self) {
        if !self.conditional {
            return;
        }
        self.defs.iter_mut().for_each(|d| d.unsure = true);
        self.scopes.iter_mut().for_each(|s| s.unclear = true);
    }

    /// The names of functions that skip the test, or fail.
    pub(crate) fn stopping(&self) -> impl Iterator<Item = &String> {
        let stops = |ids: &[u32]| ids.iter().any(|d| self.defs[*d as usize].stops);
        let all = self.scopes.iter().flat_map(|s| &s.names);
        all.filter(move |(_, ids)| stops(ids)).map(|(name, _)| name)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.defs.is_empty() && self.scopes.iter().all(|s| s.types.is_empty())
    }
}

/// The arguments of a call, and one more for a lambda written after them.
pub(crate) fn count_args(args: Option<Node<'_>>, trailing: bool) -> u8 {
    let n = args.map_or(0, |a| {
        let mut w = a.walk();
        a.named_children(&mut w)
            .filter(|c| !c.kind().contains("comment"))
            .count()
    });
    u8::try_from(n + usize::from(trailing)).unwrap_or(ANY)
}

/// The arguments of a Kotlin call, and the first of them.
pub(crate) fn kotlin_args<'t>(call: Node<'t>) -> (u8, Option<Node<'t>>) {
    if call.kind() == "infix_expression" {
        return (1, None);
    }
    let mut w = call.walk();
    let (mut args, mut trailing) = (None, false);
    for (i, c) in call.children(&mut w).enumerate() {
        match c.kind() {
            "value_arguments" => args = Some(c),
            // `with(robot) { … }` calls `with(robot)`, and that a lambda.
            "call_expression" if i == 0 => {
                let mut w = c.walk();
                args = c.children(&mut w).find(|c| c.kind() == "value_arguments");
            }
            "annotated_lambda" => trailing = true,
            _ => {}
        }
    }
    (
        count_args(args, trailing),
        args.and_then(|a| a.named_child(0)),
    )
}

impl<'s> Reader<'s> {
    fn text(&self, n: Node<'_>) -> &'s str {
        node_text(n, self.source).trim()
    }

    fn field(&self, n: Node<'_>, name: &str) -> &'s str {
        n.child_by_field_name(name).map_or("", |c| self.text(c))
    }

    /// What the decorators, annotations and attributes of a declaration are,
    /// those written before it included.
    fn notes(&mut self, n: Node<'_>) -> Vec<&'s str> {
        let mut out = Vec::new();
        let mut from = n.start_byte();
        for (start, end, text) in std::mem::take(&mut self.pending).into_iter().rev() {
            let between = self.source.get(end..from).unwrap_or("x");
            let nothing = |l: &str| {
                let l = l.trim();
                l.is_empty() || l == "export" || l == "export default" || l.starts_with('/')
            };
            if !between.lines().all(nothing) {
                break;
            }
            out.push(text);
            from = start;
        }
        let mut w = n.walk();
        for c in n.children(&mut w) {
            match c.kind() {
                "decorator" | "attribute_list" => out.push(self.text(c)),
                "modifiers" => {
                    let mut w = c.walk();
                    let all = c.named_children(&mut w);
                    out.extend(
                        all.filter(|a| a.kind().contains("annotation"))
                            .map(|a| self.text(a)),
                    );
                }
                "body" | "block" | "class_body" | "declaration_list" => break,
                _ => {}
            }
        }
        out
    }

    /// Whether what `notes` say leaves a declaration as it is. C#: `[Fact,
    /// Trait("a", "b")]`.
    fn is_opaque(&self, notes: &[&str]) -> bool {
        notes.iter().any(|t| !leaves_as_is(self.family, t))
    }

    /// Rust: which builds have what is written at `at` with these attributes.
    /// A function that is a test is only in the one for tests.
    fn builds(&self, at: &At, notes: &[&str]) -> Builds {
        if self.family != Family::Rust {
            return at.builds;
        }
        let is_test = |t: &&str| {
            let name = t.split(['(', '=']).next().unwrap_or(t);
            name.contains("test") && !name.contains("cfg")
        };
        let own = match notes.iter().any(is_test) {
            true => [Has::No, Has::Yes],
            false => Builds::default(),
        };
        both(both(at.builds, own), crate::language::rust_builds(notes))
    }

    /// Whether one of these attributes keeps a declaration of Rust's out of
    /// every build but that of the tests.
    fn is_for_tests(&self, notes: &[&str]) -> bool {
        self.family == Family::Rust && notes.iter().any(|t| crate::language::rust_cfg_is_test(t))
    }

    /// Both for the attributes at the top of a file or a module:
    /// `#![cfg(test)]`.
    fn inside(&self, holder: Node<'_>, at: &mut At) {
        let mut w = holder.walk();
        let inner = holder
            .named_children(&mut w)
            .take_while(|c| c.kind() == "inner_attribute_item" || c.kind().ends_with("comment"))
            .filter(|c| c.kind() == "inner_attribute_item");
        for a in inner.into_iter() {
            let outer = self.text(a).replacen("#!", "#", 1);
            at.for_tests |= crate::language::rust_cfg_is_test(&outer);
            at.builds = both(at.builds, crate::language::rust_builds(&[outer]));
        }
    }

    /// Opens a type that is declared by `n`.
    fn open_type(&mut self, n: Node<'_>, name: &str, at: &At, bases: Vec<String>) -> u32 {
        let notes = self.notes(n);
        // What is written on a class of these is read by others, and leaves
        // its functions alone.
        let id = self.open(Kind::Type, name, at.scope, bases);
        let decorated = self.family == Family::JavaScript && !notes.is_empty()
            || (at.decorators.iter().flat_map(|d| d.iter())).any(|d| !leaves_as_is(self.family, d));
        let s = &mut self.d.scopes[id as usize];
        s.unclear = at.unsure || decorated;
        s.under = self.family == Family::Rust && (at.under || under(&notes));
        id
    }

    fn open(&mut self, kind: Kind, name: &str, parent: u32, bases: Vec<String>) -> u32 {
        let id = self.d.scopes.len() as u32;
        self.d.scopes.push(Scope {
            kind,
            name: name.to_string(),
            parent,
            bases,
            ..Scope::default()
        });
        if matches!(kind, Kind::Type | Kind::Module) && !name.is_empty() {
            let last = name.rsplit([':', '.']).next().unwrap_or(name).to_string();
            let types = &mut self.d.scopes[parent as usize].types;
            types.entry(last).or_default().push(id);
        }
        id
    }

    /// The scope of the functions written for `name` outside its
    /// declaration: Go's methods, Rust's `impl` blocks.
    fn type_in(&mut self, scope: u32, name: &str) -> u32 {
        let known = self.d.scopes[scope as usize].types.get(name);
        match known.and_then(|t| t.first()) {
            Some(t) => *t,
            None => self.open(Kind::Type, name, scope, Vec::new()),
        }
    }

    /// Adds a definition to a scope. The last of a name is the one a call
    /// finds, except where the language has overloads or one of them is
    /// defined only under a condition.
    fn declare(&mut self, scope: u32, name: &str, def: Def) -> u32 {
        let id = self.d.defs.len() as u32;
        // In Rust and Go two of one name are there for different builds or
        // types.
        let overloads = !matches!(
            self.family,
            Family::Python | Family::JavaScript | Family::Ruby
        );
        let unsure = def.unsure;
        let shadows = !unsure && !def.under;
        self.d.defs.push(def);
        let s = &mut self.d.scopes[scope as usize];
        let all = s.names.entry(name.to_string()).or_default();
        if !overloads && !unsure {
            all.clear();
        }
        all.push(id);
        if shadows {
            s.vars.remove(name);
        }
        id
    }

    /// A name that stands for another function: `same = check`.
    fn alias(&mut self, at: &At, of: &str) -> Def {
        Def {
            scope: at.scope,
            takes: (0, ANY),
            of: as_written(of),
            unsure: at.unsure,
            builds: at.builds,
            under: at.under,
            ..Def::default()
        }
    }

    /// Whether an object is what a file gives out, or is held by that.
    fn is_exported(&self, mut scope: u32) -> bool {
        for _ in 0..DEEPEST {
            let s = &self.d.scopes[scope as usize];
            if s.name == EXPORTS || s.kind != Kind::Type || scope == 0 {
                return s.name == EXPORTS;
            }
            scope = s.parent;
        }
        false
    }

    fn variable(&mut self, scope: u32, name: &str, value: String) {
        if name.is_empty() {
            return;
        }
        let s = &mut self.d.scopes[scope as usize];
        // One name with two types is a name with none.
        let known = s.vars.get(name).filter(|v| **v != value);
        if known.is_some_and(|k| k.starts_with(LATER)) {
            return self.assign(scope, name, value);
        }
        let value = if known.is_some() {
            String::new()
        } else {
            value
        };
        s.vars.insert(name.to_string(), value);
        // In the others a variable and a function can share a name.
        if matches!(self.family, Family::Python | Family::JavaScript) {
            s.names.remove(name);
        }
    }

    /// Whether a scope or one around it has a variable of that name.
    fn declared_at(&self, scope: u32, name: &str) -> bool {
        let mut at = scope;
        for _ in 0..DEEPEST {
            let s = &self.d.scopes[at as usize];
            if s.vars.contains_key(name) {
                return true;
            }
            if at == 0 {
                break;
            }
            at = s.parent;
        }
        false
    }

    /// A variable that was declared before, here or further out, is given
    /// another value.
    fn assign(&mut self, scope: u32, name: &str, value: String) {
        let mut at = scope;
        for _ in 0..DEEPEST {
            let s = &mut self.d.scopes[at as usize];
            if let Some(known) = s.vars.get_mut(name) {
                if let Some(ty) = known.strip_prefix(LATER) {
                    *known = if makes(&value) { value } else { ty.to_string() };
                    return;
                }
                if makes(&value) && made_of(known) == made_of(&value) {
                    return;
                }
                if known.starts_with([':', '?']) || *known == value {
                    return;
                }
                // What it was made as holds until then.
                if !known.is_empty() {
                    known.insert(0, '?');
                }
                return;
            }
            if at == 0 {
                break;
            }
            at = s.parent;
        }
    }

    /// Variables of which nothing is known: a loop's, a pattern's.
    fn unknown(&mut self, scope: u32, pattern: Option<Node<'_>>) {
        let Some(pattern) = pattern else { return };
        let mut names = Vec::new();
        crate::walk::preorder(pattern, |c, _| {
            if matches!(
                c.kind(),
                "identifier"
                    | "shorthand_property_identifier_pattern"
                    | "shorthand_field_identifier"
            ) {
                names.push(self.text(c));
            }
            Visit::Descend
        });
        for name in names {
            self.variable(scope, name, String::new());
        }
    }

    /// The functions among the arguments of a call.
    fn handed(&self, args: Option<Node<'_>>, trailing: bool) -> Vec<String> {
        let mut out: Vec<String> = trailing.then(|| LAMBDA.into()).into_iter().collect();
        let Some(args) = args else { return out };
        let mut w = args.walk();
        let mut stack: Vec<(Node<'_>, u8)> = args.named_children(&mut w).map(|c| (c, 0)).collect();
        while let Some((n, depth)) = stack.pop() {
            match n.kind() {
                "identifier" | "shorthand_property_identifier" => out.push(self.text(n).into()),
                // `method(:check)`
                "simple_symbol" if depth > 0 => {
                    out.push(self.text(n).trim_start_matches(':').into());
                }
                "attribute"
                | "member_expression"
                | "navigation_expression"
                | "member_access_expression"
                | "field_expression"
                | "selector_expression" => {
                    let text = self.text(n);
                    let own = ["self.", "cls.", "this.", "this::"];
                    if let Some(name) = own.iter().find_map(|o| text.strip_prefix(o)) {
                        out.push(format!("self.{name}"));
                    } else if text.contains("::") {
                        out.push(as_written(text).replace("::", "."));
                    }
                }
                "method_reference" | "callable_reference" => {
                    let text = self.text(n);
                    out.push(match text.split_once("::") {
                        Some(("" | "this" | "super", name)) => name.trim().into(),
                        _ => as_written(text).replace("::", "."),
                    });
                }
                "lambda"
                | "lambda_expression"
                | "arrow_function"
                | "function_expression"
                | "generator_function"
                | "func_literal"
                | "closure_expression"
                | "lambda_literal"
                | "anonymous_function"
                | "anonymous_method_expression"
                | "block_argument" => out.push(LAMBDA.into()),
                // `partial(check, 3)`, `check.bind(this)`, `method(:check)`
                "call" | "call_expression" | "method_invocation" | "invocation_expression" => {
                    let of = n
                        .child_by_field_name("function")
                        .or_else(|| n.child_by_field_name("method"))
                        .map_or("", |f| self.text(f));
                    let args = n.child_by_field_name("arguments").filter(|_| depth < 3);
                    if let (Some(args), "partial" | "partialmethod" | "method") =
                        (args, last_word(of))
                    {
                        let mut w = args.walk();
                        stack.extend(args.named_children(&mut w).map(|c| (c, depth + 1)));
                    } else if let Some(f) = of.strip_suffix(".bind") {
                        out.push(f.replace("this.", "self."));
                    }
                }
                "value_argument"
                | "argument"
                | "keyword_argument"
                | "pair"
                | "list"
                | "tuple"
                | "array"
                | "object"
                | "dictionary"
                | "hash"
                | "reference_expression"
                | "list_splat"
                | "spread_element"
                    if depth < 3 =>
                {
                    let value = n.child_by_field_name("value");
                    let mut w = n.walk();
                    match value {
                        Some(v) => stack.push((v, depth + 1)),
                        None => stack.extend(n.named_children(&mut w).map(|c| (c, depth + 1))),
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Notes that `on` is given attributes under names that are worked out.
    fn remake(&mut self, on: &str, at: &At) {
        let on = on.trim_end_matches(".prototype");
        if matches!(on, "self" | "cls" | "this") {
            if let Some(t) = self.around(at.scope) {
                self.d.scopes[t as usize].hooked = true;
            }
            return;
        }
        self.d.remade.insert(last_word(on).to_string());
    }

    /// Notes what a call puts in the place of something else.
    fn replaces(&mut self, callee: &str, args: Option<Node<'_>>, at: &At) {
        let last = last_word(callee);
        if !matches!(
            last,
            "setattr"
                | "setitem"
                | "patch"
                | "object"
                | "multiple"
                | "spyOn"
                | "spy"
                | "stub"
                | "stubs"
                | "mock"
                | "doMock"
                | "unstable_mockModule"
                | "replace"
                | "assign"
                | "extend"
                | "defineProperty"
                | "defineProperties"
                | "define_method"
                | "define_singleton_method"
                | "alias_method"
                | "receive"
                | "receive_messages"
                | "expects"
                | "any_instance"
                | "stub_const"
        ) {
            return;
        }
        let Some(args) = args else { return };
        let mut w = args.walk();
        let args: Vec<Node<'_>> = args.named_children(&mut w).collect();
        let string = |a: &Node<'_>| a.kind().contains("string") || a.kind().contains("symbol");
        // Under a name that is worked out.
        if let [on, name, ..] = args[..]
            && !string(&on)
            && !string(&name)
            && !matches!(name.kind(), "keyword_argument" | "number" | "integer")
        {
            self.remake(self.text(on), at);
        }
        for a in &args {
            let text = self.text(*a);
            if string(a) {
                let text = text.trim_matches(['"', '\'', '`', ':']);
                let text = [".js", ".ts", ".mjs", ".tsx", ".jsx"]
                    .iter()
                    .find_map(|e| text.strip_suffix(e))
                    .unwrap_or(text);
                self.d.patched.insert(last_word(text).to_string());
                self.d.patched.insert(text.to_string());
            } else if matches!(a.kind(), "keyword_argument" | "pair") {
                let name = text.split([':', '=']).next().unwrap_or(text).trim();
                self.d.patched.insert(name.to_string());
            }
        }
        if matches!(
            last,
            "assign" | "extend" | "defineProperty" | "defineProperties"
        ) && let Some(first) = args.first()
        {
            let text = self.text(*first);
            let root = text.split(['.', '(']).next().unwrap_or(text);
            self.blurred.insert(root);
            self.d.remade.insert(root.to_string());
        }
    }

    /// The nearest type around `scope`, for `self.page = …`.
    fn around(&self, mut scope: u32) -> Option<u32> {
        for _ in 0..DEEPEST {
            let s = &self.d.scopes[scope as usize];
            if s.kind == Kind::Type {
                return Some(scope);
            }
            if scope == 0 {
                break;
            }
            scope = s.parent;
        }
        None
    }

    fn call(&mut self, n: Node<'_>, callee: Option<String>, args: u8, hands: Vec<String>, at: &At) {
        let lost = self.lost.contains(&(n.start_byte(), n.end_byte()));
        let hands = if lost { Vec::new() } else { hands };
        self.hand(&hands, at.scope);
        if references::reads(self.family) {
            self.references(n, callee.as_deref().unwrap_or_default(), at.scope);
        }
        let computed = |f: Node<'_>| {
            matches!(
                f.kind(),
                "parenthesized_expression"
                    | "call"
                    | "call_expression"
                    | "invocation_expression"
                    | "subscript"
                    | "subscript_expression"
                    | "index_expression"
                    | "element_access_expression"
                    | "element_reference"
            )
        };
        // Kotlin: `with(page) { … }` is a call of a call.
        let function = match self.family {
            Family::Go => super::helpers::go_callee(n, self.source),
            Family::JavaScript => super::helpers::js_callee(n),
            _ => n.child_by_field_name("function"),
        };
        let written_there = |f: Node<'_>| {
            let inner = f.named_child(0).map_or("", |c| c.kind());
            inner.contains("function") || inner.contains("lambda") || inner.contains("closure")
        };
        if self.family != Family::Kotlin
            && function.is_some_and(|f| computed(f) && !written_there(f))
        {
            self.d.unnamed.push(at.scope);
        }
        let Some(callee) =
            callee.filter(|c| !c.is_empty() && !c.starts_with('…') && c.len() <= LONGEST)
        else {
            return;
        };
        self.d.calls.push(Call {
            span: (n.start_byte() as u32, n.end_byte() as u32),
            callee,
            args,
            scope: at.scope,
            alone: at.alone,
            entered: at.entered,
            spreads: self.family == Family::Python && spreads(n),
            hands,
            handles: Vec::new(),
        });
    }

    /// Where Cypress' commands are declared.
    fn command_scope(&mut self) -> u32 {
        if let Some(s) = self.d.commands {
            return s;
        }
        let s = self.open(Kind::Type, "", 0, Vec::new());
        self.d.commands = Some(s);
        s
    }

    /// `Cypress.Commands.add("showsTotal", (total) => { … })`, and what
    /// `test("…", async ({ cartPage }) => { … })` runs.
    fn callbacks(&mut self, callee: &str, args: Option<Node<'_>>) {
        let Some(args) = args else { return };
        let mut w = args.walk();
        let args: Vec<Node<'_>> = args.named_children(&mut w).collect();
        let last = args.last().filter(|f| js_function(**f));
        let Some(f) = last else { return };
        if matches!(
            callee,
            "Cypress.Commands.add" | "Cypress.Commands.addQuery" | "Cypress.Commands.overwrite"
        ) {
            if args[0].kind() == "string" {
                let name = self.text(args[0]).trim_matches(['"', '\'']);
                self.commands.insert(f.id(), name.to_string());
            }
        } else if args.len() <= 3 {
            let of = callee.split('.').next().unwrap_or(callee);
            self.tests.insert(f.id(), of.to_string());
        }
    }

    /// `const test = base.extend({ cartPage: async ({ page }, use) => { … } })`
    fn extension(&mut self, name: &str, value: Node<'_>) {
        let base = value
            .child_by_field_name("function")
            .filter(|f| self.field(*f, "property") == "extend")
            .map(|f| self.field(f, "object"));
        let object = value
            .child_by_field_name("arguments")
            .and_then(|a| a.named_child(0))
            .filter(|o| o.kind() == "object");
        let (Some(base), Some(object)) = (base, object) else {
            return;
        };
        self.d.fixtures.insert(
            name.to_string(),
            Fixtures {
                base: base.to_string(),
                given: BTreeMap::new(),
            },
        );
        let mut w = object.walk();
        for p in object.named_children(&mut w) {
            let (key, f) = match p.kind() {
                "pair" => (self.field(p, "key"), p.child_by_field_name("value")),
                "method_definition" => (self.field(p, "name"), Some(p)),
                _ => continue,
            };
            // `cartPage: [async ({ page }, use) => { … }, { scope: "worker" }]`
            let f = f.and_then(|f| match f.kind() {
                "array" => f.named_child(0),
                _ => Some(f),
            });
            if let Some(f) = f {
                let key = key.trim_matches(['"', '\'']).to_string();
                self.fixtures.insert(f.id(), (name.to_string(), key));
            }
        }
    }

    /// Notes what the function `n`, whose body is in `scope`, is given by a
    /// fixture, or gives as one.
    fn fixture(&mut self, n: Node<'_>, scope: u32) {
        let made = self.fixtures.remove(&n.id());
        let test = self.tests.remove(&n.id());
        if made.is_none() && test.is_none() {
            return;
        }
        let Some(params) = n.child_by_field_name("parameters") else {
            return;
        };
        let pattern = |i: u32| {
            let p = params.named_child(i as usize)?;
            Some(p.child_by_field_name("pattern").unwrap_or(p))
        };
        // A fixture may be made of others, and one of the same name of the one
        // it takes the place of.
        let mut own = None;
        if let Some((test, name)) = &made {
            let base = self.d.fixtures.get(test).map(|f| f.base.clone());
            own = base.map(|base| (name.clone(), base));
        }
        let of = test.or_else(|| made.as_ref().map(|(test, _)| test.clone()));
        if let Some((test, name)) = made
            && let Some(give) = pattern(1).filter(|p| p.kind() == "identifier")
        {
            let give = self.text(give).to_string();
            self.uses.insert(scope, (test, name, give));
        }
        if let Some(test) = of
            && let Some(all) = pattern(0).filter(|p| p.kind() == "object_pattern")
        {
            let mut w = all.walk();
            for p in all.named_children(&mut w) {
                let (name, local) = match p.kind() {
                    "shorthand_property_identifier_pattern" => (self.text(p), self.text(p)),
                    "pair_pattern" => (self.field(p, "key"), self.field(p, "value")),
                    _ => continue,
                };
                let test = match &own {
                    Some((mine, base)) if mine == name => base,
                    _ => &test,
                };
                let value = format!("{FIXTURE}{test}:{name}");
                let vars = &mut self.d.scopes[scope as usize].vars;
                vars.insert(local.to_string(), value);
            }
        }
    }

    /// What `name` is at `scope`, if it is what a fixture gives.
    fn a_fixture(&self, scope: u32, name: &str) -> Option<String> {
        let mut at = scope;
        for _ in 0..DEEPEST {
            let s = &self.d.scopes[at as usize];
            if let Some(value) = s.vars.get(name) {
                return value.starts_with(FIXTURE).then(|| value.clone());
            }
            if at == 0 {
                break;
            }
            at = s.parent;
        }
        None
    }

    /// Notes the value that `use(new CartPage(page))` gives a test.
    fn gives(&mut self, callee: &str, args: Option<Node<'_>>, scope: u32) {
        if self.uses.is_empty() {
            return;
        }
        let mut at = scope;
        for _ in 0..DEEPEST {
            if let Some((test, name, give)) = self.uses.get(&at) {
                if give == callee
                    && let Some(value) = args.and_then(|a| a.named_child(0))
                    && let Some(of) = self.d.fixtures.get_mut(test)
                {
                    let value = short(node_text(value, self.source));
                    let first = of.given.insert(name.clone(), (scope, value));
                    if first.is_some() {
                        of.given.insert(name.clone(), (scope, String::new()));
                    }
                }
                return;
            }
            if at == 0 {
                return;
            }
            at = self.d.scopes[at as usize].parent;
        }
    }

    /// Notes the functions that the call `n` of `callee` is given by name, and
    /// whether that is a parameter of the function around it.
    fn references(&mut self, n: Node<'_>, callee: &str, scope: u32) {
        self.runs(references::called(callee), scope);
        (self.inline).extend(references::inline(n, self.source, self.family));
        let waited = self.waited.remove(&n.id()).unwrap_or_default();
        if self.lost.contains(&(n.start_byte(), n.end_byte())) {
            return;
        }
        let spans: Vec<(u32, u32)> = waited.iter().map(|(span, _)| *span).collect();
        for (span, name) in waited {
            self.runs(&name, scope);
            self.calls_for(&name, scope);
            self.d.values.push((span, scope, (name, LAMBDA.into(), 0)));
        }
        for r in references::given(n, self.source, self.family) {
            let span = (r.node.start_byte() as u32, r.node.end_byte() as u32);
            if spans.contains(&span) {
                continue;
            }
            if r.to == LAMBDA {
                self.runs(&r.name, scope);
            }
            self.d.values.push((span, scope, (r.name, r.to, r.nth)));
        }
    }

    /// Notes that `name` is called at `scope`, if it is a parameter of the
    /// function that runs there. A lambda runs when what it is given to
    /// decides, unless that is at once.
    fn runs(&mut self, name: &str, scope: u32) {
        if name.is_empty() || name.contains('.') {
            return;
        }
        let mut at = scope;
        for _ in 0..DEEPEST {
            let mut own = self.params.get(&at).into_iter().flatten();
            if let Some((_, (Some(d), places))) = own.find(|(p, _)| p == name) {
                self.d.defs[*d as usize].runs.extend(places.clone());
                return;
            }
            let s = &self.d.scopes[at as usize];
            let later =
                matches!(s.kind, Kind::Function | Kind::Lambda) && !self.at_once.contains(&at);
            if at == 0 || later {
                return;
            }
            at = s.parent;
        }
    }

    /// The function around `scope` has `name` called.
    fn calls_for(&mut self, name: &str, scope: u32) {
        let mut at = scope;
        for _ in 0..DEEPEST {
            if let Some(d) = self.body_of.get(&at) {
                if let Some(j) = &mut self.d.defs[*d as usize].judged {
                    j.gives.insert((name.to_string(), LAMBDA.into(), 0));
                }
                return;
            }
            let kind = &self.d.scopes[at as usize].kind;
            if at == 0 || *kind == Kind::Lambda && !self.at_once.contains(&at) {
                return;
            }
            at = self.d.scopes[at as usize].parent;
        }
    }

    /// The function around `scope` hands these to something.
    fn hand(&mut self, functions: &[String], scope: u32) {
        let mut functions = functions.iter().filter(|h| *h != LAMBDA).peekable();
        if functions.peek().is_none() {
            return;
        }
        let mut at = scope;
        for _ in 0..DEEPEST {
            if let Some(d) = self.body_of.get(&at) {
                self.d.defs[*d as usize].hands.extend(functions.cloned());
                return;
            }
            if at == 0 {
                return;
            }
            at = self.d.scopes[at as usize].parent;
        }
    }

    /// Opens the scope of a function and declares it.
    fn function(&mut self, n: Node<'_>, body: Option<Node<'_>>, owner: u32, at: &At) -> u32 {
        let inner = self.open(Kind::Function, "", at.scope, Vec::new());
        let command = self.commands.remove(&n.id());
        let owner = match command {
            Some(_) => self.command_scope(),
            None => at.into.unwrap_or(owner),
        };
        // What a function is called: its own name, or what holds it.
        let own = n.child_by_field_name("name").map(|c| self.text(c));
        let own = own.map(|o| o.trim_matches('`'));
        let judged = self.judged.remove(&key(n, body));
        let name = own.or(at.given.as_deref());
        let name = command.as_deref().or(name);
        let notes = self.notes(n);
        let opaque = self.is_opaque(&notes)
            || (at.decorators.iter().flat_map(|d| d.iter())).any(|d| !leaves_as_is(self.family, d));
        // `@d.addCallback` hands over what it is written on.
        if opaque && let Some(name) = name {
            self.hand(&[name.to_string()], at.scope);
        }
        let def = Def {
            scope: inner,
            takes: (0, ANY),
            judged,
            fixture: (at.decorators.iter().flat_map(|d| d.iter())).any(|d| d.contains("fixture")),
            decorators: at.decorators.as_deref().unwrap_or_default().to_vec(),
            unsure: at.unsure,
            opaque,
            for_tests: at.for_tests || self.is_for_tests(&notes),
            builds: self.builds(at, &notes),
            under: self.family == Family::Rust && (at.under || under(&notes)),
            span: body.map_or((0, 0), |_| (n.start_byte() as u32, n.end_byte() as u32)),
            line: n.start_position().row as u32 + 1,
            stops: body.is_some_and(|b| stops(b, self.source)),
            ..Def::default()
        };
        if let Some(name) = name.map(str::to_string) {
            self.body_of.insert(inner, self.d.defs.len() as u32);
            if references::reads(self.family) {
                let of = Some(self.d.defs.len() as u32);
                let all = references::parameters(n, self.source);
                let all = all.into_iter().zip(0..ANY);
                let all = all.map(|(p, i)| (p.to_string(), (of, i..i + 1)));
                self.params.insert(inner, all.collect());
            }
            if at.exported && (own.is_none() || at.unnamed) {
                let name = match at.unnamed {
                    true => "default".to_string(),
                    false => name,
                };
                let id = self.d.defs.len() as u32;
                self.d.defs.push(def);
                self.d.exports.insert(name, vec![id]);
            } else {
                // A named function expression is known by that name only to
                // itself.
                let into = if n.kind() == "function_expression" && command.is_none() {
                    match &at.given {
                        Some(given) => {
                            let given = given.to_string();
                            self.declare(owner, &given, def);
                            return inner;
                        }
                        None => inner,
                    }
                } else {
                    owner
                };
                self.declare(into, &name, def);
            }
        }
        inner
    }

    /// The definition whose body opens `scope`, the last one added.
    fn last(&mut self, scope: u32) -> Option<&mut Def> {
        self.d.defs.last_mut().filter(|d| d.scope == scope)
    }

    fn node(&mut self, n: Node<'_>, at: &At) -> Option<At> {
        // What holds a node says something about it alone.
        let down = At {
            given: None,
            into: None,
            exported: false,
            unnamed: false,
            decorators: None,
            alone: false,
            entered: false,
            body: false,
            declared: false,
            ..at.clone()
        };
        if n.child_count() == 0 {
            return None;
        }
        // Those within it are part of its text.
        if n.is_error() && n.end_byte() > self.unread_to {
            self.unread_to = n.end_byte();
            let words = self
                .text(n)
                .split(|c: char| !c.is_alphanumeric() && c != '_');
            let types = words.filter(|w| w.starts_with(char::is_uppercase));
            self.d.unread.extend(types.map(str::to_string));
        }
        if matches!(n.kind(), "attribute_item" | "decorator") && self.family != Family::Python {
            self.pending
                .push((n.start_byte(), n.end_byte(), self.text(n)));
            return None;
        }
        let down = self.read(n, at, down);
        if self.inline.remove(&n.id())
            && let Some(down) = &down
        {
            self.at_once.insert(down.scope);
        }
        if self.family == Family::JavaScript
            && let Some(down) = &down
        {
            self.fixture(n, down.scope);
        }
        down
    }

    fn read(&mut self, n: Node<'_>, at: &At, down: At) -> Option<At> {
        match self.family {
            Family::Python => self.python(n, at, down),
            Family::JavaScript => self.javascript(n, at, down),
            Family::Java => self.java(n, at, down),
            Family::Kotlin => self.kotlin(n, at, down),
            Family::CSharp => self.csharp(n, at, down),
            Family::Ruby => self.ruby(n, at, down),
            Family::Go => self.go(n, at, down),
            Family::Rust => self.rust(n, at, down),
        }
    }

    fn python(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        match n.kind() {
            "decorated_definition" => {
                let mut w = n.walk();
                let decorators = n
                    .named_children(&mut w)
                    .filter(|c| c.kind() == "decorator")
                    .map(|c| self.text(c).trim_start_matches('@'))
                    .map(|c| short(c.split('(').next().unwrap_or(c)));
                down.decorators = Some(decorators.collect());
                down.unsure = at.unsure;
            }
            "class_definition" => {
                let mut bases = Vec::new();
                let (mut made, mut cut) = (false, false);
                if let Some(s) = n.child_by_field_name("superclasses") {
                    let mut w = s.walk();
                    for b in s.named_children(&mut w) {
                        match b.kind() {
                            "identifier" | "attribute" => bases.push(as_written(self.text(b))),
                            // `Checks[int]`
                            "subscript" => bases.push(as_written(self.field(b, "value"))),
                            "keyword_argument" => {
                                made |= self.field(b, "name") == "metaclass"
                                    && last_word(self.field(b, "value")) != "ABCMeta";
                            }
                            "comment" => {}
                            _ => cut = true,
                        }
                    }
                }
                down.scope = self.open_type(n, self.field(n, "name"), at, bases);
                let s = &mut self.d.scopes[down.scope as usize];
                s.unclear |= made;
                s.hooked |= made;
                s.cut = cut;
                down.unsure = false;
            }
            "function_definition" => {
                let hook = matches!(
                    self.field(n, "name"),
                    "__new__" | "__getattribute__" | "__init_subclass__"
                );
                let s = &mut self.d.scopes[at.scope as usize];
                s.hooked |= hook && s.kind == Kind::Type;
                let body = n.child_by_field_name("body");
                let inner = self.function(n, body, at.scope, at);
                let returns = shown(self.field(n, "return_type"));
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                }
                // Given by its decorator, not by a fixture.
                let table = (at.decorators.iter().flat_map(|d| d.iter()))
                    .any(|d| d.contains("parametrize"));
                self.python_parameters(n, inner, table);
                down.scope = inner;
                down.unsure = false;
            }
            "lambda" => {
                let inner = self.function(n, n.child_by_field_name("body"), at.scope, at);
                if let Some(d) = self.last(inner) {
                    d.judged = Some(Judged::default());
                    let id = self.d.defs.len() as u32 - 1;
                    self.derived.insert(inner, id);
                }
                self.python_parameters(n, inner, true);
                down.scope = inner;
            }
            "yield" => {
                if let Some(v) = n.named_child(0)
                    && let Some(d) = self.body_of.get(&at.scope)
                    && self.d.defs[*d as usize].fixture
                {
                    self.returned(at.scope, v);
                }
                if let Some(d) = self.body_of.get(&at.scope) {
                    let d = &mut self.d.defs[*d as usize];
                    d.lazy = !d.fixture;
                }
            }
            "return_statement" => {
                if let Some(v) = n.named_child(0) {
                    self.returned(at.scope, v);
                }
            }
            "if_statement" | "try_statement" | "match_statement" | "while_statement" => {
                down.unsure = true;
                let never = super::py_names::only_for_types(n, self.source);
                self.never = never.map(|b| b.id()).or(self.never);
            }
            "block" | "else_clause" | "elif_clause" if self.never == Some(n.id()) => {
                down.builds = [Has::No; 2];
            }
            "global_statement" | "nonlocal_statement" => {
                let mut w = n.walk();
                let names = n.named_children(&mut w).map(|c| self.text(c).to_string());
                let names: Vec<String> = names.collect();
                self.d.reassigned.extend(names);
            }
            // `shop = importlib.import_module("shop")` is an import.
            "assignment" if super::py_names::of_module(n, self.source).is_some() => {}
            "assignment" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return Some(down);
                };
                if self.text(l) == "__all__" {
                    self.list((!at.unsure).then_some(r));
                }
                let ty = shown(self.field(n, "type"));
                match l.kind() {
                    "identifier" => {
                        let name = self.text(l);
                        let partial = r.kind() == "call"
                            && matches!(self.field(r, "function"), "partial" | "functools.partial");
                        if r.kind() == "lambda" {
                            down.given = Some(name.into());
                        } else if partial
                            && let Some(of) = r
                                .child_by_field_name("arguments")
                                .and_then(|a| a.named_child(0))
                        {
                            let def = self.alias(at, self.text(of));
                            self.declare(at.scope, name, def);
                        } else {
                            let value = declared(ty, short(self.text(r)));
                            self.variable(at.scope, name, value.clone());
                            if matches!(r.kind(), "identifier" | "attribute")
                                && self.text(r) != name
                            {
                                let def = self.alias(at, self.text(r));
                                self.declare(at.scope, name, def);
                                let vars = &mut self.d.scopes[at.scope as usize].vars;
                                vars.insert(name.to_string(), value);
                            }
                        }
                    }
                    "attribute" if matches!(self.field(l, "object"), "self" | "cls") => {
                        if let Some(t) = self.around(at.scope) {
                            let name = self.field(l, "attribute");
                            self.attribute(t, name, short(self.text(r)));
                        }
                    }
                    "attribute" => {
                        let name = self.field(l, "attribute");
                        self.d.patched.insert(name.to_string());
                    }
                    "subscript" => {
                        let of = self.field(l, "value");
                        let index = l.child_by_field_name("subscript");
                        let literal = index
                            .filter(|i| i.kind() == "string")
                            .map(|i| self.text(i).trim_matches(['"', '\'']).to_string());
                        let module = of == "globals()";
                        let on = (of.strip_suffix(".__dict__")).or_else(|| {
                            let of = of.strip_prefix("vars(")?;
                            of.strip_suffix(')')
                        });
                        match (module, on, literal) {
                            (true, _, name) => {
                                self.d.reassigned.insert(name.unwrap_or("*".into()));
                            }
                            (_, Some(_), Some(name)) => {
                                self.d.patched.insert(name);
                            }
                            (_, Some(on), None) => self.remake(on, at),
                            _ => {}
                        }
                    }
                    _ => self.unknown(at.scope, Some(l)),
                }
            }
            "for_statement" => {
                self.unknown(at.scope, n.child_by_field_name("left"));
                down.unsure = true;
            }
            "for_in_clause" => self.unknown(at.scope, n.child_by_field_name("left")),
            "named_expression" => self.unknown(at.scope, n.child_by_field_name("name")),
            "with_item" => down.entered = true,
            "as_pattern" => {
                down.entered = at.entered;
                if let (Some(v), Some(a)) = (n.named_child(0), n.child_by_field_name("alias")) {
                    // `with Client() as c`: what its `__enter__` returns.
                    let value = match short(self.text(v)) {
                        v if at.entered && !v.is_empty() => format!("{v}.__enter__()"),
                        _ => String::new(),
                    };
                    self.variable(at.scope, self.text(a), value);
                }
            }
            "expression_statement" => down.alone = true,
            "augmented_assignment" if self.field(n, "left") == "__all__" => self.list(None),
            "call" => {
                let callee = n.child_by_field_name("function");
                let callee = callee.map(|f| short(self.text(f)));
                let args = n.child_by_field_name("arguments");
                let name = callee.as_deref().unwrap_or("");
                self.replaces(name, args, at);
                self.feeds(name, args);
                if name.starts_with("__all__.") {
                    self.list(None);
                }
                if let Some(on) = name.strip_suffix(".__dict__.update") {
                    self.remake(on, at);
                } else if name == "globals().update" {
                    self.d.reassigned.insert("*".into());
                }
                self.call(n, callee, ANY, self.handed(args, false), at);
            }
            _ => {}
        }
        Some(down)
    }

    /// Notes the names a Python module lists for `import *`: those `value`
    /// writes out, or some that are not known.
    fn list(&mut self, value: Option<Node<'_>>) {
        let names = self.d.listed.get_or_insert_default();
        let value = value.filter(|v| matches!(v.kind(), "list" | "tuple"));
        let Some(value) = value else {
            names.insert(UNREAD.into());
            return;
        };
        let mut w = value.walk();
        for c in value.named_children(&mut w).filter(|c| !c.is_extra()) {
            let text = node_text(c, self.source).trim_matches(['"', '\'']);
            let plain = c.kind() == "string";
            names.insert(if plain { text } else { UNREAD }.to_string());
        }
    }

    /// Notes the parameters that `parametrize("check, x", …)` gives values,
    /// and the fixture that `fixture(name="check")` makes.
    fn feeds(&mut self, callee: &str, args: Option<Node<'_>>) {
        let last = last_word(callee);
        let Some(args) = args.filter(|_| matches!(last, "parametrize" | "fixture")) else {
            return;
        };
        let mut w = args.walk();
        let all: Vec<Node<'_>> = args.named_children(&mut w).collect();
        let named = |name: &str| {
            let mut all = all.iter().filter(|a| a.kind() == "keyword_argument");
            let found = all.find(|a| self.field(**a, "name") == name)?;
            found.child_by_field_name("value")
        };
        let what = match last {
            "fixture" => named("name"),
            _ => named("argnames").or_else(|| all.first().copied()),
        };
        let Some(what) = what else { return };
        let mut names = Vec::new();
        let mut read = matches!(what.kind(), "string" | "list" | "tuple");
        crate::walk::preorder(what, |c, _| {
            read &= matches!(c.kind(), "string" | "list" | "tuple");
            if c.kind() == "string" {
                let names_in = self.text(c).trim_matches(['"', '\'']).split(',');
                names.extend(names_in.map(|n| n.trim().to_string()));
                return Visit::Skip;
            }
            Visit::Descend
        });
        self.d.fed.extend(names);
        // In a decorator of the test itself, a table says no more than that.
        if !read && callee.starts_with("metafunc") {
            self.d.fed.insert("*".into());
        }
    }

    /// An attribute that the code of a type gives its objects.
    fn attribute(&mut self, scope: u32, name: &str, value: String) {
        self.variable(scope, name, value);
        let s = &mut self.d.scopes[scope as usize];
        s.rebound.insert(name.to_string());
    }

    fn python_parameters(&mut self, n: Node<'_>, inner: u32, table: bool) {
        let Some(params) = n.child_by_field_name("parameters") else {
            return;
        };
        let mut w = params.walk();
        let params: Vec<Node<'_>> = params.named_children(&mut w).collect();
        for p in params {
            let name = match p.kind() {
                "identifier" => self.text(p),
                "typed_parameter" => p.named_child(0).map_or("", |c| self.text(c)),
                _ => self.field(p, "name"),
            };
            if matches!(name, "self" | "cls") {
                continue;
            }
            let ty = shown(self.field(p, "type").trim_matches(['"', '\'']));
            let ty = match ty.is_empty() {
                true if table => String::new(),
                false if table => ty,
                _ => format!("{PARAM}{ty}"),
            };
            self.variable(inner, name, ty);
        }
    }

    /// `return LoginPage(page)`, in a function that does not say its type.
    /// `return expect(row).toHaveCount(3)`: it is over when that is awaited.
    /// Playwright's other assertions (`toBe`) are over at once.
    fn waits_first(&mut self, scope: u32, value: Node<'_>) {
        let last = (value.kind() == "call_expression")
            .then(|| value.child_by_field_name("function"))
            .flatten()
            .map_or("", |f| self.field(f, "property"));
        if crate::analyzer::idle::WEB_FIRST.contains(&last)
            && self.text(value).starts_with("expect")
            && let Some(d) = self.body_of.get(&scope)
        {
            self.d.defs[*d as usize].lazy = true;
        }
    }

    fn returned(&mut self, scope: u32, value: Node<'_>) {
        let value = short(self.text(value));
        let Some(d) = self.body_of.get(&scope) else {
            return;
        };
        let d = &mut self.d.defs[*d as usize];
        let known = match d.returns.starts_with(':') && d.returns.len() > 1 {
            true => &mut d.gives_back,
            false => &mut d.returns,
        };
        if known.is_empty() {
            *known = value;
        } else if !known.starts_with(':') && *known != value {
            // More than one thing: none is known.
            *known = ":".into();
        }
    }

    fn javascript(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        let is_function = js_function;
        match n.kind() {
            "class_declaration" | "abstract_class_declaration" | "class" => {
                let name = match n.child_by_field_name("name") {
                    Some(name) => self.text(name),
                    None => at.given.as_deref().unwrap_or(""),
                };
                let mut w = n.walk();
                let heritage = n.children(&mut w).find(|c| c.kind() == "class_heritage");
                let above = heritage
                    .and_then(|c| self.text(c).strip_prefix("extends"))
                    .map(str::trim_start);
                let end = above.and_then(|b| b.find(['{', '<', '(', ' ', '\n']));
                let base = above.map(|b| &b[..end.unwrap_or(b.len())]);
                // `extends mix(Base)`
                let cut = above.zip(end).is_some_and(|(b, i)| b[i..].starts_with('('));
                let bases = base.filter(|_| !cut).map(str::to_string);
                let bases = bases.into_iter().collect();
                let scope = self.open_type(n, name, at, bases);
                self.d.scopes[scope as usize].cut = cut;
                if at.exported {
                    let types = &mut self.d.scopes[0].types;
                    types.entry("default".into()).or_default().push(scope);
                }
                down.scope = scope;
                down.unsure = false;
            }
            "function_declaration"
            | "generator_function_declaration"
            | "function_expression"
            | "function"
            | "generator_function"
            | "arrow_function"
            | "method_definition" => {
                let body = n.child_by_field_name("body");
                let own = n.child_by_field_name("name").map(|c| self.text(c));
                let inner = self.function(n, body, at.scope, at);
                if at.exported
                    && !at.unnamed
                    && let Some(own) = own
                    && let Some(given) = &at.given
                {
                    let def = self.alias(at, own);
                    let id = self.d.defs.len() as u32;
                    self.d.defs.push(def);
                    self.d.exports.insert(given.to_string(), vec![id]);
                }
                let returns = shown(self.field(n, "return_type"));
                let mut w = n.walk();
                let getter = n
                    .children(&mut w)
                    .any(|c| matches!(c.kind(), "get" | "set"));
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                    // Calling it calls what it gives.
                    d.opaque |= getter;
                }
                if own == Some("constructor") {
                    self.constructors.insert(inner);
                }
                if let Some(b) = body.filter(|b| b.kind() != "statement_block") {
                    self.returned(inner, b);
                    self.waits_first(inner, b);
                }
                self.javascript_parameters(n, inner);
                down.scope = inner;
                down.unsure = false;
                down.body = true;
            }
            "return_statement" => {
                if let Some(v) = n.named_child(0) {
                    self.returned(at.scope, v);
                    self.waits_first(at.scope, v);
                    if self.constructors.contains(&at.scope)
                        && let Some(t) = self.around(at.scope)
                    {
                        self.d.scopes[t as usize].hooked = true;
                    }
                }
            }
            "await_expression" => {
                let given = n.named_child(0).map_or("", |c| self.text(c));
                if given.starts_with("expect")
                    && let Some(d) = self.body_of.get(&at.scope)
                {
                    self.d.defs[*d as usize].lazy = true;
                }
            }
            "if_statement" | "try_statement" => down.unsure = true,
            // A block of its own: what it declares is not known outside it.
            "statement_block" if !at.body => down.unsure = true,
            "for_in_statement" => {
                let left = n.child_by_field_name("left");
                // `for (check of all)`
                if n.child_by_field_name("kind").is_none() {
                    self.reassign(at.scope, left);
                }
                self.unknown(at.scope, left);
            }
            "catch_clause" => self.unknown(at.scope, n.child_by_field_name("parameter")),
            // `{ check() {}, ...real }`
            "spread_element" => {
                let s = &mut self.d.scopes[at.scope as usize];
                s.unclear |= s.kind == Kind::Type;
            }
            "computed_property_name" => {
                self.d.scopes[at.scope as usize].unclear = true;
            }
            "field_definition" | "public_field_definition" => {
                let name = n
                    .child_by_field_name("property")
                    .or_else(|| n.child_by_field_name("name"))
                    .map_or("", |c| self.text(c));
                match n.child_by_field_name("value") {
                    Some(v) if is_function(v) => down.given = Some(name.into()),
                    v => {
                        let ty = shown(self.field(n, "type"));
                        let value = match v {
                            Some(v) => declared(ty, short(self.text(v))),
                            None if ty.is_empty() => ty,
                            None => format!("{LATER}{ty}"),
                        };
                        self.variable(at.scope, name, value);
                    }
                }
            }
            "variable_declarator" => {
                let Some(l) = n.child_by_field_name("name") else {
                    return Some(down);
                };
                let name = self.text(l);
                let value = n.child_by_field_name("value");
                // `const {check} = require("./helpers")` is an import.
                if let Some(names) = super::js_names::of_modules(n, self.source) {
                    for of in names.iter().filter(|of| of.path.is_none()) {
                        self.variable(at.scope, of.local, String::new());
                    }
                    return Some(down);
                }
                if l.kind() != "identifier" {
                    let mut names = Vec::new();
                    crate::walk::preorder(l, |c, _| {
                        if matches!(
                            c.kind(),
                            "identifier" | "shorthand_property_identifier_pattern"
                        ) {
                            names.push(self.text(c));
                        }
                        Visit::Descend
                    });
                    for name in names {
                        self.variable(at.scope, name, String::new());
                    }
                    return Some(down);
                }
                if let Some(v) = value.filter(|v| v.kind() == "call_expression") {
                    self.extension(name, v);
                }
                let ty = shown(self.field(n, "type"));
                match value {
                    Some(v) if is_function(v) || v.kind() == "class" => {
                        down.given = Some(name.into());
                    }
                    Some(v) if v.kind() == "object" => {
                        down.given = Some(name.into());
                        self.variable(at.scope, name, format!("{OBJECT}{name}"));
                    }
                    // `price.bind(null, 2)`
                    Some(v) if super::js_names::bound(v, self.source).is_some() => {
                        let of = super::js_names::bound(v, self.source).unwrap_or(v);
                        self.variable(at.scope, name, short(self.text(v)));
                        let def = self.alias(at, self.text(of));
                        self.declare(at.scope, name, def);
                    }
                    Some(v) if matches!(v.kind(), "identifier" | "member_expression") => {
                        let def = self.alias(at, self.text(v));
                        self.declare(at.scope, name, def);
                        let value = if ty.is_empty() {
                            short(self.text(v))
                        } else {
                            ty
                        };
                        let vars = &mut self.d.scopes[at.scope as usize].vars;
                        vars.insert(name.to_string(), value);
                    }
                    Some(v) => {
                        let value = declared(ty, short(self.text(v)));
                        self.variable(at.scope, name, value);
                    }
                    // Without a type as well: `let cart;` in front of a
                    // `beforeEach` that makes one.
                    None => self.variable(at.scope, name, format!("{LATER}{ty}")),
                }
            }
            "object" => {
                // `module.exports = { check, same: other }`.
                if at.exported && at.given.is_none() {
                    self.exported_object(n, at);
                }
                let whole = if at.exported { EXPORTS } else { "" };
                let name = at.given.as_deref().unwrap_or(whole);
                down.scope = self.open(Kind::Type, name, at.scope, Vec::new());
                self.d.scopes[down.scope as usize].unclear = at.unsure;
                let mut w = n.walk();
                let short: Vec<&str> = n
                    .named_children(&mut w)
                    .filter(|c| c.kind() == "shorthand_property_identifier")
                    .map(|c| self.text(c))
                    .collect();
                for name in short {
                    let def = self.alias(at, name);
                    self.declare(down.scope, name, def);
                }
            }
            "pair" => {
                let key = self.field(n, "key").trim_matches(['"', '\'']);
                match n.child_by_field_name("value") {
                    Some(v) if is_function(v) => down.given = Some(key.into()),
                    // `module.exports = { cart: { price() { … } } }`
                    Some(v) if v.kind() == "object" && self.is_exported(at.scope) => {
                        down.given = Some(key.into());
                    }
                    Some(v) if matches!(v.kind(), "identifier" | "member_expression") => {
                        let outer = At {
                            scope: self.d.scopes[at.scope as usize].parent,
                            ..at.clone()
                        };
                        let def = self.alias(&outer, self.text(v));
                        self.declare(at.scope, key, def);
                    }
                    _ => {}
                }
            }
            "assignment_expression" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return Some(down);
                };
                let left = as_written(self.text(l));
                let export = left
                    .strip_prefix("module.exports")
                    .or_else(|| left.strip_prefix("exports"));
                if let Some(name) = export {
                    let name = name.trim_start_matches('.');
                    down.exported = true;
                    let whole = name.is_empty();
                    if is_function(r) || r.kind() == "class" {
                        down.given = Some(if whole { "default" } else { name }.into());
                    } else if r.kind() == "identifier" {
                        self.export(if whole { "default" } else { name }, self.text(r), at);
                    } else if !whole {
                        down.exported = false;
                        // `exports.cart = { price() { … } }`
                        down.given = (r.kind() == "object").then(|| name.into());
                    }
                    // `module.exports = function price(n) { … }`: that name is
                    // known only within it.
                    down.unnamed = whole && r.kind() == "function_expression";
                } else if let Some(name) = left.strip_prefix("this.") {
                    if let Some(t) = self.around(at.scope)
                        && !name.contains('.')
                    {
                        self.attribute(t, name, short(self.text(r)));
                    }
                } else if l.kind() == "member_expression" {
                    let name = self.field(l, "property");
                    self.d.patched.insert(name.to_string());
                } else if l.kind() == "subscript_expression" {
                    let index = l.child_by_field_name("index");
                    match index.map(|i| (i.kind(), self.text(i))) {
                        Some(("string", name)) => {
                            let name = name.trim_matches(['"', '\'', '`']);
                            self.d.patched.insert(name.to_string());
                        }
                        Some(("number", _)) => {}
                        _ => self.remake(self.field(l, "object"), at),
                    }
                } else if matches!(l.kind(), "array_pattern" | "object_pattern") {
                    self.reassign(at.scope, Some(l));
                } else if l.kind() == "identifier" {
                    self.d.reassigned.insert(left.clone());
                    if is_function(r) {
                        // Declared further out: `let check;`.
                        let mut holds = at.scope;
                        for _ in 0..DEEPEST {
                            let s = &self.d.scopes[holds as usize];
                            if holds == 0 || s.vars.contains_key(&left) {
                                break;
                            }
                            holds = s.parent;
                        }
                        down.given = Some(left.into());
                        down.unsure = true;
                        down.into = Some(holds);
                    } else if self.declared_at(at.scope, &left) {
                        // `let cart; test.beforeEach(({ cart: c }) => { cart = c; })`
                        let value = match r.kind() {
                            "identifier" => self.a_fixture(at.scope, self.text(r)),
                            _ => None,
                        };
                        let value = value.unwrap_or_else(|| short(self.text(r)));
                        self.assign(at.scope, &left, value);
                    } else {
                        self.variable(at.scope, &left, short(self.text(r)));
                    }
                }
            }
            "export_statement" => {
                let whole = n
                    .child(1)
                    .is_some_and(|c| c.kind() == "default" || self.text(c) == "default");
                if whole {
                    let what = n
                        .child_by_field_name("value")
                        .or_else(|| n.child_by_field_name("declaration"));
                    match what {
                        Some(v) if v.kind() == "identifier" => {
                            self.export("default", self.text(v), at);
                        }
                        _ => {
                            down.exported = true;
                            down.given = Some("default".into());
                        }
                    }
                } else if n.child_by_field_name("source").is_none() {
                    let mut pairs = Vec::new();
                    crate::walk::preorder(n, |c, depth| {
                        if c.kind() == "export_specifier" {
                            pairs.push((self.field(c, "name"), self.field(c, "alias")));
                        }
                        if depth > 2 {
                            Visit::Skip
                        } else {
                            Visit::Descend
                        }
                    });
                    for (name, alias) in pairs {
                        self.export(if alias.is_empty() { name } else { alias }, name, at);
                    }
                }
            }
            "expression_statement" => down.alone = true,
            "call_expression" => {
                let callee = super::helpers::js_callee(n);
                let callee = callee.map(|f| short(self.text(f)));
                let args = n.child_by_field_name("arguments");
                let name = callee.as_deref().unwrap_or("");
                self.replaces(name, args, at);
                self.callbacks(name, args);
                self.gives(name, args, at.scope);
                self.call(n, callee, ANY, self.handed(args, false), at);
            }
            _ => {}
        }
        Some(down)
    }

    /// Variables that a pattern gives other values.
    fn reassign(&mut self, scope: u32, pattern: Option<Node<'_>>) {
        let Some(pattern) = pattern else { return };
        let mut names = Vec::new();
        crate::walk::preorder(pattern, |c, _| {
            if matches!(
                c.kind(),
                "identifier" | "shorthand_property_identifier_pattern"
            ) {
                names.push(self.text(c));
            }
            Visit::Descend
        });
        for name in names {
            self.assign(scope, name, String::new());
            self.d.reassigned.insert(name.to_string());
        }
    }

    /// `exports.same = check`.
    fn export(&mut self, name: &str, of: &str, at: &At) {
        let def = self.alias(at, of);
        let id = self.d.defs.len() as u32;
        self.d.defs.push(def);
        self.d.exports.insert(name.to_string(), vec![id]);
    }

    fn exported_object(&mut self, object: Node<'_>, at: &At) {
        let mut w = object.walk();
        let kids: Vec<Node<'_>> = object.named_children(&mut w).collect();
        for c in kids {
            match c.kind() {
                "shorthand_property_identifier" => self.export(self.text(c), self.text(c), at),
                "pair" => {
                    let value = c.child_by_field_name("value");
                    if let Some(v) =
                        value.filter(|v| matches!(v.kind(), "identifier" | "member_expression"))
                    {
                        self.export(
                            self.field(c, "key").trim_matches(['"', '\'']),
                            self.text(v),
                            at,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    fn javascript_parameters(&mut self, n: Node<'_>, inner: u32) {
        if let Some(p) = n.child_by_field_name("parameter") {
            self.variable(inner, self.text(p), String::new());
        }
        let Some(params) = n.child_by_field_name("parameters") else {
            return;
        };
        let mut w = params.walk();
        let params: Vec<Node<'_>> = params.named_children(&mut w).collect();
        for p in params {
            let pattern = p.child_by_field_name("pattern").unwrap_or(p);
            if pattern.kind() == "identifier" {
                let ty = shown(self.field(p, "type"));
                let name = self.text(pattern);
                // `constructor(private page: Page)` declares a field too.
                if p.child(0)
                    .is_some_and(|c| matches!(c.kind(), "accessibility_modifier" | "readonly"))
                    && let Some(t) = self.around(inner)
                {
                    self.variable(t, name, ty.clone());
                }
                self.variable(inner, name, ty);
                continue;
            }
            let mut names = Vec::new();
            crate::walk::preorder(pattern, |c, _| {
                if matches!(
                    c.kind(),
                    "identifier" | "shorthand_property_identifier_pattern"
                ) {
                    names.push(self.text(c));
                }
                Visit::Descend
            });
            for name in names {
                self.variable(inner, name, String::new());
            }
        }
    }

    fn java(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        match n.kind() {
            "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration" => {
                let mut w = n.walk();
                let bases = n
                    .children(&mut w)
                    .filter(|c| {
                        matches!(
                            c.kind(),
                            "superclass" | "super_interfaces" | "extends_interfaces"
                        )
                    })
                    .flat_map(|c| supertypes(self.text(c)))
                    .collect();
                down.scope = self.open_type(n, self.field(n, "name"), at, bases);
            }
            "object_creation_expression" => {
                let mut w = n.walk();
                if n.children(&mut w).any(|c| c.kind() == "class_body") {
                    let base = as_written(self.field(n, "type"));
                    down.scope = self.open(Kind::Type, "", at.scope, vec![base]);
                }
            }
            "method_declaration" => {
                let body = n.child_by_field_name("body");
                let inner = self.function(n, body, at.scope, at);
                let returns = shown(self.field(n, "type"));
                let takes = n.child_by_field_name("parameters").map_or((0, ANY), |p| {
                    let least = count_args(Some(p), false);
                    let mut w = p.walk();
                    if p.named_children(&mut w)
                        .any(|c| c.kind() == "spread_parameter")
                    {
                        (least.saturating_sub(1), ANY)
                    } else {
                        (least, least)
                    }
                });
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                    d.takes = takes;
                }
                down.scope = inner;
            }
            "constructor_declaration" => {
                down.scope = self.open(Kind::Function, "", at.scope, Vec::new());
            }
            "field_declaration" | "local_variable_declaration" => {
                let ty = self.field(n, "type");
                let other = self.set_by_others(n);
                let mut w = n.walk();
                let all: Vec<Node<'_>> = n.children_by_field_name("declarator", &mut w).collect();
                for d in all {
                    let value = short(self.field(d, "value"));
                    let ty = if ty == "var" { "" } else { ty };
                    let value = declared(shown(ty), value);
                    let value = format!("{other}{value}");
                    self.variable(at.scope, self.field(d, "name"), value);
                }
            }
            "formal_parameter" | "enhanced_for_statement" => {
                let ty = shown(self.field(n, "type"));
                self.variable(at.scope, self.field(n, "name"), ty);
            }
            "assignment_expression" => {
                let left = self.field(n, "left");
                let left = left.strip_prefix("this.").unwrap_or(left);
                self.assign(at.scope, left, short(self.field(n, "right")));
            }
            "resource" => {
                let ty = match self.field(n, "type") {
                    "var" => short(self.field(n, "value")),
                    ty => shown(ty),
                };
                self.variable(at.scope, self.field(n, "name"), ty);
            }
            "lambda_expression" => {
                let params = n.child_by_field_name("parameters");
                // Those with a type are read as parameters.
                self.unknown(at.scope, params.filter(|p| p.kind() != "formal_parameters"));
            }
            "method_invocation" => {
                let name = self.field(n, "name");
                let callee = match n.child_by_field_name("object") {
                    Some(o) => format!("{}.{name}", receiver_as_written(self.text(o))),
                    None => name.to_string(),
                };
                let given = n.child_by_field_name("arguments");
                let args = count_args(given, false);
                self.call(n, Some(callee), args, self.handed(given, false), at);
            }
            _ => {}
        }
        Some(down)
    }

    /// `?` for a field that something else gives its value, by what is written
    /// on it: `@Mock Page page`.
    fn set_by_others(&mut self, n: Node<'_>) -> &'static str {
        let notes = self.notes(n);
        if self.is_opaque(&notes) { "?" } else { "" }
    }

    fn kotlin(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        let child = |n: Node<'_>, kind: &str| {
            let mut w = n.walk();
            let found = n.children(&mut w).find(|c| c.kind() == kind);
            found.map(|c| (c.start_byte(), c.end_byte()))
        };
        match n.kind() {
            "class_declaration" | "object_declaration" | "object_literal" => {
                let bases = child(n, "delegation_specifiers")
                    .and_then(|(from, to)| self.source.get(from..to))
                    .map(supertypes)
                    .unwrap_or_default();
                let name = self.field(n, "name").trim_matches('`');
                let given = child(n, "delegation_specifiers")
                    .and_then(|(from, to)| self.source.get(from..to))
                    .is_some_and(|d| d.contains(" by "));
                down.scope = self.open_type(n, name, at, bases);
                // `: Checks by real` has the functions of `real`.
                self.d.scopes[down.scope as usize].unclear |= given;
            }
            "if_expression" | "when_expression" | "try_expression" => down.unsure = true,
            "variable_declaration" if !at.declared => {
                let text = self.text(n);
                let (name, ty) = text.split_once(':').unwrap_or((text, ""));
                self.variable(at.scope, name.trim(), shown(ty));
            }
            "function_declaration" => {
                let mut w = n.walk();
                let kids: Vec<Node<'_>> = n.children(&mut w).collect();
                let body = kids.iter().find(|c| c.kind() == "function_body").copied();
                let inner = self.function(n, body, at.scope, at);
                let head = n
                    .child_by_field_name("name")
                    .and_then(|name| self.source.get(n.start_byte()..name.start_byte()))
                    .unwrap_or("");
                let params = kids
                    .iter()
                    .find(|c| c.kind() == "function_value_parameters")
                    .copied();
                // `Robot` in `fun Robot.check()`, `T` in `fun <T> T.check()`.
                let head = head.trim_end();
                let extends = head.strip_suffix('.').map(|h| {
                    let h = h.trim_end_matches(['?', ')', ' ']);
                    let from = match h.ends_with('>') {
                        true => h.find('<').unwrap_or(h.len()),
                        false => h.len(),
                    };
                    let from = h[..from].rfind([' ', '(', '>']).map_or(0, |i| i + 1);
                    as_written(&h[from..])
                });
                let mut takes = (0u8, 0u8);
                let mut gives = String::new();
                if let Some(p) = params {
                    let mut w = p.walk();
                    let all: Vec<Node<'_>> = p.children(&mut w).collect();
                    let mut spread = false;
                    for (i, c) in all.iter().enumerate() {
                        if c.kind() == "parameter_modifiers" {
                            spread |= self.text(*c).contains("vararg");
                        }
                        if c.kind() != "parameter" {
                            continue;
                        }
                        let optional = all.get(i + 1).is_some_and(|c| c.kind() == "=");
                        takes.1 = takes.1.saturating_add(1);
                        takes.0 += u8::from(!optional && !spread);
                        let text = self.text(*c);
                        let (name, ty) = text.split_once(':').unwrap_or((text, ""));
                        if let Some((of, _)) = ty.split_once(".(") {
                            gives = shown(of.trim_start_matches(['(', ' ']));
                        }
                        self.variable(inner, name.trim(), shown(ty));
                    }
                    if spread {
                        takes.1 = ANY;
                    }
                }
                // `: LoginResult`, or `= LoginRobot().apply(f)`.
                let returns = params
                    .and_then(|p| self.source.get(p.end_byte()..n.end_byte()))
                    .map(|rest| {
                        let to = body.map_or(rest.len(), |b| {
                            b.start_byte() - params.map_or(0, |p| p.end_byte())
                        });
                        let ty = rest.get(..to).unwrap_or("").trim();
                        if ty.starts_with(':') {
                            return shown(ty);
                        }
                        let body = rest.get(to..).unwrap_or("").trim();
                        body.strip_prefix('=').map(short).unwrap_or_default()
                    })
                    .unwrap_or_default();
                if let Some(d) = self.last(inner) {
                    d.takes = takes;
                    d.gives = gives;
                    d.returns = returns;
                    d.extends = extends;
                }
                down.scope = inner;
                down.unsure = false;
            }
            "secondary_constructor" | "anonymous_initializer" => {
                down.scope = self.open(Kind::Function, "", at.scope, Vec::new());
            }
            "type_alias" => {
                let of = self.text(n).split_once('=').map_or("", |(_, t)| t);
                let bases: Vec<String> = supertypes(of).into_iter().take(1).collect();
                let name = n.child_by_field_name("type").or_else(|| n.named_child(0));
                let name = name.map_or("", |c| self.text(c));
                let function = of.contains("->");
                let t = self.open(Kind::Type, name, at.scope, bases);
                self.d.scopes[t as usize].unclear = function;
                return None;
            }
            "property_declaration" | "class_parameter" => {
                let other = self.set_by_others(n);
                let mut w = n.walk();
                let kids: Vec<Node<'_>> = n.children(&mut w).collect();
                let equals = kids.iter().position(|c| c.kind() == "=");
                let value = equals
                    .and_then(|i| kids.get(i + 1))
                    .map(|v| short(self.text(*v)))
                    .unwrap_or_default();
                // `by lazy { … }`, a getter: not known.
                let end = match equals.map(|i| kids[i]) {
                    Some(e) => e.start_byte(),
                    None => n.end_byte(),
                };
                let left = self.source.get(n.start_byte()..end).unwrap_or("");
                let left = match equals {
                    Some(_) => left,
                    None => left.lines().next().unwrap_or(""),
                };
                let left = left.split(" by ").next().unwrap_or(left);
                let (left, ty) = left.split_once(':').unwrap_or((left, ""));
                let name = left.split_whitespace().next_back().unwrap_or("");
                let ty = shown(ty);
                let value = declared(ty, value);
                self.variable(at.scope, name, format!("{other}{value}"));
                down.declared = true;
            }
            "assignment" => {
                let (Some(l), Some(r)) = (n.named_child(0), n.named_child(1)) else {
                    return Some(down);
                };
                let left = self.text(l);
                let left = left.strip_prefix("this.").unwrap_or(left);
                self.assign(at.scope, left, short(self.text(r)));
            }
            "lambda_literal" => {
                let bases = at.call.as_deref().unwrap_or_default().to_vec();
                down.scope = self.open(Kind::Lambda, "", at.scope, bases);
                down.call = None;
            }
            "infix_expression" => {
                let (Some(l), Some(op)) = (n.child(0), n.child(1)) else {
                    return Some(down);
                };
                let callee = format!("{}.{}", receiver_as_written(self.text(l)), self.text(op));
                down.call = Some(Rc::new([callee.clone(), String::new()]));
                let mut hands = self.handed(Some(n), false);
                hands.retain(|h| h == LAMBDA);
                self.call(n, Some(callee), 1, hands, at);
            }
            "call_expression" => {
                let callee = crate::analyzer::kotlin::written_callee(n, self.source)
                    .filter(|c| c.len() <= LONGEST);
                let (args, first) = kotlin_args(n);
                let first = first.map(|a| short(self.text(a))).unwrap_or_default();
                // `with(robot) { … }` calls what `with(robot)` is.
                let of = callee.clone().or_else(|| {
                    let c = n.child(0).filter(|c| c.kind() == "call_expression")?;
                    crate::analyzer::kotlin::written_callee(c, self.source)
                        .filter(|c| c.len() <= LONGEST)
                });
                down.call = of.map(|c| Rc::from([c, first]));
                let (from, to) = child(n, "value_arguments").unwrap_or_default();
                let given = (to > 0)
                    .then(|| n.named_descendant_for_byte_range(from, to))
                    .flatten();
                let trailing = child(n, "annotated_lambda").is_some();
                self.call(n, callee, args, self.handed(given, trailing), at);
            }
            // A statement in a lambda is given to nothing.
            "statements" | "block" => down.call = None,
            _ => {}
        }
        Some(down)
    }

    fn csharp(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        match n.kind() {
            "class_declaration"
            | "struct_declaration"
            | "record_declaration"
            | "record_struct_declaration"
            | "interface_declaration" => {
                let mut w = n.walk();
                let bases = n
                    .children(&mut w)
                    .filter(|c| c.kind() == "base_list")
                    .flat_map(|c| supertypes(self.text(c).trim_start_matches(':')))
                    .collect();
                down.scope = self.open_type(n, self.field(n, "name"), at, bases);
                down.unsure = false;
            }
            "preproc_if"
            | "preproc_elif"
            | "preproc_else"
            | "preproc_if_in_attribute_list"
            | "if_statement" => down.unsure = true,
            "assignment_expression" => {
                let left = self.field(n, "left");
                let left = left.strip_prefix("this.").unwrap_or(left);
                self.assign(at.scope, left, short(self.field(n, "right")));
            }
            "foreach_statement" => self.unknown(at.scope, n.child_by_field_name("left")),
            "implicit_parameter" => {}
            "declaration_pattern" | "declaration_expression" => {
                self.variable(at.scope, self.field(n, "name"), String::new());
            }
            "lambda_expression" => {
                let params = n.child_by_field_name("parameters");
                self.unknown(
                    at.scope,
                    params.filter(|p| p.kind() == "implicit_parameter"),
                );
            }
            "method_declaration" | "local_function_statement" => {
                let mut w = n.walk();
                let body = n.child_by_field_name("body").or_else(|| {
                    n.children(&mut w)
                        .find(|c| c.kind() == "arrow_expression_clause")
                });
                let inner = self.function(n, body, at.scope, at);
                let returns = shown(match n.child_by_field_name("returns") {
                    Some(r) => self.text(r),
                    None => self.field(n, "type"),
                });
                let params = n.child_by_field_name("parameters");
                let mut takes = (0u8, 0u8);
                let first = params.and_then(|p| p.named_child(0));
                let extends = first
                    .filter(|_| params.is_some_and(|p| self.text(p).starts_with("(this ")))
                    .map(|p| as_written(self.field(p, "type")));
                if let Some(p) = params {
                    let text = self.text(p);
                    let mut w = p.walk();
                    for c in p.named_children(&mut w).filter(|c| c.kind() == "parameter") {
                        takes.1 = takes.1.saturating_add(1);
                        takes.0 += u8::from(!self.text(c).contains('='));
                    }
                    if text.contains("params ") {
                        takes = (takes.0.saturating_sub(1), ANY);
                    }
                }
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                    d.takes = takes;
                    d.extends = extends;
                }
                down.scope = inner;
            }
            "constructor_declaration" => {
                down.scope = self.open(Kind::Function, "", at.scope, Vec::new());
            }
            "variable_declaration" => {
                let ty = self.field(n, "type");
                let mut w = n.walk();
                let all: Vec<Node<'_>> = n
                    .named_children(&mut w)
                    .filter(|c| c.kind() == "variable_declarator")
                    .collect();
                for d in all {
                    let value = self.text(d).split_once('=').map_or("", |(_, v)| v);
                    let ty = if ty == "var" { "" } else { ty };
                    let value = declared(shown(ty), short(value));
                    self.variable(at.scope, self.field(d, "name"), value);
                }
            }
            "parameter" | "property_declaration" => {
                let ty = shown(self.field(n, "type"));
                self.variable(at.scope, self.field(n, "name"), ty);
            }
            "invocation_expression" => {
                let callee = crate::analyzer::csharp::written_callee(n, self.source);
                let given = n.child_by_field_name("arguments");
                let args = count_args(given, false);
                self.call(n, callee, args, self.handed(given, false), at);
            }
            _ => {}
        }
        Some(down)
    }

    fn ruby(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        match n.kind() {
            "class" | "module" => {
                let Some(name) = n.child_by_field_name("name") else {
                    return Some(down);
                };
                let bases = n
                    .child_by_field_name("superclass")
                    .map(|s| as_written(self.text(s).trim_start_matches('<')))
                    .into_iter()
                    .collect();
                down.scope = self.open_type(n, self.text(name), at, bases);
                down.unsure = false;
            }
            // `class << page`
            "singleton_class" if self.field(n, "value") != "self" => {
                self.blurred.insert(self.field(n, "value"));
                down.scope = self.open(Kind::Type, "", at.scope, Vec::new());
            }
            "if" | "unless" | "case" | "begin" | "if_modifier" | "unless_modifier" | "while"
            | "until" => down.unsure = true,
            "block_parameters" => self.unknown(at.scope, Some(n)),
            "left_assignment_list" => self.unknown(at.scope, Some(n)),
            "method" | "singleton_method" => {
                // `def page.check`
                if n.child_by_field_name("object")
                    .is_some_and(|o| o.kind() != "self")
                {
                    let name = self.field(n, "name");
                    self.d.patched.insert(name.to_string());
                }
                if n.kind() == "singleton_method"
                    && matches!(
                        self.field(n, "name"),
                        "included" | "prepended" | "extended" | "inherited" | "new"
                    )
                    && let Some(t) = self.around(at.scope)
                {
                    self.d.scopes[t as usize].hooked = true;
                }
                let inner = self.function(n, None, at.scope, at);
                if let Some(p) = n.child_by_field_name("parameters") {
                    let mut w = p.walk();
                    let names: Vec<&str> = p
                        .named_children(&mut w)
                        .map(|c| match c.child_by_field_name("name") {
                            Some(name) => self.text(name),
                            None => self.text(c),
                        })
                        .collect();
                    for name in names {
                        self.variable(inner, name, String::new());
                    }
                }
                down.scope = inner;
            }
            "assignment" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return Some(down);
                };
                let name = self.text(l);
                match name.strip_prefix('@') {
                    Some(field) => {
                        let t = self.around(at.scope).unwrap_or(0);
                        self.variable(t, field, short(self.text(r)));
                    }
                    None if l.kind() == "identifier" => {
                        self.variable(at.scope, name, short(self.text(r)));
                    }
                    None => {}
                }
            }
            "call" => {
                let method = self.field(n, "method");
                let receiver = n.child_by_field_name("receiver");
                let block = n.child_by_field_name("block");
                let args = n.child_by_field_name("arguments");
                if matches!(method, "include" | "prepend" | "extend")
                    && receiver.is_none_or(|r| {
                        r.child_count() == 0
                            && !self.text(r).starts_with(|c: char| c.is_uppercase())
                    })
                    && let Some(of) = args
                {
                    let into = if receiver.is_some() { 0 } else { at.scope };
                    let of = self.text(of).trim_matches(['(', ')']);
                    let names: Vec<String> = of.split(',').map(as_written).collect();
                    let s = &mut self.d.scopes[into as usize];
                    // The last one included comes first, and the superclass
                    // after all.
                    s.bases.splice(0..0, names);
                    s.unclear |= method == "prepend";
                    self.d.everywhere |= receiver.is_some();
                }
                let shared = matches!(
                    method,
                    "include_context"
                        | "include_examples"
                        | "it_behaves_like"
                        | "it_should_behave_like"
                );
                if shared {
                    self.d.scopes[at.scope as usize].unclear = true;
                }
                self.replaces(method, args, at);
                self.ruby_remakes(method, receiver, args, at);
                // `let(:page) { LoginPage.new }`.
                if matches!(method, "let" | "let!" | "subject")
                    && let (Some(name), Some(b)) = (args.and_then(|a| a.named_child(0)), block)
                {
                    let made = self.text(b).trim_start_matches(['{', ' ']);
                    let made = made.trim_start_matches("do").trim_end_matches(['}', ' ']);
                    let name = self.text(name).trim_start_matches(':');
                    self.variable(at.scope, name, short(made));
                }
                let callee = crate::analyzer::ruby::written_callee(n, self.source);
                let hands = self.handed(args, block.is_some());
                self.call(n, callee, ANY, hands, at);
                let group = matches!(
                    method,
                    "describe"
                        | "context"
                        | "feature"
                        | "shared_examples"
                        | "shared_examples_for"
                        | "shared_context"
                        | "fdescribe"
                        | "fcontext"
                        | "xdescribe"
                        | "xcontext"
                );
                // `Class.new(Base) do … end`.
                let made = matches!(method, "new" | "define");
                if (group || made || shared) && block.is_some() {
                    down.scope = self.open(Kind::Type, "", at.scope, Vec::new());
                    // What includes a shared group has a say in it.
                    self.d.scopes[down.scope as usize].unclear =
                        made || shared || method.starts_with("shared") || at.unsure;
                    down.unsure = false;
                }
            }
            _ => {}
        }
        Some(down)
    }

    /// Notes a type or an object that a call adds functions to, from outside
    /// or, for a module, to all that include it.
    fn ruby_remakes(
        &mut self,
        method: &str,
        on: Option<Node<'_>>,
        args: Option<Node<'_>>,
        at: &At,
    ) {
        let first = args.and_then(|a| a.named_child(0));
        let method = match method {
            // `Page.send(:prepend, Loud)`
            "send" | "public_send" | "__send__" => {
                first.map_or("", |a| self.text(a).trim_start_matches(':'))
            }
            _ => method,
        };
        let adds = matches!(
            method,
            "include"
                | "prepend"
                | "extend"
                | "class_eval"
                | "class_exec"
                | "module_eval"
                | "instance_eval"
                | "instance_exec"
                | "define_method"
                | "define_singleton_method"
                | "alias_method"
                | "remove_method"
                | "undef_method"
        );
        match on.map(|r| self.text(r)) {
            Some(r) if adds && r.starts_with(char::is_uppercase) => {
                self.d.remade.insert(last_word(r).to_string());
            }
            Some(r) if adds && r != "self" => {
                self.blurred.insert(r);
            }
            _ => {}
        }
        if method == "refine"
            && let Some(of) = first
        {
            self.d.remade.insert(last_word(self.text(of)).to_string());
        }
        if on.is_none()
            && matches!(method, "included" | "prepended" | "extended" | "inherited")
            && let Some(t) = self.around(at.scope)
        {
            self.d.scopes[t as usize].hooked = true;
        }
    }

    fn go(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        let bare = |ty: &str| {
            let ty = ty.trim().trim_start_matches(['*', '&', ' ']);
            ty.split('[').next().unwrap_or(ty).trim().to_string()
        };
        match n.kind() {
            "package_clause" => {
                self.d.clause = self
                    .text(n)
                    .trim_start_matches("package")
                    .trim()
                    .to_string();
            }
            "function_declaration" | "method_declaration" => {
                let owner = match n
                    .child_by_field_name("receiver")
                    .and_then(|r| r.named_child(0))
                {
                    Some(r) => {
                        let ty = bare(self.field(r, "type"));
                        self.type_in(0, &ty)
                    }
                    None => at.scope,
                };
                // Its receiver is a parameter of it.
                let within = At {
                    scope: owner,
                    ..at.clone()
                };
                let inner = self.function(n, n.child_by_field_name("body"), owner, &within);
                // Of several results, the first: `(*Env, error)`.
                let mut result = n.child_by_field_name("result");
                if let Some(first) = result
                    .filter(|r| r.kind() == "parameter_list")
                    .and_then(|r| r.named_child(0))
                {
                    result = first.child_by_field_name("type").or(Some(first));
                }
                let returns = shown(&bare(result.map_or("", |r| self.text(r))));
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                }
                self.go_params(n, inner);
                down.scope = inner;
            }
            "func_literal" => {
                down.scope = self.open(Kind::Function, "", at.scope, Vec::new());
                self.go_params(n, down.scope);
            }
            "type_alias" => {
                let t = self.type_in(at.scope, self.field(n, "name"));
                self.d.scopes[t as usize].bases = vec![bare(self.field(n, "type"))];
                return None;
            }
            "type_spec" => {
                let t = self.type_in(at.scope, self.field(n, "name"));
                let mut bases = Vec::new();
                if let Some(s) = n
                    .child_by_field_name("type")
                    .filter(|t| t.kind() == "struct_type")
                    .and_then(|t| t.named_child(0))
                {
                    let mut w = s.walk();
                    let fields: Vec<Node<'_>> = s.named_children(&mut w).collect();
                    for f in fields {
                        let ty = bare(self.field(f, "type"));
                        let mut w = f.walk();
                        let names: Vec<&str> = f
                            .children_by_field_name("name", &mut w)
                            .map(|c| self.text(c))
                            .collect();
                        // By one name, whatever the file calls the package.
                        let asserter = self.asserters.contains(&ty);
                        let ty = if asserter { ASSERTER.to_string() } else { ty };
                        if names.is_empty() {
                            if asserter {
                                self.variable(t, "Assertions", shown(&ty));
                            }
                            bases.push(ty);
                            continue;
                        }
                        for name in names {
                            self.variable(t, name, shown(&ty));
                        }
                    }
                }
                let suite = self.suite.as_ref().is_some_and(|s| bases.contains(s));
                self.d.scopes[t as usize].suite |= suite;
                self.d.scopes[t as usize].bases = bases;
                down.scope = t;
            }
            "short_var_declaration" | "assignment_statement" => {
                let (Some(l), Some(r)) = (
                    n.child_by_field_name("left"),
                    n.child_by_field_name("right"),
                ) else {
                    return Some(down);
                };
                let list = |n: Node<'_>| {
                    let mut w = n.walk();
                    n.named_children(&mut w)
                        .map(|c| (c.kind() == "identifier", self.text(c).to_string()))
                        .collect::<Vec<_>>()
                };
                let (names, values) = (list(l), list(r));
                // `env, err := testutil.Open(t)`
                let several = values.len() == 1
                    && r.named_child(0)
                        .is_some_and(|v| v.kind() == "call_expression");
                for (i, (plain, name)) in names.iter().enumerate() {
                    if *plain {
                        let value = values
                            .get(i)
                            .filter(|_| several || values.len() == names.len());
                        let value = value.map_or("", |(_, v)| v.trim_start_matches(['&', '*']));
                        if n.kind() == "assignment_statement" {
                            self.assign(at.scope, name, short(value));
                        } else {
                            self.variable(at.scope, name, short(value));
                        }
                    }
                }
            }
            "range_clause" | "receive_statement" => {
                self.unknown(at.scope, n.child_by_field_name("left"));
                // `for _, f := range fs`
                let each = n.child_by_field_name("left").and_then(|l| l.named_child(1));
                if let Some(each) = each
                    && let Some(of) = self.go_param(self.field(n, "right"), at.scope)
                {
                    let name = self.text(each).to_string();
                    self.params.entry(at.scope).or_default().push((name, of));
                }
            }
            "type_switch_statement" => self.unknown(at.scope, n.child_by_field_name("alias")),
            "var_spec" | "parameter_declaration" => {
                let ty = bare(self.field(n, "type"));
                let value = if ty.is_empty() {
                    short(self.field(n, "value").trim_start_matches(['&', '*']))
                } else {
                    shown(&ty)
                };
                let mut w = n.walk();
                let names: Vec<&str> = n
                    .children_by_field_name("name", &mut w)
                    .map(|c| self.text(c))
                    .collect();
                for name in names {
                    self.variable(at.scope, name, value.clone());
                }
            }
            "call_expression" => {
                let callee = super::helpers::go_callee(n, self.source);
                let callee = callee.map(|f| short(self.text(f)));
                let args = n.child_by_field_name("arguments");
                self.go_runs(callee.as_deref().unwrap_or_default(), at.scope);
                if let Some(args) = args {
                    self.go_values(args, callee.as_deref().unwrap_or_default(), at.scope);
                }
                self.call(n, callee, ANY, self.handed(args, false), at);
            }
            "literal_element" => self.go_values(n, "", at.scope),
            _ => {}
        }
        Some(down)
    }

    /// Notes the parameters of a Go function, whose body has the scope `of`.
    fn go_params(&mut self, function: Node<'_>, of: u32) {
        let Some(list) = function.child_by_field_name("parameters") else {
            return;
        };
        let of_def = self.body_of.get(&of).copied();
        let mut all = Vec::new();
        let mut w = list.walk();
        for p in list.named_children(&mut w) {
            let mut w = p.walk();
            for name in p.children_by_field_name("name", &mut w) {
                let at = all.len().min(ANY as usize - 1) as u8;
                // `fs ...func()`: this one and all that follow.
                let to = match p.kind() {
                    "variadic_parameter_declaration" => ANY,
                    _ => at + 1,
                };
                all.push((self.text(name).to_string(), (of_def, at..to)));
            }
        }
        self.params.insert(of, all);
    }

    /// The parameter that `name` is, seen from `scope`.
    fn go_param(&self, name: &str, scope: u32) -> Option<GoParam> {
        let mut at = scope;
        for _ in 0..DEEPEST {
            let mut own = self.params.get(&at).into_iter().flatten().rev();
            if let Some((_, param)) = own.find(|(p, _)| p == name) {
                return Some(param.clone());
            }
            if at == 0 || self.d.scopes[at as usize].vars.contains_key(name) {
                return None;
            }
            at = self.d.scopes[at as usize].parent;
        }
        None
    }

    /// Notes that `name` is called, if it is a parameter.
    fn go_runs(&mut self, name: &str, scope: u32) {
        if let Some((Some(d), places)) = self.go_param(name, scope) {
            self.d.defs[d as usize].runs.extend(places);
        }
    }

    /// Notes what `n`, the arguments of a call or an element of a literal,
    /// names without calling it.
    fn go_values(&mut self, n: Node<'_>, to: &str, scope: u32) {
        let mut w = n.walk();
        let given = n.named_children(&mut w).filter(|c| c.kind() != "comment");
        for (i, v) in given.enumerate().take(ANY as usize) {
            if !is_go_value(v) || to.is_empty() && v.kind() == "identifier" {
                continue;
            }
            // `t.Run("a", f)` calls the `f` that a function was given.
            if to.ends_with(".Run") {
                self.go_runs(self.text(v), scope);
            }
            let span = (v.start_byte() as u32, v.end_byte() as u32);
            let given = (as_written(self.text(v)), to.to_string(), i as u8);
            self.d.values.push((span, scope, given));
        }
    }

    fn rust(&mut self, n: Node<'_>, at: &At, mut down: At) -> Option<At> {
        let bare = |ty: &str| {
            let ty = ty.split('<').next().unwrap_or(ty);
            ty.rsplit("::").next().unwrap_or(ty).trim().to_string()
        };
        match n.kind() {
            "source_file" => {
                self.inside(n, &mut down);
                self.d.scopes[0].builds = down.builds;
            }
            // `mod common;` is a file of its own.
            "mod_item" if n.child_by_field_name("body").is_some() => {
                let notes = self.notes(n);
                down.for_tests |= self.is_for_tests(&notes);
                down.builds = self.builds(at, &notes);
                if let Some(body) = n.child_by_field_name("body") {
                    self.inside(body, &mut down);
                }
                down.scope = self.open(Kind::Module, self.field(n, "name"), at.scope, Vec::new());
                let s = &mut self.d.scopes[down.scope as usize];
                (s.builds, s.under) = (down.builds, under(&notes));
            }
            "use_declaration" => {
                let line = n.start_position().row + 1;
                self.d.uses.insert(line, at.scope);
                let text = as_written(self.field(n, "argument"));
                let s = &mut self.d.scopes[at.scope as usize];
                if text.starts_with("super::*")
                    || text.starts_with("super::{") && text.contains('*')
                {
                    s.bases.push("super".into());
                }
                // Those of the file itself are imports.
                if s.kind == Kind::Module
                    && let Some(path) = text.strip_prefix("super::")
                {
                    let names: Vec<(String, String)> = path
                        .trim_matches(['{', '}'])
                        .split(',')
                        .filter(|p| !p.is_empty() && !p.contains(['*', '{', '}']))
                        .map(|p| {
                            // `as_written` left no space around `as`.
                            let last = p.rsplit("::").next().unwrap_or(p);
                            (last.to_string(), format!("super::{p}"))
                        })
                        .collect();
                    for (name, of) in names {
                        let def = self.alias(at, &of);
                        self.declare(at.scope, &name, def);
                    }
                }
            }
            "type_item" => {
                let t = self.type_in(at.scope, self.field(n, "name"));
                self.d.scopes[t as usize].bases = vec![bare(self.field(n, "type"))];
                return None;
            }
            "impl_item" => {
                let name = bare(self.field(n, "type"));
                let t = self.type_in(at.scope, &name);
                let of = bare(self.field(n, "trait"));
                if !of.is_empty() {
                    self.d.scopes[t as usize].bases.push(of);
                }
                let notes = self.notes(n);
                down.under = under(&notes);
                down.for_tests |= self.is_for_tests(&notes);
                down.builds = self.builds(at, &notes);
                down.scope = t;
            }
            "trait_item" => {
                down.scope = self.type_in(at.scope, self.field(n, "name"));
                let notes = self.notes(n);
                down.for_tests |= self.is_for_tests(&notes);
                down.builds = self.builds(at, &notes);
            }
            "function_item" => {
                let inner = self.function(n, n.child_by_field_name("body"), at.scope, at);
                let ty = self.field(n, "return_type");
                let returns = if ty == "Self" {
                    "self".to_string()
                } else {
                    shown(ty)
                };
                if let Some(d) = self.last(inner) {
                    d.returns = returns;
                    (down.for_tests, down.builds) = (d.for_tests, d.builds);
                }
                down.scope = inner;
                self.d.scopes[inner as usize].builds = down.builds;
            }
            "macro_definition" => {
                let judged = self.judged.remove(&n.start_byte());
                let notes = self.notes(n);
                let def = Def {
                    opaque: self.is_opaque(&notes),
                    for_tests: at.for_tests || self.is_for_tests(&notes),
                    builds: self.builds(at, &notes),
                    under: under(&notes),
                    scope: at.scope,
                    takes: (0, ANY),
                    judged,
                    line: n.start_position().row as u32 + 1,
                    ..Def::default()
                };
                let name = self.field(n, "name");
                let id = self.declare(at.scope, &format!("{name}!"), def);
                // Known at the top of the crate, whatever module it is in.
                if notes.iter().any(|t| t.contains("macro_export")) {
                    let own = self.d.exports.entry(format!("{name}!"));
                    own.or_default().push(id);
                }
                return None;
            }
            "parameter" => {
                let ty = shown(self.field(n, "type"));
                let name = self.field(n, "pattern").trim_start_matches("mut ");
                self.variable(at.scope, name, ty);
            }
            "let_declaration" => {
                let name = self.field(n, "pattern").trim_start_matches("mut ");
                let ty = shown(self.field(n, "type"));
                let value = if ty.is_empty() {
                    short(self.field(n, "value").trim_start_matches(['&', '*']))
                } else {
                    ty
                };
                if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    self.variable(at.scope, name, value);
                } else {
                    self.unknown(at.scope, n.child_by_field_name("pattern"));
                }
            }
            "for_expression" | "let_condition" => {
                self.unknown(at.scope, n.child_by_field_name("pattern"));
            }
            "match_pattern" => self.unknown(at.scope, n.named_child(0)),
            "closure_expression" => {
                self.unknown(at.scope, n.child_by_field_name("parameters"));
            }
            "assignment_expression" => {
                self.assign(
                    at.scope,
                    self.field(n, "left"),
                    short(self.field(n, "right")),
                );
            }
            "expression_statement" => down.alone = true,
            "macro_invocation" => {
                let callee = format!("{}!", as_written(self.field(n, "macro")));
                self.call(n, Some(callee), ANY, Vec::new(), at);
            }
            "call_expression" => {
                let callee = short(self.field(n, "function"));
                let callee = super::helpers::without_turbofish(&callee);
                let args = n.child_by_field_name("arguments");
                self.call(n, Some(callee), ANY, self.handed(args, false), at);
            }
            _ => {}
        }
        Some(down)
    }
}
