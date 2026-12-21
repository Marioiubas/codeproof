use codeproof::analyzer::analyze_source;
use codeproof::artifact::{
    AUTHENTICITY_ED25519_SIGNED, compute_canonical_proof_hash, generate_ed25519_keypair,
    verify_proof_artifact_with_key,
};
use codeproof::language::Language;
use codeproof::model::{
    ContractOutcome, CoverageAttribution, FindingKind, MutantStatus, Verdict, VerificationReport,
};
use codeproof::mutation::classify_execution;
use codeproof::runtime::load_runtime_coverage;
use codeproof::verifier::{VerifyOptions, verify_project};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_codeproof"))
}

// @req(CP-21)
#[test]
fn test_polyglot_dataflow_rust_python_and_mock_hiding_cp013() {
    let rust_bad_a = r#"
use crate::auth::verify_token;
#[test]
fn test_disconnected() {
    let x = 2 + 2;
    assert_eq!(x, 4);
}
"#;
    let ra = analyze_source("tests/r_a.rs", Language::Rust, rust_bad_a).unwrap();
    assert!(
        ra.findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion)
    );

    let rust_bad_b = r#"
use crate::auth::verify_token;
#[test]
fn test_ignored() {
    verify_token("expired");
    assert_eq!(1 + 1, 2);
}
"#;
    let rb = analyze_source("tests/r_b.rs", Language::Rust, rust_bad_b).unwrap();
    assert!(
        rb.findings
            .iter()
            .any(|f| f.kind == FindingKind::IgnoredProductionReturn)
    );

    let py_bad = r#"
from unittest.mock import patch
from app.billing import charge_card

@patch("app.billing.charge_card")
def test_only_mocked(mock_charge):
    out = charge_card(100)
    assert out is True
"#;
    let py = analyze_source("tests/test_billing.py", Language::Python, py_bad).unwrap();
    assert!(
        py.findings
            .iter()
            .any(|f| f.kind == FindingKind::CriticalBehaviorHiddenBehindMocks)
    );

    let ts_mock_only = r#"
import { chargeCard } from "../src/billing";
vi.mock("../src/billing");
test("mocked chargeCard only", () => {
    expect(chargeCard(100)).toBe(true);
});
"#;
    let ts_m = analyze_source("tests/billing.test.ts", Language::TypeScript, ts_mock_only).unwrap();
    assert!(
        ts_m.findings
            .iter()
            .any(|f| f.kind == FindingKind::CriticalBehaviorHiddenBehindMocks)
    );

    let ts_mixed_clean = r#"
import { chargeCard } from "../src/billing";
import { sendEmail } from "../src/email";
vi.mock("../src/email");
test("mocks collaborator while asserting real billing", () => {
    expect(chargeCard(100).charged).toBe(true);
});
"#;
    let ts_c = analyze_source(
        "tests/billing_ok.test.ts",
        Language::TypeScript,
        ts_mixed_clean,
    )
    .unwrap();
    assert!(ts_c.findings.is_empty());
}

// @req(CP-22)
#[test]
fn test_native_node_v8_coverage_directory_ingestion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cov_dir = root.join("v8_cov");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::create_dir_all(&cov_dir).unwrap();

    fs::write(
        root.join("src/math.mjs"),
        "export function clamp(x) {\n  if (x < 0) {\n    return 0;\n  }\n  return x;\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/math.test.mjs"),
        "import test from 'node:test';\nimport assert from 'node:assert/strict';\nimport { clamp } from '../src/math.mjs';\n// @req(M-01)\ntest('clamps positive only', () => {\n  assert.equal(clamp(5), 5);\n});\n",
    )
    .unwrap();

    let node_out = Command::new("node")
        .arg("--test")
        .arg("tests/math.test.mjs")
        .current_dir(root)
        .env("NODE_V8_COVERAGE", &cov_dir)
        .output()
        .expect("run node --test with NODE_V8_COVERAGE");
    assert!(
        node_out.status.success(),
        "node --test failed: {}",
        String::from_utf8_lossy(&node_out.stderr)
    );

    let loaded = load_runtime_coverage(root, &cov_dir).expect("parse NODE_V8_COVERAGE dir");
    assert_eq!(loaded.summary.source_format, "v8_json");
    assert_eq!(
        loaded.summary.attribution,
        CoverageAttribution::AggregateOnly
    );
    let math_cov = loaded
        .summary
        .files
        .iter()
        .find(|f| f.file == "src/math.mjs")
        .expect("src/math.mjs in V8 coverage");
    assert!(math_cov.executed_lines.contains(&5));
    assert!(math_cov.missed_lines.contains(&3));
    assert!(math_cov.branches_instrumented >= 2);
}

