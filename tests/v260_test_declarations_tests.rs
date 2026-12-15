//! v0.26.0: test declarations everywhere (CP-54).
//!
//! Every mainstream way of declaring, parameterising, focusing and skipping
//! a test is read as a test, so CP003 cannot be bypassed by syntax, and the
//! names `discover` writes map back to exactly those tests.

use codeproof::analyzer::analyze_source;
use codeproof::config::RequirementSpec;
use codeproof::language::Language;
use codeproof::matcher::test_matches;
use codeproof::model::{FileAnalysis, FindingKind, TestCase, TestKind};
use std::fs;
use std::process::Command;

fn analyze(path: &str, lang: Language, src: &str) -> FileAnalysis {
    analyze_source(path, lang, src).unwrap()
}

fn test_named<'a>(a: &'a FileAnalysis, name: &str) -> &'a TestCase {
    a.tests
        .iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| panic!("no test `{name}` in {:?}", a.tests))
}

fn count(a: &FileAnalysis, kind: FindingKind) -> usize {
    a.findings.iter().filter(|f| f.kind == kind).count()
}

fn flagged(a: &FileAnalysis, kind: FindingKind, name: &str) -> bool {
    a.findings
        .iter()
        .any(|f| f.kind == kind && f.message.contains(&format!("`{name}`")))
}

// @req(CP-54)
#[test]
fn js_tables_options_and_modifiers_declare_tests() {
    let src = r#"
test.each([[1, 2, 3]])("adds %i", (a, b, c) => { expect(add(a, b)).toBe(c); });
it.each`
  a    | b
  ${1} | ${2}
`("table without check", ({ a, b }) => { add(a, b); });
test.concurrent("concurrent check", async () => { expect(await load()).toBe(1); });
test.concurrent("concurrent bare", async () => { await load(); });
it.failing("known bug", () => { run(); });
test("vitest options", { timeout: 500 }, () => { expect(add(1, 1)).toBe(2); });
test("vitest options bare", { retry: 2 }, () => { run(); });
test("jest timeout", () => { expect(add(2, 2)).toBe(4); }, 5000);
"#;
    let a = analyze("src/a.test.ts", Language::TypeScript, src);
    assert_eq!(a.tests.len(), 8, "{:?}", a.tests);

    let table = test_named(&a, "adds %i");
    assert_eq!(table.kind, TestKind::Parameterised);
    assert_eq!(table.assertions, 1);
    // A row value passed on is not mocha's `done` callback.
    assert_eq!(test_named(&a, "table without check").assertions, 0);
    assert!(flagged(
        &a,
        FindingKind::AssertionlessTest,
        "table without check"
    ));
    assert_eq!(test_named(&a, "concurrent check").assertions, 1);
    assert!(flagged(
        &a,
        FindingKind::AssertionlessTest,
        "concurrent bare"
    ));
    assert!(flagged(&a, FindingKind::AssertionlessTest, "known bug"));
    // The body is the last function argument, not the options object.
    assert_eq!(test_named(&a, "vitest options").assertions, 1);
    assert!(flagged(
        &a,
        FindingKind::AssertionlessTest,
        "vitest options bare"
    ));
    assert_eq!(test_named(&a, "jest timeout").assertions, 1);
    assert_eq!(count(&a, FindingKind::AssertionlessTest), 4);
    assert!(a.tests.iter().all(|t| !t.skipped));

    // `.mts`/`.cts` are TypeScript.
    assert_eq!(
        Language::from_path(std::path::Path::new("x.test.mts")),
        Some(Language::TypeScript)
    );
    assert_eq!(
        Language::from_path(std::path::Path::new("x.test.cts")),
        Some(Language::TypeScript)
    );
}

