use codeproof::analyzer::analyze_repo;
use codeproof::analyzer::analyze_source;
use codeproof::artifact::build_environment_manifest_with_isolation;
use codeproof::compare::{compare_reports, render_diff_markdown, render_diff_terminal};
use codeproof::config::CodeProofConfig;
use codeproof::doctor::render_rule_explanation;
use codeproof::exec::{
    ContainerIsolationConfig, ContainerRuntime, ExecutionPolicy, probe_container_runtime,
};
use codeproof::language::Language;
use codeproof::model::{CoverageAttribution, EvidenceStatus, ExecutionMode, FindingKind, Verdict};
use codeproof::sarif::render_sarif;
use codeproof::verifier::{VerifyOptions, verify_project};
use std::fs;
use std::path::Path;
use std::process::Command;

// @req(CP-26)
#[test]
fn test_isolated_container_config_hardening_validation_and_fail_closed_probing() {
    // 1. Default unconfigured isolated policy refuses execution
    assert!(ExecutionPolicy::isolated().ensure_can_execute().is_err());

    // 2. Runtime parser accepts docker/podman and rejects invalid runtimes
    assert_eq!(
        ContainerRuntime::parse("Docker").unwrap(),
        ContainerRuntime::Docker
    );
    assert_eq!(
        ContainerRuntime::parse("podman").unwrap(),
        ContainerRuntime::Podman
    );
    assert!(ContainerRuntime::parse("lxc").is_err());

    // 3. ContainerIsolationConfig validates against empty / shell-metacharacter inputs
    let mut bad = ContainerIsolationConfig::for_image("alpine:3.20; rm -rf /");
    assert!(bad.validate().is_err());
    bad.image = "alpine:3.20".to_string();
    bad.workdir_mount = "relative/path".to_string();
    assert!(bad.validate().is_err());

    // 3b. Repository-controlled values must never be parsed as `docker run` flags
    for injected in ["--privileged", "-v/:/host", "--volume=/:/host"] {
        let cfg = ContainerIsolationConfig::for_image(injected);
        assert!(
            cfg.validate().is_err(),
            "option-like image `{injected}` must be rejected"
        );
    }
    let mut net = ContainerIsolationConfig::for_image("alpine:3.20");
    net.network = "--network=host".to_string();
    assert!(net.validate().is_err());
    let mut mount = ContainerIsolationConfig::for_image("alpine:3.20");
    mount.workdir_mount = "/workspace:rw,z".to_string();
    assert!(mount.validate().is_err());
    let mut user = ContainerIsolationConfig::for_image("alpine:3.20");
    user.run_as_user = Some("root".to_string());
    assert!(user.validate().is_err());
    assert!(
        codeproof::verifier::resolve_execution_policy(
            codeproof::model::ExecutionMode::Isolated,
            Some("--privileged"),
            Some("docker"),
        )
        .is_err(),
        "policy resolution must reject injected images before any execution"
    );

    // 4. Hardened argument generation enforces --network none, --read-only, --cap-drop ALL,
    //    no-new-privileges, pids/mem/cpu limits, and strips secrets + host PATH vars
    unsafe {
        std::env::set_var("OPENAI_API_KEY", "sk-secretvaluexyz1234567890");
    }
    let cfg = ContainerIsolationConfig::for_image("node:24-alpine");
    let workspace = Path::new("/tmp/codeproof-ws");
    let nested_cov = Path::new("/tmp/codeproof-ws/.cov");
    let args = cfg
        .build_run_args(
            "codeproof-test-ctr",
            "npm test",
            workspace,
            &[("NODE_V8_COVERAGE", nested_cov)],
            &["CUSTOM_VAR".to_string()],
        )
        .unwrap();

    assert!(args.windows(2).any(|w| w == ["--network", "none"]));
    assert!(args.contains(&"--read-only".to_string()));
    assert!(args.windows(2).any(|w| w == ["--cap-drop", "ALL"]));
    assert!(
        args.windows(2)
            .any(|w| w == ["--security-opt", "no-new-privileges:true"])
    );
    assert!(args.windows(2).any(|w| w == ["--pids-limit", "256"]));
    assert!(args.windows(2).any(|w| w
        == [
            "--mount",
            "type=bind,source=/tmp/codeproof-ws,target=/workspace"
        ]));
    assert!(args.iter().any(|a| a == "NODE_V8_COVERAGE=/workspace/.cov"));
    assert!(!args.iter().any(|a| a.contains("OPENAI_API_KEY")));
    assert!(!args.iter().any(|a| a.starts_with("PATH=")));
    // `--` terminates option parsing immediately before the image reference
    let image_pos = args.iter().position(|a| a == "node:24-alpine").unwrap();
    assert_eq!(args[image_pos - 1], "--");
    // Unix only: the container runs as the caller's uid:gid, a POSIX notion.
    #[cfg(unix)]
    {
        let expected = format!("{}:{}", unsafe { libc::getuid() }, unsafe {
            libc::getgid()
        });
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--user" && w[1] == expected)
        );
        assert!(args.iter().any(|a| a == "HOME=/tmp"));
    }

    // 5. Environment manifest fingerprint changes when container image changes
    let fp1 = build_environment_manifest_with_isolation(
        ExecutionMode::Isolated,
        Some("docker"),
        Some("node:24-alpine"),
    )
    .fingerprint;
    let fp2 = build_environment_manifest_with_isolation(
        ExecutionMode::Isolated,
        Some("docker"),
        Some("rust:1.96-alpine"),
    )
    .fingerprint;
    assert_ne!(fp1, fp2);

    // 6. Probing a missing container runtime fails closed (never falls back to TrustedLocal)
    if probe_container_runtime(Some(ContainerRuntime::Podman)).is_err() {
        let mut pol_cfg = ContainerIsolationConfig::for_image("node:24-alpine");
        pol_cfg.runtime = Some(ContainerRuntime::Podman);
        let pol = ExecutionPolicy::isolated_with_container(pol_cfg);
        assert!(pol.ensure_can_execute().is_err());
    }
}

