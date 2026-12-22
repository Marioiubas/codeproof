//! v0.34: service hardening and observability (CP-62).
//!
//! Fair per-tenant scheduling, analysis deadlines, OIDC bearer tokens,
//! OpenTelemetry spans, fleet ordering by anchored time, the Backstage
//! schema and the resilient, debounced language server.

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::{fleet, translog};
use codeproof::api_http::{self, HttpConfig, Limits, Tenant};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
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

// ---------------------------------------------------------------------------
// The HTTP server.

fn start(cfg: HttpConfig, n: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    // The server stops after `n` connections; tests that do not use them
    // all leave it running until the process ends.
    std::thread::spawn(move || api_http::serve(listener, &cfg, Some(n)).unwrap());
    addr
}

fn send(addr: &str, raw: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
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

fn post(addr: &str, token: &str, extra: &str, body: &Value) -> (u16, String, String) {
    let body = body.to_string();
    send(
        addr,
        &format!(
            "POST /v1 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
}

fn scan(addr: &str, token: &str, dir: &Path) -> (u16, String, String) {
    post(
        addr,
        token,
        "",
        &json!({"id": 1, "method": "scan", "params": {"path": dir}}),
    )
}

fn tenant(name: &str, token: &str, in_flight: usize) -> Tenant {
    Tenant {
        name: name.into(),
        token: token.into(),
        rate_per_minute: 10_000,
        max_in_flight: in_flight,
        weight: 1,
    }
}

const TA: &str = "tenant-a-0123456789abcdef";
const TB: &str = "tenant-b-0123456789abcdef";

fn small_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("test_a.py"), "def test_a():\n    pass\n").unwrap();
    dir
}

/// A project whose scan takes long enough for a queue to form.
fn large_project(files: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..files {
        let body: String = (0..20)
            .map(|j| {
                format!(
                    "def test_{i}_{j}(x={j}):\n    y = x * {i} + {j}\n    if y > 3:\n        y = y - 1\n    assert y >= 0\n\n"
                )
            })
            .collect();
        std::fs::write(dir.path().join(format!("test_m{i}.py")), body).unwrap();
    }
    dir
}

fn metric(m: &str, name: &str) -> Option<f64> {
    m.lines()
        .find_map(|l| l.strip_prefix(name)?.trim().parse().ok())
}

// @req(CP-62)
#[test]
fn an_analysis_past_its_deadline_is_inconclusive_and_the_worker_is_reclaimed() {
    // Large enough that no machine scans it within the 1 ms deadline: a
    // one-file project could finish in time on a fast, idle runner and
    // rightly get its 200.
    let dir = large_project(40);
    let cfg = HttpConfig {
        tenants: vec![tenant("a", TA, 4)],
        limits: Limits {
            workers: 1,
            queue: 4,
            ..Limits::default()
        },
        analysis_timeout: Some(Duration::from_millis(1)),
        ..HttpConfig::default()
    };
    let addr = start(cfg, 100);
    for _ in 0..2 {
        let t = Instant::now();
        let (st, head, body) = scan(&addr, TA, dir.path());
        assert_eq!(st, 504, "{head}\n{body}");
        assert!(head.starts_with("HTTP/1.1 504 Gateway Timeout"), "{head}");
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["ok"], false, "{v}");
        assert_eq!(v["verdict"], "INCONCLUSIVE", "{v}");
        assert_eq!(v["error"]["code"], "deadline_exceeded", "{v}");
        assert!(v.get("result").is_none_or(Value::is_null), "{v}");
        // The worker answered (well inside the 2 s grace the caller allows),
        // so it is free for the next request.
        assert!(
            t.elapsed() < Duration::from_millis(1500),
            "{:?}",
            t.elapsed()
        );
    }
    let (st, _, body) = get(&addr, "/readyz", None);
    assert_eq!(st, 200, "{body}");
    let (_, _, m) = get(&addr, "/metrics", Some(TA));
    assert_eq!(metric(&m, "codeproof_api_workers_busy "), Some(0.0), "{m}");
    assert!(
        m.contains("codeproof_api_requests_total{route=\"/v1\",status=\"504\",tenant=\"a\"} 2"),
        "{m}"
    );
    assert!(
        m.contains("codeproof_api_tenant_in_flight{tenant=\"a\"} 0"),
        "{m}"
    );
}

// @req(CP-62)
#[test]
fn a_deadline_stops_an_analysis_between_files() {
    use codeproof::deadline;
    let dir = large_project(400);
    let full = Instant::now();
    codeproof::verifier::scan_only(dir.path(), None).unwrap();
    let full = full.elapsed();
    // Already expired: nothing is analysed.
    let e = deadline::scope(Some(Instant::now()), || {
        codeproof::verifier::scan_only(dir.path(), None)
    })
    .unwrap_err();
    assert!(deadline::is_exceeded(&e), "{e:#}");
    assert!(format!("{e:#}").contains("INCONCLUSIVE"), "{e:#}");
    // Expiring part way: the analysis stops early instead of finishing.
    let budget = full / 10;
    let t = Instant::now();
    let r = deadline::scope(Some(Instant::now() + budget), || {
        codeproof::verifier::scan_only(dir.path(), None)
    });
    let took = t.elapsed();
    let e = r.expect_err("a scan past its deadline is not a result");
    assert!(deadline::is_exceeded(&e), "{e:#}");
    // Generous for loaded CI machines; without the checks the scan runs
    // to the end.
    assert!(
        took < full * 3 / 4,
        "stopped after {took:?} of a {full:?} scan"
    );
    // No deadline in scope afterwards.
    assert!(deadline::current().is_none());
    codeproof::verifier::scan_only(dir.path(), None).unwrap();
}

// @req(CP-62)
#[test]
fn a_flooding_tenant_does_not_starve_another() {
    let dir = large_project(150);
    let cfg = HttpConfig {
        tenants: vec![tenant("a", TA, 32), tenant("b", TB, 4)],
        limits: Limits {
            workers: 1,
            queue: 64,
            ..Limits::default()
        },
        ..HttpConfig::default()
    };
    let addr = start(cfg, 1000);
    let t0 = Instant::now();
    let flood: Vec<_> = (0..12)
        .map(|_| {
            let addr = addr.clone();
            let p = dir.path().to_path_buf();
            std::thread::spawn(move || {
                let (st, _, body) = scan(&addr, TA, &p);
                assert_eq!(st, 200, "{body}");
                t0.elapsed()
            })
        })
        .collect();
    // Wait until a's requests are queued behind the single worker.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let (_, _, m) = get(&addr, "/metrics", Some(TB));
        if metric(&m, "codeproof_api_tenant_queued{tenant=\"a\"}").unwrap_or(0.0) >= 8.0 {
            break;
        }
        assert!(Instant::now() < deadline, "the queue never formed: {m}");
        std::thread::sleep(Duration::from_millis(2));
    }
    let (st, head, body) = scan(&addr, TB, dir.path());
    let b_done = t0.elapsed();
    assert_eq!(st, 200, "{body}");
    let timing = head
        .lines()
        .find_map(|l| l.strip_prefix("Server-Timing: "))
        .expect("analysis replies carry Server-Timing");
    assert!(
        timing.starts_with("queue;dur=") && timing.contains(", total;dur="),
        "{timing}"
    );
    let a_done: Vec<Duration> = flood.into_iter().map(|h| h.join().unwrap()).collect();
    let after_b = a_done.iter().filter(|&&d| d > b_done).count();
    // b waits behind at most one of a's requests per turn; at least eight
    // of a's were queued when b arrived, so most of them finish after b.
    assert!(
        after_b >= 6,
        "b finished at {b_done:?}, after all but {after_b} of a's: {a_done:?}"
    );
    let (_, _, m) = get(&addr, "/metrics", Some(TB));
    assert!(
        m.contains("codeproof_api_queue_wait_seconds_count{tenant=\"b\"} 1"),
        "{m}"
    );
    assert!(
        m.contains("codeproof_api_tenant_queued{tenant=\"a\"} 0"),
        "{m}"
    );
}

