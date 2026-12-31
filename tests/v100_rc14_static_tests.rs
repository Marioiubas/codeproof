//! 1.0.0-rc.14: what the static part of the 1.0.0-rc.13 audit found (CP-80).
//!
//! Each test holds a table: the text of a test, and what the report says of
//! it. The valid ones are in the same table, for each rule those that it comes
//! closest to. The audit ran the forms it reports with pytest 9 and `node
//! --test`: they pass with a wrong result. The others, and those of Java and
//! Kotlin, are judged by what the languages say.

use Want::{Doubted, Is, Quiet, Stored, Unread};
use serde_json::Value;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Duration, Instant};

/// What the report says of a test.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Neither a finding nor a note.
    Quiet,
    /// No finding; its requirement says that something may replace it.
    Doubted,
    /// No finding; its requirement says that a failure goes to a function that
    /// was not read.
    Unread,
    /// No finding; its requirement says that the test only stores its failure.
    Stored,
    /// This finding, and none of another kind but [`BESIDES`].
    Is(&'static str),
}

/// What is found of a test besides, where nothing of it counts.
const BESIDES: &[&str] = &[
    "assertionless_test",
    "disconnected_assertion",
    "ignored_production_return",
];
const EMPTY: Want = Is("assertionless_test");
const ALWAYS: Want = Is("tautological_assertion");
/// Something is said of it, but not that it checks nothing.
const HIDDEN: Want = Is("critical_behavior_hidden_behind_mocks");

type Files<'a> = &'a [(&'a str, &'a str)];
type Case<'a> = (&'a str, Want, &'a str);

const PYTHON: Files<'_> = &[
    ("shop/__init__.py", ""),
    ("shop/calc.py", "def refund(a, b):\n    return a - b\n"),
];
const NODE: Files<'_> = &[("src/price.js", "exports.price = async (n) => n * 2;\n")];
const NODE_HEAD: &str = r"const test = require('node:test');
const assert = require('node:assert');
const { price } = require('../src/price');
";
const JAVA: Files<'_> = &[(
    "src/main/java/shop/PriceService.java",
    "package shop;\npublic class PriceService {\n  public int price(int n) { return n * 2; }\n}\n",
)];
const JAVA_HEAD: &str = r"package shop;
import static org.junit.jupiter.api.Assertions.*;
import java.util.*;
import java.util.concurrent.*;
import org.junit.jupiter.api.*;

class CASETest {
  static final Logger log = LoggerFactory.getLogger(CASETest.class);
  @Test void x() throws Throwable {
    ";

struct Repo(tempfile::TempDir);

impl Repo {
    fn new(files: Files<'_>) -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        for (path, text) in files {
            repo.write(path, text);
        }
        repo
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Value {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(args)
            .args(["--format", "json"])
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let (out, err) = (
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr),
        );
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}\n{err}"))
    }

    /// The report on a requirement for each file of `paths`.
    fn verify(&self, paths: &[String]) -> Value {
        let mut config = String::from("[project]\nname = \"t\"\n");
        if self.0.path().join("pom.xml").exists() {
            config.push_str("test_command = \"mvn -q test\"\n");
        }
        for path in paths {
            let _ = writeln!(
                config,
                "[[requirements]]\nid = \"{path}\"\ntitle = \"t\"\ntests = [\"{path}\"]"
            );
        }
        self.write("codeproof.toml", &config);
        self.run(&["verify", ".", "--skip-tests", "--no-artifact", "--no-cache"])
    }
}

