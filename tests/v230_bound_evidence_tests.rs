//! v0.23 "bound evidence": approvals bind content, approver and expiry;
//! evidence reports carry a seal a gate can check against a key; a
//! remediation must be judged as strictly and on new evidence; compare
//! sees removed requirements; check-proof sees every input file.

#[path = "support/demo_report.rs"]
mod demo_report;

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, Integrity, Subject, SubjectKind,
    load_report_checked,
};
use codeproof::accept::gate::{
    Approval, Decision, GateOptions, Outcome, changes_digest, content_changes_digest, decide,
};
use codeproof::accept::policy::Policy;
use codeproof::accept::remediation::{RemediationInput, reevaluate};
use codeproof::compare::compare_reports;
use codeproof::model::{Verdict, VerificationReport};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn write(root: &Path, rel: &str, text: &str) -> PathBuf {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    p
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_codeproof"))
}

fn git(root: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(root)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn keypair(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    let key = dir.join(format!("{name}.pem"));
    let pubkey = dir.join(format!("{name}.pub.pem"));
    for args in [
        vec![
            "genpkey".to_string(),
            "-algorithm".into(),
            "ed25519".into(),
            "-out".into(),
            key.display().to_string(),
        ],
        vec![
            "pkey".to_string(),
            "-pubout".into(),
            "-in".into(),
            key.display().to_string(),
            "-out".into(),
            pubkey.display().to_string(),
        ],
    ] {
        assert!(
            Command::new("openssl")
                .args(&args)
                .status()
                .unwrap()
                .success(),
            "openssl with Ed25519 is required"
        );
    }
    (key, pubkey)
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn software(version: &str) -> Subject {
    Subject {
        kind: SubjectKind::Software,
        name: "svc".into(),
        version: Some(version.into()),
        digest: None,
    }
}

fn passing(version: &str) -> AcceptanceReport {
    AcceptanceReport::new(
        software(version),
        vec![
            Check::new("tests.suite", "suite", EvidenceKind::Observed).verdict(CheckVerdict::Pass),
        ],
    )
}

const POLICY: &str = "[policy]\nname = \"svc\"\n[[rules]]\nid = \"t\"\nchecks = \"tests.suite\"\n[protect]\npaths = [\"golden/**\"]\n";

/// A repository with a committed golden file and a passing report.
fn repo() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    let policy = write(&root, "policy.toml", POLICY);
    write(&root, "golden/data.jsonl", "{\"id\":1}\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    let report = write(dir.path(), "report.json", &passing("1").to_json().unwrap());
    (dir, policy, report)
}

fn gate(root: &Path, policy: &Path, report: &Path, extra: &[&str]) -> Output {
    bin()
        .args(["gate", "--policy"])
        .arg(policy)
        .arg("--report")
        .arg(report)
        .arg("--repo")
        .arg(root)
        .args(["--diff", "HEAD"])
        .args(extra)
        .output()
        .unwrap()
}

// @req(CP-51)
#[test]
fn an_approval_covers_the_approved_bytes_only() {
    let (dir, policy, report) = repo();
    let root = dir.path().join("repo");
    let (key, pubkey) = keypair(dir.path(), "approver");
    write(&root, "golden/data.jsonl", "{\"id\":1}\n{\"id\":2}\n");

    let approval = dir.path().join("approval.json");
    let ok = bin()
        .args(["approve", "--policy"])
        .arg(&policy)
        .arg("--repo")
        .arg(&root)
        .args(["--diff", "HEAD", "--approved-by", "reviewer", "--sign-key"])
        .arg(&key)
        .arg("--output")
        .arg(&approval)
        .output()
        .unwrap();
    assert!(ok.status.success(), "{}", text(&ok));
    let a: Approval = serde_json::from_str(&std::fs::read_to_string(&approval).unwrap()).unwrap();
    assert_eq!(a.version, 2);
    assert!(a.expires_at.is_some(), "v2 approvals expire");

    let (ap, pk) = (approval.display().to_string(), pubkey.display().to_string());
    let args = ["--approval", ap.as_str(), "--approver-key", pk.as_str()];
    let accepted = gate(&root, &policy, &report, &args);
    assert_eq!(accepted.status.code(), Some(0), "{}", text(&accepted));
    assert!(text(&accepted).contains("approved by reviewer"));

    // The same paths with different bytes are not what was approved.
    write(&root, "golden/data.jsonl", "{\"id\":1}\n{\"id\":666}\n");
    let replayed = gate(&root, &policy, &report, &args);
    assert_eq!(replayed.status.code(), Some(1), "{}", text(&replayed));
    assert!(text(&replayed).contains("does not cover exactly"));
    write(&root, "golden/data.jsonl", "{\"id\":1}\n{\"id\":2}\n");

    // The approver's name is signed.
    let mut forged = a.clone();
    forged.approved_by = "release-owner".into();
    std::fs::write(&approval, serde_json::to_string(&forged).unwrap()).unwrap();
    let renamed = gate(&root, &policy, &report, &args);
    assert_eq!(renamed.status.code(), Some(1), "{}", text(&renamed));
    assert!(text(&renamed).contains("signature does not verify"));

    // So is the expiry: pushing it out breaks the signature.
    let mut extended = a.clone();
    extended.expires_at = Some("2099-01-01T00:00:00Z".parse().unwrap());
    std::fs::write(&approval, serde_json::to_string(&extended).unwrap()).unwrap();
    let out = gate(&root, &policy, &report, &args);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("signature does not verify"));

    // Deleting a protected file is a change the approval must name too.
    std::fs::remove_file(root.join("golden/data.jsonl")).unwrap();
    std::fs::write(&approval, serde_json::to_string(&a).unwrap()).unwrap();
    let deleted = gate(&root, &policy, &report, &args);
    assert_eq!(deleted.status.code(), Some(1), "{}", text(&deleted));
}

// @req(CP-51)
#[test]
fn expired_and_v1_approvals_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (key, pubkey) = keypair(root, "approver");
    write(root, "golden/data.jsonl", "new\n");
    let touched = vec!["golden/data.jsonl".to_string()];
    let decide_with = |policy_text: &str, approval: Approval| -> Decision {
        let pp = write(root, "policy.toml", policy_text);
        let policy = Policy::load(&pp).unwrap();
        let mut a = approval;
        a.policy_digest = policy.digest.clone();
        // Re-sign over the final policy digest.
        let msg = a.signed_message().unwrap();
        let (key_id, sig) =
            codeproof::artifact::sign_message_ed25519(msg.as_bytes(), &key).unwrap();
        a.key_id = key_id;
        a.signature_hex = sig;
        decide(
            &policy,
            &[passing("1")],
            &GateOptions {
                changed_paths: Some(touched.clone()),
                approval: Some(a),
                approver_key: Some(pubkey.clone()),
                repo_root: Some(root.to_path_buf()),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let v2 = |expires: jiff::Timestamp| Approval {
        version: 2,
        policy_digest: String::new(),
        changes_digest: content_changes_digest(root, &touched).unwrap(),
        approved_by: "reviewer".into(),
        expires_at: Some(expires),
        key_id: String::new(),
        signature_hex: String::new(),
    };
    let hour = jiff::SignedDuration::from_hours(1);
    let fresh = jiff::Timestamp::now().checked_add(hour).unwrap();
    let stale = jiff::Timestamp::now().checked_sub(hour).unwrap();

    let d = decide_with(POLICY, v2(fresh));
    assert_eq!(d.outcome, Outcome::Accept, "{:?}", d.reasons);
    assert_eq!(d.protection.approved_by.as_deref(), Some("reviewer"));

    let d = decide_with(POLICY, v2(stale));
    assert_eq!(d.outcome, Outcome::Block);
    assert!(
        d.reasons.iter().any(|r| r.contains("expired")),
        "{:?}",
        d.reasons
    );

    // A v1 approval names paths only: refused unless the policy opts in.
    let v1 = Approval {
        version: 1,
        policy_digest: String::new(),
        changes_digest: changes_digest(&touched),
        approved_by: "reviewer".into(),
        expires_at: None,
        key_id: String::new(),
        signature_hex: String::new(),
    };
    let d = decide_with(POLICY, v1.clone());
    assert_eq!(d.outcome, Outcome::Block);
    assert!(
        d.reasons.iter().any(|r| r.contains("accept_v1_approvals")),
        "{:?}",
        d.reasons
    );
    let opted_in = format!("{POLICY}accept_v1_approvals = true\n");
    let d = decide_with(&opted_in, v1);
    assert_eq!(d.outcome, Outcome::Accept, "{:?}", d.reasons);

    // An approval read from a pre-v0.23 file (no version field) is v1.
    let old: Approval = serde_json::from_value(json!({
        "policy_digest": "sha256:x", "changes_digest": "sha256:y",
        "approved_by": "r", "key_id": "k", "signature_hex": "00"
    }))
    .unwrap();
    assert_eq!(old.version, 1);

    // A v2 approval cannot be checked without the work tree it binds.
    let pp = write(root, "policy.toml", POLICY);
    let policy = Policy::load(&pp).unwrap();
    let d = decide(
        &policy,
        &[passing("1")],
        &GateOptions {
            changed_paths: Some(touched.clone()),
            approval: Some(v2(fresh)),
            approver_key: Some(pubkey.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(d.outcome, Outcome::Block);
}

// @req(CP-51)
#[test]
fn a_gate_can_require_every_report_to_be_signed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (key, pubkey) = keypair(root, "ci");
    let (other, _) = keypair(root, "other");
    let policy = write(
        root,
        "policy.toml",
        "[policy]\nname = \"svc\"\nrequire_signed_evidence = true\n[[rules]]\nid = \"t\"\nchecks = \"tests.suite\"\n",
    );
    let unsealed = write(root, "unsealed.json", &passing("1").to_json().unwrap());
    let signed = write(root, "signed.json", &passing("1").to_json().unwrap());
    let seal = bin()
        .arg("seal")
        .arg(&signed)
        .arg("--sign-key")
        .arg(&key)
        .output()
        .unwrap();
    assert!(seal.status.success(), "{}", text(&seal));
    let by_other = write(root, "other.json", &passing("1").to_json().unwrap());
    let mut r: AcceptanceReport =
        serde_json::from_str(&std::fs::read_to_string(&by_other).unwrap()).unwrap();
    r.seal(Some(&other)).unwrap();
    std::fs::write(&by_other, r.to_json().unwrap()).unwrap();

    let gate = |report: &Path| {
        bin()
            .args(["gate", "--policy"])
            .arg(&policy)
            .arg("--report")
            .arg(report)
            .arg("--evidence-key")
            .arg(&pubkey)
            .args(["--format", "json"])
            .output()
            .unwrap()
    };
    let ok = gate(&signed);
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok));
    let d: Decision = serde_json::from_slice(&ok.stdout).unwrap();
    assert_eq!(d.evidence.len(), 1);
    assert_eq!(d.evidence[0].integrity, Integrity::Signed);

    for (report, want) in [(&unsealed, "unverified"), (&by_other, "sealed")] {
        let out = gate(report);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out));
        // Read the reason from the decision, not the JSON text, where a
        // Windows path's backslashes are escaped.
        let d: Decision = serde_json::from_slice(&out.stdout).unwrap();
        let wanted = format!("requires signed evidence but {}", report.display());
        assert!(
            d.reasons.iter().any(|r| r.contains(&wanted)),
            "{}",
            text(&out)
        );
        assert!(text(&out).contains(want), "{want}: {}", text(&out));
    }

    // Editing a sealed report breaks the seal: its checks are demoted.
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&signed).unwrap()).unwrap();
    v["checks"][0]["title"] = json!("edited");
    let edited = write(root, "edited.json", &v.to_string());
    let (rep, integrity) = load_report_checked(&edited, Some(&pubkey)).unwrap();
    assert_eq!(integrity.integrity, Integrity::Broken);
    assert_eq!(rep.verdict, CheckVerdict::Inconclusive);
    assert!(rep.checks.iter().all(|c| c.verdict != CheckVerdict::Pass));

    // Without a key the intact seal still shows the report unaltered.
    let (_, integrity) = load_report_checked(&signed, None).unwrap();
    assert_eq!(integrity.integrity, Integrity::Sealed);

    // A library caller that supplies no integrity cannot satisfy the policy.
    let loaded = Policy::load(&policy).unwrap();
    let d = decide(&loaded, &[passing("1")], &GateOptions::default()).unwrap();
    assert_eq!(d.outcome, Outcome::Block);
}