// @req(CP-62)
#[test]
fn tenant_weights_are_validated() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("tenants.toml");
    // SAFETY: the variable name is unique to this test.
    unsafe { std::env::set_var("CP_V340_TOKEN_W", "w-0123456789abcdef") };
    std::fs::write(
        &f,
        "[[tenant]]\nname = \"w\"\ntoken_env = \"CP_V340_TOKEN_W\"\nweight = 7\n",
    )
    .unwrap();
    assert_eq!(api_http::load_tenants(&f).unwrap()[0].weight, 7);
    std::fs::write(
        &f,
        "[[tenant]]\nname = \"w\"\ntoken_env = \"CP_V340_TOKEN_W\"\n",
    )
    .unwrap();
    assert_eq!(api_http::load_tenants(&f).unwrap()[0].weight, 1, "default");
    for bad in ["weight = 0", "weight = 101", "weight = -1"] {
        std::fs::write(
            &f,
            format!("[[tenant]]\nname = \"w\"\ntoken_env = \"CP_V340_TOKEN_W\"\n{bad}\n"),
        )
        .unwrap();
        assert!(api_http::load_tenants(&f).is_err(), "accepted {bad}");
    }
    // A tenant without a static token can only sign in through OIDC.
    std::fs::write(&f, "[[tenant]]\nname = \"oidc-only\"\n").unwrap();
    let t = api_http::load_tenants(&f).unwrap();
    assert_eq!(t[0].token, "");
    let (code, o, e) = run(&[
        "api",
        "--listen",
        "127.0.0.1:0",
        "--tenants",
        f.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{o}{e}");
    assert!(e.contains("--oidc-issuer"), "{e}");
    // OIDC needs its audience and key set.
    let (code, _, e) = run(&[
        "api",
        "--listen",
        "127.0.0.1:0",
        "--tenants",
        f.to_str().unwrap(),
        "--oidc-issuer",
        "https://issuer.example",
    ]);
    assert_eq!(code, Some(2), "{e}");
    // A deadline needs a listener and a sane range.
    let (code, _, _) = run(&["api", "--analysis-timeout", "10"]);
    assert_eq!(code, Some(2));
    let (code, _, _) = run(&["api", "--listen", "127.0.0.1:0", "--analysis-timeout", "0"]);
    assert_eq!(code, Some(2));
}

// ---------------------------------------------------------------------------
// OpenTelemetry.

fn spans_in(file: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut out = Vec::new();
    for line in text.lines() {
        let v: Value = serde_json::from_str(line).expect("each line is one OTLP/JSON request");
        for rs in v["resourceSpans"].as_array().unwrap() {
            assert!(
                rs["resource"]["attributes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|a| a["key"] == "service.name"
                        && a["value"]["stringValue"] == "codeproof"),
                "{rs}"
            );
            for ss in rs["scopeSpans"].as_array().unwrap() {
                out.extend(ss["spans"].as_array().unwrap().iter().cloned());
            }
        }
    }
    out
}

fn is_hex(s: &Value, n: usize) -> bool {
    s.as_str().is_some_and(|s| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && s.bytes().any(|b| b != b'0')
    })
}

fn attr<'a>(span: &'a Value, key: &str) -> Option<&'a Value> {
    span["attributes"]
        .as_array()?
        .iter()
        .find(|a| a["key"] == key)
        .map(|a| &a["value"])
}

const POLICY: &str = "[policy]\nname = \"svc\"\n[[rules]]\nid = \"t\"\nchecks = \"c0\"\n";

fn report(dir: &Path, file: &str, at: &str, verdicts: &[CheckVerdict]) -> PathBuf {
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
    let p = dir.join(file);
    std::fs::write(&p, r.to_json().unwrap()).unwrap();
    p
}

/// Runs `codeproof gate` on one report, logging the decision.
fn gate(dir: &Path, report: &Path, log: &Path, extra: &[&str]) -> (Option<i32>, String, String) {
    let policy = dir.join("policy.toml");
    std::fs::write(&policy, POLICY).unwrap();
    let mut a = vec!["--color", "never"];
    a.extend_from_slice(extra);
    a.extend_from_slice(&[
        "gate",
        "--policy",
        policy.to_str().unwrap(),
        "--report",
        report.to_str().unwrap(),
        "--repo",
        dir.to_str().unwrap(),
        "--log",
        log.to_str().unwrap(),
    ]);
    let a: Vec<String> = a.into_iter().map(String::from).collect();
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    run(&a)
}

// @req(CP-62)
#[test]
fn the_gate_writes_spans_and_records_its_trace_id() {
    use CheckVerdict::Pass;
    let dir = tempfile::tempdir().unwrap();
    let r = report(dir.path(), "r.json", "2026-12-01T00:00:00Z", &[Pass]);
    let otel = dir.path().join("spans.jsonl");
    let log = dir.path().join("audit.jsonl");
    let out = dir.path().join("decision.json");
    let (code, o, e) = gate(
        dir.path(),
        &r,
        &log,
        &["--otel-file", otel.to_str().unwrap()],
    );
    assert_eq!(code, Some(0), "{o}{e}");
    let _ = out;
    let spans = spans_in(&otel);
    let root = spans
        .iter()
        .find(|s| s["name"] == "codeproof gate")
        .unwrap_or_else(|| panic!("no root span: {spans:?}"));
    let decide = spans
        .iter()
        .find(|s| s["name"] == "gate.decide")
        .expect("the decision has a span");
    assert!(is_hex(&root["traceId"], 32), "{root}");
    assert!(is_hex(&root["spanId"], 16), "{root}");
    assert_eq!(decide["traceId"], root["traceId"]);
    assert_eq!(decide["parentSpanId"], root["spanId"]);
    assert!(root.get("parentSpanId").is_none(), "{root}");
    assert_eq!(root["status"]["code"], 1);
    assert_eq!(
        attr(decide, "codeproof.outcome").and_then(|v| v["stringValue"].as_str()),
        Some("ACCEPT"),
        "{decide}"
    );
    let start: u128 = root["startTimeUnixNano"].as_str().unwrap().parse().unwrap();
    let end: u128 = root["endTimeUnixNano"].as_str().unwrap().parse().unwrap();
    assert!(end >= start && start > 1_700_000_000_000_000_000, "{root}");
    // The logged decision names the trace, and its digest covers it.
    let entries = translog::read(&log).unwrap();
    let d: Value = serde_json::from_str(&entries[0].record).unwrap();
    assert_eq!(d["trace_id"], root["traceId"], "{d}");
    let mut parsed: codeproof::accept::gate::Decision =
        serde_json::from_str(&entries[0].record).unwrap();
    assert_eq!(
        parsed.compute_digest().unwrap(),
        parsed.decision_digest,
        "the digest covers the trace id"
    );
    parsed.trace_id = Some("0".repeat(32));
    assert_ne!(parsed.compute_digest().unwrap(), parsed.decision_digest);

    // Without tracing, decisions carry no trace id and no file is written.
    let quiet = dir.path().join("quiet.jsonl");
    let (code, o, e) = gate(dir.path(), &r, &quiet, &[]);
    assert_eq!(code, Some(0), "{o}{e}");
    let d: Value = serde_json::from_str(&translog::read(&quiet).unwrap()[0].record).unwrap();
    assert!(d.get("trace_id").is_none(), "{d}");

    // A failing command marks its root span as an error.
    let (code, _, _) = run(&[
        "--otel-file",
        otel.to_str().unwrap(),
        "verify",
        dir.path().join("missing").to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0));
    let spans = spans_in(&otel);
    let failed = spans
        .iter()
        .find(|s| s["name"] == "codeproof verify")
        .expect("verify span");
    assert_eq!(failed["status"]["code"], 2, "{failed}");
}

