//! 1.0.0-rc.1 audit closure, static analysis. Each test reproduces a
//! confirmed finding of the rc.1 audit against the analyzers and asserts
//! it is closed.

use codeproof::analyzer::analyze_source;
use codeproof::language::Language;
use codeproof::model::{FileAnalysis, FindingKind, TestCase};

fn analyze(path: &str, lang: Language, src: &str) -> FileAnalysis {
    analyze_source(path, lang, src).unwrap()
}

fn count(a: &FileAnalysis, kind: FindingKind) -> usize {
    a.findings.iter().filter(|f| f.kind == kind).count()
}

fn test_named<'a>(a: &'a FileAnalysis, name: &str) -> &'a TestCase {
    a.tests
        .iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| panic!("no test `{name}` in {:#?}", a.tests))
}

fn skipped_finding_for(a: &FileAnalysis, name: &str) -> bool {
    a.findings
        .iter()
        .any(|f| f.kind == FindingKind::SkippedTest && f.message.contains(&format!("`{name}`")))
}

/// Writes `files` into a temporary repository and analyses it.
fn analyze_repo_bytes(files: &[(&str, &[u8])]) -> Vec<FileAnalysis> {
    let dir = tempfile::tempdir().unwrap();
    for (path, src) in files {
        let p = dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, src).unwrap();
    }
    std::fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"p\"\n",
    )
    .unwrap();
    let (config, _) = codeproof::config::CodeProofConfig::load(dir.path(), None).unwrap();
    codeproof::analyzer::analyze_repo(dir.path(), &config)
        .unwrap()
        .1
}

// ---------------------------------------------------------------------
// S1. A file that is not valid UTF-8 is analysed, not dropped.
// ---------------------------------------------------------------------

// @req(CP-69)
#[test]
fn a_test_file_with_a_latin1_byte_is_still_analysed() {
    // `caf\xe9` is Latin-1: not valid UTF-8.
    let mut src: Vec<u8> = b"# caf".to_vec();
    src.push(0xe9);
    src.extend_from_slice(b"\nimport pytest\n\n@pytest.mark.skip(reason=\"later\")\ndef test_hidden():\n    assert compute() == 3\n\ndef test_empty():\n    compute()\n");
    let analyses = analyze_repo_bytes(&[("tests/test_latin.py", &src)]);
    let a = analyses
        .iter()
        .find(|a| a.path == "tests/test_latin.py")
        .expect("the non-UTF-8 file is analysed, not silently dropped");
    assert!(a.unanalyzed.is_none(), "{:?}", a.unanalyzed);
    assert!(test_named(a, "test_hidden").skipped);
    assert_eq!(count(a, FindingKind::SkippedTest), 1, "{:#?}", a.findings);
    assert_eq!(
        count(a, FindingKind::AssertionlessTest),
        1,
        "{:#?}",
        a.findings
    );
}

// @req(CP-69)
#[test]
fn a_production_file_with_a_latin1_byte_is_still_analysed() {
    let mut src: Vec<u8> = b"// r".to_vec();
    src.push(0xe9);
    src.extend_from_slice(b"sum\npub fn total() -> u32 {\n    todo!()\n}\n");
    let analyses = analyze_repo_bytes(&[("src/lib.rs", &src)]);
    let a = analyses
        .iter()
        .find(|a| a.path == "src/lib.rs")
        .expect("the non-UTF-8 file is analysed");
    assert_eq!(
        count(a, FindingKind::PlaceholderImpl),
        1,
        "{:#?}",
        a.findings
    );
}

// ---------------------------------------------------------------------
// S2. Class- and module-level skips skip every test inside.
// ---------------------------------------------------------------------

