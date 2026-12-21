//! v0.32: enterprise deployment and ecosystem (CP-60).
//!
//! Transparency log, policy layers, key revocation, fleet view, CI
//! annotations, the language server and the multi-tenant HTTP server.

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::policy::Policy;
use codeproof::accept::{fleet, keys, policy_layers, translog};
use codeproof::api_http::{self, HttpConfig, Limits, Tenant};
use codeproof::model::{Confidence, Finding, FindingKind, Severity};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let o = Command::new(bin()).args(args).output().unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// An Ed25519 key pair, or `None` where openssl lacks Ed25519 (never on
/// Linux, where CI must exercise signing).
fn ed25519(dir: &Path, name: &str) -> Option<(PathBuf, PathBuf)> {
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

fn decision(n: u32, verdict: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"kind": "codeproof-decision", "n": n, "verdict": verdict})).unwrap()
}

fn log_with_three(dir: &Path) -> PathBuf {
    let log = dir.join("audit.jsonl");
    for (i, v) in ["PASS", "FAIL", "PASS"].iter().enumerate() {
        let e = translog::append(&log, "decision", &decision(i as u32, v)).unwrap();
        assert_eq!(e.seq, i as u64);
    }
    log
}

fn lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

fn write_lines(p: &Path, ls: &[String]) {
    std::fs::write(p, ls.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
}

// @req(CP-60)
#[test]
fn the_transparency_log_detects_edits_deletions_and_reordering() {
    let dir = tempfile::tempdir().unwrap();
    let log = log_with_three(dir.path());
    let ok = translog::verify(&log, None).unwrap();
    assert!(ok.valid, "{ok:?}");
    assert_eq!(ok.entries, 3);
    let entries = translog::read(&log).unwrap();
    assert_eq!(entries[0].prev, translog::GENESIS);
    assert_eq!(entries[1].prev, entries[0].hash);
    assert_eq!(entries[2].prev, entries[1].hash);
    assert_eq!(
        entries[1].record,
        String::from_utf8(decision(1, "FAIL")).unwrap()
    );

    let original = lines(&log);
    let tampered = |ls: Vec<String>| {
        write_lines(&log, &ls);
        let v = translog::verify(&log, None).unwrap();
        write_lines(&log, &original);
        v
    };
    // Rewrite the FAIL decision as a PASS.
    let mut edited = original.clone();
    edited[1] = edited[1].replace("FAIL", "PASS");
    let v = tampered(edited);
    assert!(!v.valid);
    assert!(
        v.reason.unwrap().contains("entry 1"),
        "the broken entry is named"
    );
    // Drop it.
    let v = tampered(vec![original[0].clone(), original[2].clone()]);
    assert!(!v.valid);
    // Swap two entries.
    let v = tampered(vec![
        original[0].clone(),
        original[2].clone(),
        original[1].clone(),
    ]);
    assert!(!v.valid);
    // Recompute the edited entry's own digests: the next link still breaks.
    let mut e1: Value = serde_json::from_str(&original[1]).unwrap();
    let forged = String::from_utf8(decision(1, "PASS")).unwrap();
    e1["record"] = json!(forged);
    e1["record_sha256"] = json!(codeproof::accept::evidence::sha256_hex(forged.as_bytes()));
    let v = tampered(vec![
        original[0].clone(),
        e1.to_string(),
        original[2].clone(),
    ]);
    assert!(!v.valid, "a forged entry cannot keep the chain");

    // Nothing is appended to a broken chain.
    let mut edited = original.clone();
    edited[0] = edited[0].replace("PASS", "FAIL");
    write_lines(&log, &edited);
    let err = translog::append(&log, "decision", &decision(9, "PASS")).unwrap_err();
    assert!(format!("{err:#}").contains("refusing to append"), "{err:#}");
    write_lines(&log, &original);

    // Records must be JSON and of a known kind.
    assert!(translog::append(&log, "decision", b"not json").is_err());
    assert!(translog::append(&log, "deploy", &decision(9, "PASS")).is_err());
    assert_eq!(
        translog::read(&log).unwrap().len(),
        3,
        "refused appends leave no trace"
    );

    let siem = translog::siem_lines(&translog::read(&log).unwrap());
    assert_eq!(siem.len(), 3);
    assert_eq!(siem[2]["seq"], 2);
}

// @req(CP-60)
#[test]
fn a_signed_checkpoint_catches_truncation_and_a_revoked_key_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = ed25519(dir.path(), "log") else {
        return;
    };
    let log = log_with_three(dir.path());
    let cp_path = dir.path().join("cp.json");
    let (code, _, err) = run(&[
        "audit",
        "checkpoint",
        log.to_str().unwrap(),
        "--sign-key",
        key.to_str().unwrap(),
        "-o",
        cp_path.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{err}");
    let verify = |extra: &[&str]| {
        let mut a = vec![
            "audit",
            "verify-log",
            log.to_str().unwrap(),
            "--checkpoint",
            cp_path.to_str().unwrap(),
            "--key",
            pubkey.to_str().unwrap(),
        ];
        a.extend_from_slice(extra);
        run(&a)
    };
    let (code, out, err) = verify(&[]);
    assert_eq!(code, Some(0), "{out}{err}");

    // Appending after the checkpoint keeps it valid.
    translog::append(&log, "approval", &decision(3, "PASS")).unwrap();
    assert_eq!(verify(&[]).0, Some(0));

    // Dropping the tail is invisible to the chain alone, not to the checkpoint.
    let original = lines(&log);
    write_lines(&log, &original[..2]);
    assert!(translog::verify(&log, None).unwrap().valid);
    let (code, out, _) = verify(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("removed"), "{out}");
    // Replacing the history with a fresh chain of the same length fails too.
    std::fs::remove_file(&log).unwrap();
    for i in 0..4 {
        translog::append(&log, "decision", &decision(i, "PASS")).unwrap();
    }
    assert!(translog::verify(&log, None).unwrap().valid);
    let (code, out, _) = verify(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("checkpointed head"), "{out}");
    write_lines(&log, &original);

    // A checkpoint signed by a revoked key fails.
    let id = keys::key_id(&pubkey).unwrap();
    assert_eq!(
        id,
        keys::key_id(&key).unwrap(),
        "private and public keys share an id"
    );
    let revoked = dir.path().join("revoked.txt");
    std::fs::write(
        &revoked,
        format!("# rotated after the incident\n{}\n", id.to_uppercase()),
    )
    .unwrap();
    let list = keys::RevocationList::load(&revoked).unwrap();
    assert!(list.is_revoked(&id));
    assert_eq!(list.len(), 1);
    let (code, out, err) = verify(&["--revoked", revoked.to_str().unwrap()]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(format!("{out}{err}").contains("revoked"), "{out}{err}");
    assert!(keys::RevocationList::parse("not-a-key-id\n").is_err());
    assert!(
        keys::RevocationList::parse("abc\n").is_err(),
        "ids are at least 8 hex digits"
    );
}

// @req(CP-60)
#[test]
fn the_audit_cli_appends_verifies_and_exports() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("audit.jsonl");
    let rec = dir.path().join("d.json");
    std::fs::write(&rec, decision(0, "PASS")).unwrap();
    let l = log.to_str().unwrap();
    let r = rec.to_str().unwrap();
    assert_eq!(
        run(&["audit", "append", l, "--kind", "policy", r]).0,
        Some(0)
    );
    assert_eq!(
        run(&["audit", "append", l, "--kind", "decision", r]).0,
        Some(2),
        "a decision must be a decision record"
    );
    assert_eq!(
        run(&["audit", "append", l, "--kind", "approval", r]).0,
        Some(0)
    );
    assert_eq!(
        run(&["audit", "append", l, "--kind", "nonsense", r]).0,
        Some(2)
    );
    let (code, out, _) = run(&["audit", "verify-log", l]);
    assert_eq!(code, Some(0), "{out}");
    let (code, out, _) = run(&["audit", "export", l, "--format", "siem"]);
    assert_eq!(code, Some(0));
    let rows: Vec<Value> = out
        .lines()
        .map(|x| serde_json::from_str(x).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["event_kind"], "policy");
    assert_eq!(rows[1]["event_kind"], "approval");
    assert_eq!(rows[1]["prev_hash"], rows[0]["entry_hash"]);
    let mut ls = lines(&log);
    ls[0] = ls[0].replace("PASS", "FAIL");
    write_lines(&log, &ls);
    let (code, out, _) = run(&["audit", "verify-log", l]);
    assert_eq!(code, Some(1), "{out}");
}

const ORG: &str = r#"
[policy]
name = "org"
on_inconclusive = "block"
multiplicity = "holm"
family_alpha = 0.05

[[rules]]
id = "accuracy"
checks = "model.*"
metric = "accuracy"
min = 0.9
min_n = 200

[protect]
paths = ["policy/**"]
"#;

// @req(CP-60)
#[test]
fn policy_layers_may_only_tighten() {
    let org = Policy::parse(ORG).unwrap();
    let looser = Policy::parse(
        "[policy]\nname = \"team\"\n\n[[rules]]\nid = \"accuracy\"\nchecks = \"model.*\"\nmetric = \"accuracy\"\nmin = 0.8\nmin_n = 50\n",
    )
    .unwrap();
    let bad = policy_layers::loosenings(&org, &looser);
    assert_eq!(bad.len(), 2, "{bad:?}");
    assert!(bad.iter().any(|b| b.contains("min")), "{bad:?}");
    assert!(bad.iter().any(|b| b.contains("min_n")), "{bad:?}");
    let err = policy_layers::merge(&org, &looser).unwrap_err();
    assert!(format!("{err:#}").contains("loosens"), "{err:#}");

    let other_checks = Policy::parse(
        "[policy]\nname = \"team\"\n\n[[rules]]\nid = \"accuracy\"\nchecks = \"model.easy*\"\nmetric = \"accuracy\"\nmin = 0.95\n",
    )
    .unwrap();
    assert!(
        !policy_layers::loosenings(&org, &other_checks).is_empty(),
        "narrowing which checks a rule covers is a loosening"
    );

    let stricter = Policy::parse(
        "[policy]\nname = \"team\"\n\n[[rules]]\nid = \"accuracy\"\nchecks = \"model.*\"\nmetric = \"accuracy\"\nmin = 0.95\nmin_n = 400\n\n[[rules]]\nid = \"latency\"\nchecks = \"perf.*\"\nmetric = \"p99_ms\"\nmax = 300\n\n[protect]\npaths = [\"models/**\"]\n",
    )
    .unwrap();
    assert!(policy_layers::loosenings(&org, &stricter).is_empty());
    let m = policy_layers::merge(&org, &stricter).unwrap();
    assert_eq!(m.policy.name, "team");
    assert_eq!(m.rules.len(), 2);
    assert_eq!(m.rules[0].min, Some(0.95));
    assert_eq!(m.rules[0].min_n, Some(400));
    // A layer that leaves a setting out does not reset it.
    let text = format!("{:?}", m.policy);
    assert!(text.contains("Block"), "{text}");
    assert!(text.contains("Holm"), "{text}");
    assert_eq!(m.policy.family_alpha, Some(0.05));
    assert_eq!(m.protect.paths.len(), 2);
    assert!(policy_layers::merge_all(&[]).is_err());
}

// @req(CP-60)
#[test]
fn base_policies_must_be_signed_and_the_decision_records_them() {
    let dir = tempfile::tempdir().unwrap();
    let org = dir.path().join("org.toml");
    std::fs::write(&org, ORG).unwrap();
    let repo =
        Policy::parse("[policy]\nname = \"repo\"\nrequire_all_checks_pass = true\n").unwrap();
    let Some((key, pubkey)) = ed25519(dir.path(), "org") else {
        return;
    };
    let err = policy_layers::resolve(std::slice::from_ref(&org), &pubkey, &repo).unwrap_err();
    assert!(format!("{err:#}").contains("attestation"), "{err:#}");

    let (code, _, err) = run(&[
        "attest",
        "sign",
        org.to_str().unwrap(),
        "--purpose",
        policy_layers::PURPOSE,
        "--key",
        key.to_str().unwrap(),
        "--signer",
        "platform-team",
    ]);
    assert_eq!(code, Some(0), "{err}");
    let (merged, refs) =
        policy_layers::resolve(std::slice::from_ref(&org), &pubkey, &repo).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].name, "org");
    assert_eq!(refs[0].key_id, keys::key_id(&pubkey).unwrap());
    assert_eq!(merged.rules.len(), 1, "the org rule reaches the repository");

    // Editing the signed layer breaks it.
    std::fs::write(&org, ORG.replace("min = 0.9", "min = 0.5")).unwrap();
    assert!(policy_layers::resolve(std::slice::from_ref(&org), &pubkey, &repo).is_err());

    // `policy resolve` prints a merged policy that parses.
    std::fs::write(&org, ORG).unwrap();
    let repo_path = dir.path().join("repo.toml");
    std::fs::write(
        &repo_path,
        "[policy]\nname = \"repo\"\nrequire_all_checks_pass = true\n",
    )
    .unwrap();
    let (code, out, err) = run(&[
        "policy",
        "resolve",
        org.to_str().unwrap(),
        repo_path.to_str().unwrap(),
        "--layer-key",
        pubkey.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{err}");
    let p = Policy::parse(&out).unwrap();
    assert_eq!(p.rules[0].min, Some(0.9));
}

fn report(dir: &Path, file: &str, at: &str, verdicts: &[CheckVerdict]) {
    let checks = verdicts
        .iter()
        .enumerate()
        .map(|(i, v)| Check::new(format!("c{i}"), "check", EvidenceKind::Observed).verdict(*v))
        .collect();
    let mut r = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Software,
            name: "svc".into(),
            version: None,
            digest: None,
        },
        checks,
    );
    r.generated_at = at.parse().unwrap();
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(file), r.to_json().unwrap()).unwrap();
}

