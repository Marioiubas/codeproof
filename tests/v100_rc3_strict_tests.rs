//! 1.0.0-rc.3: strict acceptance and the commit an AegisQ report is about
//! (CP-71, issue #46). Every refusal is checked beside its control: the same
//! gate, accepted when the missing piece is supplied.

use codeproof::accept::evidence::sha256_hex;
use codeproof::accept::gate::{self, Approval, Decision, GateOptions};
use codeproof::accept::policy::{LoadedPolicy, Policy};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;

const RULE: &str = "[[rules]]\nid = \"critical\"\nchecks = \"aegisq.scan.priority.critical\"\nmetric = \"count\"\nmax = 0\n";
const LAX: &str = "[policy]\nname = \"p\"\n";
const STRICT: &str = "[policy]\nname = \"p\"\nschema_version = \"2\"\nstrict = true\n";

/// A repository `repo` with two commits, a CI key, and a clean AegisQ scan.
struct Bed {
    dir: tempfile::TempDir,
    head: String,
    parent: String,
}

impl Bed {
    fn new() -> Self {
        let mut b = Self {
            dir: tempfile::tempdir().unwrap(),
            head: String::new(),
            parent: String::new(),
        };
        std::fs::create_dir(b.path("repo")).unwrap();
        b.git(&["init", "-q", "-b", "main"]);
        for n in ["one", "two"] {
            b.write("repo/a.txt", n);
            b.git(&["add", "-A"]);
            b.git(&["commit", "-qm", n]);
        }
        b.head = b.git(&["rev-parse", "HEAD"]);
        b.parent = b.git(&["rev-parse", "HEAD~1"]);
        b.key("ci");
        b.write("scan.json", &scan("app").to_string());
        b
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        std::fs::write(self.path(rel), text).unwrap();
    }

    fn json(&self, rel: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.path(rel)).unwrap()).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(self.path("repo"))
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// `NAME.pem` and `NAME.pub`: a throwaway Ed25519 pair.
    fn key(&self, name: &str) {
        let (key, public) = (format!("{name}.pem"), format!("{name}.pub"));
        for args in [
            vec!["genpkey", "-algorithm", "ed25519", "-out", &key],
            vec!["pkey", "-pubout", "-in", &key, "-out", &public],
        ] {
            let o = Command::new("openssl")
                .args(args)
                .current_dir(self.dir.path())
                .output()
                .unwrap();
            assert!(o.status.success(), "{o:?}");
        }
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .current_dir(self.dir.path())
            .env_remove("CODEPROOF_POLICY_DIGEST")
            .output()
            .unwrap();
        let text = [o.stdout, o.stderr].concat();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&text).into_owned(),
        )
    }

    fn ok(&self, args: &[&str]) {
        let (code, out) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}");
    }

    /// `out`: the scan imported for `commit`, sealed by the CI key.
    fn evidence(&self, out: &str, commit: Option<&str>) {
        let mut args = vec!["import", "aegisq", "scan.json", "-o", out];
        if let Some(c) = commit {
            args.extend(["--commit", c]);
        }
        self.ok(&args);
        self.ok(&["seal", out, "--sign-key", "ci.pem"]);
    }

    fn digest(&self, rel: &str) -> String {
        sha256_hex(&std::fs::read(self.path(rel)).unwrap())
    }

    /// The gate over `report`, with everything strict acceptance asks for
    /// except the options named in `without`; the decision is in `d.json`.
    fn gate(&self, policy: &str, report: &str, without: &[&str], more: &[&str]) -> (i32, String) {
        self.write("p.toml", &format!("{policy}{RULE}"));
        let digest = self.digest("p.toml");
        let mut args = vec!["gate", "--policy", "p.toml", "--repo", "repo"];
        args.extend(["--report", report, "--decision-out", "d.json"]);
        for (name, value) in [
            ("--policy-digest", digest.as_str()),
            ("--diff", "HEAD~1"),
            ("--evidence-key", "ci.pub"),
        ] {
            if !without.contains(&name) {
                args.extend([name, value]);
            }
        }
        args.extend(more);
        self.run(&args)
    }
}

fn scan(subject: &str) -> Value {
    json!({
        "tool": "aegisq", "schema_version": "1", "version": "1.4.0",
        "generated": "2026-12-01T00:00:00Z", "subject": subject, "policy_source": null,
        "summary": {"total": 0, "by_priority": {}, "by_status": {}, "by_asset": {},
                    "action_required": 0, "pq_safe": 0, "suppressed": 0},
        "findings": [],
        "stats": {"files_scanned": 18, "files_seen": 18, "skipped_binary": 0,
                  "skipped_too_large": 0, "syntax_fallbacks": 0},
        "warnings": []
    })
}