// @req(CP-69)
#[test]
fn python_skip_decorator_on_a_class_skips_its_tests() {
    let src = r#"import pytest
import unittest

@pytest.mark.skip(reason="flaky")
class TestPay:
    def test_a(self):
        assert pay(1) == 1

@unittest.skip("broken")
class PayTests(unittest.TestCase):
    def test_b(self):
        self.assertEqual(pay(1), 1)

@pytest.mark.skipif(sys.platform == "win32", reason="posix")
class TestPosix:
    def test_c(self):
        assert pay(1) == 1
"#;
    let a = analyze("tests/test_pay.py", Language::Python, src);
    assert!(test_named(&a, "test_a").skipped);
    assert!(test_named(&a, "test_b").skipped);
    assert!(skipped_finding_for(&a, "test_a"), "{:#?}", a.findings);
    assert!(skipped_finding_for(&a, "test_b"), "{:#?}", a.findings);
    // A conditional class skip guards an environment: not flagged.
    assert!(!test_named(&a, "test_c").skipped);
    assert!(!skipped_finding_for(&a, "test_c"));
}

// @req(CP-69)
#[test]
fn python_module_pytestmark_skip_skips_every_test() {
    let single = "import pytest\n\npytestmark = pytest.mark.skip(reason=\"wip\")\n\ndef test_a():\n    assert f() == 1\n\nclass TestB:\n    def test_b(self):\n        assert f() == 2\n";
    let a = analyze("tests/test_mod.py", Language::Python, single);
    assert!(test_named(&a, "test_a").skipped);
    assert!(test_named(&a, "test_b").skipped);
    assert_eq!(count(&a, FindingKind::SkippedTest), 2, "{:#?}", a.findings);

    let list = "import pytest\n\npytestmark = [pytest.mark.slow, pytest.mark.skip]\n\ndef test_a():\n    assert f() == 1\n";
    let a = analyze("tests/test_list.py", Language::Python, list);
    assert!(test_named(&a, "test_a").skipped);

    let cond = "import pytest\n\npytestmark = pytest.mark.skipif(ON_CI, reason=\"x\")\n\ndef test_a():\n    assert f() == 1\n";
    let a = analyze("tests/test_cond.py", Language::Python, cond);
    assert!(!test_named(&a, "test_a").skipped);
}

// @req(CP-69)
#[test]
fn junit_disabled_or_ignore_on_a_class_skips_its_tests() {
    let j5 = r#"import org.junit.jupiter.api.*;
@Disabled("flaky")
class PayTest {
    @Test
    void pays() { Assertions.assertEquals(1, pay(1)); }
}
"#;
    let a = analyze("src/test/java/PayTest.java", Language::Java, j5);
    assert!(test_named(&a, "pays").skipped);
    assert!(skipped_finding_for(&a, "pays"), "{:#?}", a.findings);

    let j4 = r#"import org.junit.*;
@Ignore
public class OldTest {
    @Test
    public void works() { Assert.assertEquals(1, pay(1)); }
}
"#;
    let a = analyze("src/test/java/OldTest.java", Language::Java, j4);
    assert!(test_named(&a, "works").skipped);
    assert!(skipped_finding_for(&a, "works"), "{:#?}", a.findings);
}

// @req(CP-69)
#[test]
fn kotlin_disabled_on_a_class_skips_its_tests() {
    let src = r#"import org.junit.jupiter.api.*

@Disabled("flaky")
class PayTest {
    @Test
    fun pays() {
        assertEquals(1, pay(1))
    }
}
"#;
    let a = analyze("src/test/kotlin/PayTest.kt", Language::Kotlin, src);
    assert!(test_named(&a, "pays").skipped, "{:#?}", a.tests);
    assert!(skipped_finding_for(&a, "pays"), "{:#?}", a.findings);
}

