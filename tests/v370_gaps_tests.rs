//! v0.37.0: the assertion model's known gaps, framework packs with skip
//! and focus vocabularies, and helper summaries beyond asserts (CP-65).
//!
//! Each fix comes with a near miss that must keep its old verdict.

use codeproof::analyzer::analyze_source;
use codeproof::language::Language;
use codeproof::model::{FileAnalysis, FindingKind};

fn analyze(path: &str, lang: Language, src: &str) -> FileAnalysis {
    analyze_source(path, lang, src).unwrap()
}

fn count(a: &FileAnalysis, kind: FindingKind) -> usize {
    a.findings.iter().filter(|f| f.kind == kind).count()
}

fn test_named<'a>(a: &'a FileAnalysis, name: &str) -> &'a codeproof::model::TestCase {
    a.tests
        .iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| panic!("no test `{name}` in {:?}", a.tests))
}

fn flagged(a: &FileAnalysis, kind: FindingKind, needle: &str) -> bool {
    a.findings
        .iter()
        .any(|f| f.kind == kind && f.message.contains(needle))
}

// ---------------------------------------------------------------------
// A. Go testify suites
// ---------------------------------------------------------------------

const GO_SUITE: &str = r#"package calc

import (
	"testing"

	"github.com/stretchr/testify/suite"
)

type CalcSuite struct {
	suite.Suite
	db *DB
}

func (s *CalcSuite) Load() {}

func (s *CalcSuite) TestEqual() {
	s.Equal(4, Add(2, 2))
}

func (s *CalcSuite) TestRequire() {
	s.Require().NoError(Do())
}

func (suite *CalcSuite) TestAssert() {
	suite.Assert().True(Ok())
}

func (s *CalcSuite) TestTautology() {
	s.Equal(1, 1)
}

func (s *CalcSuite) TestOnlyLoads() {
	s.Load()
}

func (s *CalcSuite) TestFailsThroughT() {
	if Add(1, 1) != 2 {
		s.T().Errorf("bad")
	}
}

func TestCalc(t *testing.T) {
	suite.Run(t, new(CalcSuite))
}
"#;

// @req(CP-65)
#[test]
fn go_testify_suite_methods_are_tests_and_assert_through_the_receiver() {
    let a = analyze("calc/calc_test.go", Language::Go, GO_SUITE);
    for name in [
        "TestEqual",
        "TestRequire",
        "TestAssert",
        "TestFailsThroughT",
    ] {
        assert!(
            test_named(&a, name).assertions >= 1,
            "{name}: {:?}",
            a.findings
        );
        assert!(
            !flagged(&a, FindingKind::AssertionlessTest, &format!("`{name}`")),
            "{name}: {:?}",
            a.findings
        );
    }
    // `suite.Run` hands the test to the suite: not assertionless, and its
    // result is not a discarded production return.
    assert!(test_named(&a, "TestCalc").assertions >= 1);
    assert!(!flagged(&a, FindingKind::AssertionlessTest, "`TestCalc`"));
    assert_eq!(
        count(&a, FindingKind::IgnoredProductionReturn),
        0,
        "{:?}",
        a.findings
    );
}

// @req(CP-65)
#[test]
fn go_suite_tautology_is_cp004_and_own_methods_are_not_assertions() {
    let a = analyze("calc/calc_test.go", Language::Go, GO_SUITE);
    assert!(
        flagged(&a, FindingKind::TautologicalAssertion, "s.Equal(1, 1)"),
        "{:?}",
        a.findings
    );
    assert!(flagged(
        &a,
        FindingKind::AssertionlessTest,
        "`TestTautology`"
    ));
    // Near miss: `s.Load()` is the suite's own method, not testify's.
    assert_eq!(test_named(&a, "TestOnlyLoads").assertions, 0);
    assert!(flagged(
        &a,
        FindingKind::AssertionlessTest,
        "`TestOnlyLoads`"
    ));
}