// @req(CP-54)
#[test]
fn focused_tests_are_flagged_and_their_siblings_do_not_run() {
    let src = r#"
fit("charges", () => { expect(charge(1)).toBe(true); });
it("refunds", () => { expect(refund(1)).toBe(true); });
describe("other", () => { it("voids", () => { expect(voids(1)).toBe(true); }); });
"#;
    let a = analyze("src/f.test.js", Language::JavaScript, src);
    assert_eq!(count(&a, FindingKind::FocusedTest), 1);
    assert_eq!(test_named(&a, "charges").kind, TestKind::Focused);
    assert!(!test_named(&a, "charges").skipped);
    assert!(test_named(&a, "refunds").skipped);
    assert!(test_named(&a, "voids").skipped);

    // A focused suite: what is inside runs, what is outside does not.
    let src = r#"
describe.only("billing", () => {
  it("charges", () => { expect(charge(1)).toBe(true); });
  describe("nested", () => { it("caps", () => { expect(cap(9)).toBe(5); }); });
});
it("refunds", () => { expect(refund(1)).toBe(true); });
fdescribe("auth", () => { it("logs in", () => { expect(login()).toBe(true); }); });
"#;
    let a = analyze("src/g.test.ts", Language::TypeScript, src);
    assert_eq!(count(&a, FindingKind::FocusedTest), 2);
    assert!(!test_named(&a, "charges").skipped);
    assert!(!test_named(&a, "caps").skipped);
    assert!(!test_named(&a, "logs in").skipped);
    assert!(test_named(&a, "refunds").skipped);

    let src = r#"it.only.each([1, 2])("doubles %i", (n) => { expect(double(n)).toBe(n * 2); });
test.only("alone", () => { expect(one()).toBe(1); });"#;
    let a = analyze("src/h.test.ts", Language::TypeScript, src);
    assert_eq!(count(&a, FindingKind::FocusedTest), 2);
    assert_eq!(test_named(&a, "doubles %i").kind, TestKind::Focused);

    // Without focus nothing is skipped.
    let a = analyze(
        "src/i.test.ts",
        Language::TypeScript,
        r#"it("a", () => { expect(f()).toBe(1); }); it("b", () => { expect(g()).toBe(2); });"#,
    );
    assert_eq!(count(&a, FindingKind::FocusedTest), 0);
    assert!(a.tests.iter().all(|t| !t.skipped));
}

// @req(CP-54)
#[test]
fn skipped_suites_todos_and_skipped_tables_do_not_run() {
    let src = r#"
describe.skip("legacy", () => { it("old path", () => { run(); }); });
xdescribe("older", () => { it("older path", () => { run(); }); });
test.todo("refunds partially");
test.skip.each([1])("doubles %i", (n) => { expect(double(n)).toBe(2); });
xit("disabled", () => { run(); });
"#;
    let a = analyze("src/s.test.ts", Language::TypeScript, src);
    assert_eq!(a.tests.len(), 5, "{:?}", a.tests);
    assert!(a.tests.iter().all(|t| t.skipped), "{:?}", a.tests);
    // Tests in a skipped suite are not also reported as assertionless.
    assert_eq!(count(&a, FindingKind::AssertionlessTest), 0);
    assert_eq!(test_named(&a, "refunds partially").kind, TestKind::Todo);
    assert!(flagged(&a, FindingKind::SkippedTest, "refunds partially"));
    assert!(flagged(&a, FindingKind::SkippedTest, "doubles %i"));
    assert!(flagged(&a, FindingKind::SkippedTest, "disabled"));
    // Two suites, a todo, a skipped table and `xit`.
    assert_eq!(count(&a, FindingKind::SkippedTest), 5);
}