// @req(CP-62)
#[test]
fn verify_phases_have_spans() {
    let dir = small_project();
    let otel = tempfile::tempdir().unwrap();
    let f = otel.path().join("spans.jsonl");
    let (_, o, e) = run(&[
        "--otel-file",
        f.to_str().unwrap(),
        "scan",
        dir.path().to_str().unwrap(),
    ]);
    let spans = spans_in(&f);
    let names: Vec<&str> = spans.iter().filter_map(|s| s["name"].as_str()).collect();
    assert!(names.contains(&"codeproof scan"), "{names:?}\n{o}{e}");
    let analyze = spans
        .iter()
        .find(|s| s["name"] == "scan.analyze")
        .unwrap_or_else(|| panic!("{names:?}"));
    assert_eq!(
        attr(analyze, "codeproof.files").and_then(|v| v["intValue"].as_str()),
        Some("1"),
        "{analyze}"
    );
    // The environment variable works as well as the flag.
    let g = otel.path().join("env.jsonl");
    let o = Command::new(bin())
        .env("CODEPROOF_OTEL_FILE", &g)
        .args(["scan", dir.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!spans_in(&g).is_empty(), "{o:?}");
}

// @req(CP-62)
#[test]
fn the_server_continues_a_callers_trace() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("spans.jsonl");
    codeproof::telemetry::configure_file(&f);
    let project = small_project();
    let cfg = HttpConfig {
        tenants: vec![tenant("a", TA, 4)],
        ..HttpConfig::default()
    };
    let addr = start(cfg, 100);
    let trace = "4bf92f3577b34da6a3ce929d0e0e4736";
    let parent = "00f067aa0ba902b7";
    let (st, _, body) = post(
        &addr,
        TA,
        &format!("traceparent: 00-{trace}-{parent}-01\r\n"),
        &json!({"id": 1, "method": "scan", "params": {"path": project.path()}}),
    );
    assert_eq!(st, 200, "{body}");
    // A malformed traceparent starts a new trace instead.
    let (st, _, _) = post(
        &addr,
        TA,
        "traceparent: 00-00000000000000000000000000000000-00f067aa0ba902b7-01\r\n",
        &json!({"id": 2, "method": "scan", "params": {"path": project.path()}}),
    );
    assert_eq!(st, 200);
    let (st, _, _) = get(&addr, "/v1/version", Some("wrong-token-0123456789"));
    assert_eq!(st, 401);
    // Spans are flushed after each request; give the last one a moment.
    let mut spans = Vec::new();
    for _ in 0..100 {
        spans = spans_in(&f);
        if spans.iter().filter(|s| s["name"] == "api.request").count() >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let request = spans
        .iter()
        .find(|s| s["name"] == "api.request" && s["traceId"] == trace)
        .unwrap_or_else(|| panic!("{spans:?}"));
    assert_eq!(request["parentSpanId"], parent);
    assert_eq!(request["kind"], 2, "a server span");
    assert_eq!(
        attr(request, "http.response.status_code").and_then(|v| v["intValue"].as_str()),
        Some("200")
    );
    assert_eq!(
        attr(request, "codeproof.tenant").and_then(|v| v["stringValue"].as_str()),
        Some("a")
    );
    let analyse = spans
        .iter()
        .find(|s| s["name"] == "api.analyse" && s["traceId"] == trace)
        .expect("the worker's span joins the trace");
    assert_eq!(analyse["parentSpanId"], request["spanId"]);
    assert!(
        spans
            .iter()
            .any(|s| s["name"] == "scan.analyze" && s["traceId"] == trace),
        "analysis phases join the trace"
    );
    let fresh = spans
        .iter()
        .filter(|s| s["name"] == "api.request" && s["traceId"] != trace)
        .find(|s| {
            attr(s, "http.response.status_code").and_then(|v| v["intValue"].as_str()) == Some("200")
        })
        .expect("the second request has its own trace");
    assert!(is_hex(&fresh["traceId"], 32));
    assert!(fresh.get("parentSpanId").is_none(), "{fresh}");
    assert!(
        spans.iter().any(|s| s["name"] == "api.request"
            && attr(s, "http.response.status_code").and_then(|v| v["intValue"].as_str())
                == Some("401")),
        "refused requests are traced too"
    );
    codeproof::telemetry::disable();
}

// @req(CP-62)
#[test]
fn traceparent_parsing_is_strict() {
    use codeproof::telemetry::parse_traceparent;
    let ok = parse_traceparent("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").unwrap();
    assert_eq!(ok.trace_id, "4bf92f3577b34da6a3ce929d0e0e4736");
    assert_eq!(ok.span_id, "00f067aa0ba902b7");
    for bad in [
        "",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
        "ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
        "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
        "00-4bf92f3577b34da6a3ce929d0e0e473-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-0g",
    ] {
        assert!(parse_traceparent(bad).is_none(), "accepted {bad:?}");
    }
}

// ---------------------------------------------------------------------------
// Fleet ordering.

fn repo_list(root: &Path) -> PathBuf {
    let list = root.join("repos.txt");
    std::fs::write(&list, "svc reports\n").unwrap();
    list
}

// @req(CP-62)
#[test]
fn a_stale_report_cannot_claim_to_be_latest_when_a_log_orders_them() {
    use CheckVerdict::{Fail, Pass};
    let root = tempfile::tempdir().unwrap();
    let reports = root.path().join("reports");
    let log = root.path().join("audit.jsonl");
    // The passing report is gated first; the failing one later. The failing
    // one claims an older time, the passing one a newer.
    let old_pass = report(&reports, "a.json", "2027-01-01T00:00:00Z", &[Pass]);
    let (code, o, e) = gate(root.path(), &old_pass, &log, &[]);
    assert_eq!(code, Some(0), "{o}{e}");
    let new_fail = report(&reports, "b.json", "2026-01-01T00:00:00Z", &[Fail]);
    let (code, o, e) = gate(root.path(), &new_fail, &log, &[]);
    assert_ne!(code, Some(0), "{o}{e}");
    let list = repo_list(root.path());

    // By self-reported time the stale pass looks newest (the old behaviour).
    let f = fleet::fleet_report(&list).unwrap();
    let s = &f.repositories[0];
    assert_eq!(s.latest_basis, "self-reported");
    assert_eq!(s.latest.as_ref().unwrap().verdict, Pass);

    // By the log the failure is the latest.
    let opts = fleet::FleetOptions {
        log: Some(log.clone()),
        evidence_key: None,
    };
    let f = fleet::fleet_report_with(&list, &opts).unwrap();
    let s = &f.repositories[0];
    assert_eq!(s.latest_basis, "log");
    let latest = s.latest.as_ref().unwrap();
    assert_eq!(latest.verdict, Fail, "{s:?}");
    assert_eq!(latest.anchor, "log");
    assert_eq!(latest.log_seq, Some(1));
    assert_eq!(s.history[0].log_seq, Some(0));
    assert_eq!(s.trend, vec![Pass, Fail]);
    assert_eq!(s.unanchored, 0);
    assert_eq!(f.summary.get("fail"), Some(&1));

    // A report nobody gated claims to be newest: it is listed, never latest.
    report(&reports, "c.json", "2099-01-01T00:00:00Z", &[Pass]);
    let f = fleet::fleet_report_with(&list, &opts).unwrap();
    let s = &f.repositories[0];
    assert_eq!(s.unanchored, 1);
    assert_eq!(s.history.len(), 3);
    assert_eq!(
        s.history[0].anchor, "self-reported",
        "unanchored sort first"
    );
    assert_eq!(s.latest.as_ref().unwrap().verdict, Fail);
    // Re-indenting a report keeps its anchor: the digest is canonical.
    let text = std::fs::read_to_string(&new_fail).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    std::fs::write(&new_fail, serde_json::to_string(&v).unwrap()).unwrap();
    let f = fleet::fleet_report_with(&list, &opts).unwrap();
    assert_eq!(f.repositories[0].latest.as_ref().unwrap().verdict, Fail);

    // Only unanchored reports: no latest at all, which is not a pass.
    let lone = root.path().join("lone");
    report(&lone, "x.json", "2099-01-01T00:00:00Z", &[Pass]);
    let lone_list = root.path().join("lone.txt");
    std::fs::write(&lone_list, "lone lone\n").unwrap();
    let f = fleet::fleet_report_with(&lone_list, &opts).unwrap();
    assert!(f.repositories[0].latest.is_none());
    assert_eq!(f.summary.get("inconclusive"), Some(&1));
    let md = fleet::render_markdown(&f);
    assert!(md.contains("NO ANCHORED REPORT"), "{md}");
    assert!(
        md.contains("Latest is decided by: transparency-log order"),
        "{md}"
    );

    // A rewritten log orders nothing.
    let mut lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    lines.swap(0, 1);
    std::fs::write(&log, lines.join("\n") + "\n").unwrap();
    assert!(fleet::fleet_report_with(&list, &opts).is_err());

    // The CLI takes the same options.
    let (code, o, e) = run(&[
        "fleet",
        "report",
        "--repos",
        list.to_str().unwrap(),
        "--log",
        log.to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0), "a broken log is an error: {o}{e}");
}

// @req(CP-62)
#[test]
fn signed_reports_are_ordered_by_their_signed_time() {
    use CheckVerdict::{Fail, Pass};
    let root = tempfile::tempdir().unwrap();
    let key = root.path().join("k.pem");
    let pubkey = root.path().join("k.pub.pem");
    assert!(
        Command::new("openssl")
            .args(["genpkey", "-algorithm", "ed25519", "-out"])
            .arg(&key)
            .status()
            .unwrap()
            .success()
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
    let reports = root.path().join("reports");
    let signed = |file: &str, at: &str, v: CheckVerdict| {
        let p = report(&reports, file, at, &[v]);
        let mut r = serde_json::from_str::<AcceptanceReport>(&std::fs::read_to_string(&p).unwrap())
            .unwrap();
        r.seal(Some(&key)).unwrap();
        std::fs::write(&p, r.to_json().unwrap()).unwrap();
    };
    signed("a.json", "2026-01-01T00:00:00Z", Pass);
    signed("b.json", "2026-02-01T00:00:00Z", Fail);
    // An unsigned report claiming a later time cannot be latest.
    report(&reports, "c.json", "2099-01-01T00:00:00Z", &[Pass]);
    let list = repo_list(root.path());
    let opts = fleet::FleetOptions {
        log: None,
        evidence_key: Some(pubkey.clone()),
    };
    let f = fleet::fleet_report_with(&list, &opts).unwrap();
    let s = &f.repositories[0];
    assert_eq!(s.latest_basis, "signed");
    let latest = s.latest.as_ref().unwrap();
    assert_eq!(latest.verdict, Fail, "{s:?}");
    assert_eq!(latest.anchor, "signed");
    assert_eq!(s.unanchored, 1);
    // The CLI says the same.
    let (code, o, e) = run(&[
        "fleet",
        "report",
        "--repos",
        list.to_str().unwrap(),
        "--evidence-key",
        pubkey.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert!(code.is_some(), "{o}{e}");
    let v: Value = serde_json::from_str(&o).unwrap_or_else(|_| panic!("{o}{e}"));
    assert_eq!(v["repositories"][0]["latest"]["verdict"], "fail", "{v}");
    assert_eq!(v["repositories"][0]["latest_basis"], "signed");
}

// ---------------------------------------------------------------------------
// The Backstage schema.

fn resolve<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    match schema.get("$ref").and_then(Value::as_str) {
        Some(r) => root
            .pointer(r.strip_prefix('#').expect("local refs only"))
            .unwrap_or_else(|| panic!("unresolved {r}")),
        None => schema,
    }
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "null" => v.is_null(),
        "boolean" => v.is_boolean(),
        other => panic!("unknown type {other}"),
    }
}

/// A validator for the keywords the schema uses; an unknown keyword is a
/// test failure, so a schema edit cannot slip past it unchecked.
fn validate(root: &Value, schema: &Value, v: &Value, at: &str) -> Vec<String> {
    let schema = resolve(root, schema);
    let mut errs = Vec::new();
    for (k, s) in schema.as_object().unwrap() {
        match k.as_str() {
            "$schema" | "$id" | "title" | "description" | "$defs" => {}
            "type" => {
                let ok = match s {
                    Value::String(t) => type_ok(t, v),
                    Value::Array(ts) => ts.iter().any(|t| type_ok(t.as_str().unwrap(), v)),
                    _ => panic!("bad type"),
                };
                if !ok {
                    errs.push(format!("{at}: {v} is not {s}"));
                }
            }
            "enum" => {
                if !s.as_array().unwrap().contains(v) {
                    errs.push(format!("{at}: {v} not in {s}"));
                }
            }
            "minimum" => {
                if v.as_f64().is_some_and(|x| x < s.as_f64().unwrap()) {
                    errs.push(format!("{at}: {v} < {s}"));
                }
            }
            "required" => {
                for r in s.as_array().unwrap() {
                    if v.is_object() && v.get(r.as_str().unwrap()).is_none() {
                        errs.push(format!("{at}: missing {r}"));
                    }
                }
            }
            "properties" => {
                if let Some(o) = v.as_object() {
                    for (name, sub) in s.as_object().unwrap() {
                        if let Some(x) = o.get(name) {
                            errs.extend(validate(root, sub, x, &format!("{at}/{name}")));
                        }
                    }
                }
            }
            "additionalProperties" => {
                let known = schema.get("properties").and_then(Value::as_object);
                if let Some(o) = v.as_object() {
                    for (name, x) in o {
                        if known.is_none_or(|k| !k.contains_key(name)) {
                            errs.extend(validate(root, s, x, &format!("{at}/{name}")));
                        }
                    }
                }
            }
            "items" => {
                if let Some(a) = v.as_array() {
                    for (i, x) in a.iter().enumerate() {
                        errs.extend(validate(root, s, x, &format!("{at}/{i}")));
                    }
                }
            }
            "oneOf" => {
                let n = s
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|sub| validate(root, sub, v, at).is_empty())
                    .count();
                if n != 1 {
                    errs.push(format!("{at}: {n} branches of oneOf match"));
                }
            }
            other => panic!("the test validator does not know {other}"),
        }
    }
    errs
}

/// Every property a schema object lists, by `$defs` name (and `""` for
/// the root).
fn schema_props(root: &Value, name: &str) -> Vec<String> {
    let s = if name.is_empty() {
        root
    } else {
        &root["$defs"][name]
    };
    s["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

// @req(CP-62)
#[test]
fn fleet_json_matches_the_backstage_schema_and_types() {
    use CheckVerdict::{Fail, Pass};
    let schema_text = include_str!("../integrations/backstage/fleet-report.schema.json");
    let schema: Value = serde_json::from_str(schema_text).unwrap();
    let root = tempfile::tempdir().unwrap();
    let reports = root.path().join("reports");
    let log = root.path().join("audit.jsonl");
    let r1 = report(&reports, "a.json", "2026-01-01T00:00:00Z", &[Pass, Fail]);
    gate(root.path(), &r1, &log, &[]);
    report(&reports, "b.json", "2026-02-01T00:00:00Z", &[]);
    std::fs::write(reports.join("broken.json"), "{").unwrap();
    let list = root.path().join("repos.txt");
    std::fs::write(&list, "svc reports\nnone missing\n").unwrap();
    for log in [None, Some(log.clone())] {
        let f = fleet::fleet_report_with(
            &list,
            &fleet::FleetOptions {
                log,
                evidence_key: None,
            },
        )
        .unwrap();
        let v = serde_json::to_value(&f).unwrap();
        let errs = validate(&schema, &schema, &v, "");
        assert!(errs.is_empty(), "{errs:#?}\n{v:#}");
        // Every field the report has is in the schema, and the reverse.
        let fields =
            |o: &Value| -> Vec<String> { o.as_object().unwrap().keys().cloned().collect() };
        let mut want = schema_props(&schema, "");
        let mut got = fields(&v);
        want.sort();
        got.sort();
        assert_eq!(got, want);
        let mut want = schema_props(&schema, "repository");
        let mut got = fields(&v["repositories"][0]);
        want.sort();
        got.sort();
        assert_eq!(got, want);
        for p in v["repositories"][0]["history"].as_array().unwrap() {
            let mut want = schema_props(&schema, "point");
            let mut got = fields(p);
            want.sort();
            got.sort();
            if p.get("log_seq").is_none() {
                want.retain(|x| x != "log_seq");
            }
            assert_eq!(got, want);
        }
    }
    // A broken document fails the validator (it is not vacuous).
    let bad = json!({"schema": "codeproof-fleet/2", "generated_at": 1,
                     "repositories": [{"name": "x"}], "summary": {"pass": -1}});
    let errs = validate(&schema, &schema, &bad, "");
    assert!(errs.len() >= 4, "{errs:#?}");
    // The plugin's TypeScript types name every schema property.
    let ts = include_str!("../integrations/backstage/src/types.ts");
    for def in ["", "repository", "point"] {
        for p in schema_props(&schema, def) {
            assert!(
                ts.contains(&format!("{p}:")) || ts.contains(&format!("{p}?:")),
                "types.ts lacks {p}"
            );
        }
    }
    let pkg: Value =
        serde_json::from_str(include_str!("../integrations/backstage/package.json")).unwrap();
    assert_eq!(pkg["version"], env!("CARGO_PKG_VERSION"), "plugin version");
}

// ---------------------------------------------------------------------------
// The language server.

fn frame(v: &Value) -> Vec<u8> {
    let b = serde_json::to_vec(v).unwrap();
    let mut out = format!("Content-Length: {}\r\n\r\n", b.len()).into_bytes();
    out.extend(b);
    out
}

fn messages(out: &[u8]) -> Vec<Value> {
    let mut r = std::io::BufReader::new(out);
    let mut msgs = Vec::new();
    while let Some(m) = codeproof::lsp::read_message(&mut r).unwrap() {
        msgs.push(m);
    }
    msgs
}

/// Input that pauses before some chunks, so the server sees the client go
/// quiet.
struct Paced {
    chunks: std::collections::VecDeque<(Duration, Vec<u8>)>,
    cur: std::io::Cursor<Vec<u8>>,
}

impl Read for Paced {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = self.cur.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            let Some((pause, bytes)) = self.chunks.pop_front() else {
                return Ok(0);
            };
            std::thread::sleep(pause);
            self.cur = std::io::Cursor::new(bytes);
        }
    }
}

/// The client's last save, sent once the server has published a scan: a
/// fixed pause would race with it on a loaded machine.
struct AfterFirstScan {
    first_scan: std::sync::mpsc::Receiver<()>,
    then: std::io::Cursor<Vec<u8>>,
    waited: bool,
}

impl Read for AfterFirstScan {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if !self.waited {
            self.waited = true;
            // Past the limit the test fails on what was published.
            let _ = self.first_scan.recv_timeout(Duration::from_secs(60));
        }
        self.then.read(buf)
    }
}