// @req(CP-65)
#[test]
fn go_equal_on_a_receiver_that_is_not_a_suite_is_not_an_assertion() {
    // Near miss: the same calls on a struct that does not embed
    // `suite.Suite` are not tests, and `x.Equal` there asserts nothing.
    let src = r#"package calc

import "testing"

type Other struct{ Suite int }

func (o *Other) TestNotASuite() {
	o.Equal(1, 1)
}

func TestPlain(t *testing.T) {
	o := &Other{}
	o.Equal(Add(1, 1), 2)
}
"#;
    let a = analyze("calc/other_test.go", Language::Go, src);
    assert!(
        a.tests.iter().all(|t| t.name != "TestNotASuite"),
        "{:?}",
        a.tests
    );
    assert_eq!(test_named(&a, "TestPlain").assertions, 0);
    assert_eq!(count(&a, FindingKind::TautologicalAssertion), 0);
}

// @req(CP-65)
#[test]
fn go_suite_declared_in_a_sibling_file_is_seen_through_the_package() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("calc");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("suite_test.go"),
        "package calc\n\nimport (\n\t\"testing\"\n\n\tts \"github.com/stretchr/testify/suite\"\n)\n\ntype CalcSuite struct {\n\tts.Suite\n}\n\nfunc TestCalc(t *testing.T) {\n\tts.Run(t, new(CalcSuite))\n}\n",
    )
    .unwrap();
    std::fs::write(
        pkg.join("add_test.go"),
        "package calc\n\nfunc (s *CalcSuite) TestAdd() {\n\ts.Equal(4, Add(2, 2))\n}\n\nfunc (s *CalcSuite) TestSame() {\n\ts.Require().Equal(2, 2)\n}\n",
    )
    .unwrap();
    std::fs::write(
        pkg.join("calc.go"),
        "package calc\n\nfunc Add(a, b int) int { return a + b }\n",
    )
    .unwrap();
    let config = codeproof::config::CodeProofConfig::default();
    let (_, analyses) = codeproof::analyzer::analyze_repo(dir.path(), &config).unwrap();
    let add = analyses
        .iter()
        .find(|a| a.path.ends_with("add_test.go"))
        .unwrap();
    assert!(
        test_named(add, "TestAdd").assertions >= 1,
        "{:?}",
        add.findings
    );
    assert!(
        flagged(
            add,
            FindingKind::TautologicalAssertion,
            "s.Require().Equal(2, 2)"
        ),
        "{:?}",
        add.findings
    );
}

// ---------------------------------------------------------------------
// A. chai should-style, destructured require, Boolean.TRUE
// ---------------------------------------------------------------------

// @req(CP-65)
#[test]
fn chai_should_style_counts_and_self_comparison_is_cp004() {
    let src = r#"
const { add } = require('../src/add');
require('chai').should();

describe('add', () => {
  it('call chain', () => {
    add(1, 2).should.equal(3);
  });
  it('property chain', () => {
    (add(1, 2) === 3).should.be.true;
  });
  it('self comparison', () => {
    const x = add(1, 2);
    x.should.equal(x);
  });
  it('negated near miss', () => {
    const x = add(1, 2);
    x.should.not.equal(4);
  });
  it('literal true', () => {
    true.should.be.true;
  });
});
"#;
    let a = analyze("test/add.test.js", Language::JavaScript, src);
    assert!(test_named(&a, "call chain").assertions >= 1);
    assert!(
        test_named(&a, "property chain").assertions >= 1,
        "{:?}",
        a.findings
    );
    assert!(test_named(&a, "negated near miss").assertions >= 1);
    assert!(flagged(
        &a,
        FindingKind::TautologicalAssertion,
        "x.should.equal(x)"
    ));
    assert!(flagged(
        &a,
        FindingKind::TautologicalAssertion,
        "true.should.be.true"
    ));
    assert_eq!(
        count(&a, FindingKind::TautologicalAssertion),
        2,
        "{:?}",
        a.findings
    );
    assert_eq!(
        count(&a, FindingKind::AssertionlessTest),
        2,
        "{:?}",
        a.findings
    );
}

