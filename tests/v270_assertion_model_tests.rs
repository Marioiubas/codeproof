//! v0.27.0: one assertion model (CP-55).
//!
//! Every assertion API is read into the same check (equal, not equal,
//! truthy, falsy), and one rule decides whether it can fail. The same
//! self-comparison or constant is a tautology (CP004) in every language
//! and every spelling; a call compared with itself stays a real
//! repeatability check.

use codeproof::analyzer::analyze_source;
use codeproof::dataflow::assertion::{Check, Family, is_tautological, parse, truth};
use codeproof::language::Language;
use codeproof::model::{FileAnalysis, FindingKind};
use std::fs;
use std::process::Command;

fn analyze(path: &str, lang: Language, src: &str) -> FileAnalysis {
    analyze_source(path, lang, src).unwrap()
}

fn tautologies(a: &FileAnalysis) -> Vec<String> {
    a.findings
        .iter()
        .filter(|f| f.kind == FindingKind::TautologicalAssertion)
        .map(|f| f.message.clone())
        .collect()
}

/// Five families, at least five tautological spellings each, and the same
/// number of sound controls that must not be flagged.
const TABLE: &[(Family, &[&str], &[&str])] = &[
    (
        Family::Python,
        &[
            "assert x == x",
            "assert (x == x)",
            "assert x is x",
            "assert not False",
            "assert True",
            "self.assertEqual(x, x)",
            "self.assertIs(x, x)",
            "self.assertTrue(not None)",
            "self.assertFalse(x is not x)",
            "assert 1 == 1, \"msg\"",
        ],
        &[
            "assert x == y",
            "assert f() == f()",
            "assert not x",
            "self.assertEqual(add(1, 2), 3)",
            "self.assertTrue(x)",
        ],
    ),
    (
        Family::JavaScript,
        &[
            "expect(x).toBe(x)",
            "expect(x).toEqual(x)",
            "expect(true).toBe(true)",
            "expect(x).to.equal(x)",
            "expect(!false).toBeTruthy()",
            "assert.strictEqual(x, x)",
            "assert.deepEqual(x, x)",
            "assert(true)",
            "assert.ok(x === x)",
            "assert.isFalse(x !== x)",
        ],
        &[
            "expect(x).toBe(y)",
            "expect(f()).toBe(f())",
            "expect(x).not.toBe(y)",
            "expect(x).not.toBe(x)",
            "assert.strictEqual(add(1, 2), 3)",
            "assert(true === isValid(x))",
        ],
    ),
    (
        Family::Rust,
        &[
            "assert!(true)",
            "assert!(x == x)",
            "assert!(!false)",
            "assert_eq!(x, x)",
            "assert_eq!(x, x, \"msg {}\", y)",
            "debug_assert_eq!(x, x)",
            "assert_ne!(1, 2)",
            "assert!((x == x))",
        ],
        &[
            "assert!(x == y)",
            "assert_eq!(f(), f())",
            "assert_eq!(add(1, 2), 3)",
            "assert_ne!(x, y)",
            // Always fails, but is no tautology.
            "assert_ne!(1, 1)",
            "assert!(ok)",
        ],
    ),
    (
        Family::Java,
        &[
            "assertEquals(x, x)",
            "assertEquals(\"same\", x, x)",
            "assertEquals(x, x, \"msg\")",
            "assertTrue(true)",
            "assertTrue(\"msg\", x == x)",
            "assertFalse(x != x)",
            "assertSame(x, x)",
            "assertThat(x).isEqualTo(x)",
            "assertThat(x).as(\"d\").isEqualTo(x)",
            "assertThat(x, is(x))",
            "assertThat(true).isTrue()",
        ],
        &[
            "assertEquals(3, add(1, 2))",
            "assertEquals(\"msg\", 3, add(1, 2))",
            "assertEquals(1.0, x, 1.0)",
            "assertTrue(isValid(x))",
            "assertThat(f()).isEqualTo(f())",
        ],
    ),
    (
        Family::Go,
        &[
            "assert.Equal(t, x, x)",
            "require.Equal(t, x, x)",
            "assert.True(t, true)",
            "assert.False(t, false)",
            "assert.True(t, x == x)",
            "assert.EqualValues(t, x, x)",
            "assert.NotEqual(t, 1, 2)",
        ],
        &[
            "assert.Equal(t, 3, Add(1, 2))",
            "assert.Equal(t, f(), f())",
            "assert.True(t, ok)",
            "assert.False(t, x == y)",
            "require.NotEqual(t, x, y)",
        ],
    ),
];

