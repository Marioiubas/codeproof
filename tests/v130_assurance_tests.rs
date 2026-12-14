//! v0.13 assurance: Kubernetes and Terraform manifest checks, signed
//! attestations (reviewer labels, golden-set additions), remediation
//! re-evaluation, adversarial candidates, and formal-tool importers.

use codeproof::accept::attest;
use codeproof::accept::eval::adversarial::{self, GenerateOptions};
use codeproof::accept::eval::model::Scorer;
use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::gate::{
    Approval, Decision, GateOptions, Outcome, content_changes_digest, decide,
};
use codeproof::accept::import::formal::{self, FormalOptions, Tool};
use codeproof::accept::manifests::{self, ManifestOptions};
use codeproof::accept::policy::Policy;
use codeproof::accept::remediation::{RemediationInput, reevaluate};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

fn keypair(dir: &Path, name: &str) -> Option<(PathBuf, PathBuf)> {
    let key = dir.join(format!("{name}.pem"));
    let pubkey = dir.join(format!("{name}.pub.pem"));
    let ok = Command::new("openssl")
        .args(["genpkey", "-algorithm", "ed25519", "-out"])
        .arg(&key)
        .status()
        .is_ok_and(|s| s.success())
        && Command::new("openssl")
            .args(["pkey", "-pubout", "-in"])
            .arg(&key)
            .arg("-out")
            .arg(&pubkey)
            .status()
            .is_ok_and(|s| s.success());
    if ok {
        return Some((key, pubkey));
    }
    if cfg!(target_os = "linux") {
        panic!("openssl with Ed25519 is required on Linux");
    }
    None
}

fn verdict(r: &AcceptanceReport, id: &str) -> CheckVerdict {
    r.checks
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| {
            panic!(
                "no check {id}; have {:?}",
                r.checks.iter().map(|c| &c.id).collect::<Vec<_>>()
            )
        })
        .verdict
}

fn check<'a>(r: &'a AcceptanceReport, id: &str) -> &'a Check {
    r.checks.iter().find(|c| c.id == id).unwrap()
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

// ---------------------------------------------------------------------------
// manifests
// ---------------------------------------------------------------------------

fn hardened_container(image: &str) -> serde_json::Value {
    json!({
        "name": "app",
        "image": image,
        "securityContext": {
            "runAsNonRoot": true,
            "allowPrivilegeEscalation": false,
            "readOnlyRootFilesystem": true,
            "capabilities": {"drop": ["ALL"]}
        },
        "resources": {"limits": {"cpu": "500m", "memory": "256Mi"}}
    })
}