/// The server's output. The first published scan makes it fix `file`, so
/// that the next scan differs.
struct FixesTheFile {
    written: Vec<u8>,
    file: PathBuf,
    scanned: Option<std::sync::mpsc::Sender<()>>,
}

impl Write for FixesTheFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.written.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if String::from_utf8_lossy(&self.written).contains("publishDiagnostics")
            && let Some(scanned) = self.scanned.take()
        {
            std::fs::write(&self.file, "def helper():\n    return 1\n")?;
            let _ = scanned.send(());
        }
        Ok(())
    }
}

fn lsp_project() -> (tempfile::TempDir, PathBuf, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let f = root.join("test_x.py");
    std::fs::write(&f, "def test_x():\n    pass\n").unwrap();
    let uri = codeproof::lsp::path_to_uri(&f);
    let root_uri = codeproof::lsp::path_to_uri(&root);
    (dir, root, uri, root_uri)
}

fn published(msgs: &[Value], uri: &str) -> usize {
    msgs.iter()
        .filter(|m| m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == uri)
        .count()
}

// @req(CP-62)
#[test]
fn a_malformed_frame_is_answered_and_the_session_continues() {
    let (_dir, _root, uri, root_uri) = lsp_project();
    let mut input = Vec::new();
    input.extend(frame(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"rootUri": root_uri}}),
    ));
    // Not JSON.
    input.extend(b"Content-Length: 5\r\n\r\n{nope");
    // JSON, but not an object.
    input.extend(b"Content-Length: 2\r\n\r\n[]");
    // No length.
    input.extend(b"X-Other: 1\r\n\r\n");
    // A bad length.
    input.extend(b"Content-Length: lots\r\n\r\n");
    // Too large: the body is skipped, so the next frame is still read.
    let big = 64 << 20;
    input.extend(format!("Content-Length: {}\r\n\r\n", big + 1).into_bytes());
    input.extend(vec![b' '; big + 1]);
    // An overlong header line.
    input.extend(vec![b'a'; 9000]);
    input.extend(b"\r\n\r\n");
    input.extend(frame(
        &json!({"jsonrpc": "2.0", "id": 3, "method": "textDocument/hover"}),
    ));
    input.extend(frame(
        &json!({"jsonrpc": "2.0", "method": "textDocument/didSave",
                               "params": {"textDocument": {"uri": uri}}}),
    ));
    input.extend(frame(
        &json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
    ));
    input.extend(frame(&json!({"jsonrpc": "2.0", "method": "exit"})));
    for threaded in [true, false] {
        let mut out = Vec::new();
        let code = if threaded {
            codeproof::lsp::serve(std::io::Cursor::new(input.clone()), &mut out).unwrap()
        } else {
            codeproof::lsp::serve_sequential(&input[..], &mut out).unwrap()
        };
        assert_eq!(code, 0, "the session reached a clean exit");
        let msgs = messages(&out);
        let parse_errors: Vec<&Value> = msgs
            .iter()
            .filter(|m| m["error"]["code"] == -32700)
            .collect();
        assert_eq!(parse_errors.len(), 6, "{msgs:#?}");
        assert!(parse_errors.iter().all(|m| m["id"].is_null()));
        assert!(
            parse_errors[0]["error"]["message"]
                .as_str()
                .unwrap()
                .starts_with("parse error:")
        );
        assert!(
            msgs.iter()
                .any(|m| m["id"] == 3 && m["error"]["code"] == -32601),
            "the request after them is answered"
        );
        if !threaded {
            // Scanned at once; the threaded server drops a scan still
            // waiting for quiet when the client shuts down.
            assert_eq!(published(&msgs, &uri), 1, "the save after them is served");
        }
        assert!(msgs.iter().any(|m| m["id"] == 2 && m["result"].is_null()));
    }
    // Input that ends inside a frame is an error, not a hang.
    let mut out = Vec::new();
    assert!(
        codeproof::lsp::serve(
            std::io::Cursor::new(b"Content-Length: 10\r\n\r\n{".to_vec()),
            &mut out
        )
        .is_err()
    );
}