// @req(CP-65)
#[test]
fn destructured_require_and_import_bind_assertions() {
    let src = r#"
const { equal, deepStrictEqual: same } = require('node:assert');
const { strict: assert } = require('assert');
const { expect: want } = require('chai');
const { add } = require('../src/add');

describe('add', () => {
  it('equal', () => { equal(add(1, 2), 3); });
  it('renamed', () => { same(add(1, 2), 3); });
  it('strict', () => { assert.equal(add(1, 2), 3); });
  it('chai renamed', () => { want(add(1, 2)).to.equal(3); });
  it('equal tautology', () => { const x = add(1, 2); equal(x, x); });
  it('chai tautology', () => { const x = add(1, 2); want(x).to.equal(x); });
});
"#;
    let a = analyze("test/add.test.js", Language::JavaScript, src);
    for name in ["equal", "renamed", "strict", "chai renamed"] {
        assert!(
            test_named(&a, name).assertions >= 1,
            "{name}: {:?}",
            a.findings
        );
    }
    assert!(
        flagged(&a, FindingKind::TautologicalAssertion, "`equal(x, x)`"),
        "{:?}",
        a.findings
    );
    assert!(flagged(
        &a,
        FindingKind::TautologicalAssertion,
        "want(x).to.equal(x)"
    ));
    let es = r#"
import { equal as eq } from 'node:assert/strict';
import { add } from '../src/add';
test('es import', () => { eq(add(1, 2), 3); });
"#;
    let a = analyze("test/add.test.ts", Language::TypeScript, es);
    assert!(
        test_named(&a, "es import").assertions >= 1,
        "{:?}",
        a.findings
    );
}

// @req(CP-65)
#[test]
fn destructuring_a_module_that_does_not_assert_binds_nothing() {
    // Near miss: `equal` from lodash is a comparison, not an assertion.
    let src = r#"
const { isEqual: equal } = require('lodash');
const { add } = require('../src/add');
it('compares', () => { equal(add(1, 2), 3); });
"#;
    let a = analyze("test/add.test.js", Language::JavaScript, src);
    assert_eq!(test_named(&a, "compares").assertions, 0);
    assert!(flagged(&a, FindingKind::AssertionlessTest, "`compares`"));
}

// @req(CP-65)
#[test]
fn boxed_boolean_constants_are_tautological_in_java_and_kotlin() {
    let java = r#"
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;
class BoolTest {
  @Test void t1() { assertTrue(Boolean.TRUE); }
  @Test void t2() { assertFalse(Boolean.FALSE); }
  @Test void control() { assertTrue(Calc.ok(Boolean.TRUE)); }
  @Test void wrong() { assertFalse(Boolean.TRUE); }
}
"#;
    let a = analyze("src/test/java/a/BoolTest.java", Language::Java, java);
    assert!(flagged(
        &a,
        FindingKind::TautologicalAssertion,
        "assertTrue(Boolean.TRUE)"
    ));
    assert!(flagged(
        &a,
        FindingKind::TautologicalAssertion,
        "assertFalse(Boolean.FALSE)"
    ));
    // Near misses: a call taking the constant, and an assertion that
    // always fails, are not tautologies.
    assert_eq!(
        count(&a, FindingKind::TautologicalAssertion),
        2,
        "{:?}",
        a.findings
    );
    assert!(test_named(&a, "control").assertions >= 1);
    let kotlin = r#"
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.*
class BoolTest {
  @Test fun t1() { assertTrue(java.lang.Boolean.TRUE) }
  @Test fun control() { assertTrue(Calc.ok()) }
}
"#;
    let a = analyze("src/test/kotlin/a/BoolTest.kt", Language::Kotlin, kotlin);
    assert!(flagged(
        &a,
        FindingKind::TautologicalAssertion,
        "assertTrue(java.lang.Boolean.TRUE)"
    ));
    assert_eq!(count(&a, FindingKind::TautologicalAssertion), 1);
}

// ---------------------------------------------------------------------
// B. Framework packs: skip and focus vocabularies
// ---------------------------------------------------------------------

/// Analyses `files` as a repository with `config` (a `codeproof.toml`).
fn analyze_repo(config: &str, files: &[(&str, &str)]) -> Vec<FileAnalysis> {
    let dir = tempfile::tempdir().unwrap();
    for (path, src) in files {
        let p = dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, src).unwrap();
    }
    std::fs::write(dir.path().join("codeproof.toml"), config).unwrap();
    let (config, _) = codeproof::config::CodeProofConfig::load(dir.path(), None).unwrap();
    codeproof::analyzer::analyze_repo(dir.path(), &config)
        .unwrap()
        .1
}

