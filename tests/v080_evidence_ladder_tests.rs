//! v0.8.0 evidence ladder: Verified requirements carry how strong their
//! evidence is (traced < tested < confirmed), and `min_evidence_level` turns
//! weak evidence into INCONCLUSIVE instead of PASS.

use codeproof::model::{EvidenceLevel, EvidenceStatus, Verdict};
use codeproof::verifier::{VerifyOptions, verify_project};
use std::fs;
use std::path::{Path, PathBuf};

fn opts(root: PathBuf) -> VerifyOptions {
    let mut o = VerifyOptions::for_path(root);
    o.write_artifact = false;
    o.run_mutation = false;
    o
}

/// A Python project whose test command passes without naming any test, so
/// only the suite's exit code is available as runtime evidence.
fn exit_code_only_project(dir: &Path, extra_config: &str) {
    fs::write(dir.join("calc.py"), "def add(a, b):\n    return a + b\n").unwrap();
    fs::write(
        dir.join("test_calc.py"),
        "from calc import add\n\n# @req(ADD-1)\ndef test_add():\n    assert add(1, 2) == 3\n",
    )
    .unwrap();
    fs::write(
        dir.join("codeproof.toml"),
        format!(
            "[project]\nname = \"calc\"\ntest_command = \"true\"\n{extra_config}\n\
             [[requirements]]\nid = \"ADD-1\"\ntitle = \"Addition\"\nfiles = [\"calc.py\"]\ntests = [\"ADD-1\"]\nmin_assertions = 1\n"
        ),
    )
    .unwrap();
}

// @req(CP-35)
#[test]
fn exit_code_only_evidence_is_traced() {
    let temp = tempfile::tempdir().unwrap();
    exit_code_only_project(temp.path(), "");
    let report = verify_project(&opts(temp.path().to_path_buf())).unwrap();
    let req = &report.requirements[0];
    assert_eq!(req.status, EvidenceStatus::Verified);
    assert_eq!(req.evidence_level, EvidenceLevel::Traced);
}

// @req(CP-35)
#[test]
fn min_evidence_level_makes_traced_inconclusive() {
    let temp = tempfile::tempdir().unwrap();
    exit_code_only_project(
        temp.path(),
        "[thresholds]\nmin_evidence_level = \"tested\"\n",
    );
    let report = verify_project(&opts(temp.path().to_path_buf())).unwrap();
    let req = &report.requirements[0];
    assert_eq!(req.status, EvidenceStatus::Inconclusive);
    assert_eq!(req.evidence_level, EvidenceLevel::None);
    assert!(
        req.reasons
            .iter()
            .any(|r| r.contains("below the required `tested`")),
        "{:?}",
        req.reasons
    );
    assert_eq!(report.verdict, Verdict::Inconclusive);
}

// @req(CP-35)
#[test]
fn passing_contract_on_per_test_evidence_is_confirmed_and_per_requirement_override_applies() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    exit_code_only_project(dir, "");
    // Print a libtest-style line naming the mapped test so it is observed.
    let cfg = fs::read_to_string(dir.join("codeproof.toml"))
        .unwrap()
        .replace(
            "test_command = \"true\"",
            "test_command = \"echo 'test test_add ... ok'\"",
        );
    let cfg = format!(
        "{cfg}\n[requirements.evidence]\nmin_level = \"confirmed\"\n\n\
         [[contracts]]\nname = \"adds\"\nrequirement_id = \"ADD-1\"\nkind = \"cli\"\n\
         command = \"echo 3\"\nexpected_exit_code = 0\nexpect_stdout_contains = \"3\"\n"
    );
    fs::write(dir.join("codeproof.toml"), &cfg).unwrap();

    // Without contracts the requirement is only `tested`, below its `confirmed` floor.
    let report = verify_project(&opts(dir.to_path_buf())).unwrap();
    let req = &report.requirements[0];
    assert_eq!(
        req.status,
        EvidenceStatus::Inconclusive,
        "{:?}",
        req.reasons
    );

    let mut o = opts(dir.to_path_buf());
    o.run_contracts = true;
    let report = verify_project(&o).unwrap();
    let req = &report.requirements[0];
    assert_eq!(req.status, EvidenceStatus::Verified, "{:?}", req.reasons);
    assert_eq!(req.evidence_level, EvidenceLevel::Confirmed);
}

// @req(CP-35)
#[test]
fn evidence_level_is_ordered_and_old_reports_default_to_none() {
    assert!(EvidenceLevel::None < EvidenceLevel::Traced);
    assert!(EvidenceLevel::Traced < EvidenceLevel::Tested);
    assert!(EvidenceLevel::Tested < EvidenceLevel::Confirmed);
    let old: codeproof::model::RequirementResult = serde_json::from_value(serde_json::json!({
        "id": "X", "title": "x", "criticality": "high", "status": "verified",
        "runtime_evidence": "passed", "matched_tests": [], "total_assertions": 1,
        "surviving_mutants": 0, "related_findings": 0, "reasons": []
    }))
    .unwrap();
    assert_eq!(old.evidence_level, EvidenceLevel::None);
}

// @req(CP-35)
#[test]
fn confirmed_is_not_called_proven_but_old_proven_still_loads() {
    // Empirical evidence must never be labelled as proof of correctness.
    assert_eq!(EvidenceLevel::Confirmed.label(), "confirmed");
    assert_eq!(
        serde_json::to_value(EvidenceLevel::Confirmed).unwrap(),
        serde_json::json!("confirmed")
    );
    let old: EvidenceLevel = serde_json::from_value(serde_json::json!("proven")).unwrap();
    assert_eq!(old, EvidenceLevel::Confirmed);
}