// @req(CP-69)
#[test]
fn nunit_and_mstest_ignore_on_a_class_skips_its_tests() {
    let nunit = r#"using NUnit.Framework;
[TestFixture]
[Ignore("flaky")]
public class PayTests {
    [Test]
    public void Pays() { Assert.AreEqual(1, Pay(1)); }
}
"#;
    let a = analyze("tests/PayTests.cs", Language::CSharp, nunit);
    assert!(test_named(&a, "Pays").skipped, "{:#?}", a.tests);
    assert!(skipped_finding_for(&a, "Pays"), "{:#?}", a.findings);

    let mstest = r#"using Microsoft.VisualStudio.TestTools.UnitTesting;
[TestClass]
[Ignore]
public class OldTests {
    [TestMethod]
    public void Works() { Assert.AreEqual(1, Pay(1)); }
}
"#;
    let a = analyze("tests/OldTests.cs", Language::CSharp, mstest);
    assert!(test_named(&a, "Works").skipped, "{:#?}", a.tests);
}

// ---------------------------------------------------------------------
// S3. Python in-body unconditional skips.
// ---------------------------------------------------------------------

// @req(CP-69)
#[test]
fn python_unconditional_skip_in_the_body_is_cp002() {
    let src = r#"import pytest
import unittest
from unittest import SkipTest

def test_pytest_skip():
    pytest.skip("not ready")
    assert f() == 1

class TestCaseSkips(unittest.TestCase):
    def test_skip_test(self):
        self.skipTest("later")
        self.assertEqual(f(), 1)

    def test_raise_skip(self):
        raise unittest.SkipTest("later")

def test_raise_bare_skip():
    raise SkipTest("later")

def test_raise_pytest_exception():
    raise pytest.skip.Exception("later")

def test_guarded():
    if sys.platform == "win32":
        pytest.skip("posix only")
    assert f() == 1
"#;
    let a = analyze("tests/test_skips.py", Language::Python, src);
    for name in [
        "test_pytest_skip",
        "test_skip_test",
        "test_raise_skip",
        "test_raise_bare_skip",
        "test_raise_pytest_exception",
    ] {
        assert!(test_named(&a, name).skipped, "{name}");
        assert!(skipped_finding_for(&a, name), "{name}: {:#?}", a.findings);
    }
    // A skip under `if` guards an environment.
    assert!(!test_named(&a, "test_guarded").skipped);
    assert!(!skipped_finding_for(&a, "test_guarded"));
}

// ---------------------------------------------------------------------
// S6. Tests named with the frameworks' default `test` prefix.
// ---------------------------------------------------------------------

// @req(CP-69)
#[test]
fn python_camel_case_and_bare_prefix_tests_are_recognised() {
    let src = r#"import unittest

class Pay(unittest.TestCase):
    def testPays(self):
        self.assertEqual(pay(1), 1)

    def testNothing(self):
        pay(1)

def testmodule():
    pay(2)
"#;
    let a = analyze("tests/test_pay.py", Language::Python, src);
    assert_eq!(test_named(&a, "testPays").assertions, 1);
    test_named(&a, "testNothing");
    test_named(&a, "testmodule");
    assert_eq!(
        count(&a, FindingKind::AssertionlessTest),
        2,
        "{:#?}",
        a.findings
    );

    // In production code a `test` prefix is not a test.
    let prod = "def testing_util():\n    return 1\n";
    let a = analyze("src/util.py", Language::Python, prod);
    assert!(a.tests.is_empty(), "{:#?}", a.tests);
}

// @req(CP-69)
#[test]
fn junit3_test_methods_in_a_test_case_subclass_are_tests() {
    let src = r#"import junit.framework.TestCase;
public class PayTest extends TestCase {
    public void testPays() { assertEquals(1, pay(1)); }
    public void testNothing() { pay(1); }
    public void testWith(int x) { pay(x); }
    private void testHelper() { pay(1); }
    public void setUp() { }
}
"#;
    let a = analyze("src/test/java/PayTest.java", Language::Java, src);
    assert_eq!(test_named(&a, "testPays").assertions, 1);
    test_named(&a, "testNothing");
    assert_eq!(a.tests.len(), 2, "{:#?}", a.tests);
    assert_eq!(
        count(&a, FindingKind::AssertionlessTest),
        1,
        "{:#?}",
        a.findings
    );

    // Outside a TestCase subclass a `test` method is not a JUnit 3 test.
    let plain = "public class Util {\n    public void testConnection() { open(); }\n}\n";
    let a = analyze("src/main/java/Util.java", Language::Java, plain);
    assert!(a.tests.is_empty(), "{:#?}", a.tests);
}

