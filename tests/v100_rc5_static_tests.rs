//! 1.0.0-rc.5: tests that check nothing or never run, and valid tests that
//! were refused (CP-73, the static part of the 1.0.0-rc.4 audit).
//!
//! The cases are in `fixtures/static/rc5_cases.json`, by the audit's item:
//! small repositories, each scanned on its own, with every finding expected.
//! Each defect is beside controls that keep their credit.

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

    fn git(&self, args: &[&str]) {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "c"]);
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
    let text = include_str!("../fixtures/static/rc5_cases.json");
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

// @req(CP-73)
#[test]
fn a_test_whose_body_nobody_awaits_checks_nothing() {
    item("S2", 14);
}

// @req(CP-73)
#[test]
fn a_suite_declared_with_var_runs_and_a_replaced_test_does_not() {
    item("S5", 15);
}

// @req(CP-73)
#[test]
fn a_failure_the_test_catches_itself_is_no_check() {
    item("S6", 60);
}

// @req(CP-73)
#[test]
fn a_loop_over_an_empty_table_checks_nothing() {
    item("S7", 17);
}

// @req(CP-73)
#[test]
fn the_assertions_of_mainstream_frameworks_count() {
    item("S8", 100);
}

// @req(CP-73)
#[test]
fn an_assertion_nothing_waits_for_or_concludes_is_no_check() {
    item("S10", 25);
}

// @req(CP-73)
#[test]
fn a_suppression_covers_the_rule_it_names() {
    item("S11", 18);
}

// @req(CP-73)
#[test]
fn stubs_are_found_in_their_other_forms() {
    item("S12", 32);
}

/// What the review of these rules found: more tests that check nothing.
// @req(CP-73)
#[test]
fn the_other_forms_the_review_found_are_refused_too() {
    item("review_refused", 40);
}

/// And valid tests that they must leave alone.
// @req(CP-73)
#[test]
fn the_rules_leave_the_valid_tests_of_the_review_alone() {
    item("review_kept", 100);
}