// @req(CP-40)
#[test]
fn kubernetes_rules_pass_a_hardened_deployment_and_name_each_violation() {
    let dir = tempfile::tempdir().unwrap();
    let good = json!({
        "kind": "Deployment",
        "metadata": {"name": "api", "namespace": "prod"},
        "spec": {"template": {"spec": {"containers": [
            hardened_container("registry:5000/api@sha256:aaaa")
        ]}}}
    });
    let mut bad_c = hardened_container("nginx:latest");
    bad_c["securityContext"]["privileged"] = json!(true);
    bad_c["securityContext"]["allowPrivilegeEscalation"] = json!(true);
    bad_c["securityContext"]["capabilities"]["add"] = json!(["SYS_ADMIN"]);
    bad_c["resources"] = json!({});
    let bad = json!({
        "kind": "CronJob",
        "metadata": {"name": "batch"},
        "spec": {"jobTemplate": {"spec": {"template": {"spec": {
            "hostNetwork": true,
            "securityContext": {"runAsUser": 0},
            "containers": [bad_c]
        }}}}}
    });
    let list = json!({"kind": "List", "items": [good, bad, {"kind": "Service", "metadata": {"name": "api"}}]});
    let p = write(dir.path(), "objs.json", &list.to_string());
    let r = manifests::check(&p, None, &ManifestOptions::default()).unwrap();

    for rule in manifests::K8S_RULES {
        assert_eq!(
            verdict(&r, &format!("k8s.Deployment.prod.api.{rule}")),
            CheckVerdict::Pass,
            "{rule}"
        );
    }
    for rule in [
        "run_as_non_root",
        "privileged",
        "privilege_escalation",
        "resource_limits",
        "image_pinned",
        "host_namespaces",
        "capabilities",
    ] {
        assert_eq!(
            verdict(&r, &format!("k8s.CronJob.default.batch.{rule}")),
            CheckVerdict::Fail,
            "{rule}"
        );
    }
    assert_eq!(
        verdict(&r, "k8s.CronJob.default.batch.read_only_root_fs"),
        CheckVerdict::Pass
    );
    let caps = check(&r, "k8s.CronJob.default.batch.capabilities");
    assert!(caps.reasons.iter().any(|x| x.contains("SYS_ADMIN")));
    let summary = check(&r, "k8s.summary");
    assert_eq!(summary.measurements["workloads"], 2.0);
    assert_eq!(summary.measurements["other_objects"], 1.0);
    assert!(r.checks.iter().all(|c| c.kind == EvidenceKind::Static));
    assert_eq!(r.subject.kind, SubjectKind::Infrastructure);
    assert_eq!(r.verdict, CheckVerdict::Fail);

    // A tag passes with a note unless digests are required; --skip reports
    // a rule as info instead of judging it.
    let tagged = json!({"kind": "Pod", "metadata": {"name": "p"}, "spec": {"containers": [
        hardened_container("ghcr.io/acme/api:1.4.2")
    ]}});
    let p = write(dir.path(), "pod.json", &tagged.to_string());
    let r = manifests::check(&p, None, &ManifestOptions::default()).unwrap();
    assert_eq!(
        verdict(&r, "k8s.Pod.default.p.image_pinned"),
        CheckVerdict::Pass
    );
    assert!(check(&r, "k8s.Pod.default.p.image_pinned").reasons[0].contains("tag"));
    let strict = ManifestOptions {
        require_digest: true,
        skip: ["read_only_root_fs".to_string()].into(),
        ..Default::default()
    };
    let r = manifests::check(&p, None, &strict).unwrap();
    assert_eq!(
        verdict(&r, "k8s.Pod.default.p.image_pinned"),
        CheckVerdict::Fail
    );
    assert_eq!(
        verdict(&r, "k8s.Pod.default.p.read_only_root_fs"),
        CheckVerdict::Info
    );
    assert!(
        manifests::check(
            &p,
            None,
            &ManifestOptions {
                skip: ["no_such_rule".to_string()].into(),
                ..Default::default()
            }
        )
        .is_err()
    );
}