// @req(CP-51)
#[test]
fn signed_verification_reports_are_signed_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let (key, pubkey) = keypair(dir.path(), "ci");
    let original = demo_report::demo_auth_report();
    let mut vr: VerificationReport =
        serde_json::from_str(&std::fs::read_to_string(&original).unwrap()).unwrap();
    codeproof::artifact::sign_report_ed25519(&mut vr, &key).unwrap();
    let p = write(dir.path(), "vr.json", &serde_json::to_string(&vr).unwrap());
    let (_, integrity) = load_report_checked(&p, Some(&pubkey)).unwrap();
    assert_eq!(
        integrity.integrity,
        Integrity::Signed,
        "{:?}",
        integrity.note
    );
    let (_, unsigned_check) = load_report_checked(&original, Some(&pubkey)).unwrap();
    assert_eq!(unsigned_check.integrity, Integrity::Sealed);
    assert!(unsigned_check.note.unwrap().contains("not signed"));
}

fn decision(policy: &Path, report: AcceptanceReport, opts: &GateOptions, key: &Path) -> Decision {
    let loaded = Policy::load(policy).unwrap();
    let mut d = decide(&loaded, &[report], opts).unwrap();
    d.sign(key).unwrap();
    d
}

// @req(CP-51)
#[test]
fn a_remediation_must_be_judged_as_strictly_and_on_new_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (gate_key, gate_pub) = keypair(root, "gate");
    let (_, agent_pub) = keypair(root, "agent");
    let policy = write(root, "policy.toml", POLICY);
    let digest = Policy::load(&policy).unwrap().digest;
    let strict = GateOptions {
        expected_policy_digest: Some(digest),
        changed_paths: Some(vec!["src/lib.rs".into()]),
        changed_paths_from: Some("diff:HEAD".into()),
        ..Default::default()
    };
    let failing = AcceptanceReport::new(
        software("1"),
        vec![
            Check::new("tests.suite", "suite", EvidenceKind::Observed).verdict(CheckVerdict::Fail),
        ],
    );
    let original = decision(&policy, failing, &strict, &gate_key);
    assert_eq!(original.outcome, Outcome::Block);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let (op, fp) = (root.join("o.json"), root.join("f.json"));
    let proposer = vec![agent_pub];
    let eval = |fresh: &Decision| {
        reevaluate(&RemediationInput {
            original: &original,
            original_path: &op,
            fresh,
            fresh_path: &fp,
            gate_key: &gate_pub,
            proposer_keys: &proposer,
        })
        .unwrap()
    };
    let verdict = |r: &AcceptanceReport, id: &str| {
        r.checks
            .iter()
            .find(|c| c.id == format!("remediation.{id}"))
            .unwrap_or_else(|| panic!("no remediation.{id}"))
            .verdict
    };

    let fixed = decision(&policy, passing("2"), &strict, &gate_key);
    let r = eval(&fixed);
    assert_eq!(r.verdict, CheckVerdict::Pass, "{:#?}", r.checks);

    // Re-gated without the protected-path check: the fix could have edited
    // golden data unseen.
    let lax = GateOptions {
        expected_policy_digest: strict.expected_policy_digest.clone(),
        ..Default::default()
    };
    let unchecked = decision(&policy, passing("2"), &lax, &gate_key);
    assert_eq!(unchecked.outcome, Outcome::Accept);
    let r = eval(&unchecked);
    assert_eq!(verdict(&r, "protection_as_strict"), CheckVerdict::Fail);
    assert_eq!(r.verdict, CheckVerdict::Fail);

    // The same subject version and the same evidence is not a fix.
    let same = decision(
        &policy,
        AcceptanceReport::new(
            software("1"),
            vec![
                Check::new("tests.suite", "suite", EvidenceKind::Observed)
                    .verdict(CheckVerdict::Pass),
            ],
        ),
        &strict,
        &gate_key,
    );
    let r = eval(&same);
    assert_eq!(verdict(&r, "evidence_changed"), CheckVerdict::Fail);
}