// @req(CP-55)
#[test]
fn cp004_table_is_consistent_across_languages_and_apis() {
    for (family, taut, sound) in TABLE {
        assert!(taut.len() >= 5 && sound.len() >= 5, "{family:?}");
        for t in *taut {
            assert!(is_tautological(*family, t), "{family:?}: `{t}` not flagged");
        }
        for s in *sound {
            assert!(!is_tautological(*family, s), "{family:?}: `{s}` flagged");
        }
    }
}

// @req(CP-55)
#[test]
fn every_api_parses_to_the_same_check() {
    let want = Some(Check::Equal("x".into(), "y".into()));
    for (family, text) in [
        (Family::Python, "assert x == y"),
        (Family::Python, "self.assertEqual(x, y)"),
        (Family::JavaScript, "expect(x).toStrictEqual(y)"),
        (Family::JavaScript, "assert.deepStrictEqual(x, y)"),
        (Family::Rust, "assert_eq!(x, y)"),
        (Family::Java, "assertEquals(\"m\", x, y)"),
        (Family::Java, "assertThat(x).isEqualTo(y)"),
        (Family::Go, "assert.Equal(t, x, y)"),
    ] {
        let got = parse(family, text);
        if family == Family::Python && text.starts_with("assert ") {
            assert_eq!(got, Some(Check::Truthy("x == y".into())), "{text}");
        } else {
            assert_eq!(got, want, "{text}");
        }
    }
    assert_eq!(truth(Family::Python, "not (x is not x)"), Some(true));
    assert_eq!(truth(Family::JavaScript, "!(x === x)"), Some(false));
}

// @req(CP-55)
#[test]
fn analyzers_report_cp004_through_the_model() {
    let py = r#"
import unittest
from app import add
class T(unittest.TestCase):
    def test_self_eq(self):
        x = add(1, 2)
        self.assertEqual(x, x)
def test_not_false():
    add(1, 2)
    assert not False
def test_is():
    x = add(1, 2)
    assert x is x
def test_real():
    assert add(1, 2) == 3
"#;
    let a = analyze("tests/test_x.py", Language::Python, py);
    assert_eq!(tautologies(&a).len(), 3, "{:?}", a.findings);

    let js = r#"
test("strict", () => { const x = add(1, 2); assert.strictEqual(x, x); });
test("chai", () => { const x = add(1, 2); expect(x).to.equal(x); });
test("real", () => { assert.strictEqual(add(1, 2), 3); });
"#;
    let a = analyze("src/a.test.js", Language::JavaScript, js);
    assert_eq!(tautologies(&a).len(), 2, "{:?}", a.findings);

    let rs = r#"
#[test]
fn self_eq() { let x = add(1, 2); assert!(x == x); }
#[test]
fn real() { assert!(add(1, 2) == 3); }
"#;
    let a = analyze("tests/a.rs", Language::Rust, rs);
    assert_eq!(tautologies(&a).len(), 1, "{:?}", a.findings);

    let java = r#"
class ATest {
    @Test void msg() { int x = add(1, 2); assertEquals("same", x, x); }
    @Test void fluent() { int x = add(1, 2); assertThat(x).isEqualTo(x); }
    @Test void real() { assertEquals("sum", 3, add(1, 2)); }
}
"#;
    let a = analyze("src/test/java/ATest.java", Language::Java, java);
    assert_eq!(tautologies(&a).len(), 2, "{:?}", a.findings);

    let go = r#"
package add
import ("testing"; "github.com/stretchr/testify/assert")
func TestFalse(t *testing.T) { Add(1, 2); assert.False(t, false) }
func TestReal(t *testing.T) { assert.Equal(t, 3, Add(1, 2)) }
"#;
    let a = analyze("add_test.go", Language::Go, go);
    assert_eq!(tautologies(&a).len(), 1, "{:?}", a.findings);
}

fn scan(root: &std::path::Path) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never", "scan"])
        .arg(root)
        .args(["--format", "json", "--fail-on", "none"])
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

