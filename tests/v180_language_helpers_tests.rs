//! v0.18: assertion helpers for Java, Python and JavaScript/TypeScript,
//! resolved within a file, across a package and through other helpers.

use codeproof::dataflow::helpers::{Share, package_scope};
use codeproof::language::Language;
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

fn test_names(root: &Path) -> Vec<String> {
    scan_only(root, None)
        .unwrap()
        .tests
        .into_iter()
        .map(|t| t.name)
        .collect()
}

// @req(CP-45)
#[test]
fn java_helpers_resolve_across_a_package_and_through_other_helpers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let t = "src/test/java/com/example";
    write(
        root,
        &format!("{t}/Checks.java"),
        "package com.example;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nclass Checks {\n  static void checkSum(int got, int want) { assertEquals(want, got); }\n  static void noop(int x) { System.out.println(x); }\n}\n",
    );
    write(
        root,
        &format!("{t}/CalcTest.java"),
        "package com.example;\nimport org.junit.jupiter.api.Test;\nclass CalcTest {\n  // Asserts through a helper that calls a helper in a sibling class.\n  private void addsUp(int a, int b) { Checks.checkSum(Calc.add(a, b), a + b); }\n  @Test void viaHelpers() { addsUp(1, 2); }\n  @Test void viaNonAssertingHelper() { Checks.noop(Calc.add(1, 2)); }\n  @Test void truthChain() { com.google.common.truth.Truth.assertThat(Calc.add(1, 2)).isEqualTo(3); }\n}\n",
    );
    // Another package cannot see `Checks`.
    write(
        root,
        "src/test/java/com/other/OtherTest.java",
        "package com.other;\nimport org.junit.jupiter.api.Test;\nclass OtherTest {\n  @Test void sameCall() { Checks.checkSum(1, 1); }\n}\n",
    );

    let found = flagged(root, FindingKind::AssertionlessTest);
    let calc = format!("{t}/CalcTest.java");
    assert!(
        !mentions(&found, &calc, "viaHelpers"),
        "a helper calling a sibling class's asserting helper asserts: {found:?}"
    );
    assert!(
        !mentions(&found, &calc, "truthChain"),
        "a Truth chain is an assertion: {found:?}"
    );
    assert!(
        mentions(&found, &calc, "viaNonAssertingHelper"),
        "a helper that does not assert is no assertion: {found:?}"
    );
    assert!(
        mentions(&found, "src/test/java/com/other/OtherTest.java", "sameCall"),
        "helpers do not leak across packages: {found:?}"
    );
    let calc_test = scan_only(root, None)
        .unwrap()
        .tests
        .into_iter()
        .find(|t| t.name == "truthChain")
        .unwrap();
    assert_eq!(calc_test.assertions, 1, "a fluent chain counts once");
}

// @req(CP-45)
#[test]
fn java_calls_to_void_methods_discard_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "src/main/java/com/example/Reader.java",
        "package com.example;\npublic class Reader {\n  public void skipValue() {}\n  public void open() {}\n  public int next() { return 1; }\n}\n",
    );
    // `open` is `void` here but returns a value in another class: still a
    // discarded return.
    write(
        root,
        "src/main/java/com/example/Door.java",
        "package com.example;\npublic class Door {\n  public boolean open() { return true; }\n}\n",
    );
    write(
        root,
        "src/test/java/com/example/ReaderTest.java",
        "package com.example;\nimport org.junit.jupiter.api.Test;\nclass ReaderTest {\n  @Test void drains() {\n    Reader r = new Reader();\n    r.skipValue();\n    r.open();\n    r.next();\n  }\n}\n",
    );

    let found = flagged(root, FindingKind::IgnoredProductionReturn);
    let file = "src/test/java/com/example/ReaderTest.java";
    assert!(
        !mentions(&found, file, "r.skipValue"),
        "a method declared void everywhere returns nothing: {found:?}"
    );
    assert!(
        mentions(&found, file, "r.open"),
        "a name declared with a return value anywhere stays flagged: {found:?}"
    );
    assert!(
        mentions(&found, file, "r.next"),
        "a discarded value is still flagged: {found:?}"
    );
}