// @req(CP-60)
#[test]
fn the_fleet_view_summarises_each_repository_by_its_latest_report() {
    use CheckVerdict::{Fail, Pass};
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("reports/a");
    let b = root.path().join("reports/b");
    // Written in the wrong order on purpose: history follows generated_at.
    report(
        &a,
        "2.json",
        "2026-12-02T00:00:00Z",
        &[Pass, Pass, Pass, Pass],
    );
    report(
        &a,
        "1.json",
        "2026-12-01T00:00:00Z",
        &[Pass, Fail, Pass, Fail],
    );
    report(&b, "1.json", "2026-12-01T00:00:00Z", &[Pass, Fail]);
    std::fs::write(b.join("broken.json"), "{not json").unwrap();
    let list = root.path().join("repos.txt");
    std::fs::write(
        &list,
        "# name directory\npayments reports/a\nsearch reports/b\nempty reports/none\n",
    )
    .unwrap();
    let f = fleet::fleet_report(&list).unwrap();
    assert_eq!(f.schema, fleet::SCHEMA);
    assert_eq!(f.repositories.len(), 3);
    let pay = &f.repositories[0];
    assert_eq!(pay.trend, vec![Fail, Pass]);
    assert_eq!(pay.latest.as_ref().unwrap().pass_rate, Some(1.0));
    assert_eq!(pay.pass_rate_change, Some(0.5));
    let search = &f.repositories[1];
    assert_eq!(search.latest.as_ref().unwrap().verdict, Fail);
    assert_eq!(
        search.skipped.len(),
        1,
        "an unreadable report is listed, not dropped"
    );
    assert!(f.repositories[2].latest.is_none());
    assert_eq!(f.summary.get("pass"), Some(&1));
    assert_eq!(f.summary.get("fail"), Some(&1));
    assert_eq!(
        f.summary.get("inconclusive"),
        Some(&1),
        "no report is not a pass"
    );
    let md = fleet::render_markdown(&f);
    assert!(md.contains("| payments |"), "{md}");

    std::fs::write(&list, "x reports/a\nx reports/b\n").unwrap();
    assert!(fleet::read_repo_list(&list).is_err(), "names are unique");
    std::fs::write(&list, "only-a-name\n").unwrap();
    assert!(fleet::read_repo_list(&list).is_err());
}

