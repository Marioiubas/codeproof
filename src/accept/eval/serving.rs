//! Reference adapter for OpenAI-compatible model servers.
//!
//! `eval model --endpoint <BASE_URL> --endpoint-model <NAME>` produces the
//! predictions itself instead of reading them or running a runner. The
//! adapter sends each dataset item to `<BASE_URL>/chat/completions`, the
//! API that vLLM, Ollama, llama.cpp's server, TGI, LM Studio and hosted
//! OpenAI-compatible services expose. It then writes the usual prediction
//! JSONL, which is recorded with its digest like any other.
//!
//! - The item's `input` is the user message. An input that is already an
//!   array of `{role, content}` messages is sent as is.
//! - Sampling is pinned: `temperature` defaults to 0 and `seed` is sent
//!   when given. Servers may still be non-deterministic, so repeated
//!   trials (`eval trials`) remain the way to measure variance.
//! - The report says what was sent: temperature, seed, token limit, and of a
//!   system prompt the SHA-256 and the length, never the text. Without that,
//!   a prompt that holds the answers left no trace (1.0.0-rc.11 audit).
//! - The API key is read from an environment variable named on the command
//!   line and handed to `curl` through its standard input, so it appears
//!   neither in process arguments nor in any file or report. The user's own
//!   `~/.curlrc` is not read, and a server on this machine is asked without a
//!   proxy, which would read the key.
//! - Plain `http://` is accepted only for loopback hosts; anything else
//!   must be `https://`.
//! - Every response's `model` field is recorded. A server that answers as
//!   a different model than the one requested makes the evaluation
//!   inconclusive: the report would otherwise be about the wrong model.

use super::model::Dataset;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct EndpointOptions {
    /// Base URL ending before `/chat/completions`, e.g. `http://127.0.0.1:8000/v1`.
    pub base_url: String,
    pub model: String,
    /// Name of the environment variable holding the API key, if any.
    pub api_key_env: Option<String>,
    pub system: Option<String>,
    pub temperature: f64,
    pub max_tokens: Option<u64>,
    pub seed: Option<u64>,
    pub timeout_secs: u64,
    /// Prices per million tokens, to fill `cost_usd`.
    pub usd_per_mtok_in: Option<f64>,
    pub usd_per_mtok_out: Option<f64>,
}

impl Default for EndpointOptions {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            model: String::new(),
            api_key_env: None,
            system: None,
            temperature: 0.0,
            max_tokens: None,
            seed: None,
            timeout_secs: 120,
            usd_per_mtok_in: None,
            usd_per_mtok_out: None,
        }
    }
}

/// What happened while calling the endpoint.
#[derive(Debug, Clone, Default)]
pub struct EndpointRun {
    pub requests: usize,
    pub errors: usize,
    /// Distinct `model` values the server reported.
    pub served_models: BTreeSet<String>,
    /// Answers that did not say which model gave them.
    pub unnamed: usize,
    /// The URL actually called, without credentials.
    pub url: String,
    /// What every request said beside the question, as [`annotate`] records it.
    pub sent: BTreeMap<String, String>,
}

/// What `opts` sends with every item. A setting that is left to the server is
/// said to be.
fn sent(opts: &EndpointOptions) -> BTreeMap<String, String> {
    let number = |n: Option<u64>| n.map_or("not sent".to_string(), |n| n.to_string());
    let mut sent = BTreeMap::from([
        ("temperature".to_string(), opts.temperature.to_string()),
        ("sampling_seed".to_string(), number(opts.seed)),
        ("max_tokens".to_string(), number(opts.max_tokens)),
        ("system_prompt".to_string(), "not sent".to_string()),
    ]);
    if let Some(system) = &opts.system {
        let digest = crate::accept::evidence::sha256_hex(system.as_bytes());
        for (key, value) in [
            ("system_prompt", "sent".to_string()),
            ("system_prompt_sha256", format!("sha256:{digest}")),
            ("system_prompt_bytes", system.len().to_string()),
        ] {
            sent.insert(key.into(), value);
        }
    }
    sent
}

impl EndpointRun {
    /// Whether every response named the requested model (or a dated
    /// variant of it, as hosted APIs do: `gpt-x` → `gpt-x-2026-01-01`).
    /// Any other ending names another model: `m1-mini` is not `m1`, and
    /// neither is `m1-5-20260101`, a later version.
    pub fn model_matches(&self, requested: &str) -> bool {
        // `20260101`, `2026-01-01`, `01-01`, `2601`, `0613` or a build, `001`.
        let is_release = |v: &str| {
            let digits: Vec<usize> = v.split('-').map(str::len).collect();
            v.chars().all(|c| c.is_ascii_digit() || c == '-')
                && match digits[..] {
                    [4 | 6 | 8] | [4, 2, 2] | [2, 2] => true,
                    [3] => v.starts_with('0'),
                    _ => false,
                }
        };
        // An alias for the latest release is answered by that release.
        let base = requested.strip_suffix("-latest").unwrap_or(requested);
        let dated = |m: &str| {
            m.strip_prefix(base)
                .and_then(|rest| rest.strip_prefix(['-', '@']))
                .is_some_and(is_release)
        };
        self.unnamed == 0
            && !self.served_models.is_empty()
            && self
                .served_models
                .iter()
                .all(|m| m == requested || dated(m))
    }
}

