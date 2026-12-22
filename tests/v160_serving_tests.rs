//! v0.16: the reference adapter for OpenAI-compatible model servers and the
//! HTTP transport for the verification API.

use codeproof::accept::eval::model::{self, ModelEvalOptions, ModelInfo, Scorer};
use codeproof::accept::eval::serving::{self, EndpointOptions};
use codeproof::accept::evidence::CheckVerdict;
use codeproof::api::ApiConfig;
use codeproof::api_http::{self, HttpConfig};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

type Seen = Arc<Mutex<Vec<(Vec<(String, String)>, Value)>>>;

/// A fake chat-completions server answering `n` requests. It records each
/// request's headers and body, answers "4" to "2+2", fails with HTTP 500
/// on "boom", and otherwise echoes the prompt reversed.
fn fake_server(n: usize, served_model: &'static str) -> (String, Seen, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let s2 = seen.clone();
    let h = std::thread::spawn(move || {
        for conn in listener.incoming().take(n) {
            let mut stream = conn.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut headers = Vec::new();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("POST /v1/chat/completions "), "{line}");
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let (k, v) = line.split_once(':').unwrap();
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
            let len: usize = headers
                .iter()
                .find(|(k, _)| k == "content-length")
                .unwrap()
                .1
                .parse()
                .unwrap();
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            let prompt = body["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .unwrap()
                .to_string();
            s2.lock().unwrap().push((headers, body));
            let (status, resp) = match prompt.as_str() {
                "boom" => ("500 Internal Server Error", json!({"error": "overloaded"})),
                p => {
                    let answer = if p == "2+2" {
                        "4".to_string()
                    } else {
                        p.chars().rev().collect()
                    };
                    (
                        "200 OK",
                        json!({
                            "model": served_model,
                            "choices": [{"message": {"role": "assistant", "content": answer}}],
                            "usage": {"prompt_tokens": 1000, "completion_tokens": 500}
                        }),
                    )
                }
            };
            let resp = resp.to_string();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                resp.len()
            )
            .unwrap();
        }
    });
    (url, seen, h)
}

fn dataset(dir: &Path, rows: &[Value]) -> PathBuf {
    let p = dir.join("ds.jsonl");
    let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
    std::fs::write(&p, text).unwrap();
    p
}

fn rows() -> Vec<Value> {
    vec![
        json!({"id": "a", "input": "2+2", "expected": "4"}),
        json!({"id": "b", "input": "abc", "expected": "cba"}),
        json!({"id": "c", "input": [{"role": "user", "content": "xy"}], "expected": "yx"}),
        json!({"id": "d", "input": "boom", "expected": "x"}),
    ]
}

// @req(CP-43)
#[test]
fn endpoint_adapter_writes_predictions_with_cost_errors_and_pinned_sampling() {
    let dir = tempfile::tempdir().unwrap();
    let ds = model::load_dataset(&dataset(dir.path(), &rows())).unwrap();
    let (url, seen, h) = fake_server(4, "tiny-1");
    // SAFETY: only this test reads this variable.
    unsafe { std::env::set_var("CP_TEST_ENDPOINT_KEY", "sk-test-\"quoted\"") };
    let out = dir.path().join("preds.jsonl");
    let run = serving::run_endpoint(
        &ds,
        &EndpointOptions {
            base_url: format!("{url}/"),
            model: "tiny-1".into(),
            api_key_env: Some("CP_TEST_ENDPOINT_KEY".into()),
            system: Some("Answer briefly.".into()),
            seed: Some(7),
            max_tokens: Some(16),
            usd_per_mtok_in: Some(2.0),
            usd_per_mtok_out: Some(8.0),
            ..Default::default()
        },
        &out,
    )
    .unwrap();
    h.join().unwrap();
    assert_eq!(run.requests, 4);
    assert_eq!(run.errors, 1);
    assert!(run.model_matches("tiny-1"));
    assert!(run.url.ends_with("/v1/chat/completions"));

    let seen = seen.lock().unwrap();
    let (headers, body) = &seen[0];
    assert!(
        headers
            .iter()
            .any(|(k, v)| k == "authorization" && v == "Bearer sk-test-\"quoted\""),
        "key sent as a bearer header: {headers:?}"
    );
    assert_eq!(body["model"], "tiny-1");
    assert_eq!(body["temperature"], 0.0);
    assert_eq!(body["seed"], 7);
    assert_eq!(body["max_tokens"], 16);
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1]["content"], "2+2");
    // A chat-shaped input is sent as is, after the system prompt.
    assert_eq!(seen[2].1["messages"][1]["content"], "xy");

    let text = std::fs::read_to_string(&out).unwrap();
    assert!(!text.contains("sk-test"), "the key is never written");
    let preds = model::load_predictions(&out).unwrap();
    assert_eq!(preds.by_id["a"].output, Some(json!("4")));
    assert_eq!(preds.by_id["c"].output, Some(json!("yx")));
    // 1000 in × $2/M + 500 out × $8/M = $0.006
    assert!((preds.by_id["a"].cost_usd.unwrap() - 0.006).abs() < 1e-12);
    assert!(preds.by_id["a"].latency_ms.unwrap() >= 0.0);
    assert!(
        preds.by_id["d"]
            .error
            .as_deref()
            .unwrap()
            .contains("HTTP 500")
    );

    // Scored like any other predictions; the errored item is not a success.
    let report = model::evaluate_model(
        &ModelInfo {
            name: "tiny-1".into(),
            task: "qa".into(),
            ..Default::default()
        },
        &ds,
        &preds,
        &ModelEvalOptions {
            scorer: Scorer::Exact,
            tolerance: 0.0,
            confidence: 0.95,
            threshold: None,
            runner_completed: true,
        },
    );
    let report = serving::annotate(report, &run, "tiny-1");
    for c in &report.checks {
        assert_eq!(c.attributes["served_model"], "tiny-1");
        assert!(c.attributes["endpoint"].starts_with("http://127.0.0.1:"));
        assert!(!c.reasons.iter().any(|r| r.contains("answered as")));
    }
    assert!(
        report
            .limitations
            .iter()
            .any(|l| l.contains("as reported by the server"))
    );
}

