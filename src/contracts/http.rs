use crate::config::ContractSpec;
use crate::contracts::{ContractAdapter, ContractRunConfig, check_json_fields};
use crate::exec::redact_secrets;
use crate::model::{ContractOutcome, ContractResult};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

const MAX_RESPONSE_BYTES: usize = 1024 * 1024; // 1 MiB bounded read

/// Zero-dependency HTTP/1.1 behavioral contract adapter (loopback-only by default).
pub struct HttpContractAdapter;

impl ContractAdapter for HttpContractAdapter {
    fn kind(&self) -> &str {
        "http"
    }

    fn evaluate(&self, spec: &ContractSpec, cfg: &ContractRunConfig) -> ContractResult {
        let start = Instant::now();
        match evaluate_http_inner(spec, cfg) {
            Ok((target, status, outcome, msg)) => ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target,
                outcome,
                status_code: Some(status),
                duration_ms: start.elapsed().as_millis() as u64,
                message: redact_secrets(&msg),
            },
            Err((target, err_msg)) => ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target,
                outcome: ContractOutcome::Error,
                status_code: None,
                duration_ms: start.elapsed().as_millis() as u64,
                message: redact_secrets(&err_msg),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedHttpUrl {
    host: String,
    port: u16,
    path_and_query: String,
    host_header: String,
    display_url: String,
}

fn evaluate_http_inner(
    spec: &ContractSpec,
    cfg: &ContractRunConfig,
) -> Result<(String, u16, ContractOutcome, String), (String, String)> {
    let raw_url = build_full_url(spec, cfg)?;
    let method = spec.method.trim().to_ascii_uppercase();
    one_line(&method, &raw_url).map_err(|e| (raw_url.escape_debug().to_string(), e))?;
    let parsed = parse_http_url(&raw_url).map_err(|e| (raw_url.clone(), e))?;

    if !is_loopback_host(&parsed.host) && !cfg.allow_remote {
        return Err((
            parsed.display_url.clone(),
            format!(
                "Refused non-loopback contract target host `{}`; pass --allow-remote-contracts to permit remote targets",
                parsed.host
            ),
        ));
    }

    let timeout_ms = if spec.timeout_ms > 0 {
        spec.timeout_ms
    } else {
        cfg.default_timeout_ms
    }
    .clamp(100, 60_000);
    let timeout = Duration::from_millis(timeout_ms);

    let addr_input = format!("{}:{}", parsed.host, parsed.port);
    let sock_addr = addr_input
        .to_socket_addrs()
        .map_err(|e| {
            (
                parsed.display_url.clone(),
                format!("DNS resolution failed: {e}"),
            )
        })?
        .next()
        .ok_or_else(|| {
            (
                parsed.display_url.clone(),
                format!("No socket address resolved for {addr_input}"),
            )
        })?;

    let mut stream = TcpStream::connect_timeout(&sock_addr, timeout).map_err(|e| {
        (
            parsed.display_url.clone(),
            format!("Connection failed: {e}"),
        )
    })?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let mut req = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: codeproof/0.5.0\r\n",
        parsed.path_and_query, parsed.host_header
    );

    let mut has_content_type = false;
    for (k, v) in &spec.headers {
        let clean_k = sanitize_header_piece(k);
        let clean_v = sanitize_header_piece(v);
        if clean_k.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        if !clean_k.is_empty() {
            req.push_str(&format!("{clean_k}: {clean_v}\r\n"));
        }
    }
    if let Some(body) = &spec.body {
        if !has_content_type && body.trim_start().starts_with('{') {
            req.push_str("Content-Type: application/json\r\n");
        }
        req.push_str(&format!("Content-Length: {}\r\n\r\n{}", body.len(), body));
    } else {
        req.push_str("\r\n");
    }

    stream.write_all(req.as_bytes()).map_err(|e| {
        (
            parsed.display_url.clone(),
            format!("Request write failed: {e}"),
        )
    })?;
    let _ = stream.flush();

    let (raw_bytes, ended) = read_bounded_response(&mut stream, timeout, method == "HEAD")
        .map_err(|e| {
            (
                parsed.display_url.clone(),
                format!("Response read failed: {e}"),
            )
        })?;
    let resp = parse_http_response(&raw_bytes).map_err(|e| (parsed.display_url.clone(), e))?;
    let status = resp.status;
    let headers_lower = resp.headers;
    let body_bytes = resp.body;
    let bodiless = method == "HEAD" || no_body_follows(status);
    if !bodiless && let Err(why) = whole_body(&headers_lower, &body_bytes, ended, timeout) {
        return Err((parsed.display_url.clone(), why));
    }

    let decoded_body = if headers_lower
        .iter()
        .any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"))
    {
        decode_chunked(&body_bytes)
    } else {
        body_bytes
    };
    let body_text = String::from_utf8_lossy(&decoded_body).to_string();

    if status != spec.status() {
        return Ok((
            parsed.display_url,
            status,
            ContractOutcome::Failed,
            format!(
                "Expected HTTP status {}, got {} (body: {})",
                spec.status(),
                status,
                preview_body(&body_text)
            ),
        ));
    }

    if let Some(substr) = &spec.expect_body_contains
        && !body_text.contains(substr.as_str())
    {
        return Ok((
            parsed.display_url,
            status,
            ContractOutcome::Failed,
            format!(
                "HTTP {} matched, but response body did not contain `{substr}`",
                status
            ),
        ));
    }

    if !spec.expect_json_fields.is_empty() {
        let json_val: serde_json::Value = match serde_json::from_str(&body_text) {
            Ok(v) => v,
            Err(e) => {
                return Ok((
                    parsed.display_url,
                    status,
                    ContractOutcome::Failed,
                    format!("Expected valid JSON body for field assertions, parse failed: {e}"),
                ));
            }
        };
        if let Err(msg) = check_json_fields(&json_val, &spec.expect_json_fields) {
            return Ok((parsed.display_url, status, ContractOutcome::Failed, msg));
        }
    }

    Ok((
        parsed.display_url,
        status,
        ContractOutcome::Passed,
        format!("HTTP {status} satisfied all contract assertions"),
    ))
}

/// Refuses what would end the first line of the request: what follows would be
/// headers of its own, or a second request (1.0.0-rc.9 audit).
fn one_line(method: &str, url: &str) -> Result<(), String> {
    let of_token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if method.is_empty() || !method.chars().all(of_token) {
        return Err(format!(
            "`method` is not the name of an HTTP method: `{}`",
            method.escape_debug()
        ));
    }
    if url.chars().any(char::is_control) {
        return Err(
            "The address has a line break or another control character in it: write it as `%0D`, `%0A` or `%09` if it belongs there"
                .to_string(),
        );
    }
    Ok(())
}

fn build_full_url(
    spec: &ContractSpec,
    cfg: &ContractRunConfig,
) -> Result<String, (String, String)> {
    let trimmed = spec.path.trim();
    if has_own_address(spec) {
        return Ok(trimmed.to_string());
    }
    let Some(base) = &cfg.base_url else {
        return Err((
            trimmed.to_string(),
            "No contract base_url configured (pass --contract-base-url or set [contract_config].base_url)"
                .to_string(),
        ));
    };
    Ok(format!(
        "{}/{}",
        base.trim_end_matches('/'),
        trimmed.trim_start_matches('/')
    ))
}

/// Whether the contract names the server itself, and not only a path.
pub(crate) fn has_own_address(spec: &ContractSpec) -> bool {
    let path = spec.path.trim();
    path.starts_with("http://") || path.starts_with("https://")
}

fn parse_http_url(url: &str) -> Result<ParsedHttpUrl, String> {
    if url.starts_with("https://") {
        return Err(
            "HTTPS URLs require TLS termination via a loopback HTTP proxy in zero-dependency mode"
                .to_string(),
        );
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("Contract URL must start with http://, got `{url}`"))?;
    let (authority, path_and_query) = match rest.find(['/', '?', '#']) {
        Some(idx) if rest[idx..].starts_with('/') => (&rest[..idx], rest[idx..].to_string()),
        Some(idx) if rest[idx..].starts_with('?') => (&rest[..idx], format!("/{}", &rest[idx..])),
        Some(idx) => (&rest[..idx], "/".to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() {
        return Err(format!("Missing host in contract URL `{url}`"));
    }

    let (host, port) = if authority.starts_with('[') {
        let end_bracket = authority
            .find(']')
            .ok_or_else(|| format!("Malformed IPv6 host in `{url}`"))?;
        let inner_host = authority[1..end_bracket].to_string();
        let after = &authority[end_bracket + 1..];
        let port = if let Some(p_str) = after.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .map_err(|_| format!("Invalid port `{p_str}` in `{url}`"))?
        } else {
            80
        };
        (inner_host, port)
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        let port = p_str
            .parse::<u16>()
            .map_err(|_| format!("Invalid port `{p_str}` in `{url}`"))?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), 80)
    };

