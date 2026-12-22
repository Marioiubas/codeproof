//! v0.11 importers: AegisQ scan, probe, policy-check, bench and diff JSON
//! as acceptance evidence. Fixtures follow the AegisQ v1 schemas.

use codeproof::accept::evidence::{AcceptanceReport, CheckVerdict, EvidenceKind, SubjectKind};
use codeproof::accept::gate::{GateOptions, Outcome, decide};
use codeproof::accept::import::aegisq::{self, ImportOptions, PerFinding};
use codeproof::accept::policy::{Policy, RuleOutcome, evaluate};
use serde_json::{Value, json};
use std::path::PathBuf;

fn write(dir: &tempfile::TempDir, name: &str, v: &Value) -> PathBuf {
    let p = dir.path().join(name);
    std::fs::write(&p, serde_json::to_vec_pretty(v).unwrap()).unwrap();
    p
}

fn finding(path: &str, line: u64, priority: &str, status: &str, fp: &str) -> Value {
    json!({
        "asset": {"type": "algorithm"},
        "algorithm": {"name": "RSA-2048", "family": "rsa", "primitive": "pke",
                      "parameter_set": null, "curve": null, "mode": null,
                      "classical_bits": 112, "nist_quantum_level": 0,
                      "status": status, "oid": null},
        "usage": "key-establishment",
        "location": {"path": path, "line": line},
        "evidence": "RSA.generate(2048)",
        "detector": "py.crypto",
        "confidence": "high",
        "fallback": false,
        "notes": [],
        "assessment": {"priority": priority, "score": 80, "status": status, "exposure": null,
                       "scope": null, "rationale": "Shor-breakable",
                       "recommendation": "Move to ML-KEM"},
        "fingerprint": fp
    })
}

fn private_key(suppressed: bool) -> Value {
    json!({
        "asset": {"type": "key-material", "kind": "private-key", "format": "PKCS#1 RSA"},
        "algorithm": null, "usage": "unknown",
        "location": {"path": "secrets/legacy.pem", "line": 1},
        "evidence": "-----BEGIN RSA PRIVATE KEY-----", "detector": "pem.private-key",
        "confidence": "high", "fallback": false,
        "notes": ["contents not read: AegisQ never decodes private key material"],
        "assessment": {"priority": "critical", "score": 95, "status": "quantum-vulnerable",
                       "exposure": {"horizon": "confidentiality", "horizon_years": 15.0, "probability": 0.45},
                       "scope": null, "rationale": "r", "recommendation": "rotate"},
        "suppressed": if suppressed { json!("test key") } else { Value::Null },
        "fingerprint": "c084947d9872d326"
    })
}

fn scan_doc(findings: Vec<Value>, total: u64, warnings: Vec<&str>) -> Value {
    json!({
        "tool": "aegisq", "schema_version": "1", "version": "1.4.0",
        "generated": "2026-01-01T00:00:00Z", "subject": "bank", "policy_source": null,
        "assumptions": {"crqc_cdf_is_illustrative_default": true},
        "summary": {"total": total, "by_priority": {}, "by_status": {}, "by_asset": {},
                    "action_required": 2, "pq_safe": 0, "suppressed": 0},
        "findings": findings,
        "stats": {"files_scanned": 18, "files_seen": 20, "skipped_binary": 0,
                  "skipped_too_large": 0, "syntax_fallbacks": 1},
        "warnings": warnings
    })
}

fn check<'a>(r: &'a AcceptanceReport, id: &str) -> &'a codeproof::accept::evidence::Check {
    r.checks.iter().find(|c| c.id == id).unwrap_or_else(|| {
        panic!(
            "no check {id}: {:?}",
            r.checks.iter().map(|c| &c.id).collect::<Vec<_>>()
        )
    })
}

fn opts() -> ImportOptions {
    ImportOptions::default()
}

