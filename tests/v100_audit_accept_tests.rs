//! 1.0.0-rc.1 acceptance-layer audit (CP-69): regressions for the
//! confirmed findings A1–A11.

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject, SubjectKind,
    enforce_evidence_kinds,
};
use codeproof::accept::gate::{Decision, GateOptions, Outcome, decide};
use codeproof::accept::import::aegisq::{self, ImportOptions};
use codeproof::accept::import::formal::{self, FormalOptions, Tool};
use codeproof::accept::import::policy_engine::{self, Engine, PolicyImportOptions};
use codeproof::accept::intelos::{self, Envelope, ExportOptions};
use codeproof::accept::pack::{self, LicencePolicy};
use codeproof::accept::policy::Policy;
use codeproof::accept::policy_layers::LayerRef;
use codeproof::accept::remediation::{RemediationInput, reevaluate};
use codeproof::accept::{attest, translog};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

// ---------------------------------------------------------------- helpers

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
    c.args(["--color", "never"]);
    c
}

fn write(path: &Path, text: &str) -> PathBuf {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(path, text).unwrap();
    path.to_path_buf()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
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

/// A throwaway Ed25519 key pair in `dir` (a test tempdir).
fn keypair(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    let key = dir.join(format!("{name}.pem"));
    let pubkey = dir.join(format!("{name}.pub.pem"));
    assert!(
        Command::new("openssl")
            .args(["genpkey", "-algorithm", "ed25519", "-out"])
            .arg(&key)
            .status()
            .unwrap()
            .success(),
        "openssl with Ed25519 is required"
    );
    assert!(
        Command::new("openssl")
            .args(["pkey", "-pubout", "-in"])
            .arg(&key)
            .arg("-out")
            .arg(&pubkey)
            .status()
            .unwrap()
            .success()
    );
    (key, pubkey)
}

fn check<'a>(r: &'a AcceptanceReport, id: &str) -> &'a Check {
    r.checks
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no check {id}: {:#?}", r.checks))
}

fn software(version: &str) -> Subject {
    Subject {
        kind: SubjectKind::Software,
        name: "svc".into(),
        version: Some(version.into()),
        digest: None,
    }
}

fn suite(verdict: CheckVerdict) -> Check {
    Check::new("tests.suite", "suite", EvidenceKind::Observed).verdict(verdict)
}

// ------------------------------------------------- A1: stale evidence

const A1_POLICY: &str =
    "[policy]\nname = \"svc\"\n[[rules]]\nid = \"tests\"\nchecks = \"tests.suite\"\n";

/// A repository whose test command passes at commit A.
fn a1_repo(dir: &Path) -> PathBuf {
    let root = dir.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    write(
        &root.join("codeproof.toml"),
        "[project]\nname = \"svc\"\ntest_command = \"sh check.sh\"\n",
    );
    write(&root.join("check.sh"), "test \"$(cat VALUE)\" = ok\n");
    write(&root.join("VALUE"), "ok\n");
    write(&root.join("app.py"), "def f():\n    return 1\n");
    write(&root.join(".gitignore"), ".codeproof/\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "A"]);
    root
}

fn head(root: &Path) -> String {
    let o = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn a1_gate(root: &Path, policy: &Path, report: &Path, key_pub: &Path, base: &str) -> Output {
    bin()
        .args(["gate", "--policy"])
        .arg(policy)
        .arg("--report")
        .arg(report)
        .arg("--evidence-key")
        .arg(key_pub)
        .arg("--repo")
        .arg(root)
        .args(["--diff", base])
        .output()
        .unwrap()
}

// @req(CP-69)
#[test]
fn a1_gate_refuses_signed_evidence_from_another_commit() {
    let dir = tempfile::tempdir().unwrap();
    let root = a1_repo(dir.path());
    let (key, key_pub) = keypair(dir.path(), "ci");
    let policy = write(&dir.path().join("p.toml"), A1_POLICY);
    let a = head(&root);
    let report = dir.path().join("reportA.json");
    let v = bin()
        .arg("verify")
        .arg(&root)
        .arg("--sign-key")
        .arg(&key)
        .args(["--format", "json", "--output"])
        .arg(&report)
        .output()
        .unwrap();
    assert!(report.exists(), "verify wrote no report: {}", text(&v));

    // At A the signed report is current: the gate accepts it.
    let ok = a1_gate(&root, &policy, &report, &key_pub, &a);
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok));
    assert!(text(&ok).contains("[signed]"), "{}", text(&ok));

    // Commit B breaks the code; the report still describes A.
    write(&root.join("VALUE"), "broken\n");
    git(&root, &["commit", "-qam", "B breaks it"]);
    let b = head(&root);
    let stale = a1_gate(&root, &policy, &report, &key_pub, &a);
    let out = text(&stale);
    assert_ne!(
        stale.status.code(),
        Some(0),
        "stale evidence accepted: {out}"
    );
    assert!(out.contains("stale"), "{out}");
    assert!(out.contains(&a) && out.contains(&b), "{out}");
}