// @req(CP-62)
#[test]
fn saves_in_a_burst_are_scanned_once() {
    let (_dir, root, uri, root_uri) = lsp_project();
    let save = frame(&json!({"jsonrpc": "2.0", "method": "textDocument/didSave",
                             "params": {"textDocument": {"uri": uri}}}));
    let change = frame(
        &json!({"jsonrpc": "2.0", "method": "textDocument/didChange",
                               "params": {"textDocument": {"uri": uri, "version": 2},
                                          "contentChanges": []}}),
    );
    let now = Duration::ZERO;
    let mut chunks = std::collections::VecDeque::new();
    chunks.push_back((
        now,
        frame(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"rootUri": root_uri}})),
    ));
    // A burst of five edits.
    for i in 0..5 {
        chunks.push_back((
            now,
            if i % 2 == 0 {
                save.clone()
            } else {
                change.clone()
            },
        ));
    }
    // The client goes quiet (the default debounce is 200 ms), edits once
    // more and leaves without shutting down.
    let (scanned, first_scan) = std::sync::mpsc::channel();
    let input = Paced {
        chunks,
        cur: std::io::Cursor::new(vec![]),
    }
    .chain(AfterFirstScan {
        first_scan,
        then: std::io::Cursor::new(save.clone()),
        waited: false,
    });
    let mut out = FixesTheFile {
        written: Vec::new(),
        file: root.join("test_x.py"),
        scanned: Some(scanned),
    };
    let code = codeproof::lsp::serve(input, &mut out).unwrap();
    let out = out.written;
    assert_eq!(code, 1, "no shutdown before the end of input");
    let msgs = messages(&out);
    let pubs: Vec<&Value> = msgs
        .iter()
        .filter(|m| m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == uri)
        .collect();
    // One scan for the burst (while the client was quiet), one for the last
    // save (run when the input ended). A loaded machine may split the burst
    // once; scanning every edit would publish seven times.
    assert!((2..=3).contains(&pubs.len()), "{msgs:#?}");
    assert_eq!(
        pubs[0]["params"]["diagnostics"].as_array().unwrap().len(),
        1
    );
    assert_eq!(pubs[pubs.len() - 1]["params"]["diagnostics"], json!([]));
    // The server advertises full-document saves, not incremental changes.
    assert_eq!(
        msgs[0]["result"]["capabilities"]["textDocumentSync"]["change"],
        0
    );
}

// ---------------------------------------------------------------------------
// OIDC.

mod oidc {
    use super::*;
    use codeproof::oidc::{OidcConfig, Validator};
    use std::sync::Arc;

    fn b64u(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for c in bytes.chunks(3) {
            let n = (c[0] as u32) << 16
                | (*c.get(1).unwrap_or(&0) as u32) << 8
                | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..=c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
        }
        out
    }