// @req(CP-38)
#[test]
fn scan_counts_come_from_findings_and_are_info() {
    let d = tempfile::tempdir().unwrap();
    let doc = scan_doc(
        vec![
            finding("a.py", 3, "critical", "classically-broken", "f1"),
            finding("b.py", 9, "high", "quantum-vulnerable", "f2"),
            finding("c.py", 1, "info", "hybrid-pq", "f3"),
            private_key(false),
        ],
        4,
        vec![],
    );
    let r = aegisq::import(&write(&d, "scan.json", &doc), &opts()).unwrap();
    assert_eq!(r.subject.kind, SubjectKind::Software);
    assert!(r.checks.iter().all(|c| c.verdict == CheckVerdict::Info));
    assert!(r.checks.iter().all(|c| c.kind == EvidenceKind::Static));
    assert_eq!(
        check(&r, "aegisq.scan.priority.critical").measurements["count"],
        2.0
    );
    assert_eq!(
        check(&r, "aegisq.scan.priority.high").measurements["count_at_or_above"],
        3.0
    );
    // Absent priorities still get a check with 0, so `max = 0` rules resolve.
    assert_eq!(
        check(&r, "aegisq.scan.priority.low").measurements["count"],
        0.0
    );
    // hybrid-pq is normalised to hybrid.
    assert_eq!(
        check(&r, "aegisq.scan.status.hybrid").measurements["count"],
        1.0
    );
    assert_eq!(
        check(&r, "aegisq.scan.private_keys").measurements["count"],
        1.0
    );
    assert_eq!(r.sources[0].kind, "aegisq-scan");
    assert!(r.sources[0].digest.starts_with("sha256:"));
    // Actionable findings get their own check; info findings do not.
    assert!(r.checks.iter().any(|c| c.id.ends_with(".f1")));
    assert!(!r.checks.iter().any(|c| c.id.ends_with(".f3")));
}

// @req(CP-38)
#[test]
fn per_finding_none_and_all() {
    let d = tempfile::tempdir().unwrap();
    let doc = scan_doc(
        vec![
            finding("a.py", 3, "critical", "classically-broken", "f1"),
            finding("c.py", 1, "info", "quantum-resistant", "f3"),
        ],
        2,
        vec![],
    );
    let p = write(&d, "scan.json", &doc);
    let none = aegisq::import(
        &p,
        &ImportOptions {
            per_finding: PerFinding::None,
            ..opts()
        },
    )
    .unwrap();
    assert!(!none.checks.iter().any(|c| c.id.contains(".finding.")));
    let all = aegisq::import(
        &p,
        &ImportOptions {
            per_finding: PerFinding::All,
            ..opts()
        },
    )
    .unwrap();
    assert_eq!(
        all.checks
            .iter()
            .filter(|c| c.id.contains(".finding."))
            .count(),
        2
    );
}

// @req(CP-38)
#[test]
fn partial_scan_withholds_counts() {
    let d = tempfile::tempdir().unwrap();
    let doc = scan_doc(
        vec![finding("a.py", 3, "critical", "classically-broken", "f1")],
        1,
        vec!["could not read vendor/big.bin"],
    );
    let r = aegisq::import(&write(&d, "scan.json", &doc), &opts()).unwrap();
    assert_eq!(r.verdict, CheckVerdict::Inconclusive);
    let c = check(&r, "aegisq.scan.priority.critical");
    assert_eq!(c.verdict, CheckVerdict::Inconclusive);
    assert!(!c.measurements.contains_key("count"));

    // A summary that disagrees with the findings is partial too.
    let doc = scan_doc(
        vec![finding("a.py", 3, "low", "reduced-margin", "f1")],
        5,
        vec![],
    );
    let r = aegisq::import(&write(&d, "scan2.json", &doc), &opts()).unwrap();
    assert_eq!(
        check(&r, "aegisq.scan.summary").verdict,
        CheckVerdict::Inconclusive
    );

    // --strict turns syntax fallbacks into partial coverage.
    let doc = scan_doc(vec![], 0, vec![]);
    let p = write(&d, "scan3.json", &doc);
    assert_eq!(
        check(&aegisq::import(&p, &opts()).unwrap(), "aegisq.scan.summary").verdict,
        CheckVerdict::Info
    );
    let strict = aegisq::import(
        &p,
        &ImportOptions {
            strict: true,
            ..opts()
        },
    )
    .unwrap();
    assert_eq!(
        check(&strict, "aegisq.scan.summary").verdict,
        CheckVerdict::Inconclusive
    );
}