// @req(CP-69)
#[test]
fn a1_gate_refuses_signed_evidence_for_an_edited_work_tree() {
    let dir = tempfile::tempdir().unwrap();
    let root = a1_repo(dir.path());
    let (key, key_pub) = keypair(dir.path(), "ci");
    let policy = write(&dir.path().join("p.toml"), A1_POLICY);
    let a = head(&root);
    let report = dir.path().join("reportA.json");
    bin()
        .arg("verify")
        .arg(&root)
        .arg("--sign-key")
        .arg(&key)
        .args(["--format", "json", "--output"])
        .arg(&report)
        .output()
        .unwrap();
    // Same HEAD, but an uncommitted edit the report never saw.
    write(&root.join("VALUE"), "broken\n");
    let o = a1_gate(&root, &policy, &report, &key_pub, &a);
    let out = text(&o);
    assert_ne!(o.status.code(), Some(0), "{out}");
    assert!(out.contains("stale"), "{out}");
}

// @req(CP-69)
#[test]
fn a1_acceptance_report_for_an_older_commit_is_stale() {
    let dir = tempfile::tempdir().unwrap();
    let root = a1_repo(dir.path());
    let a = head(&root);
    let mut r = AcceptanceReport::new(software(&a), vec![suite(CheckVerdict::Pass)]);
    r.seal(None).unwrap();
    let report = write(&dir.path().join("acc.json"), &r.to_json().unwrap());
    let policy = write(&dir.path().join("p.toml"), A1_POLICY);
    let gate = |root: &Path| {
        bin()
            .args(["gate", "--policy"])
            .arg(&policy)
            .arg("--report")
            .arg(&report)
            .arg("--repo")
            .arg(root)
            .args(["--diff", &a])
            .output()
            .unwrap()
    };
    assert_eq!(gate(&root).status.code(), Some(0), "{}", text(&gate(&root)));
    write(&root.join("VALUE"), "broken\n");
    git(&root, &["commit", "-qam", "B"]);
    let o = gate(&root);
    assert_ne!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains("stale"), "{}", text(&o));
}

// ------------------------------------------- A2: dropped policy layer

fn layer(name: &str, digest: &str, serial: Option<u64>, key_id: &str) -> LayerRef {
    LayerRef {
        name: name.into(),
        path: format!("{name}.toml"),
        digest: digest.into(),
        key_id: key_id.into(),
        serial,
    }
}

