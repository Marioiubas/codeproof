//! 1.0.0-rc.9: a stand-in that a test puts in the place of its own subject,
//! and what the static part of the 1.0.0-rc.8 audit found besides (CP-76).
//!
//! The cases are in `fixtures/static/rc9_cases.json`, by subject: small
//! repositories, each scanned on its own, with every finding expected as
//! `kind:symbol`. A test whose name begins with `bad` is a defect; the others
//! beside it are controls, and stay silent.

use serde_json::Value;
use std::fmt::Write as _;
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

    fn scan(&self) -> Value {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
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
    let text = include_str!("../fixtures/static/rc9_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases = all[subject].as_object().unwrap();
    assert!(cases.len() >= at_least, "{subject}: {} cases", cases.len());
    let mut wrong = Vec::new();
    for (name, case) in cases {
        let repo = Repo::new();
        for (path, text) in case["files"].as_object().unwrap() {
            repo.write(path, text.as_str().unwrap());
        }
        let report = repo.scan();
        let mut expected: Vec<&str> = case["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        expected.sort_unstable();
        let (tests, got) = (report["test_cases_found"].as_u64(), found(&report));
        if tests != case["tests"].as_u64() || got != expected {
            wrong.push(format!(
                "{name}: got {got:?} in {tests:?} tests, expected {expected:?} in {}",
                case["tests"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{subject}:\n{}", wrong.join("\n"));
}

// `patch.object(auth, "verify", return_value=…)` and an assertion of what
// `auth.verify` gives back were taken for a test of `verify`, and so were a
// patch on several lines, `vi.spyOn(…).mockReturnValue(…)` and the like. A
// patch of another object's member of that name was refused.
// @req(CP-76)
#[test]
fn what_a_test_puts_in_the_place_of_its_subject_is_no_evidence() {
    cases("a_test_that_replaces_its_own_subject", 6);
}

// How the code called a mock is evidence, however it is read:
// `m.call_args.args`, `r.save.mock.calls[0][0]`.
// @req(CP-76)
#[test]
fn how_the_code_called_a_mock_is_evidence() {
    cases("what_a_mock_was_called_with_says_something", 2);
}

// `patch("sys.stdout", new_callable=StringIO)`, what the code set on a mock or
// how it called one, a stand-in that is gone, and one that runs the original
// were taken for the test's own; an awaited call and `patch(f"{__name__}.f")`
// were not.
// @req(CP-76)
#[test]
fn only_what_is_certain_to_be_the_tests_own_is_reported() {
    cases("only_what_is_certain_to_be_the_tests_own", 2);
}

// `m.side_effect = real`, `helper(m)`, `till.reset()`, `del till.total` and
// `self.till = Till()` left the stand-in in place, for they name its variable
// or the object that holds it, not the member that was replaced: a test of the
// code was reported. With a value of the test's own it still is.
// @req(CP-76)
#[test]
fn what_is_done_to_a_stand_in_counts_by_any_of_its_names() {
    cases("what_is_done_to_a_stand_in_by_any_name", 2);
}

// A chain of more than 200 bytes was read as no receiver at all:
// `StepVerifier.create(…)….verify(…)` was refused as Mockito's bare `verify`.
// @req(CP-76)
#[test]
fn a_long_text_is_not_an_absent_one() {
    cases("a_long_text_is_not_an_absent_one", 5);
}

// `Promise.allSettled` rejects for nothing, and an executor's `map` raises
// only for who reads it: a check in there was credited all the same.
// @req(CP-76)
#[test]
fn a_failure_that_nobody_reads_is_lost() {
    cases("a_failure_that_nobody_reads", 2);
}

// The credit that is withdrawn there comes with what to do about it.
// @req(CP-76)
#[test]
fn a_lost_failure_is_reported_with_what_to_do() {
    let cases = [
        (
            "test/a.test.js",
            "test('t', async () => { await Promise.allSettled([expect(load()).resolves.toBe(1)]); });\n",
            Some("use `Promise.all`"),
        ),
        (
            "test/a.test.js",
            "test('t', () => { load().then(v => expect(v).toBe(1)); });\n",
            Some("neither awaited, returned nor passed on"),
        ),
        (
            "test/a.test.js",
            "test('t', async () => { await Promise.all([expect(load()).resolves.toBe(1)]); });\n",
            None,
        ),
        (
            "tests/test_a.py",
            "def test_t():\n    def check(i):\n        assert load(i) == i\n    executor = ThreadPoolExecutor()\n    executor.map(check, [1])\n",
            Some("`list(pool.map(…))`"),
        ),
        (
            "tests/test_a.py",
            "def test_t():\n    def check(i):\n        assert load(i) == i\n    executor = ThreadPoolExecutor()\n    list(executor.map(check, [1]))\n",
            None,
        ),
        // No pool, so no word of one.
        (
            "tests/test_a.py",
            "def test_t():\n    load(1)\n",
            Some("has no non-tautological assertions"),
        ),
    ];
    for (path, text, expected) in cases {
        let repo = Repo::new();
        repo.write(path, text);
        let report = repo.scan();
        let said: Vec<&str> = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["kind"] == "assertionless_test")
            .map(|f| f["message"].as_str().unwrap())
            .collect();
        match expected {
            Some(reason) => assert!(
                said.len() == 1 && said[0].contains(reason),
                "{text}{said:?}"
            ),
            None => assert!(said.is_empty(), "{text}{said:?}"),
        }
        assert!(
            said.iter()
                .all(|m| m.contains("pool") == text.contains("executor.map")),
            "{text}{said:?}"
        );
    }
}

// `pool.map(check, items)` was refused where `check` is a function of the
// module, and so were `runAsync(this::check).join()` and `WhenAll` over a
// `Select`, though a check that fails there fails the test. One whose result
// nobody reads stays lost.
// @req(CP-76)
#[test]
fn what_a_pool_runs_counts_where_its_result_is_read() {
    cases("what_a_pool_runs_counts_where_its_result_is_read", 4);
}

// `bus.subscribe(seen.append)` hands the list over as `lambda e:
// seen.append(e)` does, and was refused as an assertion of the test's own data.
// @req(CP-76)
#[test]
fn a_container_can_be_filled_through_its_method() {
    cases("a_container_that_is_handed_over", 5);
}

// `topics.forEach(this::assertPublished)` was refused, though the lambda that
// says the same was credited. The function counts by what its body checks.
// @req(CP-76)
#[test]
fn a_check_that_is_given_by_name_is_a_check() {
    cases("a_check_that_is_given_by_name", 5);
}

// Playwright gives a test its page objects as fixtures: they were unknown, and
// what a test does not await was credited.
// @req(CP-76)
#[test]
fn the_page_object_of_a_fixture_is_judged_by_its_methods() {
    cases("page_objects_of_a_fixture", 3);
}

// Page objects of a fixture that asks for another, of a `beforeEach` and
// through a barrel (`export * from "./cart"`) were not known.
// @req(CP-76)
#[test]
fn the_page_object_of_a_fixture_is_followed() {
    cases("the_page_object_of_a_fixture_is_followed", 1);
}

// `cy.shouldShowTotal("3")` was no assertion, though its command makes one.
// @req(CP-76)
#[test]
fn a_command_of_cypress_is_judged_by_its_body() {
    cases("commands_of_cypress", 1);
}

// `MockedStatic.verify` and JUnit's `ErrorCollector` were not known to fail a
// test.
// @req(CP-76)
#[test]
fn the_checks_of_a_mocked_static_and_an_error_collector_count() {
    cases("checks_of_an_object", 2);
}

// A helper that its package hands on by `from .real import *` was not found.
// Names that such an import leaves out stay unknown.
// @req(CP-76)
#[test]
fn a_star_import_hands_on_what_python_does() {
    cases("a_package_that_hands_on_with_a_star", 1);
}

// A function that is only a docstring gives back `None`, also where its
// annotation, its docstring or who calls it says that it should not, and
// `val fee get() = TODO()` throws; neither was reported. A sentence that says
// what it returns is enough, and a use counts where `None` would fail. One that
// nothing says that of is a hook that does nothing; one that leaves the work to
// a subclass or a driver, one of a class that says that others extend it, a
// `Stub.` in a null object, and a command group of click, are none either.
// @req(CP-76)
#[test]
fn a_body_that_only_says_what_it_does_is_a_placeholder() {
    cases("a_body_that_says_and_does_nothing", 2);
}

// A skip is one however long its reason is.
// @req(CP-76)
#[test]
fn a_long_reason_skips_as_well() {
    cases("a_long_reason_skips_as_well", 3);
}

// `const expect = () => ({ toBe() {} })` in a test file was taken for Jest's.
// @req(CP-76)
#[test]
fn the_projects_own_assert_is_judged_by_its_body() {
    cases("the_projects_own_assert", 1);
}

// A marker behind one row of a table silenced the whole test.
// @req(CP-76)
#[test]
fn a_marker_behind_a_row_is_about_that_row() {
    cases("a_marker_in_a_table", 1);
}

/// Scans what `make` writes for `n` and for `4n`, and checks that the larger
/// scan takes less than twelve times as long: a linear one takes about four
/// times, a quadratic one sixteen. Each counts by its best run of two, or of
/// up to four while that is over the limit: other work on the machine slows
/// some runs, and what is quadratic all of them.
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
    for round in 0..4 {
        for (best, (repo, size)) in best.iter_mut().zip(&repos) {
            let t = Instant::now();
            let report = repo.scan();
            *best = t.elapsed().min(*best);
            assert_eq!(report["test_cases_found"], *size, "{what}");
        }
        if round > 0 && within(&best) {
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

// Each of a thousand overloads that calls the others kept a list of all of
// them: 10,000 took more than 4 GB, in files of the code as well. The limit is
// one that 4,000 of them did not keep to; where a shell knows none, this checks
// that they are read at all.
// @req(CP-76)
#[test]
fn many_overloads_that_call_each_other_take_little_memory() {
    const MANY: usize = 4_000;
    let all = |line: &dyn Fn(usize) -> String| (0..MANY).map(line).collect::<String>();
    let java = |class: &str, test: &str| {
        let body =
            all(&|i| format!("  void check(A{i} a, int b) {{ check(a.x(), b); check(b); }}\n"));
        format!("package a;\nclass {class} {{\n{body}{test}}}\n")
    };
    let kotlin =
        all(&|i| format!("  fun check(a: A{i}, b: Int) {{ check(a.x(), b); check(b) }}\n"));
    let csharp =
        all(&|i| format!("  void Check(A{i} a, int b) {{ Check(a.X(), b); Check(b); }}\n"));
    let files = [
        (
            "src/test/java/a/BigTest.java",
            java(
                "BigTest",
                "  @org.junit.jupiter.api.Test void t() { check(1); }\n",
            ),
            1,
        ),
        ("src/main/java/a/Big.java", java("Big", ""), 0),
        (
            "src/test/kotlin/a/BigTest.kt",
            format!(
                "package a\nclass BigTest {{\n{kotlin}  @org.junit.jupiter.api.Test\n  fun t() {{ check(1) }}\n}}\n"
            ),
            1,
        ),
        (
            "tests/BigTests.cs",
            format!(
                "using Xunit;\npublic class BigTests {{\n{csharp}  [Fact]\n  public void T() {{ Check(1); }}\n}}\n"
            ),
            1,
        ),
    ];
    for (path, text, tests) in files {
        let repo = Repo::new();
        repo.write(path, &text);
        let o = Command::new("sh")
            .args([
                "-c",
                "ulimit -v 1000000 2>/dev/null; exec \"$0\" scan . --format json --no-cache --jobs 1",
                env!("CARGO_BIN_EXE_codeproof"),
            ])
            .current_dir(repo.0.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        let report: Value = serde_json::from_slice(&o.stdout)
            .unwrap_or_else(|e| panic!("{path}: {e}, {}\n{err}", o.status));
        assert_eq!(report["test_cases_found"], tests, "{path}");
        assert_eq!(report["unanalyzed"], serde_json::json!([]), "{path}");
    }
}

// The same with 500 of them, a number that generated code has: the check that
// one of them makes is still found.
// @req(CP-76)
#[test]
fn a_check_among_many_overloads_is_found() {
    let overloads = |check: &str| {
        let mut text = String::from(
            "package a;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nimport org.junit.jupiter.api.Test;\nclass BigTest {\n",
        );
        for i in 0..500 {
            let _ = writeln!(text, "  void check(A{i} a, int b) {{ check(a.x()); }}");
        }
        let _ = writeln!(text, "  void check(int b) {{ {check} }}");
        text.push_str("  @Test void t() { check(1); }\n}\n");
        let repo = Repo::new();
        repo.write("src/test/java/a/BigTest.java", &text);
        found(&repo.scan())
    };
    assert_eq!(overloads("assertEquals(1, b);"), [""; 0]);
    assert_eq!(
        overloads("System.out.println(b);"),
        ["assertionless_test:t"]
    );
}

// What the new rules read, they read once.
// @req(CP-76)
#[test]
fn stand_ins_pools_and_references_are_linear() {
    scales("python, patches", 400, |repo, n| {
        let mut text = String::from(
            "from unittest.mock import patch\nfrom shop import auth\n\n\ndef test_all():\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "    p{i} = patch.object(auth, \"f{i}\", return_value={i})\n    p{i}.start()\n    assert auth.f{i}() == {i}"
            );
        }
        for i in 1..n {
            let _ = writeln!(
                text,
                "\n\n@patch(\"shop.auth.f{i}\")\ndef test_{i}(m):\n    assert auth.g({i}) == {i}"
            );
        }
        repo.write("tests/test_auth.py", &text);
    });
    scales("js, spies", 400, |repo, n| {
        let mut text =
            String::from("import * as auth from '../src/auth.js';\ntest('all', () => {\n");
        for i in 0..n {
            let _ = writeln!(
                text,
                "  const s{i} = jest.spyOn(auth, 'f{i}').mockReturnValue({i});\n  expect(auth.f{i}()).toBe({i});\n  expect(s{i}.mock.calls[0]).toEqual([]);"
            );
        }
        text.push_str("});\n");
        for i in 1..n {
            let _ = writeln!(
                text,
                "test('t{i}', () => {{ jest.spyOn(auth, 'g').mockReturnValue(1); expect(auth.f{i}()).toBe({i}); }});"
            );
        }
        repo.write("test/auth.test.js", &text);
    });
    scales("js, a chain on a mock", 1000, |repo, n| {
        let mut text = String::from("import { load } from '../src/a.js';\n");
        for i in 1..n {
            let _ = writeln!(
                text,
                "test('t{i}', () => {{ expect(load({i})).toBe({i}); }});"
            );
        }
        let links = "\n    .then((v) => v + 1)".repeat(n);
        let _ = writeln!(
            text,
            "test('t', () => {{ const m = jest.fn().mockReturnValue(1); m(1); m(2){links}; expect(m.mock.calls[0][0]).toBe(1); }});"
        );
        repo.write("test/a.test.js", &text);
    });
    scales("python, pools", 400, |repo, n| {
        let mut text = String::from(
            "from concurrent.futures import ThreadPoolExecutor\nfrom shop import stock\n\n\ndef test_all():\n    def worker(i):\n        assert stock.reserve(i) == i\n    with ThreadPoolExecutor(4) as pool:\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "        r{i} = pool.map(worker, range({i}))\n        list(r{i})"
            );
        }
        for i in 1..n {
            let _ = writeln!(
                text,
                "\n\ndef test_{i}():\n    assert stock.reserve({i}) == {i}"
            );
        }
        repo.write("tests/test_stock.py", &text);
    });
    scales("python, a chain of the code", 1000, |repo, n| {
        let mut text = String::from("from unittest.mock import patch\nfrom shop import q\n");
        for i in 1..n {
            let _ = writeln!(text, "\n\ndef test_{i}():\n    assert q.f({i}) == {i}");
        }
        let links = ".set(1)".repeat(n);
        let _ = writeln!(
            text,
            "\n\n@patch(\"shop.q.run\")\ndef test_t(m):\n    q.start(){links}\n    assert m.called"
        );
        repo.write("tests/test_q.py", &text);
    });
    scales("python, names of one stand-in", 300, |repo, n| {
        let mut text = String::from(
            "import pytest\nfrom unittest.mock import Mock, patch\nfrom shop import auth\nfrom shop.auth import Till\n\n\ndef change(m):\n    m.side_effect = auth.real\n",
        );
        let mut one = String::from("\n\ndef test_all():\n    till = Till()\n");
        for i in 1..n {
            let _ = writeln!(
                text,
                "\n\n@pytest.fixture\ndef f{i}(f{}):\n    with patch.object(auth, \"g{i}\", return_value={i}) as m:\n        yield m\n\n\nclass Test{i}:\n    def setup_method(self):\n        self.t{i} = Till()\n        self.t{i}.total = Mock(return_value={i})\n\n    def test_{i}(self, f{i}):\n        change(f{i})\n        self.t{i}.reset()\n        assert auth.g{i}() == {i}\n        assert self.t{i}.total() == {i}",
                i - 1
            );
            let _ = writeln!(
                one,
                "    m{i} = Mock(return_value={i})\n    till.f{i} = m{i}\n    with patch.object(auth, \"h{i}\", m{i}) as w{i}:\n        change(w{i})\n        assert auth.h{i}() == {i}\n    assert till.f{i}() == {i}"
            );
        }
        repo.write("tests/test_auth.py", &(text + &one));
    });
    scales("js, names of one stand-in", 300, |repo, n| {
        let mut text = String::from(
            "import * as auth from '../src/auth.js';\nimport { Till } from '../src/auth.js';\nconst change = (m) => { m.mockImplementation(auth.real); };\n",
        );
        let mut one = String::from("test('all', () => {\n  const till = new Till();\n");
        for i in 1..n {
            let _ = writeln!(
                text,
                "describe('d{i}', () => {{\n  let t; let s;\n  beforeEach(() => {{ t = new Till({i}); t.total = jest.fn(() => {i}); s = jest.spyOn(auth, 'g{i}').mockReturnValue({i}); }});\n  it('t{i}', () => {{ change(s); t.reset(); expect(auth.g{i}()).toBe({i}); expect(t.total()).toBe({i}); }});\n}});"
            );
            let _ = writeln!(
                one,
                "  const m{i} = jest.fn(() => {i});\n  till.f{i} = m{i};\n  change(m{i});\n  delete till.f{i};\n  expect(till.f{i}()).toBe({i});"
            );
        }
        repo.write("test/auth.test.js", &(text + &one + "});\n"));
    });
    scales("python, results that are used", 500, |repo, n| {
        let mut code = String::new();
        let mut uses = String::from("from . import a\n\n\ndef all_of():\n");
        for i in 1..n {
            let _ = writeln!(code, "def f{i}(x):\n    \"\"\"Look at the row.\"\"\"\n");
            let _ = writeln!(uses, "    v{i} = a.f{i}({i})\n    print(v{i}, v{i}.id)");
        }
        repo.write("shop/a.py", &code);
        repo.write("shop/b.py", &uses);
        let mut tests = String::from("from shop import b\n");
        for i in 0..n {
            let _ = writeln!(tests, "\n\ndef test_{i}():\n    assert b.g({i}) == {i}");
        }
        repo.write("tests/test_b.py", &tests);
    });
    scales("python, fakes that are handed over", 300, |repo, n| {
        let mut text = String::from(
            "from unittest.mock import Mock\nfrom shop import auth\nfrom shop.auth import Limiter\n",
        );
        let mut one = String::from("\n\ndef test_all():\n");
        for i in 1..n {
            let _ = writeln!(
                text,
                "\n\nclass Fake{i}(Limiter):\n    def allow(self, k):\n        return {i}\n\n\ndef test_{i}():\n    assert Fake{i}().size() == 1"
            );
            let _ = writeln!(
                one,
                "    b{i} = Mock()\n    b{i}.load.return_value = {i}\n    auth.fill(b{i})\n    assert b{i}.load() == {i}"
            );
        }
        repo.write("tests/test_auth.py", &(text + &one));
    });
    scales("python, functions that are a docstring", 600, |repo, n| {
        let mut code = String::new();
        let mut uses = String::from("from shop import hooks\n\n\ndef run(order):\n");
        for i in 0..n {
            let _ = writeln!(code, "def on_{i}(order):\n    \"\"\"Tell {i}.\"\"\"\n\n");
            let _ = writeln!(uses, "    r{i} = hooks.on_{i}(order)\n    log(r{i})");
        }
        repo.write("shop/hooks.py", &code);
        repo.write("shop/run.py", &uses);
        let test = |i| format!("def test_{i}():\n    assert run({i}) == {i}\n\n\n");
        repo.write("tests/test_run.py", &(0..n).map(test).collect::<String>());
    });
    scales("csharp, tasks", 300, |repo, n| {
        let mut text = String::from(
            "using Xunit;\npublic class StockTests {\n  void Check(int i) { Assert.Equal(i, Stock.Reserve(i)); }\n  [Fact] public async Task All() {\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "    var t{i} = rows.Select(Check);\n    var u{i} = t{i};\n    await Task.WhenAll(u{i});"
            );
        }
        text.push_str("  }\n");
        for i in 1..n {
            let _ = writeln!(text, "  [Fact] public void T{i}() {{ Check({i}); }}");
        }
        text.push_str("}\n");
        repo.write("tests/StockTests.cs", &text);
    });
    scales("java, references", 400, |repo, n| {
        let mut text = String::from(
            "package a;\nimport static org.junit.jupiter.api.Assertions.assertTrue;\nimport org.junit.jupiter.api.Test;\nclass BigTest {\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "  void check{i}(String t) {{ assertTrue(new Bus().publish(t)); }}\n  @Test void t{i}() {{ topics.forEach(this::check{i}); }}"
            );
        }
        text.push_str("}\n");
        repo.write("src/test/java/a/BigTest.java", &text);
    });
    scales("playwright, fixtures", 200, |repo, n| {
        let mut text = String::from(
            "import { test as base, expect } from '@playwright/test';\nclass P { constructor(page) { this.page = page; } async sees() { await expect(this.page).toHaveURL('/'); } }\nconst test = base.extend({\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "  p{i}: async ({{ page }}, use) => {{ await use(new P(page)); }},"
            );
        }
        text.push_str("});\n");
        for i in 0..n {
            let _ = writeln!(
                text,
                "test('t{i}', async ({{ p{i} }}) => {{ await p{i}.sees(); }});"
            );
        }
        repo.write("e2e/big.spec.ts", &text);
    });
}
