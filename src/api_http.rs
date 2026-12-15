//! HTTP transport for the verification API.
//!
//! `codeproof api --listen 127.0.0.1:8787` serves the same requests and
//! responses as the JSON Lines transport, one per HTTP call:
//!
//! ```text
//! POST /v1        {"id": 1, "method": "gate", "params": {...}}   → ApiResponse
//! GET  /v1/version                                                → version result
//! ```
//!
//! A request can name any file the server can read, and with
//! `--allow-exec` run repository commands, so the transport is locked
//! down:
//!
//! - It binds to loopback unless `--allow-remote` is given. A non-loopback
//!   address also requires a bearer token and a `--root`.
//! - With a token (from the environment variable named by `--token-env`),
//!   every request must carry `Authorization: Bearer <token>`. The
//!   comparison takes constant time.
//! - With `--root`, every path in the request params must resolve inside
//!   it; symlinks and `..` cannot escape.
//! - Browsers are kept out. Requests with an `Origin` header are refused,
//!   `POST` requires `Content-Type: application/json` (which forces a CORS
//!   preflight this server never answers), and the `Host` header must name
//!   a loopback host when no token is set, which defeats DNS rebinding.
//! - Bodies are capped at 1 MiB and headers at 16 KiB. `Content-Length` is
//!   required (no chunked uploads), and a client that has not sent its
//!   whole request 30 seconds after connecting is cut off, however slowly
//!   it trickles bytes. Connections are served concurrently, at most 32 at
//!   a time; beyond that a client is answered 503 at once.

use crate::api::{self, API_VERSION, ApiConfig, ApiError, ApiRequest, ApiResponse};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const MAX_BODY: usize = 1 << 20;
const MAX_HEADERS: usize = 16 << 10;
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CONNECTIONS: usize = 32;

/// Reads from a stream until an absolute deadline, whatever the pace of
/// the peer: each read waits at most for the time that is left.
struct DeadlineReader<'a> {
    stream: &'a TcpStream,
    deadline: Instant,
}

impl Read for DeadlineReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "request deadline passed",
            ));
        }
        self.stream.set_read_timeout(Some(left))?;
        (&mut &*self.stream).read(buf)
    }
}

/// Request params that name files.
const PATH_KEYS: &[&str] = &[
    "path",
    "config",
    "report",
    "reports",
    "policy",
    "approval",
    "approver_key",
    "repo_root",
    "evidence_key",
];

#[derive(Debug, Clone, Default)]
pub struct HttpConfig {
    pub api: ApiConfig,
    /// Required bearer token, if any.
    pub token: Option<String>,
    /// Every path in a request must resolve inside this directory.
    pub root: Option<PathBuf>,
    pub allow_remote: bool,
}

