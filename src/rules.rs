//! The rule registry: the one table every rule's metadata comes from.
//!
//! README's rule table, `docs/RULES.md`, `codeproof explain`, `codeproof
//! rules` and the SARIF `tool.driver.rules` are all generated from [`RULES`].
//! [`FindingKind`]'s label, id, slug, severity, remediation and examples read
//! it too, so a rule is described in exactly one place. `codeproof rules
//! --sync-docs . --check` (run by the test suite) fails when the generated
//! sections of README.md or docs/RULES.md were edited by hand.

use crate::model::{FindingKind, Severity};
use serde::Serialize;

/// How severe a rule's findings are by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleSeverity {
    Critical,
    High,
    Medium,
    /// A mutation-testing result (CP101), not a static finding.
    Warning,
    /// A file that could not be analysed at all (CP100).
    Error,
}

impl RuleSeverity {
    /// The label used in tables and `explain`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Critical => "Critical",
            Self::High => "High",
            Self::Medium => "Medium",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }

    /// The SARIF `level` of a result of this rule.
    pub fn sarif_level(self) -> &'static str {
        match self {
            Self::Critical | Self::High | Self::Error => "error",
            Self::Medium | Self::Warning => "warning",
        }
    }

    fn finding(self) -> Option<Severity> {
        match self {
            Self::Critical => Some(Severity::Critical),
            Self::High => Some(Severity::High),
            Self::Medium => Some(Severity::Medium),
            Self::Warning | Self::Error => None,
        }
    }
}

/// Where a rule's evidence comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    /// The syntax tree of one file.
    Ast,
    /// Known credential formats in source text.
    Secret,
    /// Assertion data flow within a test (and TS/JS helper summaries).
    DataFlow,
    /// Runtime coverage of the test run.
    Runtime,
    /// A git diff together with runtime coverage.
    DiffCoverage,
    /// Mutation testing.
    Mutation,
    /// Whether the analysis could run at all.
    Analysis,
}

impl EvidenceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ast => "AST",
            Self::Secret => "Secret",
            Self::DataFlow => "Data-Flow",
            Self::Runtime => "Runtime",
            Self::DiffCoverage => "Diff / Coverage",
            Self::Mutation => "Mutation",
            Self::Analysis => "Analysis",
        }
    }
}

/// Every language the analyzers read (with the optional ones built in).
pub const ALL_LANGUAGES: &[&str] = &[
    "Rust",
    "TypeScript",
    "JavaScript",
    "Python",
    "Go",
    "Java",
    "Kotlin",
    "C#",
    "Ruby",
];
const DATAFLOW_LANGUAGES: &[&str] = &[
    "TypeScript",
    "JavaScript",
    "Rust",
    "Python",
    "Go",
    "Java",
    "Kotlin",
    "C#",
    "Ruby",
];
/// Rules whose evidence is a coverage report or a diff apply to any language
/// that report covers; an empty list means that.
const ANY_REPORTED: &[&str] = &[];

/// One rule's metadata.
#[derive(Debug, Clone, Serialize)]
pub struct Rule {
    /// `CP001`..
    pub id: &'static str,
    /// The snake_case name used by `codeproof:ignore[...]` and in JSON.
    pub slug: &'static str,
    /// The human name.
    pub name: &'static str,
    #[serde(skip)]
    pub kind: Option<FindingKind>,
    pub severity: RuleSeverity,
    pub evidence: EvidenceKind,
    /// Languages the rule is implemented for; empty for rules that read a
    /// coverage report or diff and so apply to whatever the report covers.
    pub languages: &'static [&'static str],
    /// One line: what the rule detects (the README table column).
    pub detects: &'static str,
    /// Why a finding matters.
    pub rationale: &'static str,
    /// How to fix a finding.
    pub remediation: &'static str,
    pub example_bad: &'static str,
    pub example_good: &'static str,
    /// Known false positives and limits, so a reader can judge a finding.
    pub false_positives: &'static str,
}

impl Rule {
    /// The language list as text.
    pub fn languages_text(&self) -> String {
        if self.languages.is_empty() {
            "any language the coverage report or diff covers".into()
        } else if self.languages == ALL_LANGUAGES {
            "all".into()
        } else {
            self.languages.join(", ")
        }
    }

    /// Whether `codeproof:ignore[...]` can suppress the rule: only
    /// findings from per-file analysis pass through inline suppression. The
    /// runtime findings (CP010, CP011, CP014) come from the verifier, and
    /// CP100/CP101 from the pipeline, so a comment cannot hide them.
    pub fn suppressible(&self) -> bool {
        self.kind.is_some() && !matches!(self.id, "CP010" | "CP011" | "CP014")
    }
}