// @req(CP-23)
#[test]
fn test_coverage_guided_and_two_stage_fast_fail_mutation() {
    // 1. Failing test citing ENOENT text must classify as Killed, not InfraError
    let killed = classify_execution(
        false,
        false,
        false,
        101,
        "assertion failed: No such file or directory\ntest result: FAILED. 0 passed; 1 failed",
        "error: test failed, to rerun pass `--lib`\n",
    );
    assert_eq!(killed, MutantStatus::Killed);

    // 2. Real Cargo temp project with PerTest coverage edge:
    //    `max_mutants = 1` must prioritize covered `lib.rs` line over uncovered helper,
    //    and two-stage fast-fail must kill it via `tests_alpha` (`fast_fail_kills >= 1`).
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("coverage")).unwrap();

    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"ff_demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.rs"),
        r#"pub fn untested_first(a: i32, b: i32) -> i32 {
    a + b
}

pub fn covered_second(x: i32) -> bool {
    x > 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_covered_test() {
        assert!(covered_second(20));
        assert!(!covered_second(10));
    }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("coverage/per-test.json"),
        r#"{
  "attribution": "per_test",
  "tests": [
    {
      "requirement_id": "CORE-01",
      "test_name": "fast_covered_test",
      "test_file": "src/lib.rs",
      "files": [
        {
          "file": "src/lib.rs",
          "lines_instrumented": 6,
          "executed_lines": [5, 6, 7],
          "missed_lines": [1, 2, 3],
          "branches_instrumented": 0,
          "branches_executed": 0,
          "missed_branch_lines": []
        }
      ]
    }
  ]
}"#,
    )
    .unwrap();
    fs::write(
        root.join("codeproof.toml"),
        r#"[project]
name = "ff-demo"
test_command = "cargo test"

[[requirements]]
id = "CORE-01"
title = "Boundary check"
files = ["src/lib.rs"]
tests = ["fast_covered_test"]
min_assertions = 2
"#,
    )
    .unwrap();

    let mut opts = VerifyOptions::for_path(root.to_path_buf());
    opts.run_mutation = true;
    opts.max_mutants = 1;
    opts.jobs = 1;
    opts.use_cache = false;
    opts.write_artifact = false;
    opts.coverage_path = Some(PathBuf::from("coverage/per-test.json"));

    let report = verify_project(&opts).expect("coverage-guided fast-fail verify");
    assert_eq!(report.verdict, Verdict::Pass);
    let mut_summary = report.mutation.as_ref().expect("mutation summary");
    assert!(mut_summary.coverage_guided);
    assert_eq!(mut_summary.prioritized_covered_candidates, 1);
    assert_eq!(mut_summary.killed, 1);
    assert_eq!(mut_summary.survived, 0);
    assert_eq!(mut_summary.infra_errors, 0);
    assert_eq!(mut_summary.fast_fail_kills, 1);
    assert!(mut_summary.eligible_candidates >= 2);
}

