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
//!   it trickles bytes.
//!
//! Serving many teams (0.32):
//!
//! - Connections are read on small threads, at most `max_connections` at a
//!   time and `per_ip` from one address; beyond either a client is answered
//!   503 at once. `GET /healthz`, `GET /readyz`, `GET /metrics` and
//!   `GET /v1/version` are answered on that thread.
//! - `POST /v1` runs on a fixed pool of `workers` analysis threads behind a
//!   queue of `queue` requests. A full queue is answered 503, never waited
//!   on, so a burst cannot pile up unbounded work.
//! - Tenants (`--tenants tenants.toml`) each have their own token, a request
//!   rate (token bucket; 429 with `Retry-After`) and a cap on requests in
//!   flight (429). Tokens are compared in constant time against every
//!   tenant, so the time taken does not say which tenant was close.
//! - `/healthz` and `/readyz` need no token (they carry no data); `/metrics`
//!   (Prometheus text) needs one when tokens are configured.
//! - mTLS and OIDC are not built in: terminate them at a proxy in front.

use crate::api::{self, API_VERSION, ApiConfig, ApiError, ApiRequest, ApiResponse};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::IpAddr;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

const MAX_BODY: usize = 1 << 20;
const MAX_HEADERS: usize = 16 << 10;
const IO_TIMEOUT: Duration = Duration::from_secs(30);
/// Threads at once that answer rejected connections (each waits at most
/// 50 ms for the client's request before closing).
const MAX_REJECTING: usize = 64;

/// Stack for threads that only read requests and answer cheap routes.
const READER_STACK: usize = 512 << 10;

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

/// One caller of a shared server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tenant {
    pub name: String,
    pub token: String,
    /// Requests per minute (token bucket; a burst of this size is allowed).
    pub rate_per_minute: u32,
    /// Requests of this tenant being analysed or queued at once.
    pub max_in_flight: usize,
}