// @req(CP-69)
#[test]
fn a2_remediation_fails_when_a_policy_layer_is_dropped_or_changed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (gate_key, gate_pub) = keypair(root, "gate");
    let (_, agent_pub) = keypair(root, "agent");
    let policy = write(&root.join("policy.toml"), A1_POLICY);
    let loaded = Policy::load(&policy).unwrap();
    let strict = GateOptions {
        expected_policy_digest: Some(loaded.digest.clone()),
        changed_paths: Some(vec!["src/lib.rs".into()]),
        changed_paths_from: Some("diff:HEAD".into()),
        ..Default::default()
    };
    let org = layer("org", "sha256:aa", Some(3), "0123456789abcdef");
    let make = |verdict, version: &str, layers: Vec<LayerRef>| -> Decision {
        let r = AcceptanceReport::new(software(version), vec![suite(verdict)]);
        let mut d = decide(&loaded, &[r], &strict).unwrap();
        d.policy.layers = layers;
        d.sign(&gate_key).unwrap();
        d
    };
    let original = make(CheckVerdict::Fail, "1", vec![org.clone()]);
    assert_eq!(original.outcome, Outcome::Block);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let proposer = vec![agent_pub];
    let (op, fp) = (root.join("o.json"), root.join("f.json"));
    let same_policy = |fresh: &Decision| {
        let r = reevaluate(&RemediationInput {
            original: &original,
            original_path: &op,
            fresh,
            fresh_path: &fp,
            gate_key: &gate_pub,
            proposer_keys: &proposer,
        })
        .unwrap();
        (check(&r, "remediation.same_policy").verdict, r.verdict)
    };

    // Same layers: the remediation stands.
    let kept = make(CheckVerdict::Pass, "2", vec![org.clone()]);
    assert_eq!(same_policy(&kept), (CheckVerdict::Pass, CheckVerdict::Pass));
    // The org base layer dropped: judged by a lower bar.
    let dropped = make(CheckVerdict::Pass, "2", vec![]);
    assert_eq!(same_policy(&dropped).0, CheckVerdict::Fail);
    assert_eq!(same_policy(&dropped).1, CheckVerdict::Fail);
    // A different digest, serial or signing key for the layer.
    for changed in [
        layer("org", "sha256:bb", Some(3), "0123456789abcdef"),
        layer("org", "sha256:aa", Some(2), "0123456789abcdef"),
        layer("org", "sha256:aa", Some(3), "fedcba9876543210"),
    ] {
        let d = make(CheckVerdict::Pass, "2", vec![changed]);
        assert_eq!(same_policy(&d).0, CheckVerdict::Fail);
    }
}

// ------------------------------------------ A3: unsigned lock edited

// @req(CP-69)
#[test]
fn a3_pack_verify_holds_installed_files_to_the_signed_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let (key, pubkey) = keypair(dir.path(), "acme");
    let src = dir.path().join("src");
    write(
        &src.join("codeproof-pack.toml"),
        "[pack]\nname = \"bench\"\nversion = \"1.0.0\"\nkinds = [\"benchmark\"]\nlicence = \"CC-BY-4.0\"\n",
    );
    write(&src.join("data/set.jsonl"), "{\"id\":1}\n");
    let market = dir.path().join("market");
    let b = pack::build(&src).unwrap();
    let out = write(
        &market.join(pack::bundle_file_name(&b)),
        &serde_json::to_string_pretty(&b).unwrap(),
    );
    let att = attest::sign(&out, pack::PURPOSE, &key, None).unwrap();
    write(&pack::att_path(&out), &serde_json::to_string(&att).unwrap());
    let idx = pack::index(&market, None).unwrap();
    let index = write(
        &market.join("index.json"),
        &serde_json::to_string(&idx).unwrap(),
    );
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let trusted = pack::trusted_keys(std::slice::from_ref(&pubkey)).unwrap();
    let licences = LicencePolicy {
        allowed: ["cc-by-4.0".to_string()].into(),
        any: false,
    };
    let i = pack::install(
        &project,
        index.to_str().unwrap(),
        "bench",
        &trusted,
        &licences,
    )
    .unwrap();
    let integrity = |project: &Path| {
        check(
            &pack::verify(project, &trusted, Some(&licences)).unwrap(),
            "pack.bench@1.0.0.integrity",
        )
        .clone()
    };
    assert_eq!(integrity(&project).verdict, CheckVerdict::Pass);

    // Edit the installed benchmark and the unsigned lock's hash to match.
    let tampered = "{\"id\":1,\"leaked\":true}\n";
    write(&i.dir.join("data/set.jsonl"), tampered);
    let lock_path = project.join(pack::LOCK_FILE);
    let mut lock: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&lock_path).unwrap()).unwrap();
    let rel = ".codeproof/packs/bench/1.0.0/data/set.jsonl";
    lock["packs"][0]["files"][rel] = json!(format!(
        "sha256:{}",
        codeproof::accept::evidence::sha256_hex(tampered.as_bytes())
    ));
    write(&lock_path, &serde_json::to_string_pretty(&lock).unwrap());
    let c = integrity(&project);
    assert_eq!(c.verdict, CheckVerdict::Fail, "{c:#?}");
    assert!(
        c.reasons.iter().any(|r| r.contains("signed bundle")),
        "{c:#?}"
    );

    // A file the bundle never shipped, smuggled in with a lock entry.
    pack::install(
        &project,
        index.to_str().unwrap(),
        "bench",
        &trusted,
        &licences,
    )
    .unwrap();
    assert_eq!(integrity(&project).verdict, CheckVerdict::Pass);
    let extra = ".codeproof/packs/bench/1.0.0/data/extra.jsonl";
    write(&project.join(extra), "x\n");
    let mut lock: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&lock_path).unwrap()).unwrap();
    lock["packs"][0]["files"][extra] = json!(format!(
        "sha256:{}",
        codeproof::accept::evidence::sha256_hex(b"x\n")
    ));
    write(&lock_path, &serde_json::to_string_pretty(&lock).unwrap());
    assert_eq!(integrity(&project).verdict, CheckVerdict::Fail);
}

