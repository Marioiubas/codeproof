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
// `binds.files` of an export
// ---------------------------------------------------------------------------

fn sha256_of(path: &Path) -> String {
    codeproof::accept::evidence::sha256_hex(&std::fs::read(path).unwrap())
}

/// The digest that identifies a report as evidence: of its canonical JSON.
fn canonical_of(path: &Path) -> String {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    codeproof::accept::evidence::sha256_hex(v.to_string().as_bytes())
}

/// Runs CodeProof in `dir`; the exit code is the test's to judge.
fn codeproof_in(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (out.status.code(), text(&out.stdout) + &text(&out.stderr))
}

fn export_in(dir: &Path, args: &[&str]) -> Envelope {
    let all = [&["export", "intelos", "--output", "env.json"], args].concat();
    let (code, out) = codeproof_in(dir, &all);
    assert_eq!(code, Some(0), "{args:?}: {out}");
    serde_json::from_slice(&std::fs::read(dir.join("env.json")).unwrap()).unwrap()
}

/// The names of the files in `binds.files`, after checking each digest as
/// Intelligence OS does: against the SHA-256 of the file's bytes.
fn bound_files(env: &Envelope) -> Vec<String> {
    let Some(files) = env.detail["binds"]["files"].as_object() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for (path, digest) in files {
        let path = Path::new(path);
        assert_eq!(digest.as_str().unwrap(), sha256_of(path), "{path:?}");
        names.push(path.file_name().unwrap().to_string_lossy().into_owned());
    }
    names.sort();
    names
}

fn not_bound<'a>(env: &'a Envelope, name: &str) -> Vec<&'a str> {
    let all = env.detail["limitations"].as_array().unwrap().iter();
    all.filter_map(|l| l.as_str())
        .filter(|l| l.contains(name) && l.contains("not bound"))
        .collect()
}

// The export wrote the digest of the report's canonical JSON where
// Intelligence OS compares the file's bytes: the record was stale at once.
// @req(CP-36)
#[test]
fn an_exported_report_is_bound_by_the_bytes_of_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/compat/0.39.0/verification-report.json");
    std::fs::copy(fixture, d.join("verification.json")).unwrap();
    let report = software_report(CheckVerdict::Pass);
    std::fs::write(d.join("acceptance.json"), report.to_json().unwrap()).unwrap();
    for name in ["verification.json", "acceptance.json"] {
        let file = d.join(name);
        // Indented, so the two digests differ.
        assert_ne!(sha256_of(&file), canonical_of(&file), "{name}");
        let env = export_in(d, &["--from", name]);
        assert_eq!(bound_files(&env), [name]);
        assert!(not_bound(&env, name).is_empty(), "{:?}", env.detail);

        // Any edit shows, also one that leaves the evidence the same.
        let bound = env.detail["binds"]["files"].as_object().unwrap();
        let bound = bound.values().next().unwrap().as_str().unwrap();
        let canonical = canonical_of(&file);
        let edited = std::fs::read_to_string(&file).unwrap() + "\n";
        std::fs::write(&file, edited).unwrap();
        assert_ne!(bound, sha256_of(&file), "{name}");
        assert_eq!(canonical, canonical_of(&file), "{name}");

        // As evidence, a report is still known by its canonical digest.
        let r = codeproof::accept::evidence::load_any_report(&file).unwrap();
        let source = r.sources.last().unwrap();
        assert_eq!(source.digest, format!("sha256:{canonical}"), "{name}");
    }
}

// @req(CP-36)
#[test]
fn an_export_binds_the_bytes_that_were_judged_not_those_there_now() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("r.json");
    let report = software_report(CheckVerdict::Pass);
    std::fs::write(&file, report.to_json().unwrap()).unwrap();
    let judged = sha256_of(&file);
    let report = codeproof::accept::evidence::load_any_report(&file).unwrap();
    std::fs::write(&file, "{}").unwrap();
    // `--bind` of the same file does not put today's bytes in their place.
    for bind_files in [vec![], vec![file.clone()]] {
        let opts = ExportOptions {
            bind_files,
            ..Default::default()
        };
        let env = intelos::from_acceptance_report(&report, &opts).unwrap();
        let files = env.detail["binds"]["files"].as_object().unwrap();
        let digests: Vec<_> = files.values().filter_map(|v| v.as_str()).collect();
        assert_eq!(digests, [judged.as_str()]);
    }
}