/// Capacity of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Connections being read or answered at once.
    pub max_connections: usize,
    /// Connections from one client address at once.
    pub per_ip: usize,
    /// Analysis threads.
    pub workers: usize,
    /// Analysis requests waiting for a worker.
    pub queue: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_connections: 256,
            per_ip: 64,
            workers: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(1, 32),
            queue: 64,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct HttpConfig {
    pub api: ApiConfig,
    /// Required bearer token, if any.
    pub token: Option<String>,
    /// Every path in a request must resolve inside this directory.
    pub root: Option<PathBuf>,
    pub allow_remote: bool,
    /// Named callers, each with its own token and limits. With tenants,
    /// every request outside the probes must carry one of their tokens.
    pub tenants: Vec<Tenant>,
    pub limits: Limits,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TenantsFile {
    #[serde(default)]
    tenant: Vec<TenantEntry>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TenantEntry {
    name: String,
    token_env: String,
    #[serde(default = "default_rate")]
    rate_per_minute: u32,
    #[serde(default = "default_in_flight")]
    max_in_flight: usize,
}

fn default_rate() -> u32 {
    120
}

fn default_in_flight() -> usize {
    4
}

/// Reads a tenants file:
///
/// ```toml
/// [[tenant]]
/// name = "payments"
/// token_env = "CP_TOKEN_PAYMENTS"   # the token itself stays in the environment
/// rate_per_minute = 120
/// max_in_flight = 4
/// ```
pub fn load_tenants(path: &Path) -> Result<Vec<Tenant>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let file: TenantsFile = toml::from_str(&raw)
        .with_context(|| format!("{} is not a tenants file", path.display()))?;
    tenants_from(file.tenant, |var| std::env::var(var).ok())
}

fn tenants_from(
    entries: Vec<TenantEntry>,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Vec<Tenant>> {
    if entries.is_empty() {
        bail!("the tenants file names no [[tenant]]");
    }
    let mut out: Vec<Tenant> = Vec::new();
    for e in entries {
        if e.name.is_empty()
            || !e
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        {
            bail!(
                "tenant name {:?} must be letters, digits, `-`, `_` or `.`",
                e.name
            );
        }
        if out.iter().any(|t| t.name == e.name) {
            bail!("tenant {} is named twice", e.name);
        }
        if e.rate_per_minute == 0 || e.max_in_flight == 0 {
            bail!(
                "tenant {}: rate_per_minute and max_in_flight must be at least 1",
                e.name
            );
        }
        let token = env(&e.token_env).with_context(|| {
            format!(
                "tenant {}: environment variable {} is not set",
                e.name, e.token_env
            )
        })?;
        if token.len() < 16 {
            bail!(
                "tenant {}: the token in {} is shorter than 16 characters",
                e.name,
                e.token_env
            );
        }
        if out.iter().any(|t| t.token == token) {
            bail!("tenant {} shares a token with another tenant", e.name);
        }
        out.push(Tenant {
            name: e.name,
            token,
            rate_per_minute: e.rate_per_minute,
            max_in_flight: e.max_in_flight,
        });
    }
    Ok(out)
}

/// Checks the listen address against the configuration before binding.
pub fn check_bind(addr: &SocketAddr, cfg: &HttpConfig) -> Result<()> {
    if addr.ip().is_loopback() {
        return Ok(());
    }
    if !cfg.allow_remote {
        bail!("{addr} is not a loopback address; pass --allow-remote to listen on it");
    }
    if cfg.token.is_none() && cfg.tenants.is_empty() {
        bail!("listening on {addr} needs a bearer token (--token-env or --tenants)");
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

/// Compares digests, so neither the contents nor the length of the
/// expected token shows in the time taken.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    use sha2::{Digest, Sha256};
    let (x, y) = (Sha256::digest(a), Sha256::digest(b));
    x.iter()
        .zip(y.iter())
        .fold(0u8, |acc, (p, q)| acc | (p ^ q))
        == 0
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

/// Who sent a request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Caller {
    /// No token is configured.
    Anonymous,
    /// The single `--token-env` token.
    Token,
    Tenant(usize),
}

struct Bucket {
    tokens: f64,
    last: Instant,
}

/// One analysis request handed to a worker.
struct Job {
    request: ApiRequest,
    reply: std::sync::mpsc::Sender<ApiResponse>,
}

/// State shared by every connection.
struct Shared {
    buckets: Mutex<Vec<Bucket>>,
    in_flight: Vec<AtomicUsize>,
    per_ip: Mutex<HashMap<IpAddr, usize>>,
    connections: AtomicUsize,
    queued: AtomicUsize,
    busy_workers: AtomicUsize,
    live_workers: AtomicUsize,
    /// Threads answering rejected connections.
    rejecting: AtomicUsize,
    counters: Mutex<BTreeMap<String, u64>>,
    seconds: Mutex<BTreeMap<String, (f64, u64)>>,
}

impl Shared {
    fn new(cfg: &HttpConfig) -> Self {
        let now = Instant::now();
        Shared {
            buckets: Mutex::new(
                cfg.tenants
                    .iter()
                    .map(|t| Bucket {
                        tokens: f64::from(t.rate_per_minute),
                        last: now,
                    })
                    .collect(),
            ),
            in_flight: cfg.tenants.iter().map(|_| AtomicUsize::new(0)).collect(),
            per_ip: Mutex::new(HashMap::new()),
            connections: AtomicUsize::new(0),
            queued: AtomicUsize::new(0),
            busy_workers: AtomicUsize::new(0),
            live_workers: AtomicUsize::new(0),
            rejecting: AtomicUsize::new(0),
            counters: Mutex::new(BTreeMap::new()),
            seconds: Mutex::new(BTreeMap::new()),
        }
    }

    fn count(&self, key: String) {
        *self
            .counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key)
            .or_insert(0) += 1;
    }

    /// Takes one request from the tenant's bucket, or says how many whole
    /// seconds until one is available.
    fn take(&self, tenant: usize, rate_per_minute: u32) -> std::result::Result<(), u64> {
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        let b = &mut buckets[tenant];
        let now = Instant::now();
        let cap = f64::from(rate_per_minute);
        let per_sec = cap / 60.0;
        b.tokens = (b.tokens + now.duration_since(b.last).as_secs_f64() * per_sec).min(cap);
        b.last = now;
        if b.tokens >= 1.0 {
            b.tokens -= 1.0;
            Ok(())
        } else {
            Err(((1.0 - b.tokens) / per_sec).ceil().max(1.0) as u64)
        }
    }

    fn metrics(&self, cfg: &HttpConfig) -> String {
        let mut out = String::new();
        out.push_str("# HELP codeproof_api_requests_total Requests answered, by route, status and tenant.\n# TYPE codeproof_api_requests_total counter\n");
        for (k, v) in self
            .counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            out.push_str(&format!("codeproof_api_requests_total{{{k}}} {v}\n"));
        }
        out.push_str("# HELP codeproof_api_request_seconds Time to answer analysis requests, by tenant.\n# TYPE codeproof_api_request_seconds summary\n");
        for (k, (sum, n)) in self
            .seconds
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            out.push_str(&format!(
                "codeproof_api_request_seconds_sum{{{k}}} {sum:.6}\ncodeproof_api_request_seconds_count{{{k}}} {n}\n"
            ));
        }
        let gauge = |out: &mut String, name: &str, help: &str, v: usize| {
            out.push_str(&format!(
                "# HELP {name} {help}\n# TYPE {name} gauge\n{name} {v}\n"
            ));
        };
        gauge(
            &mut out,
            "codeproof_api_connections",
            "Connections open now.",
            self.connections.load(Ordering::SeqCst),
        );
        gauge(
            &mut out,
            "codeproof_api_queue_depth",
            "Analysis requests waiting for a worker.",
            self.queued.load(Ordering::SeqCst),
        );
        gauge(
            &mut out,
            "codeproof_api_queue_capacity",
            "Analysis requests that may wait.",
            cfg.limits.queue,
        );
        gauge(
            &mut out,
            "codeproof_api_workers_busy",
            "Workers analysing now.",
            self.busy_workers.load(Ordering::SeqCst),
        );
        gauge(
            &mut out,
            "codeproof_api_workers",
            "Workers running.",
            self.live_workers.load(Ordering::SeqCst),
        );
        if !cfg.tenants.is_empty() {
            out.push_str("# HELP codeproof_api_tenant_in_flight Requests of a tenant being analysed or queued.\n# TYPE codeproof_api_tenant_in_flight gauge\n");
            for (t, n) in cfg.tenants.iter().zip(&self.in_flight) {
                out.push_str(&format!(
                    "codeproof_api_tenant_in_flight{{tenant=\"{}\"}} {}\n",
                    t.name,
                    n.load(Ordering::SeqCst)
                ));
            }
        }
        out
    }
}

