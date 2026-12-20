use codeproof::analyzer::analyze_source;
use codeproof::bench::{BenchSuite, run_benchmark_suite, wilson_ci_95};
use codeproof::language::Language;
use codeproof::model::{
    Confidence, ContractOutcome, CoverageAttribution, EvidenceStatus, ExecutionMode, FindingKind,
    Verdict,
};
use codeproof::verifier::{VerifyOptions, verify_project};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::thread;

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_codeproof"))
}

// @req(CP-16)
#[test]
fn test_runtime_coverage_ingestion_and_execution_graph() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::create_dir_all(root.join("coverage")).unwrap();

    fs::write(
        root.join("src/auth.ts"),
        "export function verifyToken(t: string): boolean {\n  if (!t) {\n    return false;\n  }\n  return t === 'ok';\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/expiry.ts"),
        "export function isExpired(exp: number): boolean {\n  return exp < 100;\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/auth.test.ts"),
        "import { verifyToken } from '../src/auth';\n// @req(AUTH-01, EXP-01)\ntest('checks token', () => {\n  expect(verifyToken('ok')).toBe(true);\n});\n",
    )
    .unwrap();

    fs::write(
        root.join("codeproof.toml"),
        r#"[project]
name = "ts-auth-fixture"
test_command = "true"

[thresholds]
require_all_requirements = false

[[requirements]]
id = "AUTH-01"
title = "Token validation enforces branch policy"
files = ["src/auth.ts"]
tests = ["AUTH-01"]
min_assertions = 1
[requirements.evidence]
runtime_required = true
min_branch_coverage = 80.0

[[requirements]]
id = "EXP-01"
title = "Expiry helper is executed by tests"
files = ["src/expiry.ts"]
tests = ["EXP-01"]
min_assertions = 1
[requirements.evidence]
runtime_required = true
"#,
    )
    .unwrap();

    // LCOV covers src/auth.ts (1 of 2 branches hit -> 50%) and omits src/expiry.ts (0 executed lines)
    fs::write(
        root.join("coverage/lcov.info"),
        format!(
            "TN:\nSF:{}\nDA:1,1\nDA:2,1\nDA:3,0\nDA:5,1\nBRDA:2,0,0,0\nBRDA:2,0,1,1\nLF:4\nLH:3\nBRF:2\nBRH:1\nend_of_record\n",
            root.join("src/auth.ts").display()
        ),
    )
    .unwrap();

    let mut opts = VerifyOptions::for_path(root.to_path_buf());
    opts.write_artifact = false;
    opts.coverage_path = Some(PathBuf::from("coverage/lcov.info"));

    let report = verify_project(&opts).expect("verify with LCOV coverage");
    let rt = report.runtime_evidence.as_ref().expect("runtime evidence");
    assert_eq!(rt.attribution, CoverageAttribution::AggregateOnly);
    assert_eq!(rt.source_format, "lcov");

    let graph = report.execution_graph.as_ref().expect("execution graph");
    assert_eq!(graph.attribution, CoverageAttribution::AggregateOnly);
    assert!(!graph.edges.is_empty());

    assert!(
        report
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::RequirementCodeNeverExecuted
                && f.file == "src/expiry.ts"),
        "expected CP010 for unexecuted src/expiry.ts"
    );
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::CriticalBranchNotExercised && f.file == "src/auth.ts"),
        "expected CP011 for missed branch in src/auth.ts"
    );

    let auth_req = report
        .requirements
        .iter()
        .find(|r| r.id == "AUTH-01")
        .unwrap();
    assert_eq!(auth_req.status, EvidenceStatus::Failed);
    let exp_req = report
        .requirements
        .iter()
        .find(|r| r.id == "EXP-01")
        .unwrap();
    assert_eq!(exp_req.status, EvidenceStatus::Failed);

    // Verify per-test JSON attribution preserves PerTest attribution honestly
    fs::write(
        root.join("coverage/per-test.json"),
        r#"{
          "attribution": "per_test",
          "tests": [
            {
              "requirement_id": "AUTH-01",
              "test_name": "checks token",
              "test_file": "tests/auth.test.ts",
              "files": [
                {
                  "file": "src/auth.ts",
                  "lines_instrumented": 4,
                  "executed_lines": [1, 2, 3, 5],
                  "missed_lines": [],
                  "branches_instrumented": 2,
                  "branches_executed": 2,
                  "missed_branch_lines": []
                }
              ]
            },
            {
              "requirement_id": "EXP-01",
              "test_name": "checks expiry",
              "test_file": "tests/auth.test.ts",
              "files": [
                {
                  "file": "src/expiry.ts",
                  "lines_instrumented": 2,
                  "executed_lines": [1, 2],
                  "missed_lines": [],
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
    opts.coverage_path = Some(PathBuf::from("coverage/per-test.json"));
    let per_test_report = verify_project(&opts).expect("verify with per-test coverage");
    assert_eq!(
        per_test_report
            .execution_graph
            .as_ref()
            .unwrap()
            .attribution,
        CoverageAttribution::PerTest
    );
    assert!(
        per_test_report
            .requirements
            .iter()
            .all(|r| r.status == EvidenceStatus::Verified)
    );
}

// @req(CP-17)
#[test]
fn test_ts_dataflow_distinguishes_test_a_b_c() {
    let test_a = r#"
import { verifyToken } from "../src/auth";
test("rejects expired tokens", () => {
    const sum = 2 + 2;
    expect(sum).toBe(4);
});
"#;
    let res_a = analyze_source("tests/a.test.ts", Language::TypeScript, test_a).unwrap();
    assert!(
        res_a
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion)
    );

    let test_b = r#"
import { verifyToken } from "../src/auth";
test("rejects expired tokens", () => {
    verifyToken("expired");
    expect(2 + 2).toBe(4);
});
"#;
    let res_b = analyze_source("tests/b.test.ts", Language::TypeScript, test_b).unwrap();
    assert!(
        res_b
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::IgnoredProductionReturn)
    );

    let test_c = r#"
import { verifyToken } from "../src/auth";
test("rejects expired tokens", async () => {
    const { valid, error } = await verifyToken("expired");
    expect(valid).toBe(false);
    expect(error).toBe("TOKEN_EXPIRED");
});
"#;
    let res_c = analyze_source("tests/c.test.ts", Language::TypeScript, test_c).unwrap();
    assert!(res_c.findings.is_empty());

    let pure_closure = r#"
import { verifyToken } from "../src/auth";
test("local pure arrow", () => {
    const f = () => 10 + 5;
    expect(f()).toBe(15);
});
"#;
    let res_closure =
        analyze_source("tests/d.test.ts", Language::TypeScript, pure_closure).unwrap();
    assert!(
        res_closure
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion
                && f.confidence == Confidence::High)
    );

    let abstained_helper = r#"
function buildFixture() { return { status: 200 }; }
test("abstains on unresolved helper", () => {
    const out = buildFixture();
    expect(out.status).toBe(200);
});
"#;
    let res_helper =
        analyze_source("tests/e.test.ts", Language::TypeScript, abstained_helper).unwrap();
    assert!(res_helper.findings.is_empty());
}

// @req(CP-18)
#[test]
fn test_requirement_evidence_policies_and_scoped_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(
        root.join("src/core.ts"),
        "export function check(x: number): boolean { return x > 0; }\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/core.test.ts"),
        "import { check } from '../src/core';\n// @req(CORE-01)\ntest('checks positive', () => {\n  expect(check(5)).toBe(true);\n});\n",
    )
    .unwrap();
    fs::write(
        root.join("codeproof.toml"),
        r#"[project]
name = "policy-test"
test_command = "true"

[thresholds]
require_all_requirements = true

[[requirements]]
id = "CORE-01"
title = "Core predicate enforces positive threshold"
criticality = "critical"
files = ["src/core.ts"]
tests = ["CORE-01"]
min_assertions = 1
[requirements.evidence]
runtime_required = true
min_line_coverage = 80.0
min_mutation_score = 70.0
min_evaluated_mutants = 2
"#,
    )
    .unwrap();

    // Missing coverage & mutation must never be falsely marked Verified -> Inconclusive
    let mut opts = VerifyOptions::for_path(root.to_path_buf());
    opts.write_artifact = false;
    let rep_missing = verify_project(&opts).expect("verify missing evidence");
    assert_eq!(rep_missing.verdict, Verdict::Inconclusive);
    assert_eq!(
        rep_missing.requirements[0].status,
        EvidenceStatus::Inconclusive
    );
    assert!(!rep_missing.inconclusive_gates.is_empty());

    // Line coverage below min_line_coverage (50% < 80%) must produce Failed + Fail verdict
    fs::write(
        root.join("lcov.info"),
        format!(
            "SF:{}\nDA:1,1\nDA:2,0\nLF:2\nLH:1\nend_of_record\n",
            root.join("src/core.ts").display()
        ),
    )
    .unwrap();
    opts.coverage_path = Some(PathBuf::from("lcov.info"));
    let rep_low_cov = verify_project(&opts).expect("verify low coverage");
    assert_eq!(rep_low_cov.verdict, Verdict::Fail);
    assert_eq!(rep_low_cov.requirements[0].status, EvidenceStatus::Failed);
    let cov = rep_low_cov.requirements[0]
        .coverage_evidence
        .as_ref()
        .expect("coverage evidence populated");
    assert_eq!(cov.line_coverage_pct, Some(50.0));
}

