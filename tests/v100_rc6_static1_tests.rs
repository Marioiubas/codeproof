//! 1.0.0-rc.6: tests that check nothing or never run, and valid tests that
//! were refused, in Python, JavaScript, Java and Kotlin (CP-74, the static
//! part of the 1.0.0-rc.5 audit).
//!
//! The cases are in `fixtures/static/rc6_static1_cases.json`, by the audit's
//! item: small repositories, each scanned on its own, with every finding
//! expected. Each defect is beside controls that keep their credit.

use serde_json::Value;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(args).current_dir(self.0.path());
        c
    }

    fn json(&self, args: &[&str]) -> (i32, Value) {
        let o = self.command(args).output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        (
            o.status.code().unwrap_or(-1),
            serde_json::from_str(&out).unwrap_or_else(|e| {
                panic!(
                    "{args:?}: {e}: {out}\n{}",
                    String::from_utf8_lossy(&o.stderr)
                )
            }),
        )
    }
}

fn found(report: &Value) -> Vec<String> {
    let mut all: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let file = Path::new(f["file"].as_str().unwrap());
            format!(
                "{}:{}:{}",
                f["kind"].as_str().unwrap(),
                file.file_name().unwrap().to_string_lossy(),
                f["line"]
            )
        })
        .collect();
    all.sort();
    all
}