// A report can be written over the file that it is made from. That is no
// conflict: the report is what is there and what was judged.
// @req(CP-36)
#[test]
fn a_report_written_over_its_input_is_bound() {
    let (dir, _, _) = gate_repo();
    let d = dir.path();
    let policy = "[policy]\nname = \"any\"\n[[rules]]\nid = \"any\"\nchecks = \"*\"\n";
    std::fs::write(d.join("any.toml"), policy).unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-q", "-m", "policy"]);
    let pin = format!("sha256:{}", sha256_of(&d.join("any.toml")));
    let results = r#"[{"filename": "x.yaml", "namespace": "main", "successes": 3}]"#;
    std::fs::write(d.join("opa.json"), results).unwrap();
    let suite = software_report(CheckVerdict::Pass).to_json().unwrap();
    std::fs::write(d.join("suite.json"), suite).unwrap();
    for (file, command) in [
        ("opa.json", "import opa opa.json --output opa.json"),
        (
            "suite.json",
            "evidence --from suite.json --output suite.json",
        ),
    ] {
        let args: Vec<&str> = command.split(' ').collect();
        let (code, out) = codeproof_in(d, &args);
        assert_eq!(code, Some(0), "{out}");
        for bind in [&[][..], &["--bind", file]] {
            let env = export_in(d, &[&["--from", file, "--subject", "s"], bind].concat());
            assert_eq!(env.status, "pass");
            assert_eq!(bound_files(&env), [file]);
            assert!(not_bound(&env, &format!("{file} is")).is_empty());
            let said = env.detail["limitations"].to_string();
            assert!(said.contains("written over a file"), "{said}");
        }
        let gate = format!(
            "gate --policy any.toml --report {file} --diff HEAD --policy-digest {pin} --decision-out d.json"
        );
        let (code, out) = codeproof_in(d, &gate.split(' ').collect::<Vec<_>>());
        assert_eq!(code, Some(0), "{out}");
        let decision = ["--decision", "d.json", "--subject", "release:s@1"];
        let env = export_in(d, &[&decision[..], &["--bind", file]].concat());
        assert_eq!(env.status, "pass");
        assert_eq!(bound_files(&env), ["any.toml", file]);
        let env = export_in(d, &decision);
        assert_eq!(env.status, "pass");
        assert_eq!(bound_files(&env), ["any.toml"]);
        let left_out = not_bound(&env, &format!("{file} is"));
        assert_eq!(left_out.len(), 1, "{left_out:?}");
    }
}

