//! v0.9 acceptance layer: policy semantics for statistical evidence, gate
//! protection with signed approvals, decision tamper detection, the JSON
//! API's execution guard, the Intelligence OS envelope export, and the
//! same-file helper false-positive fixes.

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::gate::{GateOptions, Outcome, decide};
use codeproof::accept::intelos::{self, Envelope, ExportOptions};
use codeproof::accept::policy::{Policy, RuleOutcome, evaluate};
use codeproof::analyzer::analyze_source;
use codeproof::api::{ApiConfig, ApiRequest, handle};
use codeproof::language::Language;
use codeproof::model::FindingKind;
use std::path::Path;
use std::process::Command;

fn model_report(checks: Vec<Check>) -> AcceptanceReport {
    AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Model,
            name: "qwen-0.5b".into(),
            version: None,
            digest: None,
        },
        checks,
    )
}

fn accuracy(verdict: CheckVerdict, lower: f64, upper: f64, n: usize) -> Check {
    let mut c =
        Check::new("model.accuracy", "accuracy", EvidenceKind::Statistical).verdict(verdict);
    c.estimate = Some(Estimate {
        metric: "accuracy".into(),
        value: (lower + upper) / 2.0,
        lower,
        upper,
        confidence: 0.95,
        n,
        trials: 1,
        method: "wilson".into(),
        // A statistical pass names the dataset it was measured on (v0.39).
        dataset_digest: Some(format!("sha256:{}", "ab".repeat(32))),
    });
    c
}

const STAT_POLICY: &str = r#"
[policy]
name = "model-release"

[[rules]]
id = "accuracy"
checks = "model.accuracy"
metric = "accuracy"
min = 0.80
min_n = 100
"#;

fn rule_outcome(policy: &str, report: AcceptanceReport) -> RuleOutcome {
    let p = Policy::parse(policy).unwrap();
    let results = evaluate(&p, &[report]);
    results
        .iter()
        .find(|r| r.rule == "accuracy")
        .unwrap()
        .outcome
}

// @req(CP-36)
#[test]
fn statistical_threshold_uses_the_interval_not_the_point_estimate() {
    // Whole interval above the threshold: satisfied.
    let r = model_report(vec![accuracy(CheckVerdict::Pass, 0.83, 0.90, 400)]);
    assert_eq!(rule_outcome(STAT_POLICY, r), RuleOutcome::Satisfied);
    // Whole interval below: violated.
    let r = model_report(vec![accuracy(CheckVerdict::Pass, 0.60, 0.75, 400)]);
    assert_eq!(rule_outcome(STAT_POLICY, r), RuleOutcome::Violated);
    // Point estimate 0.82 above the threshold, but the interval straddles it:
    // the data cannot tell, so it is unresolved, never a pass.
    let r = model_report(vec![accuracy(CheckVerdict::Pass, 0.76, 0.88, 400)]);
    assert_eq!(rule_outcome(STAT_POLICY, r), RuleOutcome::Unresolved);
    // Too few samples: unresolved even with a good interval.
    let r = model_report(vec![accuracy(CheckVerdict::Pass, 0.85, 0.95, 20)]);
    assert_eq!(rule_outcome(STAT_POLICY, r), RuleOutcome::Unresolved);
}

// @req(CP-36)
#[test]
fn a_check_verdict_cannot_be_overridden_by_its_measurements() {
    // An inconclusive run with a good-looking partial interval stays unresolved.
    let r = model_report(vec![accuracy(CheckVerdict::Inconclusive, 0.85, 0.95, 400)]);
    assert_eq!(rule_outcome(STAT_POLICY, r), RuleOutcome::Unresolved);
    // A failed check is not rescued by a passing metric.
    let r = model_report(vec![accuracy(CheckVerdict::Fail, 0.85, 0.95, 400)]);
    assert_eq!(rule_outcome(STAT_POLICY, r), RuleOutcome::Violated);
}