// @req(CP-54)
#[test]
fn js_assertions_count_only_when_they_are_checked() {
    let src = r#"
const assert = require("assert");
it("yoda", () => { assert(true === isValid("x")); });
it("literal", () => { assert(true); });
it("literal ok", () => { assert.ok(true, "always"); });
it("unawaited", () => { expect(load("a")).resolves.toEqual({ id: "a" }); });
it("unawaited rejects", async () => { expect(load("")).rejects.toThrow("e"); });
it("awaited", async () => { await expect(load("a")).resolves.toEqual({ id: "a" }); });
it("returned", () => { return expect(load("")).rejects.toThrow("e"); });
it("arrow body", () => expect(load("a")).resolves.toEqual({ id: "a" }));
it("all", async () => { await Promise.all([expect(load("a")).resolves.toBe(1)]); });
"#;
    let a = analyze("src/y.test.js", Language::JavaScript, src);
    assert_eq!(test_named(&a, "yoda").assertions, 1);
    assert!(!flagged(&a, FindingKind::TautologicalAssertion, "yoda"));
    assert!(flagged(&a, FindingKind::TautologicalAssertion, "literal"));
    assert!(flagged(
        &a,
        FindingKind::TautologicalAssertion,
        "literal ok"
    ));

    assert_eq!(test_named(&a, "unawaited").assertions, 0);
    assert!(flagged(&a, FindingKind::UnawaitedAssertion, "unawaited"));
    assert!(flagged(
        &a,
        FindingKind::UnawaitedAssertion,
        "unawaited rejects"
    ));
    // CP017 names the gap; CP003 does not report it a second time.
    assert!(!flagged(&a, FindingKind::AssertionlessTest, "unawaited"));
    for name in ["awaited", "returned", "arrow body", "all"] {
        assert_eq!(test_named(&a, name).assertions, 1, "{name}");
    }
    assert_eq!(count(&a, FindingKind::UnawaitedAssertion), 2);
}

// @req(CP-54)
#[test]
fn java_annotations_are_read_by_simple_name() {
    let src = r#"
class ParserTest {
  @ParameterizedTest
  @ValueSource(ints = {1, 2})
  void parses(int n) { int out = parser.parse(n); }

  @RepeatedTest(3)
  void stable() { assertTrue(service.healthy()); }

  @org.junit.jupiter.api.Test
  void qualified() { var out = service.run(); }

  @TestFactory
  Stream<DynamicTest> dynamic() {
    return Stream.of(1).map(n -> dynamicTest("x", () -> assertEquals(n, f(n))));
  }

  @Test(enabled = false)
  public void disabled() { assertEquals(1, f()); }

  @TestInstance(TestInstance.Lifecycle.PER_CLASS)
  void notATest() { helper(); }
}
"#;
    let a = analyze("src/test/java/ParserTest.java", Language::Java, src);
    assert_eq!(a.tests.len(), 5, "{:?}", a.tests);
    assert_eq!(test_named(&a, "parses").kind, TestKind::Parameterised);
    assert!(flagged(&a, FindingKind::AssertionlessTest, "parses"));
    assert_eq!(test_named(&a, "stable").assertions, 1);
    assert!(flagged(&a, FindingKind::AssertionlessTest, "qualified"));
    assert_eq!(test_named(&a, "dynamic").assertions, 1);
    assert!(test_named(&a, "disabled").skipped);
    assert!(flagged(&a, FindingKind::SkippedTest, "disabled"));
    assert_eq!(count(&a, FindingKind::AssertionlessTest), 2);
}