/// Thousands of threads, checks or definitions in one file take time in
/// proportion.
// @req(CP-73)
#[test]
fn the_new_rules_are_linear_in_the_size_of_a_file() {
    let time = |name: &str, text: String| {
        let repo = Repo::new();
        repo.write(name, &text);
        let start = Instant::now();
        repo.json(&["scan", ".", "--format", "json", "--no-cache"]);
        start.elapsed()
    };
    let threads = |n: usize| {
        let body: String = (0..n)
            .map(|i| format!("    std::thread::spawn(|| assert_eq!(f({i}), 1));\n"))
            .collect();
        format!("#[test]\nfn a() {{\n{body}}}\n")
    };
    let checks = |n: usize| {
        let body: String = (0..n).map(|i| format!("    v.check({i});\n")).collect();
        format!(
            "import org.junit.jupiter.api.Test;\nclass ATest {{ @Test void a() {{\n{body}    assertEquals(1, f());\n}} }}\n"
        )
    };
    let names = |n: usize| {
        let body: String = (0..n)
            .map(|i| format!("  def test_a{i}\n    assert_equal 1, f({i})\n  end\n  test \"x{i}\" do\n    assert_equal {i}, f({i})\n  end\n"))
            .collect();
        format!("class ATest < Minitest::Test\n{body}end\n")
    };
    type Text<'a> = &'a dyn Fn(usize) -> String;
    let all: [(&str, Text<'_>, usize); 3] = [
        ("tests/a.rs", &threads, 750),
        ("ATest.java", &checks, 3000),
        ("a_test.rb", &names, 400),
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

/// Emptying a helper disarms the tests that call it. `scan --diff` says so
/// although their file did not change, and names no older finding.
// @req(CP-73)
#[test]
fn a_change_answers_for_the_findings_it_causes_in_other_files() {
    let r = Repo::new();
    r.git(&["init", "-q", "-b", "main"]);
    r.write("src/calc.py", "def add(a, b):\n    return a + b\n");
    r.write("tests/__init__.py", "");
    let helper = "def check_sum(a, b, want):\n    assert add(a, b) == want\n";
    r.write(
        "tests/helpers.py",
        &format!("from src.calc import add\n\n\n{helper}"),
    );
    r.write(
        "tests/test_calc.py",
        "from tests.helpers import check_sum\n\n\ndef test_add():\n    check_sum(1, 2, 3)\n",
    );
    r.write("tests/test_old.py", "def test_old():\n    pass\n");
    r.commit();
    let diff = |r: &Repo| {
        let (exit, report) = r.json(&[
            "scan",
            ".",
            "--diff",
            "main",
            "--format",
            "json",
            "--no-cache",
        ]);
        (exit, found(&report))
    };
    // A change that harms nothing: the old finding stays out.
    r.git(&["checkout", "-qb", "work"]);
    r.write(
        "src/calc.py",
        "def add(a, b):\n    total = a + b\n    return total\n",
    );
    assert_eq!(diff(&r), (0, vec![]));
    // It is counted, though.
    let o = r
        .command(&["scan", ".", "--diff", "main"])
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(
        text.contains("in files this change does not touch"),
        "{text}"
    );

    r.write("tests/helpers.py", "def check_sum(a, b, want):\n    pass\n");
    let (exit, all) = diff(&r);
    assert_eq!(exit, 1, "{all:?}");
    assert!(
        all.contains(&"assertionless_test:test_calc.py:4".to_string()),
        "{all:?}"
    );
    assert!(!all.iter().any(|f| f.contains("test_old.py")), "{all:?}");
}

/// A Kotlin file that ends in an annotation after a declaration made the
/// parser spin for ever. It is read, or reported, at once.
// @req(CP-73)
#[test]
fn no_unfinished_kotlin_file_stops_the_scan() {
    for (name, text) in [
        ("A.kt", "val r = f()\n@Test"),
        ("A.kt", "val r = f()\r\n@Test"),
        ("A.kt", "val r: Int\n@Test"),
        ("A.kt", "val r = f()\n@Test()"),
        ("A.kt", "val r = f()\n@a.b.Test"),
        ("A.kt", "class A {\n  val r = f()\n  @Test"),
        ("A.kt", "val r = f()\n@"),
        ("build.gradle.kts", "val r = f()\n@Test"),
        // These never did.
        ("A.kt", "val r = f()\n@Test\n"),
        ("A.kt", "val r = f()\n@Test fun a() {}"),
    ] {
        let r = Repo::new();
        r.write(name, text);
        let mut child = r
            .command(&["scan", ".", "--no-cache"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(30) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{name} {text:?}: still scanning");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

const CONFIG: &str = "[project]\nname = \"x\"\n\n[[requirements]]\nid = \"PAY-1\"\ntitle = \"adds\"\nfiles = [\"SRC\"]\ntests = []\nmin_assertions = 1\n";

/// `@req` maps the test it stands above wherever that is, and one above a
/// class maps every test in it.
// @req(CP-73)
#[test]
fn a_mapping_comment_is_read_wherever_a_comment_may_stand() {
    let py = |body: &str| {
        (
            "src/calc.py",
            "def add(a, b):\n    return a + b\n",
            "tests/test_a.py",
            format!("import unittest\nimport pytest\nfrom src.calc import add\n{body}"),
        )
    };
    let js = |body: &str| {
        (
            "src/calc.js",
            "exports.add = (a, b) => a + b;\n",
            "test/calc.test.js",
            format!("const {{ add }} = require(\"../src/calc\");\n{body}"),
        )
    };
    let java = |body: &str| {
        (
            "src/main/java/Calc.java",
            "class Calc { static int add(int a, int b) { return a + b; } }\n",
            "src/test/java/CalcTest.java",
            format!("import static org.junit.jupiter.api.Assertions.*;\n{body}"),
        )
    };
    for (name, (src, code, test, text), mapped) in [
        (
            "above a function",
            py("# @req(PAY-1)\ndef test_a():\n    assert add(1, 2) == 3\n"),
            1,
        ),
        (
            "above the first method",
            py(
                "class T(unittest.TestCase):\n    # @req(PAY-1)\n    def test_a(self):\n        self.assertEqual(add(1, 2), 3)\n",
            ),
            1,
        ),
        (
            "after a blank line",
            py(
                "class T(unittest.TestCase):\n\n    # @req(PAY-1)\n    def test_a(self):\n        self.assertEqual(add(1, 2), 3)\n",
            ),
            1,
        ),
        (
            "above a decorator",
            py(
                "class TestT:\n    # @req(PAY-1)\n    @pytest.mark.parametrize(\"a\", [1])\n    def test_a(self, a):\n        assert add(a, 2) == 3\n",
            ),
            1,
        ),
        (
            "in the body",
            py(
                "class T(unittest.TestCase):\n    def test_a(self):\n        # @req(PAY-1)\n        self.assertEqual(add(1, 2), 3)\n",
            ),
            1,
        ),
        (
            "above a class",
            py(
                "# @req(PAY-1)\nclass T(unittest.TestCase):\n    def test_a(self):\n        self.assertEqual(add(1, 2), 3)\n    def test_b(self):\n        self.assertEqual(add(2, 2), 4)\n",
            ),
            2,
        ),
        (
            "only the test it is above",
            py(
                "# @req(PAY-1)\ndef test_a():\n    assert add(1, 2) == 3\n\n\ndef test_b():\n    assert add(2, 2) == 4\n",
            ),
            1,
        ),
        (
            "no comment",
            py("def test_a():\n    assert add(1, 2) == 3\n"),
            0,
        ),
        (
            "above describe",
            js(
                "// @req(PAY-1)\ndescribe(\"calc\", () => { test(\"adds\", () => { expect(add(1, 2)).toBe(3); }); });\n",
            ),
            1,
        ),
        (
            "first in describe",
            js(
                "describe(\"calc\", () => {\n  // @req(PAY-1)\n  test(\"adds\", () => { expect(add(1, 2)).toBe(3); });\n});\n",
            ),
            1,
        ),
        (
            "above an annotation",
            java(
                "class CalcTest {\n  // @req(PAY-1)\n  @Test\n  void a() { assertEquals(3, Calc.add(1, 2)); }\n}\n",
            ),
            1,
        ),
        (
            "below an annotation",
            java(
                "class CalcTest {\n  @Test\n  // @req(PAY-1)\n  void a() { assertEquals(3, Calc.add(1, 2)); }\n}\n",
            ),
            1,
        ),
    ] {
        let r = Repo::new();
        r.write("codeproof.toml", &CONFIG.replace("SRC", src));
        r.write(src, code);
        r.write(test, &text);
        let (_, report) = r.json(&[
            "verify",
            ".",
            "--format",
            "json",
            "--no-cache",
            "--no-artifact",
        ]);
        let result = &report["requirements"][0];
        assert_eq!(
            result["matched_tests"].as_array().map(Vec::len),
            Some(mapped),
            "{name}: {result}"
        );
    }
}