fn kinds_at(report: &serde_json::Value, file: &str) -> Vec<String> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["file"].as_str().is_some_and(|p| p.ends_with(file)))
        .map(|f| f["kind"].as_str().unwrap_or_default().to_string())
        .collect()
}

// @req(CP-55)
#[test]
fn a_library_method_named_like_a_helper_asserts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("test")).unwrap();
    fs::write(
        root.join("add.js"),
        "export function add(a, b) { return a + b; }\n",
    )
    .unwrap();
    fs::write(
        root.join("test/helpers.js"),
        "export function render(c) { const r = c; expect(r).toBeDefined(); return r; }\n",
    )
    .unwrap();
    fs::write(
        root.join("test/m.test.js"),
        r#"import ReactDOM from 'react-dom';
import { render } from './helpers';
import { add } from '../add';
test('no assertion at all', () => { ReactDOM.render(add(1, 2), null); });
test('through the helper', () => { render(add(1, 2)); });
"#,
    )
    .unwrap();
    let r = scan(root);
    let kinds = kinds_at(&r, "m.test.js");
    assert_eq!(
        kinds.iter().filter(|k| *k == "assertionless_test").count(),
        1,
        "{kinds:?}"
    );

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("app.py"), "def add(a, b):\n    return a + b\n").unwrap();
    fs::write(
        root.join("tests/conftest.py"),
        "def run(cmd):\n    r = cmd()\n    assert r == 0\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/test_x.py"),
        "import subprocess\nfrom app import add\nfrom conftest import run\n\ndef test_x():\n    add(1, 2)\n    subprocess.run([\"true\"])\n\ndef test_helper():\n    run(lambda: add(1, -1))\n",
    )
    .unwrap();
    let r = scan(root);
    let kinds = kinds_at(&r, "test_x.py");
    assert_eq!(
        kinds.iter().filter(|k| *k == "assertionless_test").count(),
        1,
        "{kinds:?}"
    );
}

// @req(CP-55)
#[test]
fn constant_python_asserts_are_tautologies_not_blind_spots() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("app.py"), "def add(a, b):\n    return a + b\n").unwrap();
    fs::write(
        root.join("tests/test_x.py"),
        "from app import add\n\ndef test_not():\n    add(1, 2)\n    assert not False\n\ndef test_cond():\n    add(1, 2)\n    assert (1 if True else 0)\n",
    )
    .unwrap();
    let r = scan(root);
    let kinds = kinds_at(&r, "test_x.py");
    // `assert not False`: CP004 and CP003, plus the discarded result.
    assert!(
        kinds.iter().any(|k| k == "tautological_assertion"),
        "{kinds:?}"
    );
    assert!(
        kinds.iter().any(|k| k == "ignored_production_return"),
        "{kinds:?}"
    );
    // A conditional of literals is local: CP009 sees it now.
    assert!(
        kinds.iter().any(|k| k == "disconnected_assertion"),
        "{kinds:?}"
    );
}

// @req(CP-55)
#[test]
fn literals_compare_by_value_and_fresh_objects_by_identity() {
    // Always fail, never "always pass".
    for (family, text) in [
        (Family::Python, "assert 1 != 1.0"),
        (Family::Python, "assert \"a\" != 'a'"),
        (Family::Python, "self.assertNotEqual(0, False)"),
        (Family::Rust, "assert_ne!(1e3, 1000.0)"),
        (Family::JavaScript, "assert.notEqual(1, '1')"),
        (Family::Python, "assert [] is []"),
        (Family::Python, "self.assertIs([], [])"),
        (Family::JavaScript, "expect({}).toBe({})"),
        (Family::JavaScript, "expect(new Foo()).toBe(new Foo())"),
        (Family::JavaScript, "expect(i++).toBe(i++)"),
        (Family::JavaScript, "assert.ok(NaN)"),
        (Family::Rust, "assert!(inf)"),
        (Family::JavaScript, "expect(p).resolves.toBe(p)"),
        (
            Family::Java,
            "assertThat(p).extracting(\"name\").isEqualTo(p)",
        ),
        (
            Family::Java,
            "assertEquals(s, s, Codec.decode(Codec.encode(s)))",
        ),
        (Family::Java, "assertEquals(1.0, EPS, EPS, \"m\")"),
    ] {
        assert!(
            !is_tautological(family, text),
            "{family:?}: `{text}` flagged"
        );
    }
    for (family, text) in [
        (Family::Python, "assert 0x10 == 16"),
        (Family::Rust, "assert_ne!(1, 2)"),
        (Family::Java, "assertEquals(MSG, x, x)"),
        (Family::Java, "assertEquals(x, x, 0.1, \"msg\")"),
        (
            Family::Rust,
            "assert_eq!(s as &'static str, s as &'static str)",
        ),
        (Family::Python, "assert (x == 1, \"msg\")"),
        (Family::Go, "assert.Equalf(t, x, x, \"m %d\", 1)"),
        (Family::JavaScript, "expect(x).to.be.true"),
    ] {
        if text == "expect(x).to.be.true" {
            assert!(!is_tautological(family, text));
            continue;
        }
        assert!(
            is_tautological(family, text),
            "{family:?}: `{text}` not flagged"
        );
    }
    assert!(is_tautological(
        Family::JavaScript,
        "expect(true).to.be.true"
    ));
}