/// Checks the listen address against the configuration before binding.
pub fn check_bind(addr: &SocketAddr, cfg: &HttpConfig) -> Result<()> {
    if addr.ip().is_loopback() {
        return Ok(());
    }
    if !cfg.allow_remote {
        bail!("{addr} is not a loopback address; pass --allow-remote to listen on it");
    }
    if cfg.token.is_none() {
        bail!("listening on {addr} needs a bearer token (--token-env)");
    }
    if cfg.root.is_none() {
        bail!("listening on {addr} needs --root to confine the paths requests may name");
    }
    Ok(())
}

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// `Err((status, message))` for a request that cannot be read.
fn read_request(
    stream: &TcpStream,
    deadline: Instant,
) -> std::result::Result<Request, (u16, String)> {
    let mut reader =
        BufReader::new(DeadlineReader { stream, deadline }.take((MAX_HEADERS + MAX_BODY) as u64));
    let mut head = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = reader
            .read_until(b'\n', &mut line)
            .map_err(|e| (408, format!("read failed: {e}")))?;
        if n == 0 {
            return Err((400, "connection closed before the headers ended".into()));
        }
        head.extend_from_slice(&line);
        if head.len() > MAX_HEADERS {
            return Err((431, "headers too large".into()));
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    let head = String::from_utf8(head).map_err(|_| (400, "headers are not UTF-8".into()))?;
    let mut lines = head.lines();
    let start = lines.next().unwrap_or_default();
    let mut parts = start.split_whitespace();
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err((400, "malformed request line".into()));
    };
    if !version.starts_with("HTTP/1.") {
        return Err((505, "only HTTP/1.x is supported".into()));
    }
    let mut headers = Vec::new();
    for l in lines {
        if l.is_empty() {
            continue;
        }
        let Some((k, v)) = l.split_once(':') else {
            return Err((400, "malformed header".into()));
        };
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }
    let mut req = Request {
        method: method.to_string(),
        target: target.to_string(),
        headers,
        body: Vec::new(),
    };
    if req
        .header("transfer-encoding")
        .is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
    {
        return Err((
            411,
            "chunked bodies are not accepted; send Content-Length".into(),
        ));
    }
    let len = match req.header("content-length") {
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| (400, "bad Content-Length".to_string()))?,
        None if req.method == "POST" => return Err((411, "Content-Length is required".into())),
        None => 0,
    };
    if len > MAX_BODY {
        return Err((413, format!("body larger than {MAX_BODY} bytes")));
    }
    req.body = vec![0; len];
    reader
        .read_exact(&mut req.body)
        .map_err(|e| (400, format!("body shorter than Content-Length: {e}")))?;
    Ok(req)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn loopback_host(host: &str) -> bool {
    let name = if let Some(v6) = host.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    name.eq_ignore_ascii_case("localhost")
        || name == "::1"
        || name
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Rewrites every path param to its resolved form inside `root`.
fn confine(params: &mut Value, root: &std::path::Path) -> Result<()> {
    let Some(obj) = params.as_object_mut() else {
        return Ok(());
    };
    for key in PATH_KEYS {
        let Some(v) = obj.get_mut(*key) else { continue };
        let fix = |s: &str| -> Result<Value> {
            Ok(Value::String(
                crate::mcp::resolve_allowed_path(root, s)?
                    .to_string_lossy()
                    .into_owned(),
            ))
        };
        match v {
            Value::String(s) => *v = fix(s)?,
            Value::Array(items) => {
                for it in items.iter_mut() {
                    if let Value::String(s) = it {
                        *it = fix(s)?;
                    }
                }
            }
            Value::Null => {}
            _ => bail!("`{key}` must be a path string"),
        }
    }
    Ok(())
}

fn error_response(id: Value, code: &'static str, message: String) -> ApiResponse {
    ApiResponse {
        id,
        api_version: API_VERSION,
        ok: false,
        result: None,
        error: Some(ApiError { code, message }),
    }
}

/// Status and JSON body for one request.
fn respond(req: &Request, cfg: &HttpConfig) -> (u16, Value) {
    let err = |status: u16, code: &'static str, msg: &str| {
        (
            status,
            serde_json::to_value(error_response(Value::Null, code, msg.to_string()))
                .unwrap_or(Value::Null),
        )
    };
    if req.header("origin").is_some() {
        return err(
            403,
            "forbidden",
            "browser requests (Origin header) are refused",
        );
    }
    match &cfg.token {
        Some(token) => {
            let given = req
                .header("authorization")
                .and_then(|v| v.strip_prefix("Bearer "))
                .unwrap_or_default();
            if !constant_time_eq(given.as_bytes(), token.as_bytes()) {
                return err(401, "unauthorized", "missing or wrong bearer token");
            }
        }
        None => {
            if !req.header("host").is_some_and(loopback_host) {
                return err(
                    403,
                    "forbidden",
                    "without a token the Host header must name a loopback host",
                );
            }
        }
    }
    let path = req.target.split('?').next().unwrap_or_default();
    match (req.method.as_str(), path) {
        ("GET", "/v1/version") => {
            let r = api::handle(
                &ApiRequest {
                    id: Value::Null,
                    method: "version".into(),
                    params: Value::Null,
                },
                &cfg.api,
            );
            (200, serde_json::to_value(r).unwrap_or(Value::Null))
        }
        ("POST", "/v1") => {
            let json_type = req
                .header("content-type")
                .and_then(|v| v.split(';').next())
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
            if !json_type {
                return err(
                    415,
                    "invalid_request",
                    "Content-Type must be application/json",
                );
            }
            let mut parsed: ApiRequest = match serde_json::from_slice(&req.body) {
                Ok(r) => r,
                Err(e) => {
                    return err(
                        400,
                        "invalid_request",
                        &format!("request is not valid JSON: {e}"),
                    );
                }
            };
            if let Some(root) = &cfg.root
                && let Err(e) = confine(&mut parsed.params, root)
            {
                return (
                    403,
                    serde_json::to_value(error_response(
                        parsed.id.clone(),
                        "forbidden",
                        format!("{e:#}"),
                    ))
                    .unwrap_or(Value::Null),
                );
            }
            let r = api::handle(&parsed, &cfg.api);
            // API-level failures are still a well-formed exchange.
            (200, serde_json::to_value(r).unwrap_or(Value::Null))
        }
        (_, "/v1" | "/v1/version") => err(405, "invalid_request", "method not allowed"),
        _ => err(
            404,
            "invalid_request",
            "not found; POST /v1 or GET /v1/version",
        ),
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        505 => "HTTP Version Not Supported",
        _ => "Error",
    }
}

