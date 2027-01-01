//! Test helpers, from the same file and from the file's package.
//!
//! Real test suites assert through helpers defined next to the tests
//! (`expectSuccess(out, err, t)` in Go, `assert_paths(...)` or a local
//! `eqnice!` macro in Rust) and call setup helpers that return nothing
//! (`wfile(...)`, `mkdirp(...)`). A call to an asserting helper is an
//! assertion whose subject is unknown; a call to a helper with no return
//! value cannot discard a return value.
//!
//! Helpers often live in a sibling file: `assertNoErr` in `cobra_test.go`,
//! `tests/util.rs` in an integration-test tree, `testutil.rs` next to the
//! code it serves. [`package_scope`] says which files share helpers.
//! Within a scope, the helpers of every *peer* file are visible to every
//! member:
//!
//! - **Go**: the `_test.go` files of one directory (one package). Non-test
//!   files are not peers, so a production function that panics is never
//!   mistaken for an assertion helper.
//! - **Rust, under a `tests/` directory**: every `.rs` file of that tree,
//!   which is how integration tests share `tests/common` or `tests/util.rs`.
//! - **Rust, elsewhere**: the crate's `src` tree. Files whose name contains
//!   `test` (`testutil.rs`, `test_helpers.rs`) share every helper; other
//!   files share only their `macro_rules!` macros, which Rust makes visible
//!   crate-wide, so a production function that panics is never taken for
//!   an assertion helper.
//! - **Java**: the test classes of one directory (one package).
//! - **Python**: the test modules and `conftest.py` files of one directory.
//! - **JavaScript/TypeScript**: every file of a test tree (`test/`,
//!   `tests/`, `__tests__/`, `spec/`), and elsewhere the test files of one
//!   directory.
//!
//! A helper that calls an asserting helper asserts too
//! ([`FileHelpers::resolve`]).

use super::defs::{Defs, Judged};
use super::*;
use crate::language::Has;
use std::collections::HashMap;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FileHelpers {
    /// Go: whether a function of the file is made for tests: it takes a test's
    /// handle, or something to fail one through.
    #[serde(default)]
    pub go_harness: bool,
    /// Rust: the functions of the tests that check something by the error
    /// they return (`fn left(n: i64) -> Result<(), String>`), and macros
    /// that return one (`bail!`); one of another file as `::left`.
    #[serde(default)]
    pub by_error: BTreeSet<String>,
    /// Ruby: the constants of the file that hold a number, a list or the
    /// like. Per file, like `foreign`.
    #[serde(default)]
    pub ruby_constants: BTreeSet<String>,
    /// Rust: the modules that a file declares, and what it imports of them.
    /// Per file, like `foreign`.
    #[serde(default)]
    pub rust_modules: BTreeSet<String>,
    /// Non-test functions whose body asserts or fails the test.
    pub asserting: BTreeSet<String>,
    /// Functions declared with no return value, or that return only their
    /// own receiver (fluent Java methods, Rust `&mut Self` builders).
    pub no_return: BTreeSet<String>,
    /// `macro_rules!` macros whose body asserts or panics (Rust).
    pub asserting_macros: BTreeSet<String>,
    /// Functions declared with a return value. A name declared both ways
    /// (overloads, or methods of different classes) is never treated as
    /// returning nothing.
    pub returns_value: BTreeSet<String>,
    /// For helpers not yet known to assert: the names they call. A helper
    /// that calls an asserting helper asserts too ([`FileHelpers::resolve`]).
    pub calls: BTreeMap<String, BTreeSet<String>>,
    /// `Class.method` pairs that a subclass somewhere in the repository
    /// overrides (Python): such a method is a default meant to be replaced,
    /// so a `raise NotImplementedError` body is not a placeholder.
    pub overridden: BTreeSet<String>,
    /// Names this file binds to third-party or standard-library modules
    /// (`import ReactDOM from 'react-dom'`, `import subprocess`): a call
    /// through one (`ReactDOM.render`) is never a call to a helper, whatever
    /// its method is named. Per file, so not merged by [`FileHelpers::extend`].
    pub foreign: BTreeSet<String>,
    /// Variables that hold a value of the language's own library (`List<Integer>
    /// all`): `all.add(1)` is no call of a helper named `add`. Per file, like
    /// `foreign`.
    #[serde(default)]
    pub library_values: BTreeSet<String>,
    /// Callees, exactly as written in this file, that the symbol index
    /// resolved through an import to an asserting definition (`check`,
    /// `h.check`, `testutil.Equal`). Per file, like `foreign`.
    #[serde(default)]
    pub imported_asserting: BTreeSet<String>,
    /// Rust: what the file calls the crates its package depends on
    /// ([`crate::index::FileBindings::crates`]).
    #[serde(default)]
    pub crates: BTreeSet<String>,
    /// Bare names this file imports from a definition the symbol index
    /// proved does not assert: the import rebinds the name, so a
    /// same-named helper of the package scope is not what it calls.
    #[serde(default)]
    pub shadowed: BTreeSet<String>,
    /// Python: the names this file imports from test code. Per file, like
    /// `foreign`.
    #[serde(default)]
    pub of_tests: BTreeSet<String>,
    /// Each non-asserting function's callees exactly as written
    /// (`thing.check`, `h.check`, `check`), for the symbol index, which
    /// must not resolve `thing.check` to a function named `check`. Per
    /// file, like `foreign`.
    #[serde(default)]
    pub call_sites: BTreeMap<String, BTreeSet<String>>,
    /// Go: struct types embedding testify's `suite.Suite`, whose `Test*`
    /// methods are tests.
    #[serde(default)]
    pub go_suites: super::shared::Held<BTreeSet<String>>,
    /// Go: every method as `Type.Method`, so a suite's own methods
    /// (`s.Load()`) are not taken for testify assertions.
    #[serde(default)]
    pub go_methods: BTreeSet<String>,
    /// Go: the fields that hold an assertion object of testify's
    /// (`Suite.req`), and the mocks that a suite's hooks check: see
    /// [`crate::analyzer::decl::note_go_asserters`].
    #[serde(default)]
    pub go_asserters: super::shared::Held<BTreeSet<String>>,
    /// Go types with a `Test…` method. A file that runs a suite of another
    /// file names none of its tests, so this is not looked up by name.
    #[serde(default)]
    pub go_tested: super::shared::Held<BTreeSet<String>>,
    /// Go: the suites without a test, once the package is read: `suite.Run`
    /// passes having run nothing. One has those of what it embeds too, and
    /// for a type of another package these are not known.
    #[serde(skip)]
    pub go_untested: super::shared::Held<BTreeSet<String>>,
    /// Go: the file adds nothing to what its package says of suites.
    #[serde(skip)]
    pub go_settled: bool,
    /// Test helpers that hand back their own receiver (a fluent
    /// `with_x(mut self) -> Self { ..; self }`, `return this`): the value
    /// of a call is the receiver's (CP009). A name also in
    /// `returns_value` for another reason is not one.
    #[serde(default)]
    pub returns_receiver: BTreeSet<String>,
    /// Of those, the ones that take and give back their receiver by value
    /// (Rust `fn tagged(mut self) -> Self`): dropping what one returns
    /// drops the receiver, so the call is not one that returns nothing.
    #[serde(default)]
    pub moves_receiver: BTreeSet<String>,
    /// Test helpers that always raise (Python `raise`, Java and
    /// JavaScript `throw`) whatever they are given: a call to one raises
    /// without running production code.
    #[serde(default)]
    pub throws: BTreeSet<String>,
    /// For each helper, the helpers its body calls unconditionally (as a
    /// statement of the body itself): calling one that always raises
    /// makes the caller always raise ([`FileHelpers::resolve`]).
    #[serde(default)]
    pub uncond_calls: BTreeMap<String, BTreeSet<String>>,
    /// The project's own framework-pack skip and focus names for this
    /// file's language (see [`crate::packs`]). Per file, like `foreign`.
    #[serde(default)]
    pub pack_skips: BTreeSet<String>,
    #[serde(default)]
    pub pack_focus: BTreeSet<String>,
    /// Names (classes, objects, functions, Ruby constants) that the symbol
    /// index resolved, for this file, to definitions in the repository's
    /// production code (Kotlin, C#, Ruby; Go for examples alone). Per file,
    /// like `foreign`.
    #[serde(default)]
    pub production: BTreeSet<String>,
    /// The symbol index ran for this file: `production` is then the whole
    /// set of production names it sees, and any other name is abstained on
    /// rather than guessed from the file alone. Per file.
    #[serde(default)]
    pub production_indexed: bool,
    /// C#: the file uses NUnit, which records a failed assertion as it
    /// throws, so catching the exception does not save the test. Per file.
    #[serde(default)]
    pub records_failures: bool,
    /// JavaScript: the file's runner goes on after `t.skip()` (node:test,
    /// tape, tap, AVA), where Vitest's throws. Per file.
    #[serde(default)]
    pub skip_returns: bool,
    /// JavaScript: the handle a test is given notes a failed assertion and
    /// goes on (tape, tap, AVA, QUnit). That of node:test throws. Per file.
    #[serde(default)]
    pub keeps_failures: bool,
    /// JavaScript: every test of the file fails when it makes no assertion
    /// (`expect.hasAssertions()`, a count set in `beforeEach`, AVA).
    #[serde(default)]
    pub counts_assertions: bool,
    /// Helpers that are functions, not methods of an object: a function of
    /// a module, a static method. `order.validate()` calls none of these.
    #[serde(default)]
    pub free: BTreeSet<String>,
    /// Helpers that are methods (or extension functions) of some object.
    #[serde(default)]
    pub methods: BTreeSet<String>,
    /// Names of objects whose methods check something: JUnit 4's
    /// `ExpectedException` rule and Mockito's `InOrder`; `then(` for
    /// AssertJ's `BDDAssertions.then`.
    #[serde(default)]
    pub checkers: BTreeSet<String>,
    /// Go types passed to testify's `suite.Run`, or built in a test file for
    /// some helper to run; `*` when it is given something whose type is not
    /// read here.
    #[serde(default)]
    pub go_suites_run: super::shared::Held<BTreeSet<String>>,
    /// For each suite type, the tests that build it (`*`: those that run one
    /// of unknown type), under whose names its methods are reported.
    #[serde(default)]
    pub go_suite_entries: super::shared::Held<BTreeMap<String, BTreeSet<String>>>,
    /// Go: the types the test files define.
    #[serde(default)]
    pub go_types: super::shared::Held<BTreeSet<String>>,
    /// Go types by the type they embed.
    #[serde(default)]
    pub go_embedded_in: super::shared::Held<BTreeMap<String, BTreeSet<String>>>,
    /// The package's other files were read too.
    #[serde(default)]
    pub in_package: bool,
    /// Names under which a fixture hands a module of helpers to the tests of
    /// the package.
    #[serde(default)]
    pub handed_modules: BTreeSet<String>,
    /// Names this file imports, through which it may call another module's
    /// functions (`helpers.check(x)`). Per file, like `foreign`.
    #[serde(default)]
    pub modules: BTreeSet<String>,
    /// Tables this file declares outside any function with nothing in them,
    /// and only loops over. Per file, like `foreign`.
    #[serde(default)]
    pub empty_tables: BTreeSet<String>,
    /// What the hooks of this file name that run after a test, read when a
    /// test needs it.
    #[serde(skip)]
    pub names: std::sync::OnceLock<std::collections::HashSet<String>>,
    /// The constants of this file that hold `true` or `false`. Per file, like
    /// `foreign`.
    #[serde(default)]
    pub constants: BTreeMap<String, bool>,
    /// Go: what any file of the package assigns to, which may fill a table
    /// that another one declares.
    pub go_assigned: BTreeSet<String>,
    /// Go: struct fields and variables whose type is one of testify's
    /// (`wantErr assert.ErrorAssertionFunc`): calling one asserts.
    #[serde(default)]
    pub go_checks: BTreeSet<String>,
    /// Rust: which of the libraries whose checks have common names the file
    /// names. Its own, not its package's.
    #[serde(default)]
    pub rust_libs: BTreeSet<String>,
    /// Rust: the project's macros that expand to nothing they are given.
    #[serde(default)]
    pub macros_dropping: BTreeSet<String>,
    /// Python: `async def`s of this file whose name nothing else in it has.
    /// Calling one runs nothing until it is awaited. Per file, with those that
    /// it imports; of a class `Repo.load`. JavaScript: the same. C#: the methods
    /// that give a task ([`crate::analyzer::csharp`]).
    #[serde(default)]
    pub coroutines: BTreeSet<String>,
    /// Python: the functions whose result is used. A file's own are what it
    /// uses; a package's are what other files use of this one. See
    /// [`crate::analyzer::unwritten::used`].
    #[serde(default)]
    pub used: BTreeSet<String>,
    /// Python: classes that are `unittest.TestCase`s and no more, whose
    /// `async` tests nobody awaits.
    #[serde(default)]
    pub plain_cases: BTreeSet<String>,
    /// Python: classes that a test class extends, so that pytest runs what
    /// they have for it.
    pub test_mixins: BTreeSet<String>,
    /// Python: classes that are `TestCase`s by what they extend, though not by
    /// a name: see [`python_test_cases`].
    #[serde(default)]
    pub test_cases: BTreeSet<String>,
    /// Python: classes that change nothing which a test is about, and extend
    /// only such: see [`super::py_base_tests`].
    #[serde(default)]
    pub steady: BTreeSet<String>,
    /// Python: the fixtures that a test here may ask for, and whether one
    /// gives an object of the project: see [`super::py_base_tests::Module`].
    #[serde(default)]
    pub fixtures: BTreeMap<String, bool>,
    /// Where an assertion of this file fails without the test seeing it: in
    /// a promise nobody waits for. Per file.
    #[serde(default)]
    pub lost: Vec<(usize, usize)>,
    /// JavaScript: what the functions of this file do with a failure that a
    /// promise hands them. Per file.
    #[serde(default)]
    pub handlers: crate::analyzer::rejected::Handlers,
    /// Kotlin: the same, if the function named returns a flow. Per file.
    #[serde(default)]
    pub unsettled: Vec<(String, (usize, usize))>,
    /// Kotlin: the functions this file names that return a flow, wherever
    /// they are declared. Per file.
    #[serde(default)]
    pub flows: BTreeSet<String>,
    /// Python: which classes pytest may not collect. Per file.
    #[serde(default)]
    pub collection: crate::analyzer::collected::Collection,
    /// Python: what the names imported from testing libraries stand for.
    /// Per file.
    #[serde(default)]
    pub py_names: super::py_names::Names,
    /// Python: what holds a mock, as it is written (`repo`, `self.repo`).
    /// Per file.
    #[serde(default)]
    pub mocks: BTreeSet<String>,
    /// JavaScript/TypeScript: what the names of assertion modules stand
    /// for, and the calls that check something. Per file.
    #[serde(default)]
    pub js_names: super::js_names::JsNames,
    /// Where a call named like an assertion is credited by its name (Java,
    /// Kotlin, Ruby, and Rust's macros, written `name!`): how each function
    /// defined here can fail a test, as the names of what it calls that
    /// might, or [`BY_ITSELF`].
    #[serde(default)]
    pub fails_by: BTreeMap<String, BTreeSet<String>>,
    /// Of those, the ones that cannot: an `assertPaid` whose body is empty
    /// or commented out checks nothing, whatever its name
    /// ([`FileHelpers::resolve`]).
    #[serde(default)]
    pub hollow: BTreeSet<String>,
    /// Java, Kotlin, C#, Ruby: which type declares each function, to tell a
    /// call to one from a call to a library's of the same name.
    #[serde(default)]
    pub owners: super::owners::Owners,
    /// Go: what a function that is given a test makes, by its name: the
    /// type, after [`CHECKED`](crate::analyzer::decl::CHECKED) when it is a
    /// mock that checks itself as the test ends.
    #[serde(default)]
    pub go_makes: BTreeMap<String, String>,
    /// The classes of the project, for what the tests make of them: those a
    /// file defines, or those the whole project has by the names it uses.
    #[serde(default)]
    pub shapes: super::shapes::Shapes,
    /// Hooks and helpers that skip the test they run for.
    #[serde(default)]
    pub parked: super::shared::Held<crate::analyzer::parked::Parked>,
    /// What this file defines and calls, by scope. Per file, and only until
    /// `calls_to` is worked out from it.
    #[serde(default)]
    pub defs: super::defs::Defs,
    /// The calls of this file that name a function of the project, by where
    /// they are, and what that function does ([`super::nearest`]). Per file.
    #[serde(skip)]
    pub calls_to: super::nearest::Verdicts,
    #[serde(skip)]
    pub splits: super::nearest::Splits,
    /// `calls_to` was worked out from the whole repository.
    #[serde(skip)]
    pub indexed: bool,
    /// How the file's tests are run, where that is known.
    #[serde(skip)]
    pub setup: crate::analyzer::setup::FileSetup,
    /// The calls that the project's framework packs name as assertions. Per
    /// file.
    #[serde(skip)]
    pub pack_checks: BTreeSet<String>,
}

/// In [`FileHelpers::fails_by`]: the function's own code can fail the test.
pub(crate) const BY_ITSELF: &str = "*";

/// A class a Python file defines.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct PyClass {
    pub name: String,
    /// Base-class names, by their last segment; `unittest.TestCase` in full
    /// when the file imports it from there.
    pub bases: Vec<String>,
    pub methods: Vec<String>,
    /// Methods it defines only if something holds: under an `if`, a `try`.
    #[serde(default)]
    pub conditional: Vec<String>,
    /// Decorated, given a metaclass, or derived from an expression: what it
    /// does with its methods is unknown.
    pub opaque: bool,
    /// The names in a base that is an expression (`mixin(Base)`).
    #[serde(default)]
    pub mentions: Vec<String>,
    /// What it sets `__test__` to.
    #[serde(default)]
    pub collected: Option<bool>,
    /// Whoever collects tests may not find it by its name: it is not at the
    /// top of its module, or that deletes the name or gives it to something
    /// else (`del Base`, `Base = None`).
    #[serde(default)]
    pub hidden: bool,
    /// What extends it may run no tests, or others than are written: it has a
    /// decorator or a metaclass, a method that decides about its tests
    /// (`run`), a mark (`pytestmark`), or its module sets something in it
    /// (`Base.__test__ = False`).
    #[serde(default)]
    pub changed: bool,
    /// Bases it takes from another module, and what that is called:
    /// `("ShopCase", "base")` for `from tests.base import ShopCase`.
    #[serde(default)]
    pub from: Vec<(String, String)>,
    /// It and its module change nothing which a test is about.
    #[serde(default)]
    pub steady: bool,
    /// The classes that a set-up or fixture of its module makes objects of.
    #[serde(default)]
    pub makes: BTreeSet<String>,
}

/// The standard library's `TestCase`, in [`PyClass::bases`].
const PLAIN_CASE: &str = "unittest.TestCase";

/// The classes among `classes` that run their tests the way
/// `unittest.TestCase` does: a coroutine a test returns is dropped, never
/// awaited. Any base that is not known to leave that alone (Django's,
/// `IsolatedAsyncioTestCase`, a mixin with its own `run`) rules it out.
pub fn python_plain_cases(classes: &[PyClass]) -> BTreeSet<String> {
    let mut by_name: BTreeMap<&str, Vec<&PyClass>> = BTreeMap::new();
    for c in classes {
        by_name.entry(&c.name).or_default().push(c);
    }
    let own_runner = |c: &PyClass| {
        c.opaque
            || c.methods.iter().any(|m| {
                matches!(
                    m.as_str(),
                    "run" | "__call__" | "__getattribute__" | "__init_subclass__"
                ) || m.starts_with("_call")
            })
    };
    // Classes that change nothing about how tests run, then those of them
    // that come from `TestCase`: both grow until nothing is added.
    let mut inert: BTreeSet<&str> = ["object", "ABC", PLAIN_CASE].into();
    let mut plain: BTreeSet<&str> = [PLAIN_CASE].into();
    // What extends a class is asked about again when more is known of it.
    let mut extends: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in classes {
        for b in &c.bases {
            extends.entry(b).or_default().push(&c.name);
        }
    }
    let mut asked: Vec<&str> = by_name
        .iter()
        .filter(|(_, defs)| !defs.iter().any(|c| own_runner(c)))
        .map(|(name, _)| *name)
        .collect();
    let may: BTreeSet<&str> = asked.iter().copied().collect();
    while let Some(name) = asked.pop() {
        if !may.contains(name) || plain.contains(name) {
            continue;
        }
        let defs = &by_name[name];
        let of = |b: &String, set: &BTreeSet<&str>| set.contains(b.as_str());
        let mut more = false;
        if !inert.contains(name) && defs.iter().all(|c| c.bases.iter().all(|b| of(b, &inert))) {
            more = inert.insert(name);
        }
        if inert.contains(name) && defs.iter().all(|c| c.bases.iter().any(|b| of(b, &plain))) {
            more = plain.insert(name);
        }
        if more {
            asked.extend(extends.get(name).into_iter().flatten());
        }
    }
    plain.remove(PLAIN_CASE);
    plain.into_iter().map(str::to_string).collect()
}

/// How a Python file writes `unittest.TestCase`.
fn python_testcase_names(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        let text = node_text(item, source).trim();
        let local = |n: &str, of: &str| {
            let (name, local) = n.split_once(" as ").unwrap_or((n, n));
            (name.trim() == of).then(|| local.trim().to_string())
        };
        if let Some(names) = text.strip_prefix("import ") {
            for n in names.split(',') {
                out.extend(local(n, "unittest").map(|l| format!("{l}.TestCase")));
            }
        } else if let Some((module, names)) = text
            .strip_prefix("from ")
            .and_then(|r| r.split_once(" import "))
            && matches!(module.trim(), "unittest" | "unittest.case")
        {
            for n in import_list(names).split(',') {
                out.extend(local(n, "TestCase"));
            }
        }
    }
    out
}

/// `require("./helpers")`, `await import("./helpers")`.
fn loads_module(value: &str) -> bool {
    ["require(", "await import(", "import("]
        .iter()
        .any(|c| value.starts_with(c))
}