fn finding(file: &str, line: usize, message: &str) -> Finding {
    Finding {
        kind: FindingKind::AssertionlessTest,
        severity: Severity::High,
        confidence: Confidence::High,
        file: file.into(),
        line,
        column: 1,
        symbol: "test_x".into(),
        message: message.into(),
        snippet: String::new(),
    }
}

// @req(CP-60)
#[test]
fn annotations_cannot_inject_workflow_commands() {
    let hostile = finding(
        "src/a,b:c.py",
        3,
        "no assertion\n::add-mask::hunter2\r\n::set-output name=x::y 100%",
    );
    let out = codeproof::annotations::github(
        std::slice::from_ref(&hostile),
        &[(
            "gen/huge.py".into(),
            "parse tree too deep\n::error::x".into(),
        )],
    );
    let ls: Vec<&str> = out.lines().collect();
    assert_eq!(ls.len(), 2, "one command per finding: {out}");
    assert!(
        ls[0].starts_with("::error file=src/a%2Cb%3Ac.py,line=3,col=1,title="),
        "{}",
        ls[0]
    );
    assert!(ls[0].contains("%0A::add-mask::hunter2%0D%0A"), "{}", ls[0]);
    assert!(ls[0].ends_with("100%25"), "{}", ls[0]);
    assert!(
        ls[1].starts_with("::warning file=gen/huge.py,"),
        "{}",
        ls[1]
    );
    for l in &ls {
        assert!(!l.contains('\r'), "{l}");
        assert_eq!(
            l.matches("::add-mask::").count(),
            l.matches("%0A::add-mask::").count(),
            "{l}"
        );
    }

    let gl = codeproof::annotations::gitlab(std::slice::from_ref(&hostile), &[]);
    let moved =
        codeproof::annotations::gitlab(&[finding("src/a,b:c.py", 40, &hostile.message)], &[]);
    let reworded = codeproof::annotations::gitlab(&[finding("src/a,b:c.py", 3, "other")], &[]);
    assert_eq!(gl[0]["severity"], "major");
    assert_eq!(gl[0]["location"]["lines"]["begin"], 3);
    assert_eq!(
        gl[0]["fingerprint"], moved[0]["fingerprint"],
        "moving a finding keeps it"
    );
    assert_ne!(gl[0]["fingerprint"], reworded[0]["fingerprint"]);
}