/// The registry, in rule-id order. [`FindingKind::all`] is the first
/// seventeen entries, in the same order.
pub static RULES: &[Rule] = &[
    Rule {
        id: "CP001",
        slug: "placeholder_impl",
        name: "Placeholder Implementation",
        kind: Some(FindingKind::PlaceholderImpl),
        severity: RuleSeverity::Critical,
        evidence: EvidenceKind::Ast,
        languages: ALL_LANGUAGES,
        detects: "`todo!()`, `unimplemented!()`, `NotImplementedError` (also after a log line), stub throws, the method stub an IDE generates, empty bodies, a Python function that is only a docstring where something says that it should do more, a Kotlin property that is `TODO()`",
        rationale: "A production function that is a stub can make a requirement look implemented while it does nothing.",
        remediation: "Replace placeholder stubs or empty bodies with full production logic.",
        example_bad: "fn charge(cents: u64) -> bool {\n    todo!(\"implement billing\")\n}",
        example_good: "fn charge(cents: u64) -> bool {\n    cents > 0 && submit_payment(cents).is_ok()\n}",
        false_positives: "Which files are production code is decided by path. A web framework's route file in a directory called `tests` (`app/api/tests/route.ts`, `pages/tests/[id].tsx`) and a `*_test.py` outside a test directory with no test in it are production code (1.0.0-rc.6). A directory of tests that is scanned by itself (`codeproof scan tests/unit`) is judged by its place in the project around it, the nearest directory above with a manifest or a repository (1.0.0-rc.11). Where it has no test file but in directories of its own for tests, it is code that is kept there (`tests/app`), and only the path below the scanned directory counts, as it does where there is no such project. A TypeScript constructor whose empty body only declares parameter properties is not flagged, nor is an empty `private` or `protected` one (1.0.0-rc.10), nor a Python function under `if TYPE_CHECKING:`. What unwritten code says of itself is one list for all languages (1.0.0-rc.14). `not implemented`, `unimplemented` and `implement me` count wherever they stand. `not yet implemented`, `to be implemented`, `not currently implemented` and `has not been implemented` count only as all that a function, a method or a closure that a variable names does: under a condition, behind another statement, in a table or given to a call (`unwrap_or_else(|| panic!(…))`) they refuse one case; nor do they where `by` or `in` and `subclasses`, `the subclass`, `derived classes` or the like follow, but `to be implemented by the payments team` does. In C#, Kotlin and Ruby the first two of these four count wherever they stand, as before. In JavaScript and TypeScript `throw new NotImplementedError()` with nothing in it counts as well as all that a function does, but not a method: a class of another file may be there to write it. `coming soon` is not among them. A stub that returns an error saying so (`status.Error(codes.Unimplemented, …)`, `ErrNotImplemented`) or has only a `TODO` above what it returns is not seen. An empty body that is deliberate (a no-op hook) is flagged; suppress it with `codeproof:ignore[placeholder_impl]`. Since 1.0.0-rc.9 a Kotlin property whose getter, setter, initialiser or `by lazy` is `TODO()` is flagged, and so is a Python function that is only a docstring, where there is a sign that it should do something: a return annotation of a value that is not optional, a `Returns` or `Yields` section, a sentence that says that it returns or yields something (`\"\"\"Refund the order and return the receipt.\"\"\"`), words that say it is unfinished (`TODO`, `not implemented`, `stub`), or a result that the project uses where `None` would fail (`f().id`, `f()[0]`, `f() + 1`, a comparison in an `assert`; not `if f():`, `log(f())` or `f() == \"stop\"`). Such a sentence is no sign where the result may be absent (`return a limit, if there is one`, `return None`, `Optional[int]`), or where the function is a hook by its name, its docstring or its class (`on_…`, `before_…`, `called when`, `…Base`, `…Mixin`, `IShape`, `Default…Hooks`, `Base class of …`, `Subclass this to …`, `Interface for …`). Without such a sign it is taken for a hook that does nothing, so one that only describes what is missing (`\"\"\"Refund the order.\"\"\"`) is not flagged; one with `pass` below the docstring is, as before. Nor is one that is whole by its declaration (`@abstractmethod`, `@overload`, a `Protocol`, an interface, an exception, a command group of click, a hook specification of pluggy), or whose docstring says that it does nothing (`nothing`, `no-op`, `intentionally`) or leaves the work to a subclass, a child class, a driver or an extension (`implemented by each backend`, `drivers must implement it`, `Extension point: …`), also with a return annotation; nor a `Stub.` in a class that does nothing by its name (`NullHandler`, `Dummy…`, `NoOp…`). In every rule, a marker that names rules in another form (`codeproof:ignore(rule)`, `codeproof:ignore: rule`) covers those rules only, and nothing when it names none that exists: any text in parentheses, and a first word written like a rule (`assertionles_test`, `CP0O3`), counts as a name (1.0.0-rc.6). A bare `codeproof:ignore`, also with a reason after it (`codeproof:ignore: checked by hand`), covers all. A marker behind code covers its own line only, and one behind a row of a table in a decorator or annotation only what is reported for that row, not the test (1.0.0-rc.9); one in a comment that stands alone on its line covers the next line as well (1.0.0-rc.7). For a finding on a test, the lines of its attributes, decorators or annotations count as its own, also behind the bracket that closes a long one. The comment must begin with the marker, or the marker must follow a comment sign of its own (`# noqa  # codeproof:ignore`), or end a comment after a reason and a `-`, `:` or `.` (`# flaky, #12 - codeproof:ignore[skipped_test]`). Without that punctuation (`# flaky codeproof:ignore`, `// @ts-ignore codeproof:ignore`) the marker covers nothing, nor does it behind a reason with a word of removal or negation (`remove`, `was`, `not`, `never`, `no`, `without`; `# TODO: remove - codeproof:ignore`), also where the reason is a good one (`# not ready - codeproof:ignore`). `scan` and `verify` name the markers that suppressed nothing and were probably meant for a finding that is reported, with the reason, and `scan --format json` lists them in `idle_suppressions`: one on the lines of a test's head or up to three lines above it, and one for the same rule in the test's body, where a marker for the whole test has no effect. Others, such as one on the skip in a set-up hook far above the test, are not named.",
    },
    Rule {
        id: "CP002",
        slug: "skipped_test",
        name: "Skipped Test",
        kind: Some(FindingKind::SkippedTest),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::Ast,
        languages: ALL_LANGUAGES,
        detects: "`#[ignore]`, `#[cfg_attr(…, ignore)]`, `.skip` and `.todo` of a test or a suite, `xit`, `xdescribe`, `@pytest.mark.skip`, `t.Skip`, `@Disabled`, TestNG `@Test(enabled = false)`, and the same markers on a class or module, or an unconditional skip in a Python test body or in a set-up hook that runs before the test; and a test its runner never runs: a JUnit 5 `@Test` that is private, static or returns a value, or whose class is not entered (an inner class without `@Nested`, a class declared in a function), and a Python test pytest does not collect (a class with an `__init__`, or not named `Test…`, or a file it does not look for, `tests/price_tests.py`) or does not await (an `async def` test with no plugin that runs it), and a Python or Ruby test whose name is given another meaning further down",
        rationale: "A skipped test is evidence of nothing, but it still looks like coverage of its requirement.",
        remediation: "Re-enable the skipped test and fix the underlying flakiness or assertion.",
        example_bad: "#[test]\n#[ignore]\nfn test_tenant_isolation() { ... }",
        example_good: "#[test]\nfn test_tenant_isolation() {\n    assert!(!can_read(\"tenant-a\", \"tenant-b\"));\n}",
        false_positives: "A Go subtest that always skips, given to `t.Run` or in a row of a table, and an rstest `#[case]` with an `#[ignore]` above it are reported as that, and their test still counts (1.0.0-rc.9); when all of them skip, the test does. `#[cfg_attr(miri, ignore)]` is no skip: only Miri leaves the test out. Not seen are an RSpec hook that skips the examples with its tag alone (`before(:each, :slow) { skip }`), a `[SetUp]` that skips in another part of a `partial` class, and a set-up method that a Ruby class gets when it is opened again. An attribute of a C# test or its class says it too: `[TestFixture(Ignore = \"…\")]` and `[TestFixture(Explicit = true)]`, when each `[TestFixture]` of the class does, and `Skip = \"…\"` of `[Fact]`, `[Theory]` and an attribute named like them (`[DbTheory(Skip = \"…\")]`) on what is seen to be a test: by itself a name like `[SlowFact]` says nothing of that, so such a method is not looked at; an empty `Skip = \"\"`, also as a constant of the class, skips nothing in xUnit (1.0.0-rc.11). Which tests a runner never runs is judged for JUnit 5 and pytest alone (1.0.0-rc.6). A `suspend` test, a `static` nested class (but see below), a Kotlin expression body whose type is not plain, and a Python class whose base class is not known keep their credit; so does an inner class that is `abstract` or that a class of the package extends, whose tests run there. A Python class that inherits its `__init__` or `__test__ = False` from a known base, or gets an `__init__` from `@dataclass`, is not collected either. So does every Python class or function when `python_classes` or `python_functions` is set in a configuration file between the test and the scanned directory; one above that directory is not read. What pytest does with a file's name and with `async def` is judged only when `test_command` runs pytest, itself or through tox, nox, make or just, in a command that is understood as a whole (1.0.0-rc.7): one with a pattern, a variable, an `@file`, a pipe, a configuration file of its own (`-c`), a plugin (`-p`) or an overridden option, and a script, say nothing about what is collected. A file that is named by the command or a configuration file, or that another file mentions, keeps its credit, and so does every file where one imports what it finds in a directory; where `python_files`, a pattern in `testpaths` or a hook, plugin or star import in a `conftest.py` may collect it, whether they do is not worked out, and it keeps its credit too. So does an `async` test when a mark (also one that its class may inherit), a fixture, a `conftest.py`, `asyncio_mode = auto` or a plugin that is not known not to may await it, wherever the plugin is named: a requirements or lock file, a CI workflow, an entry point of the project. A `@Nested` class that is `static`, or in Kotlin not `inner`, is reported when Maven runs the tests, but not where an `<include>` or `<exclude>` of Surefire, an option such as `-Dtest`, or a parent `pom.xml` outside the project may say otherwise; Gradle runs it as a class of its own. A skip marker on a class (`@pytest.mark.skip`, `@unittest.skip`, `@Disabled`, `@Ignore`, `[Ignore]`) or a module (`pytestmark`), and a top-level `pytest.skip()`, `self.skipTest()` or `raise SkipTest(...)` in a Python test body, skip every test they cover and are reported on each. Only unconditional skips are flagged; a condition written as a constant (`skipif(True)`, `it.skipIf(true)`, `if true { t.Skip() }`) is no condition. A skip that applies under a real condition (`pytest.mark.skipif`, `unittest.skipIf`, a `t.Skip()` or `pytest.skip()` inside an `if`, `@DisabledOnOs`) is not reported, so a test that never runs on the CI platform for such a reason goes unflagged. A Go test with a subtest that always skips is reported, but its other subtests count (1.0.0-rc.6). A Python test that does nothing but run subtests (`self.subTest(…)`, `subtests.test(…)`) that all skip passes, and is reported as skipped (1.0.0-rc.7); one that also calls something outside them, in their headers or before a skip (`r = self.pay_ok(5)`), one with several where a helper does the skipping, and the subtests of `node:test` are not. A set-up hook that always skips (`setUp`, an autouse or requested fixture, `@BeforeEach`, `[SetUp]`, `before`, `beforeEach`, testify's `SetupTest`, a base class's hook, or a Go or Python helper called in every case) skips every test it applies to, and each is reported (1.0.0-rc.7). One that skips under a condition, or returns early and otherwise skips, is not. The hook or helper has to be the only thing its name can stand for: one that is defined twice, under a condition, `#if` or a build constraint, that a nearer `conftest.py` overrides, or whose name is also a parameter or a local variable, is not reported. Nor is one that a known subclass of the test's class defines again, itself, through a class it mixes in or by an assignment in its body (`make = lambda self: None`), or where that cannot be told; a subclass that changes nothing about it, or an unrelated class whose base only has the same name, leaves the finding as it is. That cannot be told where the subclass, or a class it mixes in, has a decorator other than `pytest.mark.…` and those of `unittest` and `django.test` (`@parameterized_class`), class keywords (`class Mem(PayTests, store=5)`; `metaclass=ABCMeta` changes nothing), a base that is an expression (`*BASES`, `with_store(PayTests)`), or in Ruby a call in its body that is not one of the language, Minitest, RSpec, Shoulda or Rails (`uses_store :memory`), nor where one of its methods assigns the name (`cls.make = …`); the same holds for the test's own class where a method of it does the skipping. A method set from outside at the top of a file counts (`PayTests.make = …`, `Mem.class_eval do`, `Mem.include(Store)`), and so do the parts of a C# `partial` class and a Ruby class that is opened again. In Go, where a method always calls those of its own type, only a suite that embeds this one, is run and has another hook counts, in `package p_test` too; two types of one name, there and in `p`, do not run each other's tests. Where a fixture of a Python module or a `conftest.py` does the skipping, any known subclass of the test's class is enough, as its module or its `conftest.py` may provide another; so is another file that imports the test or its class, or names it anew (`test_a = compliance.test_a`), and does not import that fixture with it. A subclass counts through another name for its base (a Kotlin `typealias`, C#'s `using Base = …`, also a `global` one, `Base = PayTests` in Python and Ruby), as `type(…, (PayTests,), …)` or `Class.new(PayTests)`, and in Kotlin of a Java class and the other way; not seen are one that is written inside a function, one whose name for the base is given inside a function or is a variable in Ruby (`Class.new(base)`), and one whose methods are set from outside inside a function (`def load_tests(…)`). Neither are these, which are not followed: a skip in a helper that a base class in a third file imports, a Go base suite from another package (one of the same package is followed, also through a pointer or another file, if that is a `_test.go` file) or one behind another name for the type, NUnit's `[SetUpFixture]`, a shared RSpec context from another file, a skip in RSpec's `config.before`, a JavaScript function handed to a hook by its name (`beforeEach(park)`), JUnit's `assumeTrue(ENABLED)` with a constant that is false, and a skip in a Kotest hook, which fails there. Nor is a skip found in a hook that imports pytest itself or takes `skip` out of its parameter (`beforeEach(({ skip }) => skip())`), in Kotlin's `abort<Unit>()`, in a Go helper of a file that is no test, or in an autouse fixture above a test with a decorator that is not known. A test that calls a helper which always skips is said never to run, although what stands before the call does. The `skip` of a test context (`ctx.skip(…)`, `t.skip(…)`) counts in a hook without an argument, with a text or with `true`; with anything else it is a condition, as Vitest has it. Playwright's `test.skip(condition, reason)` is a condition and declares no test (1.0.0-rc.7); with one name alone (`test.skip(isMobile)`) it is taken for a skipped test. The same holds for a test that returns early under a real condition, such as a missing environment variable (docs/AUDIT_1.0_RC3.md, S4): use the runner's own skip, which shows in its output. `#[cfg_attr(miri, ignore)]` is reported like any other conditional `ignore`, although the test runs everywhere but under Miri. A project-specific skip marker is recognised only once a framework pack names it. A Python skip under another name (`later = pytest.mark.skip(…)`, `@later`) is one when that is the whole value and the name is bound nowhere else in the file (1.0.0-rc.11); any other mark under another name is not reported. A Python or Ruby test is gone where a later plain statement of the same file or class gives its name another meaning (1.0.0-rc.13; before, only a second `def` or `class` did): `test_x = …`, also annotated, chained or in a tuple, an import, `del test_x`, `TestX.test_y = …`, also under `if True`; in Ruby `alias`, `alias_method`, `define_method`, `undef_method`, `remove_method` and `attr_reader`, also by a bare `send` (1.0.0-rc.14). It stays where the new value is made of the old one (`test_x = pytest.mark.slow(test_x)`), and beside a second definition in the other arm of the same `if` or `try`. `del Base` puts the tests of a base class in doubt also where a class extends it, for that one may have emptied what they call: write them in a class without `TestCase`, and extend both (`class TestSmall(Base, unittest.TestCase)`). One that is written under a condition that never holds (`if False:`, `if __name__ == \"__main__\":`) is reported as well: it never runs. It is in doubt whether a test runs where its name is bound under another condition, by `for`, `with`, `case`, `except` or `:=`, or by a plain statement in the other arm of its own `if` or `try`; where the old function was used elsewhere before; and where a function or decorator of the same file is given the test and does not plainly call it, give it back, or give back what another library makes of it (`pytest.mark.slow(f)`, also by way of one variable). And all tests of a file are in doubt that writes names in any other way than by a plain statement: `from x import *` behind a function or class, `exec` without a dictionary of its own, a write to `globals()`, `vars()`, `locals()` or `sys.modules[…]`, also by way of a variable, `setattr` on a class of the file that holds tests (not where the name begins with a text that no function or class of the file begins with: `\"test_gen_%d\" % i`), `__code__ =`, `global test_x`; in Ruby `class_eval`, `instance_eval`, `module_eval` and `eval`, `define_method` and the like with a receiver, and `class ::X`, each for a class of the file or for what is neither a constant nor made by `new` in the same method. In a function `locals()` is no such dictionary, and `exec` of a literal text counts only if it says `global` or names something of the file. To read `globals()`, to evaluate a text that defines nothing, or to have the name in a text, is no doubt. Then there is no finding, but a limitation; and a requirement with a mapped test in doubt has the evidence level `traced` at most, whatever the results show under that name, so that a strict gate does not accept it by itself; `min_level = \"traced\"` accepts it. Not seen is a change from another file (a hook of `conftest.py`, a `patch` of the test module, an imported decorator that drops the test), a name that Ruby's `define_method` computes in the class itself (but `[:test_a].each { |n| alias_method n, :other }`, with the names of the tests written before `each`, puts them in doubt), `private` with or without the name of a test, `runnable_methods` that is written anew, a method taken from a class and bound elsewhere (`instance_method(:send).bind(self)`), and Ruby's `prepend`.",
    },
    Rule {
        id: "CP003",
        slug: "assertionless_test",
        name: "Assertionless Test",
        kind: Some(FindingKind::AssertionlessTest),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::Ast,
        languages: ALL_LANGUAGES,
        detects: "Active tests with zero non-tautological assertions, however declared (`test.each`, `.concurrent`, Vitest options, `@ParameterizedTest`, `#[rstest]`, `#[test_case]`, `proptest!`, …)",
        rationale: "A test without an assertion passes whatever the code does.",
        remediation: "Add meaningful behavioral assertions verifying observable outputs or errors.",
        example_bad: "#[test]\nfn test_smoke() {\n    let _ = compute(42);\n}",
        example_good: "#[test]\nfn test_smoke() {\n    assert_eq!(compute(42), 84);\n}",
        false_positives: "A call is judged by the definition it names (1.0.0-rc.7), in every language: the innermost scope first, then the test's own class and what it extends, the file, its imports, and last the package. An override replaces what it overrides, and an emptied `check` is not credited because another file, class or function has a real one. Against a test this counts only when the definition is certain to be the one that runs: it is the only one of its name where it was found and under no condition (`if`, `try`, `#if`, `#[cfg]`, a build tag), and nothing reassigns, patches, spreads or mixes over it; no decorator, annotation or macro is on it but a few that change nothing (`@staticmethod`, `@contextmanager`, `@functools.wraps`, `@Override` and their like); the type of the receiver is known from its construction, or from `self` or `this`, every base on the way is found, and no subclass overrides it; what it hands to other code checks nothing; and no name on the way is ambiguous. A type that is only declared is enough in Java, Kotlin, C#, Go and Rust, when nothing in the project extends it and, for Java and Kotlin, no Groovy, Scala or Clojure code of the project could, in whichever module, as modules depend on each other; not in Python and TypeScript, where another object may be behind it, nor for a field that an annotation fills (`@Mock`, and also `@Autowired` and `@Inject`, as a configuration elsewhere may put a mock there). It also stays open which function runs when the class has a hook of its own for that (a metaclass, `__getattribute__`, `__new__`, a constructor that returns something, a getter or `@property`, Ruby's `prepended` or `included`), when any scope gives the name, the object or the class something else (`global check`, `setattr`, `prototype[k] =`, `class_eval`, `extend`), when a pytest fixture that does not return a function of its own supplies it, when an extension function is for another receiver type, when the helper calls something it was given (a parameter, a field), and when a Rust helper returns a `Result` or `Option` its caller may unwrap. Otherwise a call is judged by its name as before, so a helper that checks nothing is then credited when another of its name does. Since 1.0.0-rc.14 a definition that the run certainly leaves out gives no credit. All that is said here of conditions can only take credit away: a helper that is reported without a look at them stays reported, also where the run does have the one that checks something. So a helper of another module that is real under `#[cfg(test)]` and empty without it is still reported in the crate's own unit tests; write one definition, or put the `#[cfg]` pair inside its body. Left out is in Go a file whose name or build constraint does not fit the test command and the system (`_old_test.go`, `//go:build integration` without `-tags integration`). A tag that `go env -w` keeps is not seen. Beside one that skips the test here, the others count as before. In Rust it is what stands under a `#[cfg]` that does not hold: `any()`, `all()`, `true`, `false`, and `test`, which holds for a call from the same crate and not for one from `tests/`, `benches/`, `examples/` or another crate. That a package has itself among its `[dev-dependencies]`, and so calls the library that is built without `test`, is not seen, nor is a file that the library and the tests both have as a module. `unix`, `windows`, `target_os`, `target_family` and `miri` are settled, by the system CodeProof runs on, only where the `test_command` is a plain `cargo test` or `cargo nextest run` with nothing but variables before it, without `--target`, `--config` or a variable of Cargo's, and where no `.cargo/config.toml` that Cargo reads there has a `[build] target`, an `include` or an `[alias]` for `test`, `t` or `nextest`, and no `rust-toolchain` file names a system. In a script, with a second command on a new line, by `make`, `cross` or another tool they stay open, as do features, `debug_assertions` and other options. In Python it is what stands under `if TYPE_CHECKING:`, or under the `else` of `if not TYPE_CHECKING:`. Where two of those that are left may be the one that runs, and one checks something while the other checks nothing, a test that checks only by them earns no more than `traced`, and a limitation names both places: under opposite `#[cfg]`s, in the arms of Python's `if` and `else`, in two files that open the same Ruby module. One that skips, raises, panics or does not compile is none that checks nothing. Not seen, and judged as before, are two methods of that kind on a receiver whose type is not known, `helpers.ts` beside `helpers.js`, two definitions in Java, Kotlin or C# (`#if`), a C# class that another file names (`global using Assert = Shop.Tests.Quiet;`), a C# helper under `[Conditional(\"X\")]`, a condition on a statement in a body (`#[cfg(any())] assert_eq!(…);`, `#[cfg(not(test))] assert_eq!(…);` in a helper under `#[cfg(test)]`, `if cfg!(…)`), a `debug_assert!` in a helper, or under another name (`use std::debug_assert_eq as same;`), under `--release`, a helper of a source set that Gradle does not build, what `DefineConstants` of a project file says, `check = a if x else b`, a `pub use` under a `#[cfg]`. An `assert_equal` that is written in `module Minitest::Assertions`, opened again in the file of the test or in one that another file requires, is the one that runs; not looked at is a file with an `alias` in it, or one that is loaded in another way. Since 1.0.0-rc.9 a path of Rust (`support::refunds::verify`, `crate::`, `self::`, `super::`, another crate of the workspace) is followed through `mod`, `use`, `pub use` and `#[path]`, also into a module that is declared twice, under conditions, where both are looked at. Since 1.0.0-rc.13 so is a macro (`test_support::assert_paid!(…)`, `use facade::assert_paid as assert_y;`, a glob, `#[macro_use]`), to the `macro_rules!` of any crate of the repository. What it expands to is judged as the body of a function is, with all that calls: `assert!(true)`, an assertion under `if false`, after a `return`, in a closure that nothing calls or in `stringify!` checks nothing. `assert_eq!` and the like are the standard library's unless one of the project's is in scope there, and a name that leads to a crate outside the repository keeps its credit, also through a `pub use` of the project. A macro counts by its name alone, and the limitations say so when the test has no other check, where it leads into the project and is not found, where one of its arms checks something and another does not (which of them a call takes is not looked at), where only a function of the code under test that it calls can fail (`$crate::pay($n)`: that may be a condition of that code's own), where it calls what it is given (`$f!(…)`, `$got.same($want)`) or gives an error back (`assert_paid!(…)?`), and where it is too long to be read (more than 32 KB in one arm). Not seen, and credited, in a macro as in a function: an assertion that runs only under a condition whose value is not looked up (`cfg!(any())`, an environment variable, a loop over `0..0`), one that is always true by its types (`n as u64 >= 0`), `$e.unwrap()` of what cannot fail, and an assertion in an `async` block or a closure that is given back, in a method that nothing calls (`impl Drop`), or handed to a macro that leaves it out. Nor is it seen that an arm without a parameter ends at once what calls itself, called by the test or by another arm (`assert_all!()` with `() => {}`, or `@go` with nothing left and `(@go) => {}`), that the second of two macros of one name in a file is the one in use, a `#[cfg(any())]` in a macro, an assertion of a library's macro that the test's own macro of that name replaces, and a macro without an assertion's name that turns the assertion it is given into text. Not credited: a macro that only fails by an index or a division, and an `assert_…` function of a crate that is not known to be for tests, which counts as code under test: name its directory by words of testing alone (`test-support`, `test-utils`). A macro in the arguments of another one (`proptest! { … }`, `tokio::select! { … }`) counts by its name and is not told. A name that `using static` brings to a C# file is followed too, unless two of them have it or the `global using static` is in another file. So are the methods of a Go harness that another package makes (`h := testutil.New(t)`), whatever its directory is called: a function that is given a test's `t`, or an interface of the project's own with a method that only a test has a use for (`Fatal`, `FailNow`, `Fail`, `Helper`) or with a name like `TestingT`, is test code. Its methods have to take and give what those of `testing.TB` do: `Fail(error)` of a queue of jobs is none. `Errorf` alone, also with `Cleanup`, is what a logger has: a function that is given an interface with no more than that checks something where a call gives it the test's own handle, or something made of it, and the package it is in is judged as any other. One whose maker declares an interface as its result is not found, and a test that checks only through it is flagged. Since 1.0.0-rc.10 an assertion with type arguments (`expect<number>(x).toBe(4)`, `assert.equal<number>(…)`) is one, and so are those that a test of tap, tape or ava takes out of its argument (`async ({ is }) => is(…)`), a function of the project declared as `asserts x is T` that throws, and Turbine's `awaitItem()`, `awaitComplete()` and `awaitError()`, which fail where the flow gives something else. An assertion under a variable of the test's own (`const eq = assert.deepStrictEqual` in its body) is not seen. An assertion in another test function that the test calls is not seen, except in Python that of a method of a test class (`super().test_total()`, `Base.test_total(self)`): the override earns what the test above does, where all of this is seen (1.0.0-rc.12), and stays a test without an assertion otherwise. It does nothing but that call, assertions of its own and giving literals to local names, hands on just its own parameters, which have the same names above, and has no decorator but a mark without arguments (`@pytest.mark.slow`). Its class, those it extends and their modules only define things: no fixture and no set-up there calls anything but a class of the project or a plain one (`self.cart = Cart()`, `Path(\"a\")`), or sets anything but `self.x`, and no `conftest.py` above has an `autouse` fixture or a hook. The test above checks, in a statement of its own, what an imported function gives, or a parameter whose fixture, in the class, the file or a `conftest.py` above, gives an object of such a class (or is `tmp_path`, `capsys` or `caplog`; a fixture of the class above is not looked at: an override that hands one on is still reported), not what `self`, a mock or a literal of a fixture does, and before that only assigns, asserts and calls what is imported or its own: it does not return, skip or branch. A test method of a class that pytest does not collect by its name (`class Base:`) is a helper, and judged as one. As for a test that checks by itself, a patch made outside of the override's file is not seen: by an imported fixture, `usefixtures` in pytest's configuration, a plugin, the top of a `conftest.py` or of a module that is imported, or the constructor of a class. One in a library's helper under another name (pytest's `reprec.assertoutcome`) is not seen. Since 1.0.0-rc.12 the failure of an assertion that a promise of JavaScript or TypeScript carries has to reach the runner: a handler (`.catch(h)`, `.then(f, h)`) that is a logger or does nothing, by its name or as the file defines it, drops it, also after an `async` function that is called at once, `Promise.all`, `expect(p).resolves…` and `assert.rejects(p)`. One that throws, asserts, keeps the error in a variable, or is given by the runner (`done`, `reject`) does not; `done()` without an error, `resolve(e)` of a promise that nobody asks for its value, a variable of the test that is named nowhere else, and a `jest.fn()` in a variable that is never asked do. What is kept in a variable is followed as behind a `catch` (below). Not seen is a `jest.fn()` that is only named again. Where the last step before the handler ends in `done()`, or in the `resolve()` of a `new Promise` that the test itself returns or awaits, and that is written nowhere else, a failure leaves the test waiting until it fails. A handler that was not read, from another file or put together by a call, gives a test that checks only through it a limitation on its requirement. The same holds for a `try` around an assertion in every language (1.0.0-rc.13): a handler that only writes the error out drops it, whatever the logger is called (`log.error(\"x\", e)`, `LOG.severe(…)`, `_logger.LogError(e, \"x\")`, `Log.e(…)`, `Sentry.captureException(e)`), also by way of a variable (`String m = \"x\" + e;`), and so does a counter or flag that nobody reads. One that throws or fails, or gives the error to something else, does not; nor does one that keeps it (in a list, a counter, a flag, a variable, a status text, a value that is returned) where a failure of the test follows from what is kept: an assertion about it or about what is made of it, a `throw`, `raise` or `fail` under an `if` or in a loop that asks for it, an exit that is not zero. Since 1.0.0-rc.14 a test that only prints, logs, counts or returns it earns nothing (`if failures: print(failures)`, `status = \"FAIL\" if failures else \"PASS\"`, `return failures`). A function that is given it (`report(failures)`) counts where it asserts something: it calls an assertion or `fail`, or raises an `AssertionError` (in JavaScript only the former). For any other, and for one that is called where an `if` or a loop asks for it (`if failures: notify()`), it is not judged whether it fails by that, and the test is `traced` at most, with a limitation that names it: `logbook.enter(failures)`, but also one of the same file that raises something else, exits (`def report(fs): if fs: raise RuntimeError(fs)`) or only prints. So does an error that takes the others in and is thrown later (Java's `all.addSuppressed(e)`, then `throw all`) and Python's `future.set_exception(e)`. Raise or assert in the test itself, or raise an `AssertionError` or assert in that function. Of one that is imported only the name is known: in a handler it counts with `assert`, `expect`, `fail` or `reject` in it (`assert_known(e)`), or if it is called `raise`, `throw`, `skip`, `exit`, `verify`, `done` or the like. `must_log` and `refute_it` do not count: given the error (`must_log(e)`) they leave the test `traced`, and without it (`must_log(\"x\")`) they drop the failure, as Kotlin's `TODO()` and `exitProcess(1)` do. It is the same where it is named for something else to call (`errors.forEach(Assertions::fail)` counts, `errors.forEach(this::report)` is `traced`), and one that is given to `map` or `filter` is always `traced`, `fail` too, since these may never run it (`map(pytest.fail, errors)`). `return 1 if failures else 0` earns nothing, also where the file itself ends in `sys.exit(test_x())`: a test runner does not ask. An assertion about it that cannot fail (`assert isinstance(failures, list)`) is not seen, nor is a `while True` that goes round until the assertion holds: that is refused. One that only stores the failure (`self.failed = True`, `bad += 1`, `self.errors.append(e)`), so that the test itself never reads it again, drops it as well, whatever else it does. There are three doubts: the name is named in a hook that runs after the test, or in a function of the same file that the hook names; it is a field (`self.failed`, `this.failed`, `st.failed`) that the test reads again, for whatever; or it belongs to a parameter of a Python test (`errors.append(e)`) that is no fixture of the same file. Then there is no finding, but a limitation, and the requirement has the evidence level `traced` at most: what the hook, the test or the fixture does with it is not judged, but an assertion about it in the test counts itself. A test of Python or Java that calls a function of the same file which stores what it asserts for a hook (`self.verify(2, total)`) is in the same doubt if nothing else in it counts; in other languages it is refused. A function that gives its failures back (`failures = check_all()`; not one that only returns `False`) leaves the test in that doubt, or in Ruby mostly refused, unless the test asserts something itself, such as what it was given; Kotlin's `fun check() = try { … } catch (e: AssertionError) { e }` is not seen. Raise the error again where it is caught. Such hooks are `tearDown`, `teardown_method` and the like, what is given to `addCleanup`, a pytest fixture behind its `yield`, `@After`, `@AfterEach`, `@AfterAll`, `[TearDown]`, `Dispose`, and `after`, `afterEach`, `afterAll`. A hook in another file, such as that of a base class, is not seen, and the test is refused; so is one whose stored failure is asked for only by a method that it calls afterwards (`self.wrap_up()`, `R.end()`) and that does not itself count as an assertion, by another test, by `process.on('exit')` or by Minitest's `after_teardown`. In a loop an assertion whose failure is only logged earns nothing either, also in `while (true)` or `while (!ok)`: what else may end the loop is not read. Assert the flag, call `fail(…)` or throw the kept error behind the loop; a `throw` or `raise` of a new error there is not enough. Nor is a latch or future that the test sets behind the assertion and waits for afterwards: only its time limit fails there. An honest loop that tries again until the assertion holds, and logs with `log.error`, is refused too. A `catch` or `except` that gives the error to a function which is not a logger by its name leaves the test `traced` at most (1.0.0-rc.14), whatever that function does, unless it asserts something. In Rust a panic that `catch_unwind(…)`, `spawn(…).join()` or `spawn(…).await` gives as an error counts only where the result is judged (1.0.0-rc.14): not where a statement leaves it (`.ok();`, `drop(…)`, `.unwrap_or_default();`), every branch for the error only logs it, or a variable has it that is only used so. Unwrapped, asserted, raised again or given back it counts, and so does a variable that is given to other code (an error that a branch gives away as a statement, `Err(e) => { report(e); }`, leaves the test `traced`, as said above; `Err(e) => report(e),` does not) and a second variable that is made of the first. Not seen, and so still credited, are `_ = catch_unwind(…)`, `if !r.is_ok()`, `if r.is_ok() {}`, `if let Ok(_) = …`, `let Ok(_) = … else { return }`, `let Err(e) = … else { return }; eprintln!(…)`, `if let Some(e) = ….err()`, `if let Err(e) = …` with `drop(e)` or `let _ = e` in it, a result that goes through `format!(\"{r:?}\")` before it is printed (not where that stands in the log macro itself), a `match` that gives a value or returns, a thread that is started within the code (`let _ = s.spawn(|| { s.spawn(…); }).join();`), threads that are collected first, what a variable holds of Kotlin's `runCatching { … }` (`val r = runCatching { … }; println(r)`), a `skip` in the handler, and ExtentReports' `test.fail(e)`, which only writes a report but reads like a failure. Java's keyword `assert` is an assertion in a JUnit test only where the `test_command` is Maven's or Gradle's, which switch it on, or `java -ea`, and no build file above the test, nor a parent that its `pom.xml` names, says anything of it but a plain `true` (`enableAssertions`, `-da`), applies another script or has a `buildSrc`; what a parent of the `pom.xml` in a repository, a plugin or the environment says is not seen. So a test that checks by nothing else has a limitation on its requirement. After a `return`, and in a method of a class inside the test, it is none. `.exceptionally(e -> null).join()` and `.handle((v, e) -> null).join()` drop a failure as well, if the function only gives a value, or prints the error as well. A Python class is a test class if what it extends is a `TestCase`, however far up and in whichever file of the project; a class that the project does not define is one by its name. Not looked at, because it is not collected or may not be, are one with `__test__ = False`, one inside a class, a function or a branch, one whose name its module deletes, sets again or may (`globals()`), and one of which something above is decorated, has a metaclass, a `pytestmark` or its own `run`, or is set from outside (`Base.test_x = None`). Known limits (1.0.0-rc.1 audit, docs/AUDIT_1.0_RC1.md): Ginkgo specs are not modelled, so a Ginkgo suite's `RunSpecs` entry point is flagged (S7). Missed, not flagged: on .NET a `Should()` with nothing after it is credited as an assertion (S8); `order.validate()` is credited when a class in the tests has a `validate` that asserts and the type of `order` is not known (S11; S10 in docs/AUDIT_1.0_RC3.md); and a JS `expect` in a `setTimeout` callback is counted although it may run after the test ends (S12). An assertion whose failure cannot reach the test (caught and dropped, after an unconditional `return` or skip, under `if false`, in a function never called) earns no credit since 1.0.0-rc.2, and since 1.0.0-rc.6 not in a helper either. A helper the project defines is judged by the assertions its body reaches, not by its name: an `assertPaid` that was emptied, commented out, always skips or only returns a boolean checks nothing, and neither does a chain on the project's own type of which every step was emptied (`assertThat(order).isPaid()`). In Java, Kotlin, C# and Ruby a bare name is the project's helper only when the test's class, what it extends or is nested in, or an import supplies it, and `x.assertPaid()` only when the file shows that `x` is of a type of the project: Mockito's `verify(repo)` keeps its credit, whatever is called on it, although a fake has an empty `verify`. A call named `assert…` whose definition is not found is credited as a library's; so is one that hands the value to something that sounds like a check (`validator.validate(x)`). An assertion that only runs once something was thrown (in a `catch`, `except` or `rescue`) earns no credit, unless the test also fails when nothing is thrown (1.0.0-rc.4): by a `fail()` or a `throw` that is reached whenever no error came, not by one under a condition of its own (1.0.0-rc.14; `if not thrown: pytest.fail()` is one). A `fail()` under a condition is an assertion of its own, unless the condition only asks where the test runs (`if os.environ.get(\"CI\")`) and such a handler has all the others: also where the handler ends in `return`, or where the `else` of that `try` holds it (`else: if sys.platform != \"win32\": pytest.fail()`; put the `fail()` under no condition, or use `pytest.raises`); under another condition that has nothing to do with the result it still counts. Since 1.0.0-rc.5 these earn none either: a test body that never runs (an `async` method of a plain `unittest.TestCase`); a check nobody waits for or concludes (an async assertion without `await`, a goroutine or thread that is not joined, `StepVerifier` without `verify`, soft assertions that are not collected); a loop over a table that is empty in the source; and a failure the test raises and catches itself. Since 1.0.0-rc.6 neither does a failure left in a result nobody reads (Rust `let _ = handle.join();`, C# `var ex = Record.Exception(…)`), and a Go `TestMain` that never calls `m.Run` (a call below a `return` or `os.Exit`, or in a comment, is none) or exits 0 whatever it returns is reported (also if it only stops at more than a failure, `if code > 1`, `1 < code`, `code >= 2` or `code == 2`; not seen are `if code := m.Run(); code > 1`, `code != 0 && code != 1`, a `switch`, and such an `if` with an `else`); one that returns early under a condition, such as a missing `DATABASE_URL`, is not. A Go function in a table (`{\"refund\", testRefund}`, or a function literal there) counts only when an element of the table is called or handed on, as in `t.Run(c.name, c.fn)`; one in a table that is a package variable is not followed. Nor does an assertion in a chain that nothing waits for: a JavaScript promise that is neither awaited, returned nor passed on (`request(app).get(\"/\").expect(200);`, `load().then(v => expect(v)…)`), and a `CompletableFuture`, Reactor, RxJava, executor or coroutine pipeline on the JVM that is never joined, blocked on or verified. What a test runner's zone or a digest waits for is waited for: Angular's `waitForAsync` and `fakeAsync`, and a later `$digest()`, `$apply()` or `$httpBackend.flush()`. One that is stored in a field or handed to an unknown function keeps its credit, and so does one that these rules cannot follow: an asserting `async` helper from another file or on an object (`page.check()`) called without `await` (in a file that uses Playwright, one that awaits an `expect` is not credited), a method reference (`subscribe(this::check)`), an anonymous class, and `subscribe` on a value whose type is not evident. An `expect` in an RxJS subscriber (`total$().subscribe(v => expect(v)…)`) fails a test on Node: RxJS throws it again in a timer. Jest's jsdom reports it to its window, and the test that then runs fails, but one that is over by then has passed. So there it earns no credit unless the subscriber then tells the test (`done()`, a promise, a flag that is checked) or something further on in the file waits for a timer or as long: a test (`await new Promise(r => setTimeout(r, 0))`, `setTimeout(done, 5)`, a helper that does, a server, `jest.runAllTimers()`), or a hook that runs after each. That it is jsdom is known only from what the project says (1.0.0-rc.7): a `testEnvironment` in `package.json`, in a `jest.config` file or in the one that a script names with `--config` or `-c`, also when it is assigned or a constant of that file; `--env`; a docblock; and the starters and presets that bring jsdom along (`react-scripts`, `craco`, `react-app-rewired`, `vue-cli-service`, `jest-preset-angular`, `@angular-builders/jest`, `@vue/cli-plugin-unit-jest`, Angular's own Jest builder). With several `projects`, or several scripts that start Jest, each file is judged by those it may belong to, and only when they agree; one started without a configuration has Jest's own, which is Node, and any file. An environment set in another way (an Nx preset, the default of Jest before 27, a configuration that is computed or read from the environment), Karma, and an observable with an asserting `tap` that is subscribed to through a variable are not reported. Nor does a Python helper that only asks whether it was given arguments (`assert queries` of `*queries`), unless it is named like a check, or the call spreads what is not written there (`some(*rows())`), which is then checked for how much it is; one that refuses a kind of argument (`else: assert False, \"unknown type\"`) is still credited. Nor do calls that only look like a check: `pytest.raises(E)` as a statement, `pytest.raises(Exception)` around an assertion, `m.called_with(3)` on a mock, `assertThat(x);`, also with only `.as(…)`, `.extracting(…)` or another link that describes after it (AssertJ's `get()` checks that an Optional is not empty, so it is none), and `x.orElseThrow(() -> new AssertionError(…))`, which may only find the test's own row: assert what it gives. A Java, Kotlin or C# helper that throws an `AssertionError` checks something only where a condition on what it was given (or on a field, or a call of the code) decides so, and the helper gives back nothing it worked out: not in a `catch`, not in a `default:` or the last `else` of a chain, and not in an overriding method. In JavaScript a `throw` counts only in a function whose name starts with `assert`, `expect`, `equal` or `same` (`function assertSame(a, b) { if (a !== b) throw new Error(…); }`), declared as one or as a `const`, and where the condition compares two values, or what is thrown is an `AssertionError`: in a method, or under another name, it may be how a fake refuses a call or a set-up an old version, so a test with only `verifySame(a, b)` or `page.check(a)` that throws is flagged. A throw in a `switch`, or through a further function that only throws, is not followed, and one in a timer or in a promise that is not awaited there is not credited. Spring's `MockRestServiceServer` checks in its `verify()`: a test with only `server.expect(…)` is flagged unless an `@AfterEach` verifies, and so is one that verifies a server that its class told to expect nothing, also when a helper that is given the server does. The methods of a class assert for a test only when its file is a test, or in a directory for tests (`tests`, `testutil`, `test_utils`, …; `test` at the top of the repository or where the language keeps its tests, `spec` so in Ruby and at the top in JavaScript; not `testing`), and since 1.0.0-rc.10 in one beside the source (not below `src`, `lib` or `app`, nor inside a Python package) whose name is made of words of testing alone: `test-support`, `crates/test_utils`, but not `shop-testing` or `load-test-tools`, whose assertions are no check of a test but for the functions of Rust that are called `assert_…` (1.0.0-rc.13). A file that the `files` of a requirement name is product code, whatever it is called, unless it is a test file or uses a test runner itself. A pattern says so only where it names that directory or the file: `**/*.js` or `src/**` does not make a helper in `testutil/` product code. Any other file may be a plugin, a package of the product that is called `spec`, or code that uses an assertion library. In JavaScript one that imports a test runner (`@playwright/test`, Vitest, Cypress, …) is test code too, as page objects are; one that only uses `node:assert` or `chai` is not. In Python what a class asserts in `__init__`, `__post_init__` or `__enter__` is about its arguments and no check of the test's; in `__exit__` it is, also when it looks at nothing but its own state. Still credited in Python (1.0.0-rc.7): a generator helper whose result is kept and never iterated, and a test under a decorator that swallows its `AssertionError`. Still credited in JavaScript: `.finally(() => expect(…))`, a local function whose promise is dropped (`go();`), and a promise pushed to an array. A helper's name does not lend its check to a value of the language's own library (`list.add(x)`). Since 1.0.0-rc.7 these earn none either: a check under a condition that never holds as written (`1 != 1`, `a != a`, `case false`, a constant of the same file that is `false`; since 1.0.0-rc.13 also a local variable of JavaScript or Java that is never given anything else, and in Python a name that a statement of the module or of the function itself makes `False`, `0` or `None` and that nothing else in the file binds, declares `global` or names in a text of its own, as `monkeypatch.setattr(m, \"STRICT\", True)` does; not in a file with a star import or `exec`, and not one that is compared, as in `if X is True`, or in `a if X else b`; a name that another file sets, as a fixture of `conftest.py` by `request.module.X = …`, is taken for what the file says), or in a loop of no rounds; the results of several Rust threads or tasks that are waited for and dropped (`for h in hs { let _ = h.join(); }`, `join_all(hs).await;`, `tokio::join!(a, b);`, a `JoinSet` drained unread; since 1.0.0-rc.11 also a scoped thread, `thread::scope(|s| { let _ = s.spawn(…).join(); })`, while one that nobody joins fails the scope); what follows a `return` in `proptest!`; a Go check on a `testing.T` made by hand, or a panic the helper recovers from; `suite.Run` of a suite without tests; and in C# an `AssertionScope` that nothing disposes, `Times.AtLeast(0)`, and a query that nobody reads. Still credited there: join results collected in a variable of which only the length is read, a thread in .NET that nobody joins (an exception in it ends the process), a future of Rust's that nobody awaits (`let _ = join_all(…);`), and an event handler that is never called. Whether a Rust task is waited for cannot always be seen: a helper may do it (`wait_done().await`), or nobody. So where all checks of a test stand in tasks or threads that nothing in the test visibly waits for (it awaits or joins no handle of theirs, and does not receive from or wait on something they have), there is no finding, and the limitations of the requirement say so (1.0.0-rc.10). Further forms of these that are still credited are listed in docs/AUDIT_1.0_RC4.md. A Rust test that returns a `Result` fails by the error it gives back, so `return Err(…)`, `Err(…)?`, `bail!(…)` and an `Err(…)` at the end of a branch of what it returns are checks (1.0.0-rc.9), but not in an `async` block that it hands to `block_on`; so is demanding an error (`refund(500, 900).unwrap_err()`), and so is a helper of the tests that gives such an error, where that error is returned or unwrapped (`left(6)?`, `left(6).unwrap()`). An error that is only handed on is no check: `Err(e) => Err(e.into())`, `if let Err(e) = … { return Err(format!(\"{e}\")) }` and `map_err` are `?` in other words, and so is a `match` that only asks whether it went well (`Ok(_) => Ok(()), other => Err(…)`): an arm for `Ok` has to ask for more (`Ok(6)`, `Ok(left) if left == 6`), or be the one that fails. An `if` on what the test needs before it can start (`std::env::var`, `Path::exists`) is no check either. Nor is a literal `Err(3).unwrap_err()`, or a `bail!` of the project's own that does not return. An `ExitCode` that a test returns, and a macro of the project's that is not in test code and whose name does not say that it asserts, are not understood, and such a test is flagged. That a call succeeds (`refund(500, 200)?;`, `.unwrap();`) is no check: such a test is flagged, as one in another language is that only does not throw. Of testify's `assert.Fail(t, …)` under a condition it is the condition that is judged. NUnit compares what a `[TestCaseSource]` method returns, so one that returns something has a check. Still credited: an assertion that only runs in an ordinary `if`, a loop over what may be an empty list, or a `match` arm. Also still credited: a JUnit 4 test with `expected = AssertionError.class` or `Throwable.class`, which its own failing assertion satisfies. A Python test of a name that the file imports and then defines itself (`from shop import refund`, `refund = lambda n: 6`) is not told apart from one of the import. Not credited, so flagged: assertions made only in an after-hook of Kotest or a JavaScript runner, a check that a plugin or setting makes (`requireAssertions`), and type tests outside Vitest's `*.test-d.ts` files. QUnit tests are not found at all, nor are the tests that Kotest's `withData` makes. Go's `FuzzX` is a test since 1.0.0-rc.11 when what it gives `f.Fuzz` can fail (whether an input ran is taken from the results: docs/RUNTIME_EVIDENCE.md), and `ExampleX` when its last comment is an `Output:` or `Unordered output:` with something in it and it prints to the standard output what a call of the code gives; others are not listed as tests, so a requirement on one stays untested. Missed, not flagged: Rust threads that are collected and joined in a loop which drops the results (`let _: Vec<_>`), one from `spawn_scoped`, and a comparison of a value with itself (`if got != got { t.Fatal() }`) when the function does not show that its type is no float, for a NaN differs from itself. A Go check is judged by the project's own definition where there is one: a `Fatal` or `AssertExpectations` that the test's own type defines counts as far as its body checks. In a testify suite, `s.req.Equal(…)` is a check when `req` is declared as a `*require.Assertions` or `*assert.Assertions` and the package's test files give it nothing but `s.Require()`, `s.Assert()` or `require.New` of a test that runs; in a suite that embeds another one of the project, whose tests earlier versions did not read, only `assert.New(&testing.T{})` takes that away. `repo.AssertExpectations(t)` of a testify mock checks only what was expected of it, so it is a check when the test function itself has a `repo.On(…)` without `.Maybe()`, and so is a constructor that calls it, as in `t.Cleanup`, or the suite's own `TearDownTest`. Whether that `.On` runs, comes before the check or is taken back later (`Unset`) is not looked at; and `AssertNotCalled` and `AssertNumberOfCalls(t, …, 0)` are checks also of a mock that the code never gets or of a method it does not have. Expectations that are set in a helper, in `SetupTest` or in a constructor are not seen, nor is a check in a helper that is given the mock: such a test is flagged, as before. When the suite takes that `TearDownTest` from another suite of the project, a test without an assertion of its own is not listed at all, so its requirement stays inconclusive. A check that is known by its library's name alone (`MatchSnapshot`, `VerifyLog`, `VerifyAnalyzerAsync`) is none when the project defines a method of that name that does not assert. Still credited, and able to pass whatever the code does: in Go `autogold.Expect(5).Equal(t, 5)`, `be.Nonzero(t, 1)`, `td.Ignore()`, a mock that only the test itself calls, and a struct that embeds a `*testing.T` that is nil or made by hand; in JavaScript a page object's method that asserts something as it opens the page; in C# a snapshot of an object the test wrote (`new { A = 1 }.MatchSnapshot()`); in Ruby an `expect_offense` that a support file of the project emptied; and in Java a `MockRestServiceServer` with `ExpectedCount.between(0, 5)` or `manyTimes()`, one whose `verify()` stands in an `@AfterEach` under `if (false)`, in a `try` or after `reset()`, and one that is told what to expect in another test only. Not reported as skipped: a function that takes `self` in a Python module with `__test__ = False`, and `test.skip(title, \"later\")` with anything but a text for the title, which is Playwright's form for a condition. Since 1.0.0-rc.9 a function that is given by its name to what runs it at once (`rows.forEach(this::check)`, `rows.forEach(expectPaid)`, `list(map(check, rows))`, `await load().then(expectPaid)`, a function of the project that calls that parameter) counts by what its own body checks; given to a library's function, to a method of an object of unknown type, or read by a `for` over `map`, it does not, so such a test is flagged: call the check in a lambda. Given to a pool or a future it counts where the test reads the result: `list(pool.map(check, rows))`, `pool.submit(check, row).result()`, `await asyncio.to_thread(check, row)` and `partial(check, row)()` in Python, `executor.submit(this::check).get()` and `CompletableFuture.runAsync(this::check).join()` on the JVM, `await Task.WhenAll(rows.Select(Check))` in C#. A page object that a Playwright fixture supplies (`base.extend({ cart: async ({ page }, use) => { await use(new CartPage(page)); } })`, in the same file or in an imported one, also through a file that only hands it on, `export * from`), one of a fixture that asks for another, and one that a `beforeEach` assigns, are judged by their class, and a Cypress command by its body in `Cypress.Commands.add(\"name\", …)`. Not followed, so flagged: `mergeTests`, a fixture whose value is given in several places, one that gives an object of page objects (`app.cart`) or a function, a test that takes its fixtures as one parameter (`async (args) => args.cart…`), a page object made by the name of its module (`import * as pages`, `new pages.CartPage(page)`), `Cypress.Commands.addAll`, and custom Chai assertions. `MockedStatic.verify…` of Mockito and JUnit 4's `ErrorCollector` are checks, and a Python package hands on by `from .checks import *` what Python does: all public names, or those in `__all__`. What an executor or `Promise.allSettled` keeps is no failure of the test: a check in `pool.map(…)` or `pool.submit(…)` of an executor that the test makes counts when the results are read, and one in `Promise.allSettled([…])` when what it gives back is. Still credited there: a loop over `as_completed` without `result()`, and `invokeAll` in Java. An `assert` or `expect` that a JavaScript file defines itself, or imports from the project, is judged by its body, and one that is empty checks nothing; so is a Go variable called `assert` or `require` (1.0.0-rc.10). Still credited: an AssertJ class of another package of which a step was emptied, when the test begins with its `assertThat(…)`, and tests that a `conftest.py` removes or marks in `pytest_collection_modifyitems`. Since 1.0.0-rc.11 the object that a test of tap, tape or node:test is given may have any name (`(st) => st.equal(…)`), a test may be declared on the module itself (`t.test`, `tape.test`, `Deno.test`), a function in a test with nothing but Hypothesis's `@given` above it has to be called, and what fails in `pool.submit(() -> assertEquals(…))` is seen only by `get()` where the file declares `pool` as an executor of `java.util.concurrent` that has threads (`ExecutorService`, `ForkJoinPool`, `var pool = Executors.new…`; a field, a parameter, what a method of the file returns); where the file does not declare it, a name like `pool` or `executor` is enough. Nothing is reported where the file itself gives it something that runs the task at once (a lambda, `new SyncExecutor()`, `directExecutor()`), or declares it as an `Executor` only. A test of tape or tap that is declared on the module itself (`tape(\"teardown\", …)`), begins with `setup`, `teardown` or `cleanup` and has no assertion is a hook and no test; one with an assertion is a test. Since 1.0.0-rc.12 a Go function that takes more than a test's handle (`func TestStore(t *testing.T, s Store)`) is a helper and no test, and its handle is known by its type, whatever its name. A Rust helper belongs to the tests where it stands under `#[cfg(test)]`: itself, its module, or the `mod` that declares its file, whatever that file is called. One under `#[cfg(any(test, feature = \"x\"))]` can be part of what is delivered, so a test that checks only through it is flagged where it is imported by its name or stands in another file whose name does not say that it is for tests (`common.rs`, `test_util.rs`); what a path or `use super::*;` reaches in the same file counts, as does any function of that file. So does `use super::split;` for a function of the code that asserts something of its own input: a test that only calls that one is missed. A helper under `#[cfg(test)]` that only calls such a function checks nothing. A file that is also part of the library (`mod store;` in `lib.rs`, `#[cfg(test)] mod store;` in `main.rs`) is none of the tests'. A Go or Rust helper that gives back a closure with the assertion in it (`func pays(want int) func(*testing.T)`) counts where that closure is called or handed on: as an argument, as a result, into a field or a variable that others see, or in a local that is used so. It does not where it is dropped: in `_`, in a local that nobody reads (`let _f = mk(2);`), also in a list or wrapper of the standard library (`Vec`, `HashMap`, `Box`, `Mutex`), a Go map, slice or struct made there, or a Rust struct written out there that has no `Drop` in the file, by giving the closure itself to `drop` or `mem::forget`, or where it is only printed or compared with `nil`. A value of any other Rust type that holds it counts as used, as its `new`, its `push` or its `Drop` may run it; and a Go helper that uses the closure itself before it gives it back (`t.Cleanup(f); return f`) counts whatever becomes of the result. Not every closure that never runs is seen: among others, one given to a function that ignores it or to `std::thread::spawn` without a `join`, one in a table of which only other fields are read, and one behind a conversion, a named result, a lazy iterator or more than four functions still count. A name that a Go helper gives another value (`st = new(testing.T)`, `for _, r := range rows`) is no handle of the test in it, and a function of the code called `Test…` (`client.TestConnection()`) is not the test of that name. A C# helper (a local function and an `async` lambda in a variable too) that returns a `Task` or `ValueTask` counts where that is awaited, returned, waited for (`.Wait()`, `.Result`, `.GetAwaiter().GetResult()`, `Task.WaitAll`) or handed on, and not where it is dropped, also in a variable that nobody reads, by a bare `await Task.WhenAny(…)` or a `ContinueWith(t => { })`; an `async void` one never counts. One that is not `async` and asserts before it gives a task counts wherever it is called. Which methods give a task is known by their names, so the assertions of a library (`Assert.Contains(…)`, `x.ShouldBe(…)`, `mock.VerifyAll()`) are none of them, whatever methods of that name the project has. NUnit's `Assert.ThrowsAsync`, `CatchAsync` and `DoesNotThrowAsync` wait themselves, so `public void Refuses() => Assert.ThrowsAsync<…>(…);` is a check there and none in xUnit (1.0.0-rc.13). A file that has its `using` elsewhere is NUnit's by `[Test]` or `[TestCase]`, also one of TUnit's that does not name TUnit: there an assertion that is not awaited is credited; an `async` lambda that a list's `ForEach` calls is waited for by nobody. A C# extension method in a namespace of another project (`total.ShouldLeave(3)`) is not followed, and counts by its name; so does what a Ruby module in `lib` or in a gem of the repository gives a test (`include AssertPaid`). Not every way to lose a task is seen: one of which only `IsCompleted`, `Exception` or `GetType()` is read, that is disposed, put in a tuple or a `switch` expression, or started by an `async` lambda in `Task.Run`, or by a delegate's `Invoke()`, still counts. testify's and gotest.tools' `assert` and `require` are known under the name that the import gives them (`is.Equal(t, 3, n)`), but for one brought in with a dot. In Go `wg.Go(func() { … })` is a goroutine like `go func() { … }()`: what it checks counts where the test waits. A function called `assert_…` of a crate that `Cargo.toml` names as a dependency (`serde_test::assert_tokens`, `use itertools::assert_equal;`) is an assertion if it is given a value that may come from the code: with no value (`assert_send::<Order>()`), twice the same, or only literals, values of a crate's types (`Token::U32(1)`) and locals made of them it checks nothing. Other values of the test's own (a constant outside of it, a struct of the project, what a closure or `format!` gives) are not told from the code's, as in `assert_eq!`. A module of the project with the name of a dependency (`use shop::itertools;`) is not taken for it, and it and a dependency with a `path` are judged by what their functions do (1.0.0-rc.13). A function that comes by `use serde_test::*;` or by a `pub use` of the project is not seen to be a library's.",
    },
    Rule {
        id: "CP004",
        slug: "tautological_assertion",
        name: "Tautological Assertion",
        kind: Some(FindingKind::TautologicalAssertion),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::Ast,
        languages: ALL_LANGUAGES,
        detects: "Assertions that cannot fail, judged by one model for every API: self-comparisons (`self.assertEqual(x, x)`, `assertEquals(\"msg\", x, x)`, `assert!(x == x)`), constants (`assert not False`, `assert.False(t, false)`), distinct literals compared as unequal, a length or a number of calls compared with less than nothing (`len(r) > -1`, `m.call_count >= 0`), a value looked for in a list written with it (`r in [r]`, `isIn(r)`), `verify(m, atLeast(0))`; and a value given where the message goes, so that only the first operand is checked (`self.assertTrue(price(), 100)`, `assert price(), 100`, Ruby's `assert_nil price, 100`)",
        rationale: "An assertion that cannot fail checks nothing about the code under test.",
        remediation: "Replace tautological assertions with assertions comparing computed outputs to expected values.",
        example_bad: "#[test]\nfn test_valid() {\n    assert!(true);\n}",
        example_good: "#[test]\nfn test_valid() {\n    assert!(!is_session_valid(200, 100));\n}",
        false_positives: "`assertTrue(price(), 100)` does fail on a falsy value; it is reported because the expected value is never compared. What stands in the message's place is taken for a value only when it is a number, a boolean, or a list, tuple, dictionary or object of nothing but literals: `assert r.ok, (r.status_code, r.text)` is a message. A project's own `assert(actual, expected)` or `assertTrue(a, b)` is left alone. `r == ANY`, `r in {r}` and `r == approx(r)` are left alone: they ask the value's own `__eq__` or `__hash__`, which may be what is tested. In Ruby this is `assert`, `refute` and those with one operand like `assert_nil` and `assert_empty`, and `nil`, a constant of the file that holds such a value and a class of the language are none either (`assert refund(5, 3), 99`, 1.0.0-rc.11); a string, a symbol, `message: …`, a proc, a variable and what a call gives are messages. A value compared with itself is flagged only when nothing is called in it: `refund(5, 3) == refund(5, 3)` runs the code twice and fails where it does not give the same again, so it is not reported, though it says nothing of which result is right. Since 1.0.0-rc.11 also an `async` function that is expected not to throw (`expect(async () => …).not.toThrow()`: it gives a promise, and `await expect(…).resolves` is what waits for it; not where the scanned directory shows that Bun may run the tests, whose `expect` waits (the test command, `package.json`, `bun.lock`, `bun.lockb`, `bunfig.toml`, an import of `bun:test`), or where the file has its `expect` from the project; one that a set-up file puts in the place of the global `expect` is not seen) and a function that is asserted and not called (`assert (lambda: …)`). Since 1.0.0-rc.12 also `expect(() => load(1)).not.toThrow()` where `load` is known to be `async` (see below), and in Python a list or tuple with something in it and a generator that are asserted (`assert [x]`, `assert (r.ok for r in all)`). Since 1.0.0-rc.14 so is an `async` function of the project that is called without `await` where the assertion only says that something is there or is not this value (`assert.ok(isAllowed(\"root\"))`, `expect(load(2)).not.toBe(5)`, `if (!isAllowed()) throw …`; in Python `ok = allowed(\"root\"); assert ok`, `assert load(2) != 5`, which is CP003 there): a promise or a coroutine is always true and equals no plain value. It is known by its own file or by an import of that file, also as a method of a class (`new Repo().ok(1)`), if nothing else there has the name and nothing is mocked or patched. A variable that holds the promise is judged only where nothing but such assertions names it: one that is awaited, returned or given to anything else is left alone. Not known are one that a package or an index file hands on by `export *`, one under a path alias of `tsconfig.json`, a default export, a method of an object that is no class (`const api = { load: async … }`) or whose class the test does not show, a comparison (`isAllowed(\"root\") !== true`, `typeof load(1)`), one with an object or a list, `if (!ok) throw …` for a variable and `if (!isAllowed()) assert.fail()`, any in a file that has a mock of something else, a call in a function nested in the test (`async def main(): assert allowed(\"root\")`), and a function that gives a promise without being `async`. A function or method that is named and not called (`assert is_paid`, `assert account.paid`) is always true as well, and is not reported: whether the name is a variable or a property is not looked up. `if (passed) { t.ok(true) }` is not reported in a test that also calls `fail` on the same object (`t.fail()`).",
    },
    Rule {
        id: "CP005",
        slug: "swallowed_error",
        name: "Swallowed Error",
        kind: Some(FindingKind::SwallowedError),
        severity: RuleSeverity::Medium,
        evidence: EvidenceKind::Ast,
        languages: ALL_LANGUAGES,
        detects: "Empty `catch {}` / `except: pass` / `Err(_) => {}` / `if err != nil {}`",
        rationale: "An error that is caught and dropped turns a failure into silent success.",
        remediation: "Propagate, return, or handle the error instead of silently discarding it.",
        example_bad: "match save_order() {\n    Ok(_) => {}\n    Err(_) => {}\n}",
        example_good: "save_order().map_err(|e| log_and_propagate(e))?;",
        false_positives: "A handler that is empty on purpose (best-effort cleanup) is flagged; suppress it with `codeproof:ignore[swallowed_error]` and say why.",
    },
    Rule {
        id: "CP006",
        slug: "mocked_production",
        name: "Mocked Production Logic",
        kind: Some(FindingKind::MockedProduction),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::Ast,
        languages: ALL_LANGUAGES,
        detects: "Production symbols prefixed with `mock`/`fake`/`stub` outside test paths",
        rationale: "Mock or fake logic in production code can stand in for the real behaviour a requirement needs.",
        remediation: "Remove mock/fake/stub helper logic from production source modules.",
        example_bad: "pub fn stub_payment_gateway() -> bool { true }",
        example_good: "pub fn charge_gateway(client: &impl Gateway) -> Result<(), Error> { client.charge() }",
        false_positives: "The rule reads names only: a production test-support module outside a test path, or a domain word starting with `fake`, is flagged.",
    },
    Rule {
        id: "CP007",
        slug: "hardcoded_secret",
        name: "Hardcoded Secret",
        kind: Some(FindingKind::HardcodedSecret),
        severity: RuleSeverity::Critical,
        evidence: EvidenceKind::Secret,
        languages: ALL_LANGUAGES,
        detects: "Embedded private keys, cloud keys, and token literals in production files",
        rationale: "A credential in source is readable by everyone with the repository, and outlives its rotation in history.",
        remediation: "Remove the embedded credential and load it from environment variables or a secret manager.",
        example_bad: "const KEY: &str = \"ghp_<36 letters and digits>\";",
        example_good: "let key = std::env::var(\"API_KEY\")?;",
        false_positives: "Only known formats are matched (PEM private keys and `sk-`, `ghp_` and `AKIA` tokens); other secrets are missed. Comment lines (`//`, or `#` where the language has it) are skipped, up to where the language ends the line (U+2028, U+2029 and a lone CR in JavaScript). A documented example key in production code is flagged.",
    },
    Rule {
        id: "CP008",
        slug: "excessive_mocking",
        name: "Excessive Mocking",
        kind: Some(FindingKind::ExcessiveMocking),
        severity: RuleSeverity::Medium,
        evidence: EvidenceKind::Ast,
        languages: &["TypeScript", "JavaScript", "Python"],
        detects: "Heavy mock setup within a single test case",
        rationale: "A test that mocks most collaborators checks the mocks' wiring more than the code's behaviour.",
        remediation: "Reduce mock stubbing and assert real behavior with fewer mocked collaborators.",
        example_bad: "test(\"flow\", () => {\n  jest.mock(\"./db\");\n  jest.fn().mockReturnValue(true);\n});",
        example_good: "test(\"flow\", () => {\n  const out = runFlow(inMemoryRepo());\n  expect(out.status).toBe(\"paid\");\n});",
        false_positives: "The rule counts mock calls; it cannot tell an expensive external boundary (which should be mocked) from a collaborator that should be real. A mock without an answer of its own (`jest.fn()`, `vi.fn().mockReturnThis()`) only takes down how it is called and does not count (1.0.0-rc.11).",
    },
    Rule {
        id: "CP009",
        slug: "disconnected_assertion",
        name: "Disconnected Assertion",
        kind: Some(FindingKind::DisconnectedAssertion),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::DataFlow,
        languages: DATAFLOW_LANGUAGES,
        detects: "Assertions depending solely on local constants, literals, or pure fixture helpers",
        rationale: "An assertion whose value never came from production code passes whatever that code does.",
        remediation: "Assert values derived from calling production symbols rather than pure local constants or literals.",
        example_bad: "import { verifyToken } from \"./auth\";\ntest(\"rejects expired\", () => {\n  const x = 2 + 2;\n  expect(x).toBe(4);\n});",
        example_good: "import { verifyToken } from \"./auth\";\ntest(\"rejects expired\", () => {\n  const res = verifyToken(expiredToken);\n  expect(res.valid).toBe(false);\n});",
        false_positives: "The data flow is intraprocedural (plus TS/JS helper summaries): a value produced by production code through a path the analysis does not follow can look disconnected. In Python, a list, dictionary or set of the test that it hands to a call counts as filled there (1.0.0-rc.7) when it starts empty (`cache = {}; run(query, cache); assert cache`) or when the assertion does not hold for it as it is written, so that the call must have changed it. The call has to come before the assertion, with nothing else given to the name in between, and be one of the code under test: a function or class that the test file imports from outside the tests, which a third-party library is too, or a method of what such a call returned. A helper of the tests, a fixture, a fake, a field of the test (`self.client`) or the standard library may have written there what is asserted, so a test in which only these fill the container is reported. One that already holds what is asserted (`row = {\"a\": 1}; save(row); assert row[\"a\"] == 1`) is reported, also where the test means that the call leaves it alone. An f-string comes from the code under test (1.0.0-rc.14) if a value that is put into it does (`f\"Total: {refund(5, 3)}\"`), where what a library gives counts as well; with constants, what a mock gives or a fixture alone it is the test's own, and so is one with what is asked of a module of which the test patches a function (`f\"{service.price(4)}\"` under `patch(\"shop.service.get\")`): compare that without the f-string. In Go, Rust, JavaScript and TypeScript (1.0.0-rc.11) a value of the test is its own only if nothing but the test can have changed it before the assertion: a pointer, struct, list or map that was named before it in a call (other than an assertion or a function of the standard library that only reads), a literal, an assignment, a `return` or a closure, or on which a method was called, may have been changed there, and an assertion on it is not reported. What the call does is not looked at, so an assertion on a list that a call only read, and one on a fake that only the test itself calls, are missed. A number or a text that is handed on stays the test's own, and so does what its own methods give (`name.trim()`, `n.toFixed(2)`), and in Go the length of a list. A name that the test does not declare is never its own. A counter comes from what drives its loop: the condition, the iterator, the channel or the range, or the call that is given the closure it is counted in. Of a loop that is left early (`break`, `return`) nothing is said, unless the test alone decides that. A counter in a loop with literal bounds is reported. An element of a table of the test's own (`want[name]`) is its own whatever gives the key, so a test that asks its table for each name that the code gave (`for _, f := range Files() { if !want[f] { … } }`) is reported: compare what the code gave as a whole. In Rust a field that the test has just set is its own (1.0.0-rc.12) if the test made the value itself (`Order { … }`, `Order::new()`) and the file has no `DerefMut` for its type; one in another file is not seen.",
    },
    Rule {
        id: "CP010",
        slug: "requirement_code_never_executed",
        name: "Requirement Code Never Executed",
        kind: Some(FindingKind::RequirementCodeNeverExecuted),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::Runtime,
        languages: ANY_REPORTED,
        detects: "Requirement-mapped production file with 0 executed lines in runtime coverage",
        rationale: "Tests that never run the code mapped to a requirement are not evidence for it.",
        remediation: "Ensure requirement-mapped tests execute the mapped production source files at runtime.",
        example_bad: "/* Mapped file src/expiry.ts has 0 executed lines in runtime coverage */",
        example_good: "/* Run runtime coverage tests that exercise every mapped requirement file */",
        false_positives: "Needs a coverage report; a report that does not include the file (wrong source root) reads as never executed.",
    },
    Rule {
        id: "CP011",
        slug: "critical_branch_not_exercised",
        name: "Critical Branch Not Exercised",
        kind: Some(FindingKind::CriticalBranchNotExercised),
        severity: RuleSeverity::Medium,
        evidence: EvidenceKind::Runtime,
        languages: ANY_REPORTED,
        detects: "Requirement branch coverage below `[requirements.evidence].min_branch_coverage`",
        rationale: "Untested branches of requirement code are where its error and boundary behaviour lives.",
        remediation: "Add test cases exercising uncovered conditional branches in requirement-mapped files.",
        example_bad: "/* Mapped file src/auth.ts has branch coverage below threshold */",
        example_good: "/* Add positive and negative branch tests exercising error and boundary paths */",
        false_positives: "Branch counts come from the coverage tool; defensive branches that cannot be reached count against the threshold.",
    },
    Rule {
        id: "CP012",
        slug: "ignored_production_return",
        name: "Ignored Production Return",
        kind: Some(FindingKind::IgnoredProductionReturn),
        severity: RuleSeverity::Medium,
        evidence: EvidenceKind::DataFlow,
        languages: DATAFLOW_LANGUAGES,
        detects: "Production call whose return value is discarded without asserting derived state",
        rationale: "Calling production code and ignoring what it returns only shows that it did not crash.",
        remediation: "Bind the production call result and assert on its returned value or thrown error.",
        example_bad: "import { verifyToken } from \"./auth\";\ntest(\"rejects expired\", () => {\n  verifyToken(expiredToken);\n  expect(1 + 1).toBe(2);\n});",
        example_good: "import { verifyToken } from \"./auth\";\ntest(\"rejects expired\", () => {\n  const res = verifyToken(expiredToken);\n  expect(res.error).toBe(\"TOKEN_EXPIRED\");\n});",
        false_positives: "A call made for its side effect, whose effect is then asserted through another value the analysis does not connect, can be flagged. A call that decides a loop or a branch (`for it.Next() { n++ }`, `while q.pop().is_some() {}`) is used by that (1.0.0-rc.11).",
    },
    Rule {
        id: "CP013",
        slug: "critical_behavior_hidden_behind_mocks",
        name: "Critical Behavior Hidden Behind Mocks",
        kind: Some(FindingKind::CriticalBehaviorHiddenBehindMocks),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::DataFlow,
        languages: &[
            "TypeScript",
            "JavaScript",
            "Python",
            "Java",
            "Kotlin",
            "C#",
            "Ruby",
        ],
        detects: "A test that puts a stand-in in the place of what it calls (`patch`, `patch.object`, `mocker`, `monkeypatch`, an assigned `Mock`; `jest.mock`, `spyOn(…).mockReturnValue(…)`, `sinon.stub`, `mock.method`; Mockito's `when(repo.find(1)).thenReturn(…)`, MockK's `every { … }`) and asserts only what that gives back",
        rationale: "Asserting the return value of a mock of the module under test checks the mock, not the module.",
        remediation: "Test real production logic or an isolated in-memory boundary rather than asserting mocked return values of the module under test.",
        example_bad: "import { chargeCard } from \"./billing\";\nvi.mock(\"./billing\");\ntest(\"charges\", () => {\n  expect(chargeCard(100)).toBe(true);\n});",
        example_good: "import { chargeCard } from \"./billing\";\ntest(\"charges\", () => {\n  const res = chargeCard(100, fakeGateway);\n  expect(res.settled).toBe(true);\n});",
        false_positives: "Reported: a test that asserts only what it put there itself, while nothing of the original can run: a call of the member that it replaced, a member that it set on the stand-in, or one of an object it made whose class only keeps what the constructor is given. The stand-in is looked for in the test, in its set-up, fixtures and hooks and at the top of the file. In Python, JavaScript and TypeScript also a test that only calls its own stand-ins and asserts how they were called. In Kotlin the call that was just answered (`every { repo.find(1) } returns 7`, `whenever(…).thenReturn(…)`), and a `verify` of what the test itself calls, also of a mock of the class unless its `@BeforeEach` runs the code or the class extends another (1.0.0-rc.12). In Java (1.0.0-rc.12) a test of which every call is known: it makes Mockito mocks (`mock(X.class)`, `mockStatic`, a field with `@Mock`, `@MockBean` or `@MockitoBean`), tells them what to give (`when`, `given`, `doReturn`, also in the set-up), calls them, builds what the language has (`List.of(…)`), and asserts what they gave or verifies its own call. Any other call ends that in nothing: the code, a helper, a spy, an answer that is computed, a mock that is handed on. Noted: in Python, JavaScript and TypeScript, without a finding, as a limitation of the requirement: a test that calls its own stand-ins and visibly nothing of the project but constructors, asserts what they gave, and is not certain to say nothing. It may be valid: the object's constructor or a property can work out what is asserted. What a fixture (also one of a `conftest.py`), a set-up method or a hook made is judged by its definition, as if the test had made it (1.0.0-rc.11); a parameter that the project does not define is taken for the code. In Kotlin one whose `verify` may count a call of the code. In Java one of only its mocks that made an object of the project, called a method nobody stubbed (it may be `final`), or verifies what it did not call. Not seen: stand-ins that another file or a helper function puts in place (a patch in a `conftest.py`; a set-up method of a base class), patches started in a loop, the mocks of `patch.multiple(…, price=DEFAULT)`, a stand-in first handed to the code, an object that a function of the project makes for the stand-in, an imported factory included (neither a finding nor a note, where 1.0.0-rc.10 could have one), an assertion inside `.then(…)`, other libraries (flexmock, mockito-python), in Java mocks made in a base class, by a library other than Mockito or by a method of the test's own, and in Kotlin whatever is not certain, such as a mock's answer compared as a whole object. Flagged although valid: in Python an object from a fixture, a set-up method, a class decorator or a list at the top of the file that works out what is asserted, a member of an enumeration that does (`Status.PAID.label`), and an original put back through a dictionary (`d[\"service\"].get = real`); in JavaScript and TypeScript an object that a function changed before the stand-in gave it (`grow(order)`), a value compared with one that the code works out (`expect(api.get(1)).toBe(price(2))`), and an original put back by a method called through a subscript, a variable or a short holder (`const c = { svc }; boot(c)`); in Kotlin a member or a star-imported extension of an answer (`repo.get(1).gross()`), and an answer that the code works out (`returns price()`); in Kotlin, C# and Ruby partial mocks that keep the asserted function real, when the target names the whole module.",
    },
    Rule {
        id: "CP014",
        slug: "stale_requirement_evidence",
        name: "Stale Requirement Evidence",
        kind: Some(FindingKind::StaleRequirementEvidence),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::DiffCoverage,
        languages: ANY_REPORTED,
        detects: "Mapped production file changed under `--diff` without passing tests or covered lines",
        rationale: "Evidence gathered before a change says nothing about the changed lines.",
        remediation: "Re-run tests and runtime coverage covering the changed production files/lines mapped to this requirement.",
        example_bad: "/* Production file src/auth.ts changed relative to HEAD while runtime tests were skipped or changed lines had 0 coverage */",
        example_good: "/* Run `codeproof verify --diff HEAD --collect-coverage` and ensure changed lines are executed by passing tests */",
        false_positives: "Changed lines that are comments or formatting count as changed; with zero coverage hits on them the requirement is flagged.",
    },
    Rule {
        id: "CP015",
        slug: "weak_oracle",
        name: "Weak Oracle",
        kind: Some(FindingKind::WeakOracle),
        severity: RuleSeverity::Medium,
        evidence: EvidenceKind::Ast,
        languages: &[
            "TypeScript",
            "JavaScript",
            "Rust",
            "Python",
            "Go",
            "Java",
            "Kotlin",
        ],
        detects: "Test whose every assertion only checks existence or success (`is not None`, `is_ok()`, `toBeDefined()`, `assertNotNull`, `assert.NotNil`)",
        rationale: "Checking only that a value exists or that a call succeeded passes for almost any wrong value.",
        remediation: "Assert on the value itself (equality, error kind, state change), not only that it exists or succeeded.",
        example_bad: "#[test]\nfn parses_token() {\n    assert!(parse(\"a.b.c\").is_ok());\n}",
        example_good: "#[test]\nfn parses_token() {\n    assert_eq!(parse(\"a.b.c\").unwrap().subject, \"b\");\n}",
        false_positives: "`toEqual(expect.anything())` holds for whatever is there, and is weak (1.0.0-rc.11). Type checks (`toBeInstanceOf`, `isinstance`) are deliberately not weak. A test whose point is only that a call succeeds (a smoke test) is flagged.",
    },
    Rule {
        id: "CP016",
        slug: "focused_test",
        name: "Focused Test",
        kind: Some(FindingKind::FocusedTest),
        severity: RuleSeverity::High,
        evidence: EvidenceKind::Ast,
        languages: &["TypeScript", "JavaScript", "Kotlin", "Ruby"],
        detects: "`.only`, `fit`, `fdescribe`: every other test in the file stops running and is treated as skipped",
        rationale: "A focused test silently stops every other test in its file from running.",
        remediation: "Remove `.only`/`fit`/`fdescribe` so every test in the file runs again.",
        example_bad: "it.only(\"charges the card\", () => {\n  expect(charge(100).ok).toBe(true);\n});\nit(\"refunds\", () => { /* never runs */ });",
        example_good: "it(\"charges the card\", () => {\n  expect(charge(100).ok).toBe(true);\n});\nit(\"refunds\", () => { /* runs */ });",
        false_positives: "Focus that a runner ignores (for example `--forbid-only` in CI fails the run instead) is still flagged.",
    },
    Rule {
        id: "CP017",
        slug: "unawaited_assertion",
        name: "Unawaited Assertion",
        kind: Some(FindingKind::UnawaitedAssertion),
        severity: RuleSeverity::Medium,
        evidence: EvidenceKind::Ast,
        languages: &["TypeScript", "JavaScript"],
        detects: "`expect(p).resolves`/`.rejects` neither awaited nor returned, and `expect(p).to.eventually…` and Node's `assert.rejects(p)` as a statement, so the test ends before it is checked; and any assertion in a promise nobody waits for, in a test that has others that count",
        rationale: "An assertion on a promise that is not awaited runs after the test has already passed.",
        remediation: "`await` or `return` the `.resolves`/`.rejects` assertion so the test waits for it.",
        example_bad: "it(\"loads\", () => {\n  expect(load(\"a\")).resolves.toEqual({ id: \"a\" });\n});",
        example_good: "it(\"loads\", async () => {\n  await expect(load(\"a\")).resolves.toEqual({ id: \"a\" });\n});",
        false_positives: "A test whose only assertions are in a promise nobody waits for is reported as CP003 instead. A promise assertion collected into an array and awaited later with `Promise.all` is flagged. Since 1.0.0-rc.12 also a `test.step(…)` of Playwright that nobody awaits. A `t.test(…)` of node's own runner is waited for by the test around it.",
    },
    Rule {
        id: "CP100",
        slug: "unanalysed_file",
        name: "Unanalysed File",
        kind: None,
        severity: RuleSeverity::Error,
        evidence: EvidenceKind::Analysis,
        languages: ALL_LANGUAGES,
        detects: "File that could not be read, or whose syntax tree is too deep to walk safely, so its findings are unknown",
        rationale: "A file that could not be analysed is never reported as clean.",
        remediation: "Make the file readable, or split or simplify it, so it can be analysed.",
        example_bad: "/* A generated file nesting expressions thousands of levels deep */",
        example_good: "/* The same data as a flat table, or the file excluded from analysis */",
        false_positives: "None: the rule reports that the analysis did not run, not a defect.",
    },
    Rule {
        id: "CP101",
        slug: "surviving_mutant",
        name: "Surviving Mutant",
        kind: None,
        severity: RuleSeverity::Warning,
        evidence: EvidenceKind::Mutation,
        languages: ALL_LANGUAGES,
        detects: "AST-guided mutant not killed by the test suite",
        rationale: "An AST-guided mutation in production code was not killed by any test, so no test checks that condition or value.",
        remediation: "Add a boundary or behavioral test asserting the exact condition or branch.",
        example_bad: "/* `password.len() >= 8` mutated to `password.len() > 8` survives if no test passes an 8-char password. */",
        example_good: "#[test]\nfn accepts_eight_characters() {\n    assert!(valid_password(\"12345678\"));\n}",
        false_positives: "Equivalent mutants (a change with no observable effect) survive every test; they are reported like any other survivor.",
    },
];