// @req(CP-43)
#[test]
fn a_server_answering_as_another_model_cannot_pass() {
    let dir = tempfile::tempdir().unwrap();
    let ds = model::load_dataset(&dataset(dir.path(), &rows()[..2])).unwrap();
    let (url, _, h) = fake_server(2, "other-model");
    let out = dir.path().join("preds.jsonl");
    let run = serving::run_endpoint(
        &ds,
        &EndpointOptions {
            base_url: url,
            model: "tiny-1".into(),
            ..Default::default()
        },
        &out,
    )
    .unwrap();
    h.join().unwrap();
    assert!(!run.model_matches("tiny-1"));
    let report = model::evaluate_model(
        &ModelInfo {
            name: "tiny-1".into(),
            task: "qa".into(),
            ..Default::default()
        },
        &ds,
        &model::load_predictions(&out).unwrap(),
        &ModelEvalOptions {
            scorer: Scorer::Exact,
            tolerance: 0.0,
            confidence: 0.95,
            threshold: Some(model::Threshold {
                min_score: 0.01,
                min_samples: 2,
            }),
            runner_completed: true,
        },
    );
    assert_eq!(report.verdict, CheckVerdict::Pass, "precondition");
    let report = serving::annotate(report, &run, "tiny-1");
    assert_ne!(report.verdict, CheckVerdict::Pass);
    assert!(
        report
            .checks
            .iter()
            .all(|c| c.verdict != CheckVerdict::Pass),
        "no check may pass for the wrong model"
    );
    assert!(
        report.checks[0]
            .reasons
            .iter()
            .any(|r| r.contains("answered as \"other-model\""))
    );

    // Dated variants of the requested name are the same model.
    let mut dated = run.clone();
    dated.served_models = ["tiny-1-2026-11-01".to_string()].into();
    assert!(dated.model_matches("tiny-1"));
    dated.served_models = ["tiny-10".to_string()].into();
    assert!(!dated.model_matches("tiny-1"));
}

// @req(CP-43)
#[test]
fn endpoint_urls_need_https_off_loopback_and_carry_no_credentials() {
    assert_eq!(
        serving::chat_url("http://127.0.0.1:8000/v1").unwrap(),
        "http://127.0.0.1:8000/v1/chat/completions"
    );
    assert!(serving::chat_url("http://localhost:11434/v1/").is_ok());
    assert!(serving::chat_url("http://[::1]:8080/v1").is_ok());
    assert_eq!(
        serving::chat_url("https://api.example.com/v1/chat/completions").unwrap(),
        "https://api.example.com/v1/chat/completions"
    );
    assert!(serving::chat_url("http://api.example.com/v1").is_err());
    assert!(serving::chat_url("http://10.0.0.5:8000/v1").is_err());
    assert!(serving::chat_url("https://user:pw@api.example.com/v1").is_err());
    assert!(serving::chat_url("ftp://127.0.0.1/v1").is_err());
    assert!(serving::chat_url("127.0.0.1:8000").is_err());
}