fn report(ids: &[&str], verdict: Verdict, config_digest: &str) -> VerificationReport {
    let original = demo_report::demo_auth_report();
    let mut vr: VerificationReport =
        serde_json::from_str(&std::fs::read_to_string(&original).unwrap()).unwrap();
    let template = vr.requirements[0].clone();
    vr.requirements = ids
        .iter()
        .map(|id| {
            let mut r = template.clone();
            r.id = id.to_string();
            r
        })
        .collect();
    vr.findings.clear();
    vr.verdict = verdict;
    vr.manifest.config_digest = config_digest.into();
    vr
}

// @req(CP-51)
#[test]
fn compare_sees_removed_requirements_downgrades_and_config_changes() {
    let base = report(&["R-1", "R-2"], Verdict::Pass, "sha256:a");
    let same = compare_reports(&base, &base.clone());
    assert!(!same.has_regressions, "{same:?}");

    let dropped = compare_reports(&base, &report(&["R-1"], Verdict::Pass, "sha256:a"));
    assert!(dropped.has_regressions);
    assert_eq!(dropped.removed_requirements.len(), 1);
    assert!(dropped.removed_requirements[0].starts_with("R-2"));
    let md = codeproof::compare::render_diff_markdown(&dropped);
    assert!(md.contains("Removed Requirements"), "{md}");

    let worse = compare_reports(
        &base,
        &report(&["R-1", "R-2"], Verdict::Inconclusive, "sha256:a"),
    );
    assert!(worse.has_regressions);
    assert_eq!(
        worse.verdict_downgrade.as_deref(),
        Some("PASS -> INCONCLUSIVE")
    );

    let reconfigured = compare_reports(&base, &report(&["R-1", "R-2"], Verdict::Pass, "sha256:b"));
    assert!(reconfigured.has_regressions);
    assert!(reconfigured.config_changed);

    // An improvement is not a downgrade.
    let better = compare_reports(&report(&["R-1", "R-2"], Verdict::Fail, "sha256:a"), &base);
    assert!(better.verdict_downgrade.is_none());
}