// @req(CP-65)
#[test]
fn built_in_skip_and_focus_names_come_from_the_packs() {
    for (family, name) in [
        ("javascript", "xit"),
        ("javascript", ".skip"),
        ("python", "pytest.mark.skip"),
        ("go", "Skip"),
        ("java", "Disabled"),
        ("kotlin", "Ignore"),
        ("csharp", "Explicit"),
        ("ruby", "pending"),
        ("rust", "ignore"),
    ] {
        assert!(codeproof::packs::is_skip(family, name), "{family} {name}");
    }
    for (family, name) in [
        ("javascript", "fit"),
        ("javascript", ".only"),
        ("ruby", "focus"),
    ] {
        assert!(codeproof::packs::is_focus(family, name), "{family} {name}");
    }
    // Near misses: the conditional forms stay out of the packs.
    assert!(!codeproof::packs::is_skip("python", "pytest.mark.skipif"));
    assert!(!codeproof::packs::is_skip("javascript", ".skipIf"));
    assert!(!codeproof::packs::is_skip("java", "DisabledOnOs"));
}

// @req(CP-65)
#[test]
fn built_in_skips_and_focus_keep_their_verdicts() {
    let js = r#"
const { add } = require('../src/add');
describe('a', () => {
  xit('skipped', () => { expect(add(1, 2)).toBe(3); });
  it.skip('skipped too', () => { expect(add(1, 2)).toBe(3); });
  it.only('focused', () => { expect(add(1, 2)).toBe(3); });
  it('other', () => { expect(add(1, 2)).toBe(3); });
});
"#;
    let a = analyze("test/a.test.js", Language::JavaScript, js);
    assert_eq!(count(&a, FindingKind::SkippedTest), 2, "{:?}", a.findings);
    assert_eq!(count(&a, FindingKind::FocusedTest), 1);
    assert!(test_named(&a, "other").skipped, "focus skips the others");
    let rust = "#[test]\n#[ignore = \"slow\"]\nfn slow() { assert_eq!(f(), 1); }\n#[test]\n#[cfg_attr(miri, ignore)]\nfn miri() { assert_eq!(f(), 1); }\n#[test]\n#[cfg_attr(test, derive(Debug))]\nfn runs() { assert_eq!(f(), 1); }\n";
    let a = analyze("tests/t.rs", Language::Rust, rust);
    assert_eq!(count(&a, FindingKind::SkippedTest), 1, "{:?}", a.findings);
    assert!(!test_named(&a, "miri").skipped, "an ordinary run has it");
    assert!(!test_named(&a, "runs").skipped);
    let cs = "using NUnit.Framework;\npublic class T {\n  [Test, Explicit]\n  public void A() { Assert.AreEqual(1, F()); }\n  [Test]\n  public void B() { Assert.AreEqual(1, F()); }\n}\n";
    let a = analyze("tests/T.cs", Language::CSharp, cs);
    assert!(test_named(&a, "A").skipped);
    assert!(!test_named(&a, "B").skipped);
}

// @req(CP-65)
#[test]
fn project_packs_add_skip_and_focus_names_without_code() {
    let config = "[project]\nname = \"p\"\n\n[[framework_pack]]\nname = \"house-js\"\nlanguage = \"javascript\"\nskips = [\"xscenario\", \".quarantine\"]\nfocus = [\"fscenario\", \".solo\"]\n\n[[framework_pack]]\nname = \"house-py\"\nlanguage = \"python\"\nskips = [\"quarantine\"]\n\n[[framework_pack]]\nname = \"house-java\"\nlanguage = \"java\"\nskips = [\"@Quarantined\"]\n";
    let js = r#"
const { add } = require('../src/add');
xscenario('parked', () => { expect(add(1, 2)).toBe(3); });
it.quarantine('flaky', () => { expect(add(1, 2)).toBe(3); });
it('runs', () => { expect(add(1, 2)).toBe(3); });
"#;
    let js_focus = r#"
const { add } = require('../src/add');
it.solo('only this', () => { expect(add(1, 2)).toBe(3); });
fscenario('this too', () => { expect(add(1, 2)).toBe(3); });
it('stops', () => { expect(add(1, 2)).toBe(3); });
"#;
    let py = "from app import add\n\n@quarantine\ndef test_parked():\n    assert add(1, 2) == 3\n\n@quarantine_if(True)\ndef test_conditional():\n    assert add(1, 2) == 3\n";
    let java = "import org.junit.jupiter.api.Test;\nclass ATest {\n  @Quarantined @Test void parked() { assertEquals(3, A.add(1, 2)); }\n  @Test void runs() { assertEquals(3, A.add(1, 2)); }\n}\n";
    let out = analyze_repo(
        config,
        &[
            ("test/a.test.js", js),
            ("test/b.test.js", js_focus),
            ("tests/test_a.py", py),
            ("src/test/java/ATest.java", java),
        ],
    );
    let file = |p: &str| out.iter().find(|a| a.path == p).unwrap();
    let a = file("test/a.test.js");
    assert!(test_named(a, "parked").skipped, "{:?}", a.tests);
    assert!(test_named(a, "flaky").skipped);
    assert!(!test_named(a, "runs").skipped);
    assert_eq!(count(a, FindingKind::SkippedTest), 2, "{:?}", a.findings);
    let b = file("test/b.test.js");
    assert_eq!(count(b, FindingKind::FocusedTest), 2, "{:?}", b.findings);
    assert!(test_named(b, "stops").skipped);
    let p = file("tests/test_a.py");
    assert!(test_named(p, "test_parked").skipped);
    // Near miss: a different decorator that only starts the same way.
    assert!(!test_named(p, "test_conditional").skipped);
    let j = file("src/test/java/ATest.java");
    assert!(test_named(j, "parked").skipped, "{:?}", j.tests);
    assert!(!test_named(j, "runs").skipped);
}