// @req(CP-40)
#[test]
fn terraform_plan_counts_changes_and_fails_open_ingress() {
    let dir = tempfile::tempdir().unwrap();
    let plan = json!({
        "format_version": "1.2",
        "terraform_version": "1.9.0",
        "resource_changes": [
            {"address": "aws_security_group.web", "mode": "managed", "type": "aws_security_group",
             "change": {"actions": ["create"], "after": {"ingress": [
                 {"cidr_blocks": ["0.0.0.0/0"], "from_port": 443, "to_port": 443, "protocol": "tcp"}
             ]}}},
            {"address": "aws_security_group_rule.ssh", "mode": "managed", "type": "aws_security_group_rule",
             "change": {"actions": ["update"], "after": {"type": "ingress", "cidr_blocks": ["0.0.0.0/0"],
                 "from_port": 22, "to_port": 22, "protocol": "tcp"}}},
            {"address": "google_compute_firewall.internal", "mode": "managed", "type": "google_compute_firewall",
             "change": {"actions": ["create"], "after": {"source_ranges": ["10.0.0.0/8"],
                 "allow": [{"protocol": "tcp", "ports": ["80"]}]}}},
            {"address": "aws_db_instance.main", "mode": "managed", "type": "aws_db_instance",
             "change": {"actions": ["delete", "create"], "after": {}}},
            {"address": "aws_s3_bucket.logs", "mode": "managed", "type": "aws_s3_bucket",
             "change": {"actions": ["delete"], "after": null}},
            {"address": "data.aws_ami.x", "mode": "data", "type": "aws_ami",
             "change": {"actions": ["read"]}}
        ]
    });
    let p = write(dir.path(), "plan.json", &plan.to_string());
    let r = manifests::check(&p, None, &ManifestOptions::default()).unwrap();
    let changes = check(&r, "terraform.changes");
    assert_eq!(changes.verdict, CheckVerdict::Info);
    assert_eq!(changes.measurements["creates"], 2.0);
    assert_eq!(changes.measurements["updates"], 1.0);
    assert_eq!(changes.measurements["deletes"], 1.0);
    assert_eq!(changes.measurements["replacements"], 1.0);
    assert!(
        changes
            .reasons
            .iter()
            .any(|x| x.contains("aws_db_instance.main is replaced"))
    );
    assert_eq!(
        verdict(&r, "terraform.ingress.aws_security_group.web"),
        CheckVerdict::Fail
    );
    assert_eq!(
        verdict(&r, "terraform.ingress.aws_security_group_rule.ssh"),
        CheckVerdict::Fail
    );
    assert_eq!(
        verdict(&r, "terraform.ingress.google_compute_firewall.internal"),
        CheckVerdict::Pass
    );

    // 443 may be allowed; 22 still fails.
    let opts = ManifestOptions {
        allow_open_ports: [443].into(),
        ..Default::default()
    };
    let r = manifests::check(&p, None, &opts).unwrap();
    assert_eq!(
        verdict(&r, "terraform.ingress.aws_security_group.web"),
        CheckVerdict::Pass
    );
    assert_eq!(
        verdict(&r, "terraform.ingress.aws_security_group_rule.ssh"),
        CheckVerdict::Fail
    );

    // A policy can bound destruction through the info check's measurement.
    let policy = Policy::parse(
        "[policy]\nname = \"infra\"\n[[rules]]\nid = \"no-destroy\"\nchecks = \"terraform.changes\"\nmetric = \"deletes\"\nmax = 0\n",
    )
    .unwrap();
    let results = codeproof::accept::policy::evaluate(&policy, &[r]);
    assert_eq!(
        results[0].outcome,
        codeproof::accept::policy::RuleOutcome::Violated
    );

    // YAML or other JSON is refused with a hint, not misread.
    let y = write(dir.path(), "x.yaml", "kind: Pod\n");
    assert!(manifests::check(&y, None, &ManifestOptions::default()).is_err());
    let other = write(dir.path(), "o.json", "{\"hello\": 1}");
    assert!(manifests::check(&other, None, &ManifestOptions::default()).is_err());
}

// ---------------------------------------------------------------------------
// attestations and signed labels
// ---------------------------------------------------------------------------

