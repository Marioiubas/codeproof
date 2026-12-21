//! v0.39 evidence-kind check across every output format (1.0 criterion 6).
//!
//! A deterministic generator (no new dependency: an exhaustive enumeration
//! of evidence kind × verdict × estimate shape × claim attribute, mixed into
//! reports by a seeded xorshift) makes acceptance reports with checks of
//! every [`EvidenceKind`], including forged ones. Each report goes in the
//! way every consumer reads one (a JSON file through
//! `evidence::report_from_str`) and comes out through every output the
//! product has for it:
//!
//! - JSON: the ingested report's `to_json`;
//! - the library API (`codeproof::api::handle`, methods `evidence` and
//!   `gate`) and the HTTP API (`api_http::serve`, `POST /v1`);
//! - every Intelligence OS envelope version (v1alpha1, v1beta1, v1) of the
//!   report and of the gate decision;
//! - text: the gate decision's terminal rendering;
//! - Markdown: the fleet table over the report.
//!
//! Software verification reports (which carry no evidence kind; every
//! check made from one is observed or static) are rendered as text,
//! Markdown, HTML, SARIF and JSON in a second test.
//!
//! The properties:
//! 1. a word that claims proof (`proven`, `proved`, `provably`, and `proof`
//!    outside the name of the integrity digest) appears only on `formal`
//!    checks, and a claim field (the `claim` attribute, the envelope's
//!    `claim`) says `proven` only on a passing formal check;
//! 2. every statistical PASS or INFO carries n, an interval, a method and
//!    a dataset digest (otherwise it is INCONCLUSIVE), and no output drops
//!    them;
//! 3. a forged claim (a non-formal check, or a formal check that did not
//!    pass, claiming `proven`) is downgraded on read and refused in an
//!    envelope.

#[path = "support/demo_report.rs"]
mod demo_report;

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject, SubjectKind,
    report_from_str,
};
use codeproof::accept::gate::{self, Decision};
use codeproof::accept::intelos::{self, DetailVersion, Envelope, ExportOptions};
use codeproof::api::{self, ApiConfig, ApiRequest};
use codeproof::api_http::{self, HttpConfig};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

// ---------------------------------------------------------------------------
// The claim checker.

/// The words of `s` that claim proof. Matching is per word (split on every
/// non-alphanumeric character, compared case-insensitively), so `unproven`,
/// `provenance` and `improved` are not claims.
///
/// One allowed exception: `proof` followed by `hash` or `sha` names the
/// verification report's integrity digest (`proof_hash` in JSON, "Proof
/// SHA-256" in HTML). It is a content digest of the report, not a claim
/// that anything was proven.
fn claim_words(s: &str) -> Vec<String> {
    let words: Vec<String> = s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let claim = match w.as_str() {
            "proven" | "proved" | "provably" => true,
            "proof" => !matches!(
                words.get(i + 1).map(String::as_str),
                Some("hash" | "sha" | "sha256")
            ),
            _ => false,
        };
        if claim {
            out.push(w.clone());
        }
    }
    out
}

/// What a check may say about proof.
#[derive(Clone, Copy)]
struct Perm {
    /// A `formal` check: its own text may talk about proof, whatever its
    /// verdict. A formal tool explains a failed or doubtful attempt in
    /// those words ("Dafny proved something from contradictory
    /// assumptions", "the proof rests on unproven assumptions": both on
    /// INCONCLUSIVE checks from `import formal`); its verdict and its claim
    /// field say that nothing was established.
    formal: bool,
    /// A passing `formal` check: the only one whose claim field (the
    /// `claim` attribute, the envelope's `claim`) may say `proven`.
    formal_pass: bool,
}

/// Checks of the ingested report, by every id an output may give them.
struct Known {
    perms: BTreeMap<String, Perm>,
}

impl Known {
    fn of(r: &AcceptanceReport) -> Self {
        let mut perms = BTreeMap::new();
        for c in &r.checks {
            let p = Perm {
                formal: c.kind == EvidenceKind::Formal,
                formal_pass: c.kind == EvidenceKind::Formal && c.verdict == CheckVerdict::Pass,
            };
            perms.insert(c.id.clone(), p);
            // The agent_contract envelope names contracts without the prefix.
            if let Some(short) = c.id.strip_prefix("agent.contract.") {
                perms.insert(short.to_string(), p);
            }
        }
        Known { perms }
    }

    fn none() -> Self {
        Known {
            perms: BTreeMap::new(),
        }
    }

    /// Whether text outside any check object may claim proof because it
    /// names a check that may (a gate reason quoting a check's reason).
    fn named_in(&self, s: &str, claim_field: bool) -> bool {
        self.perms
            .iter()
            .any(|(id, p)| (if claim_field { p.formal_pass } else { p.formal }) && names(s, id))
    }
}

/// Whether `s` names `id` as a whole identifier (`gen.1.formal` is not
/// named by `gen.11.formal`).
fn names(s: &str, id: &str) -> bool {
    let idc = |c: char| c.is_alphanumeric() || "._-".contains(c);
    s.match_indices(id).any(|(i, _)| {
        !s[..i].chars().next_back().is_some_and(idc)
            && !s[i + id.len()..].chars().next().is_some_and(idc)
    })
}

