//! v0.22: conditional skips are environment guards, not disabled tests;
//! comparing a call with itself checks repeatability, not nothing; and a
//! JavaScript test that hands its `done` callback to the code under test
//! asserts that the code completes without error.

use codeproof::model::FindingKind;
use codeproof::verifier::scan_only;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Findings of `kind`, as (file, message).
fn flagged(root: &Path, kind: FindingKind) -> Vec<(String, String)> {
    scan_only(root, None)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.kind == kind)
        .map(|f| (f.file, f.message))
        .collect()
}

fn mentions(found: &[(String, String)], file: &str, needle: &str) -> bool {
    found.iter().any(|(f, m)| f == file && m.contains(needle))
}

// @req(CP-49)
#[test]
fn conditional_skips_are_not_skipped_tests_but_unconditional_ones_are() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "tests/test_skips.py",
        "import os\nimport sys\nimport unittest\n\nimport pytest\n\nfrom app import f\n\n\n@pytest.mark.skipif(os.name != \"nt\", reason=\"Windows only\")\ndef test_guarded_skipif():\n    assert f() == 1\n\n\n@pytest.mark.skip(reason=\"flaky\")\ndef test_always_skipped():\n    assert f() == 1\n\n\nclass TestCase(unittest.TestCase):\n    @unittest.skipIf(sys.version_info < (3, 9), \"needs 3.9\")\n    def test_guarded_skip_if(self):\n        self.assertEqual(f(), 1)\n\n    @unittest.skipUnless(sys.platform == \"linux\", \"linux only\")\n    def test_guarded_skip_unless(self):\n        self.assertEqual(f(), 1)\n\n    @unittest.skip(\"broken\")\n    def test_unittest_skipped(self):\n        self.assertEqual(f(), 1)\n",
    );
    write(root, "app.py", "def f():\n    return 1\n");
    write(root, "go.mod", "module example.com/m\n\ngo 1.22\n");
    write(root, "g/g.go", "package g\n\nfunc F() int { return 1 }\n");
    write(
        root,
        "g/g_test.go",
        "package g\n\nimport (\n\t\"runtime\"\n\t\"testing\"\n)\n\nfunc TestGuarded(t *testing.T) {\n\tif runtime.GOOS == \"windows\" {\n\t\tt.Skip(\"nm fails on windows\")\n\t}\n\tif F() != 1 {\n\t\tt.Fatal(\"bad\")\n\t}\n}\n\nfunc TestAlwaysSkipped(t *testing.T) {\n\tt.Skip(\"broken\")\n\tif F() != 1 {\n\t\tt.Fatal(\"bad\")\n\t}\n}\n",
    );
    write(
        root,
        "src/test/java/j/JTest.java",
        "package j;\n\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nimport org.junit.jupiter.api.Disabled;\nimport org.junit.jupiter.api.Test;\nimport org.junit.jupiter.api.condition.DisabledOnOs;\nimport org.junit.jupiter.api.condition.OS;\n\npublic class JTest {\n  @Test\n  @DisabledOnOs(OS.WINDOWS)\n  public void guarded() {\n    assertEquals(1, new J().f());\n  }\n\n  @Test\n  @Disabled(\"broken\")\n  public void alwaysSkipped() {\n    assertEquals(1, new J().f());\n  }\n}\n",
    );
    write(
        root,
        "src/main/java/j/J.java",
        "package j;\n\npublic class J {\n  public int f() {\n    return 1;\n  }\n}\n",
    );

    let found = flagged(root, FindingKind::SkippedTest);
    let py = "tests/test_skips.py";
    assert!(
        !mentions(&found, py, "`test_guarded_skipif`"),
        "skipif: {found:?}"
    );
    assert!(
        !mentions(&found, py, "`test_guarded_skip_if`"),
        "skipIf: {found:?}"
    );
    assert!(
        !mentions(&found, py, "`test_guarded_skip_unless`"),
        "skipUnless: {found:?}"
    );
    assert!(
        mentions(&found, py, "`test_always_skipped`"),
        "positive control: skip: {found:?}"
    );
    assert!(
        mentions(&found, py, "`test_unittest_skipped`"),
        "positive control: unittest.skip: {found:?}"
    );
    assert!(
        !mentions(&found, "g/g_test.go", "`TestGuarded`"),
        "skip inside if: {found:?}"
    );
    assert!(
        mentions(&found, "g/g_test.go", "`TestAlwaysSkipped`"),
        "positive control: top-level t.Skip: {found:?}"
    );
    let java = "src/test/java/j/JTest.java";
    assert!(
        !mentions(&found, java, "`guarded`"),
        "@DisabledOnOs: {found:?}"
    );
    assert!(
        mentions(&found, java, "`alwaysSkipped`"),
        "positive control: @Disabled: {found:?}"
    );
}