/// Records which helpers are functions and which are methods, and what the
/// file imports, for [`FileHelpers::reaches`].
pub(crate) fn note_receivers(h: &mut FileHelpers, root: Node<'_>, source: &str) {
    h.empty_tables = crate::analyzer::idle::empty_tables(root, source);
    h.constants = crate::analyzer::inert::constants(root, source);
    let text = |n: Node<'_>| node_text(n, source).trim();
    // `module.exports = { … }`: its object.
    let mut exported = None;
    crate::walk::preorder_with(root, (false, false), |n, &(in_class, importing)| {
        let kind = n.kind();
        if n.child_count() == 0 {
            if importing && n.is_named() {
                // Go's import paths are strings: the package is their last
                // segment.
                let name = text(n).trim_matches(['"', '`']);
                h.modules
                    .insert(name.rsplit('/').next().unwrap_or(name).to_string());
            }
            return Some((in_class, importing));
        }
        let head = |upto: Option<Node<'_>>| {
            let end = upto.map_or(n.start_byte(), |u| u.start_byte());
            source.get(n.start_byte()..end).unwrap_or("")
        };
        let params = n.child_by_field_name("parameters");
        let is_method = match kind {
            "function_item" => Some(params.is_some_and(|p| {
                // `self: Arc<Self>` is an ordinary parameter to the grammar.
                p.named_child(0)
                    .is_some_and(|c| c.kind() == "self_parameter" || text(c).starts_with("self:"))
            })),
            // Kotlin's extension functions name their receiver before the
            // name.
            "function_declaration" => Some(
                in_class
                    || head(n.child_by_field_name("name"))
                        .trim_end()
                        .ends_with('.'),
            ),
            "function_definition" | "method" => Some(in_class),
            "method_definition" => Some(true),
            "method_declaration" => Some(
                n.child_by_field_name("receiver").is_some()
                    || !head(n.child_by_field_name("name"))
                        .split_whitespace()
                        .any(|w| w == "static")
                    // C#'s extension methods.
                    || params.is_some_and(|p| text(p).starts_with("(this ")),
            ),
            _ => None,
        };
        if let (Some(m), Some(name)) = (is_method, n.child_by_field_name("name")) {
            let name = text(name).trim_matches('`').to_string();
            if m {
                h.methods.insert(name);
            } else {
                h.free.insert(name);
            }
        }
        // `app.check = check`, `self.check = check_user`: called through the
        // object from then on. `helpers = require("./helpers")`: a module.
        if matches!(kind, "assignment_expression" | "assignment")
            && let (Some(l), Some(r)) = (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            )
        {
            if text(l).ends_with("exports") {
                exported = Some(r.id());
            }
            let member = l
                .child_by_field_name("property")
                .or_else(|| l.child_by_field_name("attribute"));
            if let Some(m) = member {
                let function = r.kind() == "identifier" || js_function_body(r).is_some();
                if function && !text(l).contains("exports") {
                    h.methods.insert(text(m).to_string());
                }
            } else if l.child_count() == 0 && loads_module(text(r)) {
                h.modules.insert(text(l).to_string());
            }
        }
        // `SimpleNamespace(check_user=check_user)`.
        if kind == "call"
            && n.child_by_field_name("function")
                .is_some_and(|f| text(f).ends_with("Namespace"))
            && let Some(args) = n.child_by_field_name("arguments")
        {
            let mut w = args.walk();
            for a in args.named_children(&mut w) {
                if let (Some(k), Some(v)) = (
                    a.child_by_field_name("name"),
                    a.child_by_field_name("value"),
                ) && v.kind() == "identifier"
                {
                    h.methods.insert(text(k).to_string());
                }
            }
        }
        // A table's `check func(*testing.T)`, a case's `check: fn(i32)`.
        if kind == "field_declaration"
            && let (Some(k), Some(t)) =
                (n.child_by_field_name("name"), n.child_by_field_name("type"))
            && (matches!(t.kind(), "function_type") || text(t).contains("Fn("))
        {
            h.methods.insert(text(k).to_string());
        }
        // Pytest's `@fixture def helpers(): return helper_module` and
        // Playwright's `helpers: async ({}, use) => { await use(module); }`.
        let hands_over = |body: Node<'_>, how: &[&str]| {
            // It comes last, or before a few lines that clean up. One fixture
            // may hold another, so each is read only so far back.
            let t = text(body);
            let from = (t.len().saturating_sub(2_000)..=t.len())
                .find(|&i| t.is_char_boundary(i))
                .unwrap_or(0);
            let t = &t[from..];
            how.iter().any(|w| {
                t.rmatch_indices(w).next().is_some_and(|(i, _)| {
                    let name: String = t[i + w.len()..]
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    h.modules.contains(&name)
                })
            })
        };
        let handed = match kind {
            "decorated_definition"
                if head(n.child_by_field_name("definition")).contains("fixture") =>
            {
                n.child_by_field_name("definition")
                    .filter(|d| {
                        d.child_by_field_name("body")
                            .is_some_and(|b| hands_over(b, &["return ", "yield "]))
                    })
                    .and_then(|d| d.child_by_field_name("name"))
            }
            "pair" => n
                .child_by_field_name("value")
                .and_then(js_function_body)
                .filter(|b| hands_over(*b, &["use("]))
                .and_then(|_| n.child_by_field_name("key")),
            _ => None,
        };
        if let Some(name) = handed {
            h.handed_modules.insert(text(name).to_string());
        }
        match kind {
            // `const f = () => {}`; `exports.f = …`.
            "variable_declarator" => {
                let value = n.child_by_field_name("value");
                if value.and_then(js_function_body).is_some()
                    && let Some(name) = n.child_by_field_name("name")
                {
                    h.free.insert(text(name).to_string());
                }
                // `const helpers = require("./helpers")`.
                if value.is_some_and(|v| {
                    matches!(v.kind(), "call_expression" | "await_expression")
                        && loads_module(text(v))
                }) && let Some(name) = n.child_by_field_name("name")
                {
                    let mut names = vec![name];
                    while let Some(b) = names.pop() {
                        if b.child_count() == 0 {
                            h.modules.insert(text(b).to_string());
                        }
                        let mut w = b.walk();
                        names.extend(b.named_children(&mut w));
                    }
                }
            }
            // `{ check() {}, check: () => {} }`, `return { check }`: called
            // through the object. `module.exports = { check }` is a module.
            "object" => {
                let is_module = exported == Some(n.id());
                let mut w = n.walk();
                for c in n.named_children(&mut w).filter(|_| !is_module) {
                    match c.kind() {
                        "shorthand_property_identifier" => {
                            h.methods.insert(text(c).to_string());
                        }
                        "pair" => {
                            if let Some(k) = c.child_by_field_name("key") {
                                h.methods.insert(text(k).to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
            "field_definition" | "public_field_definition" => {
                if let Some(k) = n
                    .child_by_field_name("property")
                    .or_else(|| n.child_by_field_name("name"))
                {
                    h.methods.insert(text(k).to_string());
                }
            }
            _ => {}
        }
        // A function in a class's method is not one of the class's.
        let in_class = match kind {
            "class_definition" | "class_declaration" | "object_declaration"
            | "companion_object" | "object_literal" | "class" => true,
            // Ruby's `Page = Struct.new(:x) do … end`.
            "call"
                if n.child_by_field_name("block").is_some()
                    && ["Struct.new", "Class.new", "Data.define", "Module.new"]
                        .iter()
                        .any(|c| text(n).starts_with(c)) =>
            {
                true
            }
            // A Ruby module; Python's root node has the same name.
            "module" => n.id() != root.id(),
            "function_definition" | "function_declaration" | "method" => false,
            _ => in_class,
        };
        Some((
            in_class,
            importing || (kind.contains("import") && kind != "import_expression"),
        ))
    });
}

impl FileHelpers {
    /// Whether a Go function handed on by name (`testA` in
    /// `t.Run("a", testA)`, `s.testA`) is a helper that asserts: by the
    /// definition that `value` names, where that is known. One that asserts
    /// counts if it `runs`, or if what it is given to is seen to call it. The
    /// name decides only where that says nothing.
    pub(crate) fn asserts_as_value(&self, name: &str, value: Node<'_>, runs: bool) -> bool {
        match self.verdict(value) {
            Some(v) if !v.asserts || v.fails || runs => v.asserts,
            _ => self.is_asserting_value(name),
        }
    }

    /// The same by its name, which no value may just share.
    fn is_asserting_value(&self, name: &str) -> bool {
        let defined = match name.rsplit_once('.') {
            Some((_, method)) => self.methods.contains(method),
            None => self.free.contains(name),
        };
        defined && self.is_asserting_call(name)
    }

    /// Whether nothing fills this table of the file.
    pub fn is_empty_table(&self, name: &str) -> bool {
        self.empty_tables.contains(name) && !self.go_assigned.contains(name)
    }

    /// Forgets what the functions of these names check, where another of the
    /// name is the one that runs.
    pub(crate) fn leave_out(&mut self, is: impl Fn(&String) -> bool) {
        self.asserting.retain(|n| !is(n));
        self.calls.retain(|n, _| !is(n));
        self.uncond_calls.retain(|n, _| !is(n));
        self.fails_by.retain(|n, _| !is(n));
        self.throws.retain(|n| !is(n));
    }

    /// Adds `other`'s helpers to these.
    pub fn extend(&mut self, other: &FileHelpers) {
        self.asserting.extend(other.asserting.iter().cloned());
        self.no_return.extend(other.no_return.iter().cloned());
        let theirs = other.by_error.iter();
        self.by_error
            .extend(theirs.map(|n| format!("::{}", n.trim_start_matches("::"))));
        self.asserting_macros
            .extend(other.asserting_macros.iter().cloned());
        self.returns_value
            .extend(other.returns_value.iter().cloned());
        self.overridden.extend(other.overridden.iter().cloned());
        // Empty in scope unions; set only on the view one file gets.
        self.imported_asserting
            .extend(other.imported_asserting.iter().cloned());
        self.crates.extend(other.crates.iter().cloned());
        self.shadowed.extend(other.shadowed.iter().cloned());
        self.of_tests.extend(other.of_tests.iter().cloned());
        self.go_suites.join(&other.go_suites);
        self.go_suites_run.join(&other.go_suites_run);
        self.go_suite_entries.join(&other.go_suite_entries);
        self.go_asserters.join(&other.go_asserters);
        self.go_embedded_in.join(&other.go_embedded_in);
        self.go_types.join(&other.go_types);
        self.go_untested.join(&other.go_untested);
        self.go_assigned.extend(other.go_assigned.iter().cloned());
        self.go_checks.extend(other.go_checks.iter().cloned());
        self.macros_dropping
            .extend(other.macros_dropping.iter().cloned());
        self.handed_modules
            .extend(other.handed_modules.iter().cloned());
        let own = |c: &String| {
            let name = c.split('.').next().unwrap_or(c);
            c.starts_with(OTHER) || self.checkers.contains(&format!("{OTHER}{name}"))
        };
        let theirs: Vec<String> = other.checkers.iter().filter(|c| !own(c)).cloned().collect();
        self.checkers.extend(theirs);
        self.go_methods.extend(other.go_methods.iter().cloned());
        self.go_tested.join(&other.go_tested);
        self.returns_receiver
            .extend(other.returns_receiver.iter().cloned());
        self.moves_receiver
            .extend(other.moves_receiver.iter().cloned());
        self.throws.extend(other.throws.iter().cloned());
        self.plain_cases.extend(other.plain_cases.iter().cloned());
        self.test_mixins.extend(other.test_mixins.iter().cloned());
        self.test_cases.extend(other.test_cases.iter().cloned());
        self.steady.extend(other.steady.iter().cloned());
        self.fixtures.extend(other.fixtures.clone());
        self.collection
            .extended
            .extend(other.collection.extended.iter().cloned());
        self.coroutines.extend(other.coroutines.iter().cloned());
        self.used.extend(other.used.iter().cloned());
        self.free.extend(other.free.iter().cloned());
        self.methods.extend(other.methods.iter().cloned());
        self.owners.extend(&other.owners);
        self.parked.join(&other.parked);
        for (name, ty) in &other.go_makes {
            self.go_makes
                .entry(name.clone())
                .or_insert_with(|| ty.clone());
        }
        for (name, ways) in &other.fails_by {
            self.fails_by
                .entry(name.clone())
                .or_default()
                .extend(ways.iter().cloned());
        }
        for (name, callees) in &other.uncond_calls {
            self.uncond_calls
                .entry(name.clone())
                .or_default()
                .extend(callees.iter().cloned());
        }
        self.production.extend(other.production.iter().cloned());
        self.production_indexed |= other.production_indexed;
        for (name, callees) in &other.calls {
            self.calls
                .entry(name.clone())
                .or_default()
                .extend(callees.iter().cloned());
        }
    }

    /// Marks as asserting every helper that calls an asserting helper,
    /// directly or through other helpers, and as always raising every
    /// helper that unconditionally calls one that always raises, up to
    /// [`SUMMARY_DEPTH`] calls deep. Recursion never raises by itself, so
    /// a cycle stays unknown.
    pub fn resolve(&mut self) {
        for _ in 0..SUMMARY_DEPTH {
            let newly: Vec<String> = self
                .uncond_calls
                .iter()
                .filter(|(name, callees)| {
                    !self.throws.contains(*name)
                        && callees
                            .iter()
                            .any(|c| c != *name && self.throws.contains(c))
                })
                .map(|(name, _)| name.clone())
                .collect();
            if newly.is_empty() {
                break;
            }
            self.throws.extend(newly);
        }
        self.owners.settle();
        self.close_go_suites();
        self.drop_hollow();
        // From what asserts to what calls it, and on.
        let mut callers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (name, callees) in &self.calls {
            for c in callees {
                callers.entry(c).or_default().push(name);
            }
        }
        let mut open: Vec<&str> = self
            .asserting
            .iter()
            .map(String::as_str)
            .filter(|n| callers.contains_key(n))
            .collect();
        let mut newly: BTreeSet<String> = BTreeSet::new();
        while let Some(n) = open.pop() {
            for caller in callers.get(n).into_iter().flatten() {
                if !self.asserting.contains(*caller) && newly.insert(caller.to_string()) {
                    open.push(caller);
                }
            }
        }
        self.asserting.extend(newly);
    }

    /// Finds the functions that cannot fail a test, and takes back the
    /// credit of those that seemed to assert only by calling one: what is
    /// left when everything that can fail, directly or through a call, or
    /// calls something not defined here, is taken away.
    fn drop_hollow(&mut self) {
        // From what can fail to what calls it, and on.
        let mut callers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut open: Vec<&str> = Vec::new();
        let mut above = BTreeMap::new();
        for (name, ways) in &self.fails_by {
            for way in ways {
                let callee = if way.ends_with('!') {
                    Some(way.as_str())
                } else {
                    self.owners.own_in(way, &mut above)
                };
                match callee.filter(|c| self.fails_by.contains_key(*c)) {
                    Some(c) => callers.entry(c).or_default().push(name),
                    None => open.push(name),
                }
            }
        }
        let mut fails: BTreeSet<&str> = open.iter().copied().collect();
        while let Some(n) = open.pop() {
            for caller in callers.get(n).into_iter().flatten() {
                if fails.insert(caller) {
                    open.push(caller);
                }
            }
        }
        let hollow = |n: &&String| !fails.contains(n.as_str());
        self.hollow = self.fails_by.keys().filter(hollow).cloned().collect();
        self.asserting = &self.asserting - &self.hollow;
        self.asserting_macros
            .retain(|m| !self.hollow.contains(&format!("{m}!")));
    }

    /// Whether `callee`, named like an assertion, is a function of the
    /// project that checks nothing.
    pub fn is_hollow_call(&self, callee: &str) -> bool {
        !self.hollow.is_empty()
            && !self.imported_asserting.contains(callee)
            && (self.owners.own_in_tests(callee))
                .is_some_and(|n| self.hollow.contains(n) && !self.asserting.contains(n))
    }

    /// Whether a call of this name is worth asking [`Self::is_hollow_call`]
    /// and [`Self::starts_own_chain`] about.
    pub fn may_be_own(&self, name: &str) -> bool {
        self.hollow.contains(name) || self.owners.is_start(name)
    }

    /// Whether `callee` starts a chain on a type of the project
    /// (`assertThat(order)`) without checking anything itself: the chain's
    /// next links do, or nothing does.
    pub fn starts_own_chain(&self, callee: &str) -> bool {
        !self.asserting.contains(base_name(callee)) && self.owners.starts_own_chain(callee)
    }

    /// [`FileHelpers::is_hollow_call`], for a Rust macro.
    pub fn is_hollow_macro(&self, name: &str) -> bool {
        !self.hollow.is_empty() && self.hollow.contains(&format!("{}!", base_name(name)))
    }

    /// Records how a function fails a test (see [`FileHelpers::fails_by`]).
    pub(crate) fn note_ways(&mut self, name: &str, ways: impl IntoIterator<Item = String>) {
        self.fails_by
            .entry(name.to_string())
            .or_default()
            .extend(ways);
    }

    /// [`FileHelpers::note_ways`], for a function of the type `owner` whose
    /// body calls what `summary` says.
    pub(crate) fn note_calls(
        &mut self,
        owner: Option<&String>,
        name: &str,
        summary: &crate::analyzer::common::CallSummary,
    ) {
        let owner = owner.map_or("", String::as_str);
        // `eq(1, x)`, imported from who knows where, may check too.
        let imported = summary.sites.iter().filter(|s| self.owners.imports(s));
        let ways: Vec<String> = (summary.ways.iter())
            .chain(imported)
            .map(|w| match w.as_str() {
                BY_ITSELF => w.clone(),
                _ => self.owners.way(owner, w),
            })
            .collect();
        self.note_ways(name, ways);
    }

    /// Notes that a function whose body calls `sites` returns something: a
    /// caller may check that. One that does nothing but return the object it
    /// is called on (`OrderAssert isPaid() { return this; }`) leaves nothing.
    pub(crate) fn note_returned(
        &mut self,
        name: &str,
        summary: &crate::analyzer::common::CallSummary,
        returns_this: bool,
    ) {
        if !leaves_something(summary, returns_this) {
            return;
        }
        if summary.ways.is_empty() && !returns_this {
            self.owners.note_start(name);
        }
        self.note_ways(name, [BY_ITSELF.to_string()]);
    }

    /// These helpers plus the package's, if any.
    pub fn with_package(mut self, package: Option<&FileHelpers>) -> FileHelpers {
        // Of a file alone it is not known which class a name means.
        self.shapes = package.map(|p| p.shapes.clone()).unwrap_or_default();
        if let Some(p) = package {
            self.extend(p);
            self.in_package = true;
            self.go_settled = self.go_suites.is(&p.go_suites)
                && self.go_tested.is(&p.go_tested)
                && self.go_asserters.is(&p.go_asserters)
                && self.go_embedded_in.is(&p.go_embedded_in);
        }
        self.resolve();
        for (function, span) in std::mem::take(&mut self.unsettled) {
            if package.is_some_and(|p| p.flows.contains(&function)) {
                self.lost.push(span);
            }
        }
        self.lost = crate::analyzer::decl::outermost(std::mem::take(&mut self.lost));
        let mut defs = std::mem::take(&mut self.defs);
        defs.on_some();
        match package {
            Some(p) if p.indexed => {
                self.calls_to = p.calls_to.clone();
                self.splits = p.splits.clone();
                self.pack_checks = p.pack_checks.clone();
                self.indexed = true;
            }
            _ => {
                let by_name = |c: &str| self.is_asserting_call(c);
                (self.calls_to, self.splits) = super::nearest::alone(&defs, &by_name);
            }
        }
        self
    }

    /// What the function that `call` names does, where that is known.
    pub fn verdict(&self, call: Node<'_>) -> Option<super::defs::Verdict> {
        let span = (call.start_byte() as u32, call.end_byte() as u32);
        self.calls_to.get(&span).cloned()
    }

    /// [`FileHelpers::is_asserting_call`], by the definition that the call
    /// names, and by its name only where that is not known.
    pub fn asserts_at(&self, callee: &str, call: Node<'_>) -> bool {
        match self.verdict(call) {
            Some(v) => v.asserts || self.pack_checks.contains(callee.trim()),
            None => self.is_asserting_call(callee),
        }
    }

    /// Whether `n` names a function that checks something, and is given to
    /// what runs it: `this::check` in `orders.forEach(this::check)`.
    pub fn runs_check(&self, n: Node<'_>) -> bool {
        !self.calls_to.is_empty()
            && matches!(
                n.kind(),
                "attribute"
                    | "callable_reference"
                    | "identifier"
                    | "member_access_expression"
                    | "member_expression"
                    | "method_reference"
                    | "navigation_expression"
            )
            && self.verdict(n).is_some_and(|v| v.asserts)
    }

    /// [`FileHelpers::is_hollow_call`], in the same way.
    pub fn hollow_at(&self, callee: &str, call: Node<'_>) -> bool {
        match self.verdict(call) {
            Some(v) => !v.fails && !self.pack_checks.contains(callee.trim()),
            None => self.is_hollow_call(callee),
        }
    }

    /// JavaScript: whether the project itself defines the `assert` or `expect`
    /// that `call`, or the chain it ends, starts with, and left it empty: also
    /// `const assert = require("./fakes")`.
    pub fn emptied(&self, call: Node<'_>) -> bool {
        if self.calls_to.is_empty() {
            return false;
        }
        let empty = |n| self.verdict(n).is_some_and(|v| !v.asserts && !v.fails);
        let mut n = call;
        // Longer than any chain that is written.
        for _ in 0..64 {
            let Some(f) = n.child_by_field_name("function") else {
                return false;
            };
            if f.kind() == "identifier" {
                return empty(n);
            }
            // `expect(x).not.toBe(3)`
            let mut of = f;
            while let Some(o) = of.child_by_field_name("object") {
                of = o;
            }
            match of.kind() {
                "call_expression" => n = of,
                "identifier" => return empty(n),
                _ => return false,
            }
        }
        false
    }

    /// The same for a Rust macro.
    pub fn hollow_macro_at(&self, name: &str, call: Node<'_>) -> bool {
        match self.verdict(call) {
            Some(v) => !v.fails,
            None => self.is_hollow_macro(name),
        }
    }

    /// Whether a Rust macro of the project asserts.
    pub fn macro_asserts_at(&self, name: &str, call: Node<'_>) -> bool {
        match self.verdict(call) {
            Some(v) => v.asserts,
            None => self.asserting_macros.contains(name),
        }
    }

    /// Whether `callee`, in a file that sees the names `bound` and is not
    /// resolved, is credited by its name: as [`Self::is_asserting_call`] is
    /// with the package's helpers, `package`, added.
    pub(crate) fn credits(
        &self,
        package: Option<&FileHelpers>,
        bound: Option<&crate::index::FileBindings>,
        callee: &str,
    ) -> bool {
        if let Some(name) = callee.strip_suffix('!') {
            let mut all = [Some(self), package].into_iter().flatten();
            return rust_assertion_macro(base_name(name)) && !all.any(|h| h.is_hollow_macro(name));
        }
        if let Some(b) = bound {
            if b.shadowed.contains(callee) {
                return false;
            }
            let of = callee.split_once("::").map_or("", |(of, _)| of);
            let library = b.crates.contains(of) && base_name(callee).starts_with("assert_");
            if library || b.asserting.contains(callee) {
                return true;
            }
        }
        if self.is_asserting_call(callee) {
            return true;
        }
        let base = base_name(callee);
        let binding = callee.split_once('.').map_or(callee, |(r, _)| r);
        package.is_some_and(|p| {
            p.asserting.contains(base)
                && (self.methods.contains(base) || p.reaches(callee) || self.reaches(callee))
        }) && !self.foreign.contains(binding.trim().trim_end_matches('?'))
    }

    pub fn is_empty(&self) -> bool {
        self.asserting.is_empty()
            && self.no_return.is_empty()
            && self.asserting_macros.is_empty()
            && self.returns_value.is_empty()
            && self.calls.is_empty()
            && self.overridden.is_empty()
            && self.plain_cases.is_empty()
            && self.test_mixins.is_empty()
            && self.test_cases.is_empty()
            && self.steady.is_empty()
            && self.fixtures.is_empty()
            && self.coroutines.is_empty()
            && self.used.is_empty()
            && self.collection.bare.is_empty()
            && self.collection.extended.is_empty()
            && self.collection.refused.is_empty()
            && self.imported_asserting.is_empty()
            && self.crates.is_empty()
            && self.shadowed.is_empty()
            && self.of_tests.is_empty()
            && self.go_suites.is_empty()
            && self.go_suites_run.is_empty()
            && self.go_assigned.is_empty()
            && self.go_checks.is_empty()
            && self.macros_dropping.is_empty()
            && self.go_embedded_in.is_empty()
            && self.go_types.is_empty()
            && self.go_asserters.is_empty()
            && self.handed_modules.is_empty()
            && self.checkers.is_empty()
            && self.fails_by.is_empty()
            && self.owners.is_empty()
            && self.parked.is_empty()
            && self.go_makes.is_empty()
            && self.go_methods.is_empty()
            && self.returns_receiver.is_empty()
            && self.moves_receiver.is_empty()
            && self.throws.is_empty()
            && self.uncond_calls.is_empty()
            && self.pack_skips.is_empty()
            && self.pack_focus.is_empty()
            && self.production.is_empty()
            && self.free.is_empty()
            && self.methods.is_empty()
            && self.calls_to.is_empty()
            && self.shapes.is_empty()
            && !self.production_indexed
    }

    /// Go: a struct that embeds a suite of its package is one, however many
    /// steps that takes (`type OrderSuite struct{ BaseSuite }`).
    fn close_go_suites(&mut self) {
        if self.go_suites.is_empty() || self.go_settled {
            return;
        }
        let known = self.go_suites.iter().map(String::as_str).collect();
        let suites = self.embedding(known);
        let foreign = |t: &&String| t.contains('.') && *t != "suite.Suite";
        let tested = self.go_tested.iter().map(String::as_str);
        let foreign = self.go_embedded_in.keys().filter(foreign);
        let tested = self.embedding(tested.chain(foreign.map(String::as_str)).collect());
        let own = |t: &BTreeSet<&str>| t.iter().map(|t| t.to_string()).collect::<BTreeSet<_>>();
        let untested = own(&(&suites - &tested));
        if suites.len() > self.go_suites.len() {
            let suites = own(&suites);
            *self.go_suites = suites;
        }
        *self.go_untested = untested;
        if !self.go_asserters.is_empty() {
            let outer = |ty: &str| {
                let all = self.embedding(BTreeSet::from([ty]));
                all.into_iter().map(str::to_string).collect()
            };
            let all = crate::analyzer::decl::close_go_asserters(&self.go_asserters, outer);
            *self.go_asserters = all;
        }
    }

    /// Go: `types` and all that embed one of them.
    fn embedding<'a>(&'a self, mut types: BTreeSet<&'a str>) -> BTreeSet<&'a str> {
        let mut next: Vec<&str> = types.iter().copied().collect();
        while let Some(t) = next.pop() {
            let outer = self.go_embedded_in.get(t).into_iter().flatten();
            next.extend(outer.map(String::as_str).filter(|t| types.insert(t)));
        }
        types
    }

    /// Go: `suite` and the types that have its test `method` from it: those
    /// that embed it, but for what has one of that name itself. The first for
    /// which `enough` holds ends it.
    fn go_heirs(&self, suite: &str, method: &str, mut enough: impl FnMut(&str) -> bool) -> bool {
        // Of two types of one name, in `p` and `p_test`, nothing says which
        // embeds the other's.
        let external = crate::analyzer::decl::EXTERNAL;
        let twice = |t: &str| {
            self.go_types.contains(t) && self.go_types.contains(&format!("{external}{t}"))
        };
        let mut types = vec![suite];
        let mut seen: BTreeSet<&str> = types.iter().copied().collect();
        while let Some(t) = types.pop() {
            if enough(t) {
                return true;
            }
            let outer = self.go_embedded_in.get(t).filter(|_| !twice(t));
            for outer in outer.into_iter().flatten().filter(|t| !twice(t)) {
                if seen.insert(outer) && !self.go_methods.contains(&format!("{outer}.{method}")) {
                    types.push(outer);
                }
            }
        }
        false
    }

    /// Go: the suites that the package runs with the test `method` of
    /// `suite`: that one, and those that have it from there. `None` where a
    /// `suite.Run` does not say which it is given.
    pub fn go_suite_runs(&self, suite: &str, method: &str) -> Option<Vec<String>> {
        let mut run = Vec::new();
        self.go_heirs(suite, method, |t| {
            if self.go_suites_run.contains(t) {
                run.push(t.to_string());
            }
            false
        });
        (!self.go_suites_run.contains("*")).then_some(run)
    }

    /// Go: the names of the tests that run the test `method` of `suite`,
    /// `most` of them: `go test` reports it below these (`TestStore/TestGet`).
    /// One that is no test when none is known to run it.
    pub fn go_suite_runners(&self, suite: &str, method: &str, most: usize) -> Vec<String> {
        let mut tests: BTreeSet<&String> = BTreeSet::new();
        self.go_heirs(suite, method, |t| {
            tests.extend(self.go_suite_entries.get(t).into_iter().flatten());
            tests.len() >= most
        });
        if tests.is_empty() {
            tests.extend(self.go_suite_entries.get("*").into_iter().flatten());
        }
        if tests.is_empty() {
            return vec![format!("({suite})")];
        }
        tests.into_iter().take(most).cloned().collect()
    }

    /// Go: the methods the package's test files declare on testify suite
    /// types (`s.Load()` calls one of these, not a testify assertion).
    pub fn go_suite_methods(&self) -> BTreeSet<String> {
        self.go_methods
            .iter()
            .filter_map(|tm| {
                let (ty, m) = tm.split_once('.')?;
                self.go_suites.contains(ty).then(|| m.to_string())
            })
            .collect()
    }

    /// A call to an asserting helper: by its bare name, through `self`/
    /// `this` or a module path, but never through a binding to another
    /// library (`ReactDOM.render`, `subprocess.run`), whose method only
    /// shares the helper's name.
    pub fn is_asserting_call(&self, callee: &str) -> bool {
        let callee = callee.trim();
        // A name the file rebinds, or imports from a definition that does
        // not assert, is never credited, even if one of its bindings
        // asserts.
        if self.shadowed.contains(callee) {
            return false;
        }
        if self.imported_asserting.contains(callee) || self.is_library_assertion(callee) {
            return true;
        }
        let base = callee.rsplit(['.', ':']).next().unwrap_or(callee);
        if !self.asserting.contains(base) || !self.reaches(callee) {
            return false;
        }
        // The binding the call goes through: the receiver of `x.f()`, or
        // the name itself (`render` imported from a package).
        let binding = callee
            .split_once('.')
            .map_or(callee, |(recv, _)| recv)
            .trim()
            .trim_end_matches('?');
        !self.foreign.contains(binding)
    }

    /// Rust: whether a path leads to a function named as an assertion of a
    /// crate that the package declares as a dependency:
    /// `serde_test::assert_tokens`, `itertools::assert_equal::<_, _>`. What a
    /// name means that no such path says is not known, and it gets no credit.
    /// Whether a call of it checks anything, its arguments say
    /// (`crate::analyzer::rust_own`).
    pub(crate) fn is_library_assertion(&self, callee: &str) -> bool {
        if self.crates.is_empty() {
            return false;
        }
        let path = callee.split("::<").next().unwrap_or(callee);
        let path = path.strip_prefix("::").unwrap_or(path);
        match path.split_once("::") {
            Some((first, rest)) => {
                self.crates.contains(first) && base_name(rest).starts_with("assert_")
            }
            None => self.crates.contains(path) && self.imported_asserting.contains(path),
        }
    }

    /// Whether `callee`, written with a receiver (`order.validate`), can be a
    /// call to a helper of that name: not when the only one is a function
    /// that takes the order (`fn validate(o: &Order)`), whatever file it is
    /// in. A helper not known to be a function is given the benefit.
    pub fn reaches(&self, callee: &str) -> bool {
        let Some((receiver, base)) = callee.rsplit_once('.') else {
            return true;
        };
        let base = base.trim();
        let held = receiver.trim();
        if self
            .library_values
            .contains(held.strip_prefix("this.").unwrap_or(held))
        {
            return false;
        }
        if !self.free.contains(base) || self.methods.contains(base) {
            return true;
        }
        let receiver = receiver.trim().trim_end_matches(['?', '!']).trim();
        matches!(receiver, "self" | "this" | "cls" | "super" | "base")
            // `Checks.validate(order)`, `com.acme.Checks.validate(order)`.
            || receiver
                .rsplit(['.', ':'])
                .next()
                .is_some_and(|r| r.starts_with(|c: char| c.is_uppercase()))
            || receiver.split('.').any(|r| {
                let r = r.trim();
                self.modules.contains(r) || self.handed_modules.contains(r)
            })
    }

    /// A call to a test helper that returns its receiver (see
    /// `returns_receiver`), and that no declaration of the name (here or,
    /// for the typed languages, anywhere in the repository) returns
    /// another value.
    pub fn returns_its_receiver(&self, callee: &str) -> bool {
        let base = callee.rsplit(['.', ':']).next().unwrap_or(callee).trim();
        self.returns_receiver.contains(base)
            && !self.returns_value.contains(base)
            && !self.asserting.contains(base)
    }

    /// A call to a test helper that always raises: by its bare name or
    /// through `self`/`this`, never through a binding to another library.
    pub fn always_raises(&self, callee: &str) -> bool {
        let callee = callee.trim();
        let (binding, base) = match callee.rsplit_once('.') {
            Some((recv, base)) => (Some(recv.trim()), base.trim()),
            None => (None, callee),
        };
        self.throws.contains(base)
            && !self.asserting.contains(base)
            && binding.is_none_or(|b| matches!(b, "self" | "this" | "cls"))
    }

    /// [`FileHelpers::returns_nothing`], where the function that `call` names
    /// may be known to be another than the one that asserts.
    pub fn nothing_at(&self, callee: &str, call: Node<'_>) -> bool {
        match self.verdict(call) {
            Some(v) => !v.asserts && self.declares_nothing(callee),
            None => self.returns_nothing(callee),
        }
    }

    pub fn returns_nothing(&self, callee: &str) -> bool {
        let base = callee.rsplit(['.', ':']).next().unwrap_or(callee);
        !self.asserting.contains(base) && self.declares_nothing(callee)
    }

    /// Whether every function of that name is declared to return nothing.
    pub fn declares_nothing(&self, callee: &str) -> bool {
        let base = callee.rsplit(['.', ':']).next().unwrap_or(callee);
        self.no_return.contains(base)
            && !self.returns_value.contains(base)
            && !self.moves_receiver.contains(base)
    }

    /// Records `name`'s callees as written, for the symbol index.
    pub(crate) fn record_call_sites(&mut self, name: &str, sites: BTreeSet<String>) {
        if !sites.is_empty() && !self.asserting.contains(name) {
            self.call_sites
                .entry(name.to_string())
                .or_default()
                .extend(sites);
        }
    }

    /// Records `name`'s callees, for [`FileHelpers::resolve`].
    pub(crate) fn record_calls(&mut self, name: &str, callees: BTreeSet<String>) {
        if !callees.is_empty() && !self.asserting.contains(name) {
            self.calls
                .entry(name.to_string())
                .or_default()
                .extend(callees);
        }
    }
}

/// Whether a function that returns something leaves its caller anything to
/// check: see [`FileHelpers::note_returned`].
pub(crate) fn leaves_something(
    summary: &crate::analyzer::common::CallSummary,
    returns_this: bool,
) -> bool {
    !returns_this || !summary.sites.iter().all(|s| is_log(s))
}

/// How a call in a helper's body might fail the test: itself, if it sounds
/// as if it could, or [`BY_ITSELF`] when it runs what the test passed in;
/// `None` for one that does not sound as if it could (`println`).
pub(crate) fn way_to_fail(callee: &str) -> Option<String> {
    let lower = base_name(callee).to_ascii_lowercase();
    let sounds = says_it_checks(callee);
    let runs = matches!(
        lower.as_str(),
        // What the test passed in.
        "run" | "accept" | "execute" | "call" | "invoke" | "apply" | "test" | "instance_eval"
        // Ruby: `send(:assert_equal, 1, x)`.
        | "instance_exec" | "send" | "public_send" | "__send__"
        // The run ends, and not well.
        | "exit"
    );
    if runs {
        return Some(BY_ITSELF.to_string());
    }
    sounds.then(|| callee.to_string())
}

/// Whether the name of a function says that it checks something, or fails.
pub(crate) fn says_it_checks(callee: &str) -> bool {
    let lower = base_name(callee).to_ascii_lowercase();
    [
        "assert",
        "refute",
        "verif",
        "check",
        "expect",
        "valid",
        "requir",
        "ensure",
        "fail",
        "must",
        "should",
        "confirm",
        "raise",
        "throw",
        "panic",
        "unwrap",
        "abort",
        "flunk",
        "match",
        "compare",
        "satisf",
        "unreachable",
        "unimplemented",
        "todo",
        "bail",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

/// `System.out.println`, `log.info`, `Console.WriteLine`.
fn is_log(callee: &str) -> bool {
    let (receiver, name) = callee.rsplit_once('.').unwrap_or(("", callee));
    let receiver = base_name(receiver).to_ascii_lowercase();
    matches!(name, "println" | "print" | "printf" | "puts")
        || matches!(receiver.as_str(), "log" | "logger" | "console")
}

/// How many calls deep a summary (always raises) is propagated.
pub const SUMMARY_DEPTH: usize = 8;

/// JavaScript runtime globals: a call through one is never a helper call.
const JS_GLOBALS: &[&str] = &[
    "console",
    "document",
    "window",
    "globalThis",
    "JSON",
    "Math",
    "Object",
    "Array",
    "Promise",
    "Reflect",
    "Number",
    "String",
    "Date",
];

/// Top-level Python standard-library modules (and the test frameworks),
/// whose calls are neither production code nor test helpers.
pub fn is_python_stdlib(top: &str) -> bool {
    matches!(
        top,
        "pytest"
            | "unittest"
            | "mock"
            | "typing"
            | "dataclasses"
            | "os"
            | "sys"
            | "json"
            | "re"
            | "math"
            | "time"
            | "datetime"
            | "pathlib"
            | "collections"
            | "itertools"
            | "functools"
            | "tempfile"
            | "io"
            | "sqlite3"
            | "subprocess"
            | "shutil"
            | "logging"
            | "random"
            | "socket"
            | "threading"
            | "multiprocessing"
            | "asyncio"
            | "urllib"
            | "copy"
            | "pickle"
            | "csv"
            | "glob"
            | "hashlib"
            | "base64"
            | "uuid"
            | "inspect"
            | "textwrap"
            | "contextlib"
            | "warnings"
            | "traceback"
            | "zipfile"
            | "tarfile"
            | "gzip"
            | "configparser"
            | "argparse"
            | "heapq"
            | "bisect"
            | "weakref"
            | "ssl"
            | "shlex"
            | "gc"
    )
}

/// True for a Go call that fails the test: a `testing` failure method on a
/// test receiver (`t.Errorf`, `b.Fatal`, `s.T().FailNow`), testify, Gomega,
/// or `panic`. `err.Error()` is a string conversion, not a failure, so the
/// receiver of the failure methods must look like a `*testing.T`.
/// `tests` are the names of values that embed a `*testing.T`, and after a `!`
/// those that are none, whatever they are called.
pub(crate) fn go_call_fails(
    callee: &str,
    source: &str,
    checks: &BTreeSet<String>,
    tests: &[String],
) -> bool {
    if callee.contains("assert.") || callee.contains("require.") || callee == "panic" {
        return true;
    }
    let fails = callee.rsplit_once('.').is_some_and(|(receiver, method)| {
        matches!(
            method.trim(),
            "Error" | "Errorf" | "Fatal" | "Fatalf" | "Fail" | "FailNow"
        ) && (receiver.ends_with("T()")
            || tests.iter().any(|t| t == receiver)
            || matches!(
                receiver
                    .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next(),
                Some("t" | "b" | "tb" | "f" | "tt" | "T" | "TB")
            ) && !tests.iter().any(|t| t.strip_prefix('!') == Some(receiver)))
    });
    fails
        || crate::analyzer::go::is_library_check(callee, source)
        || is_go_check_value(callee, checks)
}

/// `tt.wantErr(t, err)`: see [`FileHelpers::go_checks`].
pub(crate) fn is_go_check_value(callee: &str, checks: &BTreeSet<String>) -> bool {
    !checks.is_empty() && checks.contains(callee.rsplit('.').next().unwrap_or(callee).trim())
}

/// The type a Go function makes for the test it is given: `Store` of
/// `func NewStore(t *testing.T) *Store`.
fn go_makes(func: Node<'_>, source: &str) -> Option<String> {
    if crate::analyzer::decl::go_testing_names(func.child_by_field_name("parameters")?, source)
        .is_empty()
    {
        // Mockery's takes an interface that has `Cleanup`.
        let given = node_text(func.child_by_field_name("parameters")?, source);
        if !given.contains("TestingT") && !given.contains("Cleanup(") {
            return None;
        }
    }
    let ty = node_text(func.child_by_field_name("result")?, source).trim();
    let ty = ty.trim_start_matches('*');
    let ty = ty.split('[').next().unwrap_or(ty);
    let ty = ty.rsplit('.').next().unwrap_or(ty);
    (!ty.is_empty() && ty.len() <= 200 && ty.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .then(|| ty.to_string())
}

/// The name and the type of a Go method's receiver.
fn go_receiver<'s>(func: Node<'_>, source: &'s str) -> Option<(&'s str, &'s str)> {
    let receiver = func.child_by_field_name("receiver")?.named_child(0)?;
    let name = node_text(receiver.child_by_field_name("name")?, source).trim();
    let ty = node_text(receiver.child_by_field_name("type")?, source).trim();
    let ty = crate::analyzer::decl::go_embedded_name(ty, "").trim();
    Some((name, ty))
}

/// The first parameter of a Go function without a receiver that is a pointer
/// to a type of its package, with that type.
fn go_given_struct<'s>(func: Node<'_>, source: &'s str) -> Option<(&'s str, &'s str)> {
    if func.child_by_field_name("receiver").is_some() {
        return None;
    }
    let list = func.child_by_field_name("parameters")?;
    let mut w = list.walk();
    list.named_children(&mut w).find_map(|p| {
        let ty = p.child_by_field_name("type")?;
        let ty = ty.named_child(0).filter(|_| ty.kind() == "pointer_type")?;
        let name = p.child_by_field_name("name")?;
        (ty.kind() == "type_identifier")
            .then(|| (node_text(name, source).trim(), node_text(ty, source).trim()))
    })
}

/// The receiver and the parameters of a Go function whose type embeds a
/// `*testing.T`.
fn go_carried(func: Node<'_>, source: &str, carriers: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    if carriers.is_empty() {
        return out;
    }
    for list in ["receiver", "parameters"] {
        let Some(list) = func.child_by_field_name(list) else {
            continue;
        };
        let mut w = list.walk();
        for p in list.named_children(&mut w) {
            let carries = p.child_by_field_name("type").is_some_and(|t| {
                carriers.contains(node_text(t, source).trim().trim_start_matches('*'))
            });
            if carries {
                let mut w = p.walk();
                out.extend(
                    p.children_by_field_name("name", &mut w)
                        .map(|n| node_text(n, source).trim().to_string()),
                );
            }
        }
    }
    out
}

/// How a Go type stands for the handle of a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoHandle {
    /// It has a method that only a test has a use for: `Helper()`, `FailNow()`,
    /// `Fatal(...any)`, `Fail()`.
    Sure,
    /// All that it has can be a logger's as well: `Errorf`. It is one where a
    /// call gives it the test's own.
    Small,
}

/// The interfaces that a file declares to fail a test through: the methods
/// are some of a test's, with one that fails it.
/// `type T interface{ Helper(); Errorf(string, ...any) }`
fn go_small_handles<'s>(root: Node<'_>, source: &'s str) -> BTreeMap<&'s str, Option<GoHandle>> {
    let mut out = BTreeMap::new();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        if item.kind() != "type_declaration" {
            continue;
        }
        let mut w = item.walk();
        for spec in item.named_children(&mut w) {
            if let (Some(name), Some(ty)) = (
                spec.child_by_field_name("name"),
                spec.child_by_field_name("type"),
            ) {
                out.insert(node_text(name, source).trim(), go_interface(ty, source));
            }
        }
    }
    out
}

/// What the methods of `testing.TB` and `testing.T` take and give back:
/// `Fail(error)` of a queue of jobs is not the `Fail()` of a test.
fn of_testing(name: &str) -> Option<&'static str> {
    Some(match name {
        "Error" | "Fatal" | "Log" | "Skip" => "(...any)",
        "Errorf" | "Fatalf" | "Logf" | "Skipf" => "(string,...any)",
        "Fail" | "FailNow" | "Helper" | "SkipNow" | "Parallel" => "()",
        "Failed" | "Skipped" => "()bool",
        "Name" | "TempDir" | "ArtifactDir" => "()string",
        "Setenv" | "Attr" => "(string,string)",
        "Chdir" => "(string)",
        "Context" => "()context.Context",
        "Cleanup" => "(func())",
        "Run" => "(string,func(*testing.T))bool",
        "Deadline" => "()(time.Time,bool)",
        "Output" => "()io.Writer",
        _ => return None,
    })
}

/// The types of a method of an interface, without the names of what it takes.
fn go_signature(method: Node<'_>, source: &str) -> String {
    let field = |f: &str| method.child_by_field_name(f);
    let plain = |n: Node<'_>| {
        let text = node_text(n, source).replace("interface{}", "any");
        text.split_whitespace().collect::<String>()
    };
    let mut takes: Vec<String> = Vec::new();
    if let Some(all) = field("parameters") {
        let mut w = all.walk();
        for p in all.named_children(&mut w) {
            let Some(ty) = p.child_by_field_name("type") else {
                continue;
            };
            let more = p.kind() == "variadic_parameter_declaration";
            let ty = format!("{}{}", if more { "..." } else { "" }, plain(ty));
            let mut w = p.walk();
            let names = p.children_by_field_name("name", &mut w).count();
            takes.extend(vec![ty; names.max(1)]);
        }
    }
    let gives = field("result").map_or(String::new(), plain);
    format!("({}){gives}", takes.join(","))
}

