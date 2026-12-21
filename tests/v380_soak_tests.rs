//! v0.38: the HTTP service soak test (CP-66, a 0.25 leftover).
//!
//! One test per binary on purpose: it counts the process's threads and open
//! file descriptors before and after the soak, and other tests running in
//! parallel in the same process would disturb those counts.
//!
//! The normal suite sends 1,000 mixed requests (`CODEPROOF_SOAK_REQUESTS`
//! raises that; the nightly load workflow runs a longer soak).

use codeproof::api_http::{self, HttpConfig, Limits};
use serde_json::json;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How a connection ended, from the client's side.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// A complete HTTP response with this status.
    Status(u16),
    /// The server closed (or reset) the connection without a response.
    Closed,
    /// Nothing within the client's timeout: the server hung.
    Hung,
}

/// The request kinds of the mix, in the order index % KINDS picks them.
const KINDS: usize = 12;

fn kind_name(k: usize) -> &'static str {
    [
        "healthz",
        "version",
        "scan",
        "garbage-request-line",
        "malformed-json",
        "oversized-body-claim",
        "oversized-headers",
        "partial-body-then-eof",
        "slow-trickle",
        "unknown-route",
        "connect-and-close",
        "bad-http-version",
    ][k]
}

/// What each kind must get. Malformed input may be answered with its 4xx/5xx
/// status or, where the server stops reading early, with a closed
/// connection; it must never hang, and valid requests must always succeed.
fn acceptable(k: usize, o: &Outcome) -> bool {
    use Outcome::*;
    match k {
        0..=2 | 8 => *o == Status(200),
        3 => matches!(o, Status(400) | Closed),
        4 => matches!(o, Status(200 | 400)), // a JSON-RPC parse error, or 400
        5 => matches!(o, Status(413) | Closed),
        6 => matches!(o, Status(431) | Closed),
        7 => matches!(o, Status(400) | Closed),
        9 => *o == Status(404),
        10 => *o == Closed || matches!(o, Status(400 | 408)),
        11 => matches!(o, Status(505) | Closed),
        _ => false,
    }
}

fn read_outcome(mut s: TcpStream) -> Outcome {
    // macOS refuses socket options (EINVAL) on a connection the server has
    // already closed and reset; reading such a connection returns at once,
    // so the timeout is not needed there.
    let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
    let mut buf = Vec::new();
    match s.read_to_end(&mut buf) {
        Ok(_) => {}
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            return Outcome::Hung;
        }
        // A reset after the server answered and closed: keep what arrived.
        Err(_) => {}
    }
    if buf.is_empty() {
        return Outcome::Closed;
    }
    let text = String::from_utf8_lossy(&buf);
    let status = text
        .strip_prefix("HTTP/1.1 ")
        .and_then(|r| r.get(..3))
        .and_then(|c| c.parse().ok());
    match status {
        Some(code) => Outcome::Status(code),
        None => Outcome::Closed,
    }
}

fn scan_body(dir: &std::path::Path) -> String {
    json!({"id": 1, "method": "scan", "params": {"path": dir}}).to_string()
}