// @req(CP-27)
#[test]
fn test_live_node_per_test_v8_coverage_collection_and_execution_graph() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();

    fs::write(
        root.join("src/auth.mjs"),
        r#"export function verifyToken(token) {
  if (!token) {
    return false;
  }
  return token === "valid-token";
}
"#,
    )
    .unwrap();

    fs::write(
        root.join("src/expiry.mjs"),
        r#"export function isExpired(expEpoch, nowEpoch) {
  return nowEpoch > expEpoch;
}
"#,
    )
    .unwrap();

    fs::write(
        root.join("tests/auth.test.mjs"),
        r#"import test from "node:test";
import assert from "node:assert/strict";
import { verifyToken } from "../src/auth.mjs";

// @req(AUTH-01)
test("verifies valid token", () => {
  assert.equal(verifyToken("valid-token"), true);
});
"#,
    )
    .unwrap();

    fs::write(
        root.join("tests/expiry.test.mjs"),
        r#"import test from "node:test";
import assert from "node:assert/strict";

// @req(EXP-01)
test("claims expiry check without calling expiry module", () => {
  assert.equal(1 + 1, 2);
});
"#,
    )
    .unwrap();

    fs::write(
        root.join("codeproof.toml"),
        r#"[project]
name = "node-per-test-cov"
test_command = "node --test tests/*.test.mjs"

[thresholds]
max_weak_tests = 5
require_all_requirements = true

[[requirements]]
id = "AUTH-01"
title = "Validates active token"
criticality = "critical"
files = ["src/auth.mjs"]
tests = ["AUTH-01"]
min_assertions = 1
[requirements.evidence]
runtime_required = true

[[requirements]]
id = "EXP-01"
title = "Rejects expired token"
criticality = "critical"
files = ["src/expiry.mjs"]
tests = ["EXP-01"]
min_assertions = 1
[requirements.evidence]
runtime_required = true
"#,
    )
    .unwrap();

    let mut opts = VerifyOptions::for_path(root.to_path_buf());
    opts.collect_coverage = true;
    opts.write_artifact = false;
    let report = verify_project(&opts).expect("verify node project with --collect-coverage");

    assert_eq!(report.verdict, Verdict::Fail);
    let rt = report.runtime_evidence.expect("runtime_evidence present");
    assert_eq!(rt.attribution, CoverageAttribution::PerTest);
    assert_eq!(rt.source_format, "node_v8_per_test");
    assert!(
        rt.files
            .iter()
            .any(|f| f.file == "src/auth.mjs" && f.lines_executed > 0)
    );

    let graph = report.execution_graph.expect("execution_graph present");
    assert_eq!(graph.attribution, CoverageAttribution::PerTest);
    assert!(graph.edges.iter().any(|e| {
        e.requirement_id == "AUTH-01"
            && e.test_name == "verifies valid token"
            && e.target_file == "src/auth.mjs"
            && e.attribution == CoverageAttribution::PerTest
    }));
    assert!(
        !graph
            .edges
            .iter()
            .any(|e| e.target_file == "src/expiry.mjs"),
        "unexecuted src/expiry.mjs must not have fabricated per-test edges"
    );

    assert!(
        report
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::RequirementCodeNeverExecuted
                && f.file == "src/expiry.mjs")
    );
    let auth_req = report
        .requirements
        .iter()
        .find(|r| r.id == "AUTH-01")
        .unwrap();
    let exp_req = report
        .requirements
        .iter()
        .find(|r| r.id == "EXP-01")
        .unwrap();
    assert_eq!(auth_req.status, EvidenceStatus::Verified);
    assert_eq!(exp_req.status, EvidenceStatus::Failed);
}

