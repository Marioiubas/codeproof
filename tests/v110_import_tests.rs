//! v0.11 importers: AegisQ scan, probe, policy-check, bench and diff JSON
//! as acceptance evidence. Fixtures follow the AegisQ v1 schemas.

use codeproof::accept::evidence::{AcceptanceReport, CheckVerdict, EvidenceKind, SubjectKind};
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