// @req(CP-36)
#[test]
fn llm_judge_evidence_needs_measured_agreement() {
    let policy = r#"
[policy]
name = "judge"

[[rules]]
id = "accuracy"
checks = "judge.*"
min_agreement = 0.6
"#;
    let judged = |kappa: Option<f64>| {
        let mut c = Check::new("judge.helpfulness", "helpfulness", EvidenceKind::Judgment)
            .verdict(CheckVerdict::Pass)
            .attr("judge", "llm");
        if let Some(k) = kappa {
            c = c
                .measure("agreement_kappa", k)
                .measure("n_calibration", 40.0);
        }
        model_report(vec![c])
    };
    // Since 0.24.0, κ without a recorded calibration size of at least 30
    // does not count.
    let mut no_size = judged(Some(0.9));
    no_size.checks[0].measurements.remove("n_calibration");
    assert_ne!(rule_outcome(policy, no_size), RuleOutcome::Satisfied);
    let mut small = judged(Some(0.9));
    small.checks[0]
        .measurements
        .insert("n_calibration".into(), 12.0);
    assert_ne!(rule_outcome(policy, small), RuleOutcome::Satisfied);
    assert_ne!(rule_outcome(policy, judged(None)), RuleOutcome::Satisfied);
    assert_ne!(
        rule_outcome(policy, judged(Some(0.3))),
        RuleOutcome::Satisfied
    );
    assert_eq!(
        rule_outcome(policy, judged(Some(0.75))),
        RuleOutcome::Satisfied
    );
}

// @req(CP-36)
#[test]
fn policy_validation_rejects_ambiguous_rules() {
    let dup = "[policy]\nname='p'\n[[rules]]\nid='a'\nchecks='x'\n[[rules]]\nid='a'\nchecks='y'\n";
    assert!(Policy::parse(dup).is_err());
    let no_metric = "[policy]\nname='p'\n[[rules]]\nid='a'\nchecks='x'\nmin=0.5\n";
    assert!(Policy::parse(no_metric).is_err());
    let typo = "[policy]\nname='p'\n[[rules]]\nid='a'\nchecks='x'\nmin_sample=5\n";
    assert!(
        Policy::parse(typo).is_err(),
        "unknown rule fields must be rejected"
    );
}

// ---------------------------------------------------------------------------
// Gate protection
// ---------------------------------------------------------------------------

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?} failed");
}

fn software_report(verdict: CheckVerdict) -> AcceptanceReport {
    AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Software,
            name: "svc".into(),
            version: Some("1.0.0".into()),
            digest: None,
        },
        vec![Check::new("tests.suite", "tests", EvidenceKind::Observed).verdict(verdict)],
    )
}

const GATE_POLICY: &str = r#"
[policy]
name = "svc-release"

[[rules]]
id = "tests"
checks = "tests.suite"

[protect]
paths = ["tests/**"]
"#;

/// Writes a policy into a fresh repository with one commit; returns the
/// repository, the policy path and its digest.
fn gate_repo() -> (tempfile::TempDir, std::path::PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(dir.path().join("tests")).unwrap();
    std::fs::write(dir.path().join("tests/a_test.txt"), "assert 1").unwrap();
    std::fs::write(dir.path().join("release.toml"), GATE_POLICY).unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "init"]);
    let policy_path = dir.path().join("release.toml");
    let digest = Policy::load(&policy_path).unwrap().digest;
    (dir, policy_path, digest)
}