// -------------------------------------- A4: protect path spellings

// @req(CP-69)
#[test]
fn a4_protect_paths_match_however_the_directory_is_spelt() {
    let dir = tempfile::tempdir().unwrap();
    let report = AcceptanceReport::new(software("1"), vec![suite(CheckVerdict::Pass)]);
    for pattern in ["golden", "golden/", "./golden/**", "/golden/**", "./golden"] {
        let policy = write(
            &dir.path().join("p.toml"),
            &format!(
                "[policy]\nname = \"svc\"\n[[rules]]\nid = \"t\"\nchecks = \"tests.suite\"\n[protect]\npaths = [\"{pattern}\"]\n"
            ),
        );
        let loaded = Policy::load(&policy).unwrap();
        let d = decide(
            &loaded,
            std::slice::from_ref(&report),
            &GateOptions {
                changed_paths: Some(vec!["golden/data.jsonl".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            d.outcome,
            Outcome::Block,
            "pattern {pattern:?} matched nothing"
        );
        assert_eq!(d.protection.protected_changes, ["golden/data.jsonl"]);
    }
    // A pattern naming a file still matches that file, and only it.
    let policy = write(
        &dir.path().join("p.toml"),
        "[policy]\nname = \"svc\"\n[[rules]]\nid = \"t\"\nchecks = \"tests.suite\"\n[protect]\npaths = [\"./golden.lock\"]\n",
    );
    let loaded = Policy::load(&policy).unwrap();
    for (changed, blocked) in [("golden.lock", true), ("golden.lockx", false)] {
        let d = decide(
            &loaded,
            std::slice::from_ref(&report),
            &GateOptions {
                changed_paths: Some(vec![changed.into()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(d.outcome == Outcome::Block, blocked, "{changed}");
    }
}

// ------------------------------------- A5: proof-claim look-alikes

// @req(CP-69)
#[test]
fn a5_unicode_lookalike_proof_claims_are_removed() {
    let forged: Vec<(&str, &str)> = vec![
        (
            "claim",
            "\u{1D429}\u{1D42B}\u{1D428}\u{1D42F}\u{1D41E}\u{1D427}",
        ), // math bold
        ("claim", "pro\u{2066}ven\u{2069}"),
        ("claim", "proven\u{FE0F}"),
        ("claim", "pro\u{3164}ven"),
        ("claim", "\u{1D18}\u{280}\u{1D0F}\u{1D20}\u{1D07}\u{274}"), // small caps
        ("claim", "pro\u{0307}ven"),
        ("claim", "pro\u{E0020}ven"),
        ("c\u{217C}aim", "proven"),
        ("c\u{217C}aim", "\u{1D429}roven"),
    ];
    for (k, v) in &forged {
        let mut r =
            AcceptanceReport::new(software("1"), vec![suite(CheckVerdict::Pass).attr(*k, *v)]);
        enforce_evidence_kinds(&mut r);
        let c = &r.checks[0];
        assert!(
            !c.attributes.contains_key(*k),
            "claim {k:?} = {v:?} survived: {c:#?}"
        );
        assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{k:?} = {v:?}");
    }
    // A harmless ASCII claim stays, and so does a formal proof.
    let mut r = AcceptanceReport::new(
        software("1"),
        vec![
            suite(CheckVerdict::Pass).attr("claim", "estimated"),
            Check::new("formal.x", "x", EvidenceKind::Formal)
                .verdict(CheckVerdict::Pass)
                .attr("claim", "proven within scope"),
        ],
    );
    enforce_evidence_kinds(&mut r);
    assert_eq!(r.checks[0].attributes["claim"], "estimated");
    assert_eq!(r.checks[0].verdict, CheckVerdict::Pass);
    assert_eq!(r.checks[1].attributes["claim"], "proven within scope");

    // The envelope validator applies the same rule.
    for (k, v) in &forged {
        let mut entry = json!({"id": "tests.suite", "kind": "observed", "status": "pass"});
        entry[*k] = json!(v);
        let env = Envelope {
            source: "codeproof".into(),
            subject: "svc".into(),
            kind: "verification".into(),
            status: "pass".into(),
            title: "t".into(),
            detail: json!({
                "spec": intelos::DETAIL_SPEC_V1,
                "evidence": [entry],
            }),
        };
        assert!(
            env.validate().is_err(),
            "envelope with {k:?} = {v:?} validated"
        );
    }
}

// ----------------------------------------- A6: Kani terse summary

// @req(CP-69)
#[test]
fn a6_kani_summary_with_unreachable_properties_is_not_proven() {
    let dir = tempfile::tempdir().unwrap();
    let out = write(
        &dir.path().join("kani.txt"),
        "Checking harness h...\nSUMMARY:\n ** 0 of 2 failed (1 unreachable)\n\nVERIFICATION:- SUCCESSFUL\n",
    );
    let r = formal::import(
        &out,
        &FormalOptions {
            tool: Tool::Kani,
            subject: None,
            name: None,
            specs: vec![],
        },
    )
    .unwrap();
    let c = check(&r, "formal.kani.h");
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{c:#?}");
    assert!(c.reasons.iter().any(|r| r.contains("vacuous")), "{c:#?}");
    assert!(!c.attributes.contains_key("claim"));

    // With nothing unreachable it is still proven.
    let ok = write(
        &dir.path().join("ok.txt"),
        "Checking harness h...\nSUMMARY:\n ** 0 of 2 failed\n\nVERIFICATION:- SUCCESSFUL\n",
    );
    let r = formal::import(
        &ok,
        &FormalOptions {
            tool: Tool::Kani,
            subject: None,
            name: None,
            specs: vec![],
        },
    )
    .unwrap();
    assert_eq!(check(&r, "formal.kani.h").verdict, CheckVerdict::Pass);
}

// ------------------------------- A7: model evaluation envelope status

// @req(CP-69)
#[test]
fn a7_model_evaluation_envelope_is_no_better_than_its_report() {
    let mut scored = Check::new("model.accuracy", "accuracy", EvidenceKind::Statistical)
        .verdict(CheckVerdict::Pass)
        .measure("n", 400.0)
        .measure("successes", 364.0)
        .measure("threshold_min_score", 0.8)
        .measure("threshold_min_samples", 100.0)
        .attr("task", "qa");
    scored.estimate = Some(Estimate {
        metric: "accuracy".into(),
        value: 0.91,
        lower: 0.88,
        upper: 0.93,
        confidence: 0.95,
        n: 400,
        trials: 1,
        method: "wilson".into(),
        dataset_digest: Some(format!("sha256:{}", "a".repeat(64))),
    });
    let latency = Check::new("model.latency", "latency", EvidenceKind::Observed)
        .verdict(CheckVerdict::Fail)
        .measure("p50_ms", 9000.0);
    let r = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Model,
            name: "m".into(),
            version: None,
            digest: None,
        },
        vec![scored.clone(), latency],
    );
    assert_eq!(r.verdict, CheckVerdict::Fail);
    let env = intelos::from_acceptance_report(&r, &ExportOptions::default()).unwrap();
    assert_eq!(env.kind, "model_evaluation");
    assert_eq!(env.status, "fail");

    let inconclusive = Check::new("model.cost", "cost", EvidenceKind::Observed)
        .verdict(CheckVerdict::Inconclusive);
    let r = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Model,
            name: "m".into(),
            version: None,
            digest: None,
        },
        vec![scored, inconclusive],
    );
    let env = intelos::from_acceptance_report(&r, &ExportOptions::default()).unwrap();
    assert_eq!(env.status, "inconclusive");
}

// ------------------------------------------- A8: OPA empty object

// @req(CP-69)
#[test]
fn a8_opa_empty_object_value_is_inconclusive() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(
        &dir.path().join("opa.json"),
        &json!({"result": [{"expressions": [{"value": {}, "text": "data.policy"}]}]}).to_string(),
    );
    let r = policy_engine::import(
        &p,
        &PolicyImportOptions {
            engine: Engine::Opa,
            subject: None,
            evidence: None,
        },
    )
    .unwrap();
    assert_eq!(r.checks.len(), 1);
    assert_eq!(r.checks[0].verdict, CheckVerdict::Inconclusive);
}

// ---------------------------------- A9: --evidence-key help text

// @req(CP-69)
#[test]
fn a9_gate_evidence_key_help_says_what_it_does() {
    let o = bin().args(["gate", "--help"]).output().unwrap();
    let help = String::from_utf8_lossy(&o.stdout).replace(char::is_whitespace, " ");
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        !help.contains("evidence reports must be signed with"),
        "{help}"
    );
    assert!(help.contains("require_signed_evidence"), "{help}");
}

// ------------------------------------ A10: AegisQ age unknown

// @req(CP-69)
#[test]
fn a10_aegisq_without_a_date_is_of_unknown_age() {
    let dir = tempfile::tempdir().unwrap();
    // The report it judged is of today too, or it would be too old one day.
    let today = jiff::Zoned::now().date().to_string();
    let doc = |as_of: Option<&str>| {
        let mut d = json!({
            "tool": "aegisq", "schema_version": "1", "format": "aegisq-policy-check", "version": "1.4.0",
            "policy": {"path": "policy.toml", "sha256": "ab", "name": "bank", "description": null,
                       "schema_version": 1, "rules": []},
            "report": {"subject": "bank", "generated": format!("{today}T00:00:00Z"), "version": "1.4.0"},
            "fail_on": null, "passed": true,
            "summary": {"violations": 0,
                        "by_severity": {"critical": 0, "high": 0, "medium": 0, "low": 0, "info": 0},
                        "pending": 0, "waived": 0, "suppressed": 0},
            "entries": []
        });
        if let Some(a) = as_of {
            d["as_of"] = json!(a);
        }
        d
    };
    let opts = ImportOptions {
        max_age_days: Some(30),
        ..Default::default()
    };
    for (name, as_of, want) in [
        ("missing", None, CheckVerdict::Inconclusive),
        ("garbage", Some("soon"), CheckVerdict::Inconclusive),
        ("today", Some(today.as_str()), CheckVerdict::Pass),
        ("padded", Some(&*format!("  {today} ")), CheckVerdict::Pass),
    ] {
        let p = write(
            &dir.path().join(format!("{name}.json")),
            &doc(as_of).to_string(),
        );
        let r = aegisq::import(&p, &opts).unwrap();
        let c = check(&r, "aegisq.policy");
        assert_eq!(c.verdict, want, "{name}: {c:#?}");
        if want == CheckVerdict::Inconclusive {
            assert!(
                c.reasons.iter().any(|r| r.contains("age unknown")),
                "{name}: {c:#?}"
            );
        }
    }
}

// ---------------------------- A11: verify-log --revoked on records

// @req(CP-69)
#[test]
fn a11_verify_log_refuses_records_signed_by_a_revoked_key() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("audit.log");
    let revoked_id = "0123456789abcdef";
    let record = json!({
        "version": 2, "policy_digest": "sha256:aa", "changes_digest": "sha256:bb",
        "approved_by": "owner", "key_id": revoked_id, "signature_hex": "00"
    })
    .to_string();
    translog::append(&log, "approval", record.as_bytes()).unwrap();
    let list = write(&dir.path().join("revoked.txt"), &format!("{revoked_id}\n"));
    let verify = |extra: &[&str]| {
        bin()
            .args(["audit", "verify-log"])
            .arg(&log)
            .args(extra)
            .output()
            .unwrap()
    };
    let plain = verify(&[]);
    assert_eq!(plain.status.code(), Some(0), "{}", text(&plain));
    let o = verify(&["--revoked", list.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains(revoked_id), "{}", text(&o));
    // A list that names other keys leaves the log valid.
    let other = write(&dir.path().join("other.txt"), "fedcba9876543210\n");
    let o = verify(&["--revoked", other.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

// ------------------------------------------- release review of rc.1

fn signed_verify(root: &Path, key: &Path, report: &Path, extra: &[&str]) -> Output {
    let o = bin()
        .arg("verify")
        .arg(root)
        .args(extra)
        .arg("--sign-key")
        .arg(key)
        .args(["--format", "json", "--output"])
        .arg(report)
        .output()
        .unwrap();
    assert!(report.exists(), "verify wrote no report: {}", text(&o));
    o
}

/// F1: a report written inside the work tree (untracked) does not make
/// the evidence look stale; a tracked edit still does. (A policy file in
/// the tree is a protected change of its own, so it stays outside.)
// @req(CP-69)
#[test]
fn review_f1_a_report_kept_inside_the_tree_is_current() {
    let dir = tempfile::tempdir().unwrap();
    let root = a1_repo(dir.path());
    let (key, key_pub) = keypair(dir.path(), "ci");
    let a = head(&root);
    let policy = write(&dir.path().join("p.toml"), A1_POLICY);
    let report = root.join("evidence/report.json");
    signed_verify(&root, &key, &report, &[]);
    let o = a1_gate(&root, &policy, &report, &key_pub, &a);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));

    write(&root.join("VALUE"), "broken\n");
    let o = a1_gate(&root, &policy, &report, &key_pub, &a);
    let out = text(&o);
    assert_ne!(o.status.code(), Some(0), "{out}");
    assert!(out.contains("stale") && out.contains("VALUE"), "{out}");
}

/// F2: `verify --config` with a configuration outside the tree is not
/// mistaken for stale evidence.
// @req(CP-69)
#[test]
fn review_f2_verify_with_another_config_is_not_stale() {
    let dir = tempfile::tempdir().unwrap();
    let root = a1_repo(dir.path());
    let (key, key_pub) = keypair(dir.path(), "ci");
    let a = head(&root);
    let policy = write(&dir.path().join("p.toml"), A1_POLICY);
    let cfg = write(
        &dir.path().join("alt.toml"),
        "[project]\nname = \"svc\"\ntest_command = \"sh check.sh\"\nexclude = [\"app.py\"]\n",
    );
    let report = dir.path().join("report.json");
    signed_verify(&root, &key, &report, &["--config", cfg.to_str().unwrap()]);
    let o = a1_gate(&root, &policy, &report, &key_pub, &a);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

/// F3: in a shallow clone that lacks the commit a report names, the
/// report cannot be confirmed as this change, so it is stale.
// @req(CP-69)
#[test]
fn review_f3_a_shallow_clone_cannot_confirm_an_older_report() {
    let dir = tempfile::tempdir().unwrap();
    let root = a1_repo(dir.path());
    let (key, key_pub) = keypair(dir.path(), "ci");
    let policy = write(&dir.path().join("p.toml"), A1_POLICY);
    let a = head(&root);
    let report = dir.path().join("reportA.json");
    signed_verify(&root, &key, &report, &[]);
    write(&root.join("VALUE"), "broken\n");
    git(&root, &["commit", "-qam", "B breaks it"]);

    let clone = dir.path().join("clone");
    // `--depth` needs a URL; `file:///D:/...` on Windows.
    let slashed = root.to_string_lossy().replace('\\', "/");
    let url = if slashed.starts_with('/') {
        format!("file://{slashed}")
    } else {
        format!("file:///{slashed}")
    };
    git(
        dir.path(),
        &["clone", "-q", "--depth", "1", &url, clone.to_str().unwrap()],
    );
    let b = head(&clone);
    assert_ne!(a, b);
    let o = a1_gate(&clone, &policy, &report, &key_pub, &b);
    let out = text(&o);
    assert_ne!(o.status.code(), Some(0), "stale evidence accepted: {out}");
    assert!(out.contains("stale") && out.contains(&a), "{out}");
}

/// F5: ordinary text outside ASCII is not taken for a forged proof claim.
// @req(CP-69)
#[test]
fn review_f5_text_in_other_scripts_is_not_a_proof_claim() {
    for (k, v) in [
        ("région", "Île-de-France"),
        ("claim", "measured – 95% CI"),
        ("claim", "évalué sur l'échantillon"),
        ("claim", "推定値"),
        ("note", "naïve baseline"),
    ] {
        let mut r =
            AcceptanceReport::new(software("1"), vec![suite(CheckVerdict::Pass).attr(k, v)]);
        enforce_evidence_kinds(&mut r);
        let c = &r.checks[0];
        assert_eq!(c.attributes.get(k).map(String::as_str), Some(v), "{c:#?}");
        assert_eq!(c.verdict, CheckVerdict::Pass, "{k:?} = {v:?}");
    }
}

/// G1: the lock's licence is held to the signed bundle, and the licence
/// judged is the one the publisher signed.
// @req(CP-69)
#[test]
fn review_g1_pack_verify_judges_the_signed_licence() {
    let dir = tempfile::tempdir().unwrap();
    let (key, pubkey) = keypair(dir.path(), "acme");
    let src = dir.path().join("src");
    write(
        &src.join("codeproof-pack.toml"),
        "[pack]\nname = \"bench\"\nversion = \"1.0.0\"\nkinds = [\"benchmark\"]\nlicence = \"LicenseRef-Proprietary\"\n",
    );
    write(&src.join("data/set.jsonl"), "{\"id\":1}\n");
    let market = dir.path().join("market");
    let b = pack::build(&src).unwrap();
    let out = write(
        &market.join(pack::bundle_file_name(&b)),
        &serde_json::to_string_pretty(&b).unwrap(),
    );
    let att = attest::sign(&out, pack::PURPOSE, &key, None).unwrap();
    write(&pack::att_path(&out), &serde_json::to_string(&att).unwrap());
    let idx = pack::index(&market, None).unwrap();
    let index = write(
        &market.join("index.json"),
        &serde_json::to_string(&idx).unwrap(),
    );
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let trusted = pack::trusted_keys(std::slice::from_ref(&pubkey)).unwrap();
    let any = LicencePolicy {
        allowed: Default::default(),
        any: true,
    };
    pack::install(&project, index.to_str().unwrap(), "bench", &trusted, &any).unwrap();

    // The lock is edited to claim an allowed licence.
    let lock_path = project.join(pack::LOCK_FILE);
    let mut lock: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&lock_path).unwrap()).unwrap();
    lock["packs"][0]["licence"] = json!("CC-BY-4.0");
    write(&lock_path, &serde_json::to_string_pretty(&lock).unwrap());
    let allow = LicencePolicy {
        allowed: ["cc-by-4.0".to_string()].into(),
        any: false,
    };
    let r = pack::verify(&project, &trusted, Some(&allow)).unwrap();
    let integrity = check(&r, "pack.bench@1.0.0.integrity");
    assert_eq!(integrity.verdict, CheckVerdict::Fail, "{integrity:#?}");
    assert!(
        integrity.reasons.iter().any(|r| r.contains("licence")),
        "{integrity:#?}"
    );
    let licence = check(&r, "pack.bench@1.0.0.licence");
    assert_eq!(licence.verdict, CheckVerdict::Fail, "{licence:#?}");
    assert_eq!(licence.attributes["licence"], "LicenseRef-Proprietary");
}

/// G2: protect paths spelt with backslashes or `.` segments still match,
/// and a path that leaves the project is refused.
// @req(CP-69)
#[test]
fn review_g2_protect_paths_with_backslashes_or_dots_match() {
    let dir = tempfile::tempdir().unwrap();
    let report = AcceptanceReport::new(software("1"), vec![suite(CheckVerdict::Pass)]);
    let policy_with = |pattern: &str| {
        write(
            &dir.path().join("p.toml"),
            &format!(
                "[policy]\nname = \"svc\"\n[[rules]]\nid = \"t\"\nchecks = \"tests.suite\"\n[protect]\npaths = [{}]\n",
                serde_json::to_string(pattern).unwrap()
            ),
        )
    };
    for pattern in [
        "golden\\data",
        "golden/./data",
        "golden\\**",
        ".\\golden\\data\\",
    ] {
        let loaded = Policy::load(&policy_with(pattern)).unwrap();
        let d = decide(
            &loaded,
            std::slice::from_ref(&report),
            &GateOptions {
                changed_paths: Some(vec!["golden/data/set.jsonl".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            d.outcome,
            Outcome::Block,
            "pattern {pattern:?} matched nothing"
        );
    }
    for pattern in ["../golden", "golden/../../x"] {
        let e = Policy::load(&policy_with(pattern)).unwrap_err();
        assert!(format!("{e:#}").contains(".."), "{e:#}");
    }
}
