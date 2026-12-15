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
//! `textDocument/didSave`, `textDocument/didClose`, `shutdown`, `exit`.
//! Other requests are answered with `MethodNotFound`; other notifications
//! are ignored. Messages are capped at 16 MiB.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

const MAX_MESSAGE: usize = 16 << 20;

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
    Some(PathBuf::from(s))
}

pub fn path_to_uri(p: &Path) -> String {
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
        .canonicalize()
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
pub fn serve(input: impl Read, mut output: impl Write) -> Result<i32> {
    let mut input = std::io::BufReader::new(input);
    let mut root: Option<PathBuf> = None;
    // Files with diagnostics, per scan root: a scan clears only what an
    // earlier scan of the same root published.
    let mut published: std::collections::BTreeMap<PathBuf, BTreeSet<PathBuf>> = Default::default();
    let mut shutting_down = false;
    while let Some(msg) = read_message(&mut input)? {
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => {
                root = params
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
                    &mut output,
                    &json!({"jsonrpc": "2.0", "id": id, "result": {
                        "capabilities": {"textDocumentSync": {"openClose": true, "save": true, "change": 0}},
                        "serverInfo": {"name": "codeproof", "version": env!("CARGO_PKG_VERSION")}
                    }}),
                )?;
            }
            "textDocument/didOpen" | "textDocument/didSave" => {
                let doc = params
                    .pointer("/textDocument/uri")
                    .and_then(Value::as_str)
                    .and_then(uri_to_path);
                let scan_root = root
                    .clone()
                    .or_else(|| doc.as_ref().and_then(|d| d.parent().map(Path::to_path_buf)));
                let Some(scan_root) = scan_root else { continue };
                match diagnostics(&scan_root) {
                    Ok(files) => {
                        let now: BTreeSet<PathBuf> = files.iter().map(|(p, _)| p.clone()).collect();
                        for (p, diags) in files {
                            notify(&mut output, &p, diags)?;
                        }
                        let before = published.entry(scan_root.clone()).or_default();
                        for gone in before.difference(&now) {
                            notify(&mut output, gone, vec![])?;
                        }
                        *before = now;
                    }
                    Err(e) => write_message(
                        &mut output,
                        &json!({"jsonrpc": "2.0", "method": "window/logMessage",
                                "params": {"type": 1, "message": format!("codeproof scan failed: {e:#}")}}),
                    )?,
                }
            }
            "shutdown" => {
                shutting_down = true;
                write_message(
                    &mut output,
                    &json!({"jsonrpc": "2.0", "id": id, "result": null}),
                )?;
            }
            "exit" => return Ok(if shutting_down { 0 } else { 1 }),
            _ => {
                if let Some(id) = id {
                    write_message(
                        &mut output,
                        &json!({"jsonrpc": "2.0", "id": id,
                                "error": {"code": -32601, "message": format!("method not found: {method}")}}),
                    )?;
                }
            }
        }
    }
    Ok(if shutting_down { 0 } else { 1 })
}

fn notify(output: &mut impl Write, path: &Path, diagnostics: Vec<Value>) -> Result<()> {
    write_message(
        output,
        &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                "params": {"uri": path_to_uri(path), "diagnostics": diagnostics}}),
    )
}