/// What an interface that is written out is, by its methods.
fn go_interface(ty: Node<'_>, source: &str) -> Option<GoHandle> {
    if ty.kind() != "interface_type" {
        return None;
    }
    let mut w = ty.walk();
    let (mut fails, mut sure) = (false, false);
    for m in ty.named_children(&mut w).filter(|m| m.kind() != "comment") {
        let name = m.child_by_field_name("name")?;
        let name = node_text(name, source);
        if go_signature(m, source) != of_testing(name)? {
            return None;
        }
        match name {
            "Fatal" | "Fatalf" | "Fail" | "FailNow" => (fails, sure) = (true, true),
            "Helper" => sure = true,
            "Error" | "Errorf" => fails = true,
            _ => {}
        }
    }
    fails.then_some(if sure {
        GoHandle::Sure
    } else {
        GoHandle::Small
    })
}

/// Whether what is of this type is the handle of a test, for a type that is
/// none of `testing`'s: an interface that is written there, or one called as
/// assertion libraries call theirs.
pub(crate) fn go_handle(ty: Node<'_>, source: &str) -> Option<GoHandle> {
    let text = node_text(ty, source).trim();
    match text.rsplit_once('.') {
        Some((_, "TB" | "TestingT" | "TestingTB")) if !text.starts_with('*') => {
            Some(GoHandle::Sure)
        }
        // One of the package's own, which may have no more than `Errorf`, and
        // `money.T`.
        None if matches!(text, "T" | "TB" | "TestingT" | "TestingTB") => Some(GoHandle::Small),
        Some((_, "T")) if !text.starts_with('*') => Some(GoHandle::Small),
        _ => go_interface(ty, source),
    }
}

/// The parameters of a Go function that it can fail a test through and that
/// are of no type of `testing`: those that surely are the handle of one, and
/// the names and places of those that are when a call gives them it. That can
/// be any whose type says nothing: what takes a test's handle and calls its
/// `Errorf` fails that test. And whether the type of one has a name that only a
/// test's handle has.
fn go_given<'s>(
    func: Node<'_>,
    source: &'s str,
    declared: &BTreeMap<&str, Option<GoHandle>>,
) -> (Vec<String>, BTreeMap<&'s str, u8>, bool) {
    let (mut sure, mut small, mut called) = (Vec::new(), BTreeMap::new(), false);
    let Some(list) = func.child_by_field_name("parameters") else {
        return (sure, small, called);
    };
    // `func first[T any](xs T)`
    let generic = func.child_by_field_name("type_parameters");
    let generic = generic.map_or("", |g| node_text(g, source));
    let mut place = 0u8;
    let mut w = list.walk();
    for p in list.named_children(&mut w) {
        let Some(ty) = p.child_by_field_name("type") else {
            continue;
        };
        let text = node_text(ty, source).trim();
        let named = matches!(ty.kind(), "type_identifier" | "qualified_type");
        let other = go_handle(ty, source).is_none() && !declared.contains_key(text);
        let is = match declared.get(text) {
            Some(known) => *known,
            None if text == "T" && !generic.is_empty() => None,
            None => go_handle(ty, source).or(named.then_some(GoHandle::Small)),
        };
        called |= is.is_some()
            && match text {
                // Any type can have this name.
                "T" => declared.contains_key(text),
                _ => matches!(text, "TB" | "TestingT" | "TestingTB"),
            };
        let mut w = p.walk();
        let names = p.children_by_field_name("name", &mut w);
        let before = place;
        for n in names {
            let name = node_text(n, source).trim();
            match is {
                Some(GoHandle::Sure) => sure.push(name.to_string()),
                // `t`, of a type that another file has: its name says enough.
                Some(GoHandle::Small) if named && other && matches!(name, "t" | "tb") => {}
                Some(GoHandle::Small) if place < u8::MAX => {
                    small.insert(name, place);
                }
                _ => {}
            }
            place = place.saturating_add(1);
        }
        if place == before {
            place = place.saturating_add(1);
        }
    }
    (sure, small, called)
}

/// What the calls in a Go function are given: at which places the handle of a
/// test, or one of the function's own `small` parameters.
struct GoPassed<'s> {
    /// Where a name stands that is a handle, or that was made from one, in
    /// order.
    handles: Vec<usize>,
    small: Vec<(usize, u8)>,
    calls: Vec<GoCall<'s>>,
}

struct GoCall<'s> {
    span: (usize, usize),
    callee: &'s str,
    args: Vec<(usize, usize)>,
}

impl<'s> GoPassed<'s> {
    fn read(func: Node<'_>, source: &'s str, sure: &[String], small: &BTreeMap<&str, u8>) -> Self {
        let testing = crate::analyzer::decl::go_testing_names(func, source);
        let mut known: BTreeSet<String> = testing.into_iter().chain(sure.iter().cloned()).collect();
        let mut out = GoPassed {
            handles: Vec::new(),
            small: Vec::new(),
            calls: Vec::new(),
        };
        crate::walk::preorder(func, |n, _| {
            let text = |n: Node<'_>| source.get(n.start_byte()..n.end_byte()).unwrap_or("");
            match n.kind() {
                "call_expression" => {
                    let args = n.child_by_field_name("arguments");
                    let mut w = n.walk();
                    let args = args.map_or(Vec::new(), |a| {
                        let of = a.named_children(&mut w).filter(|c| c.kind() != "comment");
                        of.map(|c| (c.start_byte(), c.end_byte())).collect()
                    });
                    let callee = go_callee(n, source).map_or("", text);
                    // `s.T()`, `GinkgoT()`
                    if callee.ends_with(".T") || callee.ends_with("GinkgoT") {
                        out.handles.push(n.start_byte());
                    }
                    out.calls.push(GoCall {
                        span: (n.start_byte(), n.end_byte()),
                        callee,
                        args,
                    });
                }
                "identifier" => {
                    let name = text(n);
                    if known.contains(name) {
                        out.handles.push(n.start_byte());
                    } else if let Some(p) = small.get(name) {
                        out.small.push((n.start_byte(), *p));
                    }
                }
                // `c.t`, `k.tb`: where a type keeps it.
                "field_identifier" if matches!(text(n), "t" | "tb" | "T" | "TB") => {
                    out.handles.push(n.start_byte());
                }
                _ => {}
            }
            // `rec := &wrap{t}`
            let made = match n.kind() {
                "short_var_declaration" | "assignment_statement" => ("left", "right"),
                "var_spec" => ("name", "value"),
                _ => return crate::walk::Visit::Descend,
            };
            let (left, right) = (n.child_by_field_name(made.0), n.child_by_field_name(made.1));
            if let Some((left, right)) = left.zip(right)
                && right.end_byte() - right.start_byte() < 2_000
                && has_name(right, source, &|w| known.contains(w) || w == "T")
            {
                let mut w = left.walk();
                let names = left.named_children(&mut w).chain([left]);
                let names = names.filter(|c| c.kind() == "identifier");
                known.extend(names.map(|c| text(c).to_string()));
            }
            crate::walk::Visit::Descend
        });
        out.handles.sort_unstable();
        out.small.sort_unstable();
        out
    }

    /// The places at which each call is given the test's handle.
    fn handed(&self) -> impl Iterator<Item = ((u32, u32), Vec<u8>)> + '_ {
        self.calls.iter().filter_map(|c| {
            let all = c.args.iter().zip(0..u8::MAX);
            let at = |a: &(usize, usize)| self.handles.partition_point(|h| *h < a.0);
            let places: Vec<u8> = all
                .filter(|(a, _)| self.handles.get(at(a)).is_some_and(|h| *h < a.1))
                .map(|(_, p)| p)
                .collect();
            let span = (c.span.0 as u32, c.span.1 as u32);
            (!places.is_empty()).then_some((span, places))
        })
    }

    /// [`Judged::passes`].
    fn passes(&self) -> BTreeSet<(String, u8, Option<u8>)> {
        let mut out = BTreeSet::new();
        for c in &self.calls {
            for (a, p) in c.args.iter().zip(0..u8::MAX) {
                let from = self.handles.partition_point(|h| *h < a.0);
                if self.handles.get(from).is_some_and(|h| *h < a.1) {
                    out.insert((as_written(c.callee), p, None));
                }
                let from = self.small.partition_point(|(h, _)| *h < a.0);
                if let Some((h, own)) = self.small.get(from)
                    && *h < a.1
                {
                    out.insert((as_written(c.callee), p, Some(*own)));
                }
            }
        }
        out
    }
}

/// Whether one of the names in a small part of a file is one of these.
fn has_name(n: Node<'_>, source: &str, is: &dyn Fn(&str) -> bool) -> bool {
    let mut found = false;
    crate::walk::preorder(n, |c, _| {
        let named = matches!(c.kind(), "identifier" | "field_identifier");
        found |= named && is(node_text(c, source).trim());
        match found {
            true => crate::walk::Visit::Stop,
            false => crate::walk::Visit::Descend,
        }
    });
    found
}

/// Whether a call fails a test through one of these names: `l.Errorf(…)`,
/// `assert.Equal(l, 3, n)`. With `own`, `assert` is a variable, and what it is
/// given first is no handle.
fn go_fails_by(
    call: Node<'_>,
    callee: &str,
    source: &str,
    small: &BTreeMap<&str, u8>,
    own: bool,
) -> bool {
    let first = || {
        let args = call.child_by_field_name("arguments")?;
        Some(node_text(args.named_child(0)?, source).trim())
    };
    match callee.rsplit_once('.') {
        Some(("assert" | "require", _)) => !own && first().is_some_and(|a| small.contains_key(a)),
        Some((of, "Error" | "Errorf" | "Fatal" | "Fatalf" | "Fail" | "FailNow")) => {
            small.contains_key(of)
        }
        _ => false,
    }
}

/// The variables of the package that a file may fill: what it assigns to,
/// and whatever it takes the address of (`json.Unmarshal(b, &cases)`,
/// `p := &cases`). Not a function's own variable of that name.
fn go_filled(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let name = |n: Node<'_>| {
        node_text(n, source)
            .split(['[', '.'])
            .next()
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let mut filled = BTreeSet::new();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        let function = matches!(item.kind(), "function_declaration" | "method_declaration");
        let mut own: BTreeSet<String> = BTreeSet::new();
        crate::walk::preorder(item, |n, _| {
            match n.kind() {
                "short_var_declaration" | "range_clause" => {
                    if let Some(left) = n.child_by_field_name("left")
                        && (n.kind() == "short_var_declaration"
                            || source
                                .get(left.end_byte()..n.end_byte())
                                .is_some_and(|r| r.trim_start().starts_with(":=")))
                    {
                        let mut w = left.walk();
                        own.extend(left.named_children(&mut w).map(name));
                    }
                }
                "parameter_declaration" | "var_spec" if function => {
                    let mut w = n.walk();
                    own.extend(n.children_by_field_name("name", &mut w).map(name));
                }
                "assignment_statement" => {
                    if let Some(left) = n.child_by_field_name("left") {
                        let mut w = left.walk();
                        filled.extend(
                            left.named_children(&mut w)
                                .map(name)
                                .filter(|l| !own.contains(l)),
                        );
                    }
                }
                "unary_expression" => {
                    let text = node_text(n, source);
                    if let Some(of) = n
                        .child_by_field_name("operand")
                        .filter(|o| o.kind() == "identifier" && text.starts_with('&'))
                        .map(name)
                        && !own.contains(&of)
                    {
                        filled.insert(of);
                    }
                }
                _ => {}
            }
            crate::walk::Visit::Descend
        });
    }
    filled
}