// @req(CP-65)
#[test]
fn project_markers_do_not_leak_into_other_projects_or_languages() {
    // The same names without the pack: ordinary calls and decorators.
    let js = r#"
const { add } = require('../src/add');
it.solo('only this', () => { expect(add(1, 2)).toBe(3); });
it('other', () => { expect(add(1, 2)).toBe(3); });
"#;
    let a = analyze("test/b.test.js", Language::JavaScript, js);
    assert_eq!(count(&a, FindingKind::FocusedTest), 0);
    assert!(a.tests.iter().all(|t| t.name != "only this"));
    // A JavaScript pack does not skip a Python test.
    let config = "[project]\nname = \"p\"\n\n[[framework_pack]]\nname = \"js\"\nlanguage = \"javascript\"\nskips = [\"quarantine\"]\n";
    let py = "from app import add\n\n@quarantine\ndef test_parked():\n    assert add(1, 2) == 3\n";
    let out = analyze_repo(config, &[("tests/test_a.py", py)]);
    assert!(!test_named(&out[0], "test_parked").skipped);
}

// @req(CP-65)
#[test]
fn pack_fields_are_checked_and_unknown_fields_refused() {
    let ok: codeproof::config::CodeProofConfig = toml::from_str(
        "[[framework_pack]]\nname = \"x\"\nlanguage = \"go\"\nskips = [\"Park\"]\nfocus = [\"FIt\"]\n",
    )
    .unwrap();
    assert_eq!(ok.framework_packs[0].skips, vec!["Park".to_string()]);
    assert_eq!(ok.framework_packs[0].focus, vec!["FIt".to_string()]);
    let bad = toml::from_str::<codeproof::config::CodeProofConfig>(
        "[[framework_pack]]\nname = \"x\"\nlanguage = \"go\"\nskip = [\"Park\"]\n",
    );
    assert!(bad.is_err(), "deny_unknown_fields: `skip` is not `skips`");
    let err = codeproof::packs::project_markers(&[codeproof::packs::FrameworkPack {
        name: "x".into(),
        language: "cobol".into(),
        assertions: Vec::new(),
        skips: vec!["Park".into()],
        focus: Vec::new(),
    }])
    .unwrap_err();
    assert!(err.contains("cobol"), "{err}");
}

// ---------------------------------------------------------------------
// C. Helper summaries: void, returns-receiver, throws
// ---------------------------------------------------------------------

// @req(CP-65)
#[test]
fn python_void_test_helper_call_discards_nothing() {
    let helpers = "def reset_db(db):\n    db.clear()\n\ndef make_user(name):\n    return {'name': name}\n\ndef chain(self):\n    return self\n";
    let test = "from .helpers import reset_db, make_user\n\ndef test_run():\n    reset_db(None)\n    make_user('a')\n    assert 1 == 1\n";
    let out = analyze_repo(
        "[project]\nname = \"p\"\n",
        &[("tests/helpers.py", helpers), ("tests/test_run.py", test)],
    );
    let a = out.iter().find(|a| a.path == "tests/test_run.py").unwrap();
    // `reset_db` returns nothing: no finding. Near miss: `make_user`
    // returns a value that the test drops.
    let ignored: Vec<_> = a
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::IgnoredProductionReturn)
        .map(|f| f.message.clone())
        .collect();
    assert!(
        ignored.iter().all(|m| !m.contains("reset_db")),
        "{ignored:?}"
    );
    assert!(
        ignored.iter().any(|m| m.contains("make_user")),
        "{ignored:?}"
    );
}