// @req(CP-55)
#[test]
fn long_flat_chains_are_bounded() {
    let bangs = format!("assert!({}x)", "!".repeat(150_000));
    let ands = format!("assert!({}x)", "x && ".repeat(40_000));
    let start = std::time::Instant::now();
    assert!(!is_tautological(Family::Rust, &bangs));
    assert!(!is_tautological(Family::Rust, &ands));
    assert_eq!(truth(Family::JavaScript, &"!".repeat(10_000)), None);
    // Past the length cap the model declines rather than folds.
    let padded = format!("assert!(true || {})", "a + ".repeat(1_100) + "a");
    assert!(padded.len() > 4096);
    assert!(!is_tautological(Family::Rust, &padded));
    assert!(is_tautological(Family::Rust, "assert!(true || a + a)"));
    assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
}

// @req(CP-55)
#[test]
fn helpers_named_like_stdlib_modules_still_assert() {
    let py = r#"
from app import process
def test_q(queue):
    process(queue)
    queue.assert_drained()
"#;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("app.py"), "def process(q):\n    return q\n").unwrap();
    fs::write(
        root.join("tests/conftest.py"),
        "class QueueHelper:\n    def assert_drained(self):\n        assert self.n == 0\n",
    )
    .unwrap();
    fs::write(root.join("tests/test_q.py"), py).unwrap();
    // A stdlib-bound alias is still refused.
    fs::write(
        root.join("tests/test_sp.py"),
        "import subprocess as sp\nfrom subprocess import run\nfrom app import process\n\ndef assert_drained():\n    assert True\n\ndef test_sp():\n    process(1)\n    sp.run([\"true\"])\n\ndef test_run():\n    process(1)\n    run([\"true\"])\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/conftest2.py"),
        "def run(cmd):\n    assert cmd() == 0\n",
    )
    .unwrap();
    let r = scan(root);
    assert!(
        !kinds_at(&r, "test_q.py")
            .iter()
            .any(|k| k == "assertionless_test"),
        "{r}"
    );
    assert_eq!(
        kinds_at(&r, "test_sp.py")
            .iter()
            .filter(|k| *k == "assertionless_test")
            .count(),
        2,
        "{r}"
    );

    let js = r#"
class Harness { expectEmpty() { expect(this.size).toBe(0); } }
const queue = new Harness();
test("drains", () => { run(queue); queue.expectEmpty(); });
"#;
    let a = analyze("src/q.test.js", Language::JavaScript, js);
    assert!(
        !a.findings
            .iter()
            .any(|f| f.kind == FindingKind::AssertionlessTest),
        "{:?}",
        a.findings
    );

    let go = r#"
package add
import "testing"
type harness struct{ t *testing.T }
func (h *harness) checkLen(n int) { if n != 1 { h.t.Fatal("len") } }
func TestQ(t *testing.T) { queue := &harness{t: t}; queue.checkLen(Len()) }
"#;
    let a = analyze("q_test.go", Language::Go, go);
    assert!(
        !a.findings
            .iter()
            .any(|f| f.kind == FindingKind::AssertionlessTest),
        "{:?}",
        a.findings
    );
}