// @req(CP-43)
#[test]
fn eval_model_cli_calls_the_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let ds = dataset(dir.path(), &rows()[..3]);
    let (url, seen, h) = fake_server(3, "tiny-1");
    let report_path = dir.path().join("report.json");
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args([
            "eval",
            "model",
            "--model",
            "tiny-1",
            "--task",
            "qa",
            "--dataset",
        ])
        .arg(&ds)
        .args(["--endpoint", &url, "--endpoint-model", "tiny-1"])
        .args(["--api-key-env", "CP_CLI_KEY", "--sampling-seed", "3"])
        .env("CP_CLI_KEY", "sk-cli-secret")
        .arg("--output")
        .arg(&report_path)
        .output()
        .unwrap();
    h.join().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("3 request(s)"), "{stderr}");
    assert!(!stderr.contains("sk-cli-secret"));
    let report: Value =
        serde_json::from_str(&std::fs::read_to_string(&report_path).unwrap()).unwrap();
    assert!(!report.to_string().contains("sk-cli-secret"));
    assert_eq!(report["checks"][0]["attributes"]["served_model"], "tiny-1");
    assert_eq!(seen.lock().unwrap()[0].1["seed"], 3);
    let preds = dir.path().join("tiny-1.predictions.jsonl");
    assert!(preds.exists(), "predictions kept next to the report");
    assert!(report["sources"].as_array().unwrap().iter().any(|s| {
        s["path"]
            .as_str()
            .unwrap()
            .ends_with("tiny-1.predictions.jsonl")
    }));

    // The adapter and other prediction sources exclude each other.
    let st = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["eval", "model", "--model", "m", "--task", "qa", "--dataset"])
        .arg(&ds)
        .args([
            "--endpoint",
            &url,
            "--endpoint-model",
            "m",
            "--runner",
            "true",
        ])
        .output()
        .unwrap();
    assert_eq!(st.status.code(), Some(2));
}

// --- HTTP API --------------------------------------------------------------

fn start(cfg: HttpConfig, n: usize) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let h = std::thread::spawn(move || api_http::serve(listener, &cfg, Some(n)).unwrap());
    (addr, h)
}