// @req(CP-65)
#[test]
fn python_void_name_imported_from_production_is_still_a_discarded_return() {
    // Near miss: a production `reset` shares its name with a void test
    // helper, but the test calls the production one.
    let helpers = "def reset(db):\n    db.clear()\n";
    let test = "from app import reset\n\ndef test_reset():\n    reset()\n    assert 1 == 1\n";
    let out = analyze_repo(
        "[project]\nname = \"p\"\n",
        &[("tests/helpers.py", helpers), ("tests/test_reset.py", test)],
    );
    let a = out
        .iter()
        .find(|a| a.path == "tests/test_reset.py")
        .unwrap();
    assert!(
        flagged(a, FindingKind::IgnoredProductionReturn, "reset"),
        "{:?}",
        a.findings
    );
}

// @req(CP-65)
#[test]
fn python_expected_exception_from_a_throwing_test_helper_is_disconnected() {
    let src = r#"
import pytest
from app import parse

def boom(msg):
    raise ValueError(msg)

def boom_twice():
    boom("again")

def maybe(x):
    if x:
        raise ValueError("x")

def loops():
    loops()

def test_only_the_helper_raises():
    with pytest.raises(ValueError):
        boom("no")

def test_through_another_helper():
    with pytest.raises(ValueError):
        boom_twice()

def test_production_raises():
    with pytest.raises(ValueError):
        parse("bad")

def test_conditional_helper():
    with pytest.raises(ValueError):
        maybe(1)

def test_recursive_helper():
    with pytest.raises(RecursionError):
        loops()
"#;
    let a = analyze("tests/test_parse.py", Language::Python, src);
    let disconnected: Vec<_> = a
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::DisconnectedAssertion)
        .map(|f| f.symbol.clone())
        .collect();
    assert!(
        disconnected.contains(&"test_only_the_helper_raises".to_string()),
        "{disconnected:?}"
    );
    assert!(
        disconnected.contains(&"test_through_another_helper".to_string()),
        "{disconnected:?}"
    );
    // Near misses: production code raises; a helper raises only on one
    // branch; a recursive helper's summary is unknown.
    assert_eq!(disconnected.len(), 2, "{:?}", a.findings);
}

// @req(CP-65)
#[test]
fn rust_returns_receiver_helper_keeps_the_receivers_origin() {
    let src = r#"
use crate::app::parse;

trait Tag {
    fn tagged(self) -> Self;
}

impl Tag for String {
    fn tagged(mut self) -> Self {
        self.push('!');
        self
    }
}

fn fresh(s: String) -> String {
    format!("{s}!")
}

#[test]
fn local_value_through_receiver_helper() {
    let t = String::from("a").tagged();
    assert_eq!(t, "a!");
}

#[test]
fn local_value_through_value_helper() {
    let t = fresh(String::from("a"));
    assert_eq!(t, "a!");
}

#[test]
fn production_value_through_receiver_helper() {
    let t = parse("a").tagged();
    assert_eq!(t, "a!");
}
"#;
    let a = analyze("tests/tag.rs", Language::Rust, src);
    let disconnected: Vec<_> = a
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::DisconnectedAssertion)
        .map(|f| f.symbol.clone())
        .collect();
    assert_eq!(
        disconnected,
        vec!["local_value_through_receiver_helper".to_string()],
        "{:?}",
        a.findings
    );
    // `tagged` takes its receiver by value: dropping what it returns is
    // still a discarded value, unlike a `&mut Self` builder.
    let drop = "use crate::app::parse;\ntrait Tag { fn tagged(self) -> Self; }\nimpl Tag for String { fn tagged(self) -> Self { self } }\nstruct B { n: u32 }\nimpl B { fn bump(&mut self) -> &mut Self { self.n += 1; self } }\n#[test]\nfn t() {\n    let mut b = B { n: parse(\"1\").len() as u32 };\n    b.bump();\n    parse(\"x\").tagged();\n    assert_eq!(b.n, 2);\n}\n";
    let a = analyze("tests/drop.rs", Language::Rust, drop);
    let ignored: Vec<_> = a
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::IgnoredProductionReturn)
        .map(|f| f.message.clone())
        .collect();
    assert!(ignored.iter().all(|m| !m.contains("bump")), "{ignored:?}");
}