// @req(CP-28)
#[test]
fn test_go_and_java_intraprocedural_assertion_dataflow() {
    let go_disconnected = r#"
package auth
import "testing"
func TestBadGo(t *testing.T) {
    sum := 2 + 2
    if sum != 4 {
        t.Fatal("math broken")
    }
}
"#;
    let go_res1 = analyze_source("pkg/auth_test.go", Language::Go, go_disconnected).unwrap();
    assert_eq!(go_res1.tests.len(), 1);
    assert!(
        go_res1
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion && f.symbol == "TestBadGo")
    );

    let go_ignored = r#"
package auth
import (
    "testing"
    "github.com/stretchr/testify/assert"
)
func TestIgnoredGo(t *testing.T) {
    VerifyToken("expired")
    assert.Equal(t, 4, 2+2)
}
"#;
    let go_res2 = analyze_source("pkg/ignored_test.go", Language::Go, go_ignored).unwrap();
    assert!(
        go_res2
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::IgnoredProductionReturn && f.symbol == "VerifyToken")
    );
    assert!(
        go_res2
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion)
    );

    let go_clean = r#"
package auth
import (
    "testing"
    "github.com/stretchr/testify/assert"
)
func TestRealGo(t *testing.T) {
    res := VerifyToken("expired")
    assert.False(t, res.Valid)
}
"#;
    let go_ok = analyze_source("pkg/real_test.go", Language::Go, go_clean).unwrap();
    assert_eq!(go_ok.tests.len(), 1);
    assert!(
        go_ok.findings.is_empty(),
        "unexpected go findings: {:?}",
        go_ok.findings
    );

    let java_disconnected = r#"
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertEquals;
class BadJavaTest {
    @Test
    void localOnly() {
        int val = 2 + 2;
        assertEquals(4, val);
    }
}
"#;
    let java_res1 = analyze_source(
        "src/test/java/BadJavaTest.java",
        Language::Java,
        java_disconnected,
    )
    .unwrap();
    assert_eq!(java_res1.tests.len(), 1);
    assert!(
        java_res1
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion && f.symbol == "localOnly")
    );

    let java_ignored = r#"
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertTrue;
class IgnoredJavaTest {
    @Test
    void discardsReturn() {
        AuthService.verify("expired");
        int x = 1 + 1;
        assertTrue(x == 2);
    }
}
"#;
    let java_res2 = analyze_source(
        "src/test/java/IgnoredJavaTest.java",
        Language::Java,
        java_ignored,
    )
    .unwrap();
    assert!(java_res2.findings.iter().any(
        |f| f.kind == FindingKind::IgnoredProductionReturn && f.symbol == "AuthService.verify"
    ));
    assert!(
        java_res2
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion)
    );

    let java_clean = r#"
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertEquals;
class CleanJavaTest {
    @Test
    void verifiesService() {
        var svc = new BillingService();
        assertEquals(200, svc.quote(100));
    }
}
"#;
    let java_ok = analyze_source(
        "src/test/java/CleanJavaTest.java",
        Language::Java,
        java_clean,
    )
    .unwrap();
    assert!(
        java_ok.findings.is_empty(),
        "unexpected java findings: {:?}",
        java_ok.findings
    );
}

// @req(CP-29)
#[test]
fn test_cross_file_ts_helper_provenance_distinguishes_pure_fixtures_from_prod_helpers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();

    fs::write(
        root.join("src/auth.ts"),
        "export function verifyToken(t: string): boolean { return t === 'ok'; }\n",
    )
    .unwrap();

    fs::write(
        root.join("tests/helpers.ts"),
        r#"import { verifyToken } from "../src/auth";

export function makeStaticUser() {
  return { role: "admin", active: true };
}

export function runAuthCheck(token: string) {
  return verifyToken(token);
}
"#,
    )
    .unwrap();

    fs::write(
        root.join("tests/auth.test.ts"),
        r#"import { makeStaticUser, runAuthCheck } from "./helpers";

test("pure fixture helper triggers CP009", () => {
  const u = makeStaticUser();
  expect(u.role).toBe("admin");
});

test("prod-backed helper stays clean", () => {
  const ok = runAuthCheck("ok");
  expect(ok).toBe(true);
});
"#,
    )
    .unwrap();

    let (cfg, _) = CodeProofConfig::load(root, None).unwrap();
    let (files, analyses) = analyze_repo(root, &cfg).unwrap();
    assert_eq!(files.len(), 3);

    let helper_exports = codeproof::dataflow::resolve_ts_helper_exports(&files);
    assert!(
        helper_exports
            .contains_key(&("tests/helpers.ts".to_string(), "makeStaticUser".to_string()))
    );
    assert!(!helper_exports.contains_key(&("src/auth.ts".to_string(), "verifyToken".to_string())));

    let test_analysis = analyses
        .iter()
        .find(|a| a.path == "tests/auth.test.ts")
        .expect("auth.test.ts analysis");

    assert_eq!(test_analysis.tests.len(), 2);
    assert_eq!(test_analysis.findings.len(), 1);
    assert_eq!(
        test_analysis.findings[0].kind,
        FindingKind::DisconnectedAssertion
    );
    assert_eq!(
        test_analysis.findings[0].symbol,
        "pure fixture helper triggers CP009"
    );
    assert!(
        !test_analysis
            .findings
            .iter()
            .any(|f| f.symbol == "prod-backed helper stays clean")
    );
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