/// The variables, parameters and struct fields that a Go file declares as
/// one of testify's function types (`wantErr assert.ErrorAssertionFunc`).
fn go_check_values(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut checks = BTreeSet::new();
    if !source.contains("AssertionFunc") {
        return checks;
    }
    crate::walk::preorder(root, |n, _| {
        if matches!(
            n.kind(),
            "field_declaration" | "parameter_declaration" | "var_spec"
        ) && n.child_by_field_name("type").is_some_and(|t| {
            matches!(
                node_text(t, source).split_once('.'),
                Some((
                    "assert" | "require",
                    "ErrorAssertionFunc"
                        | "ComparisonAssertionFunc"
                        | "ValueAssertionFunc"
                        | "BoolAssertionFunc"
                        | "PanicAssertionFunc"
                ))
            )
        }) {
            let mut w = n.walk();
            checks.extend(
                n.children_by_field_name("name", &mut w)
                    .map(|name| node_text(name, source).to_string()),
            );
        }
        crate::walk::Visit::Descend
    });
    checks
}

/// What a Go call calls, without its type arguments: `same` of
/// `same[int](t, a, b)`. An element of a table (`checks[name](t)`) reads the
/// same but for what is in the brackets.
pub(crate) fn go_callee<'t>(call: Node<'t>, source: &str) -> Option<Node<'t>> {
    let f = call.child_by_field_name("function")?;
    if f.kind() != "index_expression" {
        return Some(f);
    }
    let of = f.child_by_field_name("index")?;
    let is_type = match of.kind() {
        "identifier" => matches!(
            node_text(of, source),
            "any"
                | "bool"
                | "byte"
                | "error"
                | "rune"
                | "string"
                | "uintptr"
                | "complex64"
                | "complex128"
                | "float32"
                | "float64"
                | "int"
                | "int8"
                | "int16"
                | "int32"
                | "int64"
                | "uint"
                | "uint8"
                | "uint16"
                | "uint32"
                | "uint64"
        ),
        // `same[time.Duration]`
        "selector_expression" => node_text(of, source)
            .rsplit('.')
            .next()
            .is_some_and(|t| t.starts_with(char::is_uppercase)),
        _ => false,
    };
    match is_type {
        true => f.child_by_field_name("operand"),
        false => Some(f),
    }
}

/// Collects Go helpers from a parsed `_test.go` file.
pub fn go_file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let _names = crate::analyzer::decl::GoAliases::of(source);
    let mut h = FileHelpers::default();
    *h.go_suites = crate::analyzer::decl::go_suite_types(root, source);
    crate::analyzer::decl::note_go_suites_run(&mut h, root, source);
    let none = FileHelpers {
        constants: crate::analyzer::inert::constants(root, source),
        ..FileHelpers::default()
    };
    let mut w = root.walk();
    let bodies = root
        .named_children(&mut w)
        .filter(|n| matches!(n.kind(), "function_declaration" | "method_declaration"))
        .filter_map(|n| n.child_by_field_name("body"))
        .collect();
    let reach =
        crate::analyzer::inert::Reach::new(bodies, source, super::assertion::Family::Go, &none);
    h.go_assigned = go_filled(root, source);
    h.go_checks = go_check_values(root, source);
    crate::analyzer::decl::note_go_asserters(&mut h, root, source, &|n| reach.counts(n));
    crate::analyzer::decl::note_go_odd_fields(&mut h, root, source);
    let carriers = crate::analyzer::decl::go_carriers(&h);
    let small = go_small_handles(root, source);
    h.go_harness = !crate::analyzer::decl::go_testing_names(root, source).is_empty();
    let mut judged = BTreeMap::new();
    let mut handed: HashMap<(u32, u32), Vec<u8>> = HashMap::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if matches!(n.kind(), "function_declaration" | "method_declaration")
            && let Some(name) = n.child_by_field_name("name")
        {
            let name = node_text(name, source).trim().to_string();
            let mut tests = go_carried(n, source, &carriers);
            tests.extend(crate::analyzer::decl::go_helper_handles(n, source));
            let (given, small, called) = go_given(n, source, &small);
            h.go_harness |= !given.is_empty() || called;
            tests.extend(given);
            let passed = GoPassed::read(n, source, &tests, &small);
            handed.extend(passed.handed());
            if let Some(ty) = n
                .child_by_field_name("receiver")
                .and_then(|r| r.named_child(0))
                .and_then(|d| d.child_by_field_name("type"))
            {
                let ty: String = node_text(ty, source)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                let ty = crate::analyzer::decl::go_embedded_name(&ty, "");
                h.go_methods.insert(format!("{ty}.{name}"));
                if name.starts_with("Test") {
                    h.go_tested.insert(ty.to_string());
                }
            }
            // Whoever calls a `Test…` runs what it checks, be it a helper
            // (`storetest.TestStore(t, NewMem())`) or another test. That needs
            // the definition: by its name alone, `client.TestConnection()` of
            // the code would be the test of that name.
            let by_name = !name.starts_with("Test");
            if n.child_by_field_name("result").is_none() {
                h.no_return.insert(name.clone());
            } else {
                h.returns_value.insert(name.clone());
            }
            if let Some(body) = n.child_by_field_name("body") {
                // `func holds(s *PaySuite) { s.Equal(6, left()) }`, where
                // the type has to be said.
                let given_suite = go_given_struct(n, source);
                let of_suite = given_suite.map_or("", |(_, ty)| ty);
                let suite = go_receiver(n, source).or(given_suite);
                // `m.AssertExpectations(t)` checks what the test expects
                // of the mock, which may be nothing.
                if let Some(ty) = go_makes(n, source) {
                    let checks = |c: Node<'_>| {
                        c.child_by_field_name("function")
                            .and_then(|f| f.child_by_field_name("field"))
                            .is_some_and(|f| node_text(f, source) == "AssertExpectations")
                    };
                    let mut checked = false;
                    crate::walk::preorder(body, |c, _| {
                        checked |= c.kind() == "call_expression" && checks(c);
                        match checked {
                            true => crate::walk::Visit::Stop,
                            false => crate::walk::Visit::Descend,
                        }
                    });
                    let mark = if checked {
                        crate::analyzer::decl::CHECKED
                    } else {
                        ""
                    };
                    h.go_makes.insert(name.clone(), format!("{mark}{ty}"));
                }
                let checks_mock = |callee: &str| {
                    callee.rsplit_once('.').is_some_and(|(_, m)| {
                        crate::analyzer::decl::GO_MOCK_CHECKS.contains(&m)
                            && !m.starts_with("AssertExpectations")
                    })
                };
                // `assert := assert.New(t)`
                let text = node_text(body, source);
                let own_assert = ["assert :=", "assert =", "require :=", "require ="]
                    .iter()
                    .any(|w| !small.is_empty() && text.contains(w));
                let asserts = |by_small: bool, within: &dyn Fn(Node<'_>) -> bool| {
                    let is = |c: Node<'_>| {
                        c.kind() == "call_expression"
                            && within(c)
                            && go_callee(c, source).is_some_and(|f| {
                                let callee = node_text(f, source).trim();
                                if go_fails_by(c, callee, source, &small, own_assert) {
                                    return by_small;
                                }
                                checks_mock(callee)
                                    || go_call_fails(callee, source, &h.go_checks, &tests)
                            })
                            && reach.counts(c)
                    };
                    // A function literal in it runs as part of it
                    // (`t.Run(name, func(t *testing.T) { .. })`).
                    let family = super::assertion::Family::Go;
                    asserts_beyond_tautology(body, source, family, &is, &|_| true)
                };
                let given = super::given_back::given(body, source, false);
                let (later, returns) = (given.closures, given.calls);
                let first = (!later.is_empty()).then(|| {
                    let mut calls = BTreeSet::new();
                    crate::walk::preorder(body, |c, _| {
                        if is_within(c, &later) {
                            return crate::walk::Visit::Skip;
                        }
                        if c.kind() == "call_expression"
                            && let Some(f) = go_callee(c, source)
                            && reach.counts(c)
                        {
                            calls.insert(as_written(node_text(f, source)));
                        }
                        crate::walk::Visit::Descend
                    });
                    let before = |c: Node<'_>| !is_within(c, &later);
                    Box::new(Judged::plain(asserts(false, &before), calls))
                });
                if asserts(false, &|_| true) {
                    let own = Judged {
                        first,
                        returns,
                        ..Judged::plain(true, BTreeSet::new())
                    };
                    judged.insert(body.start_byte(), own);
                    if by_name {
                        h.asserting.insert(name);
                    }
                } else {
                    // `s.Equal(3, n)`: an assertion if this is a suite,
                    // which the rest of the package says.
                    let mut by_suite = BTreeSet::new();
                    let locals = suite.map_or_else(BTreeMap::new, |(s, _)| {
                        crate::analyzer::decl::go_suite_locals(body, source, s)
                    });
                    let hidden = suite.map_or_else(Vec::new, |(s, _)| {
                        crate::analyzer::decl::go_hidden(body, source, s)
                    });
                    let hides = |c: Node<'_>| {
                        let at = c.start_byte();
                        hidden.iter().any(|(from, to)| (*from..*to).contains(&at))
                    };
                    crate::walk::preorder(body, |c, _| {
                        let of = c
                            .child_by_field_name("function")
                            .filter(|_| c.kind() == "call_expression")
                            .zip(suite)
                            .and_then(|(f, (s, _))| {
                                let callee = node_text(f, source).trim();
                                // `r := s.Require(); r.Equal(3, n)`
                                let held = callee.split_once('.').and_then(|(r, method)| {
                                    Some(format!("{}.{method}", locals.get(r)?))
                                });
                                let callee = held.as_deref().unwrap_or(callee);
                                let (by, method) =
                                    crate::analyzer::decl::go_suite_asserts(callee, s)?;
                                // As if it were `assert.Equal(t, 3, n)`.
                                let args = c.child_by_field_name("arguments")?;
                                let args = node_text(args, source).strip_prefix('(')?;
                                Some((by, format!("assert.{method}(_, {args}")))
                            });
                        let of = of.map(|(by, text)| match of_suite {
                            "" => (by, text),
                            ty => (format!("{ty} {by}"), text),
                        });
                        if let Some((by, text)) = of.filter(|(by, _)| !by_suite.contains(by))
                            && !super::assertion::is_tautological(
                                super::assertion::Family::Go,
                                &text,
                            )
                            && !hides(c)
                            && reach.counts(c)
                        {
                            by_suite.insert(by);
                        }
                        crate::walk::Visit::Descend
                    });
                    // What it calls, by function name, so a helper that
                    // calls an asserting helper asserts too.
                    let mut callees = BTreeSet::new();
                    let mut sites = BTreeSet::new();
                    let mut gives = BTreeSet::new();
                    let tables = super::go_tables::GoTables::new(body, source);
                    let handles = crate::analyzer::decl::go_testing_names(n, source);
                    let runs = |f: Node<'_>| {
                        let of = node_text(f, source).trim().strip_suffix(".Run");
                        of.is_some_and(|of| handles.iter().any(|h| h == of))
                    };
                    let mut inner = vec![body];
                    while let Some(c) = inner.pop() {
                        // `t.Run("a", checkA)` calls it too.
                        for (f, runs) in tables.values(c, &|n| reach.counts(n)) {
                            if !reach.counts(c) {
                                continue;
                            }
                            callees.insert(base_name(node_text(f, source)).to_string());
                            let f = as_written(node_text(f, source));
                            match runs {
                                Ok(super::go_tables::Runs::Yes) => {
                                    sites.insert(f);
                                }
                                Ok(_) => {
                                    gives.insert((f, String::new(), 0));
                                }
                                Err((to, i)) => {
                                    gives.insert((f, as_written(to), i));
                                }
                            }
                        }
                        if c.kind() == "call_expression"
                            && let Some(f) = go_callee(c, source)
                            && reach.counts(c)
                            && !runs(f)
                        {
                            callees.insert(base_name(node_text(f, source)).to_string());
                            sites.insert(as_written(node_text(f, source)));
                        }
                        let mut w = c.walk();
                        inner.extend(c.children(&mut w));
                    }
                    let own = Judged {
                        gives,
                        small: small.values().copied().collect(),
                        by_small: !small.is_empty() && asserts(true, &|_| true),
                        first: first.filter(|_| by_suite.is_empty()),
                        returns,
                        passes: passed.passes(),
                        suite: by_suite,
                        ..Judged::plain(false, sites.clone())
                    };
                    judged.insert(body.start_byte(), own);
                    if by_name {
                        h.record_call_sites(&name, sites);
                        h.record_calls(&name, callees);
                    }
                }
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    note_receivers(&mut h, root, source);
    *h.parked = crate::analyzer::parked::read(crate::language::Language::Go, root, source);
    h.defs = Defs::read(super::assertion::Family::Go, root, source, judged);
    for c in &mut h.defs.calls {
        c.handles = handed.remove(&c.span).unwrap_or_default();
    }
    let odd = crate::analyzer::decl::go_odd_fields(&h);
    h.defs.remade.extend(odd);
    h
}

/// True for a method taking `&mut self` whose return type is `&mut Self`
/// or `&mut` the type of its `impl` block.
fn rust_returns_receiver<'t>(
    func: Node<'t>,
    links: &crate::walk::Links<'t>,
    ret: Node<'t>,
    source: &str,
) -> bool {
    let compact = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let ret = compact(node_text(ret, source));
    let Some(target) = ret.strip_prefix("&mut") else {
        return false;
    };
    let takes_mut_self = func
        .child_by_field_name("parameters")
        .is_some_and(|p| compact(node_text(p, source)).starts_with("(&mutself"));
    if !takes_mut_self {
        return false;
    }
    if target == "Self" {
        return true;
    }
    links
        .nearest(crate::walk::fact::RUST_IMPL, func, |n| {
            n.kind() == "impl_item"
        })
        .is_some_and(|n| {
            n.child_by_field_name("type").is_some_and(|t| {
                let ty = compact(node_text(t, source));
                ty == target || ty.split('<').next() == Some(target)
            })
        })
}

/// True for a method taking `self` or `mut self` by value, declared to
/// return `Self` (or its `impl` type), whose body ends in `self` and
/// returns nothing else.
fn rust_moves_receiver_back<'t>(
    func: Node<'t>,
    links: &crate::walk::Links<'t>,
    ret: Node<'t>,
    source: &str,
) -> bool {
    let compact = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let ret = compact(node_text(ret, source));
    let params = func
        .child_by_field_name("parameters")
        .map(|p| compact(node_text(p, source)))
        .unwrap_or_default();
    let by_value = ["(self", "(mutself"].iter().any(|p| {
        params
            .strip_prefix(p)
            .is_some_and(|r| r.starts_with([',', ')']))
    });
    if !by_value {
        return false;
    }
    let self_type = ret == "Self"
        || links
            .nearest(crate::walk::fact::RUST_IMPL, func, |n| {
                n.kind() == "impl_item"
            })
            .is_some_and(|n| {
                n.child_by_field_name("type").is_some_and(|t| {
                    let ty = compact(node_text(t, source));
                    ty == ret || ty.split('<').next() == Some(ret.as_str())
                })
            });
    let Some(body) = func.child_by_field_name("body") else {
        return false;
    };
    if !self_type {
        return false;
    }
    // Every `return` gives back `self`, outside closures and nested items.
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "closure_expression" | "function_item" | "impl_item" => continue,
            "return_expression" => {
                if compact(node_text(n, source)) != "returnself" {
                    return false;
                }
                continue;
            }
            _ => {}
        }
        let mut w = n.walk();
        stack.extend(n.named_children(&mut w));
    }
    let last = (0..body.named_child_count())
        .rev()
        .filter_map(|i| body.named_child(i))
        .find(|c| !matches!(c.kind(), "line_comment" | "block_comment"));
    last.is_some_and(|l| {
        let text = compact(node_text(l, source));
        matches!(text.as_str(), "self" | "returnself" | "returnself;")
    })
}

/// Where each of a few words occurs in a whole file, so that a node's
/// text can be asked about without reading it again: nested functions
/// would otherwise read the innermost text once per level.
pub(crate) struct WordsAt {
    words: &'static [&'static str],
    at: Vec<Vec<usize>>,
}

impl WordsAt {
    /// `words` must be words none of which can overlap itself (so the
    /// non-overlapping matches are all of them).
    pub(crate) fn new(source: &str, words: &'static [&'static str]) -> Self {
        WordsAt {
            words,
            at: words
                .iter()
                .map(|w| source.match_indices(w).map(|(i, _)| i).collect())
                .collect(),
        }
    }

    /// True when the text of `n` holds one of the words.
    pub(crate) fn within(&self, n: Node<'_>) -> bool {
        let (start, end) = (n.start_byte(), n.end_byte());
        self.at.iter().zip(self.words).any(|(at, w)| {
            let i = at.partition_point(|&p| p < start);
            at.get(i).is_some_and(|&p| p + w.len() <= end)
        })
    }
}

/// A library's assertion macro, by the last segment of its path:
/// `insta::assert_snapshot!`, `prop_assert_eq!`, googletest's `expect_that!`.
pub(crate) fn rust_assertion_macro(last: &str) -> bool {
    ["assert", "prop_assert", "expect_"]
        .iter()
        .any(|p| last.starts_with(p))
}

/// True for a Rust macro or call that fails the test when it does not hold:
/// `assert_eq!`, `panic!`, `prop_assert!`, a library's `assert_…(x)` or
/// `mock.assert()`; not a function of this file (`own`), judged by its body.
fn rust_asserts_at(
    n: Node<'_>,
    source: &str,
    own: &BTreeSet<&str>,
    libs: &BTreeSet<String>,
) -> bool {
    let last = |field: &str| {
        n.child_by_field_name(field)
            .map_or("", |m| base_name(node_text(m, source)))
    };
    let macro_fails = |m: &str| {
        m.contains("assert") || rust_assertion_macro(m) || matches!(m, "panic" | "unreachable")
    };
    match n.kind() {
        "macro_invocation" => macro_fails(last("macro")),
        "call_expression" => {
            let f = last("function");
            // `mock.assert_async::<T>()`.
            let f = f.split('<').next().unwrap_or(f);
            // `assert_send::<Order>()` is about types, which the compiler checks.
            let given = || {
                let typed = n.child_by_field_name("function");
                let typed = typed.is_some_and(|f| f.kind() == "generic_function");
                let args = n.child_by_field_name("arguments");
                !typed || args.is_none_or(|a| a.named_child_count() > 0)
            };
            (f.starts_with("assert") || f.starts_with("expect_")) && !own.contains(f) && given()
                || crate::analyzer::rust::is_library_check(n, source, libs)
        }
        // What a macro is given is tokens to the grammar:
        // `with_timeout!({ assert!(x) })`.
        "token_tree" => {
            let mut w = n.walk();
            let mut name = None;
            n.children(&mut w).any(|c| {
                let called = std::mem::take(&mut name);
                if c.kind() == "identifier" {
                    name = Some(node_text(c, source));
                    return false;
                }
                called.is_some_and(|m| c.kind() == "!" && macro_fails(m))
            })
        }
        _ => false,
    }
}

/// Whether a node is in one of these places.
fn is_within(n: Node<'_>, places: &[(usize, usize)]) -> bool {
    let at = n.start_byte();
    places.iter().any(|(from, to)| (*from..*to).contains(&at))
}

/// How a `macro_rules!` can fail the test that uses it, from the tokens it
/// expands to: see [`FileHelpers::fails_by`]. And whether it expands to
/// anything it is given.
fn rust_macro_ways(definition: Node<'_>, source: &str) -> (BTreeSet<String>, bool) {
    let mut ways = BTreeSet::new();
    let mut passes_on = false;
    let mut w = definition.walk();
    let mut stack: Vec<Node<'_>> = definition
        .named_children(&mut w)
        .filter(|r| r.kind() == "macro_rule")
        .filter_map(|r| r.child_by_field_name("right"))
        .collect();
    while let Some(tree) = stack.pop() {
        let mut w = tree.walk();
        let mut name = "";
        for c in tree.children(&mut w) {
            let called = std::mem::take(&mut name);
            match c.kind() {
                "identifier" => name = node_text(c, source),
                "!" if !called.is_empty() => {
                    ways.extend(way_to_fail(called).map(|_| format!("{called}!")));
                }
                "token_tree" => {
                    ways.extend(way_to_fail(called).map(|_| BY_ITSELF.to_string()));
                    stack.push(c);
                }
                "metavariable" => passes_on = true,
                // `$( assert_eq!($a, $b); )+`
                "token_repetition" => stack.push(c),
                _ => {}
            }
        }
    }
    (ways, passes_on)
}