// ---------------------------------------------------------------------
// S5. Focused tests and unawaited assertions count against thresholds.
// ---------------------------------------------------------------------

fn verify_gates(files: &[(&str, &str)], thresholds: &str) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    for (path, src) in files {
        let p = dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, src).unwrap();
    }
    std::fs::write(
        dir.path().join("codeproof.toml"),
        format!("[project]\nname = \"p\"\ntest_command = \"true\"\n\n[thresholds]\n{thresholds}"),
    )
    .unwrap();
    let mut opts = codeproof::verifier::VerifyOptions::for_path(dir.path().to_path_buf());
    opts.write_artifact = false;
    let report = codeproof::verifier::verify_project(&opts).unwrap();
    report.threshold_failures
}

// @req(CP-69)
#[test]
fn a_focused_test_counts_against_max_skipped_tests() {
    let gates = verify_gates(
        &[
            ("src/f.js", "export function f() { return 1; }\n"),
            (
                "tests/a.test.js",
                "const { f } = require(\"../src/f\");\nit.only(\"a\", () => { expect(f()).toBe(1); });\nit(\"b\", () => { expect(f()).toBe(2); });\n",
            ),
        ],
        "max_skipped_tests = 0\nmax_weak_tests = 100\n",
    );
    assert!(
        gates.iter().any(|g| g.contains("skipped or focused test")),
        "{gates:#?}"
    );
}

// @req(CP-69)
#[test]
fn an_unawaited_assertion_counts_against_max_weak_tests() {
    let gates = verify_gates(
        &[
            ("src/f.js", "export function f() { return 1; }\n"),
            (
                "tests/b.test.js",
                "const { f } = require(\"../src/f\");\nit(\"c\", () => {\n  expect(Promise.resolve(f())).resolves.toBe(1);\n});\n",
            ),
        ],
        "max_skipped_tests = 100\nmax_weak_tests = 0\n",
    );
    assert!(
        gates.iter().any(|g| g.contains("weak/disconnected")),
        "{gates:#?}"
    );
}

// ---------------------------------------------------------------------
// S4. A helper whose only assertions are tautological asserts nothing.
// ---------------------------------------------------------------------

/// `real` calls a helper that asserts; `fake` calls one whose only
/// assertion is tautological. Only `fake` is assertionless.
fn helper_credit(path: &str, lang: Language, src: &str, real: &str, fake: &str) {
    let a = analyze(path, lang, src);
    assert!(
        test_named(&a, real).assertions >= 1,
        "{real}: {:#?}",
        a.tests
    );
    assert_eq!(test_named(&a, fake).assertions, 0, "{fake}: {:#?}", a.tests);
    assert!(
        a.findings
            .iter()
            .any(|f| f.kind == FindingKind::AssertionlessTest
                && f.message.contains(&format!("`{fake}`"))),
        "{fake}: {:#?}",
        a.findings
    );
}

// @req(CP-69)
#[test]
fn python_helper_with_only_tautological_asserts_gives_no_credit() {
    let src = r#"from app import total

def check_real(v):
    assert v == 3

def check_fake(v):
    assert v == v

def test_real():
    check_real(total())

def test_fake():
    check_fake(total())
"#;
    helper_credit(
        "tests/test_h.py",
        Language::Python,
        src,
        "test_real",
        "test_fake",
    );
}