/// The registry entry of a finding kind.
pub fn for_kind(kind: FindingKind) -> &'static Rule {
    RULES
        .iter()
        .find(|r| r.kind == Some(kind))
        .expect("every FindingKind has a registry entry")
}

/// Looks a rule up by id (`CP001`, case-insensitive) or slug.
pub fn lookup(key: &str) -> Option<&'static Rule> {
    let key = key.trim();
    RULES
        .iter()
        .find(|r| r.id.eq_ignore_ascii_case(key) || r.slug.eq_ignore_ascii_case(key))
}

/// The id range for messages (`CP001`..`CP017`, `CP100`, `CP101`).
pub fn id_summary() -> String {
    let finding: Vec<&str> = RULES
        .iter()
        .filter(|r| r.kind.is_some())
        .map(|r| r.id)
        .collect();
    let others: Vec<String> = RULES
        .iter()
        .filter(|r| r.kind.is_none())
        .map(|r| format!("`{}`", r.id))
        .collect();
    format!(
        "`{}`..`{}`, {}",
        finding.first().copied().unwrap_or_default(),
        finding.last().copied().unwrap_or_default(),
        others.join(", ")
    )
}

impl FindingKind {
    /// This kind's registry entry.
    pub fn rule(&self) -> &'static Rule {
        for_kind(*self)
    }
}