/// A response: status, body, content type and extra headers.
struct Reply {
    status: u16,
    body: Vec<u8>,
    content_type: &'static str,
    headers: Vec<(&'static str, String)>,
}

impl Reply {
    fn json(status: u16, v: &Value) -> Self {
        Reply {
            status,
            body: serde_json::to_vec(v).unwrap_or_default(),
            content_type: "application/json",
            headers: vec![],
        }
    }

    fn error(status: u16, code: &'static str, msg: &str) -> Self {
        Self::json(
            status,
            &serde_json::to_value(error_response(Value::Null, code, msg.to_string()))
                .unwrap_or(Value::Null),
        )
    }
}

fn authenticate(req: &Request, cfg: &HttpConfig) -> std::result::Result<Caller, Reply> {
    let given = req
        .header("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    if !cfg.tenants.is_empty() {
        // Compare against every tenant, so the time taken does not depend
        // on which (if any) matched.
        let mut found = None;
        for (i, t) in cfg.tenants.iter().enumerate() {
            if constant_time_eq(given.as_bytes(), t.token.as_bytes()) {
                found = Some(i);
            }
        }
        return found
            .map(Caller::Tenant)
            .ok_or_else(|| Reply::error(401, "unauthorized", "missing or wrong bearer token"));
    }
    match &cfg.token {
        Some(token) if constant_time_eq(given.as_bytes(), token.as_bytes()) => Ok(Caller::Token),
        Some(_) => Err(Reply::error(
            401,
            "unauthorized",
            "missing or wrong bearer token",
        )),
        None if req.header("host").is_some_and(loopback_host) => Ok(Caller::Anonymous),
        None => Err(Reply::error(
            403,
            "forbidden",
            "without a token the Host header must name a loopback host",
        )),
    }
}

/// Answers one request. Analysis requests go to `jobs`.
fn respond(req: &Request, cfg: &HttpConfig, shared: &Shared, jobs: &SyncSender<Job>) -> Reply {
    if req.header("origin").is_some() {
        return Reply::error(
            403,
            "forbidden",
            "browser requests (Origin header) are refused",
        );
    }
    let path = req.target.split('?').next().unwrap_or_default();
    // Probes carry no data, so orchestrators need no token for them.
    match (req.method.as_str(), path) {
        ("GET", "/healthz") => return Reply::json(200, &serde_json::json!({"status": "ok"})),
        ("GET", "/readyz") => {
            let live = shared.live_workers.load(Ordering::SeqCst);
            let queued = shared.queued.load(Ordering::SeqCst);
            let ready = live > 0 && queued < cfg.limits.queue;
            return Reply::json(
                if ready { 200 } else { 503 },
                &serde_json::json!({
                    "status": if ready { "ready" } else { "not_ready" },
                    "workers": live,
                    "queued": queued,
                    "queue_capacity": cfg.limits.queue,
                }),
            );
        }
        _ => {}
    }
    let caller = match authenticate(req, cfg) {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Caller::Tenant(i) = caller
        && let Err(wait) = shared.take(i, cfg.tenants[i].rate_per_minute)
    {
        let mut r = Reply::error(
            429,
            "rate_limited",
            &format!("tenant {} is over its request rate", cfg.tenants[i].name),
        );
        r.headers.push(("Retry-After", wait.to_string()));
        return r;
    }
    match (req.method.as_str(), path) {
        ("GET", "/metrics") => Reply {
            status: 200,
            body: shared.metrics(cfg).into_bytes(),
            content_type: "text/plain; version=0.0.4",
            headers: vec![],
        },
        ("GET", "/v1/version") => {
            let r = api::handle(
                &ApiRequest {
                    id: Value::Null,
                    method: "version".into(),
                    params: Value::Null,
                },
                &cfg.api,
            );
            Reply::json(200, &serde_json::to_value(r).unwrap_or(Value::Null))
        }
        ("POST", "/v1") => analyse(req, cfg, shared, jobs, caller),
        (_, "/v1" | "/v1/version" | "/metrics" | "/healthz" | "/readyz") => {
            Reply::error(405, "invalid_request", "method not allowed")
        }
        _ => Reply::error(
            404,
            "invalid_request",
            "not found; POST /v1, GET /v1/version, /metrics, /healthz or /readyz",
        ),
    }
}

/// Decrements a counter when dropped.
struct Release<'a>(&'a AtomicUsize);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn analyse(
    req: &Request,
    cfg: &HttpConfig,
    shared: &Shared,
    jobs: &SyncSender<Job>,
    caller: Caller,
) -> Reply {
    let json_type = req
        .header("content-type")
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !json_type {
        return Reply::error(
            415,
            "invalid_request",
            "Content-Type must be application/json",
        );
    }
    let mut parsed: ApiRequest = match serde_json::from_slice(&req.body) {
        Ok(r) => r,
        Err(e) => {
            return Reply::error(
                400,
                "invalid_request",
                &format!("request is not valid JSON: {e}"),
            );
        }
    };
    if let Some(root) = &cfg.root
        && let Err(e) = confine(&mut parsed.params, root)
    {
        return Reply::json(
            403,
            &serde_json::to_value(error_response(
                parsed.id.clone(),
                "forbidden",
                format!("{e:#}"),
            ))
            .unwrap_or(Value::Null),
        );
    }
    let _tenant_slot = match caller {
        Caller::Tenant(i) => {
            let n = &shared.in_flight[i];
            if n.fetch_add(1, Ordering::SeqCst) >= cfg.tenants[i].max_in_flight {
                n.fetch_sub(1, Ordering::SeqCst);
                let mut r = Reply::error(
                    429,
                    "too_many_in_flight",
                    &format!(
                        "tenant {} already has {} requests in flight",
                        cfg.tenants[i].name, cfg.tenants[i].max_in_flight
                    ),
                );
                r.headers.push(("Retry-After", "1".into()));
                return r;
            }
            Some(Release(n))
        }
        _ => None,
    };
    let started = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    shared.queued.fetch_add(1, Ordering::SeqCst);
    match jobs.try_send(Job {
        request: parsed,
        reply: tx,
    }) {
        Ok(()) => {}
        Err(e) => {
            shared.queued.fetch_sub(1, Ordering::SeqCst);
            let msg = match e {
                TrySendError::Full(_) => "the analysis queue is full",
                TrySendError::Disconnected(_) => "the server is shutting down",
            };
            let mut r = Reply::error(503, "busy", msg);
            r.headers.push(("Retry-After", "1".into()));
            return r;
        }
    }
    let Ok(resp) = rx.recv() else {
        return Reply::error(500, "internal", "the analysis worker stopped");
    };
    let tenant = match caller {
        Caller::Tenant(i) => cfg.tenants[i].name.as_str(),
        _ => "-",
    };
    {
        let mut secs = shared.seconds.lock().unwrap_or_else(|e| e.into_inner());
        let e = secs
            .entry(format!("tenant=\"{tenant}\""))
            .or_insert((0.0, 0));
        e.0 += started.elapsed().as_secs_f64();
        e.1 += 1;
    }
    // API-level failures are still a well-formed exchange.
    Reply::json(200, &serde_json::to_value(resp).unwrap_or(Value::Null))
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
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Error",
    }
}