// @req(CP-49)
#[test]
fn comparing_a_call_with_itself_checks_repeatability() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "app.py", "def keys():\n    return [1]\n");
    write(
        root,
        "tests/test_repeat.py",
        "from app import keys\n\n\ndef test_reiterable():\n    k = keys()\n    assert list(k) == list(k)\n\n\ndef test_same_name():\n    k = keys()\n    assert k == k\n",
    );
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"r\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(root, "src/lib.rs", "pub fn f() -> u32 {\n    1\n}\n");
    write(
        root,
        "tests/repeat.rs",
        "use r::f;\n\n#[test]\nfn deterministic() {\n    assert_eq!(f(), f());\n}\n\n#[test]\nfn same_name() {\n    let a = f();\n    assert_eq!(a, a);\n}\n",
    );
    write(
        root,
        "lib/f.js",
        "function f() { return 1; }\nmodule.exports = { f };\n",
    );
    write(
        root,
        "test/repeat.test.js",
        "const { f } = require('../lib/f');\n\ntest('deterministic', () => {\n  expect(f()).toBe(f());\n});\n\ntest('same name', () => {\n  const a = f();\n  expect(a).toBe(a);\n});\n",
    );

    let found = flagged(root, FindingKind::TautologicalAssertion);
    assert!(
        !mentions(&found, "tests/test_repeat.py", "list(k) == list(k)"),
        "re-iteration: {found:?}"
    );
    assert!(
        mentions(&found, "tests/test_repeat.py", "k == k"),
        "positive control: same name: {found:?}"
    );
    assert!(
        !mentions(&found, "tests/repeat.rs", "`deterministic`"),
        "repeat call: {found:?}"
    );
    assert!(
        mentions(&found, "tests/repeat.rs", "`same_name`"),
        "positive control: same name: {found:?}"
    );
    assert!(
        !mentions(&found, "test/repeat.test.js", "expect(f())"),
        "repeat call: {found:?}"
    );
    assert!(
        mentions(&found, "test/repeat.test.js", "expect(a).toBe(a)"),
        "positive control: same name: {found:?}"
    );
}

// @req(CP-49)
#[test]
fn handing_done_to_the_code_under_test_is_a_completion_assertion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "lib/router.js",
        "function Router() {}\nRouter.prototype.handle = function (req, res, cb) { cb(); };\nmodule.exports = Router;\n",
    );
    write(
        root,
        "test/router.js",
        "var Router = require('../lib/router');\n\ndescribe('Router', function () {\n  it('hands done as an argument', function (done) {\n    new Router().handle({ url: '/' }, {}, done);\n  });\n\n  it('hands done in an object', function (done) {\n    new Router().handle({ url: '/' }, { end: done }, function () {});\n  });\n\n  it('calls done itself', function (done) {\n    new Router();\n    done();\n  });\n\n  it('hands done to a timer', function (done) {\n    new Router();\n    setTimeout(done, 1);\n  });\n});\n",
    );

    let found = flagged(root, FindingKind::AssertionlessTest);
    let file = "test/router.js";
    assert!(
        !mentions(&found, file, "hands done as an argument"),
        "handoff: {found:?}"
    );
    assert!(
        !mentions(&found, file, "hands done in an object"),
        "handoff in object: {found:?}"
    );
    assert!(
        mentions(&found, file, "calls done itself"),
        "positive control: direct call: {found:?}"
    );
    assert!(
        mentions(&found, file, "hands done to a timer"),
        "positive control: timer: {found:?}"
    );
}
