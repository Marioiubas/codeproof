//! Versioned verification API.
//!
//! `codeproof api` reads one JSON request per line on stdin and writes one
//! JSON response per line on stdout. The same requests can be handled in
//! process with [`handle`]. Requests and responses are stable within
//! `API_VERSION`; new methods and optional fields may be added, nothing is
//! removed or renamed without a version change.
//!
//! ```text
//! {"id": 1, "method": "gate", "params": {"policy": "codeproof.policy.toml", "reports": [".codeproof/report.json"]}}
//! {"id": 1, "api_version": "1", "ok": true, "result": { ...decision... }}
//! ```
//!
//! Methods that would run repository commands (`verify` without
//! `skip_tests`) are refused unless the server was started with
//! `--allow-exec`.

use crate::accept::evidence::{from_verification_report, load_any_report, load_report_checked};
use crate::accept::gate::{self, Approval, GateOptions};
use crate::accept::policy::Policy;
use crate::verifier::{VerifyOptions, scan_only, verify_project};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;

pub const API_VERSION: &str = "1";

#[derive(Debug, Clone, Deserialize)]
#[serde(from = "Envelope")]
pub struct ApiRequest {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

/// A request as it is written. A field that is not known is refused, as in
/// `params`: `strict` beside them was ignored, and the gate then decided
/// with less protection than was asked for (1.0.0-rc.6 audit).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    #[serde(default)]
    id: Value,
    method: String,
    #[serde(default)]
    params: Value,
    /// Clients for JSON-RPC send their version with every request.
    #[serde(default)]
    #[allow(dead_code)]
    jsonrpc: Option<serde::de::IgnoredAny>,
    /// Every response carries it, so a client may send it back.
    #[serde(default)]
    #[allow(dead_code)]
    api_version: Option<serde::de::IgnoredAny>,
}

impl From<Envelope> for ApiRequest {
    fn from(e: Envelope) -> Self {
        Self {
            id: e.id,
            method: e.method,
            params: e.params,
        }
    }
}