// @req(CP-30)
#[test]
fn test_cp014_diff_requirement_invalidation_compare_explain_and_sarif() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();

    fs::write(
        root.join("src/calc.rs"),
        "pub fn double(x: i32) -> i32 {\n    x * 2\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/basic.rs"),
        "// @req(CALC-01)\n#[test]\nfn test_double() {\n    assert_eq!(calc::double(3), 6);\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("codeproof.toml"),
        r#"[project]
name = "stale-demo"
test_command = "true"

[thresholds]
require_all_requirements = true

[[requirements]]
id = "CALC-01"
title = "Doubling computation is verified"
criticality = "high"
files = ["src/calc.rs"]
tests = ["CALC-01"]
min_assertions = 1
"#,
    )
    .unwrap();

    run_git(root, &["init"]);
    run_git(root, &["config", "user.email", "test@codeproof.local"]);
    run_git(root, &["config", "user.name", "CodeProof Test"]);
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-m", "baseline"]);

    let baseline_path = root.join("baseline-report.json");
    let mut base_opts = VerifyOptions::for_path(root.to_path_buf());
    base_opts.write_artifact = false;
    let baseline = verify_project(&base_opts).expect("baseline verify");
    assert_eq!(baseline.verdict, Verdict::Pass);
    fs::write(
        &baseline_path,
        serde_json::to_string_pretty(&baseline).unwrap(),
    )
    .unwrap();

    // Edit mapped production file without re-running tests -> CP014 must fire
    fs::write(
        root.join("src/calc.rs"),
        "pub fn double(x: i32) -> i32 {\n    x * 2\n}\n\npub fn triple(x: i32) -> i32 {\n    x * 3\n}\n",
    )
    .unwrap();

    let mut stale_opts = VerifyOptions::for_path(root.to_path_buf());
    stale_opts.run_tests = false;
    stale_opts.diff_ref = Some("HEAD".to_string());
    stale_opts.baseline_report = Some(baseline_path.clone());
    stale_opts.write_artifact = false;
    let stale_rep = verify_project(&stale_opts).expect("stale diff verify");

    assert_eq!(stale_rep.verdict, Verdict::Fail);
    assert!(
        stale_rep
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::StaleRequirementEvidence
                && f.file == "src/calc.rs"
                && f.symbol == "CALC-01")
    );
    assert_eq!(stale_rep.requirements[0].status, EvidenceStatus::Failed);

    let report_diff = compare_reports(&baseline, &stale_rep);
    assert!(report_diff.has_regressions);
    assert!(
        report_diff
            .invalidated_requirements
            .iter()
            .any(|r| r.contains("CALC-01"))
    );
    assert!(render_diff_terminal(&report_diff).contains("Invalidated Requirements"));
    assert!(render_diff_markdown(&report_diff).contains("### Invalidated Requirements"));

    // Verify SARIF includes CP014 and explain CP014 works cleanly
    let sarif = render_sarif(&stale_rep).unwrap();
    assert!(sarif.contains("\"CP014\""));
    let explanation = render_rule_explanation("CP014").unwrap();
    assert!(explanation.contains("Stale Requirement Evidence"));

    // Also verify partial LCOV missing changed line 6 triggers CP014 on line 6 even when tests pass
    let lcov_path = root.join("lcov.info");
    fs::write(
        &lcov_path,
        "TN:\nSF:src/calc.rs\nDA:1,1\nDA:2,1\nDA:5,0\nDA:6,0\nLF:4\nLH:2\nend_of_record\n",
    )
    .unwrap();
    let mut cov_stale_opts = VerifyOptions::for_path(root.to_path_buf());
    cov_stale_opts.diff_ref = Some("HEAD".to_string());
    cov_stale_opts.coverage_path = Some(lcov_path);
    cov_stale_opts.write_artifact = false;
    let cov_stale_rep = verify_project(&cov_stale_opts).expect("partial coverage stale check");
    assert!(cov_stale_rep.findings.iter().any(|f| {
        f.kind == FindingKind::StaleRequirementEvidence && f.file == "src/calc.rs" && f.line >= 5
    }));
}