fn route_label(req: Option<&Request>) -> &'static str {
    let Some(req) = req else { return "unreadable" };
    match req.target.split('?').next().unwrap_or_default() {
        "/v1" => "/v1",
        "/v1/version" => "/v1/version",
        "/metrics" => "/metrics",
        "/healthz" => "/healthz",
        "/readyz" => "/readyz",
        _ => "other",
    }
}

fn handle_connection(
    mut stream: TcpStream,
    cfg: &HttpConfig,
    shared: &Shared,
    jobs: &SyncSender<Job>,
) -> Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let deadline = Instant::now() + IO_TIMEOUT;
    let (reply, route, tenant) = match read_request(&stream, deadline) {
        Ok(req) => {
            let reply = respond(&req, cfg, shared, jobs);
            let tenant = if cfg.tenants.is_empty() {
                "-".to_string()
            } else {
                // Name the tenant only once its token has been checked.
                authenticate(&req, cfg)
                    .ok()
                    .and_then(|c| match c {
                        Caller::Tenant(i) => Some(cfg.tenants[i].name.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "-".into())
            };
            (reply, route_label(Some(&req)), tenant)
        }
        Err((status, msg)) => (
            Reply::error(status, "invalid_request", &msg),
            route_label(None),
            "-".to_string(),
        ),
    };
    shared.count(format!(
        "route=\"{route}\",status=\"{}\",tenant=\"{tenant}\"",
        reply.status
    ));
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        reply.status,
        reason(reply.status),
        reply.content_type,
        reply.body.len()
    );
    for (k, v) in &reply.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&reply.body)?;
    stream.flush()?;
    Ok(())
}