fn post(body: &str) -> String {
    format!(
        "POST /v1 HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// Sends request number `i` of the mix and returns how it ended.
fn send(addr: &str, i: usize, project: &std::path::Path) -> Outcome {
    let k = i % KINDS;
    let mut s = TcpStream::connect(addr).unwrap();
    // Writes may fail once the server has answered and closed (oversized
    // input): that is a clean close, judged by what can still be read.
    let _ = match k {
        0 => s.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        1 => s.write_all(b"GET /v1/version HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        2 => s.write_all(post(&scan_body(project)).as_bytes()),
        3 => s.write_all(b"HELLO\r\n\r\n"),
        4 => s.write_all(post("{\"id\": 1, \"method\": \"scan\", \"params\": {").as_bytes()),
        5 => s.write_all(
            b"POST /v1 HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5000000\r\n\r\n{\"id\":1}",
        ),
        6 => {
            let mut req = String::from("GET /healthz HTTP/1.1\r\nHost: localhost\r\n");
            for n in 0..400 {
                req.push_str(&format!("X-Pad-{n}: {}\r\n", "a".repeat(60)));
            }
            req.push_str("\r\n");
            s.write_all(req.as_bytes())
        }
        7 => s
            .write_all(
                b"POST /v1 HTTP/1.1\r\nHost: localhost\r\nContent-Length: 100\r\n\r\n{\"id\"",
            )
            .and_then(|_| s.shutdown(Shutdown::Write)),
        8 => {
            let mut r = Ok(());
            for b in b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n" {
                r = r.and_then(|_| s.write_all(&[*b]));
                std::thread::sleep(Duration::from_millis(1));
            }
            r
        }
        9 => s.write_all(b"GET /nope HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        10 => s.shutdown(Shutdown::Both),
        11 => s.write_all(b"GET /healthz HTTP/2.0\r\nHost: localhost\r\n\r\n"),
        _ => unreachable!(),
    };
    read_outcome(s)
}

#[cfg(target_os = "linux")]
fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").unwrap().count()
}
#[cfg(target_os = "linux")]
fn open_fds() -> usize {
    std::fs::read_dir("/proc/self/fd").unwrap().count()
}
#[cfg(target_os = "linux")]
fn rss_bytes() -> u64 {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: u64 = statm.split_whitespace().nth(1).unwrap().parse().unwrap();
    // SAFETY: sysconf has no preconditions.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    pages * page
}

/// Waits until `f` holds or `limit` passes; returns whether it held.
fn eventually(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if f() {
            return true;
        }
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// @req(CP-66)
#[test]
fn a_thousand_mixed_requests_leak_nothing_and_the_server_still_answers() {
    let requests: usize = std::env::var("CODEPROOF_SOAK_REQUESTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1000);
    let clients = 16;
    let project = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join("test_a.py"),
        "def test_a():\n    assert 1 + 1 == 2\n",
    )
    .unwrap();
    let cfg = HttpConfig {
        root: Some(project.path().to_path_buf()),
        limits: Limits {
            max_connections: 128,
            per_ip: 128,
            workers: 2,
            queue: 64,
        },
        analysis_timeout: Some(Duration::from_secs(60)),
        ..HttpConfig::default()
    };
    #[cfg(target_os = "linux")]
    let threads_pre = threads();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    // A warm-up request, the soak, and one final request.
    let total = requests + 2;
    let server = std::thread::spawn(move || api_http::serve(listener, &cfg, Some(total)));

    // Warm up: the workers exist and the first scan has run, so the
    // baseline counts include everything that is meant to stay.
    assert_eq!(send(&addr, 2, project.path()), Outcome::Status(200));
    #[cfg(target_os = "linux")]
    let (threads0, fds0, rss0) = {
        // The server thread and its two workers stay; the warm-up's
        // connection thread ends.
        assert!(eventually(Duration::from_secs(5), || threads() <= threads_pre + 3));
        (threads(), open_fds(), rss_bytes())
    };

    let started = Instant::now();
    let next = Arc::new(AtomicUsize::new(0));
    let failures = Arc::new(Mutex::new(Vec::new()));
    let tally = Arc::new(Mutex::new(
        std::collections::BTreeMap::<String, usize>::new(),
    ));
    let handles: Vec<_> = (0..clients)
        .map(|_| {
            let (next, failures, tally) = (next.clone(), failures.clone(), tally.clone());
            let (addr, dir) = (addr.clone(), project.path().to_path_buf());
            std::thread::spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= requests {
                        break;
                    }
                    let o = send(&addr, i, &dir);
                    *tally
                        .lock()
                        .unwrap()
                        .entry(format!("{} -> {o:?}", kind_name(i % KINDS)))
                        .or_default() += 1;
                    if !acceptable(i % KINDS, &o) {
                        failures
                            .lock()
                            .unwrap()
                            .push(format!("#{i} {}: {o:?}", kind_name(i % KINDS)));
                    }
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let elapsed = started.elapsed();
    let tally = tally.lock().unwrap();
    eprintln!("soak: {requests} requests in {elapsed:?}: {tally:#?}");
    let failures = failures.lock().unwrap();
    assert!(failures.is_empty(), "unacceptable outcomes: {failures:#?}");
    assert_eq!(
        tally.values().sum::<usize>(),
        requests,
        "every request got a response or a clean close"
    );
    for k in 0..KINDS {
        assert!(
            tally
                .keys()
                .any(|key| key.starts_with(&format!("{} ->", kind_name(k)))),
            "kind {} was not exercised",
            kind_name(k)
        );
    }

    #[cfg(target_os = "linux")]
    {
        // Connection threads end once their connection is answered; give
        // the last ones a moment.
        let settled = eventually(Duration::from_secs(10), || {
            threads() <= threads0 + 1 && open_fds() <= fds0 + 2
        });
        assert!(
            settled,
            "threads {} -> {}, open fds {} -> {}: the server leaks",
            threads0,
            threads(),
            fds0,
            open_fds()
        );
        let grown = rss_bytes().saturating_sub(rss0);
        assert!(
            grown < 128 << 20,
            "resident memory grew {} MiB over the soak",
            grown >> 20
        );
    }

    // Still serving: a valid scan at the end returns the project's test.
    let (status, body) = {
        let mut s = TcpStream::connect(&addr).unwrap();
        s.write_all(post(&scan_body(project.path())).as_bytes())
            .unwrap();
        let mut out = String::new();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        s.read_to_string(&mut out).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap();
        (
            head.split_whitespace().nth(1).unwrap().to_string(),
            body.to_string(),
        )
    };
    assert_eq!(status, "200", "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(v["error"].is_null(), "{v}");
    assert!(body.contains("test_a"), "{body}");

    // The server stops after its last connection and every thread it
    // started has ended (`serve` joins them).
    let done = eventually(Duration::from_secs(30), || server.is_finished());
    assert!(done, "the server did not stop after its last request");
    server.join().unwrap().unwrap();
    #[cfg(target_os = "linux")]
    assert!(
        eventually(Duration::from_secs(5), || threads() <= threads_pre),
        "server threads outlived serve(): {} (were {threads_pre} before it started)",
        threads()
    );
}