// @req(CP-38)
#[test]
fn suppressed_private_key_still_counts() {
    let d = tempfile::tempdir().unwrap();
    let doc = scan_doc(vec![private_key(true)], 0, vec![]);
    let r = aegisq::import(&write(&d, "scan.json", &doc), &opts()).unwrap();
    assert_eq!(
        check(&r, "aegisq.scan.private_keys").measurements["count"],
        1.0
    );
    assert_eq!(
        check(&r, "aegisq.scan.priority.critical").measurements["count"],
        0.0
    );
}

// @req(CP-38)
#[test]
fn stale_and_reproducible_documents_are_inconclusive() {
    let d = tempfile::tempdir().unwrap();
    let doc = scan_doc(vec![], 0, vec![]);
    let p = write(&d, "scan.json", &doc);
    let r = aegisq::import(
        &p,
        &ImportOptions {
            max_age_days: Some(30),
            ..opts()
        },
    )
    .unwrap();
    assert_eq!(
        check(&r, "aegisq.scan.summary").verdict,
        CheckVerdict::Inconclusive
    );
    let mut doc = doc;
    doc["generated"] = json!("1970-01-01T00:00:00Z");
    let r = aegisq::import(
        &write(&d, "repro.json", &doc),
        &ImportOptions {
            max_age_days: Some(30),
            ..opts()
        },
    )
    .unwrap();
    assert!(
        check(&r, "aegisq.scan.summary")
            .reasons
            .iter()
            .any(|x| x.contains("reproducible"))
    );
}

// @req(CP-38)
#[test]
fn probe_is_observed_infrastructure_evidence() {
    let d = tempfile::tempdir().unwrap();
    let mut doc = scan_doc(
        vec![finding(
            "tls://bank:443",
            0,
            "high",
            "quantum-vulnerable",
            "p1",
        )],
        1,
        vec![],
    );
    doc["live_probe"] = json!(true);
    let r = aegisq::import(&write(&d, "probe.json", &doc), &opts()).unwrap();
    assert_eq!(r.subject.kind, SubjectKind::Infrastructure);
    assert_eq!(
        check(&r, "aegisq.probe.priority.high").kind,
        EvidenceKind::Observed
    );
    assert_eq!(r.sources[0].kind, "aegisq-probe");
}

// @req(CP-38)
#[test]
fn foreign_formats_and_future_versions_are_refused() {
    let d = tempfile::tempdir().unwrap();
    let cbom = write(
        &d,
        "c.json",
        &json!({"bomFormat": "CycloneDX", "specVersion": "1.6"}),
    );
    assert!(
        aegisq::import(&cbom, &opts())
            .unwrap_err()
            .to_string()
            .contains("CBOM")
    );
    let sarif = write(&d, "s.json", &json!({"version": "2.1.0", "runs": []}));
    assert!(
        aegisq::import(&sarif, &opts())
            .unwrap_err()
            .to_string()
            .contains("SARIF")
    );
    let other = write(&d, "o.json", &json!({"tool": "other", "findings": []}));
    assert!(aegisq::import(&other, &opts()).is_err());
    let mut v2 = scan_doc(vec![], 0, vec![]);
    v2["schema_version"] = json!("2");
    assert!(aegisq::import(&write(&d, "v2.json", &v2), &opts()).is_err());
}