/// The block that an arm of a macro expands to, as a function: each `$x` is a
/// name, `$crate` is `crate`, and what a `$( … )*` repeats is there once. And
/// whether any of it is given, and whether a call of the macro itself, by its
/// `of`, is given all that the arm takes.
fn rust_expansion(arm: Node<'_>, of: &str, source: &str) -> Option<(String, bool, Option<bool>)> {
    let part = |n: Node<'_>, field| n.child_by_field_name(field).map(|p| node_text(p, source));
    let right = arm.child_by_field_name("right")?;
    let mut kinds: BTreeMap<&str, &str> = BTreeMap::new();
    crate::walk::preorder(arm.child_by_field_name("left")?, |n, _| {
        kinds.extend(part(n, "name").zip(part(n, "type")));
        crate::walk::Visit::Descend
    });
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut given = false;
    // Where the arguments of such a call begin, and where they end.
    let (mut calls, mut from, mut within) = (false, 0, 0);
    let (mut passed, mut bound) = (BTreeSet::new(), BTreeSet::new());
    crate::walk::preorder(right, |n, _| {
        let text = node_text(n, source);
        let name = text.trim_start_matches('$');
        match n.kind() {
            "identifier" if text == of => {
                let rest = source[n.end_byte()..].trim_start().strip_prefix('!');
                from = rest.map_or(0, |r| source.len() - r.trim_start().len());
            }
            "token_tree" if n.start_byte() == from => (calls, within) = (true, n.end_byte()),
            "metavariable" => {
                given |= name != "crate";
                // `let $x = $x.clone();`: what comes after has it by its name.
                let named = source[..n.start_byte()].trim_end().ends_with("let");
                bound.extend(named.then_some(text));
                passed.extend((n.start_byte() < within).then_some(text));
                let new = match kinds.get(text) {
                    _ if name == "crate" => name.to_string(),
                    Some(&"block") => format!("{{ {GIVEN}{name} }}"),
                    Some(&"lifetime") => format!("'{name}"),
                    Some(&"vis") => String::new(),
                    _ => format!("{GIVEN}{name}"),
                };
                edits.push((n.start_byte(), n.end_byte(), new));
            }
            "token_repetition" => {
                let mut w = n.walk();
                let ends = |c: &Node<'_>| matches!(c.kind(), "(" | ")");
                let ends: Vec<Node<'_>> = n.children(&mut w).filter(ends).collect();
                if let [open, .., close] = ends[..] {
                    edits.push((n.start_byte(), open.end_byte(), " ".into()));
                    edits.push((close.start_byte(), n.end_byte(), " ".into()));
                }
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    edits.sort();
    let mut out = "fn m() {".to_string();
    let mut at = right.start_byte() + 1;
    for (from, to, new) in edits {
        out += source.get(at..from)?;
        out += &new;
        at = to;
    }
    out += source.get(at..right.end_byte() - 1)?;
    // `m!(@log)` is given nothing, by whatever name.
    let all = kinds
        .keys()
        .all(|k| passed.contains(k) || bound.contains(k));
    let all = all && (bound.is_empty() || !passed.is_empty());
    Some((out + "\n}", given, calls.then_some(all)))
}

/// How much of a file's macros is read as code: what is none takes long.
const MOST_EXPANDED: usize = 32 * 1024;

/// What a macro does: each of its arms by the code that judges a function, see
/// [`rust_expansion`]. An arm `leaves` open what it does that is no code when
/// it is read like that; `left` is how much of such the file may still have.
fn rust_macro(
    definition: Node<'_>,
    source: &str,
    own: &BTreeSet<&str>,
    h: &FileHelpers,
    settings: &FileHelpers,
    left: &mut usize,
) -> Judged {
    let name = definition.child_by_field_name("name");
    let name = name.map_or("", |n| node_text(n, source));
    let (mut arms, mut ends, mut recurs) = (Vec::new(), Vec::new(), false);
    let mut w = definition.walk();
    for arm in definition.named_children(&mut w) {
        let Some((text, given, hands_on)) = rust_expansion(arm, name, source) else {
            continue;
        };
        // No call that compiles takes that one.
        let code = text.trim_start_matches("fn m()");
        let code = code.trim_start_matches(|c: char| "{:".contains(c) || c.is_whitespace());
        let code = code
            .trim_start_matches("core::")
            .trim_start_matches("std::");
        if code.starts_with("compile_error!") {
            continue;
        }
        let tree = (text.len() <= *left)
            .then(|| crate::analyzer::parse_guarded(crate::language::Language::Rust, &text).ok());
        let tree = tree.flatten().filter(|t| !t.root_node().has_error());
        let f = tree.as_ref().and_then(|t| t.root_node().named_child(0));
        let Some(body) = f.and_then(|f| f.child_by_field_name("body")) else {
            *left = left.saturating_sub(text.len());
            recurs |= hands_on.is_some();
            arms.push(Judged {
                leaves: true,
                again: hands_on == Some(true),
                ways: Some(BTreeSet::new()),
                drops: !given,
                ..Judged::default()
            });
            continue;
        };
        let family = super::assertion::Family::Rust;
        let reach = crate::analyzer::inert::Reach::new(vec![body], &text, family, settings);
        let mut found = rust_body(body, &text, own, &h.rust_libs, &|n| reach.counts(n));
        let inert = |c: &str| {
            let name = c.strip_suffix('!').map(base_name);
            name.is_some_and(|n| crate::index::rust_mod::INERT_MACROS.contains(&n))
        };
        let itself = |c: &str| c.trim_start_matches("crate::").strip_suffix('!') == Some(name);
        let calls_itself = found.calls.iter().any(|(c, _)| itself(c));
        recurs |= calls_itself;
        found.ways.retain(|c| !inert(c) && !itself(c));
        found.calls.retain(|(c, _)| !inert(c) && !itself(c));
        // `return Err(…)` ends the test, and `$e.unwrap()` asks what it is
        // given. An error that is its value is the caller's to look at.
        let error = crate::analyzer::rust::gives_errors(body, &text, h);
        let returns = error
            && crate::analyzer::common::descendants(body)
                .iter()
                .any(|n| n.kind() == "return_expression" && node_text(*n, &text).contains("Err"));
        let fails = |c: &str| match base_name(c) {
            "abort" | "exit" => {
                c.contains("process::") || !c.contains([':', '.']) && text.contains("process::")
            }
            "panic_any" | "resume_unwind" | "todo!" | "unimplemented!" => true,
            "unwrap" | "expect" | "unwrap_err" | "expect_err" => c.contains(GIVEN),
            _ => false,
        };
        let asserts = found.asserts_itself || returns || found.calls.iter().any(|(c, _)| fails(c));
        // A `fn` that it brings along and calls is no definition of the file.
        let inner = text.split("fn ").filter_map(|t| t.split(['(', '<']).next());
        let inner: BTreeSet<&str> = inner.skip(2).collect();
        let calls_inner = found.calls.iter().any(|(c, _)| inner.contains(c.as_str()));
        if asserts {
            found.ways.insert(BY_ITSELF.to_string());
        }
        let hollow = !calls_itself && !error && found.ways.is_empty() && found.calls.is_empty();
        let one = Judged {
            asserts,
            leaves: calls_inner || error && !asserts,
            ways: Some(found.ways),
            named: found.named,
            calls: found.calls,
            drops: !given,
            again: calls_itself && hands_on == Some(true),
            ..Judged::default()
        };
        match hollow && !node_text(arm, source).contains('$') {
            true => ends.push(one),
            false => arms.push(one),
        }
    }
    // `() => {}` ends what calls itself.
    if !recurs {
        arms.extend(ends);
    }
    match arms.len() {
        1 => arms.remove(0),
        _ => Judged {
            drops: arms.iter().all(|a| a.drops),
            ways: Some(BTreeSet::new()),
            arms,
            ..Judged::default()
        },
    }
}

/// A path without the types it is given: `Same::<i64>::new` is `Same::new`.
pub(crate) fn without_turbofish(path: &str) -> String {
    let (mut out, mut depth) = (String::new(), 0usize);
    for (i, part) in path.split("::<").enumerate() {
        depth += usize::from(i > 0);
        for c in part.chars() {
            match c {
                _ if depth == 0 => out.push(c),
                '<' => depth += 1,
                '>' => depth -= 1,
                _ => {}
            }
        }
    }
    out
}

/// Before the name of what a macro is given, in what it expands to.
pub(crate) const GIVEN: &str = "given_";

/// What the body of a Rust function does: whether it asserts, how else it
/// may fail, and which functions of this file named like assertions it
/// calls. A nested `fn` is a helper of its own, read on its own.
fn rust_body(
    body: Node<'_>,
    source: &str,
    own: &BTreeSet<&str>,
    libs: &BTreeSet<String>,
    counts: &dyn Fn(Node<'_>) -> bool,
) -> crate::analyzer::common::CallSummary {
    let family = super::assertion::Family::Rust;
    let mut found = crate::analyzer::common::CallSummary::default();
    // The functions defined in this body, and what it calls: `fn last(…)`
    // in a helper is its own way to assert.
    let (mut nested, mut called) = (BTreeSet::new(), BTreeSet::new());
    let mut stack = vec![(body, false)];
    while let Some((n, in_impl)) = stack.pop() {
        if n.kind() == "function_item" {
            nested.extend(
                n.child_by_field_name("name")
                    .map(|name| node_text(name, source)),
            );
            // A method of a type made here (a visitor, a mock service) is
            // called by what it is handed to.
            if !in_impl {
                continue;
            }
        }
        let named = match n.kind() {
            "macro_invocation" => n.child_by_field_name("macro"),
            "call_expression" => n.child_by_field_name("function"),
            _ => None,
        };
        if let Some(callee) = named
            && counts(n)
            && checks_something(n, source, family)
        {
            let written = as_written(node_text(callee, source));
            let base = base_name(&written);
            if n.kind() == "call_expression" {
                found
                    .calls
                    .insert((without_turbofish(&written), super::defs::ANY));
                found.may_fail(&written, rust_asserts_at(n, source, own, libs));
                if own.contains(base) {
                    if base.starts_with("assert") || base.starts_with("expect_") {
                        found.callees.insert(base.to_string());
                    } else {
                        called.insert(base.to_string());
                    }
                }
            } else {
                found
                    .calls
                    .insert((format!("{written}!"), super::defs::ANY));
                found
                    .ways
                    .extend(way_to_fail(&written).map(|_| format!("{written}!")));
            }
        }
        let quotes =
            |m: Node<'_>| crate::analyzer::rust::only_quotes(base_name(node_text(m, source)));
        if n.kind() == "macro_invocation" && named.is_some_and(quotes) {
            continue;
        }
        if rust_asserts_at(n, source, own, libs) {
            if counts(n) && checks_something(n, source, family) {
                found.asserts = true;
                match (n.kind(), named) {
                    ("token_tree", _) | (_, None) => {
                        found.asserts_itself = true;
                        found.ways.insert(BY_ITSELF.to_string());
                    }
                    ("macro_invocation", Some(m)) => {
                        let m = as_written(node_text(m, source));
                        found.named.insert(format!("{m}!"));
                    }
                    (_, Some(f)) => {
                        let f = as_written(node_text(f, source));
                        found.named.insert(without_turbofish(&f));
                    }
                }
            }
            // Its arguments hold nothing further.
            continue;
        }
        let mut w = n.walk();
        let in_impl = in_impl && n.kind() == "declaration_list" || n.kind() == "impl_item";
        stack.extend(n.children(&mut w).map(|c| (c, in_impl)));
    }
    called.retain(|c| nested.contains(c.as_str()));
    found.callees.extend(called);
    found
}

/// Collects Rust helpers (functions and `macro_rules!`) from a parsed file.
pub fn rust_file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let links = crate::walk::Links::new(root);
    let mut h = FileHelpers {
        rust_libs: crate::analyzer::rust::NAMED_LIBRARIES
            .iter()
            .filter(|l| source.contains(**l))
            .map(|l| l.to_string())
            .collect(),
        ..FileHelpers::default()
    };
    let none = FileHelpers {
        constants: crate::analyzer::inert::constants(root, source),
        ..FileHelpers::default()
    };
    let (mut own, mut bodies) = (BTreeSet::new(), Vec::new());
    // What the build of the tests leaves out, and the names of all others.
    let (mut left_out, mut there) = (BTreeSet::new(), BTreeSet::new());
    crate::walk::preorder_with(root, false, |n, out| {
        let holds = matches!(n.kind(), "function_item" | "mod_item" | "impl_item");
        let out = *out
            || holds && {
                let attrs = rust_preceding_attrs(n, &links, source);
                crate::language::rust_builds(&attrs) == [Has::No; 2]
            };
        if n.kind() == "function_item" {
            let name = n.child_by_field_name("name");
            let name = name.map(|name| node_text(name, source));
            match out {
                true => _ = left_out.insert(n.id()),
                false => there.extend(name),
            }
            own.extend(name);
            bodies.extend(n.child_by_field_name("body"));
        }
        // `use pretty_assertions::assert_eq as same;`
        if n.kind() == "use_as_clause"
            && let (Some(path), Some(alias)) = (
                n.child_by_field_name("path"),
                n.child_by_field_name("alias"),
            )
        {
            let of = node_text(path, source);
            let of = of.rsplit("::").next().unwrap_or(of).trim();
            if matches!(of, "assert" | "assert_eq" | "assert_ne") || rust_assertion_macro(of) {
                h.asserting_macros
                    .insert(node_text(alias, source).trim().to_string());
            }
        }
        Some(out)
    });
    let reach =
        crate::analyzer::inert::Reach::new(bodies, source, super::assertion::Family::Rust, &none);
    crate::analyzer::rust::note_errors(&mut h, root, source);
    let mut stack = vec![root];
    let mut judged = BTreeMap::new();
    let mut plain = BTreeSet::new();
    let mut left = MOST_EXPANDED;
    while let Some(n) = stack.pop() {
        match n.kind() {
            "function_item" => {
                if let Some(name) = n.child_by_field_name("name") {
                    let before = source.get(n.start_byte()..name.start_byte()).unwrap_or("");
                    let name = node_text(name, source).trim().to_string();
                    let attrs = rust_preceding_attrs(n, &links, source);
                    // An attribute such as `#[tokio::main]` makes it plain.
                    if before.contains("async ") && attrs.is_empty() {
                        h.coroutines.insert(name.clone());
                    } else {
                        plain.insert(name.clone());
                    }
                    // `#[cfg(test)]` says only when it is compiled.
                    let is_test = attrs
                        .iter()
                        .any(|a| a.contains("test") && !a.starts_with("#[cfg("));
                    if !is_test {
                        match n.child_by_field_name("return_type") {
                            None => {
                                h.no_return.insert(name.clone());
                            }
                            // A builder method (`fn min_depth(&mut self, ..)
                            // -> &mut WalkBuilder`) hands back its receiver:
                            // discarding that discards nothing.
                            Some(t) if rust_returns_receiver(n, &links, t, source) => {
                                h.no_return.insert(name.clone());
                                h.returns_receiver.insert(name.clone());
                            }
                            // `fn tagged(mut self) -> Self { ..; self }`
                            // hands back its receiver too, but by value:
                            // dropping it loses it, so the call still
                            // returns a value.
                            Some(t) if rust_moves_receiver_back(n, &links, t, source) => {
                                h.moves_receiver.insert(name.clone());
                                h.returns_receiver.insert(name.clone());
                            }
                            Some(_) => {
                                h.returns_value.insert(name.clone());
                            }
                        }
                        if let Some(body) = n.child_by_field_name("body") {
                            let runs = |n: Node<'_>| reach.counts(n);
                            let found = rust_body(body, source, &own, &h.rust_libs, &runs);
                            let given = super::given_back::given(body, source, true);
                            let later = given.closures;
                            let first = (!later.is_empty()).then(|| {
                                let runs = |n: Node<'_>| runs(n) && !is_within(n, &later);
                                let found = rust_body(body, source, &own, &h.rust_libs, &runs);
                                Box::new(Judged {
                                    asserts: found.asserts_itself,
                                    named: found.named,
                                    calls: found.calls,
                                    ..Judged::default()
                                })
                            });
                            judged.insert(
                                body.start_byte(),
                                Judged {
                                    asserts: found.asserts_itself,
                                    named: found.named,
                                    ways: Some(found.ways.clone()),
                                    calls: found.calls,
                                    leaves: n.child_by_field_name("return_type").is_some_and(|t| {
                                        let t = node_text(t, source);
                                        t.contains("Result") || t.contains("Option")
                                    }),
                                    first,
                                    returns: given.calls,
                                    ..Judged::default()
                                },
                            );
                            // Another of its name is the one that runs.
                            if !left_out.contains(&n.id()) || !there.contains(&*name) {
                                h.note_ways(&name, found.ways);
                                h.record_calls(&name, found.callees);
                                if found.asserts {
                                    h.asserting.insert(name);
                                }
                            }
                        }
                    }
                }
            }
            "macro_definition" => {
                if let Some(name) = n.child_by_field_name("name") {
                    let name = node_text(name, source).trim().to_string();
                    let (ways, passes_on) = rust_macro_ways(n, source);
                    if !passes_on {
                        h.macros_dropping.insert(name.clone());
                    }
                    // `$crate::check!(…)` is judged once every macro is
                    // known.
                    if ways.iter().any(|w| {
                        w == BY_ITSELF
                            || w.contains("assert")
                            || w.starts_with("expect_")
                            || matches!(w.as_str(), "panic!" | "unreachable!")
                    }) {
                        h.asserting_macros.insert(name.clone());
                    }
                    judged.insert(
                        n.start_byte(),
                        rust_macro(n, source, &own, &h, &none, &mut left),
                    );
                    h.note_ways(&format!("{name}!"), ways);
                }
            }
            _ => {}
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    note_receivers(&mut h, root, source);
    h.coroutines.retain(|c| !plain.contains(c));
    h.defs = Defs::read(super::assertion::Family::Rust, root, source, judged);
    h
}

/// What a file contributes to its package's helpers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Share {
    /// Nothing: the file only sees the package's helpers.
    Nothing,
    /// Only its `macro_rules!` macros (Rust source files: macros are
    /// visible crate-wide, functions are not test helpers).
    Macros,
    /// Every helper.
    All,
}

/// Go: the scope of the tests beside a file that is made for them and is not
/// named so: `testing.go` with `func Same(t *testing.T, got, want int)`.
pub(crate) fn go_harness_scope(rel_path: &str, h: &FileHelpers) -> Option<String> {
    let dir = rel_path.rsplit_once('/').map_or("", |(d, _)| d);
    (h.go_harness && !rel_path.ends_with("_test.go")).then(|| format!("go:{dir}"))
}

/// The helper scope of a file and what it shares there; `None` for
/// languages without package helpers.
pub fn package_scope(
    language: crate::language::Language,
    rel_path: &str,
) -> Option<(String, Share)> {
    use crate::language::Language;
    let (dir, name) = rel_path.rsplit_once('/').unwrap_or(("", rel_path));
    let is_test = crate::language::Language::is_test_file(std::path::Path::new(rel_path));
    let shares_if = |cond: bool| if cond { Share::All } else { Share::Nothing };
    match language {
        Language::Go => rel_path
            .ends_with("_test.go")
            .then(|| (format!("go:{dir}"), Share::All)),
        Language::Rust => {
            let parts: Vec<&str> = rel_path.split('/').collect();
            let dirs = &parts[..parts.len() - 1];
            if let Some(i) = dirs.iter().position(|p| *p == "tests") {
                Some((format!("rust-tests:{}", parts[..=i].join("/")), Share::All))
            } else {
                // The crate's source tree: up to the last `src` directory.
                let scope = match dirs.iter().rposition(|p| *p == "src") {
                    Some(i) => parts[..=i].join("/"),
                    None => dir.to_string(),
                };
                let share = if name.contains("test") {
                    Share::All
                } else {
                    Share::Macros
                };
                Some((format!("rust:{scope}"), share))
            }
        }
        // One Java package is one directory; only test classes share.
        Language::Java => Some((format!("java:{dir}"), shares_if(is_test))),
        Language::Kotlin => Some((format!("kt:{dir}"), shares_if(is_test))),
        Language::CSharp => Some((format!("cs:{dir}"), shares_if(is_test))),
        // Every file of a `spec/` or `test/` tree (`spec/support/*.rb`).
        Language::Ruby => {
            let parts: Vec<&str> = dir.split('/').collect();
            match parts.iter().position(|d| matches!(*d, "spec" | "test")) {
                Some(i) => Some((format!("rb:{}", parts[..=i].join("/")), Share::All)),
                None => Some((format!("rb:{dir}"), shares_if(is_test))),
            }
        }
        // Test modules and `conftest.py` files of one directory.
        Language::Python => Some((
            format!("py:{dir}"),
            shares_if(is_test || name == "conftest.py"),
        )),
        // Every file of a test tree (`test/app.js` sees
        // `test/support/utils.js`); elsewhere, the test files of one
        // directory.
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            let parts: Vec<&str> = dir.split('/').collect();
            let test_root = parts.iter().position(|d| {
                matches!(
                    d.to_ascii_lowercase().as_str(),
                    "test" | "tests" | "__tests__" | "spec" | "specs"
                )
            });
            match test_root {
                Some(i) => Some((format!("js:{}", parts[..=i].join("/")), Share::All)),
                None => Some((format!("js:{dir}"), shares_if(is_test))),
            }
        }
    }
}

/// A callee as written, without whitespace (`thing\n  .check` →
/// `thing.check`) or optional-chaining marks. What is longer than any name
/// is not written out: each of the calls in one another holds the rest.
pub(crate) fn as_written(callee: &str) -> String {
    if callee.len() > 4096 {
        return "…".to_string();
    }
    callee
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .replace("?.", ".")
}

/// What a method is called on, as written, or a mark for a chain too long to
/// be written out at each of its links.
pub(crate) fn receiver_as_written(receiver: &str) -> String {
    if receiver.len() > super::owners::LONGEST {
        "…".to_string()
    } else {
        as_written(receiver)
    }
}

fn base_name(callee: &str) -> &str {
    callee.rsplit(['.', ':']).next().unwrap_or(callee).trim()
}

/// Whether a call of a Java method always runs, and fails the method when it
/// fails: it is a statement or a value at its top, or in a `try` without a
/// `catch`.
pub(crate) fn is_always_run(call: Node<'_>) -> bool {
    let mut at = call.parent();
    while let Some(p) = at {
        let has = |kind: &str| {
            let mut w = p.walk();
            p.named_children(&mut w).any(|c| c.kind() == kind)
        };
        match p.kind() {
            "method_declaration" => return !may_have_ended(p, call.start_byte()),
            "try_statement" | "try_with_resources_statement" if !has("catch_clause") => {}
            "expression_statement"
            | "block"
            | "local_variable_declaration"
            | "variable_declarator"
            | "assignment_expression"
            | "resource"
            | "resource_specification"
            | "finally_clause" => {}
            _ => return false,
        }
        at = p.parent();
    }
    false
}

/// Whether a Java method may return before `at`: `if (!enabled) return;`.
fn may_have_ended(method: Node<'_>, at: usize) -> bool {
    let mut returns = false;
    crate::walk::preorder(method, |n, _| {
        returns |= n.kind() == "return_statement" && n.end_byte() <= at;
        // No statement is in one of these but those of a lambda or a class.
        let other = matches!(
            n.kind(),
            "expression_statement" | "local_variable_declaration"
        );
        match returns || other || n.start_byte() >= at {
            true => crate::walk::Visit::Skip,
            false => crate::walk::Visit::Descend,
        }
    });
    returns
}

/// The variables of a Java file that check something when called (see
/// [`FileHelpers::checkers`]).
fn java_checkers(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut servers: Vec<&str> = Vec::new();
    // Where each is first told what to expect, by method, and where it is
    // asked whether that came.
    let mut told: BTreeMap<String, BTreeMap<usize, usize>> = BTreeMap::new();
    let mut asked: Vec<(String, usize, usize)> = Vec::new();
    let mut method = (0, 0);
    // What runs after each test.
    let mut teardown: Vec<&str> = Vec::new();
    // The variables that hold a `StepVerifier`, those that hold something
    // else, and those of which a `verify` may not run or may not fail the test.
    let (mut stepped, mut others, mut unsure) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let text = |n: Node<'_>| -> &str {
        source
            .get(n.byte_range())
            .map(str::trim)
            .unwrap_or_default()
    };
    crate::walk::preorder(root, |n, _| {
        match n.kind() {
            // `try (MockedStatic<Clock> clock = mockStatic(Clock.class))`
            "field_declaration"
            | "local_variable_declaration"
            | "formal_parameter"
            | "resource" => {
                let ty = n.child_by_field_name("type").map_or("", text);
                let ty = ty.split('<').next().unwrap_or(ty);
                let ty = ty.rsplit('.').next().unwrap_or(ty);
                let value = n
                    .child_by_field_name("declarator")
                    .unwrap_or(n)
                    .child_by_field_name("value");
                let made = value.and_then(|v| v.child_by_field_name("name")).map(text);
                // Spring's `MockRestServiceServer`: it has the requests it
                // expects, and says whether they came when it is asked to.
                let is_server = |t: &str| {
                    t.starts_with("MockRestServiceServer") || t.starts_with("MockWebServiceServer")
                };
                let server =
                    is_server(ty) || (ty == "var" && value.map(text).is_some_and(is_server));
                let checker = matches!(ty, "ExpectedException" | "InOrder" | "MockedStatic")
                    || (ty == "var" && matches!(made, Some("inOrder" | "mockStatic")));
                // JUnit's rule, which fails the test at its end.
                let collector = ty == "ErrorCollector";
                // Reactor's, which asks for what it was told when it runs.
                let steps = ty == "StepVerifier"
                    || (ty == "var"
                        && value
                            .map(text)
                            .is_some_and(|v| v.starts_with("StepVerifier.")));
                let mut w = n.walk();
                let names = n
                    .children_by_field_name("declarator", &mut w)
                    .filter_map(|d| d.child_by_field_name("name"))
                    .chain(n.child_by_field_name("name"));
                for name in names.map(text) {
                    if collector {
                        let ways = ["addError", "checkSucceeds", "checkThat", "checkThrows"];
                        out.extend(ways.iter().map(|w| format!("{name}.{w}")));
                    }
                    match steps {
                        true => stepped.insert(name),
                        false => others.insert(name),
                    };
                    if checker {
                        out.insert(name.to_string());
                    } else {
                        // The file's own, whatever a sibling calls so.
                        out.insert(format!("{OTHER}{name}"));
                    }
                    if server {
                        servers.push(name);
                    }
                }
            }
            "method_invocation" => {
                let name = n.child_by_field_name("name").map_or("", text);
                let of = n.child_by_field_name("object").map_or("", text);
                let of = of.strip_prefix("this.").unwrap_or(of).to_string();
                let within = if n.start_byte() < method.1 {
                    method.0
                } else {
                    0
                };
                match name {
                    "expect" => {
                        let first = told.entry(of).or_default().entry(within);
                        first.or_insert(n.start_byte());
                    }
                    "verify" => {
                        if !is_always_run(n) {
                            unsure.insert(of.clone());
                        }
                        asked.push((of, within, n.start_byte()));
                    }
                    _ => {}
                }
            }
            "method_declaration" => {
                method = (n.start_byte(), n.end_byte());
                let after = n
                    .named_child(0)
                    .filter(|m| m.kind() == "modifiers")
                    .is_some_and(|m| {
                        let m = text(m);
                        m.contains("@After")
                            && !m.contains("@AfterAll")
                            && !m.contains("@AfterClass")
                    });
                if after {
                    teardown.extend(n.child_by_field_name("body").map(text));
                }
            }
            "import_declaration" if node_text(n, source).contains("BDDAssertions") => {
                out.insert("then(".to_string());
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    // By name alone it is not known which of two variables is meant.
    for name in stepped {
        if !others.contains(name) && !unsure.contains(name) {
            out.insert(format!("{name}.verify"));
        }
    }
    // One that was told of nothing it should expect has nothing to verify,
    // and nor has one that is told afterwards.
    let expecting: BTreeSet<&str> = asked
        .iter()
        .filter(|(of, method, at)| {
            told.get(of).is_some_and(|by| {
                let here = by.get(method);
                here.is_some_and(|first| first < at) || by.len() > usize::from(here.is_some())
            })
        })
        .map(|(of, ..)| of.as_str())
        .collect();
    for name in servers {
        if !expecting.contains(name) {
            continue;
        }
        out.insert(format!("{name}.verify"));
        let after = format!("{name}.verify(");
        if teardown.iter().any(|t| t.contains(&after)) {
            out.insert(format!("{name}.expect"));
        }
    }
    out
}

/// Before a variable of a file's own in [`FileHelpers::checkers`] that is no
/// checker, whatever another file calls so.
const OTHER: char = '-';

/// Collects Java helpers: non-`@Test` methods that assert (by the same rule
/// as a test's assertions), what each calls, and which names are declared
/// `void` or with a return type.
pub fn java_file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut h = FileHelpers {
        checkers: java_checkers(root, source),
        lost: crate::analyzer::chains_jvm::lost(root, source).0,
        ..FileHelpers::default()
    };
    let none = FileHelpers {
        checkers: h.checkers.clone(),
        lost: h.lost.clone(),
        constants: crate::analyzer::inert::constants(root, source),
        ..FileHelpers::default()
    };
    // Non-`void` methods and what each `return` gives back, to find the
    // fluent ones (see [`java_fluent`]).
    let mut fluent_candidates: Vec<(String, Vec<JavaReturn>)> = Vec::new();
    // The helper methods (not tests), in the order they are recorded.
    // With whether what a method returns is more than a verdict.
    let mut found: Vec<(String, Node<'_>, bool, usize)> = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.kind() == "method_declaration"
            && let Some(name) = n.child_by_field_name("name")
        {
            let name = node_text(name, source).trim().to_string();
            match n
                .child_by_field_name("type")
                .map(|t| node_text(t, source).trim())
            {
                Some("void") => {
                    h.no_return.insert(name.clone());
                }
                _ => {
                    let returns = n
                        .child_by_field_name("body")
                        .map(|b| java_returns(b, source))
                        .unwrap_or_default();
                    fluent_candidates.push((name.clone(), returns));
                }
            }
            if !is_java_test(n, source)
                && let Some(body) = n.child_by_field_name("body")
            {
                let kept = n
                    .child_by_field_name("type")
                    .is_some_and(|t| !matches!(node_text(t, source).trim(), "void" | "boolean"));
                found.push((name, body, kept, n.id()));
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    // Every body read in one walk: a method nested in another (in an
    // anonymous class) is read once, and what it calls added to the outer
    // one's.
    let bodies: std::collections::HashSet<usize> = found.iter().map(|(_, b, ..)| b.id()).collect();
    let reach = crate::analyzer::inert::Reach::new(
        found.iter().map(|(_, b, ..)| *b).collect(),
        source,
        super::assertion::Family::Java,
        &none,
    );
    let guards = crate::analyzer::guards::Guards::new(root, source);
    let summaries = crate::walk::fold_subtrees(
        root,
        &bodies,
        |c, s: &mut crate::analyzer::common::CallSummary| {
            if c.kind() == "method_invocation" {
                // Only an assertion that is not tautological
                // (`assertEquals(v, v)`) checks something; a chain is read
                // at its end.
                let asserts = !is_chain_receiver(c, source)
                    && is_java_assertion_call(c, source, &none)
                    && checks_something(c, source, super::assertion::Family::Java)
                    && reach.counts(c);
                s.asserts |= asserts;
                if let Some(m) = c.child_by_field_name("name")
                    && reach.counts(c)
                {
                    let m = node_text(m, source).trim().to_string();
                    let written = match c.child_by_field_name("object") {
                        Some(o) => format!("{}.{m}", as_written(node_text(o, source))),
                        None => m.clone(),
                    };
                    // A tautology is no way to fail.
                    if checks_something(c, source, super::assertion::Family::Java) {
                        s.may_fail(&written, asserts);
                    }
                    let args = super::defs::count_args(c.child_by_field_name("arguments"), false);
                    s.calls.insert((written.clone(), args));
                    s.hands_over(c, source, super::assertion::Family::Java);
                    s.sites.insert(written);
                    s.callees.insert(m);
                }
            } else if c.kind() == "throw_statement" && reach.counts(c) {
                s.throws(c, &guards, source);
            } else if c.kind() == "assert_statement"
                && checks_something(c, source, super::assertion::Family::Java)
                && reach.counts(c)
            {
                s.fails();
            }
        },
        crate::analyzer::common::CallSummary::merge,
    );
    let (owners, within) = super::owners::Owners::read(root, source, |n| {
        n.kind() == "method_declaration" && is_java_test(n, source)
    });
    h.owners = owners;
    let fluent = java_fluent(&fluent_candidates);
    let mut judged = BTreeMap::new();
    for (name, body, kept, method) in found {
        let s = &summaries[&body.id()];
        // `OrderAssert assertThat(Order o)` starts a chain; an `assertPaid`
        // that returns a boolean leaves the check to a caller that ignores
        // it.
        h.note_calls(within.get(&method), &name, s);
        let leaves = kept && leaves_something(s, fluent.contains(&name));
        judged.insert(
            body.start_byte(),
            s.judged(body, source, leaves, |c| h.owners.imports(c)),
        );
        if kept {
            h.note_returned(&name, s, fluent.contains(&name));
        }
        if s.is_check(body, source) {
            // Kept as well: `assertPaid` may turn out to check nothing.
            h.record_calls(&name, s.callees.clone());
            h.asserting.insert(name);
        } else {
            let (raised, calls) =
                unconditional_effects(body, source, &|s| s.kind() == "throw_statement");
            record_unconditional(&mut h, &name, raised, calls);
            h.record_call_sites(&name, s.sites.clone());
            h.record_calls(&name, s.callees.clone());
        }
    }
    for (name, _) in fluent_candidates {
        if fluent.contains(&name) {
            h.no_return.insert(name.clone());
            h.returns_receiver.insert(name);
        } else {
            h.returns_value.insert(name);
        }
    }
    note_receivers(&mut h, root, source);
    h.collection.extended = crate::analyzer::collected::extended_classes(root, source);
    h.library_values = super::library_types::values(root, source, super::assertion::Family::Java);
    h.defs = Defs::read(super::assertion::Family::Java, root, source, judged);
    h
}

fn is_java_test(method: Node<'_>, source: &str) -> bool {
    collect_java_method_annotations(method, source)
        .iter()
        .any(|a| crate::analyzer::decl::java_test_annotation(a).is_some())
        || crate::analyzer::decl::java_junit3_test(method, source)
}

/// `throw new AssertionError(…)`, or another of the frameworks' own.
pub(crate) fn throws_assertion_error(statement: &str) -> bool {
    let thrown = statement.trim_start().strip_prefix("throw").unwrap_or("");
    let thrown = thrown.split('(').next().unwrap_or("").trim();
    let thrown = thrown.strip_prefix("new ").unwrap_or(thrown);
    matches!(
        thrown.rsplit('.').next().unwrap_or(thrown).trim(),
        "AssertionError"
            | "AssertionFailedError"
            | "ComparisonFailure"
            | "MultipleFailuresError"
            | "XunitException"
            | "AssertFailedException"
            | "AssertionException"
    )
}

/// What a body does unconditionally, statement by statement: whether one
/// of its own statements raises (`throw`, `raise`), and the helpers its
/// own expression statements call (a bare name, or through `self`/`this`).
/// Statements under a branch, loop or `try` are not unconditional.
fn unconditional_effects(
    body: Node<'_>,
    source: &str,
    raises: &dyn Fn(Node<'_>) -> bool,
) -> (bool, BTreeSet<String>) {
    let mut raised = false;
    let mut calls = BTreeSet::new();
    let mut w = body.walk();
    for stmt in body.named_children(&mut w) {
        if raises(stmt) {
            raised = true;
            break;
        }
        // A statement that can return or leave the body early (`if c:
        // return x`) makes everything after it conditional.
        if may_leave_early(stmt) {
            break;
        }
        if stmt.kind() != "expression_statement" {
            continue;
        }
        let Some(expr) = stmt.named_child(0) else {
            continue;
        };
        let callee = match expr.kind() {
            "call" | "call_expression" => expr.child_by_field_name("function"),
            "method_invocation" => expr
                .child_by_field_name("object")
                .is_none_or(|o| o.kind() == "this")
                .then(|| expr.child_by_field_name("name"))
                .flatten(),
            _ => None,
        };
        if let Some(c) = callee {
            let text = node_text(c, source).trim();
            let (recv, base) = match text.rsplit_once('.') {
                Some((r, b)) => (Some(r.trim()), b.trim()),
                None => (None, text),
            };
            if recv.is_none_or(|r| matches!(r, "self" | "this" | "cls")) && !base.is_empty() {
                calls.insert(base.to_string());
            }
        }
    }
    (raised, calls)
}

/// Whether `n` contains a statement that leaves the enclosing body before
/// its end (`return`, `yield`, `break`, `continue`), not counting nested
/// functions, lambdas and classes, whose statements leave only themselves.
fn may_leave_early(n: Node<'_>) -> bool {
    let mut stack = vec![n];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "return_statement" | "yield" | "yield_expression" | "yield_statement"
            | "break_statement" | "continue_statement" | "goto_statement" => return true,
            "function_definition"
            | "lambda"
            | "class_definition"
            | "function_declaration"
            | "function_expression"
            | "arrow_function"
            | "generator_function"
            | "generator_function_declaration"
            | "method_definition"
            | "class_declaration"
            | "class"
            | "lambda_expression"
            | "method_declaration"
            | "class_body" => continue,
            _ => {}
        }
        let mut w = n.walk();
        stack.extend(n.named_children(&mut w));
    }
    false
}

/// Records `name`'s unconditional effects: always raising, or the helpers
/// it calls unconditionally (for [`FileHelpers::resolve`]).
fn record_unconditional(h: &mut FileHelpers, name: &str, raised: bool, calls: BTreeSet<String>) {
    if raised {
        h.throws.insert(name.to_string());
    } else if !calls.is_empty() {
        h.uncond_calls
            .entry(name.to_string())
            .or_default()
            .extend(calls);
    }
}

/// What a Java `return` statement gives back.
#[derive(Debug, Clone, PartialEq)]
enum JavaReturn {
    /// `return this;`
    This,
    /// `return name(...);` or `return this.name(...);`: a method of the
    /// same object.
    Call(String),
    /// Anything else.
    Other,
}

/// The `return` statements of a method body, not counting those of
/// lambdas, anonymous classes or local classes inside it.
fn java_returns(body: Node<'_>, source: &str) -> Vec<JavaReturn> {
    let mut out = Vec::new();
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "lambda_expression" | "class_body" | "method_declaration" if n.id() != body.id() => {
                continue;
            }
            "return_statement" => {
                let mut w = n.walk();
                let value = n.named_children(&mut w).next();
                out.push(match value {
                    Some(v) if v.kind() == "this" => JavaReturn::This,
                    Some(v)
                        if v.kind() == "method_invocation"
                            && v.child_by_field_name("object")
                                .is_none_or(|o| o.kind() == "this") =>
                    {
                        match v.child_by_field_name("name") {
                            Some(m) => JavaReturn::Call(node_text(m, source).trim().to_string()),
                            None => JavaReturn::Other,
                        }
                    }
                    _ => JavaReturn::Other,
                });
                continue;
            }
            _ => {}
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    out
}

/// Names of fluent methods: every `return` gives back `this`, or the
/// result of another fluent method of the same object
/// (`beginArray() { return openScope(...); }` with
/// `openScope(...) { ...; return this; }`). Discarding what such a call
/// returns discards nothing new. A name declared more than once is fluent
/// only if every declaration is.
fn java_fluent(candidates: &[(String, Vec<JavaReturn>)]) -> BTreeSet<String> {
    let mut fluent: BTreeSet<String> = candidates
        .iter()
        .filter(|(_, r)| !r.is_empty() && r.iter().all(|x| *x != JavaReturn::Other))
        .map(|(n, _)| n.clone())
        .collect();
    // Drop names any declaration of which is not a candidate, then, until
    // nothing changes, names returning a call to a non-fluent method.
    for (name, r) in candidates {
        if r.is_empty() || r.contains(&JavaReturn::Other) {
            fluent.remove(name);
        }
    }
    // Who returns a call of each: a chain of methods is followed once.
    let mut callers: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut dropped: Vec<&str> = Vec::new();
    for (name, r) in candidates {
        for x in r {
            if let JavaReturn::Call(c) = x {
                callers.entry(c).or_default().push(name);
                dropped.extend((!fluent.contains(c)).then_some(c.as_str()));
            }
        }
    }
    while let Some(c) = dropped.pop() {
        for name in callers.remove(c).unwrap_or_default() {
            if fluent.remove(name) {
                dropped.push(name);
            }
        }
    }
    fluent
}

/// True for a Java call that asserts: see [`is_java_assertion_call`].
pub fn java_counts_as_assertion(call: Node<'_>, source: &str, helpers: &FileHelpers) -> bool {
    is_java_assertion_call(call, source, helpers)
}

/// True if pytest or unittest would collect this `function_definition` as
/// a test: named `test_*`, not a fixture, not in `conftest.py`, not nested
/// in another function, and, for a method, inside a test class (named
/// `Test*`, deriving from a `*TestCase`/`Test*` base, or one of `cases`,
/// [`python_test_cases`]). This keeps
/// `Flask.test_client()` or a `test_apps` fixture from counting as tests.
pub fn python_is_test_function<'t>(
    node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    source: &str,
    file: &str,
    mixins: &BTreeSet<String>,
    cases: &BTreeSet<String>,
) -> bool {
    let Some(name) = node.child_by_field_name("name") else {
        return false;
    };
    // pytest's and unittest's default prefix is `test`, so `testFoo` and
    // `testfoo` are collected as well as `test_foo`. Outside a test class,
    // only a file pytest collects (a test file) makes a bare `test` prefix
    // a test: `testing_util()` in production code is not one.
    let name = node_text(name, source).trim();
    if !name.starts_with("test") {
        return false;
    }
    let underscore = name.starts_with("test_");
    let in_test_file =
        !file.is_empty() && crate::language::Language::is_test_file(std::path::Path::new(file));
    if file.rsplit('/').next() == Some("conftest.py") {
        return false;
    }
    let mut outer = fam.parent(node);
    if let Some(p) = outer.filter(|p| p.kind() == "decorated_definition") {
        let mut w = p.walk();
        let is_fixture = p
            .children(&mut w)
            .filter(|c| c.kind() == "decorator")
            .any(|d| makes_fixture(python_decorator(d, source)));
        if is_fixture {
            return false;
        }
    }
    while let Some(p) = outer {
        match p.kind() {
            "function_definition" => return false,
            "class_definition" => {
                let class_name = p
                    .child_by_field_name("name")
                    .map(|n| node_text(n, source).trim())
                    .unwrap_or("");
                let bases = p
                    .child_by_field_name("superclasses")
                    .map(|n| node_text(n, source))
                    .unwrap_or("");
                let test_class = names_a_test(class_name)
                    || bases.contains("Test")
                    || in_test_file && cases.contains(class_name)
                    || mixins.contains(class_name) && !takes_away(node);
                // A bare `test` prefix (`testFoo`) is collected from a
                // `unittest.TestCase`, or by pytest from a test file; in a
                // production file's `class TestReport`, `testify()` is a
                // method, and its findings must not be hidden.
                return test_class && (underscore || bases.contains("TestCase") || in_test_file);
            }
            _ => outer = fam.parent(p),
        }
    }
    underscore || in_test_file
}

/// `def test_saves(self): pass` in a mixin takes the test of another base away.
fn takes_away(function: Node<'_>) -> bool {
    let Some(body) = function.child_by_field_name("body") else {
        return false;
    };
    let mut w = body.walk();
    body.named_children(&mut w).all(|n| match n.kind() {
        "pass_statement" | "comment" => true,
        "expression_statement" => n
            .named_child(0)
            .is_some_and(|e| matches!(e.kind(), "ellipsis" | "string")),
        _ => false,
    })
}

fn names_a_test(class: &str) -> bool {
    class.starts_with("Test") || class.ends_with("Test") || class.ends_with("Tests")
}

/// The classes that are no test classes by their own names and that one
/// extends: `class TestCard(RefundContract)`. One of several classes of a name
/// is not known to be meant.
pub fn python_test_mixins(classes: &[PyClass], cases: &BTreeSet<String>) -> BTreeSet<String> {
    let mut by_name: BTreeMap<&str, Vec<&PyClass>> = BTreeMap::new();
    for c in classes {
        by_name.entry(&c.name).or_default().push(c);
    }
    let of_tests = |c: &&PyClass| {
        c.collected != Some(false)
            && (c.name.starts_with("Test")
                || c.bases.iter().any(|b| b.contains("TestCase"))
                || cases.contains(&c.name))
    };
    // pytest leaves such a class out: `class TestClient(Client)` of a library.
    let made = |c: &PyClass| {
        let by = |m: &String| matches!(m.as_str(), "__init__" | "__new__");
        c.methods.iter().any(by)
    };
    let mut asked: Vec<&PyClass> = classes.iter().filter(of_tests).collect();
    asked.retain(|c| !made(c));
    let mut out = BTreeSet::new();
    while let Some(c) = asked.pop() {
        for b in &c.bases {
            let Some([base]) = by_name.get(b.as_str()).map(Vec::as_slice) else {
                continue;
            };
            let new = !names_a_test(b) && base.collected.is_none() && !made(base);
            if new && out.insert(b.clone()) {
                asked.push(base);
            }
        }
    }
    out
}

/// The classes that unittest and pytest collect for what they extend, however
/// far up: `class Refunds(ShopCase)` where `class ShopCase(TestCase)`. A base
/// that no file defines is a `TestCase` if it is called one. `modules` are the
/// names of the project's own modules, where they are known. A class is one
/// only for sure: left out are one that says `__test__ = False` or inherits
/// it, one that is [`PyClass::hidden`], one with a base that is
/// [`PyClass::changed`] or comes from a module that is not the project's, and
/// a name that several classes have, unless all of them are one.
pub fn python_test_cases(
    classes: &[PyClass],
    modules: Option<&BTreeSet<&str>>,
) -> BTreeSet<String> {
    let mut by_name: BTreeMap<&str, Vec<&PyClass>> = BTreeMap::new();
    let mut extends: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in classes {
        by_name.entry(&c.name).or_default().push(c);
        for b in &c.bases {
            extends.entry(b).or_default().push(&c.name);
        }
    }
    // What is found for a class is asked again of what extends it, until
    // nothing is added.
    let grown = |from: &dyn Fn(&PyClass, &BTreeSet<&str>) -> bool| {
        let mut out: BTreeSet<&str> = BTreeSet::new();
        let mut asked: Vec<&str> = by_name.keys().copied().collect();
        while let Some(name) = asked.pop() {
            let all = by_name.get(name).into_iter().flatten();
            if !out.contains(name) && all.clone().all(|c| from(c, &out)) {
                out.insert(name);
                asked.extend(extends.get(name).into_iter().flatten());
            }
        }
        out
    };
    // One of several of a name is enough.
    let mut changed: BTreeSet<&str> = BTreeSet::new();
    let mut asked: Vec<&str> = (classes.iter().filter(|c| c.changed))
        .map(|c| c.name.as_str())
        .collect();
    while let Some(name) = asked.pop() {
        if changed.insert(name) {
            asked.extend(extends.get(name).into_iter().flatten());
        }
    }
    let ours = |c: &PyClass, base: &str| {
        let mut from = c.from.iter().filter(|(b, _)| b == base);
        modules.is_none_or(|all| from.all(|(_, m)| all.contains(m.as_str())))
    };
    let cases = grown(&|c, known| {
        !c.bases.iter().any(|b| changed.contains(b.as_str()))
            && c.bases.iter().any(|b| {
                let named = b.ends_with("TestCase") && !by_name.contains_key(b.as_str());
                named || known.contains(b.as_str()) && ours(c, b)
            })
    });
    let off = grown(&|c, known| match c.collected {
        Some(on) => !on,
        None => c.bases.iter().any(|b| known.contains(b.as_str())),
    });
    // `del Base` takes no more than that class away.
    let kept = |n: &&str| !off.contains(n) && !by_name[n].iter().any(|c| c.hidden);
    cases.into_iter().filter(kept).map(str::to_string).collect()
}

/// The names of the classes of a project that are [`PyClass::steady`], as all
/// are that they extend; and `TestCase`, where the project has none of its own.
pub fn python_steady(classes: &[PyClass]) -> BTreeSet<String> {
    let written = python_written(classes);
    let all: BTreeSet<&str> = classes.iter().map(|c| c.name.as_str()).collect();
    let mut extends: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in classes {
        for b in &c.bases {
            extends.entry(b).or_default().push(&c.name);
        }
    }
    let known = |b: &str| all.contains(b) || matches!(b, PLAIN_CASE | "TestCase" | "object");
    let mut asked: Vec<&str> = (classes.iter())
        .filter(|c| {
            let made = c.makes.is_subset(&written);
            !c.steady || !made || !c.bases.iter().all(|b| known(b))
        })
        .map(|c| c.name.as_str())
        .collect();
    let mut left = all.clone();
    while let Some(name) = asked.pop() {
        if left.remove(name) {
            asked.extend(extends.get(name).into_iter().flatten());
        }
    }
    left.extend((!all.contains("TestCase")).then_some("TestCase"));
    left.into_iter().map(str::to_string).collect()
}

/// The names among `classes` of those that are the project's own all the way:
/// nothing that they extend is a mock. `class FakeShop(Mock)` is none of them,
/// `class Shop(Generic[T])` and `class Shop(BaseModel)` are.
pub fn python_written(classes: &[PyClass]) -> BTreeSet<String> {
    let is_mock = |name: &str| {
        let name = name.to_ascii_lowercase();
        ["mock", "fake", "stub", "dummy"]
            .iter()
            .any(|w| name.contains(w))
    };
    // The class of a gRPC service, which the real client extends too.
    let is_grpc = |c: &PyClass, b: &str| {
        let mut from = c.from.iter().filter(|(of, _)| *of == b);
        b.ends_with("Stub") && from.any(|(_, m)| m.ends_with("_grpc"))
    };
    let mut left: BTreeSet<&str> = classes.iter().map(|c| c.name.as_str()).collect();
    let mut extends: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut asked = Vec::new();
    for c in classes {
        for b in c.bases.iter().chain(&c.mentions) {
            if left.contains(b.as_str()) {
                extends.entry(b).or_default().push(&c.name);
            } else if is_mock(b) && !is_grpc(c, b)
                || c.from.iter().any(|(of, m)| of == b && is_mock(m))
            {
                asked.push(c.name.as_str());
            }
        }
    }
    while let Some(name) = asked.pop() {
        if left.remove(name) {
            asked.extend(extends.get(name).into_iter().flatten());
        }
    }
    left.into_iter().map(str::to_string).collect()
}

/// [`python_steady`] for the classes of one file, which others may have the
/// names of.
pub fn python_steady_here(classes: &[PyClass], steady: &mut BTreeSet<String>) {
    let here = python_written(classes);
    // The last of a file comes first.
    for c in classes.iter().rev() {
        let plain = |b: &String| matches!(b.as_str(), PLAIN_CASE | "object") || steady.contains(b);
        // What is made of another file's is known where the project is.
        let made = c.makes.is_subset(&here);
        if c.steady && c.bases.iter().all(plain) && (made || steady.contains(&c.name)) {
            steady.insert(c.name.clone());
        } else {
            steady.remove(&c.name);
        }
    }
}

/// The classes a Python file defines.
pub fn python_classes(root: Node<'_>, source: &str) -> Vec<PyClass> {
    let mut out = Vec::new();
    let testcase = python_testcase_names(root, source);
    let text = |n: Node<'_>| node_text(n, source).trim();
    // `from base import PriceTests as Base`
    let mut aliases: BTreeMap<&str, &str> = BTreeMap::new();
    // `base` for what `from tests.base import PriceTests` gives.
    let mut modules: BTreeMap<&str, &str> = BTreeMap::new();
    crate::walk::preorder(root, |n, _| {
        if n.kind() == "import_from_statement" {
            let module = n.child_by_field_name("module_name").map_or("", text);
            let module = module.rsplit('.').next().unwrap_or(module);
            let mut w = n.walk();
            for i in n.children_by_field_name("name", &mut w) {
                let local = i.child_by_field_name("alias").unwrap_or(i);
                modules.insert(text(local), module);
                if let (Some(what), Some(local)) = (
                    i.child_by_field_name("name"),
                    i.child_by_field_name("alias"),
                ) {
                    aliases.insert(text(local), text(what));
                }
            }
        } else if n.kind() == "aliased_import"
            && let (Some(what), Some(local)) = (
                n.child_by_field_name("name"),
                n.child_by_field_name("alias"),
            )
        {
            // `import tests.base as b`
            let what = text(what);
            aliases.insert(text(local), what.rsplit('.').next().unwrap_or(what));
        }
        crate::walk::Visit::Descend
    });
    let named = |written: &str| {
        if testcase.contains(written) {
            return PLAIN_CASE.to_string();
        }
        let last = written.rsplit('.').next().unwrap_or(written);
        aliases.get(written).copied().unwrap_or(last).to_string()
    };
    // A class of another module under a name that pytest collects: imported
    // so, assigned, or made by `type("TestB", (PriceTests,), {})`.
    let also = |name: &str, bases: Vec<String>| PyClass {
        name: name.to_string(),
        bases,
        ..PyClass::default()
    };
    for (local, what) in &aliases {
        // `from unittest.mock import Mock as Shop`, beside a class `Shop`.
        let double = modules.get(local) == Some(&"mock");
        if local.starts_with("Test") && !testcase.contains(*local) || double {
            out.push(also(local, vec![(*what).to_string()]));
        }
    }
    // The module a base comes from: `b.ShopCase`, `ShopCase`.
    let module_of = |written: &str| {
        let module = match written.rsplit_once('.') {
            Some((m, _)) => {
                let m = m.rsplit('.').next().unwrap_or(m);
                aliases.get(m).copied().unwrap_or(m)
            }
            None => modules.get(written).copied()?,
        };
        (!module.is_empty()).then(|| module.to_string())
    };
    let gone = python_taken(root, source);
    let module = super::py_base_tests::Module::new(root, source);
    let mut stack = vec![(root, false, true)];
    while let Some((n, decorated, top)) = stack.pop() {
        if n.kind() == "assignment"
            && let (Some(l), Some(r)) = (
                n.child_by_field_name("left"),
                n.child_by_field_name("right"),
            )
            && text(l).starts_with("Test")
            && matches!(r.kind(), "identifier" | "attribute")
        {
            out.push(also(text(l), vec![named(text(r))]));
        }
        if n.kind() == "call"
            && n.child_by_field_name("function")
                .is_some_and(|f| text(f) == "type")
            && let Some(args) = n.child_by_field_name("arguments")
            && let (Some(name), Some(bases)) = (args.named_child(0), args.named_child(1))
        {
            let mut w = bases.walk();
            let bases = bases
                .named_children(&mut w)
                .filter(|b| matches!(b.kind(), "identifier" | "attribute"))
                .map(|b| named(text(b)))
                .collect();
            out.push(also(text(name).trim_matches(['"', '\'']), bases));
        }
        if n.kind() == "class_definition"
            && let Some(name) = n.child_by_field_name("name")
        {
            let mut bases = Vec::new();
            let mut opaque = decorated;
            let mut mentions = Vec::new();
            let mut from = Vec::new();
            if let Some(sup) = n.child_by_field_name("superclasses") {
                let mut w = sup.walk();
                for b in sup.named_children(&mut w) {
                    if matches!(b.kind(), "identifier" | "attribute") {
                        let base = named(text(b));
                        from.extend(module_of(text(b)).map(|m| (base.clone(), m)));
                        bases.push(base);
                    } else if b.kind() != "comment" {
                        opaque = true;
                        mentions.extend(
                            node_text(b, source)
                                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                                .map(str::to_string),
                        );
                    }
                }
            }
            let mut methods = Vec::new();
            let mut conditional = Vec::new();
            let mut collected = None;
            let class = text(name);
            // A test, or what decides about all of them, is given a value.
            let mut set = gone.inside.contains(class);
            let mut decides = decorated || opaque;
            if decorated && makes_constructor(n, source) {
                // What a data class adds is known.
                opaque = !mentions.is_empty();
                methods.push("__init__".to_string());
            }
            if let Some(body) = n.child_by_field_name("body") {
                let mut w = body.walk();
                for item in body.named_children(&mut w) {
                    if item.kind() == "expression_statement"
                        && let Some(a) = item.named_child(0).filter(|a| a.kind() == "assignment")
                        && let (Some(l), Some(r)) = (
                            a.child_by_field_name("left"),
                            a.child_by_field_name("right"),
                        )
                    {
                        match text(l) {
                            "__test__" => {
                                collected = match r.kind() {
                                    "true" => Some(true),
                                    "false" => Some(false),
                                    _ => None,
                                };
                                set |= collected.is_none();
                            }
                            "pytestmark" | "__unittest_skip__" => decides = true,
                            l => set |= l.starts_with("test"),
                        }
                    }
                    let def = if item.kind() == "decorated_definition" {
                        item.child_by_field_name("definition")
                    } else {
                        Some(item)
                    };
                    if let Some(d) = def.filter(|d| d.kind() == "function_definition")
                        && let Some(m) = d.child_by_field_name("name")
                    {
                        methods.push(node_text(m, source).trim().to_string());
                    } else if def.is_some_and(|d| d.kind().ends_with("_statement")) {
                        crate::walk::preorder(item, |n, _| match n.kind() {
                            "class_definition" | "expression_statement" => crate::walk::Visit::Skip,
                            "function_definition" => {
                                conditional.extend(
                                    n.child_by_field_name("name")
                                        .map(|m| node_text(m, source).trim().to_string()),
                                );
                                crate::walk::Visit::Skip
                            }
                            _ => crate::walk::Visit::Descend,
                        });
                    }
                }
            }
            let has = |names: &[&str]| {
                let mut all = methods.iter().chain(&conditional);
                all.any(|m| names.contains(&m.as_str()))
            };
            set |= has(&["run", "__call__"]);
            decides |= set || has(&["__init_subclass__", "__new__", "__getattribute__"]);
            out.push(PyClass {
                name: class.to_string(),
                bases,
                methods,
                conditional,
                opaque,
                mentions,
                collected,
                hidden: !top || set || gone.all || gone.names.contains(class),
                changed: decides,
                steady: !opaque && !decides && module.steady.contains_key(&n.start_byte()),
                makes: module.made.clone(),
                from,
            });
        }
        let decorated = n.kind() == "decorated_definition";
        let top = top && (decorated || n.kind() == "module");
        let mut w = n.walk();
        stack.extend(n.children(&mut w).map(|c| (c, decorated, top)));
    }
    out
}

/// What a Python module takes away again of what it defines.
#[derive(Default)]
struct PyTaken<'s> {
    /// The names it deletes, or gives to something else.
    names: BTreeSet<&'s str>,
    /// The names of what it sets something in: `Base.test_x = None`.
    inside: BTreeSet<&'s str>,
    /// It has its names from `globals()`: any may be another.
    all: bool,
}

fn python_taken<'s>(root: Node<'_>, source: &'s str) -> PyTaken<'s> {
    let mut out = PyTaken::default();
    if !source.contains("class ") {
        return out;
    }
    // `Base`, or what is before the dot in `Base.test_x`.
    let mut note = |n: Node<'_>, inside: bool| {
        crate::walk::preorder(n, |c, _| match c.kind() {
            "identifier" => {
                let to = if inside {
                    &mut out.inside
                } else {
                    &mut out.names
                };
                to.insert(node_text(c, source));
                crate::walk::Visit::Skip
            }
            "attribute" => {
                let object = c.child_by_field_name("object");
                if let Some(o) = object.filter(|o| o.kind() == "identifier") {
                    out.inside.insert(node_text(o, source));
                }
                crate::walk::Visit::Skip
            }
            "subscript" | "call" => crate::walk::Visit::Skip,
            _ => crate::walk::Visit::Descend,
        });
    };
    let mut all = false;
    crate::walk::preorder(root, |n, _| {
        match n.kind() {
            "delete_statement" => note(n, false),
            "assignment" => {
                if let Some(l) = n.child_by_field_name("left") {
                    note(l, false);
                }
            }
            "call" => {
                let f = n.child_by_field_name("function");
                let of = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0));
                match (f.map_or("", |f| node_text(f, source)), of) {
                    ("setattr" | "delattr", Some(of)) => note(of, true),
                    ("globals", _) => all = true,
                    _ => {}
                }
            }
            _ => {}
        }
        crate::walk::Visit::Descend
    });
    out.all = all;
    out
}

/// Whether a decorated class is a data class, with an `__init__` made for
/// it: `@dataclass`, `@attrs.define`.
fn makes_constructor(class: Node<'_>, source: &str) -> bool {
    // The decorators come right before it.
    let mut at = class.prev_named_sibling();
    let mut found = false;
    while let Some(d) = at.filter(|d| matches!(d.kind(), "decorator" | "comment")) {
        let text = python_decorator(d, source);
        let name = text.trim_start_matches('@').split('(').next().unwrap_or("");
        if d.kind() == "decorator" {
            // Another may do anything.
            if !matches!(
                name.trim(),
                "dataclass" | "dataclasses.dataclass" | "attr.s" | "attrs.define" | "define"
            ) || text.contains("init")
            {
                return false;
            }
            found = true;
        }
        at = d.prev_named_sibling();
    }
    found
}

/// `Base.method` for every method of a class that one extending it, directly
/// or not, defines again (by class name, across the repository).
pub fn python_overridden(classes: &[PyClass]) -> BTreeSet<String> {
    let mut bases_of: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    // Method → the classes that define it, and those of them that do
    // whatever happens.
    let mut defined: BTreeMap<&str, (BTreeSet<&str>, BTreeSet<&str>)> = BTreeMap::new();
    for c in classes {
        let name = c.name.as_str();
        let bases = c.bases.iter().map(String::as_str).filter(|b| *b != name);
        bases_of.entry(name).or_default().extend(bases);
        for m in &c.methods {
            let (all, always) = defined.entry(m).or_default();
            all.insert(name);
            always.insert(name);
        }
        for m in &c.conditional {
            defined.entry(m).or_default().0.insert(name);
        }
    }
    let mut out = BTreeSet::new();
    // The methods of one class mostly have the same classes above them.
    const KEPT: usize = 1 << 20;
    let mut known: BTreeMap<Vec<&str>, BTreeSet<&str>> = BTreeMap::new();
    let mut kept = 0;
    for (method, (all, always)) in &defined {
        // Most methods are of one class, and override nothing.
        if all.len() < 2 {
            continue;
        }
        // All that is above any of them, once: a class in a circle of bases
        // is as good as any other.
        let above = |c: &&str| bases_of.get(*c).into_iter().flatten().copied();
        let from: Vec<&str> = (always.iter().copied())
            .filter(|c| bases_of.get(c).is_some_and(|b| !b.is_empty()))
            .collect();
        let of = |seen: &BTreeSet<&str>| {
            let found: Vec<String> = (all.iter())
                .filter(|a| seen.contains(*a))
                .map(|a| format!("{a}.{method}"))
                .collect();
            found
        };
        if let Some(seen) = known.get(&from) {
            out.extend(of(seen));
            continue;
        }
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut todo: Vec<&str> = from.iter().flat_map(above).collect();
        while let Some(a) = todo.pop() {
            if seen.insert(a) {
                todo.extend(above(&a));
            }
        }
        out.extend(of(&seen));
        kept += seen.len();
        if kept < KEPT {
            known.insert(from, seen);
        }
    }
    out
}

/// The name of the class a function is a method of, if any.
pub fn python_enclosing_class<'t>(
    node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    source: &str,
) -> Option<String> {
    let mut cur = fam.parent(node);
    while let Some(p) = cur {
        match p.kind() {
            "class_definition" => {
                return p
                    .child_by_field_name("name")
                    .map(|n| node_text(n, source).trim().to_string());
            }
            "function_definition" => return None,
            _ => cur = fam.parent(p),
        }
    }
    None
}

/// True for a Python call that asserts: unittest's `self.assert*` and
/// `self.fail`, `pytest.raises`, `pytest.fail`, `unittest.mock`'s assertion
/// methods (`m.assert_called_once_with(..)`), the `numpy`/`pandas` testing
/// modules and snapshot matchers. A helper merely named `assert_*` is not
/// credited by its name: it counts only once resolved and seen to assert.
pub fn python_call_asserts(call: Node<'_>, source: &str, names: &super::py_names::Names) -> bool {
    const MOCK_ASSERTS: [&str; 14] = [
        "assert_called",
        "assert_called_once",
        "assert_called_with",
        "assert_called_once_with",
        "assert_not_called",
        "assert_any_call",
        "assert_has_calls",
        "assert_awaited",
        "assert_awaited_once",
        "assert_awaited_with",
        "assert_any_await",
        "assert_has_awaits",
        "assert_awaited_once_with",
        "assert_not_awaited",
    ];
    let call_text = node_text(call, source);
    let written = call_text.split('(').next().unwrap_or("").trim();
    let callee = super::py_names::canonical(names, written, call.start_byte());
    let callee: &str = &callee;
    // `m.sent("x").assert_called_once()`: what is called, whatever its
    // receiver looks like.
    let method = call
        .child_by_field_name("function")
        .filter(|f| f.kind() == "attribute")
        .and_then(|f| f.child_by_field_name("attribute"))
        .map_or("", |m| node_text(m, source));
    call_text.starts_with("self.assert")
        || callee == "self.fail"
        || callee == "RaisesGroup"
        || MOCK_ASSERTS.contains(&method)
        // `torch.testing.assert_close`, `xarray.testing.assert_equal`.
        || callee.contains(".testing.assert_")
        // As usually imported, where the import is not seen.
        || callee.starts_with("npt.assert_")
        || callee.starts_with("np.testing.assert")
        || callee.starts_with("pd.testing.assert")
        || callee.starts_with("snapshot.assert_")
        // Playwright's `expect(page).to_have_title("x")`: `expect(page)`
        // alone checks nothing.
        || (matches!(callee, "expect" | "playwright.sync_api.expect" | "playwright.async_api.expect")
            && [".to_", ".not_to_"]
                .iter()
                .any(|m| super::py_names::then(call_text).starts_with(m)))
        || super::py_names::is_assertion(callee, method, call_text)
}

/// Collects Python helpers: functions not named `test_*` whose body asserts
/// (`assert`, `raise AssertionError`, [`python_call_asserts`]), and what
/// each calls.
pub fn python_file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let mut h = FileHelpers {
        foreign: python_stdlib_bindings(root, source),
        library_values: super::library_types::values(
            root,
            source,
            super::assertion::Family::Python,
        ),
        ..FileHelpers::default()
    };
    let imported = python_testing_imports(root, source);
    h.shapes = super::shapes::python(root, source);
    h.py_names = super::py_names::imported(root, source);
    h.mocks = super::py_names::mocks(root, source);
    let fam = crate::walk::Links::new(root);
    let none = BTreeSet::new();
    let own = FileHelpers {
        py_names: h.py_names.clone(),
        mocks: h.mocks.clone(),
        ..FileHelpers::default()
    };
    let (mut bodies, mut tests) = (Vec::new(), Vec::new());
    crate::walk::preorder(root, |n, _| {
        if n.kind() != "function_definition" {
            return crate::walk::Visit::Descend;
        }
        let body = n.child_by_field_name("body");
        if python_is_test_function(n, &fam, source, "", &none, &none) {
            // No one can call another through `super()`.
            if python_enclosing_class(n, &fam, source).is_some() {
                tests.extend(body);
            }
            return crate::walk::Visit::Descend;
        }
        bodies.extend(body);
        crate::walk::Visit::Skip
    });
    let of_tests =
        crate::analyzer::inert::Reach::new(tests, source, super::assertion::Family::Python, &own);
    let reach =
        crate::analyzer::inert::Reach::new(bodies, source, super::assertion::Family::Python, &own);
    let lost = crate::analyzer::pools::lost(root, source);
    let mut called_plainly = BTreeSet::new();
    let mut judged = BTreeMap::new();
    let module = super::py_base_tests::Module::new(root, source);
    let imports = super::py_base_tests::Imports::new(root, source, &h.foreign);
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Some(never) = super::py_names::only_for_types(n, source) {
            let mut w = n.walk();
            stack.extend(n.children(&mut w).filter(|c| *c != never));
            continue;
        }
        if n.kind() == "function_definition"
            && let (Some(name), Some(body)) =
                (n.child_by_field_name("name"), n.child_by_field_name("body"))
        {
            let name = node_text(name, source).trim().to_string();
            // `ready()` never calls a class's `ready`: a method is known as
            // `self.ready`.
            let class = python_enclosing_class(n, &fam, source);
            let called = match &class {
                Some(_) => format!("self.{name}"),
                None => name.clone(),
            };
            let of_class = class.map(|class| format!("{class}.{name}"));
            if n.child(0).is_some_and(|c| c.kind() == "async")
                && fam
                    .parent(n)
                    .is_none_or(|p| p.kind() != "decorated_definition")
            {
                h.coroutines.extend(of_class.into_iter().chain([called]));
            } else {
                called_plainly.extend(of_class.into_iter().chain([called]));
            }
            // A test method is judged as well: `super().test_total()` earns what
            // the test above does. One that is skipped checks nothing.
            let test = python_is_test_function(n, &fam, source, "", &none, &none);
            let class = module.steady.range(..n.start_byte()).next_back();
            let above = (class.filter(|c| test && n.start_byte() < *c.1))
                .and_then(|_| super::py_base_tests::dependable(n, &fam, source, &imports, &module));
            let hollow = test && above.is_none();
            if hollow {
                judged.insert(
                    body.start_byte(),
                    Judged {
                        test: Some(String::new()),
                        ..Judged::default()
                    },
                );
            } else {
                let reach = if test { &of_tests } else { &reach };
                let mut asserts = false;
                // By more than what the class may define itself.
                let (mut by_itself, mut named) = (false, BTreeSet::new());
                let (mut counts, mut spreads) = (false, BTreeSet::new());
                let mut callees = BTreeSet::new();
                let mut sites = BTreeSet::new();
                let mut gives = BTreeSet::new();
                let gathered = match way_to_fail(&name) {
                    // `assert_any(*found)` is there to look at them.
                    Some(_) => BTreeSet::new(),
                    None => python_gathered(n, body, source),
                };
                let mut inner = vec![body];
                while let Some(c) = inner.pop() {
                    match c.kind() {
                        // Only an assertion that is not tautological
                        // (`assert v == v`) checks something.
                        "assert_statement" => {
                            if checks_something(c, source, super::assertion::Family::Python)
                                && reach.counts(c)
                            {
                                asserts = true;
                                let given = python_asks_for_arguments(c, &gathered, source);
                                counts |= given;
                                by_itself |= !given;
                            }
                        }
                        "raise_statement" if node_text(c, source).contains("AssertionError") => {
                            asserts |= reach.counts(c);
                            by_itself |= reach.counts(c);
                        }
                        "call" if reach.counts(c) => {
                            // Its text is looked through: that of each call
                            // in one another holds the rest.
                            crate::walk::count(c.byte_range().len() / 16);
                            if python_call_asserts(c, source, &h.py_names)
                                && !is_chain_receiver(c, source)
                                && checks_something(c, source, super::assertion::Family::Python)
                            {
                                asserts = true;
                                let own = c
                                    .child_by_field_name("function")
                                    .map(|f| as_written(node_text(f, source)))
                                    .filter(|f| f.starts_with("self.assert"));
                                match own {
                                    Some(f) => drop(named.insert(f)),
                                    None => by_itself = true,
                                }
                            }
                            let family = super::assertion::Family::Python;
                            // What fails in it, nobody hears of.
                            if !lost.contains(&(c.start_byte(), c.end_byte())) {
                                let given = super::references::given(c, source, family);
                                gives.extend(given.into_iter().map(|r| (r.name, r.to, r.nth)));
                            }
                            if let Some(f) = c.child_by_field_name("function") {
                                by_itself |= imported.contains(node_text(f, source).trim());
                                asserts |= imported.contains(node_text(f, source).trim());
                                callees.insert(base_name(node_text(f, source)).to_string());
                                sites.insert(as_written(node_text(f, source)));
                                if super::defs::spreads(c) {
                                    spreads.insert(as_written(node_text(f, source)));
                                }
                            }
                        }
                        // A nested function is a helper of its own.
                        "function_definition" => continue,
                        _ => {}
                    }
                    let mut w = c.walk();
                    inner.extend(c.children(&mut w));
                }
                // A fixture that gives the test a function: calling the one is
                // calling the other.
                if let Some(given) = python_given_function(n, body, &fam, source) {
                    callees.insert(given.to_string());
                    sites.insert(given.to_string());
                }
                judged.insert(
                    body.start_byte(),
                    Judged {
                        swallows: python_swallows(body, source),
                        named,
                        counts,
                        spreads,
                        gives,
                        test: above,
                        ..Judged::plain(by_itself, sites.clone())
                    },
                );
                if test {
                    let mut w = n.walk();
                    stack.extend(n.children(&mut w));
                    continue;
                }
                // What it returns: nothing, its receiver, or a value.
                match python_returns(body, source) {
                    PyReturns::Nothing => {
                        h.no_return.insert(name.clone());
                    }
                    // `return self`: the object the caller already has, so
                    // discarding it discards nothing.
                    PyReturns::Receiver => {
                        h.no_return.insert(name.clone());
                        h.returns_receiver.insert(name.clone());
                    }
                    PyReturns::Value => {
                        h.returns_value.insert(name.clone());
                    }
                }
                if asserts {
                    h.asserting.insert(name);
                } else {
                    let (raised, calls) = unconditional_effects(body, source, &|s| {
                        s.kind() == "raise_statement"
                            && !node_text(s, source).contains("AssertionError")
                    });
                    record_unconditional(&mut h, &name, raised, calls);
                    h.record_call_sites(&name, sites);
                    h.record_calls(&name, callees);
                }
            }
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    h.coroutines.retain(|c| !called_plainly.contains(c));
    note_receivers(&mut h, root, source);
    h.defs = Defs::read(super::assertion::Family::Python, root, source, judged);
    h.used = crate::analyzer::unwritten::used(root, &fam, source);
    h
}

/// The parameters of a Python function that gather arguments (`*queries`,
/// `**options`), without those it gives another value.
fn python_gathered<'t>(function: Node<'_>, body: Node<'_>, source: &'t str) -> BTreeSet<&'t str> {
    let mut gathered = BTreeSet::new();
    let Some(params) = function.child_by_field_name("parameters") else {
        return gathered;
    };
    let mut w = params.walk();
    for p in params.named_children(&mut w) {
        // `*queries: str` has the pattern inside.
        let p = match p.kind() {
            "typed_parameter" => p.named_child(0).unwrap_or(p),
            _ => p,
        };
        if matches!(p.kind(), "list_splat_pattern" | "dictionary_splat_pattern")
            && let Some(name) = p.named_child(0)
        {
            gathered.insert(node_text(name, source).trim());
        }
    }
    if gathered.is_empty() {
        return gathered;
    }
    crate::walk::preorder(body, |n, _| {
        let changed = match n.kind() {
            "function_definition" => return crate::walk::Visit::Skip,
            "assignment" | "augmented_assignment" | "for_statement" => {
                n.child_by_field_name("left")
            }
            "named_expression" => n.child_by_field_name("name"),
            // `options.update(load())`.
            "attribute"
                if n.child_by_field_name("attribute")
                    .is_some_and(|a| matches!(node_text(a, source), "update" | "setdefault")) =>
            {
                n.child_by_field_name("object")
            }
            _ => None,
        };
        if let Some(changed) = changed {
            crate::walk::preorder(changed, |c, _| {
                if c.kind() == "identifier" {
                    gathered.remove(node_text(c, source).trim());
                }
                crate::walk::Visit::Descend
            });
        }
        crate::walk::Visit::Descend
    });
    gathered
}