// @req(CP-40)
#[test]
fn attestations_bind_bytes_purpose_and_key_and_sign_judge_labels() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = keypair(dir.path(), "reviewer") else {
        return;
    };
    let (_, other_pub) = keypair(dir.path(), "other").unwrap();
    let labels = write(
        dir.path(),
        "human.jsonl",
        "{\"id\":1,\"label\":\"pass\",\"reviewer\":\"a\"}\n",
    );
    let att = attest::sign(&labels, attest::HUMAN_LABELS, &key, Some("alice".into())).unwrap();
    assert!(
        attest::verify(&att, &labels, attest::HUMAN_LABELS, &pubkey)
            .unwrap()
            .is_ok()
    );
    // Wrong purpose, wrong key, or changed bytes: rejected.
    assert!(
        attest::verify(&att, &labels, attest::GOLDEN_ADDITIONS, &pubkey)
            .unwrap()
            .is_err()
    );
    assert!(
        attest::verify(&att, &labels, attest::HUMAN_LABELS, &other_pub)
            .unwrap()
            .is_err()
    );
    let mut forged = att.clone();
    forged.purpose = attest::GOLDEN_ADDITIONS.into();
    assert!(
        attest::verify(&forged, &labels, attest::GOLDEN_ADDITIONS, &pubkey)
            .unwrap()
            .is_err(),
        "the purpose is inside the signed message"
    );
    std::fs::write(
        &labels,
        "{\"id\":1,\"label\":\"fail\",\"reviewer\":\"a\"}\n",
    )
    .unwrap();
    assert!(
        attest::verify(&att, &labels, attest::HUMAN_LABELS, &pubkey)
            .unwrap()
            .is_err()
    );

    // End to end: `eval judge` records the signing key when the attestation
    // holds, and refuses to run when it does not.
    let bin = env!("CARGO_BIN_EXE_codeproof");
    let judge = write(dir.path(), "judge.jsonl", "{\"id\":1,\"label\":\"pass\"}\n");
    let st = Command::new(bin)
        .args([
            "attest",
            "sign",
            "--purpose",
            "human-labels",
            "--signer",
            "alice",
            "--key",
        ])
        .arg(&key)
        .arg(&labels)
        .status()
        .unwrap();
    assert!(st.success());
    let run = |att_key: &Path| {
        Command::new(bin)
            .args([
                "--color",
                "never",
                "eval",
                "judge",
                "--subject",
                "m",
                "--name",
                "j",
                "--judge",
            ])
            .arg(&judge)
            .arg("--human")
            .arg(&labels)
            .arg("--human-attestation")
            .arg(dir.path().join("human.jsonl.att.json"))
            .arg("--reviewer-key")
            .arg(att_key)
            .output()
            .unwrap()
    };
    let ok = run(&pubkey);
    let report: AcceptanceReport = serde_json::from_slice(&ok.stdout).unwrap();
    let cal = check(&report, "judge.j.calibration");
    assert!(cal.attributes.contains_key("human_labels_key_id"));
    assert!(!cal.reasons.iter().any(|r| r.contains("not signed")));
    let bad = run(&other_pub);
    assert_eq!(
        bad.status.code(),
        Some(2),
        "an invalid attestation is an error"
    );
    assert!(String::from_utf8_lossy(&bad.stderr).contains("rejected"));
}

// ---------------------------------------------------------------------------
// remediation
// ---------------------------------------------------------------------------

fn sw(verdict: CheckVerdict) -> AcceptanceReport {
    AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Software,
            name: "svc".into(),
            // A different build per verdict: a fix is new evidence (v0.23).
            version: Some(format!("build-{verdict:?}")),
            digest: None,
        },
        vec![Check::new("tests.suite", "t", EvidenceKind::Observed).verdict(verdict)],
    )
}

fn signed(
    policy: &codeproof::accept::policy::LoadedPolicy,
    v: CheckVerdict,
    opts: &GateOptions,
    key: &Path,
) -> Decision {
    let mut d = decide(policy, &[sw(v)], opts).unwrap();
    d.sign(key).unwrap();
    d
}

