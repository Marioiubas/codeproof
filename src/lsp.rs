//! Language server (v0.32): `codeproof lsp` speaks the Language Server
//! Protocol over stdin/stdout and publishes scan findings as diagnostics.
//!
//! It is read-only: it never runs repository commands, only the AST scan
//! (`codeproof scan`), which reuses the per-file analysis cache, so a warm
//! re-scan after saving one file re-analyses only that file. A scan runs
//! when a document is opened or saved; diagnostics are published for every
//! file with findings, and cleared for files that no longer have any.
//!
//! Supported: `initialize`, `initialized`, `textDocument/didOpen`,
//! `textDocument/didSave`, `textDocument/didChange`, `textDocument/didClose`,
//! `shutdown`, `exit`. Other requests are answered with `MethodNotFound`;
//! other notifications are ignored. Messages are capped at 16 MiB.
//!
//! Robustness (0.34): a frame whose body is not JSON, whose header is
//! malformed, or which is over the size cap is answered with a JSON-RPC
//! parse error (`-32700`, id `null`) and the session continues; only end
//! of input ends it. Scans are debounced: a burst of opens, saves and
//! changes within `CODEPROOF_LSP_DEBOUNCE_MS` (default 200 ms) of each
//! other is one scan, run once the burst is quiet.

use crate::paths::PathExt as _;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

const MAX_MESSAGE: usize = 16 << 20;

/// One read from the client.
#[derive(Debug)]
pub enum Frame {
    Message(Value),
    /// A frame that could not be read as a message; the stream is still in
    /// step (its body, if any, was consumed).
    Malformed(String),
    /// End of input.
    End,
}

/// Reads one frame. Errors are only I/O failures and input that ends
/// inside a frame; everything else is [`Frame::Malformed`].
pub fn read_frame(r: &mut impl BufRead) -> Result<Frame> {
    let mut length: Option<std::result::Result<usize, String>> = None;
    let mut saw_header = false;
    let mut overlong = false;
    loop {
        let mut line = Vec::new();
        // Header lines are short: a line over the cap is not a header.
        let n = r
            .by_ref()
            .take(MAX_HEADER_LINE as u64)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            if saw_header {
                bail!("input ended inside a message header");
            }
            return Ok(Frame::End);
        }
        if !line.ends_with(b"\n") && n >= MAX_HEADER_LINE {
            // Skip the rest of the overlong line without holding it.
            loop {
                let buf = r.fill_buf()?;
                if buf.is_empty() {
                    bail!("input ended inside a message header");
                }
                match buf.iter().position(|&b| b == b'\n') {
                    Some(i) => {
                        r.consume(i + 1);
                        break;
                    }
                    None => {
                        let len = buf.len();
                        r.consume(len);
                    }
                }
            }
            saw_header = true;
            overlong = true;
            continue;
        }
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if saw_header {
                break;
            }
            continue;
        }
        saw_header = true;
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            length = Some(
                v.trim()
                    .parse::<usize>()
                    .map_err(|_| format!("bad Content-Length {:?}", v.trim())),
            );
        }
    }
    let n = match length {
        None if overlong => return Ok(Frame::Malformed("header line too long".into())),
        None => return Ok(Frame::Malformed("message without Content-Length".into())),
        Some(Err(e)) => return Ok(Frame::Malformed(e)),
        Some(Ok(n)) => n,
    };
    if overlong || n > MAX_MESSAGE {
        // Consume the body so the next frame is read in step.
        let skipped = std::io::copy(&mut r.by_ref().take(n as u64), &mut std::io::sink())?;
        if skipped < n as u64 {
            bail!("input ended inside a message body");
        }
        return Ok(Frame::Malformed(if overlong {
            "header line too long".into()
        } else {
            format!("message of {n} bytes exceeds the {MAX_MESSAGE}-byte limit")
        }));
    }
    let mut buf = vec![0; n];
    r.read_exact(&mut buf)
        .context("input ended inside a message body")?;
    Ok(match serde_json::from_slice::<Value>(&buf) {
        Ok(v) if v.is_object() => Frame::Message(v),
        Ok(_) => Frame::Malformed("message is not a JSON object".into()),
        Err(e) => Frame::Malformed(format!("message is not JSON: {e}")),
    })
}

const MAX_HEADER_LINE: usize = 8 << 10;

/// How long a scan waits for the client to go quiet.
fn debounce() -> std::time::Duration {
    let ms = std::env::var("CODEPROOF_LSP_DEBOUNCE_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(200, |v| v.min(5_000));
    std::time::Duration::from_millis(ms)
}

/// Reads one framed message, or `None` at end of input.
pub fn read_message(r: &mut impl BufRead) -> Result<Option<Value>> {
    let mut length = None;
    let mut saw_header = false;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            if saw_header {
                bail!("input ended inside a message header");
            }
            return Ok(None);
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if saw_header {
                break;
            }
            continue;
        }
        saw_header = true;
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            length = Some(v.trim().parse::<usize>().context("bad Content-Length")?);
        }
    }
    let n = length.context("message without Content-Length")?;
    if n > MAX_MESSAGE {
        bail!("message of {n} bytes exceeds the {MAX_MESSAGE}-byte limit");
    }
    let mut buf = vec![0; n];
    r.read_exact(&mut buf)?;
    Ok(Some(
        serde_json::from_slice(&buf).context("message is not JSON")?,
    ))
}