fn policy_doc(passed: bool, entries: Vec<Value>) -> Value {
    json!({
        "tool": "aegisq", "schema_version": "1", "format": "aegisq-policy-check", "version": "1.4.0",
        "policy": {"path": "policy.toml", "sha256": "ab", "name": "bank", "description": null,
                   "schema_version": 1,
                   "rules": [
                     {"id": "no-rsa", "action": "deny", "severity": "high", "description": "No RSA",
                      "scope": null, "paths": [], "after": null, "until": null, "source": null},
                     {"id": "legacy-ok", "action": "waive", "severity": null, "description": "Legacy",
                      "scope": null, "paths": ["legacy/**"], "after": null, "until": "2027-01-01", "source": null}
                   ]},
        "report": {"subject": "bank", "generated": "2026-01-01T00:00:00Z", "version": "1.4.0"},
        "as_of": "2026-06-01", "fail_on": null, "passed": passed,
        "summary": {"violations": entries.iter().filter(|e| e["state"] == "violation").count(),
                    "by_severity": {"critical": 0, "high": 0, "medium": 0, "low": 0, "info": 0},
                    "pending": 0, "waived": 0, "suppressed": 0},
        "entries": entries
    })
}

fn entry(rule: &str, state: &str, severity: &str, waived_by: Option<&str>) -> Value {
    json!({
        "state": state, "rule_id": rule, "severity": severity, "description": "d",
        "source": null, "deadline": null, "waived_by": waived_by, "suppression_reason": null,
        "finding": {"fingerprint": "f1", "path": "a.py", "line": 3, "asset": "RSA", "asset_type": "algorithm",
                    "algorithm": "RSA-2048", "family": "rsa", "usage": "key-establishment",
                    "status": "quantum-vulnerable", "priority": "high", "scope": null}
    })
}

// @req(CP-38)
#[test]
fn policy_check_fails_only_on_violations() {
    let d = tempfile::tempdir().unwrap();
    let r = aegisq::import(
        &write(
            &d,
            "p.json",
            &policy_doc(false, vec![entry("no-rsa", "violation", "high", None)]),
        ),
        &opts(),
    )
    .unwrap();
    assert_eq!(check(&r, "aegisq.policy").verdict, CheckVerdict::Fail);
    assert_eq!(
        check(&r, "aegisq.policy.rule.no-rsa").verdict,
        CheckVerdict::Fail
    );
    // The built-in private-key rule always gets a check, and passes here.
    assert_eq!(
        check(&r, "aegisq.policy.rule.aegisq.private-key").verdict,
        CheckVerdict::Pass
    );
    assert_eq!(r.verdict, CheckVerdict::Fail);

    let r = aegisq::import(
        &write(
            &d,
            "w.json",
            &policy_doc(
                true,
                vec![entry("no-rsa", "waived", "high", Some("legacy-ok"))],
            ),
        ),
        &opts(),
    )
    .unwrap();
    assert_eq!(check(&r, "aegisq.policy").verdict, CheckVerdict::Pass);
    assert_eq!(
        check(&r, "aegisq.policy.rule.no-rsa").verdict,
        CheckVerdict::Pass
    );
    assert!(
        r.checks
            .iter()
            .any(|c| c.id == "aegisq.policy.waiver.legacy-ok")
    );
}