// @req(CP-71)
#[test]
fn strict_acceptance_blocks_whatever_is_otherwise_a_warning() {
    let b = Bed::new();
    b.evidence("r.json", Some(&b.head));
    let strict_flag: &[&str] = &["--strict"];
    for (policy, flag) in [(STRICT, &[][..]), (LAX, strict_flag)] {
        let (code, out) = b.gate(policy, "r.json", &[], flag);
        assert_eq!(code, 0, "control: {out}");
        assert!(out.contains("(strict)"), "{out}");
        for (missing, why) in [
            ("--policy-digest", "requires a pinned policy digest"),
            ("--diff", "requires the changed paths"),
            ("--evidence-key", "requires signed evidence"),
        ] {
            let (code, out) = b.gate(policy, "r.json", &[missing], flag);
            assert_eq!(code, 1, "without {missing}: {out}");
            let d = b.json("d.json");
            assert!(d["reasons"].to_string().contains(why), "{missing}: {d}");
            // The person reading the terminal is told, and which option.
            assert!(out.contains(why) && out.contains(missing), "{out}");
            // The same gate, not strict, accepts.
            let (code, out) = b.gate(LAX, "r.json", &[missing], &[]);
            assert_eq!(code, 0, "control without {missing}: {out}");
        }
    }
}

// @req(CP-71)
#[test]
fn a_decision_records_that_it_was_strict() {
    let b = Bed::new();
    b.evidence("r.json", Some(&b.head));
    for (policy, flags, strict) in [
        (STRICT, &[][..], true),
        (LAX, &["--strict"][..], true),
        (LAX, &[][..], false),
    ] {
        let (code, out) = b.gate(policy, "r.json", &[], flags);
        assert_eq!(code, 0, "{out}");
        let d = b.json("d.json");
        assert_eq!(d["schema_version"], "1.1.0");
        assert_eq!(d["protection"]["strict"] == true, strict, "{d}");
        // The digest covers it: the claim cannot be added afterwards.
        let mut forged: Decision = serde_json::from_value(d).unwrap();
        assert!(forged.verify(None).unwrap());
        forged.protection.strict = !strict;
        assert!(!forged.verify(None).unwrap());
    }
}

// @req(CP-71)
#[test]
fn a_fix_gated_less_strictly_is_not_a_remediation() {
    let b = Bed::new();
    b.key("gate");
    b.evidence("old.json", None);
    b.evidence("new.json", Some(&b.head));
    let sign: &[&str] = &["--sign-key", "gate.pem", "--strict"];
    assert_eq!(b.gate(LAX, "old.json", &[], sign).0, 3);
    std::fs::rename(b.path("d.json"), b.path("before.json")).unwrap();
    for (flags, weaker) in [(&sign[..2], true), (sign, false)] {
        assert_eq!(b.gate(LAX, "new.json", &[], flags).0, 0);
        let (_, out) = b.run(&[
            "remediation",
            "--original",
            "before.json",
            "--fresh",
            "d.json",
            "--gate-key",
            "gate.pub",
            "-o",
            "fix.json",
        ]);
        let r = b.json("fix.json");
        let c = r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"].as_str().unwrap().ends_with("protection_as_strict"))
            .unwrap();
        assert_eq!(c["verdict"] == "fail", weaker, "{out}\n{c}");
        assert_eq!(c.to_string().contains("was strict"), weaker, "{c}");
    }
}

// @req(CP-71)
#[test]
fn strict_acceptance_refuses_a_version_1_approval() {
    let why = |strict: bool| {
        let text = "[policy]\nname = \"p\"\nrequire_all_checks_pass = true\n[protect]\npaths = [\"golden/**\"]\naccept_v1_approvals = true\n";
        let policy = LoadedPolicy {
            policy: Policy::parse(text).unwrap(),
            digest: "sha256:0".into(),
            path: "p.toml".into(),
        };
        let approval: Approval = serde_json::from_value(json!({
            "policy_digest": "sha256:0", "changes_digest": "sha256:1", "approved_by": "a",
            "key_id": "k", "signature_hex": "00"
        }))
        .unwrap();
        let d = gate::decide(
            &policy,
            &[],
            &GateOptions {
                changed_paths: Some(vec!["golden/a".into()]),
                approval: Some(approval),
                approver_key: Some("unread.pub".into()),
                strict,
                ..GateOptions::default()
            },
        )
        .unwrap();
        d.reasons.join("\n")
    };
    let strict = why(true);
    assert!(strict.contains("requires a v2 approval"), "{strict}");
    // Control: otherwise the policy's own setting decides, and the approval
    // is judged by what it covers.
    let lax = why(false);
    assert!(lax.contains("does not cover exactly"), "{lax}");
}