// A report takes the place of its own input only, and not of what another
// report judged under the same name, in either order and with the file gone.
// @req(CP-36)
#[test]
fn a_file_that_two_reports_judged_differently_is_a_conflict() {
    let (dir, _, _) = gate_repo();
    let d = dir.path();
    let policy = "[policy]\nname = \"any\"\n[[rules]]\nid = \"any\"\nchecks = \"*\"\n";
    std::fs::write(d.join("any.toml"), policy).unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-q", "-m", "policy"]);
    let pin = format!("sha256:{}", sha256_of(&d.join("any.toml")));
    let run = |command: &str| {
        let (code, out) = codeproof_in(d, &command.split(' ').collect::<Vec<_>>());
        assert_eq!(code, Some(0), "{command}: {out}");
    };
    let results = |file: &str, n: u32| {
        let text = format!(r#"[{{"filename": "x.yaml", "namespace": "n{n}", "successes": 3}}]"#);
        std::fs::write(d.join(file), text).unwrap();
    };
    let status = |first: &str, second: &str, bind: &[&str]| {
        run(&format!(
            "gate --policy any.toml --report {first} --report {second} --diff HEAD --policy-digest {pin} --decision-out d.json"
        ));
        let decision = ["--decision", "d.json", "--subject", "release:s@1"];
        let there = export_in(d, &[&decision[..], bind].concat());
        std::fs::rename(d.join("c.json"), d.join("kept")).unwrap();
        let gone = export_in(d, &decision);
        std::fs::rename(d.join("kept"), d.join("c.json")).unwrap();
        (there.status, gone.status)
    };
    let conflict = ("inconclusive".to_string(), "inconclusive".to_string());
    // Another report, and one made in place, over what a.json was made from.
    for input in ["other.json", "c.json"] {
        results("c.json", 1);
        run("import opa c.json --output a.json");
        results(input, 2);
        run(&format!("import opa {input} --output c.json"));
        assert_eq!(status("a.json", "c.json", &[]), conflict, "{input}");
        assert_eq!(status("c.json", "a.json", &[]), conflict, "{input}");
        let bind = ["--bind", "c.json"];
        assert_eq!(status("a.json", "c.json", &bind), conflict, "{input}");
    }
    // One file under two spellings.
    results("c.json", 1);
    run("import opa c.json --output a.json");
    results("c.json", 2);
    run("import opa ./tests/../c.json --output b.json");
    assert_eq!(status("a.json", "b.json", &[]), conflict);
    // Two versions of a report that others were made from.
    run("import opa c.json --output c.json");
    run("evidence --from c.json --output a.json");
    results("c.json", 3);
    run("import opa c.json --output c.json");
    run("evidence --from c.json --output b.json");
    assert_eq!(status("a.json", "b.json", &[]), conflict);
    // Also if one of them is gated itself, next to what was made from the
    // other, and names no sources (as reports of `verify` do).
    let bare = |name: &str| {
        let mut r = software_report(CheckVerdict::Pass);
        r.subject.name = name.into();
        std::fs::write(d.join("c.json"), r.to_json().unwrap()).unwrap();
    };
    bare("one");
    run("evidence --from c.json --output a.json");
    bare("two");
    assert_eq!(status("a.json", "c.json", &[]), conflict);
    assert_eq!(status("c.json", "a.json", &[]), conflict);
    // The same version is none.
    run("evidence --from c.json --output b.json");
    run("evidence --from c.json --output a.json");
    let pass = ("pass".to_string(), "pass".to_string());
    assert_eq!(status("a.json", "b.json", &["--bind", "c.json"]), pass);
    assert_eq!(status("c.json", "a.json", &["--bind", "c.json"]), pass);
}

// A model evaluation and an agent's contracts have envelopes of their own.
// @req(CP-37)
#[test]
fn every_file_of_an_evaluation_is_bound_by_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (mut items, mut answers) = (String::new(), String::new());
    for i in 0..60 {
        items += &format!("{{\"id\": \"{i}\", \"input\": \"q{i}\", \"expected\": \"a\"}}\n");
        answers += &format!("{{\"id\": \"{i}\", \"output\": \"a\"}}\n");
    }
    std::fs::write(d.join("items.jsonl"), items).unwrap();
    std::fs::write(d.join("answers.jsonl"), answers).unwrap();
    let contracts = "[agent]\nname = \"a\"\nmin_trials = 1\n\n[[contracts]]\nid = \"no-delete\"\nkind = \"forbidden_tool_call\"\ntools = [\"delete\"]\n";
    std::fs::write(d.join("contracts.toml"), contracts).unwrap();
    std::fs::write(
        d.join("traces.jsonl"),
        "{\"id\": \"1\", \"tool_calls\": []}\n",
    )
    .unwrap();
    let model = "eval model --model m --task qa --dataset items.jsonl --predictions answers.jsonl --min-score 0.5 --min-samples 30 --output model.json";
    let agent = "eval agent --contracts contracts.toml --traces traces.jsonl --output agent.json";
    let labels = "{\"id\": \"1\", \"label\": \"pass\"}\n";
    std::fs::write(d.join("judge.jsonl"), labels).unwrap();
    std::fs::write(d.join("human.jsonl"), labels).unwrap();
    let judge = "eval judge --name j --subject task --judge judge.jsonl --human human.jsonl --output judged.json";
    for (command, report, kind, files) in [
        (
            judge,
            "judged.json",
            "verification",
            ["human.jsonl", "judge.jsonl", "judged.json"],
        ),
        (
            model,
            "model.json",
            "model_evaluation",
            ["answers.jsonl", "items.jsonl", "model.json"],
        ),
        (
            agent,
            "agent.json",
            "agent_contract",
            ["agent.json", "contracts.toml", "traces.jsonl"],
        ),
    ] {
        let args: Vec<&str> = command.split(' ').collect();
        let (_, out) = codeproof_in(d, &args);
        assert!(d.join(report).is_file(), "{out}");
        let env = export_in(d, &["--from", report, "--subject", "s"]);
        assert_eq!(env.kind, kind);
        assert_eq!(bound_files(&env), files);
    }

    // The digest of a data set's manifest is of what was parsed.
    use codeproof::accept::eval::dataset;
    let manifest = d.join("items.toml");
    std::fs::write(&manifest, "name = \"items\"\n").unwrap();
    let judged = format!("sha256:{}", sha256_of(&manifest));
    let m = dataset::load_manifest(&manifest).unwrap();
    std::fs::write(&manifest, "name = \"other\"\n").unwrap();
    let items = d.join("items.jsonl");
    let r = dataset::check_dataset(&items, Some((&manifest, &m)), &Default::default()).unwrap();
    let source = r.sources.iter().find(|s| s.kind == "dataset_manifest");
    assert_eq!(source.unwrap().digest, judged);
}