/// Sends a raw request and returns `(status, json body)`.
fn send(addr: &str, raw: &str) -> (u16, Value) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.write_all(raw.as_bytes()).unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).unwrap();
    let status: u16 = resp.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = resp.split_once("\r\n\r\n").unwrap().1;
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn post(addr: &str, host: &str, extra: &str, body: &str) -> (u16, Value) {
    send(
        addr,
        &format!(
            "POST /v1 HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
}

// @req(CP-43)
#[test]
fn http_api_serves_requests_and_keeps_browsers_and_rebinding_out() {
    let (addr, h) = start(HttpConfig::default(), 8);
    let host = addr.clone();

    let (st, v) = send(
        &addr,
        &format!("GET /v1/version HTTP/1.1\r\nHost: {host}\r\n\r\n"),
    );
    assert_eq!(st, 200);
    assert_eq!(v["ok"], true);
    assert_eq!(v["result"]["api_version"], "1");

    let (st, v) = post(&addr, &host, "", r#"{"id": 9, "method": "nope"}"#);
    assert_eq!(st, 200, "API errors are well-formed exchanges");
    assert_eq!(v["id"], 9);
    assert_eq!(v["error"]["code"], "unknown_method");

    // A browser page cannot drive the API.
    let (st, _) = post(
        &addr,
        &host,
        "Origin: https://evil.example\r\n",
        r#"{"method": "version"}"#,
    );
    assert_eq!(st, 403);
    let (st, _) = send(
        &addr,
        &format!(
            "POST /v1 HTTP/1.1\r\nHost: {host}\r\nContent-Type: text/plain\r\nContent-Length: 20\r\n\r\n{{\"method\":\"version\"}}"
        ),
    );
    assert_eq!(st, 415, "simple (preflight-free) requests are refused");
    // DNS rebinding: a foreign Host is refused when there is no token.
    let (st, _) = post(&addr, "evil.example:80", "", r#"{"method": "version"}"#);
    assert_eq!(st, 403);

    let (st, _) = send(
        &addr,
        &format!("POST /v1 HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\r\n"),
    );
    assert_eq!(st, 411, "Content-Length is required");
    let (st, _) = send(
        &addr,
        &format!(
            "POST /v1 HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: 99999999\r\n\r\n"
        ),
    );
    assert_eq!(st, 413);
    let (st, _) = send(
        &addr,
        &format!("GET /admin HTTP/1.1\r\nHost: {host}\r\n\r\n"),
    );
    assert_eq!(st, 404);
    h.join().unwrap();
}

// @req(CP-43)
#[test]
fn http_api_tokens_and_root_confine_what_a_client_can_reach() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("app.py"), "def f():\n    return 1\n").unwrap();
    let outside = tempfile::tempdir().unwrap();
    let cfg = HttpConfig {
        api: ApiConfig::default(),
        token: Some("t0ken-0123456789abcdef".into()),
        root: Some(root.path().to_path_buf()),
        allow_remote: false,
        ..HttpConfig::default()
    };
    let (addr, h) = start(cfg, 5);
    // Built with serde_json so a Windows path's `\\` is escaped.
    let scan =
        |path: &str| json!({"id": 1, "method": "scan", "params": {"path": path}}).to_string();

    let (st, v) = post(&addr, "anything", "", &scan("."));
    assert_eq!(st, 401);
    assert_eq!(v["error"]["code"], "unauthorized");
    let (st, _) = post(
        &addr,
        "anything",
        "Authorization: Bearer wrong\r\n",
        &scan("."),
    );
    assert_eq!(st, 401);

    let auth = "Authorization: Bearer t0ken-0123456789abcdef\r\n";
    // With a token any Host is fine (the token is the authority).
    let (st, v) = post(&addr, "codeproof.internal", auth, &scan("."));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["result"]["files_scanned"].as_u64().unwrap() >= 1);

    let (st, v) = post(&addr, "x", auth, &scan(&outside.path().to_string_lossy()));
    assert_eq!(st, 403);
    assert!(v["error"]["message"].as_str().unwrap().contains("outside"));
    let (st, _) = post(&addr, "x", auth, &scan("../../.."));
    assert_eq!(st, 403);
    h.join().unwrap();

    // Remote listening needs an explicit opt-in, a token and a root.
    let remote: std::net::SocketAddr = "0.0.0.0:0".parse().unwrap();
    assert!(api_http::check_bind(&remote, &HttpConfig::default()).is_err());
    let mut c = HttpConfig {
        allow_remote: true,
        ..Default::default()
    };
    assert!(api_http::check_bind(&remote, &c).is_err());
    c.token = Some("t".repeat(20));
    assert!(api_http::check_bind(&remote, &c).is_err());
    c.root = Some(root.path().to_path_buf());
    assert!(api_http::check_bind(&remote, &c).is_ok());
    let local: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    assert!(api_http::check_bind(&local, &HttpConfig::default()).is_ok());

    // The CLI refuses a short token.
    let st = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["api", "--listen", "127.0.0.1:0", "--token-env", "CP_SHORT"])
        .env("CP_SHORT", "short")
        .output()
        .unwrap();
    assert!(!st.status.success());
    assert!(String::from_utf8_lossy(&st.stderr).contains("shorter than 16"));
}

/// Params, or a whole request, sent as a list: serde reads the items as the
/// fields in order, which the check of the paths once let through.
// @req(CP-72)
#[test]
fn list_requests_do_not_escape_the_root() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("app.py"), "x = 1\n").unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.py"), "x = 1\n").unwrap();
    let cfg = HttpConfig {
        root: Some(root.path().to_path_buf()),
        ..HttpConfig::default()
    };
    let (addr, h) = start(cfg, 3);
    let host = "127.0.0.1";
    let (st, v) = post(
        &addr,
        host,
        "",
        &json!({"id": 1, "method": "scan", "params": {"path": "."}}).to_string(),
    );
    assert!(st == 200 && v["ok"] == true, "{st} {v}");
    let at = outside.path().to_str().unwrap();
    for body in [
        json!({"id": 1, "method": "scan", "params": [at]}),
        json!([1, "scan", [at]]),
    ] {
        let (st, v) = post(&addr, host, "", &body.to_string());
        assert!(st >= 400 && v["ok"] != true, "{body}: {st} {v}");
        assert!(!v.to_string().contains("secret"), "{v}");
    }
    h.join().unwrap();
}