/// Scans every case of an audit item and reports all that differ.
fn item(id: &str, at_least: usize) {
    let text = include_str!("../fixtures/static/rc6_static1_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases = all[id].as_object().unwrap();
    assert!(cases.len() >= at_least, "{id}: {} cases", cases.len());
    let mut wrong = Vec::new();
    for (name, case) in cases {
        let repo = Repo::new();
        for (path, text) in case["files"].as_object().unwrap() {
            repo.write(path, text.as_str().unwrap());
        }
        let (exit, report) = repo.json(&["scan", ".", "--format", "json", "--no-cache"]);
        let expected: Vec<&str> = case["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        let got = (exit, report["test_cases_found"].as_u64(), found(&report));
        if got.0 != case["exit"] || got.1 != case["tests"].as_u64() || got.2 != expected {
            wrong.push(format!(
                "{name}: got {got:?}, expected exit {} with {} tests and {expected:?}",
                case["exit"], case["tests"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{id}:\n{}", wrong.join("\n"));
}

/// The assertions of a supertest chain that nothing awaits never run, and the
/// test passed as verified.
// @req(CP-74)
#[test]
fn an_assertion_in_a_promise_no_test_waits_for_is_no_check() {
    item("S1", 50);
}

/// The checks of an `async` helper that is called without `await` counted,
/// although the test ends before they run.
// @req(CP-74)
#[test]
fn an_async_helper_nobody_awaits_checks_nothing() {
    item("S8", 20);
}

/// Assertions in a `CompletableFuture`, Reactor, RxJava or coroutine pipeline
/// that is never joined, and in a pool that is never waited for, counted.
// @req(CP-74)
#[test]
fn a_jvm_pipeline_nobody_waits_for_checks_nothing() {
    item("S2", 90);
}

/// JUnit does not run a private, static or value-returning `@Test`, or one in
/// a class it does not enter, and it was counted.
// @req(CP-74)
#[test]
fn a_junit_test_the_engine_never_runs_is_reported() {
    item("S3", 50);
}

/// pytest does not collect a class with an `__init__`, or one named otherwise,
/// and its tests were counted.
// @req(CP-74)
#[test]
fn a_python_test_pytest_never_collects_is_reported() {
    item("S4", 20);
}

/// `from numpy.testing import assert_allclose` and its like were unknown
/// under any name but the literal one.
// @req(CP-74)
#[test]
fn an_assertion_is_known_by_what_the_python_file_imports() {
    item("S5", 18);
}

/// A flag that a `try` sets told nothing of the calls in it, so the test was
/// said to check nothing about the code.
// @req(CP-74)
#[test]
fn a_variable_that_tells_whether_a_call_threw_comes_from_it() {
    item("S6", 30);
}

/// Assertion libraries under an alias, a namespace or a default import were
/// not known.
// @req(CP-74)
#[test]
fn the_assertion_libraries_of_javascript_count_under_any_name() {
    item("S7_js", 40);
}

/// The same in Python, with the checks of mocks, pytester and closures that a
/// fixture returns.
// @req(CP-74)
#[test]
fn the_other_checks_of_python_count() {
    item("S7_python", 20);
}

/// And on the JVM: Selenide, ApprovalTests, WireMock, Kluent, Kotest.
// @req(CP-74)
#[test]
fn the_other_checks_of_the_jvm_count() {
    item("S7_jvm", 15);
}

/// `pytest.raises(E)` as a statement, `assertTrue(price(), 100)`,
/// `m.called_with(3)`, `assertThat(x);`: calls that look like checks.
// @req(CP-74)
#[test]
fn a_call_that_only_looks_like_a_check_is_none() {
    item("S9", 70);
}

/// A stub that logs first, and the one Eclipse writes, passed as code.
// @req(CP-74)
#[test]
fn a_stub_that_logs_or_was_generated_is_a_stub() {
    item("S9_stubs", 10);
}

/// A route under `app/api/tests` and a module called `lab_test.py` were taken
/// for test code, which hides what is wrong in them.
// @req(CP-74)
#[test]
fn production_code_that_is_named_like_a_test_is_judged() {
    item("test_files", 18);
}

/// An `async` method made a function of the same name a coroutine.
// @req(CP-74)
#[test]
fn a_method_does_not_make_its_namesake_a_coroutine() {
    item("coroutines", 6);
}

/// A helper that throws an `AssertionError` when its fixture cannot be read, or
/// in a `default:`, counted as a check, and so did `list.add` when a stub of
/// the package has an `add` that throws.
// @req(CP-74)
#[test]
fn a_throw_is_a_check_only_when_what_was_given_decides_it() {
    item("review_throws", 60);
}

/// A chain assigned to a variable declared before was taken for waited for, as
/// was every pipeline in a file whose comments name an error hook.
// @req(CP-74)
#[test]
fn a_promise_given_to_a_variable_or_told_of_in_a_comment_is_lost_as_well() {
    item("review_lost", 30);
}

/// `orderApprovals.verify(…)` counted as ApprovalTests', and `raises` as
/// pytest's after it was given another value.
// @req(CP-74)
#[test]
fn a_library_is_known_by_its_import_and_not_by_a_name_like_its_own() {
    item("review_names", 25);
}

/// Angular's `waitForAsync` and `fakeAsync` and an AngularJS `$digest()` wait
/// for the promises of a test; such tests were refused.
// @req(CP-74)
#[test]
fn what_an_angular_zone_or_a_digest_waits_for_is_waited_for() {
    item("review_zones", 15);
}

/// `assert r.ok, (r.status_code, r.text)` was refused, and so was the second
/// operand of a project's own `assert(actual, expected)`.
// @req(CP-74)
#[test]
fn a_message_that_is_worked_out_is_a_message() {
    item("review_messages", 25);
}

/// An abstract or extended inner class was said never to run.
// @req(CP-74)
#[test]
fn the_tests_of_an_inner_base_class_run_in_what_extends_it() {
    item("review_inner", 8);
}

/// `called_once` of requests-mock is a property that says what it says.
// @req(CP-74)
#[test]
fn called_once_is_refused_on_a_mock_only() {
    item("review_mocks", 14);
}

/// A `subscribe` of the project's own class, which calls back at once, was
/// refused.
// @req(CP-74)
#[test]
fn a_subscribe_of_an_unknown_type_may_call_back_at_once() {
    item("review_subscribe", 7);
}

/// A base class imported under another name was said never to run, and one
/// whose `__init__` keeps pytest from collecting a class passed.
// @req(CP-74)
#[test]
fn a_pytest_base_class_is_followed_through_its_import() {
    item("review_classes", 15);
}

/// Such a test does not count for the requirement it is mapped to, whatever
/// the runner says of it; the one that waits, or that runs, does.
// @req(CP-74)
#[test]
fn a_requirement_with_only_such_a_test_does_not_pass() {
    let js = |body: &str| {
        format!(
            "const request = require(\"supertest\");\nconst app = require(\"../src/app\");\n// @req(PAY-1)\ntest(\"pays\", async () => {{\n  {body}\n}});\n"
        )
    };
    let java = |head: &str| {
        format!(
            "package shop;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nimport org.junit.jupiter.api.Test;\nclass PricesTest {{\n  // @req(PAY-1)\n  @Test\n  {head} void pays() {{\n    assertEquals(100, new Prices().price());\n  }}\n}}\n"
        )
    };
    let app = (
        "src/app.js",
        "module.exports = (req, res) => { res.statusCode = 200; res.end(); };\n",
    );
    let prices = (
        "src/main/java/shop/Prices.java",
        "package shop;\npublic class Prices { public int price() { return 100; } }\n",
    );
    for (name, (src, code), test, text, ok) in [
        (
            "not awaited",
            app,
            "test/app.test.js",
            js("request(app).get(\"/pay\").expect(200);"),
            false,
        ),
        (
            "awaited",
            app,
            "test/app.test.js",
            js("await request(app).get(\"/pay\").expect(200);"),
            true,
        ),
        (
            "private",
            prices,
            "src/test/java/shop/PricesTest.java",
            java("private"),
            false,
        ),
        (
            "package-private",
            prices,
            "src/test/java/shop/PricesTest.java",
            java(""),
            true,
        ),
    ] {
        let r = Repo::new();
        r.write(src, code);
        r.write(test, &text);
        r.write(
            "codeproof.toml",
            &format!("[project]\nname = \"x\"\n\n[[requirements]]\nid = \"PAY-1\"\ntitle = \"pays\"\nfiles = [\"{src}\"]\ntests = []\nmin_assertions = 1\n"),
        );
        let (exit, report) = r.json(&["verify", ".", "--format", "json"]);
        // No runner here: the good test is one that has yet to be run.
        let want = if ok { (3, "not_tested") } else { (1, "failed") };
        let status = report["requirements"][0]["status"].as_str().unwrap();
        assert_eq!((exit, status), want, "{name}: {report:#}");
    }
}

/// A module with a thousand parametrize tables, and as many of what the new
/// rules read, take time in proportion.
// @req(CP-74)
#[test]
fn the_new_rules_are_linear_in_the_size_of_a_file() {
    let time = |name: &str, text: String| {
        let repo = Repo::new();
        repo.write(name, &text);
        let start = Instant::now();
        repo.json(&["scan", ".", "--format", "json", "--no-cache"]);
        start.elapsed()
    };
    let tables = |n: usize| {
        let body: String = (0..n)
            .map(|i| format!("T{i} = [1, 2]\n\n\n@pytest.mark.parametrize(\"x\", T{i})\ndef test_{i}(x):\n    assert f(x) == x\n\n\n"))
            .collect();
        format!("import pytest\nfrom shop import f\n\n{body}")
    };
    let chains = |n: usize| {
        let body: String = (0..n)
            .map(|i| {
                format!("  const r{i} = request(app).get(\"/{i}\").expect(200);\n  await r{i};\n")
            })
            .collect();
        format!("const request = require(\"supertest\");\ntest(\"a\", async () => {{\n{body}}});\n")
    };
    let one_chain = |n: usize| {
        let links = "\n    .then((v) => { expect(v).toBe(1); return v; })".repeat(n);
        format!("test(\"a\", () => {{\n  load(){links};\n}});\n")
    };
    let futures = |n: usize| {
        let body: String = (0..n)
            .map(|i| format!("    var f{i} = load().thenAccept(v -> assertEquals({i}, v));\n    f{i}.join();\n"))
            .collect();
        format!(
            "import org.junit.jupiter.api.Test;\nclass ATest {{ @Test void a() {{\n{body}}} }}\n"
        )
    };
    let nested = |n: usize| {
        let (open, close) = ("load().thenAccept(v -> ".repeat(n), ")".repeat(n));
        format!(
            "import java.util.concurrent.CompletableFuture;\nimport org.junit.jupiter.api.Test;\nclass BTest {{ @Test void a() {{ {open}assertEquals(1, v){close}; }} }}\n"
        )
    };
    let flags = |n: usize| {
        let body: String = (0..n)
            .map(|i| format!("  let t{i} = false;\n  try {{ f({i}); }} catch {{ t{i} = true; }}\n  expect(t{i}).toBe(true);\n"))
            .collect();
        format!("import {{ f }} from \"../src/f\";\ntest(\"a\", () => {{\n{body}}});\n")
    };
    type Text<'a> = &'a dyn Fn(usize) -> String;
    let all: [(&str, Text<'_>, usize); 6] = [
        ("tests/test_a.py", &tables, 400),
        ("a.test.js", &chains, 500),
        ("b.test.js", &one_chain, 300),
        ("ATest.java", &futures, 500),
        ("BTest.java", &nested, 400),
        ("c.test.js", &flags, 400),
    ];
    for (file, text, n) in all {
        // Four times the size: 4 when linear, 16 when quadratic. The best of
        // several rounds, since one alone also measures what else runs.
        let within = |small: Duration, large: Duration| large < small * 9 + Duration::from_secs(1);
        let (mut small, mut large) = (Duration::MAX, Duration::MAX);
        for _ in 0..4 {
            small = small.min(time(file, text(n)));
            large = large.min(time(file, text(4 * n)));
            if within(small, large) {
                break;
            }
        }
        assert!(within(small, large), "{file}: {small:?}, then {large:?}");
    }
}

/// A chain of thousands of links was read again from each of them.
// @req(CP-74)
#[test]
fn a_long_chain_is_read_once() {
    let time = |name: &str, text: String| {
        let repo = Repo::new();
        repo.write(name, &text);
        let start = Instant::now();
        repo.json(&["scan", ".", "--format", "json", "--no-cache"]);
        start.elapsed()
    };
    let supertest = |n: usize| {
        let links = "\n    .expect(200)".repeat(n);
        format!(
            "const request = require(\"supertest\");\ntest(\"a\", async () => {{\n  await request(app).get(\"/\"){links};\n}});\n"
        )
    };
    let settings = |n: usize| {
        let links = "\n    .set(\"a\", \"b\")".repeat(n);
        format!(
            "const request = require(\"supertest\");\ntest(\"a\", () => {{\n  request(app).get(\"/\"){links}.expect(200);\n}});\n"
        )
    };
    let promises = |n: usize| {
        let links = "\n    .then((v) => v + 1)".repeat(n);
        format!(
            "test(\"a\", () => {{\n  load(){links}.then((v) => {{ expect(v).toBe(1); }});\n}});\n"
        )
    };
    let java = |start: &str, link: &str, end: &str, n: usize| {
        let links = link.repeat(n);
        format!(
            "import java.util.concurrent.CompletableFuture;\nimport reactor.core.publisher.Mono;\nimport org.junit.jupiter.api.Test;\nclass ATest {{ @Test void a() {{\n    {start}{links}{end};\n}} }}\n"
        )
    };
    let mono = |n: usize| {
        java(
            "Mono.just(1)",
            "\n      .map(v -> v + 1)",
            ".doOnNext(v -> assertEquals(1, v))",
            n,
        )
    };
    let future = |n: usize| {
        java(
            "load()",
            "\n      .thenApply(v -> v + 1)",
            ".thenAccept(v -> assertEquals(1, v))",
            n,
        )
    };
    let guards = |n: usize| {
        let cases = "if (KIND) { throw new AssertionError(); } else ".repeat(n);
        format!(
            "import org.junit.jupiter.api.Test;\nclass BTest {{ static void paid(int got) {{\n    {cases} {{ }}\n}}\n@Test void a() {{ paid(1); }} }}\n"
        )
    };
    let classes = |n: usize| {
        let body: String = (0..n)
            .map(|i| {
                format!(
                    "class Test{}(Test{i}):\n    def test_a(self):\n        assert f()\n\n\n",
                    i + 1
                )
            })
            .collect();
        format!(
            "from shop import f\n\n\nclass Test0:\n    def __init__(self):\n        pass\n\n\n{body}"
        )
    };
    type Text<'a> = &'a dyn Fn(usize) -> String;
    let all: [(&str, Text<'_>, usize); 7] = [
        ("a.test.js", &supertest, 1000),
        ("b.test.js", &settings, 1000),
        ("c.test.js", &promises, 1000),
        ("ATest.java", &mono, 700),
        ("CTest.java", &future, 700),
        ("BTest.java", &guards, 300),
        ("tests/test_a.py", &classes, 200),
    ];
    for (file, text, n) in all {
        // Four times the size: 4 when linear, 16 when quadratic. The best of
        // several rounds, since one alone also measures what else runs.
        let within = |small: Duration, large: Duration| large < small * 9 + Duration::from_secs(1);
        let (mut small, mut large) = (Duration::MAX, Duration::MAX);
        for _ in 0..4 {
            small = small.min(time(file, text(n)));
            large = large.min(time(file, text(4 * n)));
            if within(small, large) {
                break;
            }
        }
        assert!(within(small, large), "{file}: {small:?}, then {large:?}");
        eprintln!("{file}: {small:?}, then {large:?}");
    }
}