// @req(CP-60)
#[test]
fn scan_writes_github_and_gitlab_formats() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("test_x.py"), "def test_x():\n    pass\n").unwrap();
    let p = dir.path().to_str().unwrap();
    let (_, out, err) = run(&[
        "--color",
        "never",
        "scan",
        p,
        "--format",
        "github",
        "--fail-on",
        "none",
    ]);
    assert!(
        out.lines()
            .any(|l| l.starts_with("::error file=test_x.py,line=1")),
        "{out}{err}"
    );
    let (_, out, err) = run(&[
        "--color",
        "never",
        "scan",
        p,
        "--format",
        "gitlab",
        "--fail-on",
        "none",
    ]);
    let v: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}{err}"));
    assert!(
        v.as_array()
            .unwrap()
            .iter()
            .any(|i| i["location"]["path"] == "test_x.py"),
        "{v}"
    );
}

fn frame(v: &Value) -> Vec<u8> {
    let b = serde_json::to_vec(v).unwrap();
    let mut out = format!("Content-Length: {}\r\n\r\n", b.len()).into_bytes();
    out.extend(b);
    out
}

/// Runs before a scripted chunk is read.
type Hook = Option<Box<dyn FnOnce()>>;

/// Input that runs an action before each chunk is read, so a file can
/// change between two messages of one session.
struct Scripted {
    chunks: std::collections::VecDeque<(Hook, Vec<u8>)>,
    cur: std::io::Cursor<Vec<u8>>,
}

impl Read for Scripted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = self.cur.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            let Some((action, bytes)) = self.chunks.pop_front() else {
                return Ok(0);
            };
            if let Some(a) = action {
                a();
            }
            self.cur = std::io::Cursor::new(bytes);
        }
    }
}

fn lsp_session(chunks: Vec<(Hook, Value)>) -> (i32, Vec<Value>) {
    let input = Scripted {
        chunks: chunks.into_iter().map(|(a, v)| (a, frame(&v))).collect(),
        cur: std::io::Cursor::new(vec![]),
    };
    let mut out = Vec::new();
    let code = codeproof::lsp::serve_sequential(input, &mut out).unwrap();
    let mut r = std::io::BufReader::new(&out[..]);
    let mut msgs = Vec::new();
    while let Some(m) = codeproof::lsp::read_message(&mut r).unwrap() {
        msgs.push(m);
    }
    (code, msgs)
}