/// Whether a Python `assert` only asks that arguments were given (`assert
/// queries`, `assert len(queries) == 2`): that is about the call as it is
/// written, not about what is tested.
fn python_asks_for_arguments(assert: Node<'_>, gathered: &BTreeSet<&str>, source: &str) -> bool {
    let Some(condition) = assert.named_child(0).filter(|_| !gathered.is_empty()) else {
        return false;
    };
    let mut asks = false;
    let mut next = vec![condition];
    while let Some(n) = next.pop() {
        match n.kind() {
            "identifier" if gathered.contains(node_text(n, source).trim()) => asks = true,
            "integer" => {}
            "call"
                if n.child_by_field_name("function")
                    .is_some_and(|f| node_text(f, source).trim() == "len") =>
            {
                next.extend(n.child_by_field_name("arguments"));
            }
            "not_operator"
            | "boolean_operator"
            | "comparison_operator"
            | "argument_list"
            | "parenthesized_expression" => {
                let mut w = n.walk();
                next.extend(n.named_children(&mut w));
            }
            _ => return false,
        }
    }
    asks
}

/// Whether a Python function defines one that catches a failed assertion and
/// goes on: a decorator that does that to the function it is given.
fn python_swallows(body: Node<'_>, source: &str) -> bool {
    let mut w = body.walk();
    let inner: Vec<Node<'_>> = body
        .named_children(&mut w)
        .map(|n| match n.kind() {
            "decorated_definition" => n.child_by_field_name("definition").unwrap_or(n),
            _ => n,
        })
        .filter(|n| n.kind() == "function_definition")
        .filter_map(|n| n.child_by_field_name("body"))
        .collect();
    // The function it is written on.
    let given = body
        .parent()
        .and_then(|f| f.child_by_field_name("parameters"))
        .and_then(|p| p.named_child(0))
        .map_or("", |p| node_text(p, source));
    if given.is_empty() {
        return false;
    }
    // Each with whether what it raises is caught there.
    let mut stack: Vec<(Node<'_>, bool)> = inner.into_iter().map(|n| (n, false)).collect();
    let mut swallows = false;
    while let Some((n, caught)) = stack.pop() {
        match n.kind() {
            "function_definition" | "lambda" => {
                // Called later, by something else.
                if node_text(n, source).contains(given) {
                    return false;
                }
                continue;
            }
            "identifier" if node_text(n, source) == given => {
                if !caught {
                    return false;
                }
                swallows = true;
            }
            _ => {}
        }
        let mut w = n.walk();
        let kids: Vec<Node<'_>> = n.named_children(&mut w).collect();
        let drops = n.kind() == "try_statement" && {
            let mut handlers = kids.iter().filter(|c| c.kind() == "except_clause");
            handlers.any(|h| python_drops(*h, source))
        };
        stack.extend(kids.into_iter().map(|c| {
            let tried = drops && c.kind() == "block";
            (c, caught || tried)
        }));
    }
    swallows
}

/// Whether an `except` clause catches what a failed assertion raises and says
/// nothing of it to anyone.
fn python_drops(clause: Node<'_>, source: &str) -> bool {
    let text = node_text(clause, source);
    let (caught, handler) = text.split_once(':').unwrap_or((text, ""));
    let broad = caught.trim() == "except"
        || ["AssertionError", "Exception"]
            .iter()
            .any(|e| caught.contains(e));
    // `except Exception as e: future.set_exception(e)`
    let kept = caught.split_once(" as ").is_some_and(|(_, name)| {
        handler
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| w == name.trim())
    });
    broad
        && !kept
        && !["raise", "assert", "fail", "exit", "exc", "traceback"]
            .iter()
            .any(|w| handler.contains(w))
}