// @req(CP-69)
#[test]
fn js_helper_with_only_tautological_expects_gives_no_credit() {
    let src = r#"const { total } = require("../src/app");

function checkReal(v) {
  expect(v).toEqual(3);
}

function checkFake(v) {
  expect(v).toEqual(v);
}

test("real", () => {
  checkReal(total());
});

test("fake", () => {
  checkFake(total());
});
"#;
    helper_credit("tests/h.test.js", Language::JavaScript, src, "real", "fake");
}

// @req(CP-69)
#[test]
fn go_helper_with_only_tautological_asserts_gives_no_credit() {
    let src = r#"package app

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func checkReal(t *testing.T, v int) {
	assert.Equal(t, 3, v)
}

func checkFake(t *testing.T, v int) {
	assert.Equal(t, v, v)
}

func TestReal(t *testing.T) {
	checkReal(t, Total())
}

func TestFake(t *testing.T) {
	checkFake(t, Total())
}
"#;
    helper_credit("app_test.go", Language::Go, src, "TestReal", "TestFake");
}

// @req(CP-69)
#[test]
fn java_helper_with_only_tautological_asserts_gives_no_credit() {
    let src = r#"import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertEquals;

class TotalTest {
    private void checkReal(int v) { assertEquals(3, v); }
    private void checkFake(int v) { assertEquals(v, v); }

    @Test
    void real() { checkReal(App.total()); }

    @Test
    void fake() { checkFake(App.total()); }
}
"#;
    helper_credit(
        "src/test/java/TotalTest.java",
        Language::Java,
        src,
        "real",
        "fake",
    );
}

// @req(CP-69)
#[test]
fn rust_helper_with_only_tautological_asserts_gives_no_credit() {
    let src = r#"use app::total;

fn check_real(v: u32) {
    assert_eq!(v, 3);
}

fn check_fake(v: u32) {
    assert_eq!(v, v);
}

#[test]
fn real() {
    check_real(total());
}

#[test]
fn fake() {
    check_fake(total());
}
"#;
    helper_credit("tests/total.rs", Language::Rust, src, "real", "fake");
}

// @req(CP-69)
#[test]
fn kotlin_helper_with_only_tautological_asserts_gives_no_credit() {
    let src = r#"import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class TotalTest {
    private fun checkReal(v: Int) {
        assertEquals(3, v)
    }

    private fun checkFake(v: Int) {
        assertEquals(v, v)
    }

    @Test
    fun real() {
        checkReal(total())
    }

    @Test
    fun fake() {
        checkFake(total())
    }
}
"#;
    helper_credit(
        "src/test/kotlin/TotalTest.kt",
        Language::Kotlin,
        src,
        "real",
        "fake",
    );
}

// @req(CP-69)
#[test]
fn csharp_helper_with_only_tautological_asserts_gives_no_credit() {
    let src = r#"using Xunit;

public class TotalTests {
    private void CheckReal(int v) { Assert.Equal(3, v); }
    private void CheckFake(int v) { Assert.Equal(v, v); }

    [Fact]
    public void Real() { CheckReal(App.Total()); }

    [Fact]
    public void Fake() { CheckFake(App.Total()); }
}
"#;
    helper_credit("tests/TotalTests.cs", Language::CSharp, src, "Real", "Fake");
}

// ---------------------------------------------------------------------
// S10. Out-of-line Rust test modules are test code; Go testdata is not
// analysed.
// ---------------------------------------------------------------------