// A saved report or decision names the reports it was made from by their
// canonical digests, and those bytes are not at hand any more.
// @req(CP-36)
#[test]
fn a_digest_that_is_not_of_the_bytes_is_never_bound() {
    let (dir, _, digest) = gate_repo();
    let d = dir.path();
    let report = software_report(CheckVerdict::Pass).to_json().unwrap();
    std::fs::write(d.join("first.json"), report).unwrap();
    let (code, out) = codeproof_in(
        d,
        &[
            "evidence",
            "--from",
            "first.json",
            "--output",
            "second.json",
        ],
    );
    assert_eq!(code, Some(0), "{out}");
    let env = export_in(d, &["--from", "second.json"]);
    assert_eq!(bound_files(&env), ["second.json"]);
    assert_eq!(not_bound(&env, "first.json").len(), 1, "{:?}", env.detail);

    let gate = [
        "gate",
        "--policy",
        "release.toml",
        "--report",
        "first.json",
        "--diff",
        "HEAD",
        "--policy-digest",
        &digest,
        "--decision-out",
        "decision.json",
    ];
    let (code, out) = codeproof_in(d, &gate);
    assert_eq!(code, Some(0), "{out}");
    let subject = ["--decision", "decision.json", "--subject", "release:svc@1"];
    let env = export_in(d, &subject);
    assert_eq!(env.status, "pass");
    assert_eq!(bound_files(&env), ["release.toml"]);
    assert_eq!(not_bound(&env, "first.json").len(), 1, "{:?}", env.detail);
    // Named with `--bind`, it is compared with what was judged and bound.
    let env = export_in(d, &[&subject[..], &["--bind", "first.json"]].concat());
    assert_eq!(bound_files(&env), ["first.json", "release.toml"]);
    assert!(not_bound(&env, "first.json").is_empty());
    assert_eq!(env.status, "pass");
    // The same evidence indented in another way is bound as it is now; an
    // edited report is not what was judged.
    let first = std::fs::read_to_string(d.join("first.json")).unwrap();
    std::fs::write(d.join("first.json"), first.clone() + "\n").unwrap();
    let env = export_in(d, &[&subject[..], &["--bind", "first.json"]].concat());
    assert_eq!(bound_files(&env), ["first.json", "release.toml"]);
    assert_eq!(env.status, "pass");
    let edited = first.replace("\"svc\"", "\"other\"");
    assert_ne!(edited, first);
    std::fs::write(d.join("first.json"), edited).unwrap();
    let env = export_in(d, &[&subject[..], &["--bind", "first.json"]].concat());
    assert_eq!(bound_files(&env), ["release.toml"]);
    assert_eq!(env.status, "inconclusive");
    let said = env.detail["limitations"].to_string();
    assert!(
        said.contains("it no longer holds what was judged"),
        "{said}"
    );

    // A remediation report names its decisions by their own digests.
    let mut r = serde_json::to_value(software_report(CheckVerdict::Pass)).unwrap();
    let own = serde_json::from_slice::<serde_json::Value>(
        &std::fs::read(d.join("decision.json")).unwrap(),
    )
    .unwrap()["decision_digest"]
        .clone();
    r["sources"] = serde_json::json!([
        {"kind": "original-decision", "path": "decision.json", "digest": own},
        {"kind": "fresh-decision", "path": "decision.json", "digest": own},
    ]);
    std::fs::write(d.join("remediation.json"), r.to_string()).unwrap();
    let env = export_in(d, &["--from", "remediation.json"]);
    assert_eq!(bound_files(&env), ["remediation.json"]);
    assert_eq!(not_bound(&env, "decision.json").len(), 1);
    let bind = ["--from", "remediation.json", "--bind", "decision.json"];
    let env = export_in(d, &bind);
    assert_eq!(bound_files(&env), ["decision.json", "remediation.json"]);
    assert_eq!(env.status, "pass");
    let decision = std::fs::read_to_string(d.join("decision.json")).unwrap();
    let edited = decision.replace("svc-release", "another");
    std::fs::write(d.join("decision.json"), edited).unwrap();
    let env = export_in(d, &bind);
    assert_eq!(bound_files(&env), ["remediation.json"]);
    assert_eq!(env.status, "inconclusive");
}