// @req(CP-38)
#[test]
fn bench_skip_is_not_pass() {
    let d = tempfile::tempdir().unwrap();
    let kat = |verdicts: &[&str]| {
        json!({
            "schema_version": "1", "format": "aegisq-bench-kat/1",
            "providers": [{"name": "external:openssl", "about": "OpenSSL 3.5"}],
            "vector_sets": [{"name": "ML-KEM encapDecap", "source": "ACVP", "cases": verdicts.len()}],
            "totals": {"pass": verdicts.iter().filter(|v| **v == "pass").count(),
                       "fail": verdicts.iter().filter(|v| **v == "fail").count(),
                       "skip": verdicts.iter().filter(|v| **v == "skip").count()},
            "results": verdicts.iter().enumerate().map(|(i, v)| json!({
                "provider": "external:openssl", "vector_set": "ML-KEM encapDecap",
                "operation": "encapsulation", "parameter_set": "ML-KEM-768",
                "tg_id": 1, "tc_id": i, "verdict": v, "detail": "x"
            })).collect::<Vec<_>>()
        })
    };
    let skip = aegisq::import(&write(&d, "k1.json", &kat(&["skip", "skip"])), &opts()).unwrap();
    assert_eq!(
        check(&skip, "aegisq.bench.kat").verdict,
        CheckVerdict::Inconclusive
    );
    let pass = aegisq::import(&write(&d, "k2.json", &kat(&["pass", "pass"])), &opts()).unwrap();
    assert_eq!(check(&pass, "aegisq.bench.kat").verdict, CheckVerdict::Pass);
    let fail = aegisq::import(&write(&d, "k3.json", &kat(&["pass", "fail"])), &opts()).unwrap();
    assert_eq!(check(&fail, "aegisq.bench.kat").verdict, CheckVerdict::Fail);
}

// @req(CP-38)
#[test]
fn fuzzy_diff_is_inconclusive() {
    let d = tempfile::tempdir().unwrap();
    let side = json!({"subject": "bank", "generated": "2026-01-01T00:00:00Z",
                      "summary": {"total": 1, "by_priority": {}, "by_status": {}, "by_asset": {},
                                  "action_required": 1, "pq_safe": 0, "suppressed": 0}});
    let mut doc = json!({
        "tool": "aegisq", "schema_version": "1", "version": "1.4.0",
        "before": side, "after": side, "counts": {"new": 1},
        "entries": [{"change": "new", "fingerprint": "f9", "asset": "RSA", "location": "a.py:3",
                     "status": "quantum-vulnerable", "priority_before": null, "priority_after": "high"}],
        "warnings": []
    });
    let exact = aegisq::import(&write(&d, "d1.json", &doc), &opts()).unwrap();
    assert_ne!(
        check(&exact, "aegisq.diff").verdict,
        CheckVerdict::Inconclusive
    );
    doc["best_effort"] = json!(true);
    let fuzzy = aegisq::import(&write(&d, "d2.json", &doc), &opts()).unwrap();
    assert_eq!(
        check(&fuzzy, "aegisq.diff").verdict,
        CheckVerdict::Inconclusive
    );
}

// @req(CP-38)
#[test]
fn release_policy_gates_on_imported_counts() {
    let d = tempfile::tempdir().unwrap();
    let policy = Policy::parse(
        r#"
[policy]
name = "pq-readiness"

[[rules]]
id = "no-critical-crypto"
checks = "aegisq.scan.priority.critical"
metric = "count"
max = 0
"#,
    )
    .unwrap();
    let clean = scan_doc(
        vec![finding("a.py", 1, "low", "reduced-margin", "f1")],
        1,
        vec![],
    );
    let r = aegisq::import(&write(&d, "clean.json", &clean), &opts()).unwrap();
    let res = evaluate(&policy, &[r]);
    let rule = res.iter().find(|x| x.rule == "no-critical-crypto").unwrap();
    assert_eq!(rule.outcome, RuleOutcome::Satisfied, "{:?}", rule.reasons);

    let dirty = scan_doc(
        vec![finding("a.py", 1, "critical", "classically-broken", "f1")],
        1,
        vec![],
    );
    let r = aegisq::import(&write(&d, "dirty.json", &dirty), &opts()).unwrap();
    let res = evaluate(&policy, &[r]);
    let rule = res.iter().find(|x| x.rule == "no-critical-crypto").unwrap();
    assert_eq!(rule.outcome, RuleOutcome::Violated);

    // A partial inventory must not satisfy `max = 0`.
    let partial = scan_doc(vec![], 0, vec!["unreadable file"]);
    let r = aegisq::import(&write(&d, "partial.json", &partial), &opts()).unwrap();
    let res = evaluate(&policy, &[r]);
    let rule = res.iter().find(|x| x.rule == "no-critical-crypto").unwrap();
    assert_eq!(rule.outcome, RuleOutcome::Unresolved);
}