// @req(CP-51)
#[test]
fn check_proof_notices_a_changed_test_input() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // .gitignore applies inside a git work tree, as for the mutation sandbox.
    git(root, &["init", "-q"]);
    write(root, "codeproof.toml", "[project]\nname = \"p\"\n");
    write(
        root,
        "src/lib.rs",
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    );
    write(root, "tests/expected.txt", "5\n");
    write(root, "out/ignored.txt", "x\n");
    write(root, ".gitignore", "out/\n");
    let v = bin()
        .arg("verify")
        .arg(root)
        .arg("--skip-tests")
        .output()
        .unwrap();
    assert!(v.status.code().is_some(), "{}", text(&v));
    let check = || bin().arg("check-proof").arg(root).output().unwrap();
    let fresh = check();
    assert!(
        text(&fresh).contains("Input Tree Fresh      : YES"),
        "{}",
        text(&fresh)
    );
    assert_eq!(fresh.status.code(), Some(0), "{}", text(&fresh));

    // Ignored files are not inputs.
    write(root, "out/ignored.txt", "y\n");
    assert_eq!(check().status.code(), Some(0));

    // The expected value is not source code, but it decides the test.
    write(root, "tests/expected.txt", "6\n");
    let stale = check();
    assert_eq!(stale.status.code(), Some(1), "{}", text(&stale));
    let t = text(&stale);
    assert!(t.contains("Source Tree Fresh     : YES"), "{t}");
    assert!(t.contains("Input Tree Fresh      : NO"), "{t}");
}