// @req(CP-60)
#[test]
fn the_language_server_publishes_and_clears_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    // A canonical path, written without the `\\?\` prefix Windows adds: that
    // is the form a `file:` URI maps back to.
    let root = codeproof::paths::canonicalize(dir.path()).unwrap();
    let test_file = root.join("test my app.py");
    std::fs::write(&test_file, "def test_x():\n    pass\n").unwrap();
    let uri = codeproof::lsp::path_to_uri(&test_file);
    assert!(uri.contains("test%20my%20app.py"), "{uri}");
    assert_eq!(codeproof::lsp::uri_to_path(&uri).unwrap(), test_file);
    assert_eq!(codeproof::lsp::uri_to_path("https://x/y"), None);

    let fixed = test_file.clone();
    let fix: Box<dyn FnOnce()> = Box::new(move || {
        std::fs::write(&fixed, "def test_x():\n    assert 1 + 1 == 2\n").unwrap();
    });
    let (code, msgs) = lsp_session(vec![
        (
            None,
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": {"rootUri": codeproof::lsp::path_to_uri(&root)}}),
        ),
        (
            None,
            json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
                   "params": {"textDocument": {"uri": uri, "languageId": "python", "version": 1, "text": ""}}}),
        ),
        (
            None,
            json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/hover", "params": {}}),
        ),
        (
            Some(fix),
            json!({"jsonrpc": "2.0", "method": "textDocument/didSave",
                   "params": {"textDocument": {"uri": uri}}}),
        ),
        (
            None,
            json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}),
        ),
        (None, json!({"jsonrpc": "2.0", "method": "exit"})),
    ]);
    assert_eq!(code, 0);
    assert_eq!(msgs[0]["result"]["serverInfo"]["name"], "codeproof");
    let published: Vec<&Value> = msgs
        .iter()
        .filter(|m| m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == uri)
        .collect();
    assert_eq!(published.len(), 2, "{msgs:?}");
    let d = &published[0]["params"]["diagnostics"][0];
    assert_eq!(d["severity"], 1);
    assert_eq!(d["source"], "codeproof");
    assert_eq!(d["range"]["start"]["line"], 0, "LSP lines start at 0");
    assert_eq!(
        published[1]["params"]["diagnostics"],
        json!([]),
        "a fixed file is cleared"
    );
    assert!(
        msgs.iter()
            .any(|m| m["id"] == 2 && m["error"]["code"] == -32601)
    );
    assert!(msgs.iter().any(|m| m["id"] == 3 && m["result"].is_null()));

    // Exit without shutdown is an error exit.
    let (code, _) = lsp_session(vec![(None, json!({"jsonrpc": "2.0", "method": "exit"}))]);
    assert_eq!(code, 1);
    // Oversized and malformed frames are errors, not crashes.
    let mut big = std::io::BufReader::new(&b"Content-Length: 99999999999\r\n\r\n"[..]);
    assert!(codeproof::lsp::read_message(&mut big).is_err());
    let mut nolen = std::io::BufReader::new(&b"X: 1\r\n\r\n{}"[..]);
    assert!(codeproof::lsp::read_message(&mut nolen).is_err());
}