// @req(CP-71)
#[test]
fn a_strict_policy_states_the_format_that_has_the_setting() {
    for v in ["2.", "2.x", "2-rc"] {
        let text = STRICT.replace("\"2\"", &format!("{v:?}"));
        assert!(Policy::parse(&format!("{text}{RULE}")).is_err(), "{v}");
    }
    for v in ["", "schema_version = \"1\"\n"] {
        let text = format!("[policy]\nname = \"p\"\n{v}strict = true\n{RULE}");
        let e = format!("{:#}", Policy::parse(&text).unwrap_err());
        assert!(e.contains("schema_version = \"2\""), "{e}");
    }
    assert!(
        Policy::parse(&format!("{STRICT}{RULE}"))
            .unwrap()
            .policy
            .strict
    );
    // Version 1, stated or not, means what it did; so does 2 without it.
    for v in ["", "schema_version = \"1\"\n", "schema_version = \"2\"\n"] {
        let p = Policy::parse(&format!("{LAX}{v}{RULE}")).unwrap();
        assert!(!p.policy.strict);
    }
    let schema = codeproof::schemas::find("policy").unwrap().schema();
    let schema = jsonschema::validator_for(&schema).unwrap();
    for (meta, valid) in [
        (json!({"name": "p", "strict": true}), false),
        (
            json!({"name": "p", "strict": true, "schema_version": "1"}),
            false,
        ),
        (
            json!({"name": "p", "strict": true, "schema_version": "2"}),
            true,
        ),
        (json!({"name": "p", "strict": false}), true),
        (json!({"name": "p"}), true),
    ] {
        assert_eq!(schema.is_valid(&json!({"policy": meta})), valid, "{meta}");
    }
}

// @req(CP-71)
#[test]
fn a_layer_can_ask_for_strict_acceptance_but_not_drop_it() {
    let b = Bed::new();
    b.key("org");
    b.evidence("r.json", Some(&b.head));
    b.write(
        "org.toml",
        &format!("{STRICT}{RULE}").replace("\"p\"", "\"org\""),
    );
    let sign = [
        "attest",
        "sign",
        "--purpose",
        "policy-layer",
        "--key",
        "org.pem",
        "org.toml",
    ];
    b.ok(&sign);
    let layers: &[&str] = &["--base-policy", "org.toml", "--layer-key", "org.pub"];
    // A repository layer that says nothing, or tries to say no.
    for repo in [
        LAX,
        "[policy]\nname = \"p\"\nschema_version = \"2\"\nstrict = false\n",
    ] {
        assert_eq!(b.gate(repo, "r.json", &[], layers).0, 0, "control");
        let (code, out) = b.gate(repo, "r.json", &["--diff"], layers);
        assert_eq!(code, 1, "{out}");
        assert_eq!(b.json("d.json")["protection"]["strict"], true);
    }
    // The other way round: a strict repository layer under a base that says
    // nothing.
    b.write(
        "org.toml",
        &format!("{LAX}{RULE}").replace("\"p\"", "\"org\""),
    );
    b.ok(&sign);
    assert_eq!(b.gate(STRICT, "r.json", &["--diff"], layers).0, 1);
    assert_eq!(b.gate(LAX, "r.json", &["--diff"], layers).0, 0, "control");
    b.write(
        "org.toml",
        &format!("{STRICT}{RULE}").replace("\"p\"", "\"org\""),
    );
    b.ok(&sign);
    // What `policy resolve` prints is itself a valid strict policy.
    b.ok(&[
        "policy",
        "resolve",
        "org.toml",
        "p.toml",
        "--layer-key",
        "org.pub",
        "-o",
        "merged.toml",
    ]);
    let merged = Policy::load(&b.path("merged.toml")).unwrap().policy;
    assert!(merged.policy.strict);
}