    Ok(ParsedHttpUrl {
        host,
        port,
        path_and_query,
        host_header: authority.to_string(),
        display_url: url.to_string(),
    })
}

pub fn is_loopback_host(host: &str) -> bool {
    let lower = host
        .trim()
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    matches!(lower.as_str(), "127.0.0.1" | "localhost" | "::1")
}

fn sanitize_header_piece(s: &str) -> String {
    s.chars()
        .filter(|c| *c != '\r' && *c != '\n')
        .collect::<String>()
        .trim()
        .to_string()
}

/// Why reading an answer stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    Closed,
    Timeout,
    /// At the most that is read.
    Full,
}

/// What the server sends within `timeout`, which is for the whole response: a
/// server that sends a byte now and then would otherwise hold the run for as
/// long as it likes. Also why it stopped.
fn read_bounded_response(
    stream: &mut TcpStream,
    timeout: std::time::Duration,
    head: bool,
) -> std::io::Result<(Vec<u8>, Ended)> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    let until = std::time::Instant::now() + timeout;
    let mut ends = None;
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            if out.is_empty() {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            return Ok((out, Ended::Timeout));
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut buf) {
            Ok(0) => return Ok((out, Ended::Closed)),
            Ok(n) => {
                let remaining = MAX_RESPONSE_BYTES.saturating_sub(out.len());
                if remaining == 0 {
                    return Ok((out, Ended::Full));
                }
                let take = n.min(remaining);
                out.extend_from_slice(&buf[..take]);
                if take < n {
                    return Ok((out, Ended::Full));
                }
                // A server that keeps the connection open is not waited for.
                if ends.is_none() {
                    ends = end_of(&out, head);
                }
                let complete = match ends {
                    Some(Ends::At(n)) => out.len() >= n,
                    Some(Ends::Chunks(start)) => {
                        out.ends_with(b"\r\n\r\n") && last_chunk_is_there(&out[start..])
                    }
                    Some(Ends::WithTheConnection) | None => false,
                };
                if complete {
                    return Ok((out, Ended::Closed));
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                if out.is_empty() {
                    return Err(e);
                }
                return Ok((out, Ended::Timeout));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Whether an answer with this status has headers alone.
fn no_body_follows(status: u16) -> bool {
    status == 204 || status == 304 || status < 200
}

/// Where an answer ends, by what its headers say.
enum Ends {
    /// After this many bytes in all.
    At(usize),
    /// With the last of the chunks that start here.
    Chunks(usize),
    WithTheConnection,
}

/// `None` while the headers are not all there.
fn end_of(raw: &[u8], head: bool) -> Option<Ends> {
    let answer = parse_http_response(raw).ok()?;
    let start = raw.len() - answer.body.len();
    let value = |name: &str| {
        let found = answer.headers.iter().find(|(k, _)| k == name);
        found.map(|(_, v)| v.as_str())
    };
    Some(if head || no_body_follows(answer.status) {
        Ends::At(start)
    } else if let Some(coding) = value("transfer-encoding") {
        if coding.to_ascii_lowercase().contains("chunked") {
            Ends::Chunks(start)
        } else {
            Ends::WithTheConnection
        }
    } else {
        match value("content-length").and_then(|v| v.parse::<usize>().ok()) {
            Some(n) => Ends::At(start.saturating_add(n)),
            None => Ends::WithTheConnection,
        }
    })
}

/// Whether the body is all there: what a cut-off answer holds says nothing
/// of the rest. One that ends when the connection does, or a stream of
/// events, is taken as it is.
fn whole_body(
    headers: &[(String, String)],
    body: &[u8],
    ended: Ended,
    timeout: std::time::Duration,
) -> Result<(), String> {
    let value = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v);
    let stream = value("content-type").is_some_and(|v| v.starts_with("text/event-stream"));
    if ended == Ended::Full || stream {
        return Ok(());
    }
    let chunked =
        value("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let length = value("content-length").and_then(|v| v.parse::<usize>().ok());
    let whole = if chunked {
        last_chunk_is_there(body)
    } else if let Some(n) = length {
        body.len() >= n
    } else {
        ended == Ended::Closed
    };
    match (whole, ended) {
        (true, _) => Ok(()),
        (false, Ended::Timeout) => Err(format!(
            "The response did not end within {} ms",
            timeout.as_millis()
        )),
        (false, _) => Err("The connection closed before the response was complete".to_string()),
    }
}

/// Follows the chunks to the one of size 0.
fn last_chunk_is_there(raw: &[u8]) -> bool {
    let mut rest = raw;
    while let Some(eol) = rest.windows(2).position(|w| w == b"\r\n") {
        let line = String::from_utf8_lossy(&rest[..eol]);
        let hex = line.split(';').next().unwrap_or("").trim();
        match usize::from_str_radix(hex, 16) {
            Ok(0) => return true,
            Ok(n) => match n.checked_add(eol + 4).and_then(|end| rest.get(end..)) {
                Some(after) => rest = after,
                None => return false,
            },
            Err(_) => return false,
        }
    }
    false
}

struct ParsedHttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// The answer, without the interim ones before it (`100 Continue`,
/// `103 Early Hints`).
fn parse_http_response(raw: &[u8]) -> Result<ParsedHttpResponse, String> {
    let mut rest = raw;
    loop {
        let (answer, body) = parse_one_response(rest)?;
        if !(100..200).contains(&answer.status) || answer.status == 101 {
            return Ok(ParsedHttpResponse {
                body: body.to_vec(),
                ..answer
            });
        }
        if body.is_empty() {
            return Err(format!(
                "The server sent an interim response ({}) and no other",
                answer.status
            ));
        }
        rest = body;
    }
}

/// The first answer in `raw`, and what is below its headers.
fn parse_one_response(raw: &[u8]) -> Result<(ParsedHttpResponse, &[u8]), String> {
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| (pos, 4))
        .or_else(|| {
            raw.windows(2)
                .position(|w| w == b"\n\n")
                .map(|pos| (pos, 2))
        })
        .ok_or_else(|| "Malformed HTTP response: missing header terminator".to_string())?;

    let header_bytes = &raw[..sep.0];
    let body_bytes = &raw[sep.0 + sep.1..];
    let header_str = String::from_utf8_lossy(header_bytes);
    let mut lines = header_str.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| "Empty HTTP response".to_string())?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("Invalid HTTP status line `{status_line}`"))?;

    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }

    let answer = ParsedHttpResponse {
        status,
        headers,
        body: Vec::new(),
    };
    Ok((answer, body_bytes))
}