// @req(CP-51)
#[test]
fn a_deletion_can_be_approved_and_recreating_the_file_voids_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (key, pubkey) = keypair(root, "approver");
    let touched = vec!["golden/data.jsonl".to_string()];
    let pp = write(root, "policy.toml", POLICY);
    let policy = Policy::load(&pp).unwrap();
    let exp = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_hours(1))
        .unwrap();
    let cd = content_changes_digest(root, &touched).unwrap();
    let msg = Approval::message_v2(&policy.digest, &cd, "reviewer", &exp);
    let (key_id, signature_hex) =
        codeproof::artifact::sign_message_ed25519(msg.as_bytes(), &key).unwrap();
    let approval = Approval {
        version: 2,
        policy_digest: policy.digest.clone(),
        changes_digest: cd,
        approved_by: "reviewer".into(),
        expires_at: Some(exp),
        key_id,
        signature_hex,
    };
    let run = || {
        decide(
            &policy,
            &[passing("1")],
            &GateOptions {
                changed_paths: Some(touched.clone()),
                approval: Some(approval.clone()),
                approver_key: Some(pubkey.clone()),
                repo_root: Some(root.to_path_buf()),
                ..Default::default()
            },
        )
        .unwrap()
    };
    assert_eq!(run().outcome, Outcome::Accept, "{:?}", run().reasons);
    write(root, "golden/data.jsonl", "");
    assert_eq!(
        run().outcome,
        Outcome::Block,
        "an empty file is not a deletion"
    );
}