// @req(CP-69)
#[test]
fn rust_out_of_line_cfg_test_modules_are_test_code() {
    let lib = "pub fn total() -> u32 { 3 }\n\n#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod support;\npub mod x;\n";
    let x = "pub fn y() -> u32 { 1 }\n\n#[cfg(test)]\nmod tests;\n";
    // Test helpers: a stub and a placeholder are fine in test code.
    let tests = "use super::*;\nuse crate::support::fake_clock;\n\n#[test]\nfn totals() {\n    assert_eq!(total(), fake_clock());\n}\n";
    let support =
        "pub fn fake_clock() -> u32 {\n    3\n}\n\npub fn unfinished() -> u32 {\n    todo!()\n}\n";
    let x_tests = "#[test]\nfn y_is_one() {\n    assert_eq!(super::y(), 1);\n}\n\nfn mock_server() -> u32 {\n    unimplemented!()\n}\n";
    let analyses = analyze_repo_bytes(&[
        (
            "Cargo.toml",
            b"[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", lib.as_bytes()),
        ("src/tests.rs", tests.as_bytes()),
        ("src/support/mod.rs", support.as_bytes()),
        ("src/x.rs", x.as_bytes()),
        ("src/x/tests.rs", x_tests.as_bytes()),
    ]);
    for path in ["src/tests.rs", "src/support/mod.rs", "src/x/tests.rs"] {
        let a = analyses.iter().find(|a| a.path == path).unwrap();
        assert!(a.is_test_file, "{path} is declared by `#[cfg(test)] mod`");
        assert_eq!(
            count(a, FindingKind::PlaceholderImpl),
            0,
            "{path}: {:#?}",
            a.findings
        );
        assert_eq!(
            count(a, FindingKind::MockedProduction),
            0,
            "{path}: {:#?}",
            a.findings
        );
    }
    for path in ["src/lib.rs", "src/x.rs"] {
        let a = analyses.iter().find(|a| a.path == path).unwrap();
        assert!(!a.is_test_file, "{path}");
    }
}

// @req(CP-69)
#[test]
fn go_testdata_directories_are_not_analysed() {
    let fixture = "package broken\n\nfunc Charge() int {\n\tpanic(\"not implemented\")\n}\n";
    let analyses = analyze_repo_bytes(&[
        ("go.mod", b"module example.com/p\n"),
        ("pay/testdata/broken.go", fixture.as_bytes()),
        (
            "pay/pay.go",
            b"package pay\n\nfunc Pay() int { return 1 }\n",
        ),
    ]);
    assert!(
        analyses.iter().all(|a| !a.path.contains("testdata")),
        "{:#?}",
        analyses.iter().map(|a| &a.path).collect::<Vec<_>>()
    );
    assert!(analyses.iter().any(|a| a.path == "pay/pay.go"));
}

// ---------------------------------------------------------------------
// S9. A test that fails explicitly has an oracle.
// ---------------------------------------------------------------------

fn no_cp003(a: &FileAnalysis, name: &str) {
    assert!(
        test_named(a, name).assertions >= 1,
        "{name}: {:#?}",
        a.tests
    );
    assert!(
        !a.findings
            .iter()
            .any(|f| f.kind == FindingKind::AssertionlessTest
                && f.message.contains(&format!("`{name}`"))),
        "{name}: {:#?}",
        a.findings
    );
}