fn decode_chunked(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < raw.len() {
        let Some(crlf_rel) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&raw[pos..pos + crlf_rel]);
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
            break;
        };
        pos += crlf_rel + 2;
        // The length is the server's word: up to `usize::MAX`.
        if chunk_len == 0 || chunk_len > raw.len() - pos {
            break;
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
        if raw[pos..].starts_with(b"\r\n") {
            pos += 2;
        }
    }
    out
}

fn preview_body(body: &str) -> String {
    let trimmed = body.trim();
    crate::analyzer::clip_chars(trimmed, 120)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::run_requirement_contracts;
    use crate::exec::ExecutionPolicy;
    use std::collections::BTreeMap;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn refuses_remote_host_without_allow_remote() {
        let spec = ContractSpec {
            name: "remote health".to_string(),
            requirement_id: "REQ-01".to_string(),
            kind: "http".to_string(),
            method: "GET".to_string(),
            path: "http://example.com/health".to_string(),
            body: None,
            headers: BTreeMap::new(),
            expected_status: 200,
            expect_body_contains: None,
            expect_json_fields: BTreeMap::new(),
            timeout_ms: 1000,
            command: None,
            expected_exit_code: None,
            expect_stdout_contains: None,
            expect_stderr_contains: None,
            db_path: None,
            query: None,
            expect_row_count: None,
        };
        let cfg = ContractRunConfig {
            enabled: true,
            base_url: None,
            allow_remote: false,
            default_timeout_ms: 1000,
            ..ContractRunConfig::default()
        };
        let results = run_requirement_contracts(&[spec], &ExecutionPolicy::trusted_local(), &cfg);
        assert_eq!(results[0].outcome, ContractOutcome::Error);
        assert!(results[0].message.contains("Refused non-loopback"));
    }

    #[test]
    fn executes_loopback_http_contract_against_real_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = conn.read(&mut req_buf);
                let body = r#"{"valid":false,"error":"TOKEN_EXPIRED"}"#;
                let resp = format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = conn.write_all(resp.as_bytes());
            }
        });

        let mut expected_json = BTreeMap::new();
        expected_json.insert("valid".to_string(), serde_json::Value::Bool(false));
        expected_json.insert(
            "error".to_string(),
            serde_json::Value::String("TOKEN_EXPIRED".to_string()),
        );

        let spec = ContractSpec {
            name: "reject expired token".to_string(),
            requirement_id: "AUTH-01".to_string(),
            kind: "http".to_string(),
            method: "POST".to_string(),
            path: "/verify".to_string(),
            body: Some(r#"{"token":"expired"}"#.to_string()),
            headers: BTreeMap::new(),
            expected_status: 401,
            expect_body_contains: Some("TOKEN_EXPIRED".to_string()),
            expect_json_fields: expected_json,
            timeout_ms: 2000,
            command: None,
            expected_exit_code: None,
            expect_stdout_contains: None,
            expect_stderr_contains: None,
            db_path: None,
            query: None,
            expect_row_count: None,
        };
        let cfg = ContractRunConfig {
            enabled: true,
            base_url: Some(format!("http://{}", addr)),
            allow_remote: false,
            default_timeout_ms: 2000,
            ..ContractRunConfig::default()
        };
        let results = run_requirement_contracts(&[spec], &ExecutionPolicy::trusted_local(), &cfg);
        assert_eq!(results[0].outcome, ContractOutcome::Passed);
        assert_eq!(results[0].status_code, Some(401));
    }
}