fn handle_connection(mut stream: TcpStream, cfg: &HttpConfig) -> Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let deadline = Instant::now() + IO_TIMEOUT;
    let (status, body) = match read_request(&stream, deadline) {
        Ok(req) => respond(&req, cfg),
        Err((status, msg)) => (
            status,
            serde_json::to_value(error_response(Value::Null, "invalid_request", msg))?,
        ),
    };
    let body = serde_json::to_vec(&body)?;
    write!(
        stream,
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        reason(status),
        body.len()
    )?;
    stream.write_all(&body)?;
    stream.flush()?;
    Ok(())
}

fn busy(mut stream: TcpStream) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let body = br#"{"error":{"code":"busy","message":"too many concurrent connections"}}"#;
    let _ = write!(
        stream,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nRetry-After: 1\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
}

/// Serves requests on `listener`, each connection on its own thread (at
/// most [`MAX_CONNECTIONS`] at once), so one slow client cannot hold up
/// the others. Stops after `max_requests` connections when given (used by
/// tests), once those connections are answered.
pub fn serve(listener: TcpListener, cfg: &HttpConfig, max_requests: Option<usize>) -> Result<()> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let addr = listener.local_addr()?;
    check_bind(&addr, cfg)?;
    let active = Arc::new(AtomicUsize::new(0));
    std::thread::scope(|scope| {
        for (i, conn) in listener.incoming().enumerate() {
            match conn {
                Ok(stream) => {
                    if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                        active.fetch_sub(1, Ordering::SeqCst);
                        busy(stream);
                    } else {
                        let active = Arc::clone(&active);
                        // Requests run the analyzers: give each connection
                        // the analysis stack, not the 2 MB thread default.
                        let spawned = std::thread::Builder::new()
                            .stack_size(crate::analyzer::ANALYSIS_STACK)
                            .spawn_scoped(scope, move || {
                                let outcome =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        handle_connection(stream, cfg)
                                    }));
                                match outcome {
                                    Ok(Err(e)) => eprintln!("api: {e:#}"),
                                    Err(_) => eprintln!("api: a request handler panicked"),
                                    Ok(Ok(())) => {}
                                }
                                active.fetch_sub(1, Ordering::SeqCst);
                            });
                        if let Err(e) = spawned {
                            eprintln!("api: cannot start a connection thread: {e}");
                        }
                    }
                }
                Err(e) => eprintln!("api: accept failed: {e}"),
            }
            if max_requests.is_some_and(|m| i + 1 >= m) {
                break;
            }
        }
    });
    Ok(())
}

/// Binds `addr` after checking it against the configuration.
pub fn bind(addr: &str, cfg: &HttpConfig) -> Result<TcpListener> {
    let sock: SocketAddr = addr
        .parse()
        .with_context(|| format!("--listen expects IP:PORT, got {addr:?}"))?;
    check_bind(&sock, cfg)?;
    TcpListener::bind(sock).with_context(|| format!("cannot listen on {sock}"))
}