// @req(CP-60)
#[test]
fn gate_applies_signed_layers_refuses_revoked_keys_and_logs_its_decision() {
    let dir = tempfile::tempdir().unwrap();
    let Some((key, pubkey)) = ed25519(dir.path(), "org") else {
        return;
    };
    let org = dir.path().join("org.toml");
    std::fs::write(
        &org,
        "[policy]\nname = \"org\"\n\n[[rules]]\nid = \"tests\"\nchecks = \"c*\"\nmin_checks = 3\n",
    )
    .unwrap();
    let (code, _, err) = run(&[
        "attest",
        "sign",
        org.to_str().unwrap(),
        "--purpose",
        policy_layers::PURPOSE,
        "--key",
        key.to_str().unwrap(),
        "--signer",
        "platform-team",
    ]);
    assert_eq!(code, Some(0), "{err}");
    let repo_policy = dir.path().join("repo.toml");
    std::fs::write(
        &repo_policy,
        "[policy]\nname = \"repo\"\nrequire_all_checks_pass = true\n",
    )
    .unwrap();
    let reports = dir.path().join("r");
    report(
        &reports,
        "r.json",
        "2026-12-01T00:00:00Z",
        &[CheckVerdict::Pass, CheckVerdict::Pass],
    );
    let log = dir.path().join("audit.jsonl");
    let out = dir.path().join("decision.json");
    let gate = |extra: &[&str]| {
        let mut a = vec![
            "--color",
            "never",
            "gate",
            "--policy",
            repo_policy.to_str().unwrap(),
            "--report",
            reports.join("r.json").to_str().unwrap().to_owned().leak(),
            "--repo",
            dir.path().to_str().unwrap(),
            "--base-policy",
            org.to_str().unwrap(),
            "--layer-key",
            pubkey.to_str().unwrap(),
            "--decision-out",
            out.to_str().unwrap(),
            "--log",
            log.to_str().unwrap(),
        ];
        a.extend_from_slice(extra);
        run(&a)
    };
    // The org rule wants three checks; the repo policy alone would pass.
    let (code, o, e) = gate(&[]);
    assert_ne!(code, Some(0), "the org layer applies: {o}{e}");
    let d: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let layers = &d["policy"]["layers"];
    assert_eq!(layers[0]["name"], "org", "{d}");
    assert_eq!(layers[0]["key_id"], keys::key_id(&pubkey).unwrap().as_str());
    let entries = translog::read(&log).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, "decision");
    assert_eq!(
        serde_json::from_str::<Value>(&entries[0].record).unwrap(),
        d
    );

    // A revoked layer key is refused outright.
    let revoked = dir.path().join("revoked.txt");
    std::fs::write(&revoked, format!("{}\n", keys::key_id(&pubkey).unwrap())).unwrap();
    let (code, o, e) = gate(&["--revoked", revoked.to_str().unwrap()]);
    assert_eq!(code, Some(2), "{o}{e}");
    assert!(e.contains("revoked"), "{e}");
    assert_eq!(
        translog::read(&log).unwrap().len(),
        1,
        "a refused gate logs nothing"
    );

    // check-decision honours every key the record relies on, not only its
    // own signature (debug pass).
    let (code, o, e) = run(&[
        "check-decision",
        out.to_str().unwrap(),
        "--revoked",
        revoked.to_str().unwrap(),
    ]);
    let revoked_code = code;
    assert!(o.contains("policy layer org"), "{o}{e}");
    let empty = dir.path().join("none.txt");
    std::fs::write(&empty, "# nothing revoked\n").unwrap();
    let (code, o, e) = run(&[
        "check-decision",
        out.to_str().unwrap(),
        "--revoked",
        empty.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(3), "an intact ESCALATE decision: {o}{e}");
    assert_eq!(
        revoked_code,
        Some(2),
        "a revoked key makes the record invalid"
    );

    // `audit append` logs a decision only if it matches its digest.
    let raw = std::fs::read_to_string(&out).unwrap();
    let l = log.to_str().unwrap();
    let (code, o, e) = run(&[
        "audit",
        "append",
        l,
        "--kind",
        "decision",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{o}{e}");
    let forged = dir.path().join("forged.json");
    let mut v: Value = serde_json::from_str(&raw).unwrap();
    v["outcome"] = json!("accept");
    std::fs::write(&forged, v.to_string()).unwrap();
    let (code, _, e) = run(&[
        "audit",
        "append",
        l,
        "--kind",
        "decision",
        forged.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{e}");
    assert!(e.contains("decision digest"), "{e}");
    assert_eq!(translog::read(&log).unwrap().len(), 2);
}

mod debug_pass {
    use super::*;

    // @req(CP-60)
    #[test]
    fn a_layer_cannot_raise_a_family_alpha_left_at_its_default() {
        let org = Policy::parse(ORG.replace("family_alpha = 0.05\n", "").as_str()).unwrap();
        assert_eq!(org.policy.family_alpha, None);
        let repo = Policy::parse(
            "[policy]\nname = \"repo\"\nmultiplicity = \"holm\"\nfamily_alpha = 0.9\nrequire_all_checks_pass = true\n",
        )
        .unwrap();
        let m = policy_layers::merge(&org, &repo).unwrap();
        assert_eq!(m.policy.family_alpha, Some(0.05), "the default binds");
        let strict = Policy::parse(ORG.replace("0.05", "0.01").as_str()).unwrap();
        let m = policy_layers::merge(&strict, &repo).unwrap();
        assert_eq!(m.policy.family_alpha, Some(0.01));
        let lower = Policy::parse(
            "[policy]\nname = \"repo\"\nmultiplicity = \"holm\"\nfamily_alpha = 0.001\nrequire_all_checks_pass = true\n",
        )
        .unwrap();
        assert_eq!(
            policy_layers::merge(&org, &lower)
                .unwrap()
                .policy
                .family_alpha,
            Some(0.001)
        );
    }

    // @req(CP-60)
    #[test]
    fn silent_rejected_connections_do_not_stall_the_accept_loop() {
        // Below the server's limit of 64 rejections answered at once, so
        // every one is answered off the accept thread with an orderly close.
        const FLOOD: usize = 60;
        let cfg = HttpConfig {
            limits: Limits {
                per_ip: 1,
                ..Limits::default()
            },
            ..HttpConfig::default()
        };
        let (addr, h) = start(cfg, FLOOD + 2);
        let idle = TcpStream::connect(&addr).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        // Connections that are turned away and never send a byte.
        let flood: Vec<TcpStream> = (0..FLOOD)
            .map(|_| TcpStream::connect(&addr).unwrap())
            .collect();
        let t = Instant::now();
        let (st, _, body) = get(&addr, "/healthz", None);
        assert_eq!(st, 503, "{body}");
        // Before the fix each silent connection held the accept thread for
        // up to 50 ms: 60 of them delayed this answer by about 3 s.
        assert!(
            t.elapsed() < Duration::from_millis(2000),
            "{:?}",
            t.elapsed()
        );
        drop(flood);
        drop(idle);
        h.join().unwrap();
    }

    // @req(CP-60)
    #[test]
    fn a_zero_queue_is_refused_at_startup() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = HttpConfig {
            limits: Limits {
                queue: 0,
                ..Limits::default()
            },
            ..HttpConfig::default()
        };
        // Run it on a thread: without the check the server would start and
        // wait for a request, so a hang must count as a failure.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(api_http::serve(listener, &cfg, Some(1)).map_err(|e| format!("{e:#}")));
        });
        let res = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("serve started with a zero queue instead of refusing it");
        let err = res.unwrap_err();
        assert!(err.contains("queue"), "{err}");
    }

    fn scan_open(dir: &Path) -> Value {
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
               "params": {"textDocument": {"uri": codeproof::lsp::path_to_uri(&dir.join("test_x.py")),
                          "languageId": "python", "version": 1, "text": ""}}})
    }

    // @req(CP-60)
    #[test]
    fn opening_a_second_folder_does_not_clear_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for d in ["a", "b"] {
            std::fs::create_dir(root.join(d)).unwrap();
            std::fs::write(root.join(d).join("test_x.py"), "def test_x():\n    pass\n").unwrap();
        }
        let (_, msgs) = lsp_session(vec![
            (
                None,
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            ),
            (None, scan_open(&root.join("a"))),
            (None, scan_open(&root.join("b"))),
        ]);
        let published: Vec<(String, usize)> = msgs
            .iter()
            .filter(|m| m["method"] == "textDocument/publishDiagnostics")
            .map(|m| {
                (
                    m["params"]["uri"].as_str().unwrap().to_string(),
                    m["params"]["diagnostics"].as_array().unwrap().len(),
                )
            })
            .collect();
        assert_eq!(published.len(), 2, "{published:?}");
        assert!(
            published.iter().all(|(_, n)| *n > 0),
            "nothing was cleared: {published:?}"
        );
    }

    // Unix only: reaching the project through a symbolic link needs the
    // create-symlink privilege on Windows. The path logic it relies on is
    // covered on every platform by `paths::tests`.
    // @req(CP-60)
    #[cfg(unix)]
    #[test]
    fn diagnostics_use_the_root_the_editor_named() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("test_x.py"), "def test_x():\n    pass\n").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let files = codeproof::lsp::diagnostics(&link).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, link.join("test_x.py"));
    }
}

