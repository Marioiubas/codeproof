//! 1.0.0-rc.7: a call is judged by the function it names, and what the
//! static part of the 1.0.0-rc.6 audit found besides (CP-75).
//!
//! The cases are in `fixtures/static/rc7_cases.json`, by subject: small
//! repositories, each scanned on its own, with every finding expected as
//! `kind:symbol`. Each defect is beside controls that keep their credit.

use serde_json::Value;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Duration, Instant};

#[path = "support/served.rs"]
mod served;

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    /// The files of a case.
    fn of(case: &Value) -> Self {
        let repo = Repo::new();
        for (path, text) in case["files"].as_object().unwrap() {
            repo.write(path, text.as_str().unwrap());
        }
        repo
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn scan(&self) -> Value {
        served::scan(self.0.path())
    }

    /// The same by the command, in a process of its own.
    fn scan_alone(&self) -> Value {
        let o = served::quiet(Command::new(env!("CARGO_BIN_EXE_codeproof")))
            .args(["scan", ".", "--format", "json", "--no-cache"])
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        let err = String::from_utf8_lossy(&o.stderr);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}\n{err}"))
    }
}

/// The findings of a report, as `kind:symbol`.
fn found(report: &Value) -> Vec<String> {
    let mut all: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let text = |key: &str| f[key].as_str().unwrap_or("");
            format!("{}:{}", text("kind"), text("symbol"))
        })
        .collect();
    all.sort();
    all
}