// @req(CP-36)
#[test]
fn gate_blocks_a_protected_change_and_a_wrong_policy_pin() {
    let (dir, policy_path, digest) = gate_repo();
    let policy = Policy::load(&policy_path).unwrap();
    let pass = [software_report(CheckVerdict::Pass)];

    // Pinned, no protected changes: accept.
    let d = decide(
        &policy,
        &pass,
        &GateOptions {
            expected_policy_digest: Some(digest.clone()),
            changed_paths: Some(vec!["src/lib.rs".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(d.outcome, Outcome::Accept, "{:?}", d.reasons);

    // An agent weakening the tests it is judged by: block without approval.
    let d = decide(
        &policy,
        &pass,
        &GateOptions {
            expected_policy_digest: Some(digest.clone()),
            changed_paths: Some(vec!["tests/a_test.txt".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(d.outcome, Outcome::Block);
    assert_eq!(d.protection.protected_changes, vec!["tests/a_test.txt"]);

    // The policy file itself differs from the pinned digest: block.
    let d = decide(
        &policy,
        &pass,
        &GateOptions {
            expected_policy_digest: Some(format!("sha256:{}", "0".repeat(64))),
            changed_paths: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(d.outcome, Outcome::Block);

    // Failing evidence: block; no evidence: escalate.
    let d = decide(
        &policy,
        &[software_report(CheckVerdict::Fail)],
        &GateOptions::default(),
    )
    .unwrap();
    assert_eq!(d.outcome, Outcome::Block);
    let d = decide(&policy, &[], &GateOptions::default()).unwrap();
    assert_eq!(d.outcome, Outcome::Escalate);
    drop(dir);
}

// @req(CP-36)
#[test]
fn unpinned_accept_carries_warnings_and_exports_as_inconclusive() {
    let (_dir, policy_path, _digest) = gate_repo();
    let policy = Policy::load(&policy_path).unwrap();
    let mut d = decide(
        &policy,
        &[software_report(CheckVerdict::Pass)],
        &GateOptions::default(),
    )
    .unwrap();
    d.seal().unwrap();
    assert_eq!(d.outcome, Outcome::Accept);
    assert!(!d.warnings.is_empty());
    let env = intelos::from_decision(&d, None, &ExportOptions::default()).unwrap();
    assert_eq!(env.kind, "release_policy");
    assert_eq!(env.subject, "release:svc@1.0.0");
    assert_eq!(
        env.status, "inconclusive",
        "an accept whose integrity checks were skipped must not export as pass"
    );
}

// @req(CP-36)
#[test]
fn a_tampered_decision_is_detected_and_not_exported() {
    let (_dir, policy_path, digest) = gate_repo();
    let policy = Policy::load(&policy_path).unwrap();
    let mut d = decide(
        &policy,
        &[software_report(CheckVerdict::Fail)],
        &GateOptions {
            expected_policy_digest: Some(digest),
            changed_paths: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    d.seal().unwrap();
    assert!(d.verify(None).unwrap());
    d.outcome = Outcome::Accept;
    assert!(!d.verify(None).unwrap());
    assert!(intelos::from_decision(&d, None, &ExportOptions::default()).is_err());
}

fn openssl_ed25519(dir: &Path) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let key = dir.join("k.pem");
    let pubkey = dir.join("k.pub.pem");
    let gen_ok = Command::new("openssl")
        .args(["genpkey", "-algorithm", "ed25519", "-out"])
        .arg(&key)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let pub_ok = gen_ok
        && Command::new("openssl")
            .args(["pkey", "-pubout", "-in"])
            .arg(&key)
            .arg("-out")
            .arg(&pubkey)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    if pub_ok {
        return Some((key, pubkey));
    }
    // Linux CI has OpenSSL 3 with Ed25519; elsewhere (LibreSSL) it may not.
    if cfg!(target_os = "linux") {
        panic!("openssl with Ed25519 is required on Linux");
    }
    None
}

// @req(CP-36)
#[test]
fn signed_approval_unblocks_a_protected_change_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_codeproof");
    let (dir, policy_path, digest) = gate_repo();
    let Some((key, pubkey)) = openssl_ed25519(dir.path()) else {
        eprintln!("skipping: no Ed25519-capable openssl on this platform");
        return;
    };
    // The approver holds a key of their own: the gate's key cannot approve.
    let approver = tempfile::tempdir().unwrap();
    let (approver_key, approver_pub) = openssl_ed25519(approver.path()).unwrap();
    // The change under review edits a protected test file.
    std::fs::write(dir.path().join("tests/a_test.txt"), "assert 2").unwrap();
    let report = dir.path().join("evidence.json");
    std::fs::write(
        &report,
        software_report(CheckVerdict::Pass).to_json().unwrap(),
    )
    .unwrap();

    let gate = |extra: &[&str], out: &str| {
        let mut cmd = Command::new(bin);
        cmd.args(["--color", "never", "gate", "--policy"])
            .arg(&policy_path)
            .arg("--report")
            .arg(&report)
            .arg("--repo")
            .arg(dir.path())
            .args(["--diff", "HEAD", "--policy-digest", &digest, "--sign-key"])
            .arg(&key)
            .arg("--decision-out")
            .arg(dir.path().join(out))
            .args(extra);
        cmd.output().unwrap()
    };

    let blocked = gate(&[], "d1.json");
    assert_eq!(
        blocked.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&blocked.stdout)
    );

    let approval = dir.path().join("approval.json");
    let ok = Command::new(bin)
        .args(["approve", "--policy"])
        .arg(&policy_path)
        .arg("--repo")
        .arg(dir.path())
        .args([
            "--diff",
            "HEAD",
            "--approved-by",
            "release-owner",
            "--sign-key",
        ])
        .arg(&approver_key)
        .arg("--output")
        .arg(&approval)
        .status()
        .unwrap();
    assert!(ok.success());

    let a = approval.to_string_lossy().into_owned();
    let p = approver_pub.to_string_lossy().into_owned();
    let accepted = gate(&["--approval", &a, "--approver-key", &p], "d2.json");
    assert_eq!(
        accepted.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&accepted.stdout)
    );

    // The signed record verifies, and exports as a pass bound to the policy.
    let out = Command::new(bin)
        .args(["export", "intelos", "--decision"])
        .arg(dir.path().join("d2.json"))
        .arg("--repo")
        .arg(dir.path())
        .arg("--verify-key")
        .arg(&pubkey)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let env: Envelope = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(env.status, "pass");
    let files = env.detail["binds"]["files"].as_object().unwrap();
    // Bound paths are canonical, without the `\\?\` prefix Windows adds.
    let policy_abs = codeproof::paths::canonicalize(&policy_path).unwrap();
    assert_eq!(
        files[policy_abs.to_str().unwrap()].as_str().unwrap(),
        digest.trim_start_matches("sha256:")
    );
    assert_eq!(
        env.detail["binds"]["git"]["commit"].as_str().unwrap().len(),
        40
    );

    // An approval for a different change does not carry over.
    std::fs::write(dir.path().join("tests/b_test.txt"), "assert 3").unwrap();
    let stale = gate(&["--approval", &a, "--approver-key", &p], "d3.json");
    assert_eq!(stale.status.code(), Some(1));
}

// ---------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------

// @req(CP-36)
#[test]
fn api_refuses_execution_unless_allowed() {
    let req: ApiRequest = serde_json::from_value(serde_json::json!({
        "id": "1",
        "method": "verify",
        "params": {"path": "."}
    }))
    .unwrap();
    let resp = handle(&req, &ApiConfig { allow_exec: false });
    assert!(!resp.ok);
    assert_eq!(resp.error.as_ref().unwrap().code, "forbidden");

    let v: ApiRequest =
        serde_json::from_value(serde_json::json!({"id": 2, "method": "version"})).unwrap();
    let resp = handle(&v, &ApiConfig { allow_exec: false });
    assert!(resp.ok);
    assert_eq!(resp.api_version, "1");

    let bad: ApiRequest =
        serde_json::from_value(serde_json::json!({"id": 3, "method": "nope"})).unwrap();
    assert!(!handle(&bad, &ApiConfig { allow_exec: false }).ok);
}

// ---------------------------------------------------------------------------
// Intelligence OS envelope
// ---------------------------------------------------------------------------

// @req(CP-36)
#[test]
fn acceptance_report_exports_one_rolled_up_envelope() {
    let report = model_report(vec![
        accuracy(CheckVerdict::Pass, 0.83, 0.90, 400),
        Check::new("model.latency", "latency", EvidenceKind::Observed).verdict(CheckVerdict::Fail),
    ]);
    // A model subject needs a task.
    assert!(intelos::from_acceptance_report(&report, &ExportOptions::default()).is_err());
    let env = intelos::from_acceptance_report(
        &report,
        &ExportOptions {
            task: Some("order-extraction".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(env.subject, "order-extraction/qwen-0.5b");
    assert_eq!(env.kind, "verification");
    assert_eq!(env.status, "fail");
    assert_eq!(env.detail["checks"].as_array().unwrap().len(), 2);
    assert_eq!(env.detail["spec"], intelos::DETAIL_SPEC_V1);
    // Without --repo the record cannot go stale on code changes; it says so.
    assert!(
        env.detail["limitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap().contains("not bound to a git commit"))
    );
    // Exactly the six frozen top-level keys.
    let v: serde_json::Value = serde_json::from_str(&env.to_json().unwrap()).unwrap();
    let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        ["detail", "kind", "source", "status", "subject", "title"]
    );
}

// @req(CP-36)
#[test]
fn report_without_checks_exports_inconclusive() {
    let report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Agent,
            name: "order-processor".into(),
            version: None,
            digest: None,
        },
        vec![],
    );
    let env = intelos::from_acceptance_report(&report, &ExportOptions::default()).unwrap();
    assert_eq!(env.subject, "agent:order-processor");
    assert_eq!(env.status, "inconclusive");
}

// ---------------------------------------------------------------------------
// False-positive regressions
// ---------------------------------------------------------------------------

// @req(CP-36)
#[test]
fn go_same_file_assert_helper_counts_as_an_assertion() {
    let src = r#"
package cmd

import "testing"

func assertNoErr(t *testing.T, e error) {
	if e != nil {
		t.Error(e)
	}
}

func TestRun(t *testing.T) {
	err := Run("x")
	assertNoErr(t, err)
}
"#;
    let res = analyze_source("cmd/run_test.go", Language::Go, src).unwrap();
    assert!(
        !res.findings
            .iter()
            .any(|f| f.kind == FindingKind::AssertionlessTest),
        "{:?}",
        res.findings
    );
}

// @req(CP-36)
#[test]
fn rust_same_file_assert_helper_and_macro_count_as_assertions() {
    let src = r#"
use crate::paths;

fn assert_paths(got: &[String], want: &[&str]) {
    assert_eq!(got, want);
}

macro_rules! check {
    ($a:expr) => { assert!($a) };
}

// @req(CP-36)
#[test]
fn walks() {
    let got = paths::walk("dir");
    assert_paths(&got, &["a"]);
}

// @req(CP-36)
#[test]
fn macro_checks() {
    let n = paths::count("dir");
    check!(n > 0);
}
"#;
    let res = analyze_source("src/paths_test.rs", Language::Rust, src).unwrap();
    assert!(
        !res.findings.iter().any(|f| matches!(
            f.kind,
            FindingKind::AssertionlessTest | FindingKind::DisconnectedAssertion
        )),
        "{:?}",
        res.findings
    );
}

// @req(CP-36)
#[test]
fn java_fluent_assertions_are_connected_but_service_verify_is_not_an_assertion() {
    let fluent = r#"
import org.junit.jupiter.api.Test;
import static org.assertj.core.api.Assertions.assertThat;
class GsonTest {
    @Test
    void roundTrip() {
        String json = new Gson().toJson(1);
        assertThat(json).isEqualTo("1");
    }
}
"#;
    let res = analyze_source("src/test/java/GsonTest.java", Language::Java, fluent).unwrap();
    assert!(
        !res.findings
            .iter()
            .any(|f| f.kind == FindingKind::IgnoredProductionReturn),
        "{:?}",
        res.findings
    );

    let service = r#"
import org.junit.jupiter.api.Test;
class AuthTest {
    @Test
    void discards() {
        AuthService.verify("expired");
    }
}
"#;
    let res = analyze_source("src/test/java/AuthTest.java", Language::Java, service).unwrap();
    assert!(
        res.findings
            .iter()
            .any(|f| f.kind == FindingKind::IgnoredProductionReturn),
        "AuthService.verify is a production call whose result is dropped: {:?}",
        res.findings
    );
}

// @req(CP-36)
#[test]
fn java_method_call_inside_an_assertion_does_not_hide_a_disconnected_assertion() {
    // Escape tracking (a local passed to or mutated by another call is no
    // longer pure) must not treat reads inside the assertion as escapes.
    let src = r#"
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertEquals;
class LenTest {
    @Test
    void localStringLen() {
        String s = "abc";
        assertEquals(3, s.length());
    }
}
"#;
    let res = analyze_source("src/test/java/LenTest.java", Language::Java, src).unwrap();
    assert!(
        res.findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion),
        "{:?}",
        res.findings
    );

    // A local mutated by a call outside the assertion is not pure.
    let src = r#"
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.assertEquals;
class WriterTest {
    @Test
    void writes() {
        StringWriter out = new StringWriter();
        JsonWriter w = new JsonWriter(out);
        w.value(1);
        assertEquals("1", out.toString());
    }
}
"#;
    let res = analyze_source("src/test/java/WriterTest.java", Language::Java, src).unwrap();
    assert!(
        !res.findings
            .iter()
            .any(|f| f.kind == FindingKind::DisconnectedAssertion),
        "{:?}",
        res.findings
    );
}