    fn openssl(args: &[&str], input: Option<&[u8]>) -> Vec<u8> {
        let mut c = Command::new("openssl")
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin
            .take()
            .unwrap()
            .write_all(input.unwrap_or_default())
            .unwrap();
        let o = c.wait_with_output().unwrap();
        assert!(
            o.status.success(),
            "openssl {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        o.stdout
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// An ECDSA DER signature as the JWS `r || s` pair.
    fn der_to_raw(der: &[u8]) -> Vec<u8> {
        assert_eq!(der[0], 0x30);
        let mut i = 2;
        let mut out = Vec::new();
        for _ in 0..2 {
            assert_eq!(der[i], 0x02);
            let n = der[i + 1] as usize;
            let int = &der[i + 2..i + 2 + n];
            let int: Vec<u8> = int.iter().copied().skip_while(|&b| b == 0).collect();
            let mut padded = vec![0u8; 32 - int.len()];
            padded.extend(int);
            out.extend(padded);
            i += 2 + n;
        }
        out
    }

    struct Signer {
        alg: &'static str,
        kid: &'static str,
        key: PathBuf,
        jwk: Value,
    }

    impl Signer {
        fn new(dir: &Path, alg: &'static str, kid: &'static str) -> Signer {
            let key = dir.join(format!("{kid}.pem"));
            let k = key.to_str().unwrap();
            match alg {
                "RS256" => openssl(
                    &[
                        "genpkey",
                        "-algorithm",
                        "RSA",
                        "-pkeyopt",
                        "rsa_keygen_bits:2048",
                        "-out",
                        k,
                    ],
                    None,
                ),
                "ES256" => openssl(
                    &[
                        "genpkey",
                        "-algorithm",
                        "EC",
                        "-pkeyopt",
                        "ec_paramgen_curve:P-256",
                        "-out",
                        k,
                    ],
                    None,
                ),
                _ => openssl(&["genpkey", "-algorithm", "ed25519", "-out", k], None),
            };
            let der = openssl(&["pkey", "-in", k, "-pubout", "-outform", "DER"], None);
            let jwk = match alg {
                "RS256" => {
                    let m =
                        String::from_utf8(openssl(&["rsa", "-in", k, "-modulus", "-noout"], None))
                            .unwrap();
                    let m = m.trim().strip_prefix("Modulus=").unwrap();
                    json!({"kty": "RSA", "kid": kid, "use": "sig", "alg": "RS256",
                           "n": b64u(&hex(m)), "e": "AQAB"})
                }
                "ES256" => {
                    let pt = &der[der.len() - 65..];
                    assert_eq!(pt[0], 4);
                    json!({"kty": "EC", "kid": kid, "crv": "P-256",
                           "x": b64u(&pt[1..33]), "y": b64u(&pt[33..])})
                }
                _ => json!({"kty": "OKP", "kid": kid, "crv": "Ed25519",
                            "x": b64u(&der[der.len() - 32..])}),
            };
            Signer { alg, kid, key, jwk }
        }

        fn sign_raw(&self, header: &Value, claims: &Value) -> String {
            let input = format!(
                "{}.{}",
                b64u(header.to_string().as_bytes()),
                b64u(claims.to_string().as_bytes())
            );
            let k = self.key.to_str().unwrap();
            let sig = match self.alg {
                "RS256" => openssl(&["dgst", "-sha256", "-sign", k], Some(input.as_bytes())),
                "ES256" => der_to_raw(&openssl(
                    &["dgst", "-sha256", "-sign", k],
                    Some(input.as_bytes()),
                )),
                _ => {
                    let dir = tempfile::tempdir().unwrap();
                    let msg = dir.path().join("m");
                    std::fs::write(&msg, &input).unwrap();
                    openssl(
                        &[
                            "pkeyutl",
                            "-sign",
                            "-rawin",
                            "-inkey",
                            k,
                            "-in",
                            msg.to_str().unwrap(),
                        ],
                        None,
                    )
                }
            };
            format!("{input}.{}", b64u(&sig))
        }

        fn sign(&self, claims: &Value) -> String {
            self.sign_raw(
                &json!({"alg": self.alg, "typ": "JWT", "kid": self.kid}),
                claims,
            )
        }
    }

    const ISS: &str = "https://issuer.example";
    const AUD: &str = "codeproof";

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    fn claims(tenant: &str) -> Value {
        json!({"iss": ISS, "aud": AUD, "sub": "ci", "exp": now() + 600, "iat": now(),
               "codeproof_tenant": tenant})
    }

    fn validator(jwks: &Path) -> Validator {
        Validator::new(OidcConfig {
            issuer: ISS.into(),
            audience: AUD.into(),
            jwks: jwks.to_path_buf(),
            tenant_claim: "codeproof_tenant".into(),
        })
        .unwrap()
    }

    fn write_jwks(path: &Path, keys: &[&Value]) {
        std::fs::write(path, json!({"keys": keys}).to_string()).unwrap();
    }

    // @req(CP-62)
    #[test]
    fn signed_tokens_are_validated_for_every_algorithm() {
        let dir = tempfile::tempdir().unwrap();
        let rs = Signer::new(dir.path(), "RS256", "rsa-1");
        let es = Signer::new(dir.path(), "ES256", "ec-1");
        let ed = Signer::new(dir.path(), "EdDSA", "ed-1");
        let jwks = dir.path().join("jwks.json");
        write_jwks(&jwks, &[&rs.jwk, &es.jwk, &ed.jwk]);
        let v = validator(&jwks);
        for s in [&rs, &es, &ed] {
            let t = s.sign(&claims("payments"));
            assert!(Validator::is_jwt(&t));
            assert_eq!(v.tenant(&t).unwrap(), "payments", "{}", s.alg);
            // Cached: the same answer again.
            assert_eq!(v.tenant(&t).unwrap(), "payments");
        }
        // aud may be a list.
        let mut c = claims("payments");
        c["aud"] = json!(["other", AUD]);
        assert_eq!(v.tenant(&rs.sign(&c)).unwrap(), "payments");

        let refused = |token: String, why: &str| {
            let e = v.tenant(&token).expect_err(why);
            format!("{e:#}")
        };
        let mut c = claims("payments");
        c["iss"] = json!("https://evil.example");
        refused(rs.sign(&c), "wrong issuer");
        let mut c = claims("payments");
        c["aud"] = json!("someone-else");
        refused(es.sign(&c), "wrong audience");
        let mut c = claims("payments");
        c["aud"] = json!(["a", "b"]);
        refused(es.sign(&c), "audience not in list");
        let mut c = claims("payments");
        c.as_object_mut().unwrap().remove("aud");
        refused(es.sign(&c), "no audience");
        let mut c = claims("payments");
        c["exp"] = json!(now() - 3600);
        refused(ed.sign(&c), "expired");
        let mut c = claims("payments");
        c.as_object_mut().unwrap().remove("exp");
        refused(ed.sign(&c), "no expiry");
        let mut c = claims("payments");
        c["nbf"] = json!(now() + 3600);
        refused(rs.sign(&c), "not yet valid");
        let mut c = claims("payments");
        c["iat"] = json!(now() + 3600);
        refused(rs.sign(&c), "issued in the future");
        let mut c = claims("payments");
        c.as_object_mut().unwrap().remove("codeproof_tenant");
        refused(rs.sign(&c), "no tenant");
        let mut c = claims("payments");
        c["codeproof_tenant"] = json!(7);
        refused(rs.sign(&c), "tenant not a string");
        // Within the leeway, a slightly expired token is still accepted.
        let mut c = claims("payments");
        c["exp"] = json!(now() - 5);
        assert!(v.tenant(&es.sign(&c)).is_ok());

        // Without a kid, the key is the only one of the algorithm's type.
        let no_kid = |s: &Signer| s.sign_raw(&json!({"alg": s.alg}), &claims("payments"));
        assert_eq!(v.tenant(&no_kid(&es)).unwrap(), "payments");
        assert_eq!(v.tenant(&no_kid(&ed)).unwrap(), "payments");
        // Header games.
        refused(
            rs.sign_raw(&json!({"alg": "none", "kid": "rsa-1"}), &claims("payments")),
            "alg none",
        );
        let unsigned = format!(
            "{}.{}.",
            b64u(json!({"alg": "none"}).to_string().as_bytes()),
            b64u(claims("payments").to_string().as_bytes())
        );
        refused(unsigned, "alg none, no signature");
        refused(
            rs.sign_raw(
                &json!({"alg": "HS256", "kid": "rsa-1"}),
                &claims("payments"),
            ),
            "HMAC",
        );
        refused(
            rs.sign_raw(
                &json!({"alg": "RS256", "kid": "nobody"}),
                &claims("payments"),
            ),
            "unknown kid",
        );
        refused(
            rs.sign_raw(
                &json!({"alg": "ES256", "kid": "rsa-1"}),
                &claims("payments"),
            ),
            "algorithm does not match the key",
        );
        refused(
            rs.sign_raw(
                &json!({"alg": "RS256", "kid": "rsa-1", "crit": ["exp"]}),
                &claims("payments"),
            ),
            "crit",
        );
        // Another key's signature.
        let other = Signer::new(dir.path(), "RS256", "rsa-1");
        refused(other.sign(&claims("payments")), "signed by another key");
        // Tampered payload.
        let t = rs.sign(&claims("payments"));
        let parts: Vec<&str> = t.split('.').collect();
        let forged = format!(
            "{}.{}.{}",
            parts[0],
            b64u(claims("admin").to_string().as_bytes()),
            parts[2]
        );
        refused(forged, "tampered");
        // Padded or standard base64 is not base64url.
        refused(format!("{t}="), "padding");
        refused(t.replacen('.', "+.", 1), "standard alphabet");
        refused("a.b".into(), "two parts");
    }

    // @req(CP-62)
    #[test]
    fn jwks_keys_are_checked_and_rotated_without_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let old = Signer::new(dir.path(), "EdDSA", "old");
        let new = Signer::new(dir.path(), "EdDSA", "new");
        let jwks = dir.path().join("jwks.json");
        write_jwks(&jwks, &[&old.jwk]);
        let v = validator(&jwks);
        let cached = old.sign(&claims("a"));
        assert!(v.tenant(&cached).is_ok());
        assert!(v.tenant(&new.sign(&claims("a"))).is_err());
        // Rotate: the new key replaces the old.
        write_jwks(&jwks, &[&new.jwk]);
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&jwks)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(v.tenant(&new.sign(&claims("a"))).is_ok(), "rotated in");
        assert!(
            v.tenant(&old.sign(&claims("b"))).is_err(),
            "rotated out (a token not seen before)"
        );
        assert!(
            v.tenant(&cached).is_err(),
            "rotated out (a token verified and cached before the rotation)"
        );
        // Keys that are not for signatures, or too weak, are not used.
        let mut enc = new.jwk.clone();
        enc["use"] = json!("enc");
        write_jwks(&jwks, &[&enc]);
        std::fs::File::options()
            .write(true)
            .open(&jwks)
            .unwrap()
            .set_modified(later + Duration::from_secs(5))
            .unwrap();
        assert!(v.tenant(&new.sign(&claims("c"))).is_err(), "use=enc");
        // A key of an unsupported type is ignored; the others still work.
        let p384 = json!({"kty": "EC", "crv": "P-384", "x": "AA", "y": "AA"});
        write_jwks(&jwks, &[&p384, &new.jwk]);
        std::fs::File::options()
            .write(true)
            .open(&jwks)
            .unwrap()
            .set_modified(later + Duration::from_secs(10))
            .unwrap();
        assert!(
            v.tenant(&new.sign(&claims("d"))).is_ok(),
            "the P-384 key is skipped"
        );
        // A JWKS with no usable key at all is refused.
        write_jwks(&jwks, &[&p384]);
        std::fs::File::options()
            .write(true)
            .open(&jwks)
            .unwrap()
            .set_modified(later + Duration::from_secs(15))
            .unwrap();
        assert!(v.tenant(&new.sign(&claims("e"))).is_err());
        // A JWKS that cannot be read is refused at start.
        std::fs::write(&jwks, "{").unwrap();
        assert!(
            Validator::new(OidcConfig {
                issuer: ISS.into(),
                audience: AUD.into(),
                jwks: jwks.clone(),
                tenant_claim: "codeproof_tenant".into(),
            })
            .is_err()
        );
        let small = codeproof::oidc::jwk_to_spki(
            &json!({"kty": "RSA", "n": b64u(&[0xc5; 128]), "e": "AQAB"}),
        );
        assert!(small.is_err(), "1024-bit RSA is refused");
        assert!(
            codeproof::oidc::jwk_to_spki(
                &json!({"kty": "EC", "crv": "P-384", "x": "AA", "y": "AA"})
            )
            .is_err()
        );
        assert!(codeproof::oidc::jwk_to_spki(&json!({"kty": "oct", "k": "AAAA"})).is_err());
    }