// @req(CP-55)
#[test]
fn path_aliases_and_test_utils_are_the_projects_own_helpers() {
    let src = r#"
import * as h from '@/test/helpers';
import utils from 'test-utils';
import { render } from '@testing-library/react';
test("alias", () => { h.expectOk(compute()); });
test("utils", () => { utils.expectOk(compute()); });
test("package render", () => { render(compute()); });
function expectOk(x) { expect(x).toBe(true); }
function render2(x) { expect(x).toBeDefined(); }
"#;
    let a = analyze("src/alias.test.js", Language::JavaScript, src);
    let flagged: Vec<&str> = a
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::AssertionlessTest)
        .map(|f| f.message.as_str())
        .collect();
    assert_eq!(flagged.len(), 1, "{flagged:?}");
    assert!(flagged[0].contains("package render"));
}

// @req(CP-55)
#[test]
fn ava_and_chai_property_assertions_count() {
    let src = r#"
import test from 'ava';
test("ava", t => { t.is(add(1, 2), 3); });
test("ava bare", t => { add(1, 2); t.pass(); });
test("chai", () => { expect(isOdd(1)).to.be.true; });
test("chai taut", () => { expect(isOdd(1)).to.equal(true); expect(true).to.be.true; });
"#;
    let a = analyze("src/ava.test.js", Language::JavaScript, src);
    let names = |kind: FindingKind| -> Vec<String> {
        a.findings
            .iter()
            .filter(|f| f.kind == kind)
            .map(|f| f.message.clone())
            .collect()
    };
    let cp003 = names(FindingKind::AssertionlessTest);
    assert_eq!(cp003.len(), 1, "{cp003:?}");
    assert!(cp003[0].contains("ava bare"));
    assert_eq!(names(FindingKind::TautologicalAssertion).len(), 1);
}

// @req(CP-55)
#[test]
fn folding_is_exact_on_boolean_operators_and_literals() {
    // `||` with one constant-true side and `&&` with one constant-false
    // side decide the whole expression.
    assert_eq!(truth(Family::Rust, "x || true"), Some(true));
    assert_eq!(truth(Family::Rust, "true || x"), Some(true));
    assert_eq!(truth(Family::Rust, "x && false"), Some(false));
    assert_eq!(truth(Family::Python, "False and x"), Some(false));
    assert_eq!(truth(Family::Rust, "x || false"), None);
    assert_eq!(truth(Family::Rust, "x && true"), None);
    assert!(is_tautological(Family::Rust, "assert!(!(x && false))"));
    assert!(!is_tautological(Family::Rust, "assert!(x && true)"));
    // Numbers and strings by their truth.
    assert_eq!(truth(Family::Python, "0"), Some(false));
    assert_eq!(truth(Family::Python, "0x0"), Some(false));
    assert_eq!(truth(Family::Python, "7"), Some(true));
    assert_eq!(truth(Family::Python, "\"\""), Some(false));
    assert_eq!(truth(Family::Python, "\"ab\""), Some(true));
    assert!(!is_tautological(Family::Python, "assert 0"));
    assert!(!is_tautological(Family::Python, "assert ''"));
    // Comparison operators are not split inside `<=`, `>=`, `==`, `!=`.
    assert!(!is_tautological(Family::Python, "assert x <= y"));
    assert!(!is_tautological(Family::Python, "assert x != x"));
    assert!(is_tautological(Family::Python, "assert x == x"));
    // `is not` is the negation of `is`.
    assert!(!is_tautological(Family::Python, "assert x is not x"));
    assert!(is_tautological(Family::Python, "assert x is x"));
    // `.not` in an expect chain negates.
    assert!(!is_tautological(
        Family::JavaScript,
        "expect(x).not.toEqual(x)"
    ));
    assert!(is_tautological(Family::JavaScript, "expect(x).toEqual(x)"));
}

// @req(CP-55)
#[test]
fn a_local_negated_constant_is_seen_by_dataflow() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("app.py"), "def add(a, b):\n    return a + b\n").unwrap();
    fs::write(
        root.join("tests/test_n.py"),
        "from app import add\n\ndef test_n():\n    total = add(1, 2)\n    ok = not False\n    assert ok\n",
    )
    .unwrap();
    let r = scan(root);
    let kinds = kinds_at(&r, "test_n.py");
    assert!(
        kinds.iter().any(|k| k == "disconnected_assertion"),
        "{kinds:?}"
    );
}