// @req(CP-65)
#[test]
fn summaries_propagate_within_the_depth_bound_and_recursion_stays_unknown() {
    use codeproof::dataflow::helpers::{FileHelpers, SUMMARY_DEPTH};
    let mut h = FileHelpers::default();
    h.throws.insert("f0".into());
    // f1 → f0, f2 → f1, ...: a chain one longer than the bound.
    for i in 1..=SUMMARY_DEPTH + 1 {
        h.uncond_calls
            .entry(format!("f{i}"))
            .or_default()
            .insert(format!("f{}", i - 1));
    }
    // A cycle with no raise in it.
    h.uncond_calls
        .entry("a".into())
        .or_default()
        .insert("b".into());
    h.uncond_calls
        .entry("b".into())
        .or_default()
        .insert("a".into());
    h.resolve();
    // The documented bound (docs/DATA_FLOW_ANALYSIS.md).
    assert_eq!(SUMMARY_DEPTH, 8);
    assert!(h.always_raises(&format!("f{SUMMARY_DEPTH}")));
    assert!(!h.always_raises(&format!("f{}", SUMMARY_DEPTH + 1)));
    assert!(!h.always_raises("a") && !h.always_raises("b"));
    // Through another library's binding it is never the helper.
    assert!(h.always_raises("self.f0"));
    assert!(!h.always_raises("lib.f0"));
}

// @req(CP-65)
#[test]
fn an_aliased_testify_suite_run_hands_the_test_to_the_suite() {
    // Review fix: `tsuite.Run` under an aliased import is `suite.Run`.
    let src = r#"package m

import (
	"testing"

	tsuite "github.com/stretchr/testify/suite"
)

type AliasSuite struct{ tsuite.Suite }

func (s *AliasSuite) TestAdd() { s.Equal(3, Add(1, 2)) }

func TestAliasSuite(t *testing.T) { tsuite.Run(t, new(AliasSuite)) }

func TestNotASuite(t *testing.T) { other.Run(t, new(AliasSuite)) }
"#;
    let a = analyze("alias_test.go", Language::Go, src);
    let on = |kind: FindingKind, test: &str| {
        a.findings
            .iter()
            .any(|f| f.kind == kind && f.symbol == test)
    };
    assert!(
        !on(FindingKind::AssertionlessTest, "TestAliasSuite"),
        "{:?}",
        a.findings
    );
    assert!(
        !on(FindingKind::IgnoredProductionReturn, "TestAliasSuite"),
        "{:?}",
        a.findings
    );
    // Control: another package's `Run` does not run the suite.
    assert!(
        on(FindingKind::AssertionlessTest, "TestNotASuite"),
        "{:?}",
        a.findings
    );
}

// @req(CP-65)
#[test]
fn a_helper_that_raises_only_after_an_early_return_does_not_always_raise() {
    // Review fix: the raise depends on what production code returned, so
    // the expected exception is connected to production (no CP009).
    let src = r#"
import pytest
from app.config import load

def load_or_fail(path):
    cfg = load(path)
    if cfg["valid"]:
        return cfg
    raise ValueError("invalid config")

def always_fail(path):
    cfg = {"path": path}
    raise ValueError("no")

def test_rejects_yaml():
    with pytest.raises(ValueError):
        load_or_fail("settings.yaml")

def test_only_the_helper_raises():
    with pytest.raises(ValueError):
        always_fail("x")
"#;
    let a = analyze("tests/test_config.py", Language::Python, src);
    let disconnected: Vec<_> = a
        .findings
        .iter()
        .filter(|f| f.kind == FindingKind::DisconnectedAssertion)
        .map(|f| f.symbol.clone())
        .collect();
    assert!(
        !disconnected.iter().any(|t| t == "test_rejects_yaml"),
        "{disconnected:?}"
    );
    // Control: a helper that raises after straight-line code still does.
    assert!(
        disconnected
            .iter()
            .any(|t| t == "test_only_the_helper_raises"),
        "{disconnected:?}"
    );
}