// @req(CP-19)
#[test]
fn test_http_behavioral_contracts_and_safety_boundaries() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let body = r#"{"ok":true,"role":"admin"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(
        root.join("src/api.rs"),
        "pub fn handle() -> bool { true }\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/api_test.rs"),
        "// @req(API-01)\n#[test]\nfn api_ok() { assert!(true == !false); }\n",
    )
    .unwrap();
    fs::write(
        root.join("codeproof.toml"),
        format!(
            r#"[project]
name = "contract-app"
test_command = "true"

[contract_config]
base_url = "http://{addr}"

[[contracts]]
name = "health endpoint returns admin json"
requirement_id = "API-01"
method = "GET"
path = "/health"
expected_status = 200
expect_body_contains = "admin"
[contracts.expect_json_fields]
ok = true
role = "admin"

[[requirements]]
id = "API-01"
title = "Health contract passes"
files = ["src/api.rs"]
tests = ["API-01"]
min_assertions = 1
[requirements.evidence]
require_contracts = true
"#
        ),
    )
    .unwrap();

    // 1. Without run_contracts: skipped contract -> Inconclusive requirement
    let mut opts = VerifyOptions::for_path(root.to_path_buf());
    opts.write_artifact = false;
    let rep_skipped = verify_project(&opts).expect("verify skipped contract");
    assert_eq!(rep_skipped.verdict, Verdict::Inconclusive);
    assert_eq!(
        rep_skipped.contract_results[0].outcome,
        ContractOutcome::Skipped
    );
    assert_eq!(
        rep_skipped.requirements[0].status,
        EvidenceStatus::Inconclusive
    );

    // 2. StaticOnly policy denies execution cleanly
    opts.execution_mode = ExecutionMode::StaticOnly;
    opts.run_tests = false;
    opts.run_contracts = true;
    let rep_static = verify_project(&opts).expect("verify static_only contracts");
    assert_eq!(
        rep_static.contract_results[0].outcome,
        ContractOutcome::Skipped
    );
    assert!(rep_static.contract_results[0].message.contains("policy"));

    // 3. TrustedLocal + run_contracts executes against loopback TcpListener and passes
    opts.execution_mode = ExecutionMode::TrustedLocal;
    opts.run_tests = true;
    opts.run_contracts = true;
    let rep_pass = verify_project(&opts).expect("verify live loopback contract");
    assert_eq!(rep_pass.verdict, Verdict::Pass);
    assert_eq!(
        rep_pass.contract_results[0].outcome,
        ContractOutcome::Passed
    );
    assert_eq!(rep_pass.contract_results[0].status_code, Some(200));
    assert_eq!(rep_pass.requirements[0].status, EvidenceStatus::Verified);

    // 4. Remote target without allow_remote_contracts is rejected safely
    opts.contract_base_url = Some("http://example.com".to_string());
    let rep_remote_blocked = verify_project(&opts).expect("verify remote blocked");
    assert_eq!(rep_remote_blocked.verdict, Verdict::Fail);
    assert_eq!(
        rep_remote_blocked.contract_results[0].outcome,
        ContractOutcome::Error
    );
    assert!(
        rep_remote_blocked.contract_results[0]
            .message
            .contains("Refused non-loopback")
    );

    let _ = server.join();
}