// Two reports judged one path while it held different things: the last digest
// won, and the record passed for a file that one of them never saw. Base
// policies were not bound at all.
// @req(CP-36)
#[test]
fn a_decision_is_bound_to_all_that_it_was_judged_on() {
    let (dir, policy_path, digest) = gate_repo();
    let d = dir.path();
    let policy = Policy::load(&policy_path).unwrap();
    let data = d.join("data.jsonl");
    let report = |content: &str| {
        std::fs::write(&data, content).unwrap();
        let mut r = software_report(CheckVerdict::Pass);
        r.sources.push(codeproof::accept::evidence::SourceRef {
            kind: "dataset".into(),
            path: data.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", sha256_of(&data)),
        });
        r
    };
    let (old, new) = (report("old"), report("new"));
    let base = d.join("org.toml");
    std::fs::write(&base, "org").unwrap();
    let opts = GateOptions {
        expected_policy_digest: Some(digest),
        changed_paths: Some(vec![]),
        ..Default::default()
    };
    let export = |reports: &[AcceptanceReport]| {
        let mut decision = decide(&policy, reports, &opts).unwrap();
        assert_eq!(decision.outcome, Outcome::Accept);
        let layer = codeproof::accept::policy_layers::LayerRef {
            name: "org".into(),
            path: base.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", codeproof::accept::evidence::sha256_hex(b"org")),
            key_id: "k".into(),
            serial: None,
        };
        decision.policy.layers.push(layer);
        decision.seal().unwrap();
        let o = ExportOptions {
            subject: Some("release:svc@1".into()),
            ..Default::default()
        };
        intelos::from_decision(&decision, None, &o).unwrap()
    };
    let env = export(&[new.clone(), new.clone()]);
    assert_eq!(env.status, "pass");
    assert_eq!(
        bound_files(&env),
        ["data.jsonl", "org.toml", "release.toml"]
    );
    for reports in [[old.clone(), new.clone()], [new.clone(), old.clone()]] {
        let env = export(&reports);
        assert_eq!(env.status, "inconclusive", "{}", env.title);
        let said = env.detail["limitations"].to_string();
        assert!(said.contains("judged with different contents"), "{said}");
    }
    // Also when the file is gone.
    let kept = std::fs::read(&data).unwrap();
    std::fs::remove_file(&data).unwrap();
    let env = export(&[old, new.clone()]);
    assert_eq!(env.status, "inconclusive", "{}", env.title);
    std::fs::write(&data, kept).unwrap();
    // What was judged stays bound when the files have changed since.
    std::fs::write(&data, "edited").unwrap();
    std::fs::write(&base, "weaker").unwrap();
    let env = export(&[new]);
    let files = env.detail["binds"]["files"].as_object().unwrap();
    for (file, judged) in [(&data, &b"new"[..]), (&base, b"org")] {
        let file = codeproof::paths::canonicalize(file).unwrap();
        let judged = codeproof::accept::evidence::sha256_hex(judged);
        assert_eq!(files[file.to_str().unwrap()], judged.as_str());
    }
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
