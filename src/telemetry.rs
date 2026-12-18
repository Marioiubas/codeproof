//! OpenTelemetry spans for CodeProof's own runs (v0.34).
//!
//! Off unless a destination is configured (`--otel-file`, or the
//! `CODEPROOF_OTEL_FILE` environment variable). When on, `verify` phases,
//! `gate` and every API request are recorded as spans and written as
//! OTLP/JSON: one `ExportTraceServiceRequest` object per line, the format
//! the OpenTelemetry Collector's `otlpjsonfile` receiver reads. Only serde
//! is used; there is no exporter SDK and no network I/O.
//!
//! A trace is started per command (CLI) or per request (server). A request
//! that carries a W3C `traceparent` header continues that trace. Analysis
//! threads inherit the current span ([`current_context`] and
//! [`with_context`]). A gate decision made while a trace is active records
//! its trace id, so a decision can be found in the tracing backend.
//!
//! Span and trace ids are random enough to be unique, not to be secret.

use serde_json::{Value, json};
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Where finished spans go.
static SINK: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Finished spans not yet written.
static FINISHED: Mutex<Vec<Value>> = Mutex::new(Vec::new());
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// The span new spans on this thread are children of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanContext {
    /// 32 lowercase hex digits.
    pub trace_id: String,
    /// 16 lowercase hex digits.
    pub span_id: String,
}

thread_local! {
    static CURRENT: RefCell<Option<SpanContext>> = const { RefCell::new(None) };
}

/// Sends spans to `path` (OTLP/JSON lines, appended).
pub fn configure_file(path: &Path) {
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.to_path_buf());
}

/// Configures from `CODEPROOF_OTEL_FILE` when it is set and nothing else was.
pub fn configure_from_env() {
    if let Some(p) = std::env::var_os("CODEPROOF_OTEL_FILE").filter(|v| !v.is_empty())
        && !enabled()
    {
        configure_file(Path::new(&p));
    }
}

/// Stops recording (tests).
pub fn disable() {
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn enabled() -> bool {
    SINK.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

fn random_hex(bytes: usize) -> String {
    use sha2::{Digest, Sha256};
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.write_u128(now_nanos());
    h.write_u32(std::process::id());
    let seed = h.finish();
    let d = Sha256::digest(
        format!(
            "{seed}:{}:{:?}",
            COUNTER.fetch_add(1, Ordering::Relaxed),
            std::thread::current().id()
        )
        .as_bytes(),
    );
    let mut s = hex::encode(&d[..bytes]);
    // An all-zero id is invalid in OTLP.
    if s.bytes().all(|b| b == b'0') {
        s.replace_range(s.len() - 1.., "1");
    }
    s
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// The current span, to hand to another thread.
pub fn current_context() -> Option<SpanContext> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Runs `f` with `ctx` as the current span, then restores the previous one.
pub fn with_context<T>(ctx: Option<SpanContext>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<SpanContext>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            CURRENT.with(|c| *c.borrow_mut() = prev);
        }
    }
    let _restore = Restore(CURRENT.with(|c| c.replace(ctx)));
    f()
}

/// The current trace id, when tracing is on and a span is open.
pub fn trace_id() -> Option<String> {
    if !enabled() {
        return None;
    }
    current_context().map(|c| c.trace_id)
}

/// Parses a W3C `traceparent` header: `00-<trace id>-<parent id>-<flags>`.
pub fn parse_traceparent(v: &str) -> Option<SpanContext> {
    let parts: Vec<&str> = v.trim().split('-').collect();
    let [version, trace, parent, flags] = parts.as_slice() else {
        return None;
    };
    let hex = |s: &str, n: usize| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && !s.bytes().all(|b| b == b'0')
    };
    if version.len() != 2 || *version == "ff" || !hex(trace, 32) || !hex(parent, 16) {
        return None;
    }
    if flags.len() != 2 || u8::from_str_radix(flags, 16).is_err() {
        return None;
    }
    Some(SpanContext {
        trace_id: trace.to_string(),
        span_id: parent.to_string(),
    })
}

/// SpanKind values from the OTLP proto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Internal = 1,
    Server = 2,
}

/// An open span: closed (and recorded) when dropped.
pub struct Span {
    inner: Option<Open>,
}

struct Open {
    ctx: SpanContext,
    parent: Option<SpanContext>,
    /// The span that was current before this one.
    previous: Option<SpanContext>,
    name: String,
    kind: Kind,
    start: u128,
    attributes: Vec<(String, Value)>,
    error: Option<String>,
}

/// Opens a span, a child of the current one (or the root of a new trace).
pub fn span(name: &str) -> Span {
    open(name, Kind::Internal, current_context(), false)
}