fn kinds(
    path: &str,
    lang: codeproof::language::Language,
    src: &str,
) -> Vec<codeproof::model::FindingKind> {
    codeproof::analyzer::analyze_source(path, lang, src)
        .unwrap()
        .findings
        .into_iter()
        .map(|f| f.kind)
        .collect()
}

// @req(CP-35)
#[test]
fn weak_oracle_flags_existence_only_tests_in_every_language() {
    use codeproof::language::Language::*;
    use codeproof::model::FindingKind::WeakOracle;
    let weak = [
        (
            "tests/a.rs",
            Rust,
            "#[test]\nfn parses() {\n    let r = parse(\"x\");\n    assert!(r.is_ok());\n}\n",
        ),
        (
            "test_a.py",
            Python,
            "def test_token():\n    tok = mint('a')\n    assert tok is not None\n",
        ),
        (
            "a.test.ts",
            TypeScript,
            "test('mints', () => {\n  const t = mint('a');\n  expect(t).toBeDefined();\n});\n",
        ),
        (
            "a_test.go",
            Go,
            "package a\nfunc TestMint(t *testing.T) {\n\ttok, err := Mint(\"a\")\n\trequire.NoError(t, err)\n\tassert.NotNil(t, tok)\n}\n",
        ),
    ];
    for (path, lang, src) in weak {
        assert!(
            kinds(path, lang, src).contains(&WeakOracle),
            "{path} should be CP015"
        );
    }
    let strong = [
        (
            "tests/a.rs",
            Rust,
            "#[test]\nfn parses() {\n    let r = parse(\"x\");\n    assert!(r.is_ok());\n    assert_eq!(r.unwrap().len(), 1);\n}\n",
        ),
        (
            "tests/b.rs",
            Rust,
            "#[test]\nfn parses() {\n    let r = parse(\"x\");\n    assert!(r.is_some() && r.unwrap() == 3);\n}\n",
        ),
        (
            "test_a.py",
            Python,
            "def test_token():\n    tok = mint('a')\n    assert tok is not None\n    assert tok.sub == 'a'\n",
        ),
        (
            "a.test.ts",
            TypeScript,
            "test('mints', () => {\n  const t = mint('a');\n  expect(t.sub).toBe('a');\n});\n",
        ),
        (
            "a_test.go",
            Go,
            "package a\nfunc TestMint(t *testing.T) {\n\ttok, err := Mint(\"a\")\n\trequire.NoError(t, err)\n\tassert.Equal(t, \"a\", tok.Sub)\n}\n",
        ),
    ];
    for (path, lang, src) in strong {
        assert!(
            !kinds(path, lang, src).contains(&WeakOracle),
            "{path} must not be CP015"
        );
    }
}

// @req(CP-35)
#[test]
fn python_interfaces_are_not_placeholders_but_real_stubs_are() {
    use codeproof::model::FindingKind::PlaceholderImpl;
    let src = "from abc import ABC, abstractmethod\nfrom typing import Protocol, overload\n\nclass Repo(ABC):\n    def save(self, x):\n        ...\n\nclass Sink(Protocol):\n    def write(self, b: bytes) -> int: ...\n\nclass Store:\n    @abstractmethod\n    def get(self, k):\n        raise NotImplementedError\n\n@overload\ndef f(x: int) -> int: ...\n\nclass Real:\n    def todo(self):\n        raise NotImplementedError\n";
    let n = kinds("app/repo.py", codeproof::language::Language::Python, src)
        .into_iter()
        .filter(|k| *k == PlaceholderImpl)
        .count();
    assert_eq!(n, 1, "only Real.todo is a placeholder");
}

// @req(CP-35)
#[test]
fn python_req_tag_in_comment_above_test_is_honoured() {
    let src = "import pytest\n\n# @req(AUTH-1)\n@pytest.mark.parametrize('x', [1])\ndef test_login(x):\n    assert login(x) == 'ok'\n\n# @req(UNRELATED)\n\ndef test_other():\n    assert other() == 2\n";
    let a = codeproof::analyzer::analyze_source(
        "tests/test_auth.py",
        codeproof::language::Language::Python,
        src,
    )
    .unwrap();
    let login = a.tests.iter().find(|t| t.name == "test_login").unwrap();
    assert_eq!(login.requirement_ids, vec!["AUTH-1".to_string()]);
    let other = a.tests.iter().find(|t| t.name == "test_other").unwrap();
    assert!(
        other.requirement_ids.is_empty(),
        "a comment separated by a blank line is not a tag"
    );
}

// @req(CP-35)
#[test]
fn supertest_and_should_chains_count_as_assertions() {
    use codeproof::model::FindingKind::AssertionlessTest;
    let src = "const request = require('supertest');\nit('responds', function (done) {\n  request(app)\n    .get('/user/1')\n    .expect('x-user-id', '1')\n    .expect(200, done);\n});\nit('has body', function () {\n  res.body.should.equal('ok');\n});\nit('does nothing', function () {\n  request(app).get('/');\n});\n";
    let n = kinds(
        "test/app.test.js",
        codeproof::language::Language::JavaScript,
        src,
    )
    .into_iter()
    .filter(|k| *k == AssertionlessTest)
    .count();
    assert_eq!(
        n, 1,
        "only the test without .expect/.should is assertionless"
    );
}