/// Scans every case of a subject and reports all that differ.
fn cases(subject: &str, at_least: usize) {
    let text = include_str!("../fixtures/static/rc7_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases = all[subject].as_object().unwrap();
    assert!(cases.len() >= at_least, "{subject}: {} cases", cases.len());
    let mut wrong = Vec::new();
    for (name, case) in cases {
        let repo = Repo::of(case);
        let report = repo.scan();
        // A helper that is real on Unix and empty elsewhere: since 1.0.0-rc.14 the
        // one that the system of the run builds counts.
        let here = case.get("findings_not_unix").filter(|_| !cfg!(unix));
        let mut expected: Vec<&str> = here
            .unwrap_or(&case["findings"])
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        expected.sort_unstable();
        let (tests, got) = (report["tests_found"].as_u64(), found(&report));
        if tests != case["tests"].as_u64() || got != expected {
            wrong.push(format!(
                "{name}: got {got:?} in {tests:?} tests, expected {expected:?} in {}",
                case["tests"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{subject}:\n{}", wrong.join("\n"));
}

// The cases of this file are judged by a process that judges many. The whole
// command says the same, of a case with a finding and of one without.
#[test]
fn a_case_is_judged_the_same_by_the_command() {
    let text = include_str!("../fixtures/static/rc7_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    for subject in [
        "the_nearest_definition",
        "lost_in_an_observable",
        "helpers_that_throw",
        "jsdom_by_configuration",
    ] {
        for has_findings in [true, false] {
            let (name, case) = all[subject]
                .as_object()
                .unwrap()
                .iter()
                .find(|(_, c)| c["findings"].as_array().unwrap().is_empty() != has_findings)
                .unwrap();
            let repo = Repo::of(case);
            let (said, served) = (repo.scan_alone(), repo.scan());
            assert_eq!(said["findings"], served["findings"], "{subject}, {name}");
            assert_eq!(!found(&said).is_empty(), has_findings, "{subject}, {name}");
            assert_eq!(said["test_cases_found"], case["tests"], "{subject}, {name}");
        }
    }
}

// Helpers of one package were one table by name: an emptied `check` was
// credited as soon as another file, class or function had a real one. A call
// is now judged by the definition it names, in all eight languages.
// @req(CP-75)
#[test]
fn a_call_is_judged_by_the_nearest_definition() {
    cases("the_nearest_definition", 130);
}

// What an RxJS subscriber throws is reported to the window under Jest's
// jsdom, and the test passes. The same test fails on Node.
// @req(CP-75)
#[test]
fn an_expectation_in_a_subscriber_is_lost_under_jsdom() {
    cases("lost_in_an_observable", 35);
}

// pytest skips an `async def` test that nothing awaits, and never collects
// `tests/price_tests.py`, unless its configuration says otherwise.
// @req(CP-75)
#[test]
fn pytest_does_not_run_what_it_does_not_collect() {
    cases("not_run_by_pytest", 20);
}

// Surefire runs a `@Nested` class only when it is an inner one: in Kotlin
// that needs the word.
// @req(CP-75)
#[test]
fn a_nested_class_that_is_not_inner_is_not_run() {
    cases("not_run_by_surefire", 6);
}

// `assert send_mail.called` was refused as an echo of the mock, though only
// the code under test can have made the call.
// @req(CP-75)
#[test]
fn what_a_mock_was_called_with_is_evidence() {
    cases("what_a_mock_was_called_with", 15);
}

// The methods of a page object outside a test directory were refused: the
// file was not known to be test code by its `@playwright/test` import.
// @req(CP-75)
#[test]
fn page_objects_are_judged_by_what_their_methods_reach() {
    cases("page_objects", 14);
}

// Spring's `server.verify()` was no assertion, though it fails the test for
// a request that was expected and not made.
// @req(CP-75)
#[test]
fn a_spring_mock_server_checks_when_it_is_verified() {
    cases("spring_mock_server", 7);
}

// A JavaScript helper that throws when two values differ was refused. It
// checks something when it is a function that is called an assertion.
// @req(CP-75)
#[test]
fn a_helper_that_throws_when_values_differ_is_a_check() {
    cases("helpers_that_throw", 24);
}

// A helper that is a module's default export was judged by the name the test
// gives it.
// @req(CP-75)
#[test]
fn a_default_export_is_judged_by_its_body() {
    cases("default_exports", 20);
}

// Checks made through `functools.partial`, a lambda, a context manager's exit
// or a robot of another package were refused.
// @req(CP-75)
#[test]
fn a_check_made_another_way_is_a_check() {
    cases("checks_by_another_way", 15);
}

// `assertThat(total()).as("total")` says what to print and checks nothing;
// nor does a step of a Kotlin flow that is never collected.
// @req(CP-75)
#[test]
fn an_assertion_that_only_describes_checks_nothing() {
    cases("assertions_that_only_describe", 40);
}

// A generator that is only called runs none of its body, a context manager
// without `with` neither, and the second of two functions replaces the first.
// @req(CP-75)
#[test]
fn a_python_helper_that_does_not_run_checks_nothing() {
    cases("python_helpers_that_run_nothing", 10);
}

// `len(r) > -1`, `r in [r]` and the like hold whatever `r` is; `r == ANY`
// asks for its `__eq__`.
// @req(CP-75)
#[test]
fn a_check_that_always_holds_is_reported() {
    cases("checks_that_always_hold", 38);
}

// The nearest definition counted against a test although another one may run:
// one under a condition, a decorated or overridden one, one of a class that
// is mixed, patched or named twice. Only a proven one does now.
// @req(CP-75)
#[test]
fn a_definition_counts_against_a_test_only_when_it_is_proven_to_run() {
    cases("a_definition_that_is_not_proven_to_run", 65);
}

// A helper that calls something unknown was credited with what another
// function of that name checks, where rc.6 did not.
// @req(CP-75)
#[test]
fn what_another_function_of_the_name_checks_is_no_credit_for_a_helper() {
    cases("a_guess_in_a_helper", 4);
}

// A class was credited with what its `__enter__` and `__exit__` check
// although no `with` ever entered it.
// @req(CP-75)
#[test]
fn a_context_manager_is_judged_by_whether_it_is_entered() {
    cases("a_context_manager_that_is_not_entered", 4);
}

// `verify(repo).get(3)` was taken for an assertion that only describes.
// @req(CP-75)
#[test]
fn what_describes_an_assertion_checks_nothing_only_there() {
    cases("what_only_describes", 10);
}

// `r == ANY` and `r in {r}` ask the value's own methods, which may be broken;
// how often a mock was called is never below zero.
// @req(CP-75)
#[test]
fn an_assertion_that_can_fail_is_no_tautology() {
    cases("what_can_fail_after_all", 7);
}

// A helper that throws from a timer or a promise nobody awaits, a Playwright
// helper that is not awaited and a mock server that expects nothing were
// credited.
// @req(CP-75)
#[test]
fn a_failure_that_reaches_nobody_is_no_check() {
    cases("what_is_thrown_to_nobody", 11);
}

// Files and `async` tests that pytest does run were reported as skipped, for
// what the configuration says was not all read.
// @req(CP-75)
#[test]
fn a_test_is_not_run_only_when_all_that_is_configured_says_so() {
    cases("a_configuration_that_says_otherwise", 32);
}

// `jest --init` writes "passed to the testEnvironment" in a comment, which
// was read as a second environment; and one that is commented out counted.
// @req(CP-75)
#[test]
fn a_comment_in_a_jest_configuration_says_nothing() {
    cases("a_configuration_of_jest", 14);
}

// Surefire runs a static nested class that an `<include>` names.
// @req(CP-75)
#[test]
fn what_surefire_is_told_to_include_is_run() {
    cases("what_surefire_is_told", 10);
}

// Any import of TestNG switched the rule for private Jupiter tests off.
// @req(CP-75)
#[test]
fn a_private_jupiter_test_is_not_run_whatever_else_is_imported() {
    cases("private_jupiter_tests", 7);
}

// JavaScript ends a line, and so a `//` comment, at U+2028, U+2029 and a lone
// CR too: a secret after one of them was taken for part of the comment.
// @req(CP-75)
#[test]
fn a_secret_after_any_line_end_is_seen() {
    let key = ["AKIA", "QRSTUVWXYZ", "234567"].concat();
    for (end, seen) in [
        ("\n", true),
        ("\u{2028}", true),
        ("\u{2029}", true),
        ("\r", true),
        ("\r\n", true),
        (" ", false),
        ("\u{a0}", false),
    ] {
        let repo = Repo::new();
        repo.write(
            "src/a.js",
            &format!("// note{end}const key = \"{key}\";\nmodule.exports = key;\n"),
        );
        let found = found(&repo.scan());
        let is = found.iter().any(|f| f.starts_with("hardcoded_secret:"));
        assert_eq!(is, seen, "{end:?}: {found:?}");
    }
}

/// Scans what `make` writes for `n` and for `4n`, and checks that the larger
/// scan takes less than twelve times as long: a linear one takes about four
/// times, a quadratic one sixteen. The smaller counts by its best run of two,
/// the larger by its first, which another could only lower. While that is over
/// the limit both are run again, up to three times: other work on the machine
/// slows some runs, and what is quadratic all of them.
fn scales(what: &str, n: usize, make: impl Fn(&Repo, usize)) {
    static TIMING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _alone = TIMING.lock().unwrap_or_else(|e| e.into_inner());
    let repos = [n, 4 * n].map(|size| {
        let repo = Repo::new();
        make(&repo, size);
        (repo, size)
    });
    let mut best = [Duration::MAX; 2];
    let within = |best: &[Duration; 2]| best[1] < best[0].max(Duration::from_millis(100)) * 12;
    let time = |which: usize| {
        let (repo, size) = &repos[which];
        let t = Instant::now();
        let report = repo.scan_alone();
        let took = t.elapsed();
        assert_eq!(report["test_cases_found"], *size, "{what}");
        took
    };
    best[0] = time(0);
    for _ in 0..4 {
        best[0] = best[0].min(time(0));
        best[1] = best[1].min(time(1));
        if within(&best) {
            break;
        }
    }
    let [small, large] = best;
    eprintln!("{what}: n={n} {small:?}, 4n={} {large:?}", 4 * n);
    assert!(
        within(&best),
        "{what}: {small:?} at n={n} but {large:?} at 4n: super-linear growth"
    );
}

// Every file of a package was judged against a copy of all the others: 2,000
// test classes in one directory took half a minute.
// @req(CP-75)
#[test]
fn many_test_files_in_one_directory_are_linear() {
    scales("java", 400, |repo, n| {
        for i in 0..n {
            repo.write(
                &format!("src/test/java/p/C{i}Test.java"),
                &format!(
                    "package p;\nimport org.junit.jupiter.api.*;\nclass C{i}Test {{\n  static void check(int a) {{ Assertions.assertEquals(1, a); }}\n  @Test void t{i}() {{ check(Math.abs(-1)); }}\n}}\n"
                ),
            );
        }
    });
    scales("kotlin", 400, |repo, n| {
        for i in 0..n {
            repo.write(
                &format!("src/test/kotlin/p/C{i}Test.kt"),
                &format!(
                    "package p\nimport org.junit.jupiter.api.*\nprivate fun check(a: Int) {{ Assertions.assertEquals(1, a) }}\nclass C{i}Test {{ @Test fun t{i}() {{ check(Math.abs(-1)) }} }}\n"
                ),
            );
        }
    });
    // Each class extends the one of the file before.
    scales("java, a chain", 200, |repo, n| {
        for i in 0..n {
            let base = i.checked_sub(1).map(|b| format!("extends C{b}Test "));
            let base = base.unwrap_or_default();
            repo.write(
                &format!("src/test/java/p/C{i}Test.java"),
                &format!(
                    "package p;\nimport org.junit.jupiter.api.*;\nclass C{i}Test {base}{{ @Test void t{i}() {{ Assertions.assertEquals(1, Math.abs(-1)); }} }}\n"
                ),
            );
        }
    });
}

// What `this` is in a lambda was worked out anew from each one within it,
// and the type of a call from each one chained to it.
// @req(CP-75)
#[test]
fn nested_lambdas_and_chained_calls_are_linear() {
    let kotlin = |repo: &Repo, n: usize, before: &str, body: String| {
        let mut text = format!("{before}\nclass T0Test {{\n");
        let _ = writeln!(text, "  @Test fun deep() {{ {body} }}");
        for i in 1..n {
            let _ = writeln!(text, "  @Test fun t{i}() {{ assertEquals({i}, f({i})) }}");
        }
        text.push_str("}\n");
        repo.write("src/test/kotlin/T0Test.kt", &text);
    };
    scales("kotlin, run", 500, |repo, n| {
        let body = format!("{}check(1, f()){}", "run { ".repeat(n), " }".repeat(n));
        let check = "fun check(a: Int, b: Int) { assertEquals(a, b) }";
        kotlin(repo, n, check, body);
    });
    scales("kotlin, chains", 25, |repo, n| {
        let links = |name: &str| format!("{name}(){}", format!(".{name}()").repeat(n));
        let mut before = String::from("class Page {\n  fun check() { assertEquals(1, f()) }\n");
        for (a, b) in [("a", "b"), ("b", "c"), ("c", "d"), ("d", "e"), ("e", "g")] {
            let _ = writeln!(before, "  fun {a}() = {}", links(b));
        }
        before.push_str("  fun g(): Page = this\n}\n");
        kotlin(
            repo,
            n,
            &before,
            format!("Page(){}.check()", ".a()".repeat(n)),
        );
    });
}

// A Python class with many bases took time in the number of its bases times
// that of its methods.
// @req(CP-75)
#[test]
fn a_python_class_with_many_bases_is_linear() {
    // Whether each base has a method of its own, or all of them the same, and
    // whether each base is known.
    for (own, last) in [
        (true, ""),
        (false, ""),
        (true, ", unittest.TestCase"),
        (true, ", Other"),
    ] {
        scales("python, bases", 500, |repo, n| {
            let method = |i: usize| if own { format!("m{i}") } else { "m".into() };
            let mut text = String::new();
            for i in 0..n {
                let m = method(i);
                let _ = write!(
                    text,
                    "class B{i}:\n    def {m}(self):\n        assert self.x\n\n\n"
                );
            }
            let bases: Vec<String> = (0..n).map(|i| format!("B{i}")).collect();
            let _ = writeln!(text, "class TestT({}{last}):", bases.join(", "));
            for i in 0..n {
                let m = method(i);
                let _ = write!(text, "    def test_{i}(self):\n        self.{m}()\n\n");
            }
            repo.write("tests/test_a.py", &text);
        });
    }
}

// The new readers of JavaScript's `throw` ask about each once.
// @req(CP-75)
#[test]
fn many_throws_in_one_helper_are_linear() {
    scales("javascript, throws", 1000, |repo, n| {
        let mut text = String::from("function same(a, b) {\n");
        for i in 0..n {
            let _ = writeln!(text, "  if (a[{i}] !== b[{i}]) throw new Error('{i}');");
        }
        text.push_str("  if (a !== b) {\n");
        for _ in 0..n {
            text.push_str("    throw new Error('no');\n");
        }
        text.push_str("  }\n}\n");
        for i in 0..n {
            let _ = writeln!(text, "test('t{i}', () => {{ same(f({i}), {i}); }});");
        }
        repo.write("test/a.test.js", &text);
    });
}

// What a call hands to other code, what is extended or patched, and how deep
// a promise is, is asked about once for each.
// @req(CP-75)
#[test]
fn what_makes_a_definition_uncertain_is_found_in_linear_time() {
    scales("python, handed over", 400, |repo, n| {
        let mut text = String::from("import unittest\n\n\nclass TestT(unittest.TestCase):\n");
        for i in 0..n {
            let _ = write!(
                text,
                "    def h{i}(self, d):\n        def cb(r):\n            self.h{}(r)\n\n        \
                 d.addCallback(cb)\n\n    def test_{i}(self):\n        self.h{i}(f({i}))\n\n",
                (i + 1) % n
            );
        }
        repo.write("tests/test_a.py", &text);
    });
    scales("python, overridden", 300, |repo, n| {
        for i in 0..n {
            repo.write(
                &format!("tests/test_{i}.py"),
                &format!(
                    "from tests.base import Base\n\n\nclass Test{i}(Base):\n    def check(self, a):\n        assert a\n\n    def test_{i}(self):\n        self.run_it(f({i}))\n"
                ),
            );
        }
        repo.write(
            "tests/base.py",
            "class Base:\n    def check(self, a):\n        pass\n\n    def run_it(self, a):\n        self.check(a)\n",
        );
    });
    scales("java, servers", 300, |repo, n| {
        let mut text = String::from(
            "package p;\nimport org.junit.jupiter.api.*;\nimport org.springframework.test.web.client.*;\nclass ATest {\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "  MockRestServiceServer s{i};\n  @Test void t{i}() {{ s{i}.expect(x({i})); go({i}); s{i}.verify(); }}"
            );
        }
        text.push_str("}\n");
        repo.write("src/test/java/p/ATest.java", &text);
    });
    scales("javascript, promises", 400, |repo, n| {
        let mut text = String::new();
        for i in 0..n {
            let _ = writeln!(
                text,
                "function c{i}(a, b) {{ a{}; }}\ntest('t{i}', () => {{ c{i}(f({i}), {i}); }});",
                ".then(() => { if (a !== b) throw new Error('x'); })".repeat(4)
            );
        }
        repo.write("test/a.test.js", &text);
    });
}

// A function without an assertion counted against a test although another one
// may be what runs: a type said in Python or TypeScript binds nobody, a class of
// Java may be extended in Kotlin, a fixture gives what it likes, and a name, an
// object or a class can be given something else while the tests run.
// @req(CP-75)
#[test]
fn what_may_be_another_function_is_judged_by_its_name() {
    cases("what_may_be_another_function", 119);
}

// What a file gives another value, and what calls something it was given, is
// noted once for each.
// @req(CP-75)
#[test]
fn what_is_given_and_reassigned_is_found_in_linear_time() {
    scales("python, given and reassigned", 400, |repo, n| {
        let mut text = String::from("import pytest\n\n\n");
        for i in 0..n {
            let _ = write!(
                text,
                "class C{i}:\n    def h(self, a, b):\n        self.f{i}(a, b)\n        T[{i}](a)\n\n\n\
                 def g{i}(a, b, k):\n    global c{i}\n    c{i} = C{i}()\n    setattr(C{i}, k, a)\n    b(a)\n\n\n\
                 @pytest.mark.parametrize('p{i}', [1])\ndef test_{i}(p{i}):\n    C{i}().h(f({i}), 1)\n    g{i}(1, 2, 3)\n\n\n"
            );
        }
        repo.write("tests/test_a.py", &text);
    });
    scales("typescript, given and reassigned", 400, |repo, n| {
        let mut text = String::new();
        for i in 0..n {
            let _ = writeln!(
                text,
                "class C{i} {{ constructor(private f: any) {{}} h(a, b) {{ this.f(a, b); }} }}\n\
                 let c{i}: C{i};\nlet g{i} = () => {{}};\n\
                 beforeEach(() => {{ c{i} = new C{i}(x); [g{i}] = [x]; C{i}.prototype[k] = x; }});\n\
                 test('t{i}', () => {{ c{i}.h(f({i}), 1); g{i}(); }});"
            );
        }
        repo.write("test/a.test.ts", &text);
    });
}

// A factory that asks for arguments (`assert queries`, of `*queries`) made every
// test that calls it one that checks something.
// @req(CP-75)
#[test]
fn asking_for_arguments_is_no_check() {
    cases("what_only_asks_for_arguments", 12);
}

// `Optional.of(3).orElseThrow(AssertionError::new)` cannot fail, and what
// another Optional was made of is not looked for.
// @req(CP-75)
#[test]
fn an_optional_that_is_never_empty_checks_nothing() {
    cases("an_optional_that_is_never_empty", 4);
}

// A test whose only subtests skip passes, and was taken for one that checks.
// @req(CP-75)
#[test]
fn a_test_of_which_every_subtest_skips_is_skipped() {
    cases("subtests_that_all_skip", 10);
}

// `cache = {}; load("a", cache); assert cache` was said to check a constant.
// @req(CP-75)
#[test]
fn what_is_handed_over_may_come_back_filled() {
    cases("filled_by_what_it_is_given_to", 6);
}

// What a test hands over, its subtests and the parameters that gather
// arguments are read once for each function.
// @req(CP-75)
#[test]
fn subtests_and_gathered_arguments_are_read_in_linear_time() {
    scales("python, subtests", 400, |repo, n| {
        let mut text = String::from("import pytest\n\n\n");
        for i in 0..n - 1 {
            let _ = write!(
                text,
                "def m{i}(*a{i}, **k{i}):\n    assert a{i}\n    return f(a{i}, k{i})\n\n\n\
                 def test_{i}(subtests):\n    x{i} = {{}}\n    with subtests.test():\n        pytest.skip('x')\n        m{i}(x{i})\n\n\n"
            );
        }
        text.push_str("def test_long(subtests):\n");
        for i in 0..n {
            let _ = write!(
                text,
                "    y{i} = []\n    with subtests.test():\n        g(y{i}, [y{i}])\n        pytest.skip('x')\n"
            );
        }
        repo.write("tests/test_a.py", &text);
    });
}

// `payload = {"a": 1}; save(payload); assert payload["a"] == 1` holds whatever
// `save` does, and was credited as if that had filled it.
// @req(CP-75)
#[test]
fn what_holds_as_the_test_wrote_it_is_not_filled_by_a_call() {
    cases("what_the_test_wrote_itself", 17);
}

// `two(*rows())` was said to check nothing where `two` asserts how many it was
// given, though that is what `rows()` gives back.
// @req(CP-75)
#[test]
fn arguments_that_are_spread_from_data_can_be_counted() {
    cases("arguments_spread_from_data", 10);
}

// A subtest that checks something and then skips the rest was reported as one
// that always skips.
// @req(CP-75)
#[test]
fn a_subtest_that_checks_before_it_skips_is_not_skipped() {
    cases("checked_before_the_skip", 7);
}

// Nor was a test left alone that checks beside such a subtest: in a value it
// keeps, in what a loop goes through or in what the subtest is given.
// @req(CP-75)
#[test]
fn a_step_beside_a_skipped_subtest_may_check() {
    cases("a_step_beside_a_skipped_subtest", 14);
}

// What a test hands over is read once for each function, and what it holds
// once for each assertion.
// @req(CP-75)
#[test]
fn what_is_handed_over_is_followed_in_linear_time() {
    scales("python, filled", 400, |repo, n| {
        let mut text = String::from("from src.p import load, two\n\n\n");
        for i in 0..n - 1 {
            let _ = write!(
                text,
                "def test_{i}():\n    c{i} = {{}}\n    load({i}, c{i})\n    assert c{i}[{i}] == 1\n    two(*c{i})\n\n\n"
            );
        }
        text.push_str("def test_long():\n    one = []\n");
        for i in 0..n {
            let _ = write!(
                text,
                "    d{i} = {{'a': {i}}}\n    load('a', d{i})\n    load({i}, one)\n    assert d{i}['a'] == 1\n    assert one\n    one = [{i}]\n"
            );
        }
        repo.write("src/__init__.py", "");
        repo.write(
            "src/p.py",
            "def load(k, into):\n    into[k] = 1\n\n\ndef two(*a):\n    assert len(a) == 2\n",
        );
        repo.write("tests/test_a.py", &text);
    });
}

// `s.each(s.check)` was credited where any suite of the package had a `check`
// that asserts, though that of its own does nothing.
// @req(CP-75)
#[test]
fn a_function_that_is_handed_over_is_judged_by_its_definition() {
    cases("a_function_that_is_only_named", 6);
}

// `s.req.Equal(3, n)` was no assertion, and what a mock checks after each test
// none of the test, in a suite that embeds another: there no test was read
// before.
// @req(CP-75)
#[test]
fn an_assertion_object_that_a_suite_holds_asserts() {
    cases("an_assertion_object_in_a_field", 32);
}

// A helper of a suite was one that checks something by the name of what it
// calls: `s.Equal(n, n)`, an `Equal` of its own, or after it has skipped.
// @req(CP-75)
#[test]
fn a_helper_of_a_suite_checks_what_a_test_would() {
    cases("a_helper_of_a_suite", 13);
}

// `s := struct{ OrderSuite }{}; suite.Run(t, &s)` was read as if nothing ran
// the suite.
// @req(CP-75)
#[test]
fn a_suite_may_be_run_in_a_struct_without_a_name() {
    cases("a_suite_in_a_struct_without_a_name", 2);
}

// A suite of `package p` that only `package p_test` runs, by a type that
// embeds it, was taken for one with set-up of its own: that its `SetupTest`
// skips every test went unsaid. Nor does a type of another package run it that
// only has its name, or that of one that embeds it.
// @req(CP-75)
#[test]
fn a_suite_that_only_another_package_runs_is_read_with_it() {
    cases("a_suite_that_only_another_package_runs", 22);
}

// The fields that hold an assertion object, the functions that are named, and
// what a test holds of them, are noted once for each.
// @req(CP-75)
#[test]
fn many_fields_with_an_assertion_object_are_linear() {
    scales("go, fields", 400, |repo, n| {
        let mut text = String::from(
            "package p\n\nimport (\n\t\"testing\"\n\n\t\"github.com/stretchr/testify/require\"\n\t\"github.com/stretchr/testify/suite\"\n)\n\n",
        );
        for i in 0..n / 2 {
            let _ = writeln!(
                text,
                "type S{i} struct {{\n\tsuite.Suite\n\treq{i} *require.Assertions\n}}\n\nfunc (s *S{i}) SetupTest() {{ s.req{i} = s.Require() }}\n\nfunc (s *S{i}) each(f func(int)) {{ f({i}) }}\n\nfunc (s *S{i}) check(n int) {{ r := s.req{i}; r.Equal({i}, n) }}\n\nfunc (s *S{i}) TestV{i}() {{ s.each(s.check); r := s.Require(); r.Equal({i}, f({i})) }}\n\nfunc TestS{i}(t *testing.T) {{ suite.Run(t, new(S{i})) }}\n"
            );
        }
        repo.write("a_test.go", &text);
    });
}

// What an RxJS subscriber throws under jsdom fails the test that is running
// when a timer throws it again: that was left out where something waits.
// @req(CP-75)
#[test]
fn a_subscriber_that_throws_is_seen_by_a_test_that_waits() {
    cases("a_subscriber_in_a_file_that_waits", 14);
}

// `jest --config jest.dom.js && jest api` was read as if all ran in jsdom.
// @req(CP-75)
#[test]
fn a_run_of_jest_without_a_configuration_is_one_of_its_own() {
    cases("a_second_run_of_jest", 10);
}

// Where a file waits is found once.
// @req(CP-75)
#[test]
fn many_waits_in_one_file_are_linear() {
    scales("javascript, waits", 400, |repo, n| {
        let mut text = String::from("import { total } from '../src/p';\n");
        for i in 0..n {
            let _ = writeln!(
                text,
                "function w{i}() {{ return new Promise(r => setTimeout(r, {i})); }}\ntest('t{i}', async (done) => {{ total({i}).subscribe(v => {{ expect(v).toBe({i}); }}); server{i}.close(done); await w{i}(); }});"
            );
        }
        repo.write("package.json", r#"{"scripts":{"test":"jest --env=jsdom"},"dependencies":{"rxjs":"7"},"devDependencies":{"jest":"29"}}"#);
        repo.write("test/a.test.js", &text);
    });
}

// A Go suite was one only if it embedded testify's own: the tests of
// `type OrderSuite struct{ BaseSuite }` were not read at all, nor was the
// set-up it has from there. What it inherits counts under the suites that
// run it, as `go test -v` reports it.
// @req(CP-75)
#[test]
fn a_go_suite_that_embeds_a_suite_has_tests_of_its_own() {
    cases("a_go_suite_of_a_suite", 27);
}

// What a package says of its suites is held once, not once for each file.
// @req(CP-75)
#[test]
fn many_go_suites_of_one_base_are_linear() {
    // Two tests for each suite, the one they share and a plain one.
    scales("go, suites", 500, |repo, n| {
        let head = "package p\n\nimport (\n\t\"testing\"\n\n\t\"github.com/stretchr/testify/suite\"\n)\n\n";
        let mut text = format!(
            "{head}type Base struct{{ suite.Suite }}\n\nfunc (s *Base) TestShared() {{ s.Equal(3, f(3)) }}\n\nfunc TestPlain(t *testing.T) {{ if f(1) != 1 {{ t.Fatal() }} }}\n\n"
        );
        for i in 0..(n - 2) / 2 {
            let _ = writeln!(
                text,
                "type S{i} struct{{ Base }}\n\nfunc (s *S{i}) TestV{i}() {{ s.Equal({i}, f({i})) }}\n\nfunc TestS{i}(t *testing.T) {{ suite.Run(t, new(S{i})) }}\n"
            );
        }
        repo.write("a_test.go", &text);
    });
}

// What runs a suite of another package is judged once for each suite.
// @req(CP-75)
#[test]
fn many_go_suites_that_another_package_runs_are_linear() {
    scales("go, suites of another package", 400, |repo, n| {
        let head = |p: &str, more: &str| {
            format!(
                "package {p}\n\nimport (\n\t\"testing\"\n\n\t\"github.com/stretchr/testify/suite\"\n{more})\n\n"
            )
        };
        let mut own = head("p", "");
        own.push_str("type One struct{ suite.Suite }\n\nfunc (s *One) SetupTest() { s.T().Skip(\"later\") }\n\n");
        let mut other = head("p_test", "\t\"x/p\"\n");
        for i in 0..n / 4 {
            let _ = writeln!(
                own,
                "type S{i} struct{{ suite.Suite }}\n\nfunc (s *S{i}) SetupTest() {{ s.T().Skip(\"later\") }}\n\nfunc (s *S{i}) TestV{i}() {{ s.Equal({i}, f({i})) }}\n\nfunc (s *One) TestW{i}() {{ s.Equal({i}, f({i})) }}\n"
            );
            let _ = writeln!(
                other,
                "type M{i} struct{{ p.S{i} }}\n\nfunc TestM{i}(t *testing.T) {{ suite.Run(t, new(M{i})) }}\n\ntype O{i} struct{{ p.One }}\n\nfunc TestO{i}(t *testing.T) {{ suite.Run(t, new(O{i})) }}\n"
            );
        }
        repo.write("a_test.go", &own);
        repo.write("b_test.go", &other);
    });
}

// Jest's environment was known only from a `jest.config` of the directory
// with one plain key: not from a file the command or a script names, not for
// one project of several, and not by the presets that bring jsdom.
// @req(CP-75)
#[test]
fn the_configuration_that_jest_is_given_says_whether_it_is_jsdom() {
    cases("jsdom_by_configuration", 52);
}

// A testify mock that nothing is expected of, or only calls that may be made,
// passes `AssertExpectations`, and was credited as a check; a constructor was
// taken for one that checks its mock by a comment.
// @req(CP-75)
#[test]
fn a_mock_that_nothing_is_expected_of_checks_nothing() {
    cases("a_mock_that_nothing_is_expected_of", 13);
}

// Every test of a suite was credited with the mock that the suite it embeds
// checks after each test, also with a hook of its own that checks nothing.
// @req(CP-75)
#[test]
fn a_mock_that_an_embedded_suite_checks_is_no_check_of_each_test() {
    cases("a_suite_whose_base_checks_a_mock", 9);
}

// What a Python class asserts of its arguments as it is made or entered was
// credited to the test, whose own check had been emptied.
// @req(CP-75)
#[test]
fn what_a_constructor_asserts_is_no_check_of_the_test() {
    cases("what_a_constructor_asserts", 9);
}

// `if (n > this.balance) throw new Error(…)` in a fake, and the same in a
// guard or a seed, was credited as if it compared a result.
// @req(CP-75)
#[test]
fn a_fake_that_refuses_a_call_checks_nothing() {
    cases("what_a_fake_throws", 11);
}

// A method of the code under test that asserts was credited to the test when
// its file imports a test framework, as a plugin of pytest does, or is in a
// package called `testing`.
// @req(CP-75)
#[test]
fn code_that_imports_a_test_framework_is_not_test_code() {
    cases("code_that_imports_a_test_framework", 12);
}

// A dictionary that a helper of the tests fills with what is then asserted
// was taken for one that the code under test fills.
// @req(CP-75)
#[test]
fn a_container_that_a_helper_fills_shows_nothing() {
    cases("a_container_that_a_helper_fills", 7);
}

// `orElseThrow(() -> new AssertionError(…))` was credited where it looks for
// a row in the test's own list.
// @req(CP-75)
#[test]
fn looking_for_a_row_of_the_test_is_no_check() {
    cases("a_row_that_is_not_there", 3);
}

// `assert send.called` was credited where the test itself called the mock or
// wrote the record, and where any record passes.
// @req(CP-75)
#[test]
fn a_record_that_the_test_makes_is_no_evidence() {
    cases("a_record_that_the_test_makes", 13);
}

// `skip = True` in a helper was read as pytest's `skip`, and what follows as
// never run; a Go helper was not found when it is called with its type.
// @req(CP-75)
#[test]
fn a_variable_called_skip_skips_nothing() {
    cases("a_name_that_skips_nothing", 6);
}

// Checks that are known by the name a library gives them were credited where
// that is a method of the code under test, and where they cannot fail.
// @req(CP-75)
#[test]
fn a_check_of_a_library_is_more_than_its_name() {
    cases("a_check_of_a_library_by_its_name", 14);
}

// Who calls a mock, and what fills a container, is read once for each test.
// @req(CP-75)
#[test]
fn a_python_test_with_many_records_and_containers_is_linear() {
    scales("python, records of a mock", 250, |repo, n| {
        repo.write(
            "shop/pay.py",
            "def send(n):\n    pass\n\n\ndef charge(n):\n    send(n)\n",
        );
        let mut text = String::from(
            "from unittest.mock import patch\n\nfrom shop.pay import charge\n\n\n@patch(\"shop.pay.send\")\ndef test_a(send):\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "    v{i} = charge({i})\n    d{i} = []\n    v{i}.x(d{i})\n    assert send.called\n    assert d{i} == [{i}]"
            );
        }
        for i in 1..n {
            let _ = writeln!(text, "\n\ndef test_b{i}():\n    assert charge({i}) == {i}");
        }
        repo.write("tests/test_a.py", &text);
    });
}