/// Opens the root span of a request: a new trace, or a continuation of
/// `parent` (from a `traceparent` header).
pub fn request_span(name: &str, parent: Option<SpanContext>) -> Span {
    open(name, Kind::Server, parent, true)
}

fn open(name: &str, kind: Kind, parent: Option<SpanContext>, remote_parent: bool) -> Span {
    if !enabled() {
        return Span { inner: None };
    }
    let trace_id = parent
        .as_ref()
        .map_or_else(|| random_hex(16), |p| p.trace_id.clone());
    let ctx = SpanContext {
        trace_id,
        span_id: random_hex(8),
    };
    let previous = CURRENT.with(|c| c.replace(Some(ctx.clone())));
    let _ = remote_parent;
    Span {
        inner: Some(Open {
            ctx,
            parent,
            previous,
            name: name.to_string(),
            kind,
            start: now_nanos(),
            attributes: Vec::new(),
            error: None,
        }),
    }
}

impl Span {
    /// Adds an attribute (string, integer, float or boolean).
    pub fn attr(&mut self, key: &str, value: impl Into<Value>) {
        if let Some(o) = &mut self.inner {
            o.attributes.push((key.to_string(), value.into()));
        }
    }

    /// Marks the span as failed.
    pub fn error(&mut self, message: &str) {
        if let Some(o) = &mut self.inner {
            o.error = Some(message.to_string());
        }
    }

    /// The span's context, when recording.
    pub fn context(&self) -> Option<SpanContext> {
        self.inner.as_ref().map(|o| o.ctx.clone())
    }
}

fn attr_value(v: &Value) -> Value {
    match v {
        Value::Bool(b) => json!({"boolValue": b}),
        Value::Number(n) if n.is_i64() || n.is_u64() => json!({"intValue": n.to_string()}),
        Value::Number(n) => json!({"doubleValue": n.as_f64()}),
        Value::String(s) => json!({"stringValue": s}),
        other => json!({"stringValue": other.to_string()}),
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        let Some(o) = self.inner.take() else { return };
        let previous = o.previous.clone();
        CURRENT.with(|c| *c.borrow_mut() = previous);
        let mut span = json!({
            "traceId": o.ctx.trace_id,
            "spanId": o.ctx.span_id,
            "name": o.name,
            "kind": o.kind as u8,
            "startTimeUnixNano": o.start.to_string(),
            "endTimeUnixNano": now_nanos().max(o.start).to_string(),
            "attributes": o.attributes.iter().map(|(k, v)| json!({"key": k, "value": attr_value(v)})).collect::<Vec<_>>(),
            "status": match &o.error {
                Some(m) => json!({"code": 2, "message": m}),
                None => json!({"code": 1}),
            },
        });
        if let Some(p) = &o.parent {
            span["parentSpanId"] = json!(p.span_id);
        }
        FINISHED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(span);
    }
}

/// One OTLP/JSON export request holding `spans`.
pub fn export_request(spans: Vec<Value>) -> Value {
    json!({"resourceSpans": [{
        "resource": {"attributes": [
            {"key": "service.name", "value": {"stringValue": "codeproof"}},
            {"key": "service.version", "value": {"stringValue": env!("CARGO_PKG_VERSION")}},
        ]},
        "scopeSpans": [{
            "scope": {"name": "codeproof", "version": env!("CARGO_PKG_VERSION")},
            "spans": spans,
        }],
    }]})
}

/// Writes the finished spans to the configured file, as one line.
/// Nothing is written when tracing is off or no span has finished.
pub fn flush() -> anyhow::Result<()> {
    let Some(path) = SINK.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return Ok(());
    };
    let spans = std::mem::take(&mut *FINISHED.lock().unwrap_or_else(|e| e.into_inner()));
    if spans.is_empty() {
        return Ok(());
    }
    let line = serde_json::to_string(&export_request(spans))?;
    // One write per line under a lock, so concurrent flushes do not
    // interleave within a line.
    static WRITE: Mutex<()> = Mutex::new(());
    let _g = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| anyhow::anyhow!("cannot open {} for spans: {e}", path.display()))?;
    f.write_all(format!("{line}\n").as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traceparent_is_parsed_strictly() {
        let ok =
            parse_traceparent("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").unwrap();
        assert_eq!(ok.trace_id, "4bf92f3577b34da6a3ce929d0e0e4736");
        assert_eq!(ok.span_id, "00f067aa0ba902b7");
        for bad in [
            "",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e473-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-zz",
        ] {
            assert!(parse_traceparent(bad).is_none(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn ids_are_hex_of_the_right_length_and_distinct() {
        let a = random_hex(16);
        let b = random_hex(16);
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(random_hex(8).len(), 16);
    }
}