/// Parses a request, or says what is wrong with it.
pub(crate) fn parse_request(text: &[u8]) -> std::result::Result<ApiRequest, String> {
    let request = serde_json::from_slice(text).map_err(|e| {
        if e.is_data() {
            format!("invalid request: {e} (what a method takes goes into `params`)")
        } else {
            format!("request is not valid JSON: {e}")
        }
    })?;
    // In `params` the last of two is taken: `"strict": true, "strict": false`
    // decided with less than was asked for (1.0.0-rc.12).
    match std::str::from_utf8(text)
        .ok()
        .and_then(crate::schemas::repeated_key)
    {
        Some(key) => Err(format!("invalid request: it has the field {key:?} twice")),
        None => Ok(request),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiResponse {
    pub id: Value,
    pub api_version: &'static str,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    /// `invalid_request`, `unknown_method`, `forbidden`, `failed` or
    /// `deadline_exceeded`.
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct ApiConfig {
    pub allow_exec: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanParams {
    path: PathBuf,
    #[serde(default)]
    config: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyParams {
    path: PathBuf,
    #[serde(default)]
    config: Option<PathBuf>,
    #[serde(default)]
    skip_tests: bool,
    #[serde(default)]
    mutate: bool,
    #[serde(default)]
    max_mutants: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceParams {
    report: PathBuf,
}

/// A misspelt parameter is refused: ignoring `Strict` or `policy_diggest`
/// would decide with less protection than was asked for (1.0.0-rc.3).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GateParams {
    policy: PathBuf,
    reports: Vec<PathBuf>,
    #[serde(default)]
    policy_digest: Option<String>,
    #[serde(default)]
    changed_paths: Option<Vec<String>>,
    /// The policy's path in the repository, whose change is protected.
    /// Worked out from `policy` and `repo_root`; needed only for a copy of
    /// the policy kept outside the repository. One that contradicts what
    /// was worked out is refused (1.0.0-rc.4)
    #[serde(default)]
    policy_repo_path: Option<String>,
    /// The commit (or ref) that `changed_paths` was made against. With it,
    /// and `repo_root`, a change of `.gitattributes` counts only for the
    /// protected files that it has checked out in another way; without it,
    /// for every protected file below it (1.0.0-rc.9). So it does with a
    /// commit at which a listed `.gitattributes` was as it is now
    #[serde(default)]
    changed_paths_base: Option<String>,
    /// Changed paths that are, or were, submodules (1.0.0-rc.4)
    #[serde(default)]
    changed_submodules: Vec<String>,
    #[serde(default)]
    approval: Option<PathBuf>,
    #[serde(default)]
    approver_key: Option<PathBuf>,
    /// Work-tree root the changed paths are relative to (for v2 approvals)
    #[serde(default)]
    repo_root: Option<PathBuf>,
    /// Public key each report's signature is checked against (a report
    /// signed by it is graded `signed`; `require_signed_evidence` in the
    /// policy makes that mandatory)
    #[serde(default)]
    evidence_key: Option<PathBuf>,
    /// Decide strictly, as `gate --strict` does, even if the policy does not
    /// ask for it
    #[serde(default)]
    strict: bool,
}

fn params<T: for<'de> Deserialize<'de>>(v: &Value) -> std::result::Result<T, ApiError> {
    if !v.is_object() && !v.is_null() {
        return Err(ApiError {
            code: "invalid_request",
            message: "invalid params: `params` must be an object".to_string(),
        });
    }
    serde_json::from_value(v.clone()).map_err(|e| ApiError {
        code: "invalid_request",
        message: format!("invalid params: {e}"),
    })
}

/// Error code of a request that ran past its analysis deadline (v0.34).
pub const DEADLINE_EXCEEDED: &str = "deadline_exceeded";

fn failed(e: anyhow::Error) -> ApiError {
    ApiError {
        code: if crate::deadline::is_exceeded(&e) {
            DEADLINE_EXCEEDED
        } else {
            "failed"
        },
        message: format!("{e:#}"),
    }
}

/// Handles one request in process.
pub fn handle(req: &ApiRequest, cfg: &ApiConfig) -> ApiResponse {
    let result = dispatch(req, cfg);
    match result {
        Ok(v) => ApiResponse {
            id: req.id.clone(),
            api_version: API_VERSION,
            ok: true,
            result: Some(v),
            error: None,
        },
        Err(e) => ApiResponse {
            id: req.id.clone(),
            api_version: API_VERSION,
            ok: false,
            result: None,
            error: Some(e),
        },
    }
}

fn dispatch(req: &ApiRequest, cfg: &ApiConfig) -> std::result::Result<Value, ApiError> {
    match req.method.as_str() {
        "version" => Ok(json!({
            "tool_version": env!("CARGO_PKG_VERSION"),
            "api_version": API_VERSION,
            "report_schema": crate::model::REPORT_SCHEMA_VERSION,
            "acceptance_schema": crate::accept::ACCEPTANCE_SCHEMA_VERSION,
            "decision_schema": gate::DECISION_SCHEMA_VERSION,
            "methods": ["version", "scan", "verify", "evidence", "gate"],
        })),
        "scan" => {
            let p: ScanParams = params(&req.params)?;
            let r = scan_only(&p.path, p.config.as_deref()).map_err(failed)?;
            Ok(json!({
                "files_scanned": r.files.len(),
                "tests_found": r.tests.len(),
                "suppressed_findings": r.suppressed_findings,
                "unanalyzed": r.unanalyzed.iter().map(|(f, why)| json!({"file": f, "reason": why})).collect::<Vec<_>>(),
                "findings": r.findings,
            }))
        }
        "verify" => {
            let p: VerifyParams = params(&req.params)?;
            if (!p.skip_tests || p.mutate) && !cfg.allow_exec {
                return Err(ApiError {
                    code: "forbidden",
                    message: "verify runs repository commands; start `codeproof api --allow-exec` or pass skip_tests".into(),
                });
            }
            let mut o = VerifyOptions::for_path(p.path);
            o.config_path = p.config;
            o.run_tests = !p.skip_tests;
            o.run_mutation = p.mutate;
            if let Some(m) = p.max_mutants {
                o.max_mutants = m;
            }
            o.write_artifact = false;
            let report = verify_project(&o).map_err(failed)?;
            Ok(json!({
                "report": report,
                "acceptance": from_verification_report(&report),
            }))
        }
        "evidence" => {
            let p: EvidenceParams = params(&req.params)?;
            let r = load_any_report(&p.report).map_err(failed)?;
            serde_json::to_value(r).map_err(|e| failed(e.into()))
        }
        "gate" => {
            let p: GateParams = params(&req.params)?;
            let d = run_gate(p).map_err(failed)?;
            serde_json::to_value(d).map_err(|e| failed(e.into()))
        }
        other => Err(ApiError {
            code: "unknown_method",
            message: format!("unknown method `{other}`"),
        }),
    }
}

/// Where the policy lies in the repository, as `codeproof gate` works it
/// out: a caller that leaves the path out, or gets it wrong, must not end up
/// with a policy the change itself may rewrite (1.0.0-rc.3 audit).
fn protected_policy_path(p: &GateParams) -> Result<Option<String>> {
    // git names changed paths from the top of the work tree. Below it, the
    // policy's path would never be among them.
    if let Some(root) = &p.repo_root
        && let Ok(top) = gate::repo_toplevel(root)
        && let (Ok(root), Ok(top)) = (root.canonicalize(), top.canonicalize())
        && root != top
    {
        anyhow::bail!(
            "repo_root must be the top directory of the repository, which changed_paths are relative to; this is a directory below it"
        );
    }
    // Without a root: the repository the policy file is in, if any.
    let own_top = || {
        let file = p.policy.canonicalize().ok()?;
        gate::repo_toplevel(file.parent()?).ok()
    };
    let found = match p.repo_root.clone().or_else(own_top) {
        Some(root) => gate::policy_repo_path(&root, &p.policy)?,
        None => None,
    };
    match (found, p.policy_repo_path.clone()) {
        (Some(found), Some(given)) if given.trim_start_matches("./") != found => anyhow::bail!(
            "policy_repo_path is {given:?}, but the policy lies at {found:?} in its repository (for a copy kept in another repository, pass repo_root too)"
        ),
        (found, given) => Ok(found.or(given)),
    }
}

fn run_gate(mut p: GateParams) -> Result<gate::Decision> {
    // Read as the CLI reads a list of changed files, before anything is
    // looked up in it.
    let top = p
        .repo_root
        .as_deref()
        .map(|r| gate::repo_toplevel(r).unwrap_or(r.into()));
    if !p.changed_submodules.is_empty() {
        p.changed_submodules = gate::listed_changes(top.as_deref(), &p.changed_submodules)?.paths;
    }
    if let Some(listed) = &p.changed_paths {
        let listed = gate::listed_changes(top.as_deref(), listed)?;
        p.changed_paths = Some(listed.paths);
        p.changed_submodules.extend(listed.trees);
    }
    let checkout_base = match (&p.changed_paths_base, &top) {
        (None, _) => None,
        (Some(base), Some(top)) if p.changed_paths.is_some() => {
            Some(crate::git::resolve_commit(top, base)?)
        }
        _ => anyhow::bail!("changed_paths_base needs repo_root and changed_paths"),
    };
    // A key that the change touches is not one to judge it with.
    let trust = crate::accept::trust::TrustFiles::new(
        p.repo_root.as_deref(),
        p.changed_paths.as_deref(),
        None,
    )?;
    p.evidence_key = trust.given("evidence_key", p.evidence_key.as_deref())?;
    p.approver_key = trust.given("approver_key", p.approver_key.as_deref())?;
    let policy = Policy::load(&p.policy)?;
    let mut reports = Vec::with_capacity(p.reports.len());
    let mut evidence = Vec::with_capacity(p.reports.len());
    let mut unbound = Vec::with_capacity(p.reports.len());
    for r in &p.reports {
        let (mut report, mut integrity) = load_report_checked(r, p.evidence_key.as_deref())?;
        let root = p.repo_root.as_deref();
        unbound.push(gate::bind_evidence(r, &mut report, &mut integrity, root)?);
        reports.push(report);
        evidence.push(integrity);
    }
    let root = p.repo_root.as_deref();
    let partial = root.and_then(|r| gate::note_directories(r, &reports, &mut evidence));
    let approval = match &p.approval {
        Some(a) => Some(read_approval(a)?),
        None => None,
    };
    let policy_repo_path = protected_policy_path(&p)?;
    let unused = match (&top, &p.changed_paths) {
        (Some(top), Some(changed)) => {
            gate::protects_nothing_note(&policy.policy.protect, top, changed)
        }
        _ => None,
    };
    let (changed_paths_head, changed_paths_parents) = match (&top, &p.changed_paths) {
        (Some(top), Some(_)) => gate::judged_commit(top)?,
        _ => (None, vec![]),
    };
    let mut decision = gate::decide(
        &policy,
        &reports,
        &GateOptions {
            expected_policy_digest: p.policy_digest,
            changed_paths: p.changed_paths,
            changed_paths_from: None,
            changed_paths_base: None,
            checkout_base,
            changed_paths_head,
            changed_paths_parents,
            changed_submodules: p.changed_submodules,
            policy_repo_path,
            approval,
            approver_key: p.approver_key,
            repo_root: p.repo_root,
            evidence,
            unbound,
            strict: p.strict,
        },
    )?;
    if unused.is_some() || partial.is_some() {
        decision.warnings.extend(unused.into_iter().chain(partial));
        // The digest covers the warnings too.
        decision.seal()?;
    }
    Ok(decision)
}

pub fn read_approval(path: &std::path::Path) -> Result<Approval> {
    let raw = std::fs::read(path)
        .with_context(|| format!("Failed to read approval {}", path.display()))?;
    crate::schemas::read_signed("approval", &raw)
        .with_context(|| format!("Invalid approval {}", path.display()))
}

/// Serves JSON Lines requests until end of input.
pub fn serve<R: BufRead, W: Write>(input: R, mut output: W, cfg: &ApiConfig) -> Result<()> {
    for line in input.split(b'\n') {
        let line = line?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        let resp = match parse_request(&line) {
            Ok(req) => handle(&req, cfg),
            Err(message) => ApiResponse {
                id: serde_json::from_slice(&line)
                    .ok()
                    .and_then(|v: Value| v.get("id").cloned())
                    .unwrap_or_default(),
                api_version: API_VERSION,
                ok: false,
                result: None,
                error: Some(ApiError {
                    code: "invalid_request",
                    message,
                }),
            },
        };
        writeln!(output, "{}", serde_json::to_string(&resp)?)?;
        output.flush()?;
    }
    Ok(())
}
