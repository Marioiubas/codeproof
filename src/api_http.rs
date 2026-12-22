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
//! - mTLS is not built in: terminate it at a proxy in front. OIDC bearer
//!   tokens can be validated by the server itself (`--oidc-*`, 0.34; see
//!   [`crate::oidc`]).
//!
//! Fairness and deadlines (0.34):
//!
//! - Each tenant has its own queue (callers without a tenant share one),
//!   drained by weighted round-robin ([`crate::sched`]) within the global
//!   `queue` bound: a tenant flooding its queue delays another by at most
//!   one turn of each tenant.
//! - With `--analysis-timeout`, a request has that long from acceptance,
//!   queue wait included. Analysis stops between files once it is past;
//!   the answer is 504 with `"verdict": "INCONCLUSIVE"`, never a partial
//!   PASS, and the worker takes the next request.

use crate::api::{self, API_VERSION, ApiConfig, ApiError, ApiRequest, ApiResponse};
use crate::sched::{PushError, Scheduler};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::IpAddr;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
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
    /// Share of the analysis workers while tenants compete (v0.34): a
    /// tenant's turn starts up to `weight` queued requests.
    pub weight: u32,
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
    /// Time allowed for one analysis request, from when it is accepted
    /// (queue wait included). Past it the answer is 504 INCONCLUSIVE.
    pub analysis_timeout: Option<Duration>,
    /// OIDC bearer validation (v0.34): a JWT's tenant claim names a tenant.
    pub oidc: Option<std::sync::Arc<crate::oidc::Validator>>,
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
    /// Absent for a tenant that only signs in with OIDC.
    #[serde(default)]
    token_env: Option<String>,
    #[serde(default = "default_rate")]
    rate_per_minute: u32,
    #[serde(default = "default_in_flight")]
    max_in_flight: usize,
    #[serde(default = "default_weight")]
    weight: u32,
}

fn default_weight() -> u32 {
    1
}

/// Largest tenant weight: a turn longer than this would let one tenant
/// hold every worker for long stretches.
pub const MAX_WEIGHT: u32 = 100;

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
/// weight = 1                        # share of workers while tenants compete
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
        if e.weight == 0 || e.weight > MAX_WEIGHT {
            bail!("tenant {}: weight must be 1 to {MAX_WEIGHT}", e.name);
        }
        let token = match &e.token_env {
            None => String::new(),
            Some(var) => {
                let token = env(var).with_context(|| {
                    format!("tenant {}: environment variable {var} is not set", e.name)
                })?;
                if token.len() < 16 {
                    bail!(
                        "tenant {}: the token in {var} is shorter than 16 characters",
                        e.name
                    );
                }
                token
            }
        };
        if !token.is_empty() && out.iter().any(|t| t.token == token) {
            bail!("tenant {} shares a token with another tenant", e.name);
        }
        out.push(Tenant {
            name: e.name,
            token,
            rate_per_minute: e.rate_per_minute,
            max_in_flight: e.max_in_flight,
            weight: e.weight,
        });
    }
    Ok(out)
}