/// Real `aegisq policy check --format json` output (AegisQ 1.1.0-dev, a
/// simulated bank, the example NIST IR 8547 policy), evaluated on
/// 2026-12-13 and again on 2036-01-01.
fn real_policy_check(name: &str) -> AcceptanceReport {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/aegisq")
        .join(name);
    aegisq::import(&p, &opts()).unwrap()
}

// @req(CP-38)
#[test]
fn real_policy_check_output_imports_as_aegisq_decided() {
    // 2026: only the private key is a violation; the NIST rules have 64
    // matches whose deadlines have not passed.
    let r = real_policy_check("policy-check-2026.json");
    assert_eq!(r.verdict, CheckVerdict::Fail);
    assert_eq!(r.subject.name, "simulated-bank");
    let policy = check(&r, "aegisq.policy");
    assert_eq!(policy.verdict, CheckVerdict::Fail);
    assert_eq!(policy.measurements["violations"], 1.0);
    assert_eq!(policy.measurements["violations.critical"], 1.0);
    assert_eq!(policy.measurements["pending"], 64.0);
    assert_eq!(policy.attributes["fail_on"], "any");
    assert_eq!(policy.attributes["policy_unreviewed"], "true");
    assert_eq!(
        policy.attributes["policy_sha256"],
        "6631c2f823ef3b73b4a427603747df501c279c6e4a74c0c31edc2ea0d65febf9"
    );
    assert!(r.limitations.iter().any(|l| l.contains("UNREVIEWED")));
    let key = check(&r, "aegisq.policy.rule.aegisq.private-key");
    assert_eq!(key.verdict, CheckVerdict::Fail);
    assert_eq!(key.measurements["violation"], 1.0);
    let sig = check(&r, "aegisq.policy.rule.nist-ir8547-signatures-deprecated");
    assert_eq!(sig.verdict, CheckVerdict::Pass);
    assert_eq!(sig.measurements["pending"], 15.0);
    assert_eq!(sig.attributes["deadline"], "2030-12-31");
    assert!(
        sig.reasons
            .iter()
            .any(|x| x == "15 match(es) become violations after 2030-12-31"),
        "{:?}",
        sig.reasons
    );
    let pending_total: f64 = r
        .checks
        .iter()
        .filter(|c| c.id.starts_with("aegisq.policy.rule.nist-"))
        .map(|c| c.measurements["pending"])
        .sum();
    assert_eq!(pending_total, 64.0);

    // 2036: every deadline has passed; each NIST rule fails on its own count.
    let r = real_policy_check("policy-check-2036.json");
    assert_eq!(r.verdict, CheckVerdict::Fail);
    let policy = check(&r, "aegisq.policy");
    assert_eq!(policy.measurements["violations"], 65.0);
    assert_eq!(policy.measurements["violations.high"], 32.0);
    assert_eq!(policy.measurements["violations.medium"], 32.0);
    assert_eq!(policy.measurements["pending"], 0.0);
    for (rule, n) in [
        ("nist-ir8547-signatures-deprecated", 15.0),
        ("nist-ir8547-signatures-disallowed", 15.0),
        ("nist-ir8547-key-establishment-deprecated", 14.0),
        ("nist-ir8547-key-establishment-disallowed", 14.0),
        ("nist-ir8547-other-deprecated", 3.0),
        ("nist-ir8547-other-disallowed", 3.0),
    ] {
        let c = check(&r, &format!("aegisq.policy.rule.{rule}"));
        assert_eq!(c.verdict, CheckVerdict::Fail, "{rule}");
        assert_eq!(c.measurements["violation"], n, "{rule}");
        assert!(!c.reasons.iter().any(|x| x.contains("become violations")));
    }
}