    // @req(CP-62)
    #[test]
    fn the_server_maps_a_valid_token_to_its_tenant() {
        let dir = tempfile::tempdir().unwrap();
        let s = Signer::new(dir.path(), "ES256", "ec-1");
        let jwks = dir.path().join("jwks.json");
        write_jwks(&jwks, &[&s.jwk]);
        let cfg = HttpConfig {
            tenants: vec![
                Tenant {
                    name: "payments".into(),
                    token: String::new(),
                    rate_per_minute: 2,
                    max_in_flight: 2,
                    weight: 1,
                },
                tenant("static", TA, 4),
                tenant("dotted", "static.token.with-dots-0123", 4),
            ],
            oidc: Some(Arc::new(validator(&jwks))),
            ..HttpConfig::default()
        };
        let addr = start(cfg, 100);
        let t = s.sign(&claims("payments"));
        let (st, _, body) = get(&addr, "/v1/version", Some(&t));
        assert_eq!(st, 200, "{body}");
        // The tenant's limits apply to its tokens.
        assert_eq!(get(&addr, "/v1/version", Some(&t)).0, 200);
        assert_eq!(get(&addr, "/v1/version", Some(&t)).0, 429);
        // Static tokens still work; an empty one never matches the OIDC-only
        // tenant.
        assert_eq!(get(&addr, "/v1/version", Some(TA)).0, 200);
        assert_eq!(
            send(
                &addr,
                "GET /v1/version HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer \r\n\r\n"
            )
            .0,
            401
        );
        // A static token shaped like a JWT is still a static token.
        assert_eq!(
            get(&addr, "/v1/version", Some("static.token.with-dots-0123")).0,
            200
        );
        // A valid token for a tenant that does not exist.
        let (st, _, body) = get(&addr, "/v1/version", Some(&s.sign(&claims("nobody"))));
        assert_eq!(st, 403, "{body}");
        // An invalid token.
        let mut c = claims("payments");
        c["aud"] = json!("other");
        let (st, _, body) = get(&addr, "/v1/version", Some(&s.sign(&c)));
        assert_eq!(st, 401, "{body}");
        assert!(body.contains("invalid token"), "{body}");
        assert!(
            !body.contains("jwks.json"),
            "no file paths in replies: {body}"
        );
        let (_, _, m) = get(&addr, "/metrics", Some(TA));
        assert!(
            m.contains(
                "codeproof_api_requests_total{route=\"/v1/version\",status=\"200\",tenant=\"payments\"} 2"
            ),
            "{m}"
        );
    }
}

// ---------------------------------------------------------------------------
// Regressions from the 0.34 debug pass.