// @req(CP-45)
#[test]
fn python_helpers_and_test_collection_follow_pytest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "app/core.py",
        "class App:\n    def test_client(self):\n        return object()\n\n\ndef add(a, b):\n    return a + b\n",
    );
    write(
        root,
        "tests/conftest.py",
        "import pytest\n\n\ndef check_sum(got, want):\n    assert got == want\n\n\n@pytest.fixture\ndef test_data():\n    yield [1, 2]\n",
    );
    write(
        root,
        "tests/test_core.py",
        "from app.core import add\n\n\ndef expect_adds(a, b):\n    check_sum(add(a, b), a + b)\n\n\ndef test_via_conftest_helper():\n    expect_adds(1, 2)\n\n\ndef test_no_assertion():\n    add(1, 2)\n",
    );
    // Another directory cannot see tests/conftest.py's helpers.
    write(
        root,
        "other/test_other.py",
        "def test_same_call():\n    check_sum(1, 1)\n",
    );

    let found = flagged(root, FindingKind::AssertionlessTest);
    assert!(
        !mentions(&found, "tests/test_core.py", "test_via_conftest_helper"),
        "a conftest helper reached through a local helper asserts: {found:?}"
    );
    assert!(
        mentions(&found, "tests/test_core.py", "test_no_assertion"),
        "positive control: {found:?}"
    );
    assert!(
        mentions(&found, "other/test_other.py", "test_same_call"),
        "helpers do not leak across directories: {found:?}"
    );
    let names = test_names(root);
    assert!(
        !names.iter().any(|n| n == "test_client"),
        "a method of a non-test class is not a test: {names:?}"
    );
    assert!(
        !names.iter().any(|n| n == "test_data"),
        "a fixture is not a test: {names:?}"
    );
}

// @req(CP-45)
#[test]
fn javascript_helpers_request_builders_and_shadowed_test_functions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "test/support/utils.js",
        "var assert = require('node:assert')\nexports.shouldHaveBody = function shouldHaveBody (res, body) { assert.strictEqual(res.text, body) }\n",
    );
    write(
        root,
        "test/app.js",
        "var request = require('supertest')\nvar utils = require('./support/utils')\nvar app = require('..')\n\nfunction checkHello (res) { utils.shouldHaveBody(res, 'hello') }\n\ndescribe('app', function () {\n  it('asserts through helpers', function () {\n    var res = app.get('/')\n    checkHello(res)\n  })\n  it('asserts on a stored request builder', function (done) {\n    var test = request(app).post('/')\n    test.set('Content-Type', 'text/plain')\n    test.expect(413, done)\n  })\n  it('has no assertion', function () {\n    app.get('/')\n  })\n})\n",
    );
    write(
        root,
        "test/format.js",
        "var request = require('supertest')\nvar app = require('..')\n\nfunction test (app) {\n  it('responds', function (done) {\n    request(app).get('/').expect(200, done)\n  })\n}\n\ndescribe('formats', function () {\n  test(app)\n})\n",
    );
    // A production file's helper is never shared.
    write(
        root,
        "lib/util.js",
        "var assert = require('node:assert')\nexports.ensure = function ensure (x) { assert(x) }\n",
    );
    write(
        root,
        "lib/util.test.js",
        "const app = require('./app')\ntest('calls a production function', () => {\n  ensure(app.ready)\n})\n",
    );

    let found = flagged(root, FindingKind::AssertionlessTest);
    assert!(
        !mentions(&found, "test/app.js", "asserts through helpers"),
        "a local helper calling a test-directory helper asserts: {found:?}"
    );
    assert!(
        !mentions(&found, "test/app.js", "stored request builder"),
        "`.expect` on a stored supertest builder asserts: {found:?}"
    );
    assert!(
        mentions(&found, "test/app.js", "has no assertion"),
        "positive control: {found:?}"
    );
    assert!(
        mentions(&found, "lib/util.test.js", "calls a production function"),
        "production helpers are not shared: {found:?}"
    );
    let names = test_names(root);
    assert!(
        names.iter().any(|n| n == "responds"),
        "the real test inside the local `test` function is found: {names:?}"
    );
    assert!(
        !names.iter().any(|n| n == "app"),
        "a call to a local function named `test` is not a test: {names:?}"
    );
}

// @req(CP-45)
#[test]
fn package_scopes_for_java_python_and_javascript() {
    assert_eq!(
        package_scope(Language::Java, "src/test/java/a/FooTest.java"),
        Some(("java:src/test/java/a".into(), Share::All))
    );
    assert_eq!(
        package_scope(Language::Java, "src/main/java/a/Foo.java"),
        Some(("java:src/main/java/a".into(), Share::Nothing))
    );
    assert_eq!(
        package_scope(Language::Python, "tests/conftest.py"),
        Some(("py:tests".into(), Share::All))
    );
    assert_eq!(
        package_scope(Language::Python, "pkg/module.py"),
        Some(("py:pkg".into(), Share::Nothing))
    );
    assert_eq!(
        package_scope(Language::JavaScript, "test/support/utils.js"),
        Some(("js:test".into(), Share::All))
    );
    assert_eq!(
        package_scope(Language::TypeScript, "src/util.ts"),
        Some(("js:src".into(), Share::Nothing))
    );
}