/// The URL to call, after checking its scheme and host.
pub fn chat_url(base: &str) -> Result<String> {
    let base = base.trim().trim_end_matches('/');
    let (scheme, rest) = base
        .split_once("://")
        .context("endpoint must be an http(s) URL")?;
    let authority = rest.split('/').next().unwrap_or_default();
    // Also where a `/` in the password ends the authority before the `@`.
    if authority.contains('@') || crate::accept::shown_url(base) != base {
        bail!("credentials in the endpoint URL are refused; use --api-key-env");
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default().to_string()
    } else {
        authority.split(':').next().unwrap_or_default().to_string()
    };
    if host.is_empty() {
        bail!("endpoint URL has no host");
    }
    let loopback = host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    match scheme.to_ascii_lowercase().as_str() {
        "https" => {}
        "http" if loopback => {}
        "http" => bail!("plain http is accepted only for loopback hosts; use https for {host}"),
        other => bail!("unsupported endpoint scheme {other:?}"),
    }
    if base.ends_with("/chat/completions") {
        Ok(base.to_string())
    } else {
        Ok(format!("{base}/chat/completions"))
    }
}

fn messages(input: &Value, system: Option<&str>) -> Value {
    let mut msgs = Vec::new();
    if let Some(s) = system {
        msgs.push(json!({"role": "system", "content": s}));
    }
    let is_chat = input.as_array().is_some_and(|a| {
        !a.is_empty()
            && a.iter()
                .all(|m| m.get("role").is_some() && m.get("content").is_some())
    });
    if is_chat {
        msgs.extend(input.as_array().into_iter().flatten().cloned());
    } else {
        let text = match input {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        msgs.push(json!({"role": "user", "content": text}));
    }
    Value::Array(msgs)
}

fn escape_config(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// One request: `(status, body)`.
fn post(url: &str, body: &[u8], key: Option<&str>, timeout: u64) -> Result<(u16, String)> {
    let dir = tempfile::tempdir()?;
    let req = dir.path().join("request.json");
    let resp = dir.path().join("response.json");
    std::fs::write(&req, body)?;
    let mut child = crate::accept::curl(url)
        .args(["-sS", "--proto", "=https,http", "--max-time"])
        .arg(timeout.to_string())
        .args(["-X", "POST", "-H", "Content-Type: application/json"])
        .arg("--data-binary")
        .arg(format!("@{}", req.display()))
        .arg("-o")
        .arg(&resp)
        .args(["-w", "%{http_code}", "-K", "-"])
        .arg(url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to start curl (needed for --endpoint)")?;
    {
        let mut stdin = child.stdin.take().context("curl stdin")?;
        if let Some(k) = key {
            writeln!(
                stdin,
                "header = \"Authorization: Bearer {}\"",
                escape_config(k)
            )?;
        }
    }
    let out = child.wait_with_output()?;
    let code: u16 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    if !out.status.success() && code == 0 {
        bail!(
            "request failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let text = std::fs::read_to_string(&resp).unwrap_or_default();
    Ok((code, text))
}

/// The key in the environment variable `var`. A line end after it is of the
/// file it was read from; any other control character would end the header, or
/// begin another. No message shows the value.
fn api_key(var: &str) -> Result<String> {
    let key = match std::env::var(var) {
        Ok(key) => key,
        Err(std::env::VarError::NotPresent) => {
            bail!("environment variable {var} (API key) is not set")
        }
        Err(std::env::VarError::NotUnicode(_)) => {
            bail!("the API key in {var} is not text (UTF-8)")
        }
    };
    let key = key.trim_end_matches(['\r', '\n']);
    if key.contains(char::is_control) {
        bail!(
            "the API key in {var} has a line end or another control character inside it: set the variable to the key alone"
        );
    }
    Ok(key.to_string())
}

/// Calls the endpoint for every item and writes prediction JSONL.
pub fn run_endpoint(ds: &Dataset, opts: &EndpointOptions, out: &Path) -> Result<EndpointRun> {
    let url = chat_url(&opts.base_url)?;
    let key = opts.api_key_env.as_deref().map(api_key).transpose()?;
    let mut run = EndpointRun {
        url: url.clone(),
        sent: sent(opts),
        ..Default::default()
    };
    let mut lines = String::new();
    for item in &ds.items {
        let mut body = json!({
            "model": opts.model,
            "messages": messages(&item.input, opts.system.as_deref()),
            "temperature": opts.temperature,
            "stream": false,
        });
        if let Some(m) = opts.max_tokens {
            body["max_tokens"] = m.into();
        }
        if let Some(s) = opts.seed {
            body["seed"] = s.into();
        }
        let started = Instant::now();
        let result = post(
            &url,
            &serde_json::to_vec(&body)?,
            key.as_deref(),
            opts.timeout_secs,
        );
        let latency_ms = started.elapsed().as_secs_f64() * 1000.0;
        run.requests += 1;
        let mut pred = json!({"id": item.id, "latency_ms": latency_ms});
        let error = match result {
            Err(e) => Some(format!("{e:#}")),
            Ok((code, text)) if !(200..300).contains(&code) => Some(format!(
                "HTTP {code}: {}",
                text.chars().take(200).collect::<String>()
            )),
            Ok((_, text)) => match serde_json::from_str::<Value>(&text) {
                Err(_) => Some("response is not JSON".into()),
                Ok(v) => {
                    let named = v.get("model").and_then(Value::as_str);
                    if let Some(m) = named {
                        run.served_models.insert(m.to_string());
                    }
                    let ended = v.pointer("/choices/0/finish_reason");
                    let ended = ended.and_then(Value::as_str);
                    if let Some(why) = ended {
                        pred["finish_reason"] = why.into();
                    }
                    match v
                        .pointer("/choices/0/message/content")
                        .and_then(Value::as_str)
                    {
                        Some(content) => {
                            run.unnamed += usize::from(named.is_none());
                            pred["output"] = content.into();
                            let toks =
                                |k: &str| v.pointer(&format!("/usage/{k}")).and_then(Value::as_f64);
                            if let (Some(pin), Some(pout), Some(i), Some(o)) = (
                                opts.usd_per_mtok_in,
                                opts.usd_per_mtok_out,
                                toks("prompt_tokens"),
                                toks("completion_tokens"),
                            ) {
                                pred["cost_usd"] = ((i * pin + o * pout) / 1e6).into();
                            }
                            None
                        }
                        None => Some(format!(
                            "response has no choices[0].message.content{}",
                            ended.map_or(String::new(), |e| format!(" (finish_reason {e:?})"))
                        )),
                    }
                }
            },
        };
        if let Some(e) = error {
            run.errors += 1;
            pred["error"] = e.into();
        }
        lines.push_str(&serde_json::to_string(&pred)?);
        lines.push('\n');
    }
    crate::output::write_file(out, lines)?;
    Ok(run)
}

/// Says that a command of the user made the predictions: what it asked the
/// model for is known to nobody but that command.
pub fn annotate_runner(
    mut report: crate::accept::evidence::AcceptanceReport,
) -> crate::accept::evidence::AcceptanceReport {
    for c in &mut report.checks {
        c.attributes
            .insert("predictions_from".into(), "runner".into());
    }
    report.limitations.push(
        "predictions were made by the command given with --runner: what it sent to the model (temperature, seed, token limit, system prompt) is not recorded here".into(),
    );
    report
}

/// Records the endpoint on every check and refuses to pass a report whose
/// answers came from another model than the one requested.
pub fn annotate(
    mut report: crate::accept::evidence::AcceptanceReport,
    run: &EndpointRun,
    requested: &str,
) -> crate::accept::evidence::AcceptanceReport {
    use crate::accept::evidence::CheckVerdict;
    let served = run
        .served_models
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    let mismatch = if run.requests > run.errors && !run.model_matches(requested) {
        Some(if run.served_models.is_empty() {
            "the server did not report which model answered".to_string()
        } else if run.unnamed > 0 {
            format!(
                "{} answer(s) did not report which model gave them",
                run.unnamed
            )
        } else {
            format!("requested model {requested:?} but the server answered as {served:?}")
        })
    } else {
        None
    };
    let sent = |key: &str| run.sent.get(key).map_or("not recorded", String::as_str);
    let prompt = match run.sent.get("system_prompt_sha256") {
        Some(digest) => format!(
            "the system prompt {digest} ({} bytes)",
            sent("system_prompt_bytes")
        ),
        None => format!("system prompt {}", sent("system_prompt")),
    };
    // The first is the score. The gate shows a reason with this mark as a
    // warning.
    if let Some(c) = report.checks.first_mut()
        && run.sent.contains_key("system_prompt_sha256")
    {
        c.reasons.push(format!(
            "{}every request had {prompt} before the question: the score is of the model with that prompt, and its text is not in the report, so ask for it",
            crate::limitations::MARK
        ));
    }
    for c in &mut report.checks {
        c.attributes.extend(run.sent.clone());
        c.attributes.insert("endpoint".into(), run.url.clone());
        c.attributes
            .insert("endpoint_model".into(), requested.to_string());
        if !served.is_empty() {
            c.attributes.insert("served_model".into(), served.clone());
        }
        if let Some(m) = &mismatch {
            c.reasons.push(m.clone());
            // `info` too: without --min-score that is the verdict of a score,
            // and a policy's metric rule accepts it.
            if matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info) {
                c.verdict = CheckVerdict::Inconclusive;
            }
        }
    }
    report.limitations.push(format!(
        "predictions were generated by calling {} with temperature {}, seed {}, token limit {} and {prompt}, as recorded; the model identity is as reported by the server",
        run.url,
        sent("temperature"),
        sent("sampling_seed"),
        sent("max_tokens")
    ));
    report.refresh_verdict();
    report
}