// @req(CP-62)
#[test]
fn a_timed_out_request_keeps_its_tenant_slot_until_the_worker_is_done() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"t\"\ntest_command = \"sleep 6\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("test_x.py"),
        "def test_x():\n    assert 1 + 1 == 2\n",
    )
    .unwrap();
    let cfg = HttpConfig {
        api: codeproof::api::ApiConfig { allow_exec: true },
        tenants: vec![tenant("a", TA, 1)],
        limits: Limits {
            workers: 3,
            queue: 8,
            ..Limits::default()
        },
        analysis_timeout: Some(Duration::from_secs(1)),
        ..HttpConfig::default()
    };
    let addr = start(cfg, 1000);
    let verify = json!({"id": 1, "method": "verify", "params": {"path": dir.path()}});
    let (st, _, body) = post(&addr, TA, "", &verify);
    assert_eq!(st, 504, "{body}");
    // The worker is still running the test command: the tenant's one slot
    // is still taken, so it cannot occupy a second worker.
    let (st, _, body) = post(&addr, TA, "", &verify);
    assert_eq!(st, 429, "{body}");
    assert!(body.contains("too_many_in_flight"), "{body}");
    let (_, _, m) = get(&addr, "/metrics", Some(TA));
    assert_eq!(metric(&m, "codeproof_api_workers_busy "), Some(1.0), "{m}");
    // Once the worker is done, the slot is free again.
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let (_, _, m) = get(&addr, "/metrics", Some(TA));
        if metric(&m, "codeproof_api_tenant_in_flight{tenant=\"a\"}") == Some(0.0) {
            assert_eq!(metric(&m, "codeproof_api_workers_busy "), Some(0.0), "{m}");
            break;
        }
        assert!(Instant::now() < until, "{m}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

// @req(CP-62)
#[test]
fn reports_cited_by_one_logged_decision_are_not_ordered_by_their_claims() {
    use CheckVerdict::{Fail, Pass};
    let root = tempfile::tempdir().unwrap();
    let reports = root.path().join("reports");
    let log = root.path().join("audit.jsonl");
    let fail = report(&reports, "a.json", "2026-12-18T00:00:00Z", &[Fail]);
    let stale = report(&reports, "b.json", "2099-01-01T00:00:00Z", &[Pass]);
    let policy = root.path().join("policy.toml");
    std::fs::write(&policy, POLICY).unwrap();
    let (code, o, e) = run(&[
        "gate",
        "--policy",
        policy.to_str().unwrap(),
        "--report",
        fail.to_str().unwrap(),
        "--report",
        stale.to_str().unwrap(),
        "--repo",
        root.path().to_str().unwrap(),
        "--log",
        log.to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0), "{o}{e}");
    let f = fleet::fleet_report_with(
        &repo_list(root.path()),
        &fleet::FleetOptions {
            log: Some(log),
            evidence_key: None,
        },
    )
    .unwrap();
    let s = &f.repositories[0];
    assert!(s.history.iter().all(|p| p.log_seq == Some(0)), "{s:?}");
    assert_eq!(s.latest.as_ref().unwrap().verdict, Fail, "{s:?}");
}

// @req(CP-62)
#[test]
fn a_converted_verification_report_keeps_its_own_time() {
    let dir = small_project();
    let out = tempfile::tempdir().unwrap();
    let json = out.path().join("report.json");
    let (_, o, e) = run(&[
        "--color",
        "never",
        "verify",
        dir.path().to_str().unwrap(),
        "--format",
        "json",
        "--output",
        json.to_str().unwrap(),
    ]);
    let raw: Value =
        serde_json::from_str(&std::fs::read_to_string(&json).unwrap_or_else(|_| panic!("{o}{e}")))
            .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let (r, _) = codeproof::accept::evidence::load_report_checked(&json, None).unwrap();
    assert_eq!(
        r.generated_at.to_string(),
        raw["generated_at"]
            .as_str()
            .unwrap()
            .parse::<jiff::Timestamp>()
            .unwrap()
            .to_string()
    );
}

// @req(CP-62)
#[test]
fn the_language_server_exits_while_its_input_is_still_open() {
    use std::process::Stdio;
    let (_dir, _root, _uri, root_uri) = lsp_project();
    let mut child = Command::new(bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for m in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"rootUri": root_uri}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
        json!({"jsonrpc": "2.0", "method": "exit"}),
    ] {
        stdin.write_all(&frame(&m)).unwrap();
    }
    stdin.flush().unwrap();
    // stdin stays open: the server must exit on `exit` alone.
    let until = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if Instant::now() > until {
            let _ = child.kill();
            panic!("the server did not exit with its input open");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    drop(stdin);
    assert_eq!(status.code(), Some(0));
}

// @req(CP-62)
#[test]
fn an_overlong_header_line_does_not_desynchronise_frames() {
    let body = br#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{}}"#;
    let mut input = format!("Content-Length: {}\r\nX-Junk: ", body.len()).into_bytes();
    input.extend(vec![b'a'; 20_000]);
    input.extend(b"\r\n\r\n");
    input.extend_from_slice(body);
    input.extend(frame(
        &json!({"jsonrpc": "2.0", "id": 8, "method": "textDocument/hover"}),
    ));
    input.extend(frame(
        &json!({"jsonrpc": "2.0", "id": 9, "method": "shutdown"}),
    ));
    input.extend(frame(&json!({"jsonrpc": "2.0", "method": "exit"})));
    let mut out = Vec::new();
    let code = codeproof::lsp::serve_sequential(&input[..], &mut out).unwrap();
    assert_eq!(code, 0);
    let msgs = messages(&out);
    let errs: Vec<&Value> = msgs
        .iter()
        .filter(|m| m["error"]["code"] == -32700)
        .collect();
    assert_eq!(errs.len(), 1, "{msgs:#?}");
    assert!(
        errs[0]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("too long")
    );
    assert!(
        msgs.iter()
            .any(|m| m["id"] == 8 && m["error"]["code"] == -32601),
        "{msgs:#?}"
    );
    assert!(msgs.iter().any(|m| m["id"] == 9), "{msgs:#?}");
    // An overlong line that never ends is an error, not unbounded memory.
    let mut endless = b"Content-Length: 2\r\nX: ".to_vec();
    endless.extend(vec![b'a'; 1 << 20]);
    let mut r = std::io::BufReader::new(&endless[..]);
    assert!(codeproof::lsp::read_frame(&mut r).is_err());
}

// @req(CP-62)
#[test]
fn a_cached_token_expires_like_any_other() {
    use oidc_support::*;
    let dir = tempfile::tempdir().unwrap();
    let s = signer(dir.path());
    let jwks = dir.path().join("jwks.json");
    std::fs::write(&jwks, json!({"keys": [s.1]}).to_string()).unwrap();
    let v = codeproof::oidc::Validator::new(codeproof::oidc::OidcConfig {
        issuer: "https://issuer.example".into(),
        audience: "codeproof".into(),
        jwks,
        tenant_claim: "codeproof_tenant".into(),
    })
    .unwrap();
    // Expired 57 s ago: inside the 60 s leeway, so accepted and cached.
    let t = sign(
        &s.0,
        &json!({"iss": "https://issuer.example", "aud": "codeproof",
                               "exp": now() - 57, "codeproof_tenant": "a"}),
    );
    assert_eq!(v.tenant(&t).unwrap(), "a");
    std::thread::sleep(Duration::from_secs(4));
    assert!(
        v.tenant(&t).is_err(),
        "the cache does not outlive the token"
    );
}

/// A minimal Ed25519 signer for tests outside the `oidc` module.
mod oidc_support {
    use super::*;
    pub fn now() -> i64 {
        jiff::Timestamp::now().as_second()
    }
    fn b64u(b: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for c in b.chunks(3) {
            let n = (c[0] as u32) << 16
                | (*c.get(1).unwrap_or(&0) as u32) << 8
                | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..=c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
        }
        out
    }
    pub fn signer(dir: &Path) -> (PathBuf, Value) {
        let key = dir.join("ed.pem");
        assert!(
            Command::new("openssl")
                .args(["genpkey", "-algorithm", "ed25519", "-out"])
                .arg(&key)
                .status()
                .unwrap()
                .success()
        );
        let der = Command::new("openssl")
            .args(["pkey", "-pubout", "-outform", "DER", "-in"])
            .arg(&key)
            .output()
            .unwrap()
            .stdout;
        let jwk = json!({"kty": "OKP", "crv": "Ed25519", "x": b64u(&der[der.len() - 32..])});
        (key, jwk)
    }
    pub fn sign(key: &Path, claims: &Value) -> String {
        let input = format!(
            "{}.{}",
            b64u(json!({"alg": "EdDSA"}).to_string().as_bytes()),
            b64u(claims.to_string().as_bytes())
        );
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("m");
        std::fs::write(&m, &input).unwrap();
        let sig = Command::new("openssl")
            .args(["pkeyutl", "-sign", "-rawin", "-inkey"])
            .arg(key)
            .arg("-in")
            .arg(&m)
            .output()
            .unwrap()
            .stdout;
        format!("{input}.{}", b64u(&sig))
    }
}

// @req(CP-62)
#[test]
fn the_log_order_beats_the_verdict_order() {
    use CheckVerdict::{Fail, Pass};
    let root = tempfile::tempdir().unwrap();
    let reports = root.path().join("reports");
    let log = root.path().join("audit.jsonl");
    // A failure is gated first, then a fix; neither's claimed time matters.
    let fail = report(&reports, "a.json", "2099-01-01T00:00:00Z", &[Fail]);
    gate(root.path(), &fail, &log, &[]);
    let pass = report(&reports, "b.json", "2020-01-01T00:00:00Z", &[Pass]);
    let (code, o, e) = gate(root.path(), &pass, &log, &[]);
    assert_eq!(code, Some(0), "{o}{e}");
    let f = fleet::fleet_report_with(
        &repo_list(root.path()),
        &fleet::FleetOptions {
            log: Some(log),
            evidence_key: None,
        },
    )
    .unwrap();
    let s = &f.repositories[0];
    assert_eq!(s.latest.as_ref().unwrap().verdict, Pass, "{s:?}");
    assert_eq!(s.trend, vec![Fail, Pass]);
}

// @req(CP-62)
#[test]
fn a_typescript_constructor_with_parameter_properties_is_not_a_placeholder() {
    use codeproof::analyzer::analyze_source;
    use codeproof::language::Language;
    use codeproof::model::FindingKind;
    let placeholders = |src: &str| {
        analyze_source("src/api.ts", Language::TypeScript, src)
            .unwrap()
            .findings
            .iter()
            .filter(|f| f.kind == FindingKind::PlaceholderImpl)
            .count()
    };
    for ok in [
        "export class A { constructor(private readonly url: string) {} }\n",
        "export class A { constructor(public n: number, x: string) {} }\n",
        "export class A { constructor(readonly n: number) {} }\n",
        "export class A { constructor(protected n?: number) {} }\n",
    ] {
        assert_eq!(placeholders(ok), 0, "{ok}");
    }
    // Positive controls: plain parameters do nothing in an empty body.
    for bad in [
        "export class A { constructor(url: string) {} }\n",
        "export function f(url: string) {}\n",
    ] {
        assert_eq!(placeholders(bad), 1, "{bad}");
    }
}