pub(crate) fn default_severity(kind: FindingKind) -> Severity {
    kind.rule()
        .severity
        .finding()
        .expect("finding rules have a finding severity")
}

/// The SARIF `tool.driver.rules` array: one entry per registry rule.
pub fn sarif_rules() -> Vec<serde_json::Value> {
    RULES
        .iter()
        .map(|r| {
            serde_json::json!({
                "id": r.id,
                "name": r.slug,
                "shortDescription": { "text": r.name },
                "fullDescription": { "text": format!("{} {}", r.detects, r.rationale) },
                "help": { "text": r.remediation },
                "defaultConfiguration": { "level": r.severity.sarif_level() },
                "properties": {
                    "slug": r.slug,
                    "evidence": r.evidence.label(),
                    "tags": [r.evidence.label()],
                },
            })
        })
        .collect()
}

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// The README rule table (generated between the `rules` markers).
pub fn render_readme_table() -> String {
    let mut out = String::from(
        "| Rule | Slug | Severity | Category | What It Detects |\n|---|---|---|---|---|\n",
    );
    for r in RULES {
        out.push_str(&format!(
            "| `{}` | `{}` | {} | {} | {} |\n",
            r.id,
            r.slug,
            r.severity.label(),
            r.evidence.label(),
            md_cell(r.detects)
        ));
    }
    out
}