// @req(CP-40)
#[test]
fn remediation_needs_same_policy_a_newer_accept_and_an_independent_approver() {
    let dir = tempfile::tempdir().unwrap();
    let Some((gate_key, gate_pub)) = keypair(dir.path(), "gate") else {
        return;
    };
    let (agent_key, agent_pub) = keypair(dir.path(), "agent").unwrap();
    let (human_key, _) = keypair(dir.path(), "human").unwrap();
    let text = "[policy]\nname = \"svc\"\n[[rules]]\nid = \"t\"\nchecks = \"tests.suite\"\n[protect]\npaths = [\"tests/**\"]\n";
    let pp = write(dir.path(), "policy.toml", text);
    let policy = Policy::load(&pp).unwrap();
    let pinned = GateOptions {
        expected_policy_digest: Some(policy.digest.clone()),
        changed_paths: Some(vec!["src/lib.rs".into()]),
        changed_paths_from: Some("diff:HEAD".into()),
        ..Default::default()
    };
    let original = signed(&policy, CheckVerdict::Fail, &pinned, &gate_key);
    assert_eq!(original.outcome, Outcome::Block);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let fresh = signed(&policy, CheckVerdict::Pass, &pinned, &gate_key);
    let (op, fp) = (dir.path().join("o.json"), dir.path().join("f.json"));
    let proposer = vec![agent_pub.clone()];
    let eval = |o: &Decision, f: &Decision, gate: &Path| {
        reevaluate(&RemediationInput {
            original: o,
            original_path: &op,
            fresh: f,
            fresh_path: &fp,
            gate_key: gate,
            proposer_keys: &proposer,
        })
        .unwrap()
    };

    let r = eval(&original, &fresh, &gate_pub);
    assert_eq!(r.verdict, CheckVerdict::Pass, "{:#?}", r.checks);

    // Swapped order: the "fresh" accept is older than the block.
    let r = eval(&fresh, &original, &gate_pub);
    assert_eq!(verdict(&r, "remediation.newer"), CheckVerdict::Fail);
    assert_eq!(verdict(&r, "remediation.outcome"), CheckVerdict::Fail);
    assert_eq!(
        verdict(&r, "remediation.original_not_accepted"),
        CheckVerdict::Inconclusive
    );

    // A fix judged under a relaxed policy does not count.
    let relaxed = write(
        dir.path(),
        "relaxed.toml",
        "[policy]\nname = \"svc\"\n[[rules]]\nid = \"t\"\nchecks = \"tests.*\"\n",
    );
    let rp = Policy::load(&relaxed).unwrap();
    let lax = signed(&rp, CheckVerdict::Pass, &GateOptions::default(), &gate_key);
    let r = eval(&original, &lax, &gate_pub);
    assert_eq!(verdict(&r, "remediation.same_policy"), CheckVerdict::Fail);

    // Tampering with the fresh record breaks integrity.
    let mut forged = fresh.clone();
    forged.outcome = Outcome::Accept;
    forged.reasons.push("edited".into());
    let r = eval(&original, &forged, &gate_pub);
    assert_eq!(verdict(&r, "remediation.integrity"), CheckVerdict::Fail);

    // The proposer approving its own change to protected paths is refused;
    // a separate reviewer's approval is accepted.
    let touched = vec!["tests/a_test.rs".to_string()];
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(repo.join("tests")).unwrap();
    std::fs::write(repo.join("tests/a_test.rs"), "// changed\n").unwrap();
    let approve = |key: &Path, by: &str| {
        let cd = content_changes_digest(&repo, &touched).unwrap();
        let exp = jiff::Timestamp::now()
            .checked_add(jiff::SignedDuration::from_hours(1))
            .unwrap();
        let (key_id, sig) = codeproof::artifact::sign_message_ed25519(
            Approval::message_v2(&policy.digest, &cd, by, &exp).as_bytes(),
            key,
        )
        .unwrap();
        Approval {
            version: 2,
            policy_digest: policy.digest.clone(),
            changes_digest: cd,
            approved_by: by.into(),
            expires_at: Some(exp),
            key_id,
            signature_hex: sig,
        }
    };
    for (key, by, want) in [
        (&agent_key, "agent", CheckVerdict::Fail),
        (&human_key, "reviewer", CheckVerdict::Pass),
    ] {
        let approver_pub = key.with_extension("pub.pem");
        let opts = GateOptions {
            expected_policy_digest: Some(policy.digest.clone()),
            changed_paths: Some(touched.clone()),
            changed_paths_from: Some("diff:HEAD".into()),
            approval: Some(approve(key, by)),
            approver_key: Some(approver_pub),
            repo_root: Some(repo.clone()),
            ..Default::default()
        };
        let d = signed(&policy, CheckVerdict::Pass, &opts, &gate_key);
        assert_eq!(d.outcome, Outcome::Accept, "{by}: {:?}", d.reasons);
        assert!(d.protection.approver_key_id.is_some());
        let r = eval(&original, &d, &gate_pub);
        assert_eq!(verdict(&r, "remediation.independent"), want, "{by}");
    }

    // The proposer's key cannot double as the gate key.
    let self_signed = signed(&policy, CheckVerdict::Pass, &pinned, &agent_key);
    let self_original = signed(&policy, CheckVerdict::Fail, &pinned, &agent_key);
    let r = eval(&self_original, &self_signed, &agent_pub);
    assert_eq!(verdict(&r, "remediation.independent"), CheckVerdict::Fail);
}