/// The function defined in a pytest fixture that the fixture returns or
/// yields: `def check(n): …` with `return check`.
fn python_given_function<'t>(
    fixture: Node<'t>,
    body: Node<'t>,
    fam: &crate::walk::Links<'t>,
    source: &'t str,
) -> Option<&'t str> {
    let decorated = fam
        .parent(fixture)
        .filter(|p| p.kind() == "decorated_definition")?;
    let mut w = decorated.walk();
    decorated
        .named_children(&mut w)
        .filter(|d| d.kind() == "decorator")
        .any(|d| makes_fixture(python_decorator(d, source)))
        .then_some(())?;
    let mut w = body.walk();
    let statements: Vec<Node<'_>> = body.named_children(&mut w).collect();
    let given = statements.iter().rev().find_map(|s| {
        let s = if s.kind() == "expression_statement" {
            s.named_child(0)?
        } else {
            *s
        };
        matches!(s.kind(), "return_statement" | "yield")
            .then(|| s.named_child(0))
            .flatten()
            .filter(|v| v.kind() == "identifier")
            .map(|v| node_text(v, source))
    })?;
    statements
        .iter()
        .any(|s| {
            s.kind() == "function_definition"
                && s.child_by_field_name("name")
                    .is_some_and(|n| node_text(n, source) == given)
        })
        .then_some(given)
}

/// What a Python function gives back.
enum PyReturns {
    /// No `return` with a value and no `yield`.
    Nothing,
    /// Every `return` gives back `self`.
    Receiver,
    Value,
}

/// What a Python function body returns, not counting nested functions,
/// lambdas and classes.
fn python_returns(body: Node<'_>, source: &str) -> PyReturns {
    let mut any_value = false;
    let mut all_self = true;
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        match n.kind() {
            "function_definition" | "lambda" | "class_definition" => continue,
            "yield" => return PyReturns::Value,
            "return_statement" => {
                if let Some(v) = n.named_child(0) {
                    any_value = true;
                    all_self &= node_text(v, source).trim() == "self";
                }
                continue;
            }
            _ => {}
        }
        let mut w = n.walk();
        stack.extend(n.named_children(&mut w));
    }
    match (any_value, all_self) {
        (false, _) => PyReturns::Nothing,
        (true, true) => PyReturns::Receiver,
        (true, false) => PyReturns::Value,
    }
}

/// Assertions a file imports by name from a library's `testing` module
/// (`from numpy.testing import assert_allclose`): theirs by the import, not
/// by a name any helper could have.
pub fn python_testing_imports(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        if item.kind() != "import_from_statement" {
            continue;
        }
        let text = node_text(item, source).trim();
        let Some((module, names)) = text
            .strip_prefix("from ")
            .and_then(|rest| rest.split_once(" import "))
        else {
            continue;
        };
        let library = matches!(
            module.trim(),
            "numpy.testing"
                | "pandas.testing"
                | "polars.testing"
                | "xarray.testing"
                | "torch.testing"
        );
        if !library {
            continue;
        }
        for n in import_list(names).split(',') {
            let (name, local) = match n.trim().split_once(" as ") {
                Some((name, local)) => (name.trim(), local.trim()),
                None => (n.trim(), n.trim()),
            };
            if name.starts_with("assert_") {
                out.insert(local.to_string());
            }
        }
    }
    out
}

/// A decorator without the comment behind it, which is in its node:
/// `@pytest.mark.skip  # flaky`.
pub fn python_decorator<'s>(decorator: Node<'_>, source: &'s str) -> &'s str {
    let mut w = decorator.walk();
    let end = decorator
        .named_children(&mut w)
        .find(|c| c.kind() != "comment")
        .map_or(decorator.end_byte(), |c| c.end_byte());
    source
        .get(decorator.start_byte()..end)
        .unwrap_or("")
        .trim_end()
}

/// Whether a decorator makes a fixture of its function: `@pytest.fixture`,
/// `@my_fixture(…)`. `@pytest.mark.usefixtures("db")` is a test's.
pub(super) fn makes_fixture(decorator: &str) -> bool {
    let name = decorator.split('(').next().unwrap_or(decorator);
    name.contains("fixture") && !name.contains("usefixtures")
}

/// What the lines `from a.b import c as d` of a Python file import: the last
/// segment of the module, the name there and the name here.
pub fn python_from_imports(source: &str) -> Vec<(&str, &str, &str)> {
    let mut out = Vec::new();
    for (at, _) in source.match_indices("from ") {
        if at > 0 && !source[..at].ends_with('\n') {
            continue;
        }
        let rest = &source[at + "from ".len()..];
        let line = rest.split('\n').next().unwrap_or(rest);
        let Some((module, _)) = line.split_once(" import ") else {
            continue;
        };
        let names = &rest[module.len() + " import ".len()..];
        let names = match names.trim_start().strip_prefix('(') {
            Some(list) => list.split(')').next().unwrap_or(""),
            None => names.split('\n').next().unwrap_or(""),
        };
        let module = module.trim().rsplit('.').next().unwrap_or("");
        for n in names
            .lines()
            .flat_map(|l| l.split('#').next().unwrap_or("").split(','))
        {
            let (name, local) = n.split_once(" as ").unwrap_or((n, n));
            if !name.trim().is_empty() {
                out.push((module, name.trim(), local.trim()));
            }
        }
    }
    out
}

/// The names of a Python import, without parentheses and the comments that
/// may follow each line.
fn import_list(names: &str) -> String {
    let names: String = names
        .lines()
        .map(|l| l.split('#').next().unwrap_or(l))
        .collect::<Vec<_>>()
        .join(" ");
    names
        .trim()
        .trim_matches(|c| c == '(' || c == ')')
        .to_string()
}