pub fn write_message(w: &mut impl Write, v: &Value) -> Result<()> {
    let body = serde_json::to_vec(v)?;
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(&body)?;
    w.flush()?;
    Ok(())
}

/// `file:///a/b%20c` → `/a/b c` (and `file:///C:/x` → `C:/x`).
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let s = String::from_utf8(out).ok()?;
    // `/C:/x` on Windows.
    let s = match s.as_bytes() {
        [b'/', d, b':', ..] if d.is_ascii_alphabetic() => s[1..].to_string(),
        _ => s,
    };
    // Windows paths use `\`, so the result compares equal to the path the
    // file was opened by (`C:/x` and `C:\x` name the same file, but are
    // different `PathBuf`s).
    #[cfg(windows)]
    let s = s.replace('/', "\\");
    Some(PathBuf::from(s))
}

pub fn path_to_uri(p: &Path) -> String {
    // A canonical Windows path carries the `\\?\` verbatim prefix, which has
    // no `file:` URI form: `\\?\C:\x` is written as `file:///C:/x`.
    let p = crate::paths::strip_verbatim_path(p.to_path_buf());
    let s = p.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !s.starts_with('/') {
        out.push('/');
    }
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn severity(s: crate::model::Severity) -> u8 {
    use crate::model::Severity::*;
    match s {
        Critical | High => 1,
        Medium => 2,
        Low => 3,
    }
}

/// Diagnostics per absolute file path for a scan of `root`.
pub fn diagnostics(root: &Path) -> Result<Vec<(PathBuf, Vec<Value>)>> {
    let scan = crate::verifier::scan_only(root, None)?;
    // Report paths under the root as the client spelled it: when it reaches
    // the project through a symlink, the canonical path is not a document
    // the editor has open.
    let project = crate::verifier::resolve_project_root(root)?;
    let root = match root
        .canonical()
        .ok()
        .and_then(|c| project.strip_prefix(&c).ok().map(|rel| root.join(rel)))
    {
        Some(r) => r,
        None => project,
    };
    let mut by_file: std::collections::BTreeMap<PathBuf, Vec<Value>> = Default::default();
    for f in &scan.findings {
        let line = f.line.saturating_sub(1);
        let col = f.column.saturating_sub(1);
        by_file.entry(root.join(&f.file)).or_default().push(json!({
            "range": {"start": {"line": line, "character": col},
                      "end": {"line": line, "character": col + f.symbol.chars().count().max(1)}},
            "severity": severity(f.severity),
            "code": f.kind.rule_id(),
            "source": "codeproof",
            "message": format!("{}: {}", f.kind.label(), f.message),
        }));
    }
    for (p, why) in &scan.unanalyzed {
        by_file.entry(root.join(p)).or_default().push(json!({
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
            "severity": 2,
            "code": "unanalysed",
            "source": "codeproof",
            "message": format!("not analysed: {why}"),
        }));
    }
    Ok(by_file.into_iter().collect())
}

/// Serves one client until `exit` or end of input. Returns the process
/// exit code the protocol asks for (0 after `shutdown`, 1 otherwise).
pub fn serve(input: impl Read + Send + 'static, mut output: impl Write) -> Result<i32> {
    let wait = debounce();
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Frame>>(64);
    {
        // Frames are read on their own thread, so a pending scan can run
        // once the client goes quiet without waiting for its next message.
        // The thread is not joined: after `exit` it may still be blocked
        // reading stdin, and the session must end without waiting for it.
        std::thread::spawn(move || {
            let mut input = std::io::BufReader::new(input);
            loop {
                let f = read_frame(&mut input);
                let last = !matches!(f, Ok(Frame::Message(_)) | Ok(Frame::Malformed(_)));
                if tx.send(f).is_err() || last {
                    break;
                }
            }
        });
        let mut session = Session::default();
        let code = loop {
            let next = match session.due {
                Some(due) => {
                    match rx.recv_timeout(due.saturating_duration_since(std::time::Instant::now()))
                    {
                        Ok(f) => Some(f),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            session.run_pending(&mut output)?;
                            continue;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
                    }
                }
                None => rx.recv().ok(),
            };
            match next {
                None | Some(Ok(Frame::End)) => {
                    // The client went away mid-burst: publish what it asked for.
                    session.run_pending(&mut output)?;
                    break if session.shutting_down { 0 } else { 1 };
                }
                Some(Err(e)) => return Err(e),
                Some(Ok(Frame::Malformed(why))) => write_message(
                    &mut output,
                    &json!({"jsonrpc": "2.0", "id": null,
                            "error": {"code": -32700, "message": format!("parse error: {why}")}}),
                )?,
                Some(Ok(Frame::Message(msg))) => {
                    if let Some(code) = session.handle(&msg, &mut output, wait)? {
                        break code;
                    }
                }
            }
        };
        // Drop the receiver so the reader stops at its next frame; with
        // stdin it may still be blocked, which ends with the process.
        drop(rx);
        Ok(code)
    }
}

/// Serves one client without a reader thread or debouncing: every open,
/// save or change is scanned before the next message is read. For callers
/// whose input cannot move to another thread, and for deterministic tests.
pub fn serve_sequential(input: impl Read, mut output: impl Write) -> Result<i32> {
    let mut input = std::io::BufReader::new(input);
    let mut session = Session::default();
    loop {
        match read_frame(&mut input)? {
            Frame::End => return Ok(if session.shutting_down { 0 } else { 1 }),
            Frame::Malformed(why) => write_message(
                &mut output,
                &json!({"jsonrpc": "2.0", "id": null,
                        "error": {"code": -32700, "message": format!("parse error: {why}")}}),
            )?,
            Frame::Message(msg) => {
                if let Some(code) = session.handle(&msg, &mut output, std::time::Duration::ZERO)? {
                    return Ok(code);
                }
            }
        }
    }
}

#[derive(Default)]
struct Session {
    root: Option<PathBuf>,
    /// Files with diagnostics, per scan root: a scan clears only what an
    /// earlier scan of the same root published.
    published: std::collections::BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    shutting_down: bool,
    /// Roots to scan once the client is quiet, and when.
    pending: BTreeSet<PathBuf>,
    due: Option<std::time::Instant>,
    /// Scans run (tests and diagnostics).
    scans: usize,
}

impl Session {
    /// Handles one message; `Some(code)` ends the session.
    fn handle(
        &mut self,
        msg: &Value,
        output: &mut impl Write,
        wait: std::time::Duration,
    ) -> Result<Option<i32>> {
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => {
                self.root = params
                    .get("rootUri")
                    .and_then(Value::as_str)
                    .and_then(uri_to_path)
                    .or_else(|| {
                        params
                            .get("rootPath")
                            .and_then(Value::as_str)
                            .map(PathBuf::from)
                    })
                    .or_else(|| {
                        params
                            .pointer("/workspaceFolders/0/uri")
                            .and_then(Value::as_str)
                            .and_then(uri_to_path)
                    });
                write_message(
                    output,
                    &json!({"jsonrpc": "2.0", "id": id, "result": {
                        "capabilities": {"textDocumentSync": {"openClose": true, "save": true, "change": 0}},
                        "serverInfo": {"name": "codeproof", "version": env!("CARGO_PKG_VERSION")}
                    }}),
                )?;
            }
            "textDocument/didOpen" | "textDocument/didSave" | "textDocument/didChange" => {
                let doc = params
                    .pointer("/textDocument/uri")
                    .and_then(Value::as_str)
                    .and_then(uri_to_path);
                let scan_root = self
                    .root
                    .clone()
                    .or_else(|| doc.as_ref().and_then(|d| d.parent().map(Path::to_path_buf)));
                if let Some(scan_root) = scan_root {
                    self.pending.insert(scan_root);
                    self.due = Some(std::time::Instant::now() + wait);
                    if wait.is_zero() {
                        self.run_pending(output)?;
                    }
                }
            }
            "shutdown" => {
                self.shutting_down = true;
                self.pending.clear();
                self.due = None;
                write_message(output, &json!({"jsonrpc": "2.0", "id": id, "result": null}))?;
            }
            "exit" => return Ok(Some(if self.shutting_down { 0 } else { 1 })),
            _ => {
                if let Some(id) = id {
                    write_message(
                        output,
                        &json!({"jsonrpc": "2.0", "id": id,
                                "error": {"code": -32601, "message": format!("method not found: {method}")}}),
                    )?;
                }
            }
        }
        Ok(None)
    }

    /// Scans every pending root and publishes the result.
    fn run_pending(&mut self, output: &mut impl Write) -> Result<()> {
        self.due = None;
        for scan_root in std::mem::take(&mut self.pending) {
            self.scans += 1;
            match diagnostics(&scan_root) {
                Ok(files) => {
                    let now: BTreeSet<PathBuf> = files.iter().map(|(p, _)| p.clone()).collect();
                    for (p, diags) in files {
                        notify(output, &p, diags)?;
                    }
                    let before = self.published.entry(scan_root.clone()).or_default();
                    for gone in before.difference(&now) {
                        notify(output, gone, vec![])?;
                    }
                    *before = now;
                }
                Err(e) => write_message(
                    output,
                    &json!({"jsonrpc": "2.0", "method": "window/logMessage",
                            "params": {"type": 1, "message": format!("codeproof scan failed: {e:#}")}}),
                )?,
            }
        }
        Ok(())
    }
}

fn notify(output: &mut impl Write, path: &Path, diagnostics: Vec<Value>) -> Result<()> {
    write_message(
        output,
        &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                "params": {"uri": path_to_uri(path), "diagnostics": diagnostics}}),
    )
}