// @req(CP-24)
#[test]
fn test_cli_and_sqlite_behavioral_contract_adapters() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::create_dir_all(root.join("data")).unwrap();

    // Create a real SQLite database via sqlite3 CLI
    let db_file = root.join("data/app.db");
    let setup = Command::new("sqlite3")
        .arg(&db_file)
        .arg("CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT, active INTEGER); INSERT INTO users VALUES (1, 'alice@example.com', 1);")
        .output()
        .expect("create sqlite db");
    assert!(setup.status.success());

    // Also create a DB outside root to test workspace confinement
    let outside_dir = tempfile::tempdir().unwrap();
    let outside_db = outside_dir.path().join("secret.db");
    let _ = Command::new("sqlite3")
        .arg(&outside_db)
        .arg("CREATE TABLE t(x INT);")
        .output()
        .expect("create outside sqlite db");

    fs::write(root.join("src/app.rs"), "pub fn ok() -> bool { true }\n").unwrap();
    fs::write(
        root.join("tests/app_test.rs"),
        "// @req(CONTRACT-01)\n#[test]\nfn ok_test() { assert!(crate::ok()); }\n",
    )
    .unwrap();
    fs::write(
        root.join("codeproof.toml"),
        r#"[project]
name = "cli-sqlite-contracts"
test_command = "true"

[[contracts]]
name = "cli prints json version"
requirement_id = "CONTRACT-01"
kind = "cli"
command = "printf '{\"status\":\"ready\",\"count\":2}'"
expected_exit_code = 0
expect_stdout_contains = "ready"
[contracts.expect_json_fields]
status = "ready"
count = 2

[[contracts]]
name = "sqlite active user check"
requirement_id = "CONTRACT-01"
kind = "sqlite"
db_path = "data/app.db"
query = "SELECT id, email, active FROM users WHERE active = 1;"
expect_row_count = 1
[contracts.expect_json_fields]
email = "alice@example.com"
active = 1

[[requirements]]
id = "CONTRACT-01"
title = "CLI and SQLite invariants hold"
files = ["src/app.rs"]
tests = ["CONTRACT-01"]
min_assertions = 1
[requirements.evidence]
require_contracts = true
"#,
    )
    .unwrap();

    let mut opts = VerifyOptions::for_path(root.to_path_buf());
    opts.write_artifact = false;
    opts.run_contracts = true;

    let report = verify_project(&opts).expect("verify CLI + SQLite contracts");
    assert_eq!(report.verdict, Verdict::Pass);
    assert_eq!(report.contract_results.len(), 2);
    assert_eq!(report.contract_results[0].outcome, ContractOutcome::Passed);
    assert_eq!(report.contract_results[1].outcome, ContractOutcome::Passed);

    // Ensure SQLite path traversal outside workspace root is rejected
    let escape_rel = format!("../{}", outside_db.file_name().unwrap().to_string_lossy());
    fs::write(
        root.join("codeproof.toml"),
        format!(
            r#"[project]
name = "escape-check"
test_command = "true"

[[contracts]]
name = "escape attempt"
requirement_id = "CONTRACT-01"
kind = "sqlite"
db_path = "{}"
query = "SELECT 1;"
"#,
            // A TOML basic string: a Windows path's `\` must be escaped.
            outside_db.display().to_string().replace('\\', "\\\\")
        ),
    )
    .unwrap();
    let _ = escape_rel;
    let escape_rep = verify_project(&opts).expect("verify escape refusal");
    assert_eq!(escape_rep.verdict, Verdict::Fail);
    assert_eq!(
        escape_rep.contract_results[0].outcome,
        ContractOutcome::Error
    );
    assert!(
        escape_rep.contract_results[0]
            .message
            .contains("outside workspace root")
    );
}

// @req(CP-25)
#[test]
fn test_ed25519_keygen_signing_and_tamper_rehash_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let keys_dir = tempfile::tempdir().unwrap();

    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/basic.rs"),
        "// @req(SIG-01)\n#[test]\nfn adds() { assert_eq!(add(1, 2), 3); }\n",
    )
    .unwrap();
    fs::write(
        root.join("codeproof.toml"),
        r#"[project]
name = "signed-repo"
test_command = "true"

[[requirements]]
id = "SIG-01"
title = "Signed attestation test"
files = ["src/lib.rs"]
tests = ["SIG-01"]
min_assertions = 1
"#,
    )
    .unwrap();

    let (priv_key, pub_key) = generate_ed25519_keypair(keys_dir.path()).expect("ed25519 keygen");
    assert!(priv_key.exists());
    assert!(pub_key.exists());

    let mut opts = VerifyOptions::for_path(root.to_path_buf());
    opts.write_artifact = true;
    opts.sign_key = Some(priv_key);
    let report = verify_project(&opts).expect("signed verify");
    assert_eq!(report.manifest.authenticity, AUTHENTICITY_ED25519_SIGNED);
    assert!(report.signature.is_some());

    let artifact_path = root.join(".codeproof/report.json");
    let valid_check =
        verify_proof_artifact_with_key(&artifact_path, root, None, Some(&pub_key)).unwrap();
    assert!(valid_check.proof_hash_valid);
    assert_eq!(valid_check.signature_valid, Some(true));

    // Tamper report AND recompute unsigned SHA-256 `proof_hash` -> digest looks valid, signature MUST fail!
    let raw = fs::read_to_string(&artifact_path).unwrap();
    let mut forged: VerificationReport = serde_json::from_str(&raw).unwrap();
    forged.trust_score = 99;
    forged.proof_hash = compute_canonical_proof_hash(&forged).unwrap();
    fs::write(
        &artifact_path,
        serde_json::to_string_pretty(&forged).unwrap(),
    )
    .unwrap();

    let tampered_check =
        verify_proof_artifact_with_key(&artifact_path, root, None, Some(&pub_key)).unwrap();
    assert!(tampered_check.proof_hash_valid);
    assert_eq!(tampered_check.signature_valid, Some(false));

    // CLI check-proof with --verify-key must exit non-zero on forged artifact
    let cli_fail = Command::new(bin_path())
        .args([
            "check-proof",
            "--verify-key",
            pub_key.to_str().unwrap(),
            root.to_str().unwrap(),
        ])
        .output()
        .expect("run check-proof --verify-key");
    assert!(!cli_fail.status.success());
}
