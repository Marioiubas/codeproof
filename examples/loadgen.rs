//! Load generator for `codeproof api --listen` (v0.34 nightly load job).
//!
//! ```text
//! cargo run --release --example loadgen -- --addr 127.0.0.1:8787 \
//!     --requests 10000 --clients 200 --scan-path /srv/repo --token-env CP_TOKEN
//! cargo run --release --example loadgen -- --addr … --fairness \
//!     --token-env CP_TOKEN_A --other-token-env CP_TOKEN_B --scan-path /srv/repo
//! ```
//!
//! Mixed mode sends `GET /v1/version` (50%), `GET /healthz` (20%) and
//! `POST /v1` scans (30%) from `--clients` threads and prints per-route
//! p50/p99/max as JSON and Markdown. It exits 1 when a request waited longer
//! than `--starve-secs` (30) for an answer, or got no answer at all; a p99
//! over the `/v1/version` target is reported, not failed, because shared
//! runners are not dedicated hardware.
//!
//! Fairness mode measures the queue wait the server reports for tenant B's
//! scans (`Server-Timing: queue;dur=…`) while ten clients of tenant A keep
//! every worker busy, and compares B's p99 wait with the p99 time one scan
//! takes alone. Without a tenant flooding, a request waits about nothing,
//! so "twice the unloaded wait" is not a usable bound; the scheduler's
//! guarantee is that B waits for about one job to finish whatever A's
//! backlog, so the target is B's p99 wait ≤ 2 × one scan's p99 service
//! time. Tenant A's own p99 wait is reported for contrast: it grows with
//! A's backlog, which is what a FIFO queue would impose on B.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Opts {
    addr: String,
    requests: usize,
    clients: usize,
    scan_path: String,
    token: Option<String>,
    other_token: Option<String>,
    fairness: bool,
    starve_secs: u64,
    version_p99_ms: f64,
    json_out: Option<String>,
}

fn opts() -> Opts {
    let mut o = Opts {
        addr: "127.0.0.1:8787".into(),
        requests: 10_000,
        clients: 200,
        scan_path: ".".into(),
        token: None,
        other_token: None,
        fairness: false,
        starve_secs: 30,
        version_p99_ms: 50.0,
        json_out: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_else(|| panic!("{a} needs a value"));
        match a.as_str() {
            "--addr" => o.addr = val(),
            "--requests" => o.requests = val().parse().expect("--requests"),
            "--clients" => o.clients = val().parse().expect("--clients"),
            "--scan-path" => o.scan_path = val(),
            "--token-env" => o.token = std::env::var(val()).ok(),
            "--other-token-env" => o.other_token = std::env::var(val()).ok(),
            "--fairness" => o.fairness = true,
            "--starve-secs" => o.starve_secs = val().parse().expect("--starve-secs"),
            "--version-p99-ms" => o.version_p99_ms = val().parse().expect("--version-p99-ms"),
            "--json-out" => o.json_out = Some(val()),
            other => panic!("unknown argument {other}"),
        }
    }
    o
}

/// One HTTP/1.1 exchange; returns the status, or None if no answer came.
fn exchange(addr: &str, method: &str, path: &str, token: Option<&str>, body: &str) -> Option<u16> {
    exchange_timed(addr, method, path, token, body).map(|(s, _)| s)
}

/// The status and the queue wait (ms) from `Server-Timing`, when given.
fn exchange_timed(
    addr: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> Option<(u16, Option<f64>)> {
    let mut s = TcpStream::connect(addr).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(120))).ok()?;
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).ok()?;
    let mut out = Vec::new();
    s.read_to_end(&mut out).ok()?;
    let text = String::from_utf8_lossy(&out).to_string();
    let head = text.split("\r\n\r\n").next().unwrap_or_default();
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let queue = head
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("server-timing:"))
        .and_then(|l| l.split("queue;dur=").nth(1))
        .and_then(|v| v.split(',').next())
        .and_then(|v| v.trim().parse::<f64>().ok());
    Some((status, queue))
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let i = ((p / 100.0) * (sorted.len() as f64 - 1.0)).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

#[derive(Default)]
struct Route {
    ms: Vec<f64>,
    statuses: std::collections::BTreeMap<String, usize>,
}

fn scan_body(path: &str) -> String {
    format!(
        r#"{{"id":1,"method":"scan","params":{{"path":{}}}}}"#,
        serde_json::Value::String(path.into())
    )
}