/// Every place in a JSON output where a word claims proof outside a check
/// that may claim it. A string belongs to the innermost enclosing object
/// whose `id` names a check. A string under a `claim` key needs a passing
/// formal check; any other string a formal check. A string outside every
/// check object may claim proof only if it names such a check.
fn json_violations(v: &Value, known: &Known) -> Vec<String> {
    fn allowed(s: &str, owner: Option<Perm>, claim_field: bool, known: &Known) -> bool {
        match owner {
            Some(p) => {
                if claim_field {
                    p.formal_pass
                } else {
                    p.formal
                }
            }
            None => known.named_in(s, claim_field),
        }
    }
    fn walk(
        v: &Value,
        path: &str,
        key: &str,
        owner: Option<Perm>,
        known: &Known,
        out: &mut Vec<String>,
    ) {
        match v {
            Value::String(s) => {
                let w = claim_words(s);
                if !w.is_empty() && !allowed(s, owner, key == "claim", known) {
                    out.push(format!("{path}: {s:?} claims {w:?}"));
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    walk(x, &format!("{path}/{i}"), key, owner, known, out);
                }
            }
            Value::Object(m) => {
                let owner = m
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| known.perms.get(id).copied())
                    .or(owner);
                for (k, x) in m {
                    let w = claim_words(k);
                    if !w.is_empty() && !allowed(k, owner, true, known) {
                        out.push(format!("{path}: key {k:?} claims {w:?}"));
                    }
                    walk(x, &format!("{path}/{k}"), k, owner, known, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(v, "", "", None, known, &mut out);
    out
}

/// Every line of a text output that claims proof without naming a formal
/// check (text outputs carry no claim field).
fn text_violations(text: &str, known: &Known) -> Vec<String> {
    let text = strip_ansi(text);
    text.lines()
        .filter(|l| !claim_words(l).is_empty() && !known.named_in(l, false))
        .map(|l| format!("line {l:?} claims {:?}", claim_words(l)))
        .collect()
}

/// Drops ANSI escape sequences, which would otherwise glue a colour code
/// onto the next word (`\x1b[1mproven` → `1mproven`) and hide it.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            if it.peek() == Some(&'[') {
                it.next();
                for d in it.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------
// The generator.

const KINDS: [EvidenceKind; 5] = [
    EvidenceKind::Static,
    EvidenceKind::Observed,
    EvidenceKind::Statistical,
    EvidenceKind::Judgment,
    EvidenceKind::Formal,
];
const VERDICTS: [CheckVerdict; 4] = [
    CheckVerdict::Pass,
    CheckVerdict::Fail,
    CheckVerdict::Inconclusive,
    CheckVerdict::Info,
];
const DIGEST: &str = "sha256:5f2b8c0d9e1a4b3c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c";

/// Estimate shapes: none, complete, and one defect each.
const ESTIMATES: usize = 7;
fn estimate(shape: usize) -> Option<Estimate> {
    let full = Estimate {
        metric: "accuracy".into(),
        value: 0.91,
        lower: 0.88,
        upper: 0.94,
        confidence: 0.95,
        n: 400,
        trials: 1,
        method: "wilson".into(),
        dataset_digest: Some(DIGEST.into()),
    };
    match shape {
        0 => None,
        1 => Some(full),
        2 => Some(Estimate {
            dataset_digest: None,
            ..full
        }),
        3 => Some(Estimate { n: 0, ..full }),
        4 => Some(Estimate {
            method: String::new(),
            ..full
        }),
        5 => Some(Estimate {
            lower: 0.91,
            upper: 0.91,
            ..full
        }),
        6 => Some(Estimate {
            dataset_digest: Some("md5:abc".into()),
            ..full
        }),
        _ => unreachable!(),
    }
}

/// `claim` attribute variants: none, the formal importer's, forged ones in
/// two cases, an honest non-proof claim, and the allowed word `unproven`.
const CLAIMS: [Option<&str>; 6] = [
    None,
    Some("proven within scope"),
    Some("proven"),
    Some("PROVEN"),
    Some("estimated"),
    Some("unproven"),
];

struct XorShift(u64);
impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Check number `i` of the enumeration.
fn generated_check(i: usize) -> Check {
    let kind = KINDS[i % 5];
    let verdict = VERDICTS[(i / 5) % 4];
    let shape = (i / 20) % ESTIMATES;
    let claim = CLAIMS[(i / (20 * ESTIMATES)) % CLAIMS.len()];
    let mut c = Check::new(
        format!("gen.{i}.{}", kind.label()),
        format!("generated check {i}"),
        kind,
    )
    .verdict(verdict)
    .measure("score", 0.91);
    c.estimate = estimate(shape);
    if let Some(cl) = claim {
        c = c.attr("claim", cl);
    }
    // Words that look like the claim but are not it.
    match i % 3 {
        0 => c = c.attr("note", "provenance recorded"),
        1 => c = c.reason("the obligations stay unproven here"),
        _ => {}
    }
    // A producer may explain a formal pass in its own words.
    if kind == EvidenceKind::Formal && verdict == CheckVerdict::Pass {
        c = c.reason("proven for all inputs within the stated model");
    }
    c
}

const SUBJECTS: [SubjectKind; 5] = [
    SubjectKind::Software,
    SubjectKind::Model,
    SubjectKind::Agent,
    SubjectKind::Dataset,
    SubjectKind::Infrastructure,
];

/// The generated reports: every enumerated check once, mixed into reports
/// of 7, plus reports shaped for the `model_evaluation` and
/// `agent_contract` envelopes with every kind × verdict.
fn generated_reports() -> Vec<AcceptanceReport> {
    let total = 5 * 4 * ESTIMATES * CLAIMS.len();
    let mut order: Vec<usize> = (0..total).collect();
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    for i in (1..order.len()).rev() {
        order.swap(i, (rng.next() % (i as u64 + 1)) as usize);
    }
    let mut reports = Vec::new();
    for (n, chunk) in order.chunks(7).enumerate() {
        let checks = chunk.iter().map(|&i| generated_check(i)).collect();
        reports.push(report(SUBJECTS[n % 5], checks));
    }
    for kind in KINDS {
        for verdict in VERDICTS {
            for shape in [1, 2] {
                // A model evaluation: one wilson-scored `model.*` check.
                let mut m = Check::new("model.accuracy", "accuracy on the task", kind)
                    .verdict(verdict)
                    .measure("n", 400.0)
                    .measure("successes", 364.0)
                    .measure("threshold_min_score", 0.8)
                    .measure("threshold_min_samples", 100.0)
                    .attr("task", "qa");
                m.estimate = estimate(shape);
                if kind == EvidenceKind::Formal && verdict == CheckVerdict::Pass {
                    m = m.attr("claim", "proven within scope");
                } else if shape == 2 {
                    m = m.attr("claim", "proven");
                }
                reports.push(report(SubjectKind::Model, vec![m]));
                // An agent's contracts.
                let mut a = Check::new("agent.contract.no_leak", "never leaks a secret", kind)
                    .verdict(verdict)
                    .measure("violations", 0.0)
                    .measure("trials", 30.0)
                    .attr("contract_kind", "forbid");
                a.estimate = estimate(shape);
                if shape == 2 {
                    a = a.attr("claim", "proven");
                }
                reports.push(report(SubjectKind::Agent, vec![a]));
            }
        }
    }
    reports
}

fn report(kind: SubjectKind, checks: Vec<Check>) -> AcceptanceReport {
    AcceptanceReport::new(
        Subject {
            kind,
            name: "subject-under-test".into(),
            version: Some("1.0.0".into()),
            digest: Some(DIGEST.into()),
        },
        checks,
    )
}

/// Writes report `n` as a file the way a producer would: sealed, unsealed,
/// or sealed and then altered (so the reader demotes it).
fn write_report(dir: &Path, n: usize, mut r: AcceptanceReport) -> PathBuf {
    if n % 3 != 1 {
        r.seal(None).unwrap();
    }
    if n % 3 == 2 {
        r.limitations.push("altered after sealing".into());
    }
    let path = dir.join(format!("report-{n:03}.json"));
    std::fs::write(&path, r.to_json().unwrap()).unwrap();
    path
}

// ---------------------------------------------------------------------------
// Property 2: statistical checks.

/// A complete estimate as it appears in an acceptance report's JSON.
fn complete_estimate_json(e: &Value) -> bool {
    e["n"].as_u64().is_some_and(|n| n > 0)
        && e["trials"].as_u64().is_some_and(|t| t > 0)
        && e["method"].as_str().is_some_and(|m| !m.is_empty())
        && matches!((e["lower"].as_f64(), e["upper"].as_f64()), (Some(l), Some(u)) if l < u)
        && e["dataset_digest"]
            .as_str()
            .is_some_and(|d| intelos::bare_sha256(d).is_some())
}

/// Every statistical check of an acceptance report's JSON that passes or
/// informs carries a complete estimate; any check that had an estimate on
/// the way in still has it, unchanged.
fn statistical_violations(report_json: &Value, ingested: &AcceptanceReport) -> Vec<String> {
    let mut out = Vec::new();
    for c in report_json["checks"].as_array().unwrap() {
        let id = c["id"].as_str().unwrap();
        if c["kind"] == "statistical"
            && (c["verdict"] == "pass" || c["verdict"] == "info")
            && !complete_estimate_json(&c["estimate"])
        {
            out.push(format!(
                "statistical {id} is {} without n, interval, method and dataset digest: {}",
                c["verdict"], c["estimate"]
            ));
        }
        let src = ingested.checks.iter().find(|x| x.id == id).unwrap();
        if let Some(e) = &src.estimate
            && c["estimate"] != serde_json::to_value(e).unwrap()
        {
            out.push(format!("{id}: the estimate was dropped or changed"));
        }
    }
    out
}

/// The same for the per-check evidence of a v1 / v1beta1 envelope.
fn envelope_statistical_violations(env: &Envelope, ingested: &AcceptanceReport) -> Vec<String> {
    let mut out = Vec::new();
    for (e, c) in env.detail["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .zip(&ingested.checks)
    {
        assert_eq!(e["id"], c.id.as_str());
        if e["kind"] == "statistical" && (e["status"] == "pass" || e["status"] == "info") {
            let x = &e["estimate"];
            let ok = x["n"].as_u64().is_some_and(|n| n > 0)
                && x["interval"].as_array().is_some_and(|i| i.len() == 2)
                && x["method"].as_str().is_some_and(|m| !m.is_empty())
                && x["dataset_sha256"].as_str().is_some_and(|d| d.len() == 64);
            if !ok {
                out.push(format!("envelope evidence {} is incomplete: {x}", c.id));
            }
        }
        if let Some(est) = &c.estimate {
            let x = &e["estimate"];
            let kept = x["n"].as_u64() == Some(est.n as u64)
                && x["method"].as_str() == Some(est.method.as_str())
                && x["interval"] == json!([est.lower, est.upper])
                && (est
                    .dataset_digest
                    .as_deref()
                    .and_then(intelos::bare_sha256)
                    .is_none()
                    || x["dataset_sha256"].as_str()
                        == est
                            .dataset_digest
                            .as_deref()
                            .and_then(intelos::bare_sha256)
                            .as_deref());
            if !kept {
                out.push(format!(
                    "envelope evidence {} dropped its estimate: {x}",
                    c.id
                ));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The outputs.

const POLICY: &str = r#"
[policy]
name = "evidence-kinds"

[[rules]]
id = "everything-passes"
checks = "*"
"#;

fn api_call(method: &str, params: Value) -> Value {
    let resp = api::handle(
        &ApiRequest {
            id: json!(1),
            method: method.into(),
            params,
        },
        &ApiConfig::default(),
    );
    let v = serde_json::to_value(&resp).unwrap();
    assert_eq!(v["ok"], true, "api {method}: {v}");
    v
}

fn http_call(addr: &str, body: &Value) -> Value {
    let body = body.to_string();
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    s.write_all(
        format!(
            "POST /v1 HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .unwrap();
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    assert!(buf.starts_with("HTTP/1.1 200"), "{buf}");
    let json = buf.split_once("\r\n\r\n").unwrap().1;
    serde_json::from_str(json).unwrap()
}

fn export_opts(detail: DetailVersion) -> ExportOptions {
    ExportOptions {
        task: Some("qa".into()),
        detail,
        ..ExportOptions::default()
    }
}

/// Every detail export writes (v1alpha1 and v1beta1 were removed from
/// export in 1.0.0-rc.1).
const DETAILS: [DetailVersion; 1] = [DetailVersion::V1];

/// Every detail spec with per-check evidence that `validate` still reads:
/// v1beta1 is v1's content under its preview name.
const READ_SPECS: [&str; 2] = [
    "intelligence.os/evidence/v1",
    "intelligence.os/evidence/v1beta1",
];

/// `env` re-labelled with `spec`, as a reader would receive it.
fn with_spec(env: &Envelope, spec: &str) -> Value {
    let mut raw = serde_json::to_value(env).unwrap();
    raw["detail"]["spec"] = json!(spec);
    raw
}

/// Every output for one report file, by name.
struct Outputs {
    json: Vec<(String, Value)>,
    text: Vec<(String, String)>,
    envelopes: Vec<(String, Envelope)>,
}

fn render_all(path: &Path, ingested: &AcceptanceReport, policy: &Path, http: &str) -> Outputs {
    let mut json_out = Vec::new();
    let mut text = Vec::new();
    let mut envelopes = Vec::new();

    json_out.push((
        "report JSON".to_string(),
        serde_json::from_str(&ingested.to_json().unwrap()).unwrap(),
    ));

    let evidence = json!({"report": path});
    let gate_params = json!({"policy": policy, "reports": [path]});
    let api_evidence = api_call("evidence", evidence.clone());
    let api_gate = api_call("gate", gate_params.clone());
    let http_evidence = http_call(
        http,
        &json!({"id": 1, "method": "evidence", "params": evidence}),
    );
    let http_gate = http_call(
        http,
        &json!({"id": 2, "method": "gate", "params": gate_params}),
    );
    assert_eq!(
        http_evidence["result"]["checks"], api_evidence["result"]["checks"],
        "HTTP and library API disagree"
    );

    let decision: Decision = serde_json::from_value(api_gate["result"].clone()).unwrap();
    text.push((
        "gate decision text".into(),
        gate::render_decision(&decision),
    ));

    // The fleet table over a directory holding just this report.
    let fleet_dir = tempfile::tempdir().unwrap();
    std::fs::copy(path, fleet_dir.path().join("r.json")).unwrap();
    let summary = codeproof::accept::fleet::summarize_repo("repo", fleet_dir.path()).unwrap();
    let fleet = codeproof::accept::fleet::FleetReport {
        schema: "fleet".into(),
        generated_at: "now".into(),
        repositories: vec![summary],
        summary: BTreeMap::new(),
    };
    text.push((
        "fleet Markdown".into(),
        codeproof::accept::fleet::render_markdown(&fleet),
    ));

    for d in DETAILS {
        let mut o = export_opts(d);
        o.integrity = Some(codeproof::accept::evidence::Integrity::Unverified);
        let env = intelos::from_acceptance_report(ingested, &o)
            .unwrap_or_else(|e| panic!("{} export of {}: {e:#}", d.spec(), path.display()));
        // What goes on the wire must read back and validate.
        let back: Envelope = serde_json::from_str(&env.to_json().unwrap()).unwrap();
        back.validate().unwrap();
        let denv = intelos::from_decision(&decision, None, &export_opts(d)).unwrap();
        // Each as every reader still accepts it.
        for spec in READ_SPECS {
            for (what, e) in [("report", &env), ("decision", &denv)] {
                let read: Envelope = serde_json::from_value(with_spec(e, spec)).unwrap();
                read.validate().unwrap();
                envelopes.push((format!("{what} envelope {spec}"), read));
            }
        }
    }

    json_out.push(("API evidence".into(), api_evidence));
    json_out.push(("API gate".into(), api_gate));
    json_out.push(("HTTP evidence".into(), http_evidence));
    json_out.push(("HTTP gate".into(), http_gate));
    Outputs {
        json: json_out,
        text,
        envelopes,
    }
}

// ---------------------------------------------------------------------------
// The tests.

// @req(CP-67)
#[test]
fn proof_claims_and_statistical_estimates_hold_across_every_output() {
    let reports = generated_reports();
    assert!(reports.len() >= 150, "{} reports", reports.len());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let policy = root.join("policy.toml");
    std::fs::write(&policy, POLICY).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let cfg = HttpConfig {
        root: Some(root.clone()),
        ..HttpConfig::default()
    };
    let requests = reports.len() * 2;
    let server = std::thread::spawn(move || api_http::serve(listener, &cfg, Some(requests)));

    let mut violations = Vec::new();
    let mut outputs_checked = 0usize;
    let mut kinds_seen = BTreeMap::<&str, usize>::new();
    let mut formal_claims_seen = 0usize;
    for (n, r) in reports.into_iter().enumerate() {
        let path = write_report(&root, n, r);
        let raw = std::fs::read_to_string(&path).unwrap();
        let (ingested, _) = report_from_str(&raw, &path, None).unwrap();
        for c in &ingested.checks {
            *kinds_seen.entry(c.kind.label()).or_default() += 1;
        }
        let known = Known::of(&ingested);
        let out = render_all(&path, &ingested, &policy, &addr);
        outputs_checked += out.json.len() + out.text.len() + out.envelopes.len();
        let at = |what: &str, v: Vec<String>| {
            v.into_iter()
                .map(|x| format!("{} / {what}: {x}", path.display()))
                .collect::<Vec<_>>()
        };

        // Property 1, structured outputs.
        for (what, v) in &out.json {
            violations.extend(at(what, json_violations(v, &known)));
        }
        // Property 1, text outputs.
        for (what, t) in &out.text {
            violations.extend(at(what, text_violations(t, &known)));
        }
        // Property 1, envelopes; and the claim field says what the kind allows.
        for (what, env) in &out.envelopes {
            let v = serde_json::to_value(env).unwrap();
            violations.extend(at(what, json_violations(&v, &known)));
            if let Some(ev) = env.detail.get("evidence").and_then(Value::as_array) {
                for e in ev {
                    let may = known.perms[e["id"].as_str().unwrap()].formal_pass;
                    if (e["claim"] == "proven") != may {
                        violations.push(format!(
                            "{} / {what}: evidence {} claims {} (may claim proof: {may})",
                            path.display(),
                            e["id"],
                            e["claim"]
                        ));
                    }
                }
                formal_claims_seen += ev.iter().filter(|e| e["claim"] == "proven").count();
            }
        }

        // Property 2: statistical checks, in the JSON, the API and the envelopes.
        violations.extend(at(
            "report JSON",
            statistical_violations(&out.json[0].1, &ingested),
        ));
        for (what, v) in &out.json {
            if what.ends_with("evidence") {
                violations.extend(at(what, statistical_violations(&v["result"], &ingested)));
            }
        }
        for (what, env) in &out.envelopes {
            if what.starts_with("report") && env.detail.get("evidence").is_some() {
                violations.extend(at(what, envelope_statistical_violations(env, &ingested)));
            }
            if what.starts_with("report") && env.kind == "verification" {
                // v1alpha1 has no per-check evidence; its checks carry the
                // estimate itself.
                for (c, x) in env.detail["checks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(&ingested.checks)
                {
                    if let Some(e) = &x.estimate
                        && c["estimate"] != serde_json::to_value(e).unwrap()
                    {
                        violations.push(format!("{what}: {} dropped its estimate", x.id));
                    }
                }
            }
            if what.starts_with("report") && env.kind == "model_evaluation" {
                let c = &ingested.checks[0];
                let e = c.estimate.as_ref().unwrap();
                let r = &env.detail["result"];
                let ok = r["n"].as_u64().is_some_and(|n| n > 0)
                    && r["ci"]["method"].as_str() == Some(e.method.as_str())
                    && r["ci"]["low"].as_f64() == Some(e.lower)
                    && r["ci"]["high"].as_f64() == Some(e.upper)
                    && (env.status != "pass"
                        || env.detail["dataset"]["sha256"]
                            .as_str()
                            .is_some_and(|d| d.len() == 64));
                if !ok {
                    violations.push(format!(
                        "{what}: model evaluation lost n, interval, method or dataset: {}",
                        env.detail
                    ));
                }
            }
        }
    }
    server.join().unwrap().unwrap();

    assert!(
        violations.is_empty(),
        "{} violation(s) over {outputs_checked} outputs:\n{}",
        violations.len(),
        violations.join("\n")
    );
    // The test is not vacuous: every kind went through, and formal proof
    // claims did reach the outputs that carry them.
    assert_eq!(kinds_seen.len(), 5, "{kinds_seen:?}");
    assert!(formal_claims_seen > 0);
    assert!(outputs_checked > 2000, "{outputs_checked}");
}

// @req(CP-67)
#[test]
fn reading_a_report_downgrades_forged_proof_claims_and_bare_statistical_passes() {
    let dir = tempfile::tempdir().unwrap();
    let mut seen = 0;
    for kind in KINDS {
        for verdict in VERDICTS {
            for shape in 0..ESTIMATES {
                for claim in CLAIMS {
                    let mut c = Check::new("c", "t", kind).verdict(verdict);
                    c.estimate = estimate(shape);
                    if let Some(cl) = claim {
                        c = c.attr("claim", cl);
                    }
                    let r = report(SubjectKind::Software, vec![c]);
                    let path = dir.path().join("r.json");
                    std::fs::write(&path, r.to_json().unwrap()).unwrap();
                    let raw = std::fs::read_to_string(&path).unwrap();
                    let (got, _) = report_from_str(&raw, &path, None).unwrap();
                    let g = &got.checks[0];
                    let forged = claim.is_some_and(|c| !claim_words(c).is_empty())
                        && !(kind == EvidenceKind::Formal && verdict == CheckVerdict::Pass);
                    let incomplete_stat = kind == EvidenceKind::Statistical
                        && matches!(verdict, CheckVerdict::Pass | CheckVerdict::Info)
                        && shape != 1;
                    let expected = if (forged && kind != EvidenceKind::Formal || incomplete_stat)
                        && matches!(verdict, CheckVerdict::Pass | CheckVerdict::Info)
                    {
                        CheckVerdict::Inconclusive
                    } else {
                        verdict
                    };
                    let ctx = format!("{kind:?} {verdict:?} shape {shape} claim {claim:?}");
                    assert_eq!(g.verdict, expected, "{ctx}");
                    if forged {
                        assert!(!g.attributes.contains_key("claim"), "{ctx}");
                        assert!(
                            g.reasons.iter().any(|r| r.contains("evidence kind")),
                            "{ctx}: {:?}",
                            g.reasons
                        );
                    } else {
                        assert_eq!(
                            g.attributes.get("claim").map(String::as_str),
                            claim,
                            "{ctx}"
                        );
                    }
                    seen += 1;
                }
            }
        }
    }
    assert_eq!(seen, 5 * 4 * ESTIMATES * CLAIMS.len());
}

// @req(CP-67)
#[test]
fn a_formal_proof_demoted_by_a_broken_seal_no_longer_claims_proven() {
    let dir = tempfile::tempdir().unwrap();
    let c = Check::new("formal.kani.h", "harness h", EvidenceKind::Formal)
        .verdict(CheckVerdict::Pass)
        .attr("claim", "proven within scope");
    let mut r = report(SubjectKind::Software, vec![c]);
    r.seal(None).unwrap();
    let path = dir.path().join("r.json");
    std::fs::write(&path, r.to_json().unwrap()).unwrap();
    let (ok, _) = report_from_str(&std::fs::read_to_string(&path).unwrap(), &path, None).unwrap();
    assert_eq!(ok.checks[0].verdict, CheckVerdict::Pass);
    assert_eq!(ok.checks[0].attributes["claim"], "proven within scope");

    r.subject.name = "altered".into();
    std::fs::write(&path, r.to_json().unwrap()).unwrap();
    let (bad, _) = report_from_str(&std::fs::read_to_string(&path).unwrap(), &path, None).unwrap();
    let c = &bad.checks[0];
    assert_eq!(c.verdict, CheckVerdict::Inconclusive);
    assert!(!c.attributes.contains_key("claim"), "{:?}", c.attributes);
    let v: Value = serde_json::from_str(&bad.to_json().unwrap()).unwrap();
    assert!(json_violations(&v, &Known::of(&bad)).is_empty());
    let env = intelos::from_acceptance_report(&bad, &export_opts(DetailVersion::V1)).unwrap();
    assert_eq!(env.detail["evidence"][0]["claim"], "unproven");
}

// @req(CP-67)
#[test]
fn a_forged_envelope_claiming_proof_for_non_formal_evidence_is_refused() {
    let stat = || {
        let mut c = Check::new("model.accuracy", "accuracy", EvidenceKind::Statistical)
            .verdict(CheckVerdict::Pass);
        c.estimate = estimate(1);
        c
    };
    let d = DetailVersion::V1;
    for spec in READ_SPECS {
        for kind in KINDS {
            let mut c = stat();
            c.kind = kind;
            let r = report(SubjectKind::Software, vec![c]);
            let env = intelos::from_acceptance_report(&r, &export_opts(d)).unwrap();
            let mut raw = with_spec(&env, spec);
            raw["detail"]["evidence"][0]["claim"] = json!("proven");
            // It parses (the shape is right) but does not validate, and
            // cannot be written out.
            let forged: Envelope = serde_json::from_value(raw).unwrap();
            let res = forged.validate();
            if kind == EvidenceKind::Formal {
                assert!(res.is_ok(), "{spec}: {res:?}");
            } else {
                let err = res.unwrap_err().to_string();
                assert!(err.contains("only formal evidence may claim"), "{err}");
                assert!(forged.to_json().is_err());
            }
        }
        // A statistical pass without a dataset digest is refused as well.
        let mut c = stat();
        c.estimate = estimate(2);
        let r = report(SubjectKind::Software, vec![c]);
        let err = intelos::from_acceptance_report(&r, &export_opts(d))
            .unwrap_err()
            .to_string();
        assert!(err.contains("dataset digest"), "{err}");
    }
}

/// Review finding (0.39): the envelope check matched only the exact word
/// `proven` on non-formal evidence, and only a statistical PASS.
// @req(CP-67)
#[test]
fn an_envelope_check_refuses_every_proof_spelling_and_a_bare_statistical_info() {
    let d = DetailVersion::V1;
    for spec in READ_SPECS {
        // A formal check that did not pass claims nothing.
        for verdict in [CheckVerdict::Fail, CheckVerdict::Inconclusive] {
            let c = Check::new("proof.x", "x", EvidenceKind::Formal).verdict(verdict);
            let env = intelos::from_acceptance_report(
                &report(SubjectKind::Software, vec![c]),
                &export_opts(d),
            )
            .unwrap();
            for claim in ["proven", "PROVEN", "proved", "provably"] {
                let mut raw = with_spec(&env, spec);
                raw["detail"]["evidence"][0]["claim"] = json!(claim);
                let forged: Envelope = serde_json::from_value(raw).unwrap();
                let err = forged.validate().unwrap_err().to_string();
                assert!(err.contains("only when it passes"), "{spec} {claim}: {err}");
            }
        }
        // A statistical INFO needs the same estimate as a PASS.
        let mut c = Check::new("model.accuracy", "accuracy", EvidenceKind::Statistical)
            .verdict(CheckVerdict::Info);
        c.estimate = estimate(2);
        let err = intelos::from_acceptance_report(
            &report(SubjectKind::Software, vec![c]),
            &export_opts(d),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("is info") && err.contains("dataset digest"),
            "{err}"
        );
    }
}

/// Review finding (0.39): look-alike letters, invisible characters and a
/// differently cased key slipped a proof claim past the reader.
// @req(CP-67)
#[test]
fn look_alike_and_recased_proof_claims_are_removed_on_read_and_seal() {
    let variants = [
        ("claim", "pro\u{200B}ven"),
        ("claim", "\u{FF50}\u{FF52}\u{FF4F}\u{FF56}\u{FF45}\u{FF4E}"),
        ("claim", "pr\u{043E}ven"),
        ("claim", "a proof for all inputs"),
        ("Claim", "proven"),
        ("CLAIM", "Proved"),
        (" claim", "proven"),
        ("cl\u{0430}im", "proven"),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (i, (key, value)) in variants.iter().enumerate() {
        let mut c = Check::new("obs.x", "x", EvidenceKind::Observed).verdict(CheckVerdict::Pass);
        c.attributes
            .insert((*key).to_string(), (*value).to_string());
        let raw = serde_json::to_string(&report(SubjectKind::Software, vec![c])).unwrap();
        let (read, _) = report_from_str(&raw, Path::new("forged.json"), None).unwrap();
        let rc = &read.checks[0];
        assert_eq!(rc.verdict, CheckVerdict::Inconclusive, "{key:?}={value:?}");
        assert!(
            rc.attributes
                .keys()
                .all(|k| !k.trim().eq_ignore_ascii_case("claim")),
            "{key:?}: {:?}",
            rc.attributes
        );

        // `codeproof seal` holds the report to its evidence kind before it
        // seals it, so a forged claim is never sealed as if it were real.
        let path = dir.path().join(format!("r{i}.json"));
        std::fs::write(&path, &raw).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .arg("seal")
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let sealed: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let attrs = &sealed["checks"][0]["attributes"];
        assert!(
            attrs
                .as_object()
                .is_none_or(|m| m.keys().all(|k| !k.trim().eq_ignore_ascii_case("claim"))),
            "{attrs}"
        );
        assert!(
            sealed["checks"][0]["verdict"]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case("inconclusive")),
            "{sealed}"
        );
    }
    // A passing formal check keeps its claim; `unproven` and `provenance`
    // are not proof words.
    assert!(codeproof::accept::evidence::claims_proof("pro\u{200B}ven"));
    assert!(!codeproof::accept::evidence::claims_proof(
        "unproven provenance"
    ));
    let mut f = Check::new("proof.x", "x", EvidenceKind::Formal).verdict(CheckVerdict::Pass);
    f.attributes
        .insert("claim".into(), "proven within scope".into());
    let raw = serde_json::to_string(&report(SubjectKind::Software, vec![f])).unwrap();
    let (read, _) = report_from_str(&raw, Path::new("formal.json"), None).unwrap();
    assert_eq!(read.checks[0].attributes["claim"], "proven within scope");
}

// @req(CP-67)
#[test]
fn software_verification_reports_never_claim_proof_in_any_format() {
    // A verification report carries no formal evidence: its checks are
    // observed or static. Every evidence level and status, including the
    // legacy level name `proven` (read as `confirmed`), goes through the
    // terminal, Markdown, HTML, SARIF and JSON renderers.
    let raw = std::fs::read_to_string(demo_report::demo_auth_report()).unwrap();
    let base: Value = serde_json::from_str(&raw).unwrap();
    assert!(!base["requirements"].as_array().unwrap().is_empty());
    let levels = ["none", "traced", "tested", "confirmed", "proven"];
    let statuses = [
        "verified",
        "failed",
        "weak",
        "inconclusive",
        "not_tested",
        "not_applicable",
    ];
    let known = Known::none();
    let dir = tempfile::tempdir().unwrap();
    let mut rendered = 0;
    for (li, level) in levels.iter().enumerate() {
        for (si, status) in statuses.iter().enumerate() {
            let mut v = base.clone();
            for (k, r) in v["requirements"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                r["evidence_level"] = json!(levels[(li + k) % levels.len()]);
                r["status"] = json!(statuses[(si + k) % statuses.len()]);
            }
            let report: codeproof::model::VerificationReport =
                serde_json::from_value(v.clone()).unwrap();
            let outputs = [
                ("terminal", codeproof::report::render_terminal(&report)),
                ("markdown", codeproof::report::render_markdown(&report)),
                ("html", codeproof::html::render_html(&report)),
                ("sarif", codeproof::sarif::render_sarif(&report).unwrap()),
                ("json", serde_json::to_string_pretty(&report).unwrap()),
            ];
            for (what, text) in &outputs {
                let bad = text_violations(text, &known);
                assert!(bad.is_empty(), "{level}/{status} {what}: {bad:?}");
                rendered += 1;
            }
            // Read as acceptance evidence, nothing claims proof either.
            let path = dir.path().join("report.json");
            std::fs::write(&path, v.to_string()).unwrap();
            let (acc, _) = report_from_str(&v.to_string(), &path, None).unwrap();
            assert!(acc.checks.iter().all(|c| c.kind != EvidenceKind::Formal));
            let j: Value = serde_json::from_str(&acc.to_json().unwrap()).unwrap();
            assert!(json_violations(&j, &Known::of(&acc)).is_empty());
            for d in DETAILS {
                let env = intelos::from_acceptance_report(&acc, &export_opts(d)).unwrap();
                let e = serde_json::to_value(&env).unwrap();
                assert!(json_violations(&e, &Known::of(&acc)).is_empty(), "{e}");
            }
        }
    }
    assert_eq!(rendered, levels.len() * statuses.len() * 5);
}

// @req(CP-67)
#[test]
fn the_claim_checker_catches_planted_violations() {
    // Positive controls: the checker must flag what the properties forbid,
    // and must not flag the words that only look like a claim.
    for s in [
        "proven",
        "PROVEN",
        "✓ proven",
        "Proven",
        "was proved",
        "provably safe",
    ] {
        assert!(!claim_words(s).is_empty(), "{s}");
    }
    for s in [
        "unproven",
        "provenance",
        "improved",
        "proof_hash",
        "Proof SHA-256: abc",
        "codeproof",
        "approved",
    ] {
        assert!(claim_words(s).is_empty(), "{s}");
    }
    assert_eq!(claim_words("a proof that it holds"), ["proof"]);

    let mut stat = Check::new("s", "t", EvidenceKind::Statistical).verdict(CheckVerdict::Pass);
    stat.estimate = estimate(1);
    let formal = Check::new("f", "t", EvidenceKind::Formal).verdict(CheckVerdict::Pass);
    let r = report(SubjectKind::Software, vec![stat.clone(), formal]);
    let known = Known::of(&r);

    // A statistical check that says proven, in JSON and in an envelope.
    let mut v: Value = serde_json::from_str(&r.to_json().unwrap()).unwrap();
    v["checks"][0]["attributes"] = json!({"claim": "proven"});
    assert_eq!(json_violations(&v, &known).len(), 1);
    v["checks"][0]["attributes"] = json!({});
    v["checks"][1]["attributes"] = json!({"claim": "proven"});
    assert!(json_violations(&v, &known).is_empty());
    v["title"] = json!("All checks proven");
    assert_eq!(json_violations(&v, &known).len(), 1);
    // In text: a line that names no passing formal check.
    assert_eq!(text_violations("s: \x1b[1mproven\x1b[0m", &known).len(), 1);
    assert!(text_violations("f: proven", &known).is_empty());

    // A formal check that did not pass: its claim field may not say
    // proven, its own explanation may talk about proof.
    let mut failed = r.clone();
    failed.checks[1].verdict = CheckVerdict::Fail;
    let known = Known::of(&failed);
    let mut v: Value = serde_json::from_str(&failed.to_json().unwrap()).unwrap();
    v["checks"][1]["attributes"] = json!({"claim": "proven within scope"});
    assert_eq!(json_violations(&v, &known).len(), 1);
    v["checks"][1]["attributes"] = json!({});
    v["checks"][1]["reasons"] = json!(["the proof rests on unproven assumptions"]);
    assert!(json_violations(&v, &known).is_empty());
    let env = json!({"detail": {"evidence": [{"id": "f", "kind": "formal", "claim": "proven"}]}});
    assert_eq!(json_violations(&env, &known).len(), 1);

    // A statistical pass whose estimate lost its dataset digest.
    let mut v: Value = serde_json::from_str(&r.to_json().unwrap()).unwrap();
    v["checks"][0]["estimate"]
        .as_object_mut()
        .unwrap()
        .remove("dataset_digest");
    assert_eq!(statistical_violations(&v, &r).len(), 2);
    let mut v: Value = serde_json::from_str(&r.to_json().unwrap()).unwrap();
    v["checks"][0]["estimate"]["n"] = json!(0);
    assert!(!statistical_violations(&v, &r).is_empty());
}