fn busy(mut stream: TcpStream, why: &str, drain: bool) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let body = format!(r#"{{"error":{{"code":"busy","message":"{why}"}}}}"#);
    let _ = write!(
        stream,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nRetry-After: 1\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    // Closing a socket with unread input makes the kernel send a reset,
    // which can reach the client before the 503 does. Say we are done
    // writing, then drain briefly (bounded in bytes and time) so the close
    // is orderly. Without `drain` this runs on the accept thread, so it
    // only takes what has already arrived and never waits.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut sink = [0u8; 4096];
    if !drain {
        if stream.set_nonblocking(true).is_ok() {
            let mut drained = 0usize;
            while drained < MAX_HEADERS {
                match stream.read(&mut sink) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => drained += n,
                }
            }
        }
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let start = Instant::now();
    let mut drained = 0usize;
    while drained < MAX_HEADERS && start.elapsed() < Duration::from_millis(50) {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
}

/// Runs analysis jobs until every sender is gone. `serve` counts the worker
/// in `live_workers` when it spawns it, so readiness does not depend on when
/// the thread is first scheduled; the worker uncounts itself on exit.
fn worker(cfg: &HttpConfig, shared: &Shared, jobs: &Mutex<Receiver<Job>>) {
    let _live = Release(&shared.live_workers);
    loop {
        let job = {
            let rx = jobs.lock().unwrap_or_else(|e| e.into_inner());
            rx.recv()
        };
        let Ok(job) = job else { break };
        shared.queued.fetch_sub(1, Ordering::SeqCst);
        shared.busy_workers.fetch_add(1, Ordering::SeqCst);
        let _busy = Release(&shared.busy_workers);
        let resp = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            api::handle(&job.request, &cfg.api)
        }))
        .unwrap_or_else(|_| {
            error_response(
                job.request.id.clone(),
                "internal",
                "the request handler panicked".into(),
            )
        });
        let _ = job.reply.send(resp);
    }
}