// @req(CP-71)
#[test]
fn a_strict_gate_takes_an_aegisq_report_only_for_the_gated_commit() {
    let b = Bed::new();
    let elsewhere = "0123456789abcdef0123456789abcdef01234567";
    for (name, commit, strict, lax, why) in [
        ("head", Some(b.head.as_str()), 0, 0, ""),
        ("none", None, 3, 0, "does not say which commit"),
        ("elsewhere", Some(elsewhere), 3, 0, "does not contain"),
        // An older commit of this repository is stale for any gate.
        ("parent", Some(b.parent.as_str()), 1, 3, "stale"),
    ] {
        let report = format!("{name}.json");
        b.evidence(&report, commit);
        let (code, out) = b.gate(STRICT, &report, &[], &[]);
        assert_eq!(code, strict, "{name}: {out}");
        let d = b.json("d.json");
        assert!(d["reasons"].to_string().contains(why), "{name}: {d}");
        assert!(
            out.contains(why),
            "{name}: the terminal does not say why: {out}"
        );
        let (code, out) = b.gate(LAX, &report, &[], &[]);
        assert_eq!(code, lax, "{name}, not strict: {out}");
    }
}

// @req(CP-71)
#[test]
fn a_decision_names_the_bytes_and_the_commit_of_an_aegisq_report() {
    let b = Bed::new();
    let bound = || {
        b.evidence("r.json", Some(&b.head));
        assert_eq!(b.gate(STRICT, "r.json", &[], &[]).0, 0);
        let want = format!("sha256:{}", b.digest("scan.json"));
        let (r, d) = (b.json("r.json"), b.json("d.json"));
        assert_eq!(r["sources"][0]["digest"], want.as_str());
        assert_eq!(d["sources"][0]["digest"], want.as_str());
        assert_eq!(d["subjects"][0]["version"], b.head.as_str());
        assert!(r["limitations"].to_string().contains("was stated when"));
        want
    };
    let first = bound();
    // One byte of the AegisQ file.
    b.write(
        "scan.json",
        &scan("app").to_string().replace("1.4.0", "1.4.1"),
    );
    assert_ne!(first, bound());
}

// @req(CP-71)
#[test]
fn import_takes_only_a_full_commit_id_and_only_for_code() {
    let b = Bed::new();
    b.write(
        "bench.json",
        &json!({"tool": "aegisq", "schema_version": "1", "format": "aegisq-bench-kat/1",
            "providers": [], "vector_sets": [], "totals": {"pass": 0, "fail": 0, "skip": 0},
            "results": []})
        .to_string(),
    );
    for (file, commit, why) in [
        ("scan.json", "HEAD", "full commit id"),
        ("scan.json", &b.head[..12], "full commit id"),
        ("scan.json", "", "full commit id"),
        ("bench.json", b.head.as_str(), "not about a commit"),
    ] {
        let (code, out) = b.run(&["import", "aegisq", file, "--commit", commit]);
        assert_eq!(code, 2, "{file} {commit:?}: {out}");
        assert!(out.contains(why), "{out}");
    }
}

// @req(CP-71)
#[test]
fn the_api_gate_can_be_asked_to_be_strict() {
    let b = Bed::new();
    b.evidence("r.json", Some(&b.head));
    b.write("p.toml", &format!("{LAX}{RULE}"));
    let gate = |more: Value| {
        let mut params = json!({"policy": b.path("p.toml"), "reports": [b.path("r.json")],
            "evidence_key": b.path("ci.pub"), "repo_root": b.path("repo")});
        for (k, v) in more.as_object().unwrap() {
            params[k] = v.clone();
        }
        let req = serde_json::from_value(json!({"id": 1, "method": "gate", "params": params}));
        let r = codeproof::api::handle(&req.unwrap(), &Default::default());
        let r = serde_json::to_value(r).unwrap();
        r["result"]["outcome"]
            .as_str()
            .unwrap_or("none")
            .to_string()
    };
    assert_eq!(gate(json!({})), "accept", "control");
    assert_eq!(gate(json!({"strict": true})), "block");
    let pinned =
        json!({"strict": true, "policy_digest": b.digest("p.toml"), "changed_paths": ["a.txt"]});
    assert_eq!(gate(pinned.clone()), "accept");
    // With no repository, no commit can be compared.
    let mut nowhere = pinned.clone();
    nowhere["repo_root"] = Value::Null;
    assert_eq!(gate(nowhere), "escalate");
    // A misspelt parameter is refused, not ignored.
    assert_eq!(gate(json!({"Strict": true})), "none");
}

