//! `ExecutionMode::Brokered`: run repository commands through the Sandbox
//! broker's `broker.exec/v1` contract (`broker exec --request --result`).
//!
//! The broker runs the command in its OS sandbox (Seatbelt on macOS,
//! bubblewrap + seccomp + Landlock on Linux) with no network except the
//! `[[egress]]` ids named here, and records the session in its audit log.
//! It shares the host kernel: it is not a boundary for hostile multi-tenant
//! code, and it does not stop a command from misusing what it is granted.
//!
//! Fail closed: if the broker is missing, its sandbox layers are not all
//! up, or it refuses or cannot run a request, the run is an error, never a
//! test result and never a fallback to trusted-local execution.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CONTRACT: &str = "broker.exec/v1";

/// How to reach the broker and which of its egress grants a run may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokerConfig {
    /// The `broker` binary (`CODEPROOF_BROKER`, default `broker` on `PATH`).
    pub binary: PathBuf,
    /// Ids of `[[egress]]` entries in the host's `broker.toml`
    /// (`CODEPROOF_BROKER_NETWORK`, comma-separated; default none).
    pub network: Vec<String>,
}

impl BrokerConfig {
    pub fn from_env() -> Self {
        let binary = std::env::var_os("CODEPROOF_BROKER")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("broker"));
        let network = std::env::var("CODEPROOF_BROKER_NETWORK")
            .map(|v| parse_network(&v))
            .unwrap_or_default();
        Self { binary, network }
    }
}

fn parse_network(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Asks the broker what it can run and returns its policy digest. Errors
/// unless it speaks `broker.exec/v1`, offers the `broker` tier and every
/// required sandbox layer is up.
pub fn probe(cfg: &BrokerConfig) -> Result<String> {
    let out = std::process::Command::new(&cfg.binary)
        .args(["capabilities", "--json"])
        .output()
        .with_context(|| {
            format!(
                "ExecutionMode::Brokered requires the Sandbox broker (`{}`); refusing to fall back to trusted-local",
                cfg.binary.display()
            )
        })?;
    if !out.status.success() {
        bail!(
            "ExecutionMode::Brokered: `broker capabilities` failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let caps: Value = serde_json::from_slice(&out.stdout)
        .context("ExecutionMode::Brokered: unparseable `broker capabilities --json`")?;
    check_capabilities(&caps)
}

/// The checks behind [`probe`], on an already-parsed capabilities document.
pub fn check_capabilities(caps: &Value) -> Result<String> {
    let has = |key: &str, want: &str| {
        caps[key]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(want)))
    };
    if !has("contract_versions", CONTRACT) {
        bail!("ExecutionMode::Brokered: the broker does not offer {CONTRACT}");
    }
    if !has("isolation", "broker") {
        bail!("ExecutionMode::Brokered: the broker does not offer the `broker` isolation tier");
    }
    let layers = caps["layers"]
        .as_array()
        .context("ExecutionMode::Brokered: capabilities list no sandbox layers")?;
    if layers.is_empty() {
        bail!("ExecutionMode::Brokered: capabilities list no sandbox layers");
    }
    for l in layers {
        let required = l["required"].as_bool().unwrap_or(true);
        if required && l["ok"].as_bool() != Some(true) {
            bail!(
                "ExecutionMode::Brokered: required sandbox layer `{}` is not available",
                l["name"].as_str().unwrap_or("?")
            );
        }
    }
    let digest = caps["policy_digest"].as_str().unwrap_or_default();
    if !digest.starts_with("sha256:") || digest.len() != 71 {
        bail!("ExecutionMode::Brokered: capabilities carry no policy digest");
    }
    Ok(digest.to_string())
}

/// Builds the `broker.exec/v1` request for one command in `workspace`.
pub fn build_request(
    cfg: &BrokerConfig,
    command: &str,
    workspace: &Path,
    env: &[(String, String)],
    timeout: Duration,
    policy_digest: &str,
) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let wall = timeout.as_secs().max(1);
    let env: serde_json::Map<String, Value> = env
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    json!({
        "version": CONTRACT,
        "workspace_id": "codeproof",
        "workload_id": "verify",
        "attempt_id": format!("{}-{}", std::process::id(), now.as_nanos()),
        "argv": ["sh", "-c", command],
        "env": env,
        "workspace": workspace.display().to_string(),
        "inputs": [],
        "outputs": [],
        "network": cfg.network,
        "mcp_servers": [],
        "credentials": [],
        "limits": {"wall_secs": wall},
        "isolation": "broker",
        "policy_digest": policy_digest,
        "not_after": now.as_secs() + wall + 60,
        "cancellation": {"grace_secs": 5},
    })
}

/// What a finished `broker exec` reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub passed: bool,
    pub timed_out: bool,
    pub exit_code: i32,
    /// The broker's `evidence_digest` (Sandbox ADR-060), binding this
    /// outcome to the executable, inputs, effective policy, end state and
    /// outputs, and also on the broker's hash-chained audit. Absent from
    /// brokers that predate `exec_evidence/v1`.
    pub evidence_digest: Option<String>,
}