fn mixed(o: &Opts) -> i32 {
    let next = AtomicUsize::new(0);
    let routes: Mutex<std::collections::BTreeMap<&'static str, Route>> = Default::default();
    let body = scan_body(&o.scan_path);
    let started = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..o.clients {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= o.requests {
                        break;
                    }
                    let (route, method, path, b) = match i % 10 {
                        0..=4 => ("/v1/version", "GET", "/v1/version", ""),
                        5 | 6 => ("/healthz", "GET", "/healthz", ""),
                        _ => ("/v1 scan", "POST", "/v1", body.as_str()),
                    };
                    let t0 = Instant::now();
                    let st = exchange(&o.addr, method, path, o.token.as_deref(), b);
                    let ms = t0.elapsed().as_secs_f64() * 1e3;
                    let mut r = routes.lock().unwrap();
                    let e = r.entry(route).or_default();
                    e.ms.push(ms);
                    *e.statuses
                        .entry(st.map_or("no-answer".into(), |c| c.to_string()))
                        .or_default() += 1;
                }
            });
        }
    });
    let wall = started.elapsed().as_secs_f64();
    let mut routes = routes.into_inner().unwrap();
    let mut failed = false;
    let mut md = format!(
        "### Load: {} requests from {} clients in {wall:.1}s\n\n| Route | Requests | p50 ms | p99 ms | max ms | Statuses |\n|---|---|---|---|---|---|\n",
        o.requests, o.clients
    );
    let mut json = serde_json::Map::new();
    for (name, r) in routes.iter_mut() {
        r.ms.sort_by(|a, b| a.total_cmp(b));
        let (p50, p99, max) = (
            percentile(&r.ms, 50.0),
            percentile(&r.ms, 99.0),
            r.ms.last().copied().unwrap_or(0.0),
        );
        md.push_str(&format!(
            "| {name} | {} | {p50:.1} | {p99:.1} | {max:.1} | {:?} |\n",
            r.ms.len(),
            r.statuses
        ));
        json.insert(
            name.to_string(),
            serde_json::json!({"requests": r.ms.len(), "p50_ms": p50, "p99_ms": p99, "max_ms": max, "statuses": r.statuses}),
        );
        if max > o.starve_secs as f64 * 1e3 {
            md.push_str(&format!(
                "\n**FAIL**: a {name} request waited {max:.0} ms (limit {} s).\n",
                o.starve_secs
            ));
            failed = true;
        }
        if r.statuses.contains_key("no-answer") {
            md.push_str(&format!("\n**FAIL**: {name} requests got no answer.\n"));
            failed = true;
        }
    }
    if let Some(v) = json.get("/v1/version") {
        let p99 = v["p99_ms"].as_f64().unwrap_or(f64::NAN);
        md.push_str(&format!(
            "\n`/v1/version` p99 {p99:.1} ms against a {:.0} ms target: {}\n",
            o.version_p99_ms,
            if p99 <= o.version_p99_ms {
                "met"
            } else {
                "MISSED (reported; shared runners are not dedicated hardware)"
            }
        ));
    }
    println!("{md}");
    let out = serde_json::json!({"mode": "mixed", "requests": o.requests, "clients": o.clients, "wall_secs": wall, "routes": json, "failed": failed});
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
    if let Some(p) = &o.json_out {
        std::fs::write(p, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    }
    i32::from(failed)
}

/// Scans sent one at a time `n` times with `token`: (latency ms, queue ms).
fn one_by_one(
    o: &Opts,
    token: Option<&str>,
    n: usize,
    stop: Option<&std::sync::atomic::AtomicBool>,
) -> (Vec<f64>, Vec<f64>) {
    let body = scan_body(&o.scan_path);
    let (mut lat, mut queue) = (Vec::new(), Vec::new());
    for _ in 0..n {
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            break;
        }
        let t0 = Instant::now();
        let r = exchange_timed(&o.addr, "POST", "/v1", token, &body);
        lat.push(t0.elapsed().as_secs_f64() * 1e3);
        if let Some((_, Some(q))) = r {
            queue.push(q);
        }
    }
    lat.sort_by(|a, b| a.total_cmp(b));
    queue.sort_by(|a, b| a.total_cmp(b));
    (lat, queue)
}

fn fairness(o: &Opts) -> i32 {
    let n = 100;
    let (alone, _) = one_by_one(o, o.other_token.as_deref(), n, None);
    let service = percentile(&alone, 99.0);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let a_waits: Mutex<Vec<f64>> = Mutex::new(Vec::new());
    let body = scan_body(&o.scan_path);
    let (b_lat, b_wait) = std::thread::scope(|s| {
        // Ten flooding clients for tenant A against B's one.
        for _ in 0..10 {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    if let Some((_, Some(q))) =
                        exchange_timed(&o.addr, "POST", "/v1", o.token.as_deref(), &body)
                    {
                        a_waits.lock().unwrap().push(q);
                    }
                }
            });
        }
        std::thread::sleep(Duration::from_millis(500));
        let r = one_by_one(o, o.other_token.as_deref(), n, None);
        stop.store(true, Ordering::Relaxed);
        r
    });
    let mut a_waits = a_waits.into_inner().unwrap();
    a_waits.sort_by(|a, b| a.total_cmp(b));
    let (b99, a99, bl99) = (
        percentile(&b_wait, 99.0),
        percentile(&a_waits, 99.0),
        percentile(&b_lat, 99.0),
    );
    let met = b99 <= 2.0 * service;
    println!(
        "### Fairness\n\nOne scan alone: p99 {service:.1} ms. With tenant A flooding (10 clients): tenant B p99 queue wait {b99:.1} ms (target ≤ 2 × {service:.1} = {:.1} ms): {}; tenant B p99 latency {bl99:.1} ms; tenant A p99 queue wait {a99:.1} ms.\n",
        2.0 * service,
        if met { "met" } else { "MISSED" }
    );
    let out = serde_json::json!({"mode": "fairness", "service_p99_ms": service, "b_queue_p99_ms": b99, "b_latency_p99_ms": bl99, "a_queue_p99_ms": a99, "b_samples": b_wait.len(), "met": met});
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
    if let Some(p) = &o.json_out {
        std::fs::write(p, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    }
    i32::from(!met || b_wait.is_empty())
}

fn main() {
    let o = opts();
    std::process::exit(if o.fairness { fairness(&o) } else { mixed(&o) });
}