// @req(CP-51)
#[test]
fn any_single_byte_change_to_any_input_changes_the_input_digest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let files = [
        ("src/lib.rs", "pub fn f() {}\n"),
        ("tests/data/expected.json", "{\"a\": 1}\n"),
        ("scripts/check.sh", "#!/bin/sh\nexit 0\n"),
        (".cargo/config.toml", "[build]\n"),
        ("assets/blob.bin", "\u{0}\u{1}\u{2}"),
    ];
    for (rel, text) in files {
        write(root, rel, text);
    }
    let base = codeproof::artifact::input_tree_digest(root).unwrap();
    assert_eq!(base, codeproof::artifact::input_tree_digest(root).unwrap());
    for (rel, text) in files {
        let bytes = text.as_bytes();
        for i in 0..bytes.len() {
            let mut changed = bytes.to_vec();
            changed[i] ^= 0x01;
            std::fs::write(root.join(rel), &changed).unwrap();
            assert_ne!(
                codeproof::artifact::input_tree_digest(root).unwrap(),
                base,
                "{rel} byte {i}"
            );
        }
        std::fs::write(root.join(rel), bytes).unwrap();
    }
    assert_eq!(codeproof::artifact::input_tree_digest(root).unwrap(), base);
    // Renaming a file is a change too; excluded output directories are not.
    std::fs::rename(root.join("assets/blob.bin"), root.join("assets/blob2.bin")).unwrap();
    assert_ne!(codeproof::artifact::input_tree_digest(root).unwrap(), base);
    std::fs::rename(root.join("assets/blob2.bin"), root.join("assets/blob.bin")).unwrap();
    write(root, "target/debug/out", "x");
    write(root, ".codeproof/report.json", "{}");
    assert_eq!(codeproof::artifact::input_tree_digest(root).unwrap(), base);
}

// @req(CP-51)
#[test]
fn every_mutated_approval_field_fails_verification() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (key, pubkey) = keypair(root, "approver");
    let (other, _) = keypair(root, "other");
    write(root, "golden/data.jsonl", "v2\n");
    let touched = vec!["golden/data.jsonl".to_string()];
    let pp = write(root, "policy.toml", POLICY);
    let policy = Policy::load(&pp).unwrap();
    let exp = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_hours(1))
        .unwrap();
    let cd = content_changes_digest(root, &touched).unwrap();
    let msg = Approval::message_v2(&policy.digest, &cd, "reviewer", &exp);
    let (key_id, signature_hex) =
        codeproof::artifact::sign_message_ed25519(msg.as_bytes(), &key).unwrap();
    let good = Approval {
        version: 2,
        policy_digest: policy.digest.clone(),
        changes_digest: cd,
        approved_by: "reviewer".into(),
        expires_at: Some(exp),
        key_id,
        signature_hex,
    };
    let outcome = |a: &Approval| {
        decide(
            &policy,
            &[passing("1")],
            &GateOptions {
                changed_paths: Some(touched.clone()),
                approval: Some(a.clone()),
                approver_key: Some(pubkey.clone()),
                repo_root: Some(root.to_path_buf()),
                ..Default::default()
            },
        )
        .unwrap()
        .outcome
    };
    assert_eq!(outcome(&good), Outcome::Accept);

    let flip = |s: &str| {
        let mut b = s.as_bytes().to_vec();
        let last = b.len() - 1;
        b[last] = if b[last] == b'0' { b'1' } else { b'0' };
        String::from_utf8(b).unwrap()
    };
    let mut variants: Vec<(&str, Approval)> = Vec::new();
    let mut a = good.clone();
    a.version = 3;
    variants.push(("version", a));
    let mut a = good.clone();
    a.version = 1;
    variants.push(("version downgrade", a));
    let mut a = good.clone();
    a.policy_digest = flip(&a.policy_digest);
    variants.push(("policy_digest", a));
    let mut a = good.clone();
    a.changes_digest = flip(&a.changes_digest);
    variants.push(("changes_digest", a));
    let mut a = good.clone();
    a.approved_by.push('x');
    variants.push(("approved_by", a));
    let mut a = good.clone();
    a.expires_at = Some(exp.checked_add(jiff::SignedDuration::from_secs(1)).unwrap());
    variants.push(("expires_at", a));
    let mut a = good.clone();
    a.expires_at = None;
    variants.push(("no expiry", a));
    let mut a = good.clone();
    a.key_id = flip(&a.key_id);
    variants.push(("key_id", a));
    let mut a = good.clone();
    a.signature_hex = flip(&a.signature_hex);
    variants.push(("signature", a));
    let mut a = good.clone();
    let (kid, sig) = codeproof::artifact::sign_message_ed25519(msg.as_bytes(), &other).unwrap();
    a.key_id = kid;
    a.signature_hex = sig;
    variants.push(("signed by another key", a));
    for (what, a) in &variants {
        assert_eq!(outcome(a), Outcome::Block, "mutated {what} still accepted");
    }
}