// @req(CP-69)
#[test]
fn rust_panic_in_a_match_arm_or_let_else_is_an_oracle() {
    let src = r#"use app::parse;

#[test]
fn parses_a_number() {
    match parse("3") {
        Ok(3) => {}
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn parses_some() {
    let Some(v) = parse("3").ok() else {
        unreachable!("parse failed");
    };
    let _ = v;
}

#[test]
fn just_runs() {
    let _ = parse("3");
}
"#;
    let a = analyze("tests/parse.rs", Language::Rust, src);
    no_cp003(&a, "parses_a_number");
    no_cp003(&a, "parses_some");
    assert_eq!(test_named(&a, "just_runs").assertions, 0);
}

// @req(CP-69)
#[test]
fn junit4_expected_exception_is_an_oracle() {
    let src = r#"import org.junit.Test;
public class ParseTest {
    @Test(expected = NumberFormatException.class)
    public void rejectsLetters() {
        Parser.parse("x");
    }
}
"#;
    let a = analyze("src/test/java/ParseTest.java", Language::Java, src);
    no_cp003(&a, "rejectsLetters");
}

// @req(CP-69)
#[test]
fn python_raise_assertion_error_is_an_oracle() {
    let src = r#"from app import parse

def test_parse():
    if parse("3") != 3:
        raise AssertionError("bad parse")
"#;
    let a = analyze("tests/test_parse.py", Language::Python, src);
    no_cp003(&a, "test_parse");
}

// @req(CP-69)
#[test]
fn kotlin_throw_assertion_error_is_an_oracle() {
    let src = r#"import org.junit.jupiter.api.Test

class ParseTest {
    @Test
    fun parses() {
        if (parse("3") != 3) {
            throw AssertionError("bad parse")
        }
    }
}
"#;
    let a = analyze("src/test/kotlin/ParseTest.kt", Language::Kotlin, src);
    no_cp003(&a, "parses");
}

// @req(CP-69)
#[test]
fn js_throw_inside_an_if_is_an_oracle() {
    let src = r#"const { parse } = require("../src/parse");

test("parses", () => {
  if (parse("3") !== 3) {
    throw new Error("bad parse");
  }
});

test("always throws", () => {
  parse("3");
  throw new Error("boom");
});
"#;
    let a = analyze("tests/parse.test.js", Language::JavaScript, src);
    no_cp003(&a, "parses");
    assert_eq!(test_named(&a, "always throws").assertions, 0);
}

// ---------------------------------------------------------------------
// Release review of rc.1: F4 (a failure that cannot fail the test) and
// F6 (a production method named `test…`).
// ---------------------------------------------------------------------

// @req(CP-69)
#[test]
fn rust_panic_in_a_closure_or_thread_is_not_an_oracle() {
    let src = r#"use app::parse;

#[test]
fn swallowed_by_catch_unwind() {
    let _ = std::panic::catch_unwind(|| {
        if parse("3").is_err() {
            panic!("bad parse");
        }
    });
}

#[test]
fn lost_in_a_thread() {
    let _ = std::thread::spawn(|| {
        if parse("3").is_err() {
            panic!("bad parse");
        }
    });
}

#[test]
fn panics_in_the_test_itself() {
    if parse("3").is_err() {
        panic!("bad parse");
    }
}
"#;
    let a = analyze("tests/parse.rs", Language::Rust, src);
    assert_eq!(test_named(&a, "swallowed_by_catch_unwind").assertions, 0);
    assert_eq!(test_named(&a, "lost_in_a_thread").assertions, 0);
    no_cp003(&a, "panics_in_the_test_itself");
}

// @req(CP-69)
#[test]
fn js_throw_in_a_callback_is_not_an_oracle() {
    let src = r#"const { parse } = require("../src/parse");

test("throws inside a mock", () => {
  const cb = jest.fn(() => {
    if (parse("3") !== 3) {
      throw new Error("bad parse");
    }
  });
  parse("3", cb);
});

test("throws in the test", () => {
  if (parse("3") !== 3) {
    throw new Error("bad parse");
  }
});
"#;
    let a = analyze("tests/parse.test.js", Language::JavaScript, src);
    assert_eq!(test_named(&a, "throws inside a mock").assertions, 0);
    no_cp003(&a, "throws in the test");
}

// @req(CP-69)
#[test]
fn a_production_method_named_test_is_not_a_test() {
    let prod = r#"class TestReport:
    def testify(self):
        return 1

    def test_shape(self):
        return 2
"#;
    let a = analyze("src/report.py", Language::Python, prod);
    assert!(
        !a.tests.iter().any(|t| t.name == "testify"),
        "{:#?}",
        a.tests
    );
    // In a test file pytest collects both.
    let a = analyze("tests/test_report.py", Language::Python, prod);
    test_named(&a, "testify");
    test_named(&a, "test_shape");
}
