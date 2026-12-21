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

    let cond = "import pytest\n\npytestmark = pytest.mark.skipif(True, reason=\"x\")\n\ndef test_a():\n    assert f() == 1\n";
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