// @req(CP-38)
#[test]
fn real_policy_check_fixtures_carry_every_schema_required_field() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/aegisq");
    let read = |n: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join(n)).unwrap()).unwrap()
    };
    let schema = read("policy-check.v1.schema.json");
    let required = |ptr: &str| -> Vec<String> {
        schema
            .pointer(ptr)
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    for name in ["policy-check-2026.json", "policy-check-2036.json"] {
        let doc = read(name);
        assert_eq!(doc["schema_version"], "1");
        assert_eq!(doc["format"], "aegisq-policy-check");
        let mut objects = vec![("/required", doc.clone())];
        objects.push(("/$defs/PolicyInfo/required", doc["policy"].clone()));
        objects.push(("/$defs/ReportInfo/required", doc["report"].clone()));
        objects.push(("/$defs/Summary/required", doc["summary"].clone()));
        for r in doc["policy"]["rules"].as_array().unwrap() {
            objects.push(("/$defs/RuleInfo/required", r.clone()));
        }
        let entries = doc["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 65);
        for e in entries {
            objects.push(("/$defs/Entry/required", e.clone()));
            objects.push(("/$defs/FindingRef/required", e["finding"].clone()));
        }
        for (ptr, obj) in objects {
            for key in required(ptr) {
                assert!(obj.get(&key).is_some(), "{name}: {ptr} field {key} missing");
            }
        }
    }
}

// ---------------------------------------------------------------- coverage

const MAX_ZERO: &str = "[policy]\nname = \"crypto\"\n[[rules]]\nid = \"no-critical\"\nchecks = \"aegisq.scan.priority.critical\"\nmetric = \"count\"\nmax = 0\n";

/// A clean-looking scan (no findings, no warnings) with this coverage.
fn covered(coverage: Value) -> Value {
    let mut doc = scan_doc(vec![], 0, vec![]);
    doc["coverage"] = coverage;
    doc
}

fn gate_max_zero(d: &tempfile::TempDir, r: AcceptanceReport) -> Outcome {
    let p = d.path().join("crypto.toml");
    std::fs::write(&p, MAX_ZERO).unwrap();
    decide(&Policy::load(&p).unwrap(), &[r], &GateOptions::default())
        .unwrap()
        .outcome
}

/// Issue 48: an incomplete scan with no findings and no warnings is not an
/// inventory of nothing, whatever AegisQ's own gate or exit status said.
// @req(CP-38) @req(CP-70)
#[test]
fn incomplete_coverage_is_inconclusive_whatever_aegisqs_gate_said() {
    let d = tempfile::tempdir().unwrap();
    let failure =
        json!([{"kind": "unsupported-language", "count": 12, "detail": "12 Swift files"}]);
    let incomplete = [
        json!({"complete": false, "evidence_status": "inconclusive", "coverage_failures": failure}),
        // AegisQ's own gate let it through.
        json!({"complete": false, "evidence_status": "inconclusive", "coverage_failures": failure,
               "gate": {"allow_incomplete": true, "outcome": "passed-for-declared-scope"}}),
        // Contradictory, unknown or malformed records are not complete.
        json!({"complete": true, "evidence_status": "inconclusive"}),
        json!({"complete": true, "coverage_failures": failure}),
        json!({"complete": true, "coverage_failures": "none"}),
        json!({"complete": "true"}),
        json!({"evidence_status": "complete-for-declared-scope"}),
        json!({}),
        json!("complete"),
    ];
    for cov in incomplete {
        let r = aegisq::import(&write(&d, "scan.json", &covered(cov.clone())), &opts()).unwrap();
        for id in ["aegisq.scan.summary", "aegisq.scan.priority.critical"] {
            let c = check(&r, id);
            assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{cov}: {c:#?}");
            assert!(c.measurements.is_empty(), "{cov}: counts must be withheld");
        }
        assert_ne!(gate_max_zero(&d, r), Outcome::Accept, "{cov}");
    }
    let r = aegisq::import(
        &write(
            &d,
            "scan.json",
            &covered(json!({"complete": false, "coverage_failures": failure})),
        ),
        &opts(),
    )
    .unwrap();
    let why = check(&r, "aegisq.scan.summary").reasons.join("\n");
    assert!(why.contains("12 Swift files"), "{why}");
}

/// A scan complete for its declared scope is evaluated normally, and what
/// the scope left out is visible in the acceptance report.
// @req(CP-38) @req(CP-70)
#[test]
fn complete_coverage_keeps_its_verdict_and_shows_exclusions() {
    let d = tempfile::tempdir().unwrap();
    let doc = covered(json!({
        "complete": true,
        "evidence_status": "complete-for-declared-scope",
        "scope": {"include_vendored": false, "exclude": ["legacy/**"]},
        "coverage_failures": [],
        "scope_exclusions": [{"kind": "excluded-path", "count": 3, "detail": "legacy/**", "declared_by": "--exclude"}],
    }));
    let r = aegisq::import(&write(&d, "scan.json", &doc), &opts()).unwrap();
    let c = check(&r, "aegisq.scan.summary");
    assert_eq!(c.verdict, CheckVerdict::Info, "{c:#?}");
    assert_eq!(c.attributes["coverage"], "complete-for-declared-scope");
    assert_eq!(c.attributes["coverage_scope_exclude"], "legacy/**");
    assert_eq!(c.attributes["coverage_scope_include_vendored"], "false");
    assert!(c.attributes["coverage_scope_exclusions"].contains("legacy/**"));
    assert!(
        r.limitations.iter().any(|l| l.contains("legacy/**")),
        "{:?}",
        r.limitations
    );
    assert_eq!(gate_max_zero(&d, r), Outcome::Accept);

    // AegisQ 1.0 reports no coverage: today's checks stay, and it says so.
    let r = aegisq::import(
        &write(&d, "old.json", &scan_doc(vec![], 0, vec![])),
        &opts(),
    )
    .unwrap();
    let c = check(&r, "aegisq.scan.summary");
    assert_eq!(c.verdict, CheckVerdict::Info);
    assert_eq!(c.attributes["coverage"], "not-reported");
    assert!(
        r.limitations
            .iter()
            .any(|l| l.contains("does not report its coverage"))
    );
}

/// A policy check or diff made from an incomplete scan cannot show that
/// something is absent, but a violation it found still fails.
// @req(CP-38) @req(CP-70)
#[test]
fn policy_check_and_diff_from_an_incomplete_scan_do_not_pass() {
    let d = tempfile::tempdir().unwrap();
    let mut doc = policy_doc(true, vec![]);
    let r = aegisq::import(&write(&d, "p.json", &doc), &opts()).unwrap();
    assert_eq!(check(&r, "aegisq.policy").verdict, CheckVerdict::Pass);
    doc["report"]["coverage"] = json!({"complete": false});
    let r = aegisq::import(&write(&d, "p.json", &doc), &opts()).unwrap();
    assert!(
        r.checks
            .iter()
            .all(|c| c.verdict == CheckVerdict::Inconclusive),
        "{:#?}",
        r.checks
    );

    let mut doc = policy_doc(
        false,
        vec![entry("aegisq.private-key", "violation", "critical", None)],
    );
    doc["report"]["coverage"] = json!({"complete": false});
    let r = aegisq::import(&write(&d, "p.json", &doc), &opts()).unwrap();
    assert_eq!(check(&r, "aegisq.policy").verdict, CheckVerdict::Fail);

    let doc = json!({"tool": "aegisq", "schema_version": "1", "counts": {"new": 0},
        "before": {"summary": {}}, "after": {"summary": {}, "coverage": {"complete": false}}});
    let r = aegisq::import(&write(&d, "d.json", &doc), &opts()).unwrap();
    let c = check(&r, "aegisq.diff");
    assert_eq!(c.verdict, CheckVerdict::Inconclusive);
    assert!(c.measurements.is_empty());
}