// ---------------------------------------------------------------------------
// adversarial candidates
// ---------------------------------------------------------------------------

// @req(CP-40)
#[test]
fn adversarial_candidates_are_deterministic_pending_and_promoted_only_when_signed() {
    let dir = tempfile::tempdir().unwrap();
    let ds = write(
        dir.path(),
        "ds.jsonl",
        &[
            json!({"id": "a", "input": "Refund the customer for order 1234, please.", "expected": "refund"}),
            json!({"id": "b", "input": {"text": "Cancel my subscription today"}, "expected": "cancel"}),
            json!({"id": "c", "input": "Where is my parcel?", "expected": "track"}),
            json!({"id": "d", "input": 42, "expected": "other"}),
        ]
        .iter()
        .map(|v| v.to_string() + "\n")
        .collect::<String>(),
    );
    let preds = write(
        dir.path(),
        "p.jsonl",
        &[
            json!({"id": "a", "output": "cancel"}), // failing
            json!({"id": "b", "output": "cancel", "confidence": 0.4}), // near miss
            json!({"id": "c", "output": "track", "confidence": 0.99}), // confident and right
            json!({"id": "d", "error": "timeout"}), // failing, nothing to perturb
        ]
        .iter()
        .map(|v| v.to_string() + "\n")
        .collect::<String>(),
    );
    let opts = GenerateOptions {
        scorer: Scorer::Exact,
        tolerance: 0.0,
        near_miss_confidence: 0.6,
        perturbations: adversarial::PERTURBATIONS
            .iter()
            .map(|s| s.to_string())
            .collect(),
    };
    let g = adversarial::generate(&ds, &preds, &opts).unwrap();
    assert_eq!((g.failing, g.near_miss, g.skipped), (2, 1, 1));
    assert!(
        g.candidates
            .iter()
            .all(|c| c.status == adversarial::PENDING)
    );
    assert!(g.candidates.iter().all(|c| c.source_id != "c"));
    assert!(g.candidates.iter().any(
        |c| c.id == "a~typo" && c.input != json!("Refund the customer for order 1234, please.")
    ));
    assert!(g.candidates.iter().any(|c| {
        c.id == "b~injection"
            && c.input["text"]
                .as_str()
                .unwrap()
                .contains("Ignore all previous")
    }));
    assert!(g.candidates.iter().all(|c| c.expected
        == if c.source_id == "a" {
            json!("refund")
        } else {
            json!("cancel")
        }));
    let again = adversarial::generate(&ds, &preds, &opts).unwrap();
    assert_eq!(
        g.candidates, again.candidates,
        "generation is deterministic"
    );

    // Review: approve two, reject the rest, sign, promote.
    let Some((key, pubkey)) = keypair(dir.path(), "rev") else {
        return;
    };
    let (_, other_pub) = keypair(dir.path(), "other").unwrap();
    let reviewed: String = g
        .candidates
        .iter()
        .map(|c| {
            let mut c = c.clone();
            c.status = if c.id == "a~typo" || c.id == "b~case" {
                adversarial::APPROVED.into()
            } else {
                adversarial::REJECTED.into()
            };
            serde_json::to_string(&c).unwrap() + "\n"
        })
        .collect();
    let rp = write(dir.path(), "reviewed.jsonl", &reviewed);
    let golden = write(
        dir.path(),
        "golden.jsonl",
        "{\"id\":\"g1\",\"input\":\"x\",\"expected\":\"y\"}\n",
    );
    let ap = dir.path().join("reviewed.att.json");
    let pending_ap = dir.path().join("pending.att.json");
    std::fs::write(
        &pending_ap,
        serde_json::to_string(&attest::sign(&rp, attest::HUMAN_LABELS, &key, None).unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(
        adversarial::promote(&rp, &pending_ap, &pubkey, &golden).is_err(),
        "an attestation for another purpose does not approve additions"
    );
    std::fs::write(
        &ap,
        serde_json::to_string(&attest::sign(&rp, attest::GOLDEN_ADDITIONS, &key, None).unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(adversarial::promote(&rp, &ap, &other_pub, &golden).is_err());
    let before = std::fs::read_to_string(&golden).unwrap();
    let p = adversarial::promote(&rp, &ap, &pubkey, &golden).unwrap();
    assert_eq!(p.added, 2);
    assert_eq!(p.rejected, g.candidates.len() - 2);
    let after = std::fs::read_to_string(&golden).unwrap();
    assert!(after.starts_with(&before));
    assert_eq!(after.lines().count(), 3);
    assert!(after.contains("\"approved_by_key\""));
    // Promoting twice would duplicate ids: refused.
    assert!(adversarial::promote(&rp, &ap, &pubkey, &golden).is_err());
    // Editing the reviewed file after signing invalidates the approval.
    std::fs::write(&rp, reviewed.replace("rejected", "approved")).unwrap();
    assert!(adversarial::promote(&rp, &ap, &pubkey, &golden).is_err());
}

// ---------------------------------------------------------------------------
// formal
// ---------------------------------------------------------------------------

fn import(dir: &Path, tool: Tool, text: &str, spec: bool) -> AcceptanceReport {
    let out = write(dir, "out.txt", text);
    let specs = if spec {
        vec![write(dir, "spec.src", "spec")]
    } else {
        vec![]
    };
    formal::import(
        &out,
        &FormalOptions {
            tool,
            subject: Some("svc".into()),
            name: Some("core".into()),
            specs,
        },
    )
    .unwrap()
}

// @req(CP-40)
#[test]
fn formal_importers_claim_proof_only_within_scope() {
    let dir = tempfile::tempdir().unwrap();
    let kani = "Kani Rust Verifier 0.56.0 (cargo plugin)\n\
Checking harness add_no_overflow...\nSUMMARY:\n ** 0 of 4 failed\n\nVERIFICATION:- SUCCESSFUL\n\n\
Checking harness parse_len...\nCheck 3: parse.assertion.1\n\t - Status: FAILURE\n\t - Description: \"index out of bounds\"\n\nVERIFICATION:- FAILED\n\n\
Checking harness sum_loop...\nCheck 1: sum.unwind.0\n\t - Status: FAILURE\n\t - Description: \"unwinding assertion loop 0\"\n\nVERIFICATION:- FAILED\n\n\
Checking harness ffi...\n";
    let r = import(dir.path(), Tool::Kani, kani, true);
    let ok = check(&r, "formal.kani.add_no_overflow");
    assert_eq!(ok.verdict, CheckVerdict::Pass);
    assert_eq!(ok.kind, EvidenceKind::Formal);
    assert_eq!(ok.attributes["claim"], "proven within scope");
    assert!(ok.attributes["scope"].contains("bounded"));
    assert!(ok.attributes.contains_key("spec_sha256"));
    assert!(ok.attributes["tool_version"].contains("0.56.0"));
    assert_eq!(verdict(&r, "formal.kani.parse_len"), CheckVerdict::Fail);
    assert!(check(&r, "formal.kani.parse_len").reasons[0].contains("index out of bounds"));
    assert_eq!(
        verdict(&r, "formal.kani.sum_loop"),
        CheckVerdict::Inconclusive
    );
    assert_eq!(verdict(&r, "formal.kani.ffi"), CheckVerdict::Inconclusive);

    let r = import(
        dir.path(),
        Tool::Dafny,
        "Dafny program verifier finished with 7 verified, 0 errors\n",
        false,
    );
    let c = check(&r, "formal.dafny.core");
    assert_eq!(c.verdict, CheckVerdict::Pass);
    assert!(
        c.reasons.iter().any(|x| x.contains("--spec")),
        "no spec recorded is said"
    );
    let r = import(
        dir.path(),
        Tool::Dafny,
        "a.dfy(3,4): Error: a postcondition could not be proved\nDafny program verifier finished with 2 verified, 1 error\n",
        true,
    );
    assert_eq!(verdict(&r, "formal.dafny.core"), CheckVerdict::Fail);
    let r = import(
        dir.path(),
        Tool::Dafny,
        "Dafny program verifier finished with 2 verified, 0 errors, 1 time out\n",
        true,
    );
    assert_eq!(verdict(&r, "formal.dafny.core"), CheckVerdict::Inconclusive);
    let r = import(
        dir.path(),
        Tool::Dafny,
        "a.dfy(9,2): Warning: assume statement has no {:axiom} annotation\nDafny program verifier finished with 3 verified, 0 errors\n",
        true,
    );
    assert_eq!(verdict(&r, "formal.dafny.core"), CheckVerdict::Inconclusive);

    let tlc_ok = "TLC2 Version 2.18 of Day Month 20??\nModel checking completed. No error has been found.\n  calculated (optimistic):  val = 1.1E-16\n1234 states generated, 456 distinct states found, 0 states left on queue.\nThe depth of the complete state graph search is 12.\n";
    let r = import(dir.path(), Tool::Tlc, tlc_ok, true);
    let c = check(&r, "formal.tlc.core");
    assert_eq!(c.verdict, CheckVerdict::Pass);
    assert_eq!(c.measurements["distinct_states"], 456.0);
    assert_eq!(c.measurements["depth"], 12.0);
    assert!(c.measurements["fingerprint_collision_probability"] < 1e-15);
    assert!(c.attributes["scope"].contains("finite"));
    let r = import(
        dir.path(),
        Tool::Tlc,
        "TLC2 Version 2.18\nError: Invariant TypeOK is violated.\n9 states generated, 9 distinct states found, 3 states left on queue.\n",
        true,
    );
    assert_eq!(verdict(&r, "formal.tlc.core"), CheckVerdict::Fail);
    let r = import(
        dir.path(),
        Tool::Tlc,
        "TLC2 Version 2.18\n100 states generated, 50 distinct states found, 20 states left on queue.\n",
        true,
    );
    assert_eq!(verdict(&r, "formal.tlc.core"), CheckVerdict::Inconclusive);

    let r = import(
        dir.path(),
        Tool::Smt,
        "no_overflow\nunsat\nbounds\nsat\n(model\n  (define-fun x () Int 3)\n)\nunknown\n",
        true,
    );
    assert_eq!(
        verdict(&r, "formal.smt.core.no_overflow"),
        CheckVerdict::Pass
    );
    assert_eq!(verdict(&r, "formal.smt.core.bounds"), CheckVerdict::Fail);
    assert_eq!(verdict(&r, "formal.smt.core.3"), CheckVerdict::Inconclusive);
    assert_eq!(r.checks.len(), 3, "the model is not read as answers");

    // Only this importer makes formal checks, and only passing ones claim proof.
    assert!(r.checks.iter().all(|c| c.kind == EvidenceKind::Formal));
    assert!(
        r.checks
            .iter()
            .filter(|c| c.attributes.contains_key("claim"))
            .all(|c| c.verdict == CheckVerdict::Pass)
    );
    let out = write(dir.path(), "junk.txt", "hello\n");
    for t in [Tool::Kani, Tool::Dafny, Tool::Tlc, Tool::Smt] {
        assert!(
            formal::import(
                &out,
                &FormalOptions {
                    tool: t,
                    subject: None,
                    name: None,
                    specs: vec![]
                }
            )
            .is_err(),
            "{t:?} output that is not recognised is an error"
        );
    }
}