/// The whole of `docs/RULES.md`.
pub fn render_rules_md() -> String {
    let mut out = String::from(
        "# CodeProof rules\n\n<!-- Generated by `codeproof rules --sync-docs .` from src/rules.rs. Do not edit by hand: the test suite fails when this file and the registry differ. -->\n\n",
    );
    out.push_str(&render_readme_table());
    for r in RULES {
        out.push_str(&format!("\n## {} {}\n\n", r.id, r.name));
        out.push_str(&format!(
            "- **Slug:** `{}`\n- **Severity:** {}\n- **Evidence:** {}\n- **Languages:** {}\n",
            r.slug,
            r.severity.label(),
            r.evidence.label(),
            r.languages_text()
        ));
        if r.suppressible() {
            out.push_str(&format!(
                "- **Suppress:** `codeproof:ignore[{}]` behind the line, or on a line of its own above\n",
                r.slug
            ));
        }
        out.push_str(&format!(
            "\n**Detects.** {}\n\n**Why it matters.** {}\n\n**Fix.** {}\n\n**False positives and limits.** {}\n",
            r.detects, r.rationale, r.remediation, r.false_positives
        ));
        out.push_str(&format!(
            "\nBad:\n\n```text\n{}\n```\n\nGood:\n\n```text\n{}\n```\n",
            r.example_bad, r.example_good
        ));
    }
    out
}