// ---------------------------------------------------------------------------
// The HTTP server under load.

fn start(cfg: HttpConfig, n: usize) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let h = std::thread::spawn(move || api_http::serve(listener, &cfg, Some(n)).unwrap());
    (addr, h)
}

fn send(addr: &str, raw: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    s.write_all(raw.as_bytes()).unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    let status = buf
        .split_whitespace()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .unwrap_or(0);
    let (head, body) = buf.split_once("\r\n\r\n").unwrap_or((&buf, ""));
    (status, head.to_string(), body.to_string())
}

fn get(addr: &str, path: &str, token: Option<&str>) -> (u16, String, String) {
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    send(
        addr,
        &format!("GET {path} HTTP/1.1\r\nHost: x\r\n{auth}\r\n"),
    )
}

fn tenant(name: &str, token: &str, rate: u32, in_flight: usize) -> Tenant {
    Tenant {
        name: name.into(),
        token: token.into(),
        rate_per_minute: rate,
        max_in_flight: in_flight,
        weight: 1,
    }
}

const TA: &str = "tenant-a-0123456789abcdef";
const TB: &str = "tenant-b-0123456789abcdef";

// @req(CP-60)
#[test]
fn tenants_are_authenticated_rate_limited_and_metered() {
    let cfg = HttpConfig {
        tenants: vec![tenant("a", TA, 3, 2), tenant("b", TB, 100, 2)],
        ..HttpConfig::default()
    };
    let (addr, h) = start(cfg, 10);
    // Probes need no token.
    let (st, _, body) = get(&addr, "/healthz", None);
    assert_eq!(st, 200, "{body}");
    let (st, _, body) = get(&addr, "/readyz", None);
    assert_eq!(st, 200, "{body}");
    assert!(body.contains("\"ready\""), "{body}");
    // Everything else does.
    assert_eq!(get(&addr, "/v1/version", None).0, 401);
    assert_eq!(
        get(&addr, "/metrics", Some("tenant-c-0123456789abcdef")).0,
        401
    );
    // Tenant a may make three requests a minute.
    for _ in 0..3 {
        assert_eq!(get(&addr, "/v1/version", Some(TA)).0, 200);
    }
    let (st, head, body) = get(&addr, "/v1/version", Some(TA));
    assert_eq!(st, 429, "{body}");
    assert!(body.contains("rate_limited"), "{body}");
    let wait: u64 = head
        .lines()
        .find_map(|l| l.strip_prefix("Retry-After: "))
        .expect("429 says when to retry")
        .parse()
        .unwrap();
    assert!((1..=20).contains(&wait), "{wait}");
    // Tenant b is not affected by a's limit.
    assert_eq!(get(&addr, "/v1/version", Some(TB)).0, 200);
    let (st, head, m) = get(&addr, "/metrics", Some(TB));
    assert_eq!(st, 200);
    assert!(head.contains("text/plain"), "{head}");
    assert!(
        m.contains(
            "codeproof_api_requests_total{route=\"/v1/version\",status=\"200\",tenant=\"a\"} 3"
        ),
        "{m}"
    );
    assert!(
        m.contains(
            "codeproof_api_requests_total{route=\"/v1/version\",status=\"429\",tenant=\"a\"} 1"
        ),
        "{m}"
    );
    assert!(
        m.contains("codeproof_api_tenant_in_flight{tenant=\"b\"} 0"),
        "{m}"
    );
    assert!(m.contains("# TYPE codeproof_api_queue_depth gauge"), "{m}");
    h.join().unwrap();
}

// @req(CP-60)
#[test]
fn the_tenants_file_keeps_tokens_in_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("tenants.toml");
    // SAFETY: the variable names are unique to this test.
    unsafe {
        std::env::set_var("CP_V320_TOKEN_PAY", "pay-0123456789abcdef");
        std::env::set_var("CP_V320_TOKEN_SHORT", "short");
    }
    std::fs::write(
        &f,
        "[[tenant]]\nname = \"payments\"\ntoken_env = \"CP_V320_TOKEN_PAY\"\nrate_per_minute = 30\n",
    )
    .unwrap();
    let t = api_http::load_tenants(&f).unwrap();
    assert_eq!(t, vec![tenant("payments", "pay-0123456789abcdef", 30, 4)]);
    for bad in [
        "[[tenant]]\nname = \"x\"\ntoken_env = \"CP_V320_TOKEN_SHORT\"\n",
        "[[tenant]]\nname = \"x\"\ntoken_env = \"CP_V320_TOKEN_UNSET\"\n",
        "[[tenant]]\nname = \"x y\"\ntoken_env = \"CP_V320_TOKEN_PAY\"\n",
        "[[tenant]]\nname = \"x\"\ntoken_env = \"CP_V320_TOKEN_PAY\"\nrate_per_minute = 0\n",
        "[[tenant]]\nname = \"x\"\ntoken_env = \"CP_V320_TOKEN_PAY\"\n[[tenant]]\nname = \"y\"\ntoken_env = \"CP_V320_TOKEN_PAY\"\n",
        "[[tenant]]\nname = \"x\"\ntoken_env = \"CP_V320_TOKEN_PAY\"\ntoken = \"inline\"\n",
        "",
    ] {
        std::fs::write(&f, bad).unwrap();
        assert!(api_http::load_tenants(&f).is_err(), "accepted: {bad}");
    }
    // A remote listener with tenants needs no single token.
    let remote: std::net::SocketAddr = "10.0.0.1:8787".parse().unwrap();
    let cfg = HttpConfig {
        tenants: t,
        allow_remote: true,
        root: Some(dir.path().to_path_buf()),
        ..HttpConfig::default()
    };
    assert!(api_http::check_bind(&remote, &cfg).is_ok());
}