/// Serves requests on `listener`. Each connection is read on its own small
/// thread (at most `limits.max_connections` at once, `limits.per_ip` per
/// client address), so one slow client cannot hold up the others; analysis
/// runs on `limits.workers` threads behind a queue of `limits.queue`.
/// Stops after `max_requests` connections when given (used by tests), once
/// those connections are answered.
pub fn serve(listener: TcpListener, cfg: &HttpConfig, max_requests: Option<usize>) -> Result<()> {
    let addr = listener.local_addr()?;
    check_bind(&addr, cfg)?;
    if cfg.limits.workers == 0
        || cfg.limits.max_connections == 0
        || cfg.limits.per_ip == 0
        || cfg.limits.queue == 0
    {
        bail!("workers, queue, max_connections and per_ip must be at least 1");
    }
    let shared = Shared::new(cfg);
    let (tx, rx) = sync_channel::<Job>(cfg.limits.queue);
    let rx = Mutex::new(rx);
    std::thread::scope(|scope| -> Result<()> {
        for _ in 0..cfg.limits.workers {
            // Requests run the analyzers: give workers the analysis stack.
            shared.live_workers.fetch_add(1, Ordering::SeqCst);
            if let Err(e) = std::thread::Builder::new()
                .stack_size(crate::analyzer::ANALYSIS_STACK)
                .spawn_scoped(scope, || worker(cfg, &shared, &rx))
            {
                shared.live_workers.fetch_sub(1, Ordering::SeqCst);
                drop(tx);
                return Err(e).context("cannot start an analysis worker");
            }
        }
        for (i, conn) in listener.incoming().enumerate() {
            match conn {
                Ok(stream) => {
                    let ip = stream.peer_addr().map(|a| a.ip()).ok();
                    let over_ip = ip.is_some_and(|ip| {
                        let mut m = shared.per_ip.lock().unwrap_or_else(|e| e.into_inner());
                        let n = m.entry(ip).or_insert(0);
                        if *n >= cfg.limits.per_ip {
                            true
                        } else {
                            *n += 1;
                            false
                        }
                    });
                    let rejected = if over_ip {
                        Some("too many connections from this address")
                    } else if shared.connections.fetch_add(1, Ordering::SeqCst)
                        >= cfg.limits.max_connections
                    {
                        shared.connections.fetch_sub(1, Ordering::SeqCst);
                        release_ip(&shared, ip);
                        Some("too many concurrent connections")
                    } else {
                        None
                    };
                    if let Some(why) = rejected {
                        shared.count("route=\"rejected\",status=\"503\",tenant=\"-\"".into());
                        // Answer off the accept thread, so a flood of silent
                        // connections cannot stall it; past MAX_REJECTING
                        // such threads, answer without waiting for input.
                        if shared.rejecting.fetch_add(1, Ordering::SeqCst) < MAX_REJECTING {
                            let shared = &shared;
                            let spawned = std::thread::Builder::new()
                                .stack_size(64 << 10)
                                .spawn_scoped(scope, move || {
                                    busy(stream, why, true);
                                    shared.rejecting.fetch_sub(1, Ordering::SeqCst);
                                });
                            if spawned.is_err() {
                                shared.rejecting.fetch_sub(1, Ordering::SeqCst);
                            }
                        } else {
                            shared.rejecting.fetch_sub(1, Ordering::SeqCst);
                            busy(stream, why, false);
                        }
                    } else {
                        let shared = &shared;
                        let jobs = tx.clone();
                        let spawned = std::thread::Builder::new()
                            .stack_size(READER_STACK)
                            .spawn_scoped(scope, move || {
                                let outcome =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        handle_connection(stream, cfg, shared, &jobs)
                                    }));
                                match outcome {
                                    Ok(Err(e)) => eprintln!("api: {e:#}"),
                                    Err(_) => eprintln!("api: a request handler panicked"),
                                    Ok(Ok(())) => {}
                                }
                                shared.connections.fetch_sub(1, Ordering::SeqCst);
                                release_ip(shared, ip);
                            });
                        if let Err(e) = spawned {
                            shared.connections.fetch_sub(1, Ordering::SeqCst);
                            release_ip(shared, ip);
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
        // Workers stop once every connection thread has dropped its sender.
        drop(tx);
        Ok(())
    })
}

fn release_ip(shared: &Shared, ip: Option<IpAddr>) {
    if let Some(ip) = ip {
        let mut m = shared.per_ip.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = m.get_mut(&ip) {
            *n -= 1;
            if *n == 0 {
                m.remove(&ip);
            }
        }
    }
}

/// Binds `addr` after checking it against the configuration.
pub fn bind(addr: &str, cfg: &HttpConfig) -> Result<TcpListener> {
    let sock: SocketAddr = addr
        .parse()
        .with_context(|| format!("--listen expects IP:PORT, got {addr:?}"))?;
    check_bind(&sock, cfg)?;
    TcpListener::bind(sock).with_context(|| format!("cannot listen on {sock}"))
}