// ---------------------------------------------------------------------------
// Found by the v0.23 debug pass
// ---------------------------------------------------------------------------

// @req(CP-51)
#[test]
fn a_protected_file_is_hashed_under_its_exact_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // `a\b` is one file name on Unix; it must not be read as `a/b`.
    let name = if cfg!(windows) { "a_b" } else { "a\\b" };
    let rel = format!("protected/{name}");
    write(root, &rel, "reviewed");
    let before = content_changes_digest(root, std::slice::from_ref(&rel)).unwrap();
    write(root, &rel, "EVIL unreviewed");
    assert_ne!(
        content_changes_digest(root, std::slice::from_ref(&rel)).unwrap(),
        before
    );
    // Paths that leave the repository are refused, not hashed.
    for bad in ["../outside", "/etc/hostname", "protected/../../x"] {
        assert!(
            content_changes_digest(root, &[bad.to_string()]).is_err(),
            "{bad}"
        );
    }
    // A changed path that is a plain directory cannot be bound to content.
    std::fs::create_dir_all(root.join("protected/dir")).unwrap();
    git(root, &["init", "-q"]);
    assert!(content_changes_digest(root, &["protected/dir".to_string()]).is_err());
}

// @req(CP-51)
#[test]
fn a_submodule_is_bound_to_its_checked_out_commit() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q"]);
    write(&sub, "f", "1");
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-qm", "a"]);
    let paths = vec!["sub".to_string()];
    let a = content_changes_digest(dir.path(), &paths).unwrap();
    write(&sub, "f", "2");
    git(&sub, &["commit", "-qam", "b"]);
    assert_ne!(content_changes_digest(dir.path(), &paths).unwrap(), a);
}

// @req(CP-51)
#[test]
fn the_gate_sees_untracked_protected_files_and_policy_edits_from_a_subdirectory() {
    let (dir, policy, report) = repo();
    let root = dir.path().join("repo");
    write(&root, "sub/keep.txt", "x");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "sub"]);
    write(&root, "golden/new.jsonl", "evil\n");
    std::fs::write(&policy, format!("{POLICY}# loosened\n")).unwrap();
    let out = gate(&root.join("sub"), &policy, &report, &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    let t = text(&out);
    assert!(t.contains("golden/new.jsonl"), "{t}");
    assert!(t.contains("policy.toml"), "{t}");
}

// @req(CP-51)
#[test]
fn a_sealed_report_with_extreme_floats_stays_sealed() {
    let dir = tempfile::tempdir().unwrap();
    let (key, pubkey) = keypair(dir.path(), "ci");
    let mut r = passing("1");
    let c = &mut r.checks[0];
    for (i, v) in [
        5.3282475796293524e-09,
        2.2790121708605243e+274,
        1e-300,
        0.1 + 0.2,
    ]
    .into_iter()
    .enumerate()
    {
        c.measurements.insert(format!("m{i}"), v);
    }
    let p = write(dir.path(), "fl.json", &r.to_json().unwrap());
    let s = bin()
        .arg("seal")
        .arg(&p)
        .arg("--sign-key")
        .arg(&key)
        .output()
        .unwrap();
    assert!(s.status.success(), "{}", text(&s));
    let (loaded, integrity) = load_report_checked(&p, Some(&pubkey)).unwrap();
    assert_eq!(
        integrity.integrity,
        Integrity::Signed,
        "{:?}",
        integrity.note
    );
    assert_eq!(loaded.verdict, CheckVerdict::Pass);
}