const README_BEGIN: &str = "<!-- BEGIN GENERATED: rules (codeproof rules --sync-docs .) -->\n";
const README_END: &str = "<!-- END GENERATED: rules -->";

/// README.md with its generated rule table replaced by the registry's.
pub fn sync_readme(readme: &str) -> anyhow::Result<String> {
    // A README with Windows line endings is synced in LF and written back
    // with CRLF, so the check does not depend on the checkout's settings.
    if readme.contains("\r\n") {
        let synced = sync_readme(&readme.replace("\r\n", "\n"))?;
        return Ok(synced.replace('\n', "\r\n"));
    }
    let begin_marker = README_BEGIN.trim_end();
    if readme.matches(begin_marker).count() > 1 {
        anyhow::bail!(
            "README.md has more than one `{begin_marker}` marker; keep one generated rule table"
        );
    }
    let start = readme
        .find(README_BEGIN)
        .ok_or_else(|| anyhow::anyhow!("README.md has no `{}` marker", README_BEGIN.trim_end()))?;
    let body_start = start + README_BEGIN.len();
    let end_rel = readme[body_start..]
        .find(README_END)
        .ok_or_else(|| anyhow::anyhow!("README.md has no `{README_END}` marker"))?;
    let mut out = String::with_capacity(readme.len());
    out.push_str(&readme[..body_start]);
    out.push_str(&render_readme_table());
    out.push_str(&readme[body_start + end_rel..]);
    Ok(out)
}