/// The findings of a report, by their file.
fn found<'r>(report: &'r Value, file: &str) -> Vec<&'r str> {
    let all = report["findings"].as_array().unwrap().iter();
    let mut all: Vec<&str> = all
        .filter(|f| f["file"] == file)
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Puts each case in a file of its own beside `files`, `CASE` in it being its
/// name, and holds the report to what the table says of it. `path` has the
/// name of the case for `{}`.
fn judge(files: Files<'_>, path: &str, head: &str, cases: &[Case<'_>]) {
    let repo = Repo::new(files);
    let at = |name: &str| path.replace("{}", name);
    for (name, _, text) in cases {
        repo.write(&at(name), &format!("{head}{text}").replace("CASE", name));
    }
    let paths: Vec<String> = cases.iter().map(|(name, ..)| at(name)).collect();
    let report = repo.verify(&paths);
    let mut wrong = Vec::new();
    for (name, want, _) in cases {
        let path = at(name);
        let mut all = report["requirements"].as_array().unwrap().iter();
        let of = all.find(|r| r["id"] == path.as_str()).unwrap();
        let said = of["limitations"].as_array().unwrap().iter();
        let says = |what: &str| said.clone().any(|l| l.as_str().unwrap().contains(what));
        let notes: Vec<Want> = [
            ("may give its name another meaning", Doubted),
            ("hands a failure to a function that was not read", Unread),
            ("only stores that it failed", Stored),
        ]
        .into_iter()
        .filter_map(|(text, want)| says(text).then_some(want))
        .collect();
        let got = found(&report, &path);
        let only = |kind: &str| {
            got.contains(&kind) && got.iter().all(|k| *k == kind || BESIDES.contains(k))
        };
        let is = match want {
            Quiet => got.is_empty() && notes.is_empty(),
            Is(kind) => only(kind),
            Stored if got.contains(&"assertionless_test") => false,
            Stored if name.contains("unknown") && !says("which is not seen to fail by it") => false,
            noted => got.iter().all(|k| BESIDES.contains(k)) && notes == [*noted],
        };
        if !is || of["matched_tests"].as_array().unwrap().is_empty() {
            wrong.push(format!("{name}: {want:?}, but {got:?}, notes: {notes:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The cases of `table` behind what makes `failures`, a line each.
fn after<'a>(
    store: &str,
    table: &[(&'a str, Want, &str)],
    wrap: &dyn Fn(&str) -> String,
) -> Vec<(&'a str, Want, String)> {
    let all = table.iter();
    all.map(|(name, want, rest)| (*name, *want, wrap(&format!("{store}{rest}"))))
        .collect()
}

fn borrowed<'a>(all: &'a [(&'a str, Want, String)]) -> Vec<Case<'a>> {
    all.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect()
}

/// `text` as the body of a Python test.
fn python_test(text: &str) -> String {
    let body: String = text.lines().map(|l| format!("    {l}\n")).collect();
    format!("def test_x():\n{body}")
}

// A failure that was caught and kept had full credit where the test read it again
// for anything but a bare `print`: `if failures: print(failures)`, a loop, a status
// text, `return failures`. In rc.13 a counter had it too, which rc.12 refused. It
// counts only where a failure of the test follows from what was kept; where that
// cannot be told, the test is `traced` at most. The controls fail the test by it.
// @req(CP-80)
#[test]
fn a_kept_failure_counts_only_if_the_test_can_fail_by_it() {
    let head = "import json, logging, sys, warnings, pytest\nfrom shop.calc import refund\nlogger = logging.getLogger(__name__)\n
def report(fs):\n    if fs:\n        raise AssertionError(fs)\n
def show(fs):\n    if fs:\n        print(fs)\n
def leave(fs):\n    if fs:\n        sys.exit(1)\n
def boom(e):\n    raise e\n
def wrap(e):\n    raise Exception(e)\n
def quiet(fs):\n    try:\n        raise AssertionError(fs)\n    except AssertionError:\n        print(fs)\n\n";
    let list = "failures = []\nfor a, b, want in [(5, 3, 2), (4, 4, 0)]:\n    try:\n        assert refund(a, b) == want\n    except AssertionError as e:\n        failures.append(f'{a}: {e}')\n";
    let lists: &[(&str, Want, &str)] = &[
        ("if_print", EMPTY, "if failures:\n    print(failures)"),
        (
            "if_len",
            EMPTY,
            "if len(failures) > 0:\n    print('FAILED', len(failures))",
        ),
        ("for_print", EMPTY, "for f in failures:\n    print(f)"),
        (
            "if_for",
            EMPTY,
            "if failures:\n    print('failed:')\n    for f in failures:\n        print('-', f)",
        ),
        (
            "if_else",
            EMPTY,
            "if failures:\n    print('some failed')\nelse:\n    print('all passed')",
        ),
        ("if_not", EMPTY, "if not failures:\n    print('all passed')"),
        (
            "if_log",
            EMPTY,
            "if failures:\n    logger.error('failed: %s', failures)",
        ),
        (
            "if_warn",
            EMPTY,
            "if failures:\n    warnings.warn(str(failures))",
        ),
        ("if_pass", EMPTY, "if failures:\n    pass"),
        ("print_len", EMPTY, "print(len(failures))"),
        (
            "status",
            EMPTY,
            "status = 'FAIL' if failures else 'PASS'\nprint(status)",
        ),
        ("ternary", EMPTY, "print('FAIL' if failures else 'PASS')"),
        ("number", EMPTY, "n = len(failures)\nprint(f'{n} failures')"),
        (
            "again",
            EMPTY,
            "failures = sorted(failures)\nprint(failures)",
        ),
        (
            "twice_derived",
            EMPTY,
            "bad = list(failures)\ntext = ', '.join(bad)\nif text:\n    print(text)",
        ),
        ("returned", EMPTY, "return failures"),
        ("returned_not", EMPTY, "return not failures"),
        (
            "other_assert",
            ALWAYS,
            "if failures:\n    assert True, failures",
        ),
        (
            "message_only",
            ALWAYS,
            "for f in failures:\n    assert 1 == 1, f",
        ),
        ("own_shows", EMPTY, "show(failures)"),
        ("unknown", Stored, "logbook.enter(failures)"),
        ("asserted", Quiet, "assert not failures"),
        ("asserted_text", Quiet, "assert not failures, failures"),
        ("asserted_eq", Quiet, "assert failures == []"),
        (
            "tolerated",
            Quiet,
            "if len(failures) > 1:\n    print(failures)\nassert len(failures) <= 1",
        ),
        (
            "if_fail",
            Quiet,
            "if failures:\n    print(failures)\n    pytest.fail('x')",
        ),
        (
            "if_raise",
            Quiet,
            "if failures:\n    raise AssertionError(failures)",
        ),
        (
            "if_exit",
            Quiet,
            "if failures:\n    print(failures)\n    sys.exit(1)",
        ),
        (
            "for_raise",
            Quiet,
            "for f in failures:\n    raise AssertionError(f)",
        ),
        (
            "elif_",
            Quiet,
            "if len(failures) > 1:\n    pytest.fail('many')\nelif failures:\n    pytest.fail('one')",
        ),
        (
            "return_first",
            Quiet,
            "if not failures:\n    return\npytest.fail('x')",
        ),
        ("number_asserted", Quiet, "n = len(failures)\nassert n == 0"),
        (
            "status_asserted",
            Quiet,
            "status = 'FAIL' if failures else 'PASS'\nprint(status)\nassert status == 'PASS'",
        ),
        (
            "text_raised",
            Quiet,
            "msg = '; '.join(failures)\nif msg:\n    raise AssertionError(msg)",
        ),
        ("own_raises", Quiet, "report(failures)"),
        ("own_leaves", Quiet, "leave(failures)"),
        (
            "own_raises_each",
            Quiet,
            "for f in failures:\n    boom(AssertionError(f))",
        ),
        ("own_wraps", Quiet, "for f in failures:\n    wrap(f)"),
        ("own_drops", Stored, "quiet(failures)"),
        (
            "local_raises",
            Quiet,
            "def tell(fs):\n    if fs:\n        raise ValueError(fs)\ntell(failures)",
        ),
        (
            "local_drops",
            Stored,
            "def hush(fs):\n    try:\n        raise AssertionError(fs)\n    except AssertionError:\n        print(fs)\nhush(failures)",
        ),
        // Given by its name to what runs it.
        (
            "map_fail",
            Quiet,
            "list(map(pytest.fail, map(str, failures)))",
        ),
        ("map_own", Quiet, "list(map(boom, failures))"),
        ("map_unknown", Stored, "list(map(logbook.enter, failures))"),
        ("map_print", EMPTY, "list(map(print, failures))"),
        (
            "beside",
            Quiet,
            "if failures:\n    print(failures)\nassert refund(9, 1) == 8",
        ),
    ];
    let mut all = after(list, lists, &python_test);
    let count = "passed = failed = 0\nfor a, b, want in [(5, 3, 2), (4, 4, 0)]:\n    try:\n        assert refund(a, b) == want\n        passed += 1\n    except AssertionError:\n        failed += 1\n";
    let counts: &[(&str, Want, &str)] = &[
        (
            "count_if",
            EMPTY,
            "if failed:\n    print(f'{failed} failed')",
        ),
        (
            "count_print",
            EMPTY,
            "print(f'{passed} passed, {failed} failed')",
        ),
        (
            "count_sum",
            EMPTY,
            "n = passed + failed\nprint(passed, '/', n)",
        ),
        ("count_asserted", Quiet, "assert failed == 0"),
        ("count_passed", Quiet, "assert passed == 2"),
    ];
    all.extend(after(count, counts, &python_test));
    let error = "error, ok = None, True\ntry:\n    assert refund(5, 3) == 2\nexcept AssertionError as e:\n    error, ok = e, False\n";
    let error = error.replace("error, ok = e, False", "error = e\n    ok = False");
    let errors: &[(&str, Want, &str)] = &[
        (
            "error_if",
            EMPTY,
            "if error is not None:\n    print('error', error)",
        ),
        (
            "flag_if",
            EMPTY,
            "if ok:\n    print('ok')\nelse:\n    print('bad')",
        ),
        ("flag_returned", EMPTY, "return ok"),
        (
            "error_raised",
            Quiet,
            "if error is not None:\n    raise error",
        ),
        ("flag_asserted", Quiet, "assert ok"),
    ];
    all.extend(after(&error, errors, &python_test));
    let results = "results = []\ntry:\n    assert refund(5, 3) == 2\n    results.append(('a', True))\nexcept AssertionError:\n    results.append(('a', False))\n";
    let results = after(
        results,
        &[
            (
                "results_loop",
                EMPTY,
                "for name, ok in results:\n    print(name, 'PASS' if ok else 'FAIL')",
            ),
            ("results_all", EMPTY, "return all(ok for _, ok in results)"),
            (
                "results_asserted",
                Quiet,
                "for name, ok in results:\n    assert ok, name",
            ),
        ],
        &python_test,
    );
    all.extend(results);
    let caught = "try:\n    assert refund(5, 3) == 2\nexcept AssertionError as e:\n    ";
    let part = format!("bad = {{}}\n{caught}bad['k'] = e\n");
    let parts: &[(&str, Want, &str)] = &[
        ("part_print", EMPTY, "print(bad)"),
        ("part_asserted", Quiet, "assert not bad"),
    ];
    all.extend(after(&part, parts, &python_test));
    let several = format!("bad = []\n{caught}bad.extend([e])\n");
    let parts: &[(&str, Want, &str)] = &[
        ("several_print", EMPTY, "print(bad)"),
        ("several_asserted", Quiet, "assert not bad"),
    ];
    all.extend(after(&several, parts, &python_test));
    all.push(("retry", Quiet, python_test("last = None\nfor _ in range(3):\n    try:\n        assert refund(5, 3) == 2\n        break\n    except AssertionError as e:\n        last = e\nelse:\n    raise last")));
    judge(PYTHON, "tests/test_{}.py", head, &borrowed(&all));
}

// The same of a helper that gives its failures back: that it was called was enough.
// What the test does with them decides.
// @req(CP-80)
#[test]
fn what_a_helper_gives_back_counts_only_if_the_test_can_fail_by_it() {
    let head = "import pytest\nfrom shop.calc import refund\n
def collect():\n    bad = []\n    for a, b, want in [(5, 3, 2), (4, 4, 0)]:\n        try:\n            assert refund(a, b) == want\n        except AssertionError as e:\n            bad.append(e)\n    return bad\n\n";
    let table: &[(&str, Want, &str)] = &[
        ("printed", EMPTY, "print(collect())"),
        (
            "if_printed",
            EMPTY,
            "bad = collect()\nif bad:\n    print(bad)",
        ),
        ("dropped", EMPTY, "collect()"),
        ("handed", Stored, "logbook.enter(collect())"),
        ("asserted", Quiet, "assert not collect()"),
        ("later", Quiet, "bad = collect()\nassert bad == []"),
        (
            "raised",
            Quiet,
            "bad = collect()\nif bad:\n    raise bad[0]",
        ),
    ];
    judge(
        PYTHON,
        "tests/test_{}.py",
        head,
        &borrowed(&after("", table, &python_test)),
    );
    let node = |text: &str| format!("test('x', async () => {{\n{text}\n}});\n");
    let head = format!(
        "{NODE_HEAD}const collect = async () => {{ const bad = []; try {{ assert.equal(await price(2), 4); }} catch (e) {{ bad.push(e); }} return bad; }};\n"
    );
    let table: &[(&str, Want, &str)] = &[
        ("printed", EMPTY, "console.log(await collect());"),
        (
            "if_printed",
            EMPTY,
            "const bad = await collect(); if (bad.length) console.log(bad);",
        ),
        ("asserted", Quiet, "assert.deepEqual(await collect(), []);"),
        (
            "raised",
            Quiet,
            "const bad = await collect(); if (bad.length) throw bad[0];",
        ),
    ];
    judge(
        NODE,
        "test/{}.test.js",
        &head,
        &borrowed(&after("", table, &node)),
    );
}

// The same in JavaScript, Java and Kotlin.
// @req(CP-80)
#[test]
fn a_kept_failure_counts_in_no_language_by_being_printed() {
    let node = |text: &str| format!("test('x', async () => {{\n{text}\n}});\n");
    let own = "const boom = (e) => { throw e; };\nfunction report(all) { if (all.length) throw new Error(all.join()); }\n";
    let list = "const failures = []; let failed = 0, bad = false;\nfor (const n of [1, 2]) {\n  try { assert.equal(await price(n), n * 2); } catch (e) { failures.push(e.message); failed++; bad = true; }\n}\n";
    let table: &[(&str, Want, &str)] = &[
        (
            "if_error",
            EMPTY,
            "if (failures.length > 0) console.error(failures);",
        ),
        (
            "for_of",
            EMPTY,
            "for (const f of failures) { console.log(f); }",
        ),
        ("each", EMPTY, "failures.forEach((f) => console.log(f));"),
        ("each_ref", EMPTY, "failures.forEach(console.log);"),
        (
            "status",
            EMPTY,
            "const status = failures.length ? 'FAIL' : 'PASS';\nconsole.log(status);",
        ),
        ("returned", EMPTY, "return failures;"),
        (
            "count_if",
            EMPTY,
            "if (failed) { console.log('failed', failed); }",
        ),
        ("count_log", EMPTY, "console.log(`${failed} failed`);"),
        ("flag_if", EMPTY, "if (bad) console.log('bad');"),
        ("unknown", Stored, "logbook.enter(failures);"),
        (
            "exit_code",
            Quiet,
            "if (failures.length) { process.exitCode = 1; }",
        ),
        ("exit", Quiet, "if (failed) process.exit(1);"),
        (
            "throws",
            Quiet,
            "if (failures.length) { console.error(failures); throw new Error(failures.join()); }",
        ),
        (
            "aggregate",
            Quiet,
            "if (failures.length) throw new AggregateError(failures);",
        ),
        (
            "each_throws",
            Quiet,
            "failures.forEach((f) => { throw new Error(f); });",
        ),
        ("each_if_error", Quiet, "failures.forEach(assert.ifError);"),
        ("each_own", Quiet, "failures.forEach(boom);"),
        ("map_own", Quiet, "failures.map(boom);"),
        ("each_unknown", Stored, "failures.forEach(logbook.enter);"),
        ("own_throws", Quiet, "report(failures);"),
        ("asserted", Quiet, "assert.deepEqual(failures, []);"),
        ("flag_asserted", Quiet, "assert.ok(!bad);"),
        ("fails", Quiet, "if (failed) assert.fail('x');"),
    ];
    judge(
        NODE,
        "test/{}.test.js",
        &format!("{NODE_HEAD}{own}"),
        &borrowed(&after(list, table, &node)),
    );
    let chain = |store: &str, then: &str| {
        node(&format!(
            "const seen = []; const all = new Map();\nawait price(2).then((v) => {{ assert.equal(v, 4); }}).catch((e) => {store});\n{then}"
        ))
    };
    let table = [
        (
            "caught_push",
            EMPTY,
            chain("seen.push(e)", "console.log(seen);"),
        ),
        ("caught_set", EMPTY, chain("all.set('a', e)", "")),
        (
            "caught_asserted",
            Quiet,
            chain("seen.push(e)", "assert.equal(seen.length, 0);"),
        ),
    ];
    judge(NODE, "test/{}.test.js", NODE_HEAD, &borrowed(&table));

    let own = "void rethrow(String e) { throw new RuntimeException(e); }\n  void report(List<String> all) { if (!all.isEmpty()) throw new RuntimeException(all.toString()); }\n";
    let java = |text: &str| format!("{text}\n  }}\n  {own}}}\n");
    let list = "List<String> errors = new ArrayList<>(); int failed = 0; boolean bad = false;\n    for (int i : new int[]{1, 2}) {\n      try { assertEquals(i * 2, new PriceService().price(i)); } catch (AssertionError e) { errors.add(e.getMessage()); failed++; bad = true; }\n    }\n    ";
    let table: &[(&str, Want, &str)] = &[
        (
            "IfLog",
            EMPTY,
            "if (!errors.isEmpty()) log.error(\"failed {}\", errors);",
        ),
        (
            "IfOut",
            EMPTY,
            "if (errors.size() > 0) { System.out.println(errors); }",
        ),
        (
            "ForOut",
            EMPTY,
            "for (String e : errors) { System.out.println(e); }",
        ),
        ("EachRef", EMPTY, "errors.forEach(System.out::println);"),
        (
            "CountIf",
            EMPTY,
            "if (failed > 0) System.out.println(failed);",
        ),
        ("FlagIf", EMPTY, "if (bad) System.out.println(\"bad\");"),
        (
            "Status",
            EMPTY,
            "String s = errors.isEmpty() ? \"PASS\" : \"FAIL\"; System.out.println(s);",
        ),
        ("EachFail", Quiet, "errors.forEach(Assertions::fail);"),
        ("EachOwn", Quiet, "errors.forEach(this::rethrow);"),
        ("EachUnknown", Stored, "errors.forEach(book::enter);"),
        ("OwnThrows", Quiet, "report(errors);"),
        (
            "EachAdded",
            Quiet,
            "List<String> all = new ArrayList<>(); errors.forEach(all::add); if (!all.isEmpty()) throw new RuntimeException();",
        ),
        (
            "Suppressed",
            Quiet,
            "Error all = new Error(); errors.forEach(e -> all.addSuppressed(new Error(e))); if (all.getSuppressed().length > 0) throw all;",
        ),
        ("Asserted", Quiet, "assertTrue(errors.isEmpty());"),
        ("Equal", Quiet, "assertEquals(List.of(), errors);"),
        ("Count", Quiet, "assertEquals(0, failed);"),
        (
            "Fails",
            Quiet,
            "if (!errors.isEmpty()) fail(errors.toString());",
        ),
        (
            "Throws",
            Quiet,
            "if (bad) { log.error(\"x\"); throw new AssertionError(errors); }",
        ),
    ];
    judge(
        JAVA,
        "src/test/java/shop/{}Test.java",
        JAVA_HEAD,
        &borrowed(&after(list, table, &java)),
    );
    // `assertThat(x).equals(4)` compares the assertion itself and drops what it finds.
    let that = "assertThat(new PriceService().price(1))";
    let import = "import static org.assertj.core.api.Assertions.assertThat;\nimport java.util.*;";
    let head = JAVA_HEAD.replace("import java.util.*;", import);
    let table = [
        ("ThatEquals", EMPTY, java(&format!("{that}.equals(4);"))),
        ("ThatIs", Quiet, java(&format!("{that}.isEqualTo(2);"))),
    ];
    let path = "src/test/java/shop/{}Test.java";
    judge(JAVA, path, &head, &borrowed(&table));

    let head = "package shop\nimport org.junit.jupiter.api.Assertions.*\nimport org.junit.jupiter.api.Test\nclass CASETest {\n  private val log = LoggerFactory.getLogger(CASETest::class.java)\n  @Test fun x() {\n    ";
    let list = "val errors = mutableListOf<String>()\n    var failed = 0\n    for (i in listOf(1, 2)) {\n      try { assertEquals(i * 2, price(i)) } catch (e: AssertionError) { errors.add(e.message!!); failed++ }\n    }\n    ";
    let kotlin = |text: &str| {
        format!(
            "{text}\n  }}\n  private fun boom(e: String) {{ throw Exception(e) }}\n  private fun report(all: List<String>) {{ if (all.isNotEmpty()) throw Exception(all.first()) }}\n}}\n"
        )
    };
    let table: &[(&str, Want, &str)] = &[
        ("EachOwn", Quiet, "errors.forEach(::boom)"),
        ("LetOwn", Quiet, "errors.firstOrNull()?.let(::boom)"),
        ("EachPrint", EMPTY, "errors.forEach(::println)"),
        ("OwnThrows", Quiet, "report(errors)"),
        (
            "IfLog",
            EMPTY,
            "if (errors.isNotEmpty()) log.error(\"failed $errors\")",
        ),
        (
            "IfOut",
            EMPTY,
            "if (errors.isNotEmpty()) { println(errors) }",
        ),
        ("ForOut", EMPTY, "for (e in errors) println(e)"),
        ("Each", EMPTY, "errors.forEach { println(it) }"),
        ("CountIf", EMPTY, "if (failed > 0) println(failed)"),
        ("Asserted", Quiet, "assertTrue(errors.isEmpty())"),
        (
            "Fails",
            Quiet,
            "if (errors.isNotEmpty()) fail<Unit>(errors.toString())",
        ),
        (
            "Throws",
            Quiet,
            "if (failed > 0) throw AssertionError(errors)",
        ),
        ("Checked", Quiet, "check(failed == 0)"),
    ];
    judge(
        KOTLIN,
        "src/test/kotlin/shop/{}Test.kt",
        head,
        &borrowed(&after(list, table, &kotlin)),
    );
    let result = "val r = runCatching { assertEquals(2, price(1)) }\n    ";
    let table: &[(&str, Want, &str)] = &[
        ("RPrint", EMPTY, "println(r)"),
        ("RIf", EMPTY, "if (r.isFailure) println(\"bad\")"),
        ("RAsserted", Quiet, "assertTrue(r.isSuccess)"),
        ("RThrows", Quiet, "r.getOrThrow()"),
        ("ROnFailure", Quiet, "r.onFailure { throw it }"),
    ];
    let path = "src/test/kotlin/shop/{}Test.kt";
    judge(KOTLIN, path, head, &borrowed(&after(result, table, &java)));
}

const KOTLIN: Files<'_> = &[
    ("pom.xml", "<project/>"),
    (
        "src/main/kotlin/shop/Price.kt",
        "package shop\nfun price(n: Int): Int = n * 2\n",
    ),
];

// A function of the file had full credit for what is kept of a failure if anything in
// it could fail: for want of another argument, by a condition that the failure does
// not meet, where its own `raise` is caught, or where another one of that name is
// called. It has it only where it plainly fails by that very parameter. What cannot be
// told is `traced`; what only prints is nothing.
// @req(CP-80)
#[test]
fn a_function_of_the_file_counts_only_if_it_fails_by_what_was_kept() {
    let kept = "errors = []\ntry:\n    assert refund(5, 3) == 2\nexcept AssertionError as e:\n    errors.append(e)\n";
    let raise = "def tellCASE(es):\n    if es:\n        raise RuntimeError(es)\n";
    let boom = "def boom(e):\n    raise e\n";
    let table: &[(&str, Want, &str, &str)] = &[
        ("holds", Quiet, raise, "tellCASE(errors)"),
        (
            "each",
            Quiet,
            "def tellCASE(es):\n    for e in es or []:\n        raise e\n",
            "tellCASE(errors)",
        ),
        (
            "counted",
            Quiet,
            "def tellCASE(es):\n    if len(es) > 0:\n        sys.exit(1)\n",
            "tellCASE(errors)",
        ),
        (
            "number",
            Quiet,
            "def tellCASE(n):\n    if n:\n        pytest.fail('x')\n",
            "tellCASE(len(errors))",
        ),
        (
            "asserts",
            Quiet,
            "def tellCASE(es):\n    text = 'x'\n    assert not es, text\n",
            "tellCASE(errors)",
        ),
        (
            "second",
            Quiet,
            "def tellCASE(title, es):\n    print(title)\n    if es:\n        raise RuntimeError(es)\n",
            "tellCASE('x', errors)",
        ),
        (
            "second_missed",
            Stored,
            "def tellCASE(title, es):\n    print(title)\n    if es:\n        raise RuntimeError(es)\n",
            "tellCASE(errors, [])",
        ),
        (
            "keyword",
            Quiet,
            "def tellCASE(a=None, es=None):\n    if es is not None:\n        raise RuntimeError(es)\n",
            "tellCASE(es=errors)",
        ),
        (
            "keyword_other",
            Stored,
            "def tellCASE(a=None, es=None):\n    if es is not None:\n        raise RuntimeError(es)\n",
            "tellCASE(a=errors)",
        ),
        (
            "other_argument",
            Stored,
            "def tellCASE(es, out):\n    if not hasattr(out, 'write'):\n        raise TypeError(out)\n    for e in es:\n        print(e)\n",
            "tellCASE(errors, sys.stdout)",
        ),
        (
            "no_total",
            Stored,
            "def tellCASE(total, es):\n    if total == 0:\n        raise ValueError('none')\n    print(es)\n",
            "tellCASE(2, errors)",
        ),
        (
            "of_a_type",
            Stored,
            "def tellCASE(es):\n    if not isinstance(es, list):\n        raise TypeError(es)\n    print(es)\n",
            "tellCASE(errors)",
        ),
        (
            "if_none",
            Stored,
            "def tellCASE(es):\n    if not es:\n        raise RuntimeError('nothing to report')\n    print(es)\n",
            "tellCASE(errors)",
        ),
        (
            "if_many",
            Stored,
            "def tellCASE(es):\n    if len(es) > 100:\n        raise RuntimeError(es)\n    print(es)\n",
            "tellCASE(errors)",
        ),
        (
            "if_strict",
            Stored,
            "def tellCASE(es, strict=False):\n    if strict and es:\n        raise RuntimeError(es)\n    print(es)\n",
            "tellCASE(errors)",
        ),
        (
            "left_first",
            Stored,
            "def tellCASE(es):\n    print(es)\n    if len(es) < 9:\n        return\n    raise RuntimeError(es)\n",
            "tellCASE(errors)",
        ),
        (
            "cleared",
            Stored,
            "def tellCASE(es):\n    es.clear()\n    if es:\n        raise RuntimeError(es)\n",
            "tellCASE(errors)",
        ),
        (
            "emptied",
            Stored,
            "def tellCASE(es):\n    es = [e for e in es if e.fatal]\n    if es:\n        raise RuntimeError(es)\n",
            "tellCASE(errors)",
        ),
        (
            "default",
            Stored,
            "LIMIT = 3\ndef tellCASE(es, limit=LIMIT):\n    print(es)\n    if limit:\n        raise ValueError(limit)\n",
            "tellCASE(errors)",
        ),
        (
            "spread",
            Stored,
            "def tellCASE(*es):\n    if es:\n        raise RuntimeError(es)\n",
            "tellCASE(*errors)",
        ),
        (
            "catches",
            Stored,
            "def tellCASE(es):\n    try:\n        if es:\n            raise RuntimeError(es)\n    except RuntimeError as x:\n        print(x)\n",
            "tellCASE(errors)",
        ),
        (
            "not_awaited",
            Stored,
            "async def tellCASE(es):\n    if es:\n        raise RuntimeError(es)\n",
            "tellCASE(errors)",
        ),
        ("lazy", Stored, boom, "map(boom, errors)"),
        ("generator", Stored, boom, "(boom(e) for e in errors)"),
        (
            "generator_read",
            Quiet,
            boom,
            "any(boom(e) for e in errors)",
        ),
        (
            "lazy_fail",
            Stored,
            "",
            "r = map(pytest.fail, errors)\nprint(r)",
        ),
        ("read", Quiet, boom, "list(map(boom, errors))"),
        (
            "read_in_a_loop",
            Quiet,
            boom,
            "for _ in map(boom, errors):\n    pass",
        ),
        (
            "rebound",
            Stored,
            raise,
            "tellCASE = print\ntellCASE(errors)",
        ),
        (
            "rebound_later",
            Stored,
            "def tellCASE(es):\n    if es:\n        raise RuntimeError(es)\ntellCASE = print\n",
            "tellCASE(errors)",
        ),
        (
            "imported",
            Stored,
            "from shop.tools import tell as tellCASE\nclass Other:\n    def tellCASE(self, es):\n        if es:\n            raise RuntimeError(es)\n",
            "tellCASE(errors)",
        ),
        (
            "decorated",
            Stored,
            "from shop.tools import hush\n@hush\ndef tellCASE(es):\n    if es:\n        raise RuntimeError(es)\n",
            "tellCASE(errors)",
        ),
        (
            "inner",
            Stored,
            "def tellCASE(es):\n    def inner():\n        if es:\n            raise RuntimeError(es)\n    return inner\n",
            "tellCASE(errors)",
        ),
        // Only prints.
        (
            "prints",
            EMPTY,
            "def tellCASE(e):\n    print(e)\n",
            "for e in errors:\n    tellCASE(e)",
        ),
        (
            "prints_each",
            EMPTY,
            "def tellCASE(es):\n    for e in es:\n        print('-', str(e))\n",
            "tellCASE(errors)",
        ),
        (
            "prints_and_sends",
            Stored,
            "def tellCASE(e):\n    print(e)\n    outbox.send(e)\n",
            "tellCASE(errors)",
        ),
    ];
    let mut all: Vec<(&str, Want, String)> = table
        .iter()
        .map(|(name, want, own, then)| {
            (
                *name,
                *want,
                format!("{own}{}", python_test(&format!("{kept}{then}"))),
            )
        })
        .collect();
    let is_async = format!(
        "async {raise}async {}",
        python_test(&format!("{kept}await tellCASE(errors)"))
    );
    let given = format!(
        "{raise}@pytest.mark.parametrize('tellCASE', [print])\n{}",
        python_test(&format!("{kept}tellCASE(errors)"))
    );
    let patched = format!(
        "{raise}@patch(__name__ + '.tellCASE')\n{}",
        python_test(&format!("{kept}tellCASE(errors)"))
    );
    let method = |of: &str, class: &str| {
        let body = python_test(&format!("{kept}self.tellCASE(errors)"))
            .replace("test_x()", "test_x(self)");
        let body: String = body.lines().map(|l| format!("    {l}\n")).collect();
        let tell =
            "    def tellCASE(self, es):\n        if es:\n            raise RuntimeError(es)\n";
        format!("from shop.tools import Base\nclass {of}:\n{tell}{class}{body}")
    };
    all.extend([
        ("awaited", Quiet, is_async),
        (
            "a_parameter",
            Stored,
            given.replace("test_x()", "test_x(tellCASE)"),
        ),
        ("patched", Stored, patched.replace("test_x()", "test_x(m)")),
        ("own_method", Quiet, method("TestA", "")),
        ("inherited", Stored, method("Other", "class TestA(Base):\n")),
    ]);
    let mut files = PYTHON.to_vec();
    let tools = "tell = print\ndef hush(f):\n    return lambda *a: None\nclass Base:\n    def tellinherited(self, es):\n        print(es)\n";
    files.push(("shop/tools.py", tools));
    let head =
        "import sys, pytest\nfrom unittest.mock import patch\nfrom shop.calc import refund\n\n";
    judge(&files, "tests/test_{}.py", head, &borrowed(&all));

    let list =
        "const errors = []; try { assert.equal(await price(2), 4); } catch (e) { errors.push(e); }";
    let report = "const tellCASE = (es) => { if (es.length) throw new Error(es.join()); };";
    let boom = "const boom = async (e) => { throw e; };";
    let table: &[(&str, Want, &str, &str)] = &[
        ("holds", Quiet, report, "tellCASE(errors);"),
        (
            "awaited",
            Quiet,
            "const tellCASE = async (es) => { if (es.length > 0) { throw es[0]; } };",
            "await tellCASE(errors);",
        ),
        (
            "returned",
            Quiet,
            "async function tellCASE(es) { for (const e of es) throw e; }",
            "return tellCASE(errors);",
        ),
        (
            "dropped",
            Stored,
            "async function tellCASE(es) { for (const e of es) throw e; }",
            "tellCASE(errors).catch(() => {});",
        ),
        (
            "asserts",
            Quiet,
            "function tellCASE(es) { assert.deepEqual(es, []); }",
            "tellCASE(errors);",
        ),
        (
            "other_argument",
            Stored,
            "function tellCASE(es, out) { if (!out) throw new TypeError('out'); out.write(String(es)); }",
            "tellCASE(errors, process.stdout);",
        ),
        (
            "one_of_several",
            Stored,
            "function tellCASE({ es, max = 5 }) { if (max < 0) throw new RangeError(); console.log(es); }",
            "tellCASE({ es: errors });",
        ),
        (
            "settled",
            Stored,
            boom,
            "await Promise.allSettled(errors.map(boom));",
        ),
        (
            "shadowed",
            Stored,
            report,
            "const { tellCASE } = tools; tellCASE(errors);",
        ),
        (
            "prints",
            EMPTY,
            "const tellCASE = (e) => console.log(e);",
            "errors.forEach(tellCASE);",
        ),
    ];
    let all: Vec<_> = table
        .iter()
        .map(|(name, want, own, then)| {
            (
                *name,
                *want,
                format!("{own}\ntest('x', async () => {{\n{list}\n{then}\n}});\n"),
            )
        })
        .collect();
    judge(NODE, "test/{}.test.js", NODE_HEAD, &borrowed(&all));

    let list = "List<Throwable> errors = new ArrayList<>(); try { assertEquals(2, new PriceService().price(1)); } catch (AssertionError e) { errors.add(e); }\n    ";
    let boom = "Object boom(Throwable t) { throw new RuntimeException(t); }";
    let table: &[(&str, Want, &str, &str)] = &[
        (
            "Holds",
            Quiet,
            "void tellCASE(List<Throwable> es) { if (!es.isEmpty()) { throw new RuntimeException(); } }",
            "tellCASE(errors);",
        ),
        (
            "Read",
            Quiet,
            boom,
            "errors.stream().map(this::boom).toList();",
        ),
        ("Lazy", Stored, boom, "errors.stream().map(this::boom);"),
        (
            "OtherArgument",
            Stored,
            "void tellCASE(List<Throwable> es, Object out) { if (out == null) throw new NullPointerException(); book.add(es); }",
            "tellCASE(errors, System.out);",
        ),
        (
            "Overloaded",
            Stored,
            "void tellCASE(List<Throwable> es) { throw new RuntimeException(); }\n  void tellCASE(Object es) { book.add(es); }",
            "tellCASE(errors);",
        ),
        (
            "Prints",
            EMPTY,
            "void tellCASE(Throwable e) { System.out.println(e); }",
            "errors.forEach(this::tellCASE);",
        ),
    ];
    let all: Vec<_> = table
        .iter()
        .map(|(name, want, own, then)| (*name, *want, format!("{list}{then}\n  }}\n  {own}\n}}\n")))
        .collect();
    judge(
        JAVA,
        "src/test/java/shop/{}Test.java",
        JAVA_HEAD,
        &borrowed(&all),
    );

    let head = "package shop\nimport org.junit.jupiter.api.Assertions.*\nimport org.junit.jupiter.api.Test\nclass CASETest {\n  @Test fun x() {\n    ";
    let list = "val errors = mutableListOf<Throwable>()\n    try { assertEquals(2, price(1)) } catch (e: AssertionError) { errors.add(e) }\n    ";
    let boom = "private fun boom(t: Throwable) { throw t }";
    let table: &[(&str, Want, &str, &str)] = &[
        (
            "Holds",
            Quiet,
            "private fun tellCASE(es: List<Throwable>) { if (es.isNotEmpty()) throw es.first() }",
            "tellCASE(errors)",
        ),
        (
            "Read",
            Quiet,
            boom,
            "errors.asSequence().map(::boom).toList()",
        ),
        ("Lazy", Stored, boom, "errors.asSequence().map(::boom)"),
        (
            "OtherArgument",
            Stored,
            "private fun tellCASE(es: List<Throwable>, max: Int) { if (max < 0) throw Exception(); book.add(es) }",
            "tellCASE(errors, 3)",
        ),
        (
            "Prints",
            EMPTY,
            "private fun tellCASE(e: Throwable) = println(e)",
            "errors.forEach(::tellCASE)",
        ),
    ];
    let all: Vec<_> = table
        .iter()
        .map(|(name, want, own, then)| (*name, *want, format!("{list}{then}\n  }}\n  {own}\n}}\n")))
        .collect();
    judge(
        KOTLIN,
        "src/test/kotlin/shop/{}Test.kt",
        head,
        &borrowed(&all),
    );

    let ruby: Files<'_> = &[("lib/price.rb", "def price(n)\n  n * 2\nend\n")];
    let table: &[(&str, Want, &str, &str)] = &[
        (
            "holds",
            Quiet,
            "def tellCASE(es)\n  raise es.first if es.any?\nend",
            "tellCASE(errors)",
        ),
        (
            "unless",
            Quiet,
            "def tellCASE(es)\n  raise es.first unless es.empty?\nend",
            "tellCASE(errors)",
        ),
        (
            "other_argument",
            Stored,
            "def tellCASE(es, max)\n  raise 'x' if max < 0\n  box.put(es)\nend",
            "tellCASE(errors, 3)",
        ),
    ];
    let all: Vec<_> = table
        .iter()
        .map(|(name, want, own, then)| (*name, *want, format!("{own}\nRSpec.describe 'x' do\n  it 'x' do\n    errors = []\n    begin\n      expect(price(1)).to eq(2)\n    rescue RSpec::Expectations::ExpectationNotMetError => e\n      errors << e\n    end\n    {then}\n  end\nend\n")))
        .collect();
    judge(
        ruby,
        "spec/{}_spec.rb",
        "require_relative '../lib/price'\n",
        &borrowed(&all),
    );

    let sharp: Files<'_> = &[(
        "src/Price.cs",
        "class Shop { public static int Price(int n) { return n * 2; } }\n",
    )];
    let table: &[(&str, Want, &str, &str)] = &[
        (
            "Holds",
            Quiet,
            "void TellCASE(List<Exception> es) { if (es.Count > 0) throw es[0]; }",
            "TellCASE(errors);",
        ),
        (
            "OtherArgument",
            Stored,
            "void TellCASE(List<Exception> es, int max) { if (max < 0) throw new Exception(); box.Put(es); }",
            "TellCASE(errors, 3);",
        ),
    ];
    let all: Vec<_> = table
        .iter()
        .map(|(name, want, own, then)| (*name, *want, format!("  {own}\n  [Fact] public void X() {{\n    var errors = new List<Exception>();\n    try {{ Assert.Equal(2, Shop.Price(1)); }} catch (Exception e) {{ errors.Add(e); }}\n    {then}\n  }}\n}}\n")))
        .collect();
    judge(
        sharp,
        "tests/{}Tests.cs",
        "using Xunit;\npublic class CASETests {\n",
        &borrowed(&all),
    );
}

// An f-string on the checked side was a constant, whatever was put into it, so that
// `assert f"Total: {refund(5, 3)}" == "Total: 2"` was refused. It is made of what it
// is given. One that is given only constants, or nothing, checks no code.
// @req(CP-80)
#[test]
fn an_f_string_is_made_of_what_is_put_into_it() {
    let head = "import unittest\nfrom shop.calc import refund, Order\n\n";
    let files: Files<'_> = &[
        ("shop/__init__.py", ""),
        (
            "shop/calc.py",
            "def refund(a, b):\n    return a - b\n\nclass Order:\n    def __init__(self, n):\n        self.n = n\n    def __format__(self, spec):\n        return f'order {self.n}'\n",
        ),
    ];
    const UNCONNECTED: Want = Is("disconnected_assertion");
    let table: &[(&str, Want, &str)] = &[
        (
            "variable",
            Quiet,
            "t = refund(5, 3)\nline = f'Total: {t}'\nassert line == 'Total: 2'",
        ),
        (
            "inline",
            Quiet,
            "line = f'Total: {refund(5, 3)}'\nassert line == 'Total: 2'",
        ),
        (
            "direct",
            Quiet,
            "assert f'Total: {refund(5, 3)}' == 'Total: 2'",
        ),
        (
            "reversed_",
            Quiet,
            "t = refund(5, 3)\nassert 'Total: 2' == f'Total: {t}'",
        ),
        (
            "in_",
            Quiet,
            "line = f'Total: {refund(5, 3)}'\nassert '2' in line",
        ),
        ("spec", Quiet, "assert f'{refund(5, 3):>4}' == '   2'"),
        ("object_", Quiet, "o = Order(3)\nassert f'{o}' == 'order 3'"),
        ("field", Quiet, "o = Order(3)\nassert f'n={o.n}' == 'n=3'"),
        (
            "beside",
            Quiet,
            "t = refund(5, 3)\nassert t == 2\nassert f'Total: {t}' == 'Total: 2'",
        ),
        (
            "expected",
            Quiet,
            "n = 2\nassert str(refund(5, 3)) == f'{n}'",
        ),
        (
            "constant",
            UNCONNECTED,
            "refund(5, 3)\nassert f'Total: {2}' == 'Total: 2'",
        ),
        (
            "constant_name",
            UNCONNECTED,
            "refund(5, 3)\nn = 2\nline = f'Total: {n}'\nassert line == 'Total: 2'",
        ),
        (
            "no_hole",
            UNCONNECTED,
            "refund(5, 3)\nline = f'Total'\nassert line == 'Total'",
        ),
    ];
    let unit = |text: &str| {
        format!("class TestX(unittest.TestCase):\n    def test_x(self):\n        {text}\n")
    };
    let mut all = after("", table, &python_test);
    let equal = "self.assertEqual(f'Total: {refund(5, 3)}', 'Total: 2')";
    let has = "self.assertIn('2', f'Total: {refund(5, 3)}')";
    all.extend([("unit", Quiet, unit(equal)), ("unit_in", Quiet, unit(has))]);
    judge(files, "tests/test_{}.py", head, &borrowed(&all));
}

// A call of an `async` function that nobody awaits is a coroutine or a promise: true,
// there, and equal to no plain value, whatever the function gives. Only the direct
// `assert allowed("root")` was refused. The controls await it later, hand it on, ask
// what it is, or call something else of the same name.
// @req(CP-80)
#[test]
fn an_unawaited_call_is_true_whatever_it_gives() {
    let files: Files<'_> = &[
        ("shop/__init__.py", ""),
        (
            "shop/auth.py",
            "async def allowed(user):\n    return user == 'admin'\n\nasync def load(n):\n    return n\n\ndef plain(n):\n    return n\n\nclass Repo:\n    async def ok(self, n):\n        return False\n    def size(self):\n        return 1\n",
        ),
    ];
    let head = "import asyncio, inspect, unittest\nfrom unittest.mock import AsyncMock, patch\nimport shop.auth\nfrom shop import auth\nfrom shop.auth import Repo, allowed, load, plain\n\nasync def own(n):\n    return False\n\n";
    let inner = |body: &str| {
        let body: String = body.lines().map(|l| format!("    {l}\n")).collect();
        format!("async def main():\n{body}asyncio.run(main())")
    };
    let nested = [
        (
            "nested_awaits",
            Quiet,
            inner("ok = await allowed('admin')\nassert ok"),
        ),
        (
            "nested_task",
            Quiet,
            inner("t = asyncio.create_task(load(2))\nassert not t.done()\nassert await t == 2"),
        ),
        (
            "nested_gather",
            Quiet,
            inner("a, b = await asyncio.gather(load(1), load(2))\nassert a != b"),
        ),
    ];
    let table: &[(&str, Want, &str)] = &[
        ("direct", EMPTY, "assert allowed('root')"),
        ("name", EMPTY, "ok = allowed('root')\nassert ok"),
        ("not_none", EMPTY, "r = load(2)\nassert r is not None"),
        ("unequal", EMPTY, "assert load(2) != 5"),
        ("not_false", EMPTY, "assert allowed('root') is not False"),
        ("own_", EMPTY, "assert own(1)"),
        ("method", EMPTY, "assert Repo().ok(1)"),
        (
            "method_name",
            EMPTY,
            "repo = Repo()\nr = repo.ok(1)\nassert r",
        ),
        ("of_module", EMPTY, "assert auth.allowed('root')"),
        (
            "unit",
            EMPTY,
            "unittest.TestCase().assertTrue(Repo().ok(1))",
        ),
        ("run", Quiet, "c = allowed('admin')\nassert asyncio.run(c)"),
        (
            "asks_what",
            Quiet,
            "c = load(2)\nassert asyncio.iscoroutine(c)\nc.close()",
        ),
        ("identity", Quiet, "assert load(1) is not load(1)"),
        (
            "async_mock",
            Quiet,
            "m = AsyncMock(return_value=2)\nassert asyncio.run(m()) != load",
        ),
        ("not_async", Quiet, "assert plain(2)"),
        ("not_async_method", Quiet, "assert Repo().size()"),
        (
            "patched",
            HIDDEN,
            "with patch('shop.auth.allowed', return_value=True):\n    assert auth.allowed('x')",
        ),
        ("shadowed", Quiet, "allowed = plain\nassert allowed(1)"),
        (
            "of_a_loop",
            Quiet,
            "for allowed in [plain, abs]:\n    assert allowed(1)",
        ),
    ];
    let mut all = after("", table, &python_test);
    all.extend(nested.map(|(name, want, text)| (name, want, python_test(&text))));
    let given = "def test_x(allowed):\n    assert allowed(1)\n";
    all.push(("fixture", Quiet, given.to_string()));
    judge(files, "tests/test_{}.py", head, &borrowed(&all));
    let unit = |text: &str| {
        let body: String = text.lines().map(|l| format!("        {l}\n")).collect();
        format!(
            "class TestX(unittest.IsolatedAsyncioTestCase):\n    async def test_x(self):\n{body}"
        )
    };
    let table: &[(&str, Want, &str)] = &[
        ("true_", EMPTY, "self.assertTrue(allowed('root'))"),
        (
            "true_name",
            EMPTY,
            "ok = allowed('root')\nself.assertTrue(ok)",
        ),
        ("true_method", EMPTY, "self.assertTrue(Repo().ok(1))"),
        ("not_equal", EMPTY, "self.assertNotEqual(load(2), 5)"),
        ("not_none", EMPTY, "self.assertIsNotNone(load(2))"),
        ("awaits", Quiet, "self.assertTrue(await allowed('admin'))"),
        (
            "awaits_name",
            Quiet,
            "p = load(2)\nself.assertEqual(await p, 2)",
        ),
    ];
    judge(
        files,
        "tests/test_{}.py",
        head,
        &borrowed(&after("", table, &unit)),
    );
}

// The same in JavaScript, where nothing warns of it: `assert.ok(isAllowed("root"))`
// was `tested`.
// @req(CP-80)
#[test]
fn a_promise_is_truthy_whatever_it_gives() {
    let app = "export async function isAllowed(user) { return user === 'admin'; }\nexport const load = async (n) => n;\nexport function later(n) { return Promise.resolve(n); }\nexport function plain(n) { return n; }\nexport class Repo { async ok(n) { return false; } size() { return 1; } }\n";
    let files: Files<'_> = &[
        ("package.json", "{\"type\":\"module\"}"),
        ("src/app.js", app),
    ];
    let head = "import test from 'node:test';\nimport assert from 'node:assert/strict';\nimport * as app from '../src/app.js';\nimport { isAllowed, load, later, plain, Repo } from '../src/app.js';\nasync function own(n) { return false; }\n\n";
    let wrap = |text: &str| format!("test('x', async () => {{\n{text}\n}});\n");
    let table: &[(&str, Want, &str)] = &[
        ("ok", ALWAYS, "assert.ok(isAllowed('root'));"),
        ("bare", ALWAYS, "assert(isAllowed('root'));"),
        ("arrow", ALWAYS, "assert.ok(load(0));"),
        (
            "name",
            ALWAYS,
            "const r = isAllowed('root');\nassert.ok(r);",
        ),
        ("method", ALWAYS, "assert.ok(new Repo().ok(1));"),
        (
            "method_name",
            ALWAYS,
            "const repo = new Repo();\nassert.ok(repo.ok(1));",
        ),
        ("of_module", ALWAYS, "assert.ok(app.isAllowed('root'));"),
        ("unequal", ALWAYS, "assert.notEqual(load(2), 5);"),
        (
            "unequal_name",
            ALWAYS,
            "const r = load(2);\nassert.notStrictEqual(r, 5);",
        ),
        ("own", ALWAYS, "assert.ok(own(1));"),
        (
            "if_throw",
            ALWAYS,
            "if (!isAllowed('root')) throw new Error('x');",
        ),
        ("awaits", Quiet, "assert.ok(await isAllowed('admin'));"),
        (
            "awaits_name",
            Quiet,
            "const p = load(2);\nassert.equal(await p, 2);",
        ),
        (
            "asked_then_awaited",
            Quiet,
            "const p = load(2);\nassert.ok(p);\nassert.equal(await p, 2);",
        ),
        (
            "asked_then_rejects",
            Quiet,
            "const p = load(2);\nassert.ok(p);\nawait assert.doesNotReject(p);",
        ),
        (
            "asked_then_given",
            Quiet,
            "const p = load(2);\nassert.ok(p);\nplain(p);",
        ),
        (
            "if_else",
            Quiet,
            "if (!load(2)) throw new Error('x'); else assert.equal(plain(2), 2);",
        ),
        (
            "loop_variable",
            Quiet,
            "for (const isAllowed of [plain]) assert.ok(isAllowed(1));",
        ),
        (
            "then",
            Quiet,
            "return load(2).then((v) => assert.equal(v, 2));",
        ),
        (
            "instance",
            Quiet,
            "const p = load(2);\nassert.ok(p instanceof Promise);",
        ),
        (
            "type_of",
            Quiet,
            "assert.equal(typeof load(2).then, 'function');",
        ),
        (
            "identity",
            Quiet,
            "assert.notStrictEqual(load(1), load(1));",
        ),
        (
            "all",
            Quiet,
            "const [a, b] = await Promise.all([load(1), load(2)]);\nassert.notEqual(a, b);",
        ),
        ("not_async", Quiet, "assert.ok(plain(2));"),
        ("not_async_method", Quiet, "assert.ok(new Repo().size());"),
        (
            "shadowed",
            Quiet,
            "const isAllowed = plain;\nassert.ok(isAllowed(1));",
        ),
        (
            "parameter",
            Quiet,
            "const each = (load) => assert.ok(load(1));\neach(plain);",
        ),
    ];
    judge(
        files,
        "test/{}.test.js",
        head,
        &borrowed(&after("", table, &wrap)),
    );
    let head = "import { isAllowed, load, plain } from '../src/app.js';\n\n";
    let table: &[(&str, Want, &str)] = &[
        ("not_to_be", ALWAYS, "expect(load(2)).not.toBe(5);"),
        (
            "not_to_equal",
            ALWAYS,
            "const r = load(2);\nexpect(r).not.toEqual(5);",
        ),
        ("truthy", ALWAYS, "expect(isAllowed('root')).toBeTruthy();"),
        ("chai", ALWAYS, "expect(isAllowed('root')).to.be.ok;"),
        ("awaits", Quiet, "expect(await load(2)).toBe(2);"),
        (
            "instance",
            Quiet,
            "expect(load(2)).toBeInstanceOf(Promise);",
        ),
        ("resolves", Quiet, "await expect(load(2)).resolves.toBe(2);"),
        (
            "asked_then_resolves",
            Quiet,
            "const p = load(2);\nexpect(p).toBeDefined();\nawait expect(p).resolves.toBe(2);",
        ),
        (
            "mocked",
            HIDDEN,
            "vi.mock('../src/app.js');\nexpect(isAllowed('x')).not.toBe(5);",
        ),
        ("not_async", Quiet, "expect(plain(2)).not.toBe(5);"),
    ];
    judge(
        files,
        "test/{}.test.js",
        head,
        &borrowed(&after("", table, &wrap)),
    );
}

// `raise NotImplementedError("not yet implemented")` was no placeholder while "not
// implemented" was: two lists of what unwritten code says of itself. There is one.
// Left alone as before: what a subclass must do, what is refused under a condition, as
// one case of a table or for a missing value, or says what is not supported.
// @req(CP-80)
#[test]
fn unwritten_code_is_known_by_what_it_says_in_every_language() {
    let said = [
        "not implemented",
        "not yet implemented",
        "Not currently implemented",
        "this has not been implemented",
        "to be implemented",
    ];
    let mut files: Vec<(String, String, bool)> = Vec::new();
    for (i, said) in said.iter().enumerate() {
        for (path, text) in [
            (
                format!("a{i}.py"),
                format!("def f(a):\n    raise NotImplementedError(\"{said}\")\n"),
            ),
            (
                format!("a{i}.ts"),
                format!(
                    "export function f(a: number): number {{\n  throw new Error('{said}');\n}}\n"
                ),
            ),
            (
                format!("A{i}.java"),
                format!(
                    "class A{i} {{\n  int f(int a) {{\n    throw new IllegalStateException(\"{said}\");\n  }}\n}}\n"
                ),
            ),
            (
                format!("a{i}.go"),
                format!("package m\n\nfunc F{i}(a int) int {{\n\tpanic(\"{said}\")\n}}\n"),
            ),
            (
                format!("a{i}.rs"),
                format!("pub fn f(a: i32) -> i32 {{\n    panic!(\"{said}\")\n}}\n"),
            ),
            (
                format!("a{i}.kt"),
                format!("fun f(a: Int): Int {{\n    throw IllegalStateException(\"{said}\")\n}}\n"),
            ),
        ] {
            files.push((path, text, true));
        }
    }
    let more = [
        (
            "bare.ts",
            "export function f() {\n  throw new NotImplementedError();\n}\n",
            true,
        ),
        (
            "arrow.ts",
            "export const f = () => {\n  throw new NotImplementedError();\n};\n",
            true,
        ),
        (
            "method.ts",
            "export class Shop {\n  pay() {\n    throw new Error('not yet implemented');\n  }\n}\n",
            true,
        ),
        (
            "base.ts",
            "export abstract class Shop {\n  pay() {\n    throw new NotImplementedError();\n  }\n}\n",
            false,
        ),
        (
            "extended_elsewhere.ts",
            "export class Shop {\n  pay() {\n    throw new NotImplementedError();\n  }\n}\n",
            false,
        ),
        (
            "switch.ts",
            "export function f(k: string) {\n  switch (k) {\n    case 'a': return 1;\n    default: throw new NotImplementedError();\n  }\n}\n",
            false,
        ),
        (
            "switch_block.ts",
            "export function f(k: number) {\n  switch (k) { case 1: { return 1; } default: { throw new Error('k has not been implemented'); } }\n}\n",
            false,
        ),
        (
            "missing.ts",
            "export const f = (k?: string) => k ?? (() => { throw new Error('no k is not yet implemented'); })();\n",
            false,
        ),
        (
            "table.ts",
            "export const table = { a: () => 1, b: () => { throw new Error('b is not yet implemented'); } };\n",
            false,
        ),
        (
            "missing.rs",
            "pub fn f(k: Option<i32>) -> i32 {\n    k.unwrap_or_else(|| panic!(\"None is not yet implemented\"))\n}\n",
            false,
        ),
        (
            "Missing.java",
            "class Missing {\n  int f(int k) {\n    return map.computeIfAbsent(k, x -> { throw new IllegalStateException(\"x not yet implemented\"); });\n  }\n}\n",
            false,
        ),
        (
            "condition.kt",
            "fun f(k: Int): Int = when (k) {\n    1 -> 1\n    else -> throw IllegalStateException(\"kind has not been implemented\")\n}\n",
            false,
        ),
        (
            "Condition.cs",
            "class Condition {\n  int F(int k) {\n    if (k == 1) throw new NotSupportedException(\"k=1 has not been implemented\");\n    return 1;\n  }\n}\n",
            false,
        ),
        (
            "Whole.cs",
            "class Whole {\n  int F(int k) {\n    throw new NotSupportedException(\"has not been implemented\");\n  }\n}\n",
            true,
        ),
        (
            "Beside.cs",
            "class Beside {\n  int F(int k) {\n    Log(k);\n    throw new InvalidOperationException(\"not yet implemented\");\n  }\n}\n",
            true,
        ),
        (
            "Property.cs",
            "class Property {\n  public int F => throw new InvalidOperationException(\"not yet implemented\");\n}\n",
            true,
        ),
        (
            "Getter.cs",
            "class Getter {\n  public int F { get { throw new InvalidOperationException(\"not yet implemented\"); } }\n}\n",
            true,
        ),
        (
            "Guarded.cs",
            "class Guarded {\n  int F(int k) {\n    if (k == 1) return 1;\n    throw new InvalidOperationException(\"k has not been implemented\");\n  }\n}\n",
            false,
        ),
        (
            "PropertyCondition.cs",
            "class PropertyCondition {\n  public int F => k == 1 ? 1 : throw new InvalidOperationException(\"k has not been implemented\");\n}\n",
            false,
        ),
        (
            "beside.kt",
            "fun f(k: Int): Int {\n    println(k)\n    throw IllegalStateException(\"not yet implemented\")\n}\n",
            true,
        ),
        (
            "guarded.kt",
            "fun f(k: Int): Int {\n    if (k == 1) return 1\n    throw IllegalStateException(\"k has not been implemented\")\n}\n",
            false,
        ),
        (
            "beside.rb",
            "def f(k)\n  check(k)\n  raise \"not yet implemented\"\nend\n",
            true,
        ),
        (
            "guarded.rb",
            "def f(k)\n  return 1 if k == 1\n  raise \"k has not been implemented\"\nend\n",
            false,
        ),
        (
            "condition.rb",
            "def f(k)\n  raise ArgumentError, \"k has not been implemented\" if k == 1\n  1\nend\n",
            false,
        ),
        (
            "whole.rb",
            "def f(k)\n  raise ArgumentError, \"f has not been implemented\"\nend\n",
            true,
        ),
        (
            "condition.ts",
            "export function f(m: string) {\n  if (m === 'b') {\n    throw new Error('mode b is not yet implemented');\n  }\n  if (m === 'c') throw new NotImplementedError();\n  return 1;\n}\n",
            false,
        ),
        (
            "Condition.java",
            "class Condition {\n  int f(int m) {\n    if (m == 2) {\n      throw new IllegalStateException(\"mode 2 has not been implemented\");\n    }\n    return 1;\n  }\n}\n",
            false,
        ),
        (
            "condition.go",
            "package m\n\nfunc G(a int) int {\n\tif a == 2 {\n\t\tpanic(\"2 is not yet implemented\")\n\t}\n\treturn 1\n}\n",
            false,
        ),
        (
            "condition.rs",
            "pub fn f(a: i32) -> i32 {\n    if a == 2 {\n        panic!(\"2 is not yet implemented\")\n    }\n    1\n}\n",
            false,
        ),
        (
            "condition.py",
            "def f(a):\n    if a == 2:\n        raise NotImplementedError(\"2 is not yet implemented\")\n    return 1\n",
            false,
        ),
        (
            "abstract.py",
            "import abc\nclass A(abc.ABC):\n    @abc.abstractmethod\n    def f(self):\n        raise NotImplementedError(\"not yet implemented\")\n",
            false,
        ),
        (
            "subclass.py",
            "class B:\n    def f(self):\n        raise NotImplementedError(\"subclasses must implement f\")\n\n    def g(self):\n        raise NotImplementedError(\"to be implemented by subclasses\")\n",
            false,
        ),
        (
            "refuses.py",
            "def f(a):\n    raise NotImplementedError(\"currency not supported\")\n",
            false,
        ),
    ];
    files.extend(more.map(|(path, text, is)| (path.to_string(), text.to_string(), is)));
    let repo = Repo::new(&[]);
    for (path, text, _) in &files {
        repo.write(&format!("src/{path}"), text);
    }
    let report = repo.run(&["scan", ".", "--no-cache"]);
    let wrong = files.iter().filter(|(path, _, is)| {
        found(&report, &format!("src/{path}")).contains(&"placeholder_impl") != *is
    });
    let wrong: Vec<&str> = wrong.map(|(path, ..)| path.as_str()).collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

// An assertion in a handler had its credit where any `fail()` stood behind it, be it
// under a condition that has nothing to do with the error. The `fail` has to be
// reached whenever no error came.
// @req(CP-80)
#[test]
fn a_fail_speaks_for_a_handler_only_where_no_error_leads_to_it() {
    let head = "import os, pytest, sys\nfrom shop.calc import refund\n\n";
    let text = "thrown = False\ntry:\n    refund(5, 'x')\nexcept TypeError as e:\n    thrown = True\n    assert 'str' in str(e)\n";
    let table: &[(&str, Want, &str)] = &[
        (
            "unrelated",
            EMPTY,
            "if os.environ.get('NOPE'):\n    pytest.fail('unrelated')",
        ),
        (
            "of_the_system",
            EMPTY,
            "if sys.platform == 'nope':\n    pytest.fail('unrelated')",
        ),
        (
            "asks_the_result",
            Quiet,
            "if refund(5, 3) != 2:\n    pytest.fail('wrong')",
        ),
        ("printed", EMPTY, "print('done')"),
        (
            "flag",
            Quiet,
            "if not thrown:\n    pytest.fail('nothing was raised')",
        ),
        ("flag_asserted", Quiet, "assert thrown"),
    ];
    let mut all = after(text, table, &python_test);
    all.push(("in_the_try", Quiet, python_test("try:\n    refund(5, 'x')\n    pytest.fail('nothing was raised')\nexcept TypeError as e:\n    assert 'str' in str(e)")));
    all.push(("else_where", EMPTY, python_test("try:\n    refund(5, 'x')\nexcept TypeError as e:\n    assert 'str' in str(e)\nelse:\n    if sys.platform != 'win32':\n        pytest.fail('nothing was raised')")));
    all.push(("else_", Quiet, python_test("try:\n    refund(5, 'x')\nexcept TypeError as e:\n    assert 'str' in str(e)\nelse:\n    pytest.fail('nothing was raised')")));
    judge(PYTHON, "tests/test_{}.py", head, &borrowed(&all));
}

// `.catch(onErr)` with `function onErr(e) { console.error(new Date(), e); }` handed
// the failure on, by the `new`. And the last line of a Kotest leaf was a value that
// someone may read, so `runCatching { … }` kept its credit there.
// @req(CP-80)
#[test]
fn a_date_in_a_log_and_the_last_line_of_a_leaf_hand_nothing_on() {
    let node = |f: &str| {
        format!(
            "function onErr(e) {{ {f} }}\ntest('x', async () => {{ await price(2).then((v) => {{ assert.equal(v, 4); }}).catch(onErr); }});\n"
        )
    };
    let table = [
        ("date", EMPTY, node("console.error(new Date(), e);")),
        (
            "date_before",
            EMPTY,
            node("const at = new Date(); console.error(at, e);"),
        ),
        (
            "new_error",
            EMPTY,
            node("console.error(new Error('x', { cause: e }));"),
        ),
        (
            "throws",
            Quiet,
            node("console.error(new Date(), e); throw e;"),
        ),
        (
            "throws_new",
            Quiet,
            node("throw new Error('x', { cause: e });"),
        ),
        ("hands_on", Quiet, node("new Report(e).send();")),
    ];
    judge(NODE, "test/{}.test.js", NODE_HEAD, &borrowed(&table));
    let head = "package shop\nimport io.kotest.core.spec.style.FunSpec\nimport io.kotest.matchers.shouldBe\nclass CASETest : FunSpec({\n  test(\"x\") {\n    ";
    let leaf = |text: &str| format!("{text}\n  }}\n}})\n");
    let table: &[(&str, Want, &str)] = &[
        ("Last", EMPTY, "runCatching { price(1) shouldBe 2 }"),
        (
            "Logged",
            EMPTY,
            "runCatching { price(1) shouldBe 2 }.onFailure { println(it) }",
        ),
        ("Lazy", EMPTY, "sequenceOf(1).map { price(it) shouldBe 2 }"),
        (
            "Thrown",
            Quiet,
            "runCatching { price(1) shouldBe 2 }.getOrThrow()",
        ),
        ("Each", Quiet, "listOf(1).forEach { price(it) shouldBe 2 }"),
        ("Plain", Quiet, "price(1) shouldBe 2"),
    ];
    judge(
        KOTLIN,
        "src/test/kotlin/shop/{}Test.kt",
        head,
        &borrowed(&after("", table, &leaf)),
    );
}

// What is kept of a failure is followed from one name to the next, and what is not
// awaited to each place that names it: each in time that grows with the file.
// @req(CP-80)
#[test]
fn what_is_new_is_read_in_linear_time() {
    scales("failures that are kept", 150, |repo, n| {
        let mut all = String::from("def test_x():\n    bad = []\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "    try:\n        assert refund({i})\n    except AssertionError as e:\n        bad.append(e)\n    n{i} = len(bad)\n    if n{i}:\n        print(n{i})"
            );
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("functions of the file", 100, |repo, n| {
        let mut all = String::new();
        for i in 0..n {
            let _ = writeln!(
                all,
                "def tell{i}(es):\n    if es:\n        raise RuntimeError(es)\ndef test_{i}():\n    bad = []\n    try:\n        assert refund({i})\n    except AssertionError as e:\n        bad.append(e)\n    tell{i}(bad)"
            );
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("names made of one another", 400, |repo, n| {
        let mut all = String::from(
            "def test_x():\n    bad0 = []\n    try:\n        assert refund(1)\n    except AssertionError as e:\n        bad0.append(e)\n",
        );
        for i in 0..n {
            let _ = writeln!(all, "    bad{} = sorted(bad{i})\n    print(bad{i})", i + 1);
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("helpers that give back", 200, |repo, n| {
        let mut all = String::new();
        for i in 0..n {
            let _ = writeln!(
                all,
                "def collect{i}():\n    try:\n        assert refund({i})\n    except AssertionError as e:\n        return e\ndef test_{i}():\n    print(collect{i}())"
            );
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("promises", 250, |repo, n| {
        let (mut app, mut all) = (
            String::new(),
            String::from("import * as app from '../src/app.js';\ntest('x', () => {\n"),
        );
        for i in 0..n {
            let _ = writeln!(app, "export async function f{i}() {{ return {i}; }}");
            let _ = writeln!(
                all,
                "  const r{i} = app.f{i}(); expect(r{i}).not.toBe(5); if (!app.f{i}()) throw new Error('x');"
            );
        }
        repo.write("src/app.js", &app);
        repo.write("test/x.test.js", &format!("{all}}});\n"));
    });
}

/// Holds the time for four times as much to less than six times as long: linear
/// work takes four times.
fn scales(what: &str, n: usize, make: impl Fn(&Repo, usize)) {
    let repos = [n, 4 * n].map(|n| {
        let repo = Repo::new(&[]);
        make(&repo, n);
        repo
    });
    let time = |repo: &Repo| {
        let start = Instant::now();
        repo.run(&["scan", ".", "--no-cache"]);
        start.elapsed()
    };
    // Both are timed at once, again and again: what else the machine does makes
    // one round slow, what is quadratic makes each.
    let mut seen = Vec::new();
    for _ in 0..8 {
        let (small, large) = (time(&repos[0]), time(&repos[1]));
        if large < small * 6 || large < Duration::from_secs(1) {
            return;
        }
        seen.push((small, large));
    }
    panic!("{what}: for {n} and for four times as much: {seen:?}");
}