// @req(CP-60)
#[test]
fn two_hundred_concurrent_clients_are_all_answered() {
    let cfg = HttpConfig {
        limits: Limits {
            max_connections: 256,
            per_ip: 256,
            ..Limits::default()
        },
        ..HttpConfig::default()
    };
    const CLIENTS: usize = 200;
    let (addr, h) = start(cfg, CLIENTS);
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(CLIENTS));
    let clients: Vec<_> = (0..CLIENTS)
        .map(|_| {
            let addr = addr.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let t = Instant::now();
                let (st, _, _) = send(
                    &addr,
                    &format!("GET /v1/version HTTP/1.1\r\nHost: {addr}\r\n\r\n"),
                );
                (st, t.elapsed())
            })
        })
        .collect();
    let mut times: Vec<Duration> = clients
        .into_iter()
        .map(|c| {
            let (st, t) = c.join().unwrap();
            assert_eq!(st, 200);
            t
        })
        .collect();
    times.sort();
    let p99 = times[CLIENTS * 99 / 100 - 1];
    // Generous for shared CI runners; the point is that nobody waits on a
    // queue or is turned away.
    assert!(p99 < Duration::from_secs(5), "p99 {p99:?}");
    h.join().unwrap();
}

// @req(CP-60)
#[test]
fn a_slow_client_and_a_connection_flood_from_one_address_do_not_block_others() {
    let cfg = HttpConfig {
        limits: Limits {
            per_ip: 2,
            ..Limits::default()
        },
        ..HttpConfig::default()
    };
    let (addr, h) = start(cfg, 4);
    // Two connections that trickle a request and never finish it.
    let mut slow1 = TcpStream::connect(&addr).unwrap();
    slow1.write_all(b"GET /v1/version HTTP/1.1\r\nHo").unwrap();
    let mut slow2 = TcpStream::connect(&addr).unwrap();
    slow2.write_all(b"GET /v1/ver").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    // A third from the same address is turned away at once...
    let t = Instant::now();
    let (st, head, body) = get(&addr, "/healthz", None);
    assert_eq!(st, 503, "{body}");
    assert!(body.contains("this address"), "{body}");
    assert!(head.contains("Retry-After: 1"), "{head}");
    assert!(t.elapsed() < Duration::from_secs(5));
    // ...and is served once one of them goes away.
    drop(slow1);
    std::thread::sleep(Duration::from_millis(300));
    let (st, _, body) = get(&addr, "/healthz", None);
    assert_eq!(st, 200, "{body}");
    drop(slow2);
    h.join().unwrap();
}

// @req(CP-60)
#[test]
fn analysis_requests_run_on_the_worker_pool() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("test_a.py"), "def test_a():\n    pass\n").unwrap();
    let cfg = HttpConfig {
        tenants: vec![tenant("a", TA, 100, 1)],
        limits: Limits {
            workers: 2,
            queue: 4,
            ..Limits::default()
        },
        ..HttpConfig::default()
    };
    let (addr, h) = start(cfg, 2);
    let body = json!({"id": 7, "method": "scan", "params": {"path": dir.path()}}).to_string();
    let (st, _, out) = send(
        &addr,
        &format!(
            "POST /v1 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TA}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(st, 200, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["id"], 7);
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["result"]["files_scanned"].as_u64().unwrap() >= 1, "{v}");
    let (_, _, m) = get(&addr, "/metrics", Some(TA));
    assert!(
        m.contains("codeproof_api_request_seconds_count{tenant=\"a\"} 1"),
        "{m}"
    );
    assert!(m.contains("codeproof_api_workers 2"), "{m}");
    assert!(
        m.contains("codeproof_api_tenant_in_flight{tenant=\"a\"} 0"),
        "{m}"
    );
    h.join().unwrap();
}

// ---------------------------------------------------------------------------
// The test-command budget is configurable.

fn timeout_project(extra: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("codeproof.toml"),
        format!("[project]\nname = \"t\"\ntest_command = \"sleep 30\"\n{extra}"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("test_x.py"),
        "def test_x():\n    assert 1 + 1 == 2\n",
    )
    .unwrap();
    dir
}

// @req(CP-60)
#[test]
fn an_out_of_range_test_timeout_is_refused() {
    for bad in ["0", "86401"] {
        let dir = timeout_project(&format!("test_timeout_secs = {bad}\n"));
        let (code, o, e) = run(&["--color", "never", "verify", dir.path().to_str().unwrap()]);
        assert_eq!(code, Some(2), "{o}{e}");
        assert!(e.contains("test_timeout_secs"), "{o}{e}");
    }
}

// @req(CP-60)
#[test]
fn the_configured_test_timeout_bounds_the_test_command() {
    let dir = timeout_project("test_timeout_secs = 1\n");
    let t = Instant::now();
    let (code, o, e) = run(&["--color", "never", "verify", dir.path().to_str().unwrap()]);
    // The default budget is 180 s: finishing well inside 30 s shows the
    // configured one was used, and the run is not a pass.
    assert!(t.elapsed() < Duration::from_secs(25), "{:?}", t.elapsed());
    assert_ne!(code, Some(0), "{o}{e}");
    assert!(o.contains("timed out"), "{o}{e}");
}