/// The generated documentation files under `root`: (path, expected content).
pub fn generated_docs(root: &std::path::Path) -> anyhow::Result<Vec<(std::path::PathBuf, String)>> {
    let readme_path = root.join("README.md");
    let readme = std::fs::read_to_string(&readme_path)
        .map_err(|e| anyhow::anyhow!("reading {}: {e}", readme_path.display()))?;
    Ok(vec![
        (readme_path, sync_readme(&readme)?),
        (root.join("docs").join("RULES.md"), render_rules_md()),
    ])
}

/// Writes the generated docs, or with `check` reports the ones that differ
/// from the registry without writing. Returns the paths that differed.
pub fn sync_docs(root: &std::path::Path, check: bool) -> anyhow::Result<Vec<std::path::PathBuf>> {
    let mut stale = Vec::new();
    for (path, want) in generated_docs(root)? {
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        if have != want {
            if !check {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                crate::output::write_file(&path, &want)?;
            }
            stale.push(path);
        }
    }
    Ok(stale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_finding_kind_has_one_entry_in_order() {
        let kinds: Vec<FindingKind> = RULES.iter().filter_map(|r| r.kind).collect();
        assert_eq!(kinds, FindingKind::all());
        let mut ids: Vec<&str> = RULES.iter().map(|r| r.id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "rule ids are unique");
        assert_eq!(
            RULES.iter().map(|r| r.id).collect::<Vec<_>>(),
            ids,
            "in id order"
        );
        let mut slugs: Vec<&str> = RULES.iter().map(|r| r.slug).collect();
        slugs.sort();
        slugs.dedup();
        assert_eq!(slugs.len(), n, "slugs are unique");
    }

    #[test]
    fn lookup_by_id_and_slug() {
        assert_eq!(lookup("cp016").unwrap().slug, "focused_test");
        assert_eq!(lookup("weak_oracle").unwrap().id, "CP015");
        assert!(lookup("CP999").is_none());
        assert_eq!(id_summary(), "`CP001`..`CP017`, `CP100`, `CP101`");
    }
}