/// The `failure.reason` codes of a `failed` result that are verdicts about
/// the command (Sandbox ADR-060 class `workload`). Any other reason on a
/// `failed` result (for example `memory_limit`) means the command did not
/// finish, so it is an error, never a failing test.
const VERDICT_REASONS: [&str; 3] = ["nonzero_exit", "signalled", "output_invalid"];

fn evidence_digest(result: &Value) -> Result<Option<String>> {
    match result.get("evidence_digest") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(d))
            if d.len() == 71
                && d.starts_with("sha256:")
                && d[7..]
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            Ok(Some(d.clone()))
        }
        Some(_) => bail!("ExecutionMode::Brokered: malformed `evidence_digest` in the result"),
    }
}

/// Refuses a result that names another attempt than `request` did: it says
/// nothing about this command. A broker that names none is an older one.
pub fn check_attempt(request: &Value, result: &Value) -> Result<()> {
    match result.get("attempt_id") {
        None | Some(Value::Null) => Ok(()),
        named if named == request.get("attempt_id") => Ok(()),
        Some(other) => bail!(
            "ExecutionMode::Brokered: the result is about another attempt ({other}), not this one ({})",
            request["attempt_id"]
        ),
    }
}

/// Reads a `broker.exec/v1` result. `refused` (including
/// `executable_missing`; the request's executable is `sh`) and `error` (and
/// anything unknown) are errors: nothing trustworthy ran. A `failed` result
/// is a failing test only for a [`VERDICT_REASONS`] reason.
pub fn interpret_result(result: &Value) -> Result<Outcome> {
    if result["version"].as_str() != Some(CONTRACT) {
        bail!("ExecutionMode::Brokered: result is not {CONTRACT}");
    }
    let state = result["state"].as_str().unwrap_or_default();
    let code = result["exit_code"].as_i64().map(|c| c as i32);
    let reason = result["failure"]["reason"].as_str().unwrap_or("none");
    if !result["exit_code"].is_null() && code.is_none() {
        bail!(
            "ExecutionMode::Brokered: the result's exit code is no whole number ({})",
            result["exit_code"]
        );
    }
    match state {
        "succeeded" if !matches!(reason, "none" | "") => bail!(
            "ExecutionMode::Brokered: the result contradicts itself (state `succeeded`, reason `{reason}`)"
        ),
        "succeeded" if code.is_some_and(|c| c != 0) => bail!(
            "ExecutionMode::Brokered: the result contradicts itself (state `succeeded`, exit code {})",
            code.unwrap_or_default()
        ),
        "failed" if reason == "nonzero_exit" && code == Some(0) => bail!(
            "ExecutionMode::Brokered: the result contradicts itself (reason `nonzero_exit`, exit code 0)"
        ),
        "succeeded" => Ok(Outcome {
            passed: true,
            timed_out: false,
            exit_code: 0,
            evidence_digest: evidence_digest(result)?,
        }),
        "failed" if VERDICT_REASONS.contains(&reason) => Ok(Outcome {
            passed: false,
            timed_out: false,
            // Never 0: the command was cut short, or its output refused.
            exit_code: code.filter(|c| *c != 0).unwrap_or(1),
            evidence_digest: evidence_digest(result)?,
        }),
        "failed" => bail!(
            "ExecutionMode::Brokered: the command did not finish (reason `{reason}`): {}",
            result["failure"]["message"].as_str().unwrap_or("")
        ),
        "timed_out" | "expired" => Ok(Outcome {
            passed: false,
            timed_out: true,
            exit_code: -1,
            evidence_digest: evidence_digest(result)?,
        }),
        _ => bail!(
            "ExecutionMode::Brokered: the broker did not run the command (state `{}`, reason `{}`): {}",
            if state.is_empty() { "missing" } else { state },
            result["failure"]["reason"].as_str().unwrap_or("none"),
            result["failure"]["message"].as_str().unwrap_or("")
        ),
    }
}

/// Copies `root` into `dst` for a broker workspace, leaving out `.git`
/// (the broker refuses a workspace inside a repository, so hooks and git
/// config stay out of the sandbox's writable root) and build output in
/// directories named `target`.
/// Symlinks are recreated as links; the sandbox still decides what they
/// may reach. Files keep their modification times, so build tools do not
/// take them all for changed.
pub fn stage_workspace(root: &Path, dst: &Path) -> Result<()> {
    for entry in std::fs::read_dir(root).with_context(|| format!("read {}", root.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" || is_build_output(root, &name) {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let ty = entry.file_type()?;
        if ty.is_dir() {
            std::fs::create_dir(&to)?;
            stage_workspace(&from, &to)?;
        } else if ty.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(&from)?, &to)?;
        } else if ty.is_file() {
            crate::exec::copy_file_faithfully(&from, &to)?;
        }
    }
    Ok(())
}

/// Whether `name` in `parent` is a `target` directory of build output: git
/// ignores everything in it, or Cargo marked it. A package named `target`
/// is source, and leaving it out would run other tests than the project has
/// (1.0.0-rc.3 audit).
fn is_build_output(parent: &Path, name: &std::ffi::OsStr) -> bool {
    name == "target"
        && crate::git::holds_only_ignored(parent, name)
            .unwrap_or_else(|| parent.join(name).join("CACHEDIR.TAG").is_file())
}

#[cfg(test)]
mod tests;