/// Checks the listen address against the configuration before binding.
pub fn check_bind(addr: &SocketAddr, cfg: &HttpConfig) -> Result<()> {
    let authenticated = cfg.token.is_some() || !cfg.tenants.is_empty();
    // Running repository commands on behalf of whoever connects: on a shared
    // host every local user can reach a loopback port, so `--allow-exec`
    // needs a token there too.
    if cfg.api.allow_exec && !authenticated {
        bail!(
            "--allow-exec runs repository commands for any caller; it needs a bearer token (--token-env or --tenants), also on {addr}"
        );
    }
    if addr.ip().is_loopback() {
        return Ok(());
    }
    if !cfg.allow_remote {
        bail!("{addr} is not a loopback address; pass --allow-remote to listen on it");
    }
    if !authenticated {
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
    read_request_from(DeadlineReader { stream, deadline })
}

/// Parses one request from `input`, which is read at most up to the
/// header and body limits. Shared by the server and the fuzz targets.
fn read_request_from(input: impl Read) -> std::result::Result<Request, (u16, String)> {
    let mut reader = BufReader::new(input.take((MAX_HEADERS + MAX_BODY) as u64));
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
    // A list is no way around this: the method would read its items as the
    // fields of the params, in order (1.0.0-rc.3 audit).
    let obj = match params {
        Value::Object(obj) => obj,
        Value::Null => return Ok(()),
        _ => bail!("`params` must be an object"),
    };
    // Resolving the path below would hide the link from the gate.
    if let Some(Value::String(policy)) = obj.get("policy") {
        crate::accept::gate::refuse_linked_policy(&root.join(policy), crate::output::in_work_tree)?;
    }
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
    /// The response and how long the job waited for a worker.
    reply: std::sync::mpsc::Sender<(ApiResponse, Duration)>,
    enqueued: Instant,
    deadline: Option<Instant>,
    trace: Option<crate::telemetry::SpanContext>,
    /// The tenant whose in-flight slot this job holds. The worker frees it
    /// when the job really ends, not when the caller stops waiting, so a
    /// tenant cannot hold more workers than its cap by timing out.
    slot: Option<usize>,
}

/// The scheduler class of a caller: its tenant, or the shared class for
/// callers without one.
fn class_of(caller: Caller, cfg: &HttpConfig) -> usize {
    match caller {
        Caller::Tenant(i) => i,
        _ => cfg.tenants.len(),
    }
}

/// Scheduler weights: one per tenant, then the shared class.
fn weights(cfg: &HttpConfig) -> Vec<u32> {
    cfg.tenants
        .iter()
        .map(|t| t.weight)
        .chain(std::iter::once(1))
        .collect()
}

/// State shared by every connection.
struct Shared {
    buckets: Mutex<Vec<Bucket>>,
    in_flight: Vec<AtomicUsize>,
    per_ip: Mutex<HashMap<IpAddr, usize>>,
    connections: AtomicUsize,
    jobs: Scheduler<Job>,
    busy_workers: AtomicUsize,
    live_workers: AtomicUsize,
    /// Threads answering rejected connections.
    rejecting: AtomicUsize,
    counters: Mutex<BTreeMap<String, u64>>,
    seconds: Mutex<BTreeMap<String, (f64, u64)>>,
    /// Time requests waited for a worker, by tenant.
    waits: Mutex<BTreeMap<String, (f64, u64)>>,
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
            jobs: Scheduler::new(weights(cfg), cfg.limits.queue),
            busy_workers: AtomicUsize::new(0),
            live_workers: AtomicUsize::new(0),
            rejecting: AtomicUsize::new(0),
            counters: Mutex::new(BTreeMap::new()),
            seconds: Mutex::new(BTreeMap::new()),
            waits: Mutex::new(BTreeMap::new()),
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
        out.push_str("# HELP codeproof_api_queue_wait_seconds Time analysis requests waited for a worker, by tenant.\n# TYPE codeproof_api_queue_wait_seconds summary\n");
        for (k, (sum, n)) in self.waits.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            out.push_str(&format!(
                "codeproof_api_queue_wait_seconds_sum{{{k}}} {sum:.6}\ncodeproof_api_queue_wait_seconds_count{{{k}}} {n}\n"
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
            self.jobs.len(),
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
            out.push_str("# HELP codeproof_api_tenant_queued Requests of a tenant waiting for a worker.\n# TYPE codeproof_api_tenant_queued gauge\n");
            for (t, n) in cfg.tenants.iter().zip(self.jobs.depths()) {
                out.push_str(&format!(
                    "codeproof_api_tenant_queued{{tenant=\"{}\"}} {n}\n",
                    t.name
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
        // Static tokens first, compared against every tenant so the time
        // taken does not depend on which (if any) matched. A tenant without
        // a static token (OIDC only) never matches one.
        let mut found = None;
        for (i, t) in cfg.tenants.iter().enumerate() {
            if !t.token.is_empty() && constant_time_eq(given.as_bytes(), t.token.as_bytes()) {
                found = Some(i);
            }
        }
        if let Some(i) = found {
            return Ok(Caller::Tenant(i));
        }
        if let Some(v) = &cfg.oidc
            && crate::oidc::Validator::is_jwt(given)
        {
            return match v.tenant(given) {
                Ok(name) => cfg
                    .tenants
                    .iter()
                    .position(|t| t.name == name)
                    .map(Caller::Tenant)
                    .ok_or_else(|| {
                        Reply::error(403, "forbidden", &format!("no tenant named {name:?}"))
                    }),
                // The reason without its context chain: file paths and key
                // details stay in the server's log.
                Err(e) => {
                    eprintln!("codeproof api: token refused: {e:#}");
                    Err(Reply::error(
                        401,
                        "unauthorized",
                        &format!("invalid token: {e}"),
                    ))
                }
            };
        }
        return Err(Reply::error(
            401,
            "unauthorized",
            "missing or wrong bearer token",
        ));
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
fn respond(req: &Request, cfg: &HttpConfig, shared: &Shared) -> Reply {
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
            let queued = shared.jobs.len();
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
        ("POST", "/v1") => analyse(req, cfg, shared, caller),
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

fn analyse(req: &Request, cfg: &HttpConfig, shared: &Shared, caller: Caller) -> Reply {
    let parsed = match analysis_request(req, cfg) {
        Ok(p) => p,
        Err(reply) => return reply,
    };
    analyse_parsed(parsed, cfg, shared, caller)
}

/// The body of a `POST /v1`, parsed and with every path confined to the
/// root, or the reply that refuses it.
fn analysis_request(req: &Request, cfg: &HttpConfig) -> std::result::Result<ApiRequest, Reply> {
    let json_type = req
        .header("content-type")
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !json_type {
        return Err(Reply::error(
            415,
            "invalid_request",
            "Content-Type must be application/json",
        ));
    }
    let mut parsed: ApiRequest = match serde_json::from_slice(&req.body) {
        Ok(r) => r,
        Err(e) => {
            return Err(Reply::error(
                400,
                "invalid_request",
                &format!("request is not valid JSON: {e}"),
            ));
        }
    };
    if let Some(root) = &cfg.root
        && let Err(e) = confine(&mut parsed.params, root)
    {
        // One answer for every refused path: telling "does not exist" from
        // "outside the root", or naming the root, would let a client map the
        // server's filesystem. The detail goes to the server's log only.
        eprintln!("codeproof api: path refused: {e:#}");
        return Err(Reply::json(
            403,
            &serde_json::to_value(error_response(
                parsed.id.clone(),
                "forbidden",
                "a path in the request is outside the server's root or does not exist".to_string(),
            ))
            .unwrap_or(Value::Null),
        ));
    }
    Ok(parsed)
}

fn analyse_parsed(parsed: ApiRequest, cfg: &HttpConfig, shared: &Shared, caller: Caller) -> Reply {
    let slot = match caller {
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
            Some(i)
        }
        _ => None,
    };
    let started = Instant::now();
    let deadline = cfg.analysis_timeout.map(|d| started + d);
    let id = parsed.id.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    if let Err(e) = shared.jobs.push(
        class_of(caller, cfg),
        Job {
            request: parsed,
            reply: tx,
            enqueued: started,
            deadline,
            trace: crate::telemetry::current_context(),
            slot,
        },
    ) {
        if let Some(i) = slot {
            shared.in_flight[i].fetch_sub(1, Ordering::SeqCst);
        }
        let msg = match e {
            PushError::Full => "the analysis queue is full",
            PushError::Closed => "the server is shutting down",
        };
        let mut r = Reply::error(503, "busy", msg);
        r.headers.push(("Retry-After", "1".into()));
        return r;
    }
    // Past the deadline (and a grace period for the worker to notice it
    // between files) the caller is answered without waiting: a worker stuck
    // in one file finishes it, sees the deadline, and takes the next job.
    let received = match deadline {
        Some(d) => rx.recv_timeout(d.saturating_duration_since(Instant::now()) + DEADLINE_GRACE),
        None => rx
            .recv()
            .map_err(|_| std::sync::mpsc::RecvTimeoutError::Disconnected),
    };
    let (resp, waited) = match received {
        Ok(r) => r,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            return deadline_reply(id, cfg.analysis_timeout);
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            return Reply::error(500, "internal", "the analysis worker stopped");
        }
    };
    if resp
        .error
        .as_ref()
        .is_some_and(|e| e.code == api::DEADLINE_EXCEEDED)
    {
        return deadline_reply(resp.id, cfg.analysis_timeout);
    }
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
    // API-level failures are still a well-formed exchange. Their messages
    // can quote a path the request resolved to; the server's root is named
    // `<root>` there, so an error does not tell a client where it lives.
    let mut resp = resp;
    if let (Some(root), Some(err)) = (&cfg.root, resp.error.as_mut()) {
        err.message = hide_root(&err.message, root);
    }
    let mut body = serde_json::to_value(resp).unwrap_or(Value::Null);
    // A successful result names paths too (a report's `root_path`): the same
    // rule applies to every string in it (rc.1 audit).
    if let (Some(root), Some(result)) = (&cfg.root, body.get_mut("result")) {
        hide_root_in(result, root);
    }
    let mut r = Reply::json(200, &body);
    r.headers.push((
        "Server-Timing",
        format!(
            "queue;dur={:.1}, total;dur={:.1}",
            waited.as_secs_f64() * 1e3,
            started.elapsed().as_secs_f64() * 1e3
        ),
    ));
    r
}

/// [`hide_root`] applied to every string in `v`.
fn hide_root_in(v: &mut Value, root: &Path) {
    match v {
        Value::String(s) => {
            let hidden = hide_root(s, root);
            if hidden != *s {
                *s = hidden;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|i| hide_root_in(i, root)),
        Value::Object(map) => map.values_mut().for_each(|i| hide_root_in(i, root)),
        _ => {}
    }
}

/// Replaces every mention of `root` in `msg` (as configured and as resolved)
/// with `<root>`. A mention is the root's path followed by a separator, a
/// non-path character or the end, so a sibling such as `/srv/repo2` keeps
/// its name.
#[doc(hidden)]
pub fn hide_root(msg: &str, root: &Path) -> String {
    let mut forms: Vec<String> = vec![root.display().to_string()];
    if let Ok(real) = std::fs::canonicalize(root) {
        let real = real.display().to_string();
        // Windows: the resolved root is also written without its `\\?\`
        // prefix (and with long names where the root was given in 8.3 form).
        forms.push(crate::paths::strip_verbatim(&real).into_owned());
        forms.push(real);
    }
    forms.retain(|f| f.len() > 1);
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    let mut out = msg.to_string();
    for form in &forms {
        let form = form.trim_end_matches(['/', '\\']);
        if form.is_empty() {
            continue;
        }
        // Windows paths compare without regard to ASCII case (which keeps
        // byte offsets, so the lowered text indexes the original).
        let fold = |t: &str| {
            if cfg!(windows) {
                t.to_ascii_lowercase()
            } else {
                t.to_string()
            }
        };
        let needle = fold(form);
        let mut next = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = fold(rest).find(&needle) {
            let after = &rest[i + form.len()..];
            let bounded = after
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.')));
            next.push_str(&rest[..i]);
            next.push_str(if bounded {
                "<root>"
            } else {
                &rest[i..i + form.len()]
            });
            rest = after;
        }
        next.push_str(rest);
        out = next;
    }
    out
}

/// How long a caller waits past its deadline for the worker to stop.
const DEADLINE_GRACE: Duration = Duration::from_secs(2);

/// 504 with an INCONCLUSIVE body: an analysis that ran out of time has no
/// verdict, and never a partial PASS.
fn deadline_reply(id: Value, allowed: Option<Duration>) -> Reply {
    let mut v = serde_json::to_value(error_response(
        id,
        api::DEADLINE_EXCEEDED,
        crate::deadline::Exceeded { allowed }.to_string(),
    ))
    .unwrap_or(Value::Null);
    v["verdict"] = Value::String("INCONCLUSIVE".into());
    Reply::json(504, &v)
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
        504 => "Gateway Timeout",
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

fn handle_connection(mut stream: TcpStream, cfg: &HttpConfig, shared: &Shared) -> Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let deadline = Instant::now() + IO_TIMEOUT;
    let read = read_request(&stream, deadline);
    // One trace per request; a `traceparent` header continues the caller's.
    let mut span = crate::telemetry::request_span(
        "api.request",
        read.as_ref()
            .ok()
            .and_then(|r| r.header("traceparent"))
            .and_then(crate::telemetry::parse_traceparent),
    );
    let (reply, route, tenant) = match read {
        Ok(req) => {
            span.attr("http.request.method", req.method.clone());
            let reply = respond(&req, cfg, shared);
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
    span.attr("http.route", route);
    span.attr("http.response.status_code", u64::from(reply.status));
    span.attr("codeproof.tenant", tenant.clone());
    if reply.status >= 500 {
        span.error(reason(reply.status));
    }
    drop(span);
    if let Err(e) = crate::telemetry::flush() {
        eprintln!("api: spans not written: {e:#}");
    }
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

/// Runs analysis jobs, taken fairly across tenants, until the scheduler is
/// closed and empty. `serve` counts the worker in `live_workers` when it
/// spawns it, so readiness does not depend on when the thread is first
/// scheduled; the worker uncounts itself on exit.
fn worker(cfg: &HttpConfig, shared: &Shared) {
    let _live = Release(&shared.live_workers);
    while let Some((class, job)) = shared.jobs.pop() {
        let tenant = cfg.tenants.get(class).map_or("-", |t| t.name.as_str());
        let waited = job.enqueued.elapsed();
        // Freed before the reply is sent, so a caller that has its answer
        // sees the slot free.
        let slot = job.slot.map(|i| Release(&shared.in_flight[i]));
        {
            let mut waits = shared.waits.lock().unwrap_or_else(|e| e.into_inner());
            let e = waits
                .entry(format!("tenant=\"{tenant}\""))
                .or_insert((0.0, 0));
            e.0 += waited.as_secs_f64();
            e.1 += 1;
        }
        // A request whose time ran out in the queue is not started.
        if job.deadline.is_some_and(|d| Instant::now() >= d) {
            drop(slot);
            let _ = job.reply.send((
                error_response(
                    job.request.id.clone(),
                    api::DEADLINE_EXCEEDED,
                    crate::deadline::Exceeded {
                        allowed: cfg.analysis_timeout,
                    }
                    .to_string(),
                ),
                waited,
            ));
            continue;
        }
        shared.busy_workers.fetch_add(1, Ordering::SeqCst);
        let _busy = Release(&shared.busy_workers);
        let resp = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::telemetry::with_context(job.trace.clone(), || {
                let mut span = crate::telemetry::span("api.analyse");
                span.attr("codeproof.method", job.request.method.clone());
                span.attr("codeproof.tenant", tenant);
                let r =
                    crate::deadline::scope(job.deadline, || api::handle(&job.request, &cfg.api));
                if let Some(e) = &r.error {
                    span.error(e.code);
                }
                r
            })
        }))
        .unwrap_or_else(|_| {
            error_response(
                job.request.id.clone(),
                "internal",
                "the request handler panicked".into(),
            )
        });
        // An answer that finished after its deadline is not an answer: the
        // contract is a result within the deadline or 504, whatever the
        // last check between files saw.
        let resp = if resp.ok && job.deadline.is_some_and(|d| Instant::now() >= d) {
            error_response(
                job.request.id.clone(),
                api::DEADLINE_EXCEEDED,
                crate::deadline::Exceeded {
                    allowed: cfg.analysis_timeout,
                }
                .to_string(),
            )
        } else {
            resp
        };
        drop(_busy);
        drop(slot);
        let _ = job.reply.send((resp, waited));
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
    std::thread::scope(|scope| -> Result<()> {
        for _ in 0..cfg.limits.workers {
            // Requests run the analyzers: give workers the analysis stack.
            shared.live_workers.fetch_add(1, Ordering::SeqCst);
            if let Err(e) = std::thread::Builder::new()
                .stack_size(crate::analyzer::ANALYSIS_STACK)
                .spawn_scoped(scope, || worker(cfg, &shared))
            {
                shared.live_workers.fetch_sub(1, Ordering::SeqCst);
                shared.jobs.close();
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
                        let spawned = std::thread::Builder::new()
                            .stack_size(READER_STACK)
                            .spawn_scoped(scope, move || {
                                let outcome =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        handle_connection(stream, cfg, shared)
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
        // Workers stop once the connections being answered are done and the
        // queue is drained.
        while shared.connections.load(Ordering::SeqCst) > 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        shared.jobs.close();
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

/// Fuzz entry (see [`crate::fuzzing`]): reads one request from `data` as
/// the server reads it from a socket, then authenticates and routes it and,
/// for `POST /v1`, parses and confines its body, all without a socket, a
/// worker or a file write. `root` must not exist, so no path resolves.
pub(crate) fn fuzz_exchange(data: &[u8], root: &Path) {
    let Ok(req) = read_request_from(data) else {
        return;
    };
    let _ = req
        .header("traceparent")
        .and_then(crate::telemetry::parse_traceparent);
    let _ = route_label(Some(&req));
    let tenants = HttpConfig {
        tenants: vec![Tenant {
            name: "fuzz".into(),
            token: "fuzz-token".into(),
            rate_per_minute: 60,
            max_in_flight: 1,
            weight: 1,
        }],
        root: Some(root.to_path_buf()),
        ..HttpConfig::default()
    };
    let loopback = HttpConfig {
        root: Some(root.to_path_buf()),
        ..HttpConfig::default()
    };
    for cfg in [&tenants, &loopback] {
        if authenticate(&req, cfg).is_ok()
            && req.method == "POST"
            && req.target.split('?').next() == Some("/v1")
        {
            let _ = analysis_request(&req, cfg);
        }
    }
}