// @req(CP-54)
#[test]
fn rust_runners_and_property_macros_declare_tests() {
    let src = r#"
#[rstest]
#[case(2, 4)]
fn doubles(#[case] n: u32, #[case] want: u32) { assert_eq!(double(n), want); }

#[rstest]
#[case(1)]
fn doubles_bare(#[case] n: u32) { let _out = double(n); }

#[test_case(1 ; "one")]
fn halves(n: u32) { let _out = half(n); }

#[test_case(2 => 1 ; "two")]
fn halves_checked(n: u32) -> u32 { half(n) }

#[quickcheck]
fn rev_rev(xs: Vec<u32>) -> bool { rev(&rev(&xs)) == xs }

#[wasm_bindgen_test]
fn renders() { let _html = render(); }

#[tokio::test(flavor = "multi_thread")]
async fn fetches() { assert_eq!(fetch().await, 1); }

#[test]
#[cfg_attr(miri, ignore)]
fn slow() { assert_eq!(f(), 1); }

#[test]
#[cfg_attr(test, allow(dead_code))]
fn not_ignored() { assert_eq!(f(), 1); }

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn roundtrip(x in 0..10u32) { prop_assert_eq!(decode(encode(x)), x); }
    #[test]
    fn roundtrip_bare(x in 0..10u32) { let _e = encode(x); prop_assert!(true); }
    fn strategy_helper() -> u32 { 1 }
}

quickcheck! {
    fn prop_sorted(xs: Vec<u32>) -> bool { is_sorted(&sort(xs)) }
}
"#;
    let a = analyze("tests/runners.rs", Language::Rust, src);
    let names: Vec<&str> = a.tests.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(a.tests.len(), 12, "{names:?}");
    assert!(!names.contains(&"strategy_helper"));
    assert_eq!(test_named(&a, "doubles").kind, TestKind::Parameterised);
    assert_eq!(test_named(&a, "doubles").assertions, 1);
    assert!(flagged(&a, FindingKind::AssertionlessTest, "doubles_bare"));
    assert!(flagged(&a, FindingKind::AssertionlessTest, "halves"));
    // An expected result or a `bool` property is the oracle.
    assert_eq!(test_named(&a, "halves_checked").assertions, 1);
    assert_eq!(test_named(&a, "rev_rev").assertions, 1);
    assert!(flagged(&a, FindingKind::AssertionlessTest, "renders"));
    assert_eq!(test_named(&a, "fetches").assertions, 1);
    assert!(test_named(&a, "slow").skipped);
    assert!(flagged(&a, FindingKind::SkippedTest, "slow"));
    assert!(!test_named(&a, "not_ignored").skipped);
    assert_eq!(test_named(&a, "roundtrip").assertions, 1);
    // `prop_assert!(true)` checks nothing.
    assert!(flagged(
        &a,
        FindingKind::AssertionlessTest,
        "roundtrip_bare"
    ));
    assert_eq!(test_named(&a, "prop_sorted").assertions, 1);
    assert_eq!(count(&a, FindingKind::AssertionlessTest), 4);
    assert_eq!(count(&a, FindingKind::SkippedTest), 1);
}

// @req(CP-54)
#[test]
fn go_tests_assert_through_their_own_names() {
    let src = r#"package p

import (
	"testing"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
)

func TestRenamed(tt *testing.T) {
	if Add(1, 2) != 3 {
		tt.Errorf("bad sum")
	}
}

func TestSubtest(t *testing.T) {
	t.Run("small", func(st *testing.T) {
		if Add(1, 2) != 3 {
			st.Fatal("bad sum")
		}
	})
}

func TestObject(t *testing.T) {
	a := assert.New(t)
	a.Equal(3, Add(1, 2))
}

func TestRequireObject(t *testing.T) {
	r := require.New(t)
	r.Equal(4, Double(2))
}

func TestConstructorOnly(t *testing.T) {
	a := assert.New(t)
	_ = a
	sum := 1 + 2
	_ = sum
}

func TestTautology(t *testing.T) {
	a := assert.New(t)
	a.True(true)
}

func TestOtherName(t *testing.T) {
	if Add(1, 2) != 3 {
		other.Error("not the test")
	}
}
"#;
    let a = analyze("pkg/p_test.go", Language::Go, src);
    assert_eq!(a.tests.len(), 7);
    assert_eq!(test_named(&a, "TestRenamed").assertions, 1);
    assert_eq!(test_named(&a, "TestSubtest").assertions, 1);
    assert_eq!(test_named(&a, "TestObject").assertions, 1);
    assert_eq!(test_named(&a, "TestRequireObject").assertions, 1);
    assert_eq!(test_named(&a, "TestConstructorOnly").assertions, 0);
    assert!(flagged(
        &a,
        FindingKind::AssertionlessTest,
        "TestConstructorOnly"
    ));
    assert!(flagged(
        &a,
        FindingKind::TautologicalAssertion,
        "TestTautology"
    ));
    assert_eq!(test_named(&a, "TestOtherName").assertions, 0);
    assert_eq!(count(&a, FindingKind::AssertionlessTest), 3);
}

fn spec(tests: &[&str]) -> RequirementSpec {
    toml::from_str(&format!(
        "id = \"R-1\"\ntitle = \"t\"\nfiles = [\"src/x.ts\"]\ntests = [{}]\n",
        tests
            .iter()
            .map(|t| format!("{t:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
    .unwrap()
}

fn tc(file: &str, name: &str) -> TestCase {
    TestCase {
        name: name.to_string(),
        file: file.to_string(),
        line: 1,
        end_line: 1,
        assertions: 1,
        skipped: false,
        requirement_ids: vec![],
        kind: TestKind::Normal,
    }
}

// @req(CP-54)
#[test]
fn exact_names_match_before_paths_and_globs() {
    let dotted = tc("test/token.test.mjs", "splits a.b tokens");
    let starred = tc("test/token.test.mjs", "keeps *globs* whole");
    // Names with `.`, `/` or `*` were read as paths or globs.
    assert!(test_matches(&dotted, &spec(&["splits a.b tokens"])));
    assert!(test_matches(&starred, &spec(&["keeps *globs* whole"])));
    assert!(test_matches(
        &dotted,
        &spec(&["test/token.test.mjs::splits a.b tokens"])
    ));
    assert!(test_matches(
        &dotted,
        &spec(&["./test/token.test.mjs::splits a.b tokens"])
    ));
    // The file part must be the test's own file.
    assert!(!test_matches(
        &dotted,
        &spec(&["test/other.test.mjs::splits a.b tokens"])
    ));
    assert!(!test_matches(&dotted, &spec(&["splits a.b"])));
    // Paths and globs still work.
    assert!(test_matches(&dotted, &spec(&["test/"])));
    assert!(test_matches(&dotted, &spec(&["test/*.mjs"])));
    assert!(!test_matches(&dotted, &spec(&["src/"])));
}

// @req(CP-54)
#[test]
fn discover_write_then_verify_round_trips() {
    let node_ok = Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !node_ok {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("test")).unwrap();
    fs::write(
        root.join("src/token.mjs"),
        "export function splitToken(s) {\n  return s.split(\".\");\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("test/token.test.mjs"),
        r#"import { test } from "node:test";
import assert from "node:assert/strict";
import { splitToken } from "../src/token.mjs";

test("splits a.b tokens", () => {
  assert.deepEqual(splitToken("a.b"), ["a", "b"]);
});

test("keeps *globs* whole", () => {
  assert.deepEqual(splitToken("*"), ["*"]);
});
"#,
    )
    .unwrap();
    let bin = env!("CARGO_BIN_EXE_codeproof");
    let out = Command::new(bin)
        .args(["--color", "never", "discover"])
        .arg(root)
        .arg("--write")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let toml = fs::read_to_string(root.join("codeproof.toml")).unwrap();
    assert!(
        toml.contains("\"test/token.test.mjs::splits a.b tokens\""),
        "{toml}"
    );
    fs::write(
        root.join("codeproof.toml"),
        toml.replace(
            "# test_command = \"cargo test\"",
            "test_command = \"node --test --test-reporter=tap\"",
        ),
    )
    .unwrap();
    let out = Command::new(bin)
        .args(["--color", "never", "verify"])
        .arg(root)
        .args(["--no-artifact", "--format", "json"])
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let reqs = report["requirements"].as_array().unwrap();
    assert!(!reqs.is_empty());
    for r in reqs {
        // Every mapped requirement verifies on runtime evidence.
        assert_eq!(r["status"], "verified", "{r}");
        assert_eq!(r["evidence_level"], "tested", "{r}");
        assert_eq!(r["matched_tests"].as_array().map(Vec::len), Some(2), "{r}");
    }
    assert_eq!(report["verdict"], "pass");
    assert_eq!(out.status.code(), Some(0));
}