// @req(CP-20)
#[test]
fn test_three_tier_benchmark_heldout_and_wilson_cis() {
    let ci = wilson_ci_95(30, 30);
    assert!(ci.lower > 0.85 && ci.lower <= 1.0);
    assert_eq!(ci.upper, 1.0);

    let reg = run_benchmark_suite(BenchSuite::Regression, None).unwrap();
    assert_eq!(reg.suite, "regression");
    // 60 locked cases, 48 test-declaration cases from 0.26.0 and 36
    // assertion-model cases from 0.27.0.
    // assertion-model cases from 0.27.0, plus 16 cases per language
    // compiled in since 0.30.0.
    let (pd, pc) = polyglot_cases();
    assert_eq!(reg.total_cases, 144 + pd + pc);
    assert_eq!(reg.tp, 77 + pd);
    // Every false positive is a second rule firing on a defective case
    // (scored per (case, rule) since 0.24.0); no clean case is flagged.
    // Since 0.36 the second defects these cases have by definition are not
    // scored, so there are none.
    assert_eq!(reg.fp, reg.wrong_rule_detections);
    assert_eq!(reg.fp, 0);
    assert_eq!(reg.tn, 67 + pc);
    assert_eq!(reg.fn_count, 0);

    let dev = run_benchmark_suite(BenchSuite::Dev, None).unwrap();
    assert_eq!(dev.suite, "dev");
    assert_eq!(dev.total_cases, 80);
    assert!(!dev.per_language.is_empty());

    // Evaluate an independent temporary held-out corpus via library and CLI
    let dir = tempfile::tempdir().unwrap();
    let corpus_path = dir.path().join("heldout.json");
    fs::write(
        &corpus_path,
        r#"[
          {
            "id": "H01",
            "language": "typescript",
            "file_path": "tests/h01.test.ts",
            "expected_defect": "CP009",
            "source": "import { run } from '../src/app';\ntest('disconnected', () => { expect(5 + 5).toBe(10); });"
          },
          {
            "id": "H02",
            "language": "rust",
            "file_path": "src/h02.rs",
            "expected_defect": null,
            "source": "pub fn double(v: i32) -> i32 { v * 2 }"
          }
        ]"#,
    )
    .unwrap();

    let heldout = run_benchmark_suite(BenchSuite::Heldout, Some(&corpus_path)).unwrap();
    assert_eq!(heldout.suite, "heldout");
    assert_eq!(heldout.total_cases, 2);
    assert_eq!(heldout.tp, 1);
    assert_eq!(heldout.tn, 1);
    assert_eq!(heldout.fp, 0);
    assert_eq!(heldout.fn_count, 0);

    let cli_out = Command::new(bin_path())
        .args([
            "bench",
            "--suite",
            "heldout",
            "--corpus",
            corpus_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .expect("run cli heldout bench");
    assert!(cli_out.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&cli_out.stdout).unwrap();
    assert_eq!(parsed["suite"], "heldout");
    assert_eq!(parsed["total_cases"], 2);
}

/// The 0.30 and 0.37 regression cases per compiled-in language:
/// (defective, clean).
fn polyglot_cases() -> (usize, usize) {
    let mut d = 0;
    let mut c = 0;
    if cfg!(feature = "lang-kotlin") {
        d += 12;
        c += 10;
    }
    if cfg!(feature = "lang-csharp") {
        d += 12;
        c += 10;
    }
    if cfg!(feature = "lang-ruby") {
        d += 13;
        c += 9;
    }
    (d, c)
}