// The review of rc.3: an earlier, genuinely signed report was accepted when
// the clone did not contain its commit, and when there was no repository.
// @req(CP-71)
#[test]
fn a_strict_gate_does_not_take_an_old_report_it_cannot_place() {
    let b = Bed::new();
    b.git(&[
        "clone",
        "-q",
        "--no-local",
        "--depth",
        "1",
        ".",
        "../shallow",
    ]);
    std::fs::create_dir(b.path("plain")).unwrap();
    b.write("changed.txt", "a.txt\n");
    let report = |out: &str, kind: &str, commit: &str| {
        let r = json!({"schema_version": "1.0.0", "tool_version": "1.0.0",
            "generated_at": "2026-12-22T00:00:00Z", "verdict": "info",
            "subject": {"kind": kind, "name": "app", "version": commit},
            "checks": [{"id": "aegisq.scan.priority.critical", "title": "t", "kind": "static",
                "verdict": "info", "measurements": {"count": 0.0}, "attributes": {},
                "evidence": [], "reasons": []}]});
        b.write(out, &r.to_string());
        b.ok(&["seal", out, "--sign-key", "ci.pem"]);
    };
    report("old.json", "software", &b.parent);
    report("now.json", "software", &b.head);
    // A model's version may look like a commit id and is not one of ours.
    report("model.json", "model", &b.parent);
    let gate = |policy: &str, repo: &str, report: &str| {
        let more = ["--repo", repo, "--changed-files", "changed.txt"];
        b.write("p.toml", &format!("{policy}{RULE}"));
        let digest = b.digest("p.toml");
        let mut args = vec!["gate", "--policy", "p.toml", "--policy-digest", &digest];
        args.extend(["--evidence-key", "ci.pub", "--report", report]);
        args.extend(more);
        b.run(&args)
    };
    for (repo, report, want, why) in [
        ("shallow", "now.json", 0, ""),
        ("shallow", "old.json", 3, "does not contain"),
        ("shallow", "model.json", 0, ""),
        ("repo", "old.json", 1, "stale"),
        ("plain", "now.json", 3, "cannot be compared"),
        ("plain", "model.json", 0, ""),
    ] {
        let (code, out) = gate(STRICT, repo, report);
        assert_eq!(code, want, "{repo} {report}: {out}");
        assert!(out.contains(why), "{repo} {report}: {out}");
    }
    assert_eq!(
        gate(LAX, "shallow", "old.json").0,
        0,
        "not strict: as before"
    );
}

// @req(CP-71)
#[test]
fn a_verification_report_that_cannot_be_compared_says_so() {
    use codeproof::accept::evidence::load_report_checked;
    let b = Bed::new();
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/compat/0.39.0/verification-report.json");
    let bind = |repo: Option<PathBuf>| {
        let (mut r, mut i) = load_report_checked(&file, None).unwrap();
        let why = gate::bind_evidence(&file, &mut r, &mut i, repo.as_deref()).unwrap();
        (why.unwrap_or_default(), i.note.unwrap_or_default())
    };
    assert!(bind(None).0.contains("no repository was given"));
    assert!(
        bind(Some(b.dir.path().into()))
            .0
            .contains("not inside a git")
    );
    // In a repository it is judged: stale here, and that is the grade's note.
    let (why, note) = bind(Some(b.path("repo")));
    assert!(
        why.contains("records no commit") || note.starts_with("stale"),
        "{why} {note}"
    );
}

// @req(CP-71)
#[test]
fn a_strict_decision_needs_every_report_placed() {
    let policy = LoadedPolicy {
        policy: Policy::parse("[policy]\nname = \"p\"\nrequire_all_checks_pass = true\n").unwrap(),
        digest: "sha256:0".into(),
        path: "p.toml".into(),
    };
    let report: codeproof::accept::evidence::AcceptanceReport = serde_json::from_value(json!({
        "schema_version": "1.0.0", "tool_version": "1", "generated_at": "2026-12-22T00:00:00Z",
        "subject": {"kind": "software", "name": "app"}, "verdict": "pass", "checks": []}))
    .unwrap();
    let reasons = |unbound: Vec<Option<String>>| {
        let opts = GateOptions {
            strict: true,
            unbound,
            ..GateOptions::default()
        };
        let d = gate::decide(&policy, std::slice::from_ref(&report), &opts).unwrap();
        d.reasons.join("\n")
    };
    // A caller that never looked is told so, not trusted.
    assert!(reasons(vec![]).contains("was not established which commit"));
    assert!(!reasons(vec![None]).contains("which commit"));
    assert!(reasons(vec![Some("because".into())]).contains("strict acceptance: because"));
}