// @req(CP-51)
#[test]
fn input_digest_covers_tracked_files_that_ignore_rules_match_and_skips_caches() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    write(root, ".gitignore", "*.log\n");
    write(root, ".ignore", "tests/\n");
    write(root, "tests/data/expected.log", "3\n");
    write(root, "tests/test_a.py", "def test_a(): assert True\n");
    git(root, &["add", "-f", "-A"]);
    git(root, &["add", "-f", "tests/data/expected.log"]);
    git(root, &["commit", "-qm", "i"]);
    let base = codeproof::artifact::input_tree_digest(root).unwrap();
    write(root, "tests/data/expected.log", "4\n");
    assert_ne!(codeproof::artifact::input_tree_digest(root).unwrap(), base);
    write(root, "tests/data/expected.log", "3\n");
    write(root, "tests/test_a.py", "def test_a(): pass\n");
    assert_ne!(codeproof::artifact::input_tree_digest(root).unwrap(), base);
    write(root, "tests/test_a.py", "def test_a(): assert True\n");
    assert_eq!(codeproof::artifact::input_tree_digest(root).unwrap(), base);
    // Caches a test run writes anywhere in the tree are outputs.
    write(root, "pkg/__pycache__/m.cpython-312.pyc", "x");
    write(root, "pkg/.pytest_cache/v", "x");
    write(root, ".pytest_cache/v", "x");
    assert_eq!(codeproof::artifact::input_tree_digest(root).unwrap(), base);
}

// @req(CP-51)
#[test]
fn reformatting_a_report_is_not_new_evidence_and_a_supplied_list_is_not_a_diff() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let p1 = write(root, "a.json", &passing("1").to_json().unwrap());
    let compact = serde_json::to_string(
        &serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&p1).unwrap()).unwrap(),
    )
    .unwrap();
    let p2 = write(root, "b.json", &compact);
    let (_, i1) = load_report_checked(&p1, None).unwrap();
    let (_, i2) = load_report_checked(&p2, None).unwrap();
    assert_eq!(i1.digest, i2.digest, "same report, different whitespace");

    let (gate_key, gate_pub) = keypair(root, "gate");
    let policy = write(root, "policy.toml", POLICY);
    let digest = Policy::load(&policy).unwrap().digest;
    let from_git = GateOptions {
        expected_policy_digest: Some(digest.clone()),
        changed_paths: Some(vec![]),
        changed_paths_from: Some("diff:HEAD".into()),
        ..Default::default()
    };
    let failing = AcceptanceReport::new(
        software("1"),
        vec![
            Check::new("tests.suite", "suite", EvidenceKind::Observed).verdict(CheckVerdict::Fail),
        ],
    );
    let original = decision(&policy, failing, &from_git, &gate_key);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let listed = GateOptions {
        expected_policy_digest: Some(digest),
        changed_paths: Some(vec![]),
        ..Default::default()
    };
    let fresh = decision(&policy, passing("2"), &listed, &gate_key);
    assert_eq!(fresh.protection.changed_paths_from.as_deref(), Some("list"));
    let (op, fp) = (root.join("o.json"), root.join("f.json"));
    let r = reevaluate(&RemediationInput {
        original: &original,
        original_path: &op,
        fresh: &fresh,
        fresh_path: &fp,
        gate_key: &gate_pub,
        proposer_keys: &[],
    })
    .unwrap();
    let c = r
        .checks
        .iter()
        .find(|c| c.id == "remediation.protection_as_strict")
        .unwrap();
    assert_eq!(c.verdict, CheckVerdict::Fail, "{:?}", c.reasons);
}

// @req(CP-51)
#[test]
fn compare_survives_a_non_ascii_tree_hash() {
    let mut base = report(&["R-1"], Verdict::Pass, "sha256:a");
    base.source_tree_hash = "aéééééééééééé".into();
    let mut cur = report(&["R-1"], Verdict::Pass, "sha256:a");
    cur.requirements[0].status = codeproof::model::EvidenceStatus::Failed;
    base.requirements[0].status = codeproof::model::EvidenceStatus::Verified;
    cur.requirements[0].runtime_evidence = codeproof::model::RuntimeEvidenceStatus::NotExecuted;
    let d = compare_reports(&base, &cur);
    assert!(d.has_regressions);
    assert_eq!(d.invalidated_requirements.len(), 1, "{d:?}");
    assert!(d.invalidated_requirements[0].contains("aéééééééééé"));
}