/// Names a Python file binds to standard-library modules or their members
/// at the top level: `import subprocess`, `import subprocess as sp`,
/// `from subprocess import run`.
fn python_stdlib_bindings(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        let text = node_text(item, source).trim();
        match item.kind() {
            "import_statement" => {
                for part in text.trim_start_matches("import").split(',') {
                    let part = part.trim();
                    let (module, local) = match part.split_once(" as ") {
                        Some((m, l)) => (m.trim(), l.trim()),
                        None => (part, part.split('.').next().unwrap_or(part)),
                    };
                    if is_python_stdlib(module.split('.').next().unwrap_or(module)) {
                        out.insert(local.to_string());
                    }
                }
            }
            "import_from_statement" => {
                let Some(rest) = text.strip_prefix("from ") else {
                    continue;
                };
                let Some((module, names)) = rest.split_once(" import ") else {
                    continue;
                };
                if !is_python_stdlib(module.trim().split('.').next().unwrap_or("")) {
                    continue;
                }
                for n in import_list(names).split(',') {
                    let n = n.trim();
                    let local = n.split_once(" as ").map_or(n, |(_, l)| l).trim();
                    if !local.is_empty() && local != "*" {
                        out.insert(local.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// `assert.end()`, in tape and QUnit tests that call their `t` so.
pub(super) fn js_only_runs(fn_text: &str) -> bool {
    fn_text.strip_prefix("assert.").is_some_and(|m| {
        matches!(
            m,
            "end" | "plan" | "comment" | "expect" | "async" | "timeout" | "step" | "teardown"
        )
    })
}

/// True for a JavaScript/TypeScript callee that asserts: `expect(...)`,
/// `assert`/`assert.*`, `expect.assertions`, a supertest-style
/// `request(app)...expect(...)` chain, or a should.js chain.
pub fn js_callee_asserts(fn_text: &str) -> bool {
    fn_text.starts_with("expect(")
        // Vitest and Playwright.
        || fn_text.starts_with("expect.soft(")
        || fn_text.starts_with("expect.poll(")
        // Cypress: `cy.get("a").should("be.visible")`.
        || (fn_text.starts_with("cy.")
            && (fn_text.ends_with(").should") || fn_text.ends_with(").and")))
        || fn_text == "assert"
        // Jasmine's, and Jest's before 27.
        || fn_text == "fail"
        || fn_text.starts_with("assert.") && !js_only_runs(fn_text)
        // node:test's assertions on the test's context.
        || ["t.assert.", "ctx.assert.", "context.assert.", "tc.assert."]
            .iter()
            .any(|a| fn_text.starts_with(a))
        || fn_text.starts_with("expect.") && fn_text.contains("assertions")
        || fn_text.ends_with(".expect") && fn_text.contains(')')
        || fn_text.contains(".should.")
        || fn_text.strip_prefix("t.").is_some_and(|m| {
            // AVA's and tap's assertions on the test's `t`.
            matches!(
                m,
                "is" | "not"
                    | "deepEqual"
                    | "notDeepEqual"
                    | "like"
                    | "true"
                    | "false"
                    | "truthy"
                    | "falsy"
                    | "assert"
                    | "regex"
                    | "notRegex"
                    | "throws"
                    | "throwsAsync"
                    | "notThrows"
                    | "notThrowsAsync"
                    | "snapshot"
                    | "equal"
                    | "same"
                    | "ok"
                    | "match"
            )
                // tape's and tap's other names for them.
                || matches!(
                    m,
                    "deepEquals"
                        | "deepLooseEqual"
                        | "doesNotMatch"
                        | "doesNotThrow"
                        | "emits"
                        | "equals"
                        | "error"
                        | "fail"
                        | "has"
                        | "hasOwnProp"
                        | "hasOwnProps"
                        | "hasProp"
                        | "hasProps"
                        | "hasStrict"
                        | "ifErr"
                        | "ifError"
                        | "isEqual"
                        | "isEquivalent"
                        | "isNot"
                        | "isNotEqual"
                        | "looseEqual"
                        | "matchSnapshot"
                        | "notDeepEquals"
                        | "notEqual"
                        | "notEquals"
                        | "notMatch"
                        | "notOk"
                        | "notSame"
                        | "notStrictEqual"
                        | "rejects"
                        | "resolveMatch"
                        | "resolveMatchSnapshot"
                        | "resolves"
                        | "strictEqual"
                        | "strictNotSame"
                        | "strictSame"
                        | "type"
                )
        })
}

/// The body of a function or arrow expression.
fn js_function_body(v: Node<'_>) -> Option<Node<'_>> {
    if matches!(
        v.kind(),
        "arrow_function" | "function_expression" | "function"
    ) {
        v.child_by_field_name("body")
    } else {
        None
    }
}

/// Collects JavaScript/TypeScript helpers: named functions (declarations,
/// and function or arrow expressions bound to a variable) whose body
/// asserts, and what each calls.
pub fn js_file_helpers(root: Node<'_>, source: &str) -> FileHelpers {
    let quoted =
        |m: &&str| source.contains(&format!("'{m}'")) || source.contains(&format!("\"{m}\""));
    let noting = ["tape", "blue-tape", "tap", "libtap", "ava"];
    let noting = noting.iter().any(quoted);
    let mut h = FileHelpers {
        skip_returns: noting || quoted(&"node:test"),
        keeps_failures: (noting || quoted(&"qunit") || source.contains("QUnit.test("))
            && !source.contains("node:test"),
        counts_assertions: [
            "expect.hasAssertions(",
            "from \"ava\"",
            "from 'ava'",
            "require(\"ava\")",
            "require('ava')",
        ]
        .iter()
        .any(|m| source.contains(m))
            // `beforeEach(() => { expect.assertions(1); })`.
            || source.match_indices("beforeEach(").take(16).any(|(i, _)| {
                let ahead: String = source[i..].chars().take(200).collect();
                ahead.contains("expect.assertions(")
            }),
        lost: crate::analyzer::chains::lost(root, source),
        handlers: crate::analyzer::rejected::read(root, source),
        js_names: super::js_names::read(root, source),
        shapes: super::shapes::js(root, source),
        coroutines: crate::analyzer::js_promises::promising(root, source),
        ..FileHelpers::default()
    };
    // The named functions, in the order they are recorded, and those known
    // by what the module exports or by a field.
    let mut found: Vec<(String, Node<'_>)> = Vec::new();
    let mut unnamed: Vec<Node<'_>> = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let named_body = match n.kind() {
            // `function f() {}`, and a named function expression.
            "function_declaration"
            | "generator_function_declaration"
            | "function_expression"
            | "function" => n
                .child_by_field_name("name")
                .zip(n.child_by_field_name("body")),
            // `const f = () => {}`
            "variable_declarator" => n
                .child_by_field_name("name")
                .zip(n.child_by_field_name("value").and_then(js_function_body)),
            // `exports.f = function () {}`, `module.exports.f = () => {}`
            "assignment_expression" => n
                .child_by_field_name("left")
                .filter(|l| l.kind() == "member_expression")
                .and_then(|l| l.child_by_field_name("property"))
                .zip(n.child_by_field_name("right").and_then(js_function_body)),
            // `{ f: function () {} }`, `{ f() {} }`
            "pair" => n
                .child_by_field_name("key")
                .zip(n.child_by_field_name("value").and_then(js_function_body)),
            "method_definition" => n
                .child_by_field_name("name")
                .zip(n.child_by_field_name("body")),
            _ => None,
        };
        if let Some((name, body)) = named_body
            && matches!(
                name.kind(),
                "identifier" | "property_identifier" | "shorthand_property_identifier"
            )
        {
            found.push((node_text(name, source).trim().to_string(), body));
        } else if n.kind() == "call_expression"
            && n.child_by_field_name("function")
                .is_some_and(|f| node_text(f, source).starts_with("Cypress.Commands."))
        {
            // `Cypress.Commands.add("showsTotal", (total) => { … })`
            let args = n.child_by_field_name("arguments");
            let last = args.and_then(|a| a.named_child(a.named_child_count().checked_sub(1)?));
            unnamed.extend(last.and_then(js_function_body));
        } else if let Some(body) = match n.kind() {
            "export_statement" => ["value", "declaration"]
                .iter()
                .find_map(|f| n.child_by_field_name(f)),
            "assignment_expression" => n.child_by_field_name("right"),
            "field_definition" | "public_field_definition" => n.child_by_field_name("value"),
            _ => None,
        }
        .filter(|v| v.child_by_field_name("name").is_none())
        .and_then(js_function_body)
        {
            unnamed.push(body);
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    // Every body read in one walk: a function nested in another is read
    // once, and what it calls added to the outer one's.
    let all: Vec<Node<'_>> = (found.iter().map(|(_, b)| *b)).chain(unnamed).collect();
    let bodies: std::collections::HashSet<usize> = all.iter().map(|b| b.id()).collect();
    let settings = FileHelpers {
        constants: crate::analyzer::inert::constants(root, source),
        skip_returns: h.skip_returns,
        keeps_failures: h.keeps_failures,
        counts_assertions: h.counts_assertions,
        lost: h.lost.clone(),
        handlers: h.handlers.clone(),
        js_names: h.js_names.clone(),
        ..FileHelpers::default()
    };
    let reach = crate::analyzer::inert::Reach::new(
        all.clone(),
        source,
        super::assertion::Family::JavaScript,
        &settings,
    );
    let guards = source
        .contains("throw ")
        .then(|| crate::analyzer::guards::Guards::new(root, source));
    let summaries = crate::walk::fold_subtrees(
        root,
        &bodies,
        |c, s: &mut crate::analyzer::common::CallSummary| {
            // Without any of these it is empty, and cannot fail.
            if matches!(
                c.kind(),
                "await_expression" | "call_expression" | "new_expression" | "throw_statement"
            ) {
                s.fails();
            }
            // `if (a !== b) throw new Error("not the same")`
            if c.kind() == "throw_statement"
                && let Some(guards) = &guards
                && reach.counts(c)
            {
                s.asserts |= guards.is_said_to_assert(c) && guards.checks(c);
                s.asserts |= guards.in_check(c)
                    && guards.checks(c)
                    && (throws_assertion_error(node_text(c, source)) || guards.compares(c));
            }
            if c.kind() == "call_expression"
                && let Some(f) = js_callee(c)
                && reach.counts(c)
            {
                let text = &*without_types(node_text(f, source));
                // Only an assertion that is not tautological
                // (`expect(v).toEqual(v)`) checks something.
                if (js_callee_asserts(&js_dealias(&h.js_names.aliases, text))
                    || h.js_names.checks(c))
                    && checks_something(c, source, super::assertion::Family::JavaScript)
                {
                    s.asserts = true;
                }
                s.callees.insert(base_name(text).to_string());
                s.sites.insert(as_written(text));
                s.hands_over(c, source, super::assertion::Family::JavaScript);
            }
        },
        crate::analyzer::common::CallSummary::merge,
    );
    let mut judged = BTreeMap::new();
    for body in all {
        let s = &summaries[&body.id()];
        judged.insert(
            body.start_byte(),
            Judged {
                gives: s.gives.clone(),
                ways: s.ways.is_empty().then(BTreeSet::new),
                ..Judged::plain(s.asserts, s.sites.clone())
            },
        );
    }
    for (name, body) in found {
        let s = &summaries[&body.id()];
        if s.asserts {
            h.asserting.insert(name);
        } else {
            if body.kind() == "statement_block" {
                let (raised, calls) =
                    unconditional_effects(body, source, &|s| s.kind() == "throw_statement");
                record_unconditional(&mut h, &name, raised, calls);
            }
            h.record_call_sites(&name, s.sites.clone());
            h.record_calls(&name, s.callees.clone());
        }
    }
    h.foreign = js_package_bindings(root, source);
    h.foreign
        .extend(JS_GLOBALS.iter().map(|g| (*g).to_string()));
    h.library_values =
        super::library_types::values(root, source, super::assertion::Family::JavaScript);
    note_receivers(&mut h, root, source);
    h.defs = Defs::read(super::assertion::Family::JavaScript, root, source, judged);
    h
}

/// Names bound to a package (not a relative path) by `import` or
/// `require`: `import ReactDOM from 'react-dom'`, `import * as fs from
/// 'node:fs'`, `const cp = require('child_process')`.
fn js_package_bindings(root: Node<'_>, source: &str) -> BTreeSet<String> {
    // Path aliases (`@/test/helpers`, `~/utils`, `#helpers`) and test
    // support modules on the module path (`test-utils`) are the project's
    // own, not a package's.
    let is_package = |spec: &str| {
        let spec = spec
            .trim()
            .trim_matches(|c| c == '"' || c == '\'' || c == '`');
        let local_segment = spec.split('/').any(|seg| {
            matches!(
                seg,
                "test"
                    | "tests"
                    | "__tests__"
                    | "spec"
                    | "helpers"
                    | "utils"
                    | "fixtures"
                    | "support"
            ) || seg.ends_with("-utils")
                || seg.ends_with("-helpers")
                || seg.ends_with("_helpers")
        });
        !spec.is_empty()
            && !spec.starts_with(['.', '/', '~', '#'])
            && !spec.starts_with("@/")
            && !local_segment
    };
    let mut out = BTreeSet::new();
    let mut w = root.walk();
    for item in root.named_children(&mut w) {
        match item.kind() {
            "import_statement" => {
                if !item
                    .child_by_field_name("source")
                    .is_some_and(|s| is_package(node_text(s, source)))
                {
                    continue;
                }
                let mut stack = vec![item];
                while let Some(n) = stack.pop() {
                    match n.kind() {
                        "import_specifier" => {
                            if let Some(local) = n
                                .child_by_field_name("alias")
                                .or_else(|| n.child_by_field_name("name"))
                            {
                                out.insert(node_text(local, source).trim().to_string());
                            }
                            continue;
                        }
                        "namespace_import" | "import_clause" => {
                            let mut w2 = n.walk();
                            for c in n.named_children(&mut w2) {
                                if c.kind() == "identifier" {
                                    out.insert(node_text(c, source).trim().to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                    let mut w2 = n.walk();
                    stack.extend(n.named_children(&mut w2));
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                let mut w2 = item.walk();
                for d in item.named_children(&mut w2) {
                    if d.kind() != "variable_declarator" {
                        continue;
                    }
                    let (Some(name), Some(value)) = (
                        d.child_by_field_name("name"),
                        d.child_by_field_name("value"),
                    ) else {
                        continue;
                    };
                    let v: String = node_text(value, source)
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect();
                    if let Some(spec) = v.strip_prefix("require(").and_then(|r| r.strip_suffix(')'))
                        && is_package(spec)
                        && name.kind() == "identifier"
                    {
                        out.insert(node_text(name, source).trim().to_string());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// What a JavaScript or TypeScript call calls. `await load<Row>()` is read as
/// a call of `await load`.
pub(crate) fn js_callee(call: Node<'_>) -> Option<Node<'_>> {
    let f = call.child_by_field_name("function")?;
    match f.kind() {
        "await_expression" | "instantiation_expression" => f.named_child(0),
        _ => Some(f),
    }
}

/// A callee, or a call, as it is written without the types it is given, and
/// without the `await` before them: `expect.soft<number>(x).toBe` is
/// `expect.soft(x).toBe`. Every comparison with the name of a function has to
/// be made on this.
pub(crate) fn without_types(text: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    let text = text.trim();
    let text = match text.strip_prefix("await") {
        Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => text,
    };
    let is_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '?' | '#');
    let head = text.find(|c: char| !is_name(c)).unwrap_or(text.len());
    if head == 0 || !text[head..].starts_with('<') {
        return Cow::Borrowed(text);
    }
    let (mut depth, mut quote, mut last) = (0usize, None, ' ');
    for (i, c) in text[head..].char_indices() {
        match (quote, c) {
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '<') => depth += 1,
            // Not that of `() => void`.
            (None, '>') if last != '=' => depth -= 1,
            _ => {}
        }
        last = c;
        if depth == 0 {
            let rest = text[head + i + 1..].trim_start();
            return match rest.is_empty() || rest.starts_with('(') {
                true => Cow::Owned(format!("{}{rest}", &text[..head])),
                false => Cow::Borrowed(text),
            };
        }
    }
    Cow::Borrowed(text)
}

/// `text` [`without_types`], and with a leading name from
/// [`super::js_names::JsNames::aliases`] replaced by what it stands for
/// (`equal(a, b)` → `assert.equal(a, b)`).
pub fn js_dealias<'t>(
    aliases: &BTreeMap<String, String>,
    text: &'t str,
) -> std::borrow::Cow<'t, str> {
    let text = match without_types(text) {
        std::borrow::Cow::Borrowed(text) => text,
        std::borrow::Cow::Owned(text) => {
            let named = js_dealias(aliases, &text).into_owned();
            return std::borrow::Cow::Owned(named);
        }
    };
    // `require('node:assert').equal(…)`, a module that is given no name.
    if let Some((module, rest)) = super::js_names::required_there(text) {
        return std::borrow::Cow::Owned(match module {
            "" => rest.trim_start().strip_prefix('.').unwrap_or(rest).into(),
            module => format!("{module}{rest}"),
        });
    }
    if aliases.is_empty() {
        return std::borrow::Cow::Borrowed(text);
    }
    let trimmed = text.trim_start();
    let end = trimmed
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .unwrap_or(trimmed.len());
    let (head, rest) = trimmed.split_at(end);
    match aliases.get(head) {
        // `chai.expect(…)`.
        Some(module) if module.is_empty() => match rest.trim_start().strip_prefix('.') {
            Some(rest) => std::borrow::Cow::Borrowed(rest),
            None => std::borrow::Cow::Borrowed(text),
        },
        Some(canon) if rest.is_empty() || rest.trim_start().starts_with(['(', '.']) => {
            std::borrow::Cow::Owned(format!("{canon}{rest}"))
        }
        _ => std::borrow::Cow::Borrowed(text),
    }
}

/// The helpers a file defines, by language.
pub fn file_helpers(
    language: crate::language::Language,
    root: Node<'_>,
    source: &str,
) -> FileHelpers {
    use crate::language::Language;
    let mut h = match language {
        Language::Go => return go_file_helpers(root, source),
        Language::Rust => rust_file_helpers(root, source),
        Language::Java => java_file_helpers(root, source),
        Language::Kotlin => crate::analyzer::kotlin::file_helpers(root, source),
        Language::CSharp => crate::analyzer::csharp::file_helpers(root, source),
        Language::Ruby => crate::analyzer::ruby::file_helpers(root, source),
        Language::Python => python_file_helpers(root, source),
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            js_file_helpers(root, source)
        }
    };
    *h.parked = crate::analyzer::parked::read(language, root, source);
    h
}

/// True for a Python decorator (or marker expression) that always skips a
/// test (`@pytest.mark.skip`, `@unittest.skip("why")`), or skips under a
/// condition that is a literal (`skipif(True)`). Any other conditional skip
/// (`@pytest.mark.skipif(...)`, `@unittest.skipIf(...)`,
/// `@unittest.skipUnless(...)`) guards an environment the test cannot run
/// in; the test runs everywhere else.
pub fn python_is_unconditional_skip_marker(decorator: &str) -> bool {
    let d = decorator.trim().trim_start_matches('@');
    let (name, args) = d.split_once('(').unwrap_or((d, ""));
    let (name, args) = (name.trim(), args.trim_start());
    let given = |literal: &str| {
        args.strip_prefix(literal)
            .is_some_and(|rest| rest.trim_start().starts_with([',', ')']))
    };
    if (matches!(name, "pytest.mark.skipif" | "unittest.skipIf" | "skipIf") && given("True"))
        || (matches!(name, "unittest.skipUnless" | "skipUnless") && given("False"))
    {
        return true;
    }
    // The names come from the framework packs (`pytest.mark.skip`,
    // `unittest.skip`, ...).
    crate::packs::is_skip("python", name)
}

/// The names that a module gives a skip, and nothing else:
/// `later = pytest.mark.skip(reason="…")`, used as `@later`. Any place of the
/// name that is no plain use of it may give it something else.
pub fn python_skips_by_name(root: Node<'_>, source: &str) -> BTreeSet<String> {
    let text = |n: Node<'_>| node_text(n, source).trim();
    let mut names = BTreeSet::new();
    if !source.contains("skip") || source.contains("globals()") {
        return names;
    }
    let mut given = BTreeSet::new();
    let mut w = root.walk();
    for a in root
        .named_children(&mut w)
        .filter_map(|s| s.named_child(0).filter(|a| a.kind() == "assignment"))
    {
        if let (Some(l), Some(r)) = (
            a.child_by_field_name("left"),
            a.child_by_field_name("right"),
        ) && l.kind() == "identifier"
            && matches!(r.kind(), "attribute" | "call")
            && python_is_unconditional_skip_marker(text(r))
        {
            given.insert(l.id());
            names.insert(text(l).to_string());
        }
    }
    if names.is_empty() {
        return names;
    }
    crate::walk::preorder_with(root, root, |n, above| {
        if n.kind() == "identifier" && !given.contains(&n.id()) {
            let used = match above.kind() {
                "argument_list" | "decorator" | "list" => true,
                "call" => above.child(0) == Some(n),
                "assignment" => above.child_by_field_name("right") == Some(n),
                "keyword_argument" => above.child_by_field_name("value") == Some(n),
                _ => false,
            };
            if !used {
                names.remove(text(n));
            }
        }
        Some(n)
    });
    names
}

/// Why a Python test function always skips, if it does: an unconditional
/// skip decorator on the function or on any enclosing class, a
/// `pytestmark = pytest.mark.skip(...)` in an enclosing class or the
/// module, a module-level `pytest.skip(..., allow_module_level=True)`, or a
/// top-level statement of the body (not under `if`/`try`/`with`/a loop)
/// that skips (`pytest.skip(...)`, `self.skipTest(...)`,
/// `raise unittest.SkipTest(...)`).
pub fn python_unconditional_skip<'t>(
    fn_node: Node<'t>,
    fam: &crate::walk::Links<'t>,
    source: &str,
) -> Option<&'static str> {
    if python_decorators_skip(fn_node, fam, source) {
        return Some("decorator");
    }
    if let Some(body) = fn_node.child_by_field_name("body") {
        let mut w = body.walk();
        if body
            .named_children(&mut w)
            .any(|s| python_statement_skips(s, source, false))
        {
            return Some("an unconditional skip in its body");
        }
    }
    // The nearest class or module whose markers skip all its tests,
    // memoized: each scope is read once however many tests it holds.
    let scope = fam.nearest(crate::walk::fact::PY_SKIP_SCOPE, fn_node, |n| {
        match n.kind() {
            "class_definition" => {
                python_decorators_skip(n, fam, source)
                    || n.child_by_field_name("body")
                        .is_some_and(|b| python_block_has_pytestmark_skip(b, source))
            }
            "module" => {
                python_block_has_pytestmark_skip(n, source) || {
                    let mut w = n.walk();
                    n.named_children(&mut w)
                        .any(|s| python_statement_skips(s, source, true))
                }
            }
            _ => false,
        }
    })?;
    Some(if scope.kind() == "module" {
        "a module-level skip"
    } else {
        "a skip marker on its class"
    })
}

fn python_decorators_skip<'t>(def: Node<'t>, fam: &crate::walk::Links<'t>, source: &str) -> bool {
    let Some(parent) = fam
        .parent(def)
        .filter(|p| p.kind() == "decorated_definition")
    else {
        return false;
    };
    let mut w = parent.walk();
    parent
        .children(&mut w)
        .filter(|c| c.kind() == "decorator")
        .any(|d| python_is_unconditional_skip_marker(python_decorator(d, source)))
}

/// `pytestmark = <marker>` or `pytestmark = [<marker>, ...]` directly in
/// `block`, where some marker always skips.
fn python_block_has_pytestmark_skip(block: Node<'_>, source: &str) -> bool {
    let mut w = block.walk();
    block.named_children(&mut w).any(|s| {
        if s.kind() != "expression_statement" {
            return false;
        }
        let Some(a) = s.named_child(0).filter(|a| a.kind() == "assignment") else {
            return false;
        };
        let (Some(l), Some(r)) = (
            a.child_by_field_name("left"),
            a.child_by_field_name("right"),
        ) else {
            return false;
        };
        if node_text(l, source).trim() != "pytestmark" {
            return false;
        }
        match r.kind() {
            "list" | "tuple" => {
                let mut rw = r.walk();
                r.named_children(&mut rw)
                    .any(|m| python_is_unconditional_skip_marker(node_text(m, source)))
            }
            _ => python_is_unconditional_skip_marker(node_text(r, source)),
        }
    })
}

/// True for a statement that skips when it runs. At module level
/// (`module_level`) only `pytest.skip(..., allow_module_level=True)` and
/// `raise unittest.SkipTest(...)` skip the module's tests.
fn python_statement_skips(stmt: Node<'_>, source: &str, module_level: bool) -> bool {
    match stmt.kind() {
        "expression_statement" => {
            let Some(call) = stmt.named_child(0).filter(|c| c.kind() == "call") else {
                return false;
            };
            let Some(f) = call.child_by_field_name("function") else {
                return false;
            };
            let f = node_text(f, source).trim();
            if module_level {
                return f == "pytest.skip"
                    && node_text(call, source).contains("allow_module_level=True");
            }
            matches!(f, "pytest.skip" | "self.skipTest")
        }
        "raise_statement" => {
            let Some(e) = stmt.named_child(0) else {
                return false;
            };
            let callee = if e.kind() == "call" {
                e.child_by_field_name("function")
                    .map(|f| node_text(f, source).trim())
                    .unwrap_or("")
            } else {
                node_text(e, source).trim()
            };
            matches!(
                callee,
                "unittest.SkipTest"
                    | "unittest.case.SkipTest"
                    | "SkipTest"
                    | "pytest.skip.Exception"
                    | "skip.Exception"
            )
        }
        _ => false,
    }
}

/// True when an assertion in `body` (one of the nodes `is_assertion`
/// picks) is not tautological, as CP004 reads it: a helper whose only
/// assertions are `assert x == x` or `assertEquals(v, v)` checks nothing,
/// so a test that calls it is not asserting through it.
///
/// `own_scope` stops at what is not the body's own code (a nested
/// function, which is a helper of its own and is read on its own), so a
/// file of nested helpers is read once, not once per level.
pub(crate) fn asserts_beyond_tautology(
    body: Node<'_>,
    source: &str,
    family: super::assertion::Family,
    is_assertion: &dyn Fn(Node<'_>) -> bool,
    own_scope: &dyn Fn(Node<'_>) -> bool,
) -> bool {
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        if n.id() != body.id() && !own_scope(n) {
            continue;
        }
        if is_assertion(n) {
            if !super::assertion::is_tautological(family, node_text(n, source).trim()) {
                return true;
            }
            // Its arguments hold nothing further.
            continue;
        }
        let mut w = n.walk();
        stack.extend(n.children(&mut w));
    }
    false
}

/// True for a call that is the receiver of a further call in a chain
/// (`assertThat(x)` in `assertThat(x).isEqualTo(y)`): the chain is one
/// assertion, read at its end.
pub(crate) fn is_chain_receiver(call: Node<'_>, source: &str) -> bool {
    source.get(call.end_byte()..).is_some_and(|rest| {
        let rest = rest.trim_start();
        rest.starts_with('.') || rest.starts_with("?.")
    })
}

/// A tautological assertion (CP004) checks nothing: in a helper it does
/// not make the helper an asserting one.
pub(crate) fn checks_something(
    call: Node<'_>,
    source: &str,
    family: super::assertion::Family,
) -> bool {
    !super::assertion::is_tautological(family, node_text(call, source).trim())
}
