use crate::analyzer::analyze_source;
use crate::artifact::{
    build_environment_manifest, compute_config_digest, compute_dependency_digest,
    compute_source_tree_hash, verify_proof_artifact_with_key,
};
use crate::config::CodeProofConfig;
use crate::contracts::{ContractRunConfig, run_requirement_contracts};
use crate::discover::{discover_requirements, render_discovered_toml};
use crate::exec::{ExecutionPolicy, redact_secrets};
use crate::git_diff::compute_diff_scope;
use crate::language::Language;
use crate::model::ExecutionMode;
use crate::mutation::{MutationOptions, run_mutation_testing};
use crate::paths::PathExt as _;
use crate::verifier::{
    VerifyOptions, scan_only, suggest_remediations, unanalyzed_files, verify_project,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

/// Security policy governing the MCP stdio server.
#[derive(Debug, Clone)]
pub struct McpConfig {
    pub allow_root: PathBuf,
    pub read_only: bool,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            allow_root: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            // Execution of repository commands is opt-in (`--allow-exec`).
            read_only: true,
        }
    }
}

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i32,
    message: String,
}

/// Resolves a client-requested path and rejects any traversal or symlink escape outside `allow_root`.
pub fn resolve_allowed_path(allow_root: &Path, requested: &str) -> Result<PathBuf> {
    resolve_allowed(allow_root, Path::new(requested))
}

fn resolve_allowed(allow_root: &Path, raw: &Path) -> Result<PathBuf> {
    let requested = raw.display();
    let canonical_root = allow_root
        .canonical()
        .with_context(|| format!("Failed to canonicalize allow_root {}", allow_root.display()))?;
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        canonical_root.join(raw)
    };
    let canonical_target = candidate
        .canonical()
        .with_context(|| format!("Path does not exist or cannot be resolved: {requested}"))?;
    if !crate::paths::is_inside(&canonical_root, &canonical_target) {
        anyhow::bail!(
            "Access denied: `{requested}` resolves outside allowed workspace root `{}`",
            canonical_root.display()
        );
    }
    // Reading a pipe nobody writes to would keep the worker for ever.
    let is_plain = std::fs::metadata(&canonical_target).is_ok_and(|m| m.is_file() || m.is_dir());
    if !is_plain {
        anyhow::bail!("`{requested}` is neither a file nor a directory");
    }
    Ok(canonical_target)
}

/// Runs the MCP server with default workspace root (`.`) and execution enabled.
pub fn serve_stdio() -> Result<()> {
    serve_stdio_with_config(&McpConfig::default())
}

/// Runs a synchronous line-delimited JSON-RPC 2.0 MCP server over stdin/stdout under `cfg`.
/// All diagnostics must avoid stdout so the JSON-RPC stream remains uncorrupted.
pub fn serve_stdio_with_config(cfg: &McpConfig) -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve_lines(stdin.lock(), io::BufWriter::new(stdout.lock()), cfg)
}

/// Serves line-delimited JSON-RPC from `input` to `out` until end of input:
/// the loop of [`serve_stdio_with_config`], over any reader and writer.
#[doc(hidden)]
pub fn serve_lines(input: impl BufRead, mut out: impl Write, cfg: &McpConfig) -> Result<()> {
    for line_res in input.split(b'\n') {
        let line = line_res.context("Failed reading MCP stdin line")?;
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }

        let req: JsonRpcRequest = match serde_json::from_slice(trimmed) {
            Ok(r) => r,
            Err(err) => {
                let resp = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(JsonRpcError {
                        code: -32700,
                        message: format!("Parse error: {err}"),
                    }),
                };
                write_json_line(&mut out, &resp)?;
                continue;
            }
        };

        // Notifications have no `id` and expect no response.
        let Some(id) = req.id.clone() else {
            continue;
        };

        // Of two, only the last would be read (as in `api`).
        let text = std::str::from_utf8(trimmed).ok();
        let resp = match text.and_then(crate::schemas::repeated_key) {
            Some(key) => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(JsonRpcError {
                    code: -32600,
                    message: format!("Invalid request: it has the field {key:?} twice"),
                }),
            },
            None => handle_request_with_config(id, &req.method, &req.params, cfg),
        };
        write_json_line(&mut out, &resp)?;
    }

    Ok(())
}

fn write_json_line(out: &mut impl Write, resp: &JsonRpcResponse) -> Result<()> {
    serde_json::to_writer(&mut *out, resp)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

/// Handles a single JSON-RPC request under `cfg` (exposed for direct deterministic testing).
pub fn handle_rpc_value(request: &Value, cfg: &McpConfig) -> Option<Value> {
    let req: JsonRpcRequest = serde_json::from_value(request.clone()).ok()?;
    let id = req.id?;
    let resp = handle_request_with_config(id, &req.method, &req.params, cfg);
    serde_json::to_value(resp).ok()
}

fn handle_request_with_config(
    id: Value,
    method: &str,
    params: &Value,
    cfg: &McpConfig,
) -> JsonRpcResponse {
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": negotiate_protocol_version(params),
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": "codeproof",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({
            "tools": annotate_tools(tool_definitions(), cfg)
        })),
        "notifications/initialized" => Ok(json!({})),
        "tools/call" => handle_tool_call(params, cfg),
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    match result {
        Ok(val) => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(val),
            error: None,
        },
        Err((code, message)) => JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError { code, message }),
        },
    }
}

/// Protocol revisions this server implements, newest first.
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// Echoes the client's requested protocol version when supported, otherwise
/// offers the newest version this server implements (per the MCP lifecycle).
fn negotiate_protocol_version(params: &Value) -> &'static str {
    let requested = params.get("protocolVersion").and_then(|v| v.as_str());
    SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .find(|v| Some(**v) == requested)
        .copied()
        .unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[0])
}

/// Tools that can execute repository-supplied commands when the server runs with `--allow-exec`:
/// each that hands `run_tests`, `run_contracts` or a mutation run on.
const EXECUTING_TOOLS: &[&str] = &[
    "verify_project",
    "run_mutations",
    "check_requirements",
    "run_contracts",
    "suggest_fixes",
];
const KNOWN_TOOLS: &[&str] = &[
    "verify_project",
    "scan_integrity",
    "check_requirements",
    "run_mutations",
    "verify_proof",
    "suggest_fixes",
    "discover_requirements",
    "check_dataflow",
    "run_contracts",
];

/// The files that were not analysed, and why: no findings in them say nothing.
fn unanalyzed_json(files: &[(String, String)]) -> Value {
    let all = files.iter();
    all.map(|(f, why)| json!({"file": f, "reason": why}))
        .collect()
}

/// Adds MCP tool annotations so clients can tell read-only tools from ones
/// that run repository code. In read-only mode every tool is read-only.
fn annotate_tools(mut tools: Value, cfg: &McpConfig) -> Value {
    if let Some(list) = tools.as_array_mut() {
        for tool in list {
            let name = tool
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            // Nothing else is taken: see `check_arguments`.
            tool["inputSchema"]["additionalProperties"] = json!(false);
            let executes = !cfg.read_only && EXECUTING_TOOLS.contains(&name.as_str());
            tool["annotations"] = json!({
                "readOnlyHint": !executes,
                "destructiveHint": false,
                "idempotentHint": !executes,
                "openWorldHint": executes && name == "run_contracts",
            });
        }
    }
    tools
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "verify_project",
            "description": "Run evidence-based verification (AST scan, optional test suite, requirement traceability, optional mutation testing) within the allowed workspace root.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path inside allowed workspace root (defaults to '.')" },
                    "mutate": { "type": "boolean", "description": "Whether to run AST-guided mutation testing" },
                    "max_mutants": { "type": "integer", "description": "Maximum number of mutants to test (default 25)" },
                    "skip_tests": { "type": "boolean", "description": "Skip executing the test suite (static-only)" },
                    "diff_ref": { "type": "string", "description": "Optional git ref (e.g. HEAD, main) to scope mutations" },
                    "jobs": { "type": "integer", "description": "Parallel mutation worker count (0 = auto)" },
                    "use_cache": { "type": "boolean", "description": "Whether to use content-addressed mutant cache (default true)" },
                    "coverage_path": { "type": "string", "description": "Optional path to LCOV or Istanbul coverage-final.json inside workspace" },
                    "run_contracts": { "type": "boolean", "description": "Execute configured behavioral contracts (requires the server to run with --allow-exec)" },
                    "contract_base_url": { "type": "string", "description": "Override base URL for HTTP behavioral contracts" },
                    "allow_remote_contracts": { "type": "boolean", "description": "Allow non-loopback HTTP contract targets" }
                }
            }
        },
        {
            "name": "scan_integrity",
            "description": "Fast static tree-sitter AST scan across Rust, TS/JS, Python, Go, and Java without running repository commands.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path inside allowed workspace root (defaults to '.')" }
                }
            }
        },
        {
            "name": "check_requirements",
            "description": "Evaluate static requirement traceability against codeproof.toml without executing tests.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path inside allowed workspace root (defaults to '.')" }
                }
            }
        },
        {
            "name": "run_mutations",
            "description": "Execute AST-guided mutation testing in isolated workspace copies and return conclusive vs inconclusive outcomes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path inside allowed workspace root (defaults to '.')" },
                    "max_mutants": { "type": "integer", "description": "Maximum number of mutants to test (default 25)" },
                    "filter": { "type": "string", "description": "Optional file path substring filter" },
                    "diff_ref": { "type": "string", "description": "Optional git ref to scope mutations to changed lines" },
                    "jobs": { "type": "integer", "description": "Parallel worker count (0 = auto)" },
                    "use_cache": { "type": "boolean", "description": "Whether to use content-addressed mutant cache (default true)" },
                    "full_suite": { "type": "boolean", "description": "Run full test suite for each mutant instead of fast-fail filtering" }
                }
            }
        },
        {
            "name": "verify_proof",
            "description": "Verify SHA-256 integrity digest, input freshness, and optional Ed25519 signature of `.codeproof/report.json`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Repository root inside allowed workspace (defaults to '.')" },
                    "artifact_path": { "type": "string", "description": "Optional artifact path inside allowed workspace (defaults to '<path>/.codeproof/report.json')" },
                    "verify_key": { "type": "string", "description": "Optional Ed25519 public key PEM path inside allowed workspace" }
                }
            }
        },
        {
            "name": "suggest_fixes",
            "description": "Verify a repository and return prioritized, machine-actionable remediation instructions for failing checks and surviving mutants. With --allow-exec it runs the test suite, unless skip_tests is set.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path inside allowed workspace root (defaults to '.')" },
                    "mutate": { "type": "boolean", "description": "Include mutation testing blind spots" },
                    "max_mutants": { "type": "integer", "description": "Maximum mutants if mutate=true (default 25)" },
                    "diff_ref": { "type": "string", "description": "Optional git ref to scope mutations" },
                    "skip_tests": { "type": "boolean", "description": "Static-only mode (for read-only MCP servers)" }
                }
            }
        },
        {
            "name": "discover_requirements",
            "description": "Infer candidate requirements from public/exported module symbols and matching tests, returning JSON or a starter codeproof.toml.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path inside allowed workspace root (defaults to '.')" },
                    "format": { "type": "string", "description": "Output format: 'json' (default) or 'toml'" }
                }
            }
        },
        {
            "name": "check_dataflow",
            "description": "Run conservative intraprocedural TypeScript/JavaScript assertion data-flow analysis (CP009/CP012) on a file inside the allowed workspace root.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Test file path inside allowed workspace root" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "run_contracts",
            "description": "Execute configured behavioral HTTP contract checks from codeproof.toml (requires the server to run with --allow-exec).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Repository root inside allowed workspace (defaults to '.')" },
                    "contract_base_url": { "type": "string", "description": "Optional base URL override (default: loopback only)" },
                    "allow_remote_contracts": { "type": "boolean", "description": "Allow non-loopback HTTP contract targets (default false)" }
                }
            }
        }
    ])
}

/// Refuses an argument that the tool does not know, or of another type than
/// it takes: `verifyKey`, or a `verify_key` in a list, was ignored, and the
/// signature then not checked at all (1.0.0-rc.6 audit). `null` is no
/// argument, and `_meta` is the protocol's own.
fn check_arguments(name: &str, params: &Value) -> std::result::Result<(), String> {
    let tools = tool_definitions();
    let tool = tools
        .as_array()
        .and_then(|l| l.iter().find(|t| t["name"] == name));
    let known = tool.and_then(|t| t["inputSchema"]["properties"].as_object());
    let Some(known) = known else {
        return Ok(());
    };
    if let Some((key, _)) = params
        .as_object()
        .into_iter()
        .flatten()
        .find(|(k, _)| known.contains_key(*k))
    {
        return Err(format!("`{key}` of {name} goes into `arguments`"));
    }
    let given = match params.get("arguments") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(given)) => given,
        Some(_) => return Err(format!("the arguments of {name} must be an object")),
    };
    for (key, value) in given {
        if key == "_meta" || value.is_null() {
            continue;
        }
        let shown = crate::term::sanitize(key);
        let Some(argument) = known.get(key) else {
            let names: Vec<&str> = known.keys().map(String::as_str).collect();
            return Err(format!(
                "{name} has no argument `{shown}`; it takes {}",
                names.join(", ")
            ));
        };
        let (right, what) = match argument["type"].as_str() {
            Some("boolean") => (value.is_boolean(), "true or false"),
            Some("integer") => (value.is_u64(), "a whole number"),
            _ => (value.is_string(), "a string"),
        };
        if !right {
            return Err(format!("`{shown}` of {name} must be {what}"));
        }
        if name == "discover_requirements"
            && key == "format"
            && !value
                .as_str()
                .is_some_and(|f| ["json", "toml"].iter().any(|k| f.eq_ignore_ascii_case(k)))
        {
            return Err(format!("`format` of {name} must be `json` or `toml`"));
        }
    }
    Ok(())
}

fn handle_tool_call(params: &Value, cfg: &McpConfig) -> std::result::Result<Value, (i32, String)> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or((-32602, "Missing tool `name`".to_string()))?;
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    if !KNOWN_TOOLS.contains(&name) {
        return Err((-32602, format!("Unknown tool: {name}")));
    }
    check_arguments(name, params).map_err(|e| (-32602, e))?;
    let path_str = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");

    let call_result: Result<Value> = (|| {
        let root = resolve_allowed_path(&cfg.allow_root, path_str)?;
        match name {
            "verify_project" => {
                // In read-only mode an omitted `skip_tests` means a static run,
                // not an error.
                let skip_tests = args
                    .get("skip_tests")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(cfg.read_only);
                let mutate = args
                    .get("mutate")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let run_contracts = args
                    .get("run_contracts")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if cfg.read_only && (!skip_tests || mutate || run_contracts) {
                    anyhow::bail!(
                        "Execution denied: the MCP server is read-only (restart it with --allow-exec to run tests, mutations or contracts)"
                    );
                }
                let mut opts = VerifyOptions::for_path(root);
                opts.run_mutation = mutate;
                opts.max_mutants = args
                    .get("max_mutants")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(25);
                opts.run_tests = !skip_tests;
                opts.diff_ref = args
                    .get("diff_ref")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                opts.jobs = args
                    .get("jobs")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0);
                opts.use_cache = args
                    .get("use_cache")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if let Some(cov_str) = args.get("coverage_path").and_then(|v| v.as_str()) {
                    opts.coverage_path = Some(resolve_allowed_path(&cfg.allow_root, cov_str)?);
                }
                opts.run_contracts = run_contracts;
                opts.contract_base_url = args
                    .get("contract_base_url")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                opts.allow_remote_contracts = args
                    .get("allow_remote_contracts")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                opts.write_artifact = false;
                verify_project(&opts).and_then(|r| Ok(serde_json::to_value(r)?))
            }
            "scan_integrity" => scan_only(&root, None).map(|scan| {
                json!({
                    "project": scan.config.project.name,
                    "files_scanned": scan.files.len(),
                    "test_cases_found": scan.tests.len(),
                    "suppressed_findings": scan.suppressed_findings,
                    "findings_count": scan.findings.len(),
                    "unanalyzed": unanalyzed_json(&scan.unanalyzed),
                    "findings": scan.findings
                })
            }),
            "check_requirements" => {
                let mut opts = VerifyOptions::for_path(root);
                opts.run_tests = false;
                opts.run_mutation = false;
                opts.write_artifact = false;
                verify_project(&opts).map(|report| {
                    json!({
                        "project": report.project_name,
                        "verdict": report.verdict,
                        "requirements": report.requirements,
                        "threshold_failures": report.threshold_failures,
                        "inconclusive_gates": report.inconclusive_gates
                    })
                })
            }
            "run_mutations" => {
                if cfg.read_only {
                    anyhow::bail!(
                        "Execution denied: the MCP server is read-only (restart it with --allow-exec)"
                    );
                }
                let max_mutants = args
                    .get("max_mutants")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(25);
                let filter = args
                    .get("filter")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let diff_ref = args
                    .get("diff_ref")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let jobs = args
                    .get("jobs")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(0);
                let use_cache = args
                    .get("use_cache")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let full_suite = args
                    .get("full_suite")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let (_, resolved_cfg_path) = CodeProofConfig::load(&root, None)?;
                let scan = scan_only(&root, None)?;
                let diff_scope = match diff_ref {
                    Some(ref base) => Some(compute_diff_scope(&root, base)?),
                    None => None,
                };
                let tree_hash = compute_source_tree_hash(&scan.files);
                let cfg_digest = compute_config_digest(resolved_cfg_path.as_deref());
                let dep_digest = compute_dependency_digest(&root);
                let env_fp = build_environment_manifest(ExecutionMode::TrustedLocal).fingerprint;
                let cache_path = use_cache.then(|| crate::cache::default_cache_path(&root));
                let mut_opts = MutationOptions {
                    filter: filter.as_deref(),
                    max_mutants,
                    jobs,
                    diff_scope: diff_scope.as_ref(),
                    cache_path,
                    source_tree_hash: Some(&tree_hash),
                    config_digest: &cfg_digest,
                    dependency_digest: &dep_digest,
                    env_fingerprint: &env_fp,
                    policy: ExecutionPolicy::trusted_local(),
                    runtime_coverage: None,
                    execution_graph: None,
                    full_suite,
                    impact_scope: true,
                };
                let summary = run_mutation_testing(&root, &scan.config, &scan.files, &mut_opts)?;
                Ok(serde_json::to_value(summary)?)
            }
            "verify_proof" => {
                let artifact_path = match args.get("artifact_path").and_then(|v| v.as_str()) {
                    Some(p) => resolve_allowed_path(&cfg.allow_root, p)?,
                    None => resolve_allowed(&cfg.allow_root, &root.join(".codeproof/report.json"))?,
                };
                let verify_key = match args.get("verify_key").and_then(|v| v.as_str()) {
                    Some(p) => Some(resolve_allowed_path(&cfg.allow_root, p)?),
                    None => None,
                };
                verify_proof_artifact_with_key(&artifact_path, &root, None, verify_key.as_deref())
                    .and_then(|res| Ok(serde_json::to_value(res)?))
            }
            "suggest_fixes" => {
                let skip_tests = args
                    .get("skip_tests")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(cfg.read_only);
                let mutate = args
                    .get("mutate")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if cfg.read_only && (!skip_tests || mutate) {
                    anyhow::bail!(
                        "Execution denied: the MCP server is read-only (restart it with --allow-exec)"
                    );
                }
                let mut opts = VerifyOptions::for_path(root);
                opts.run_tests = !skip_tests;
                opts.run_mutation = mutate;
                opts.max_mutants = args
                    .get("max_mutants")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as usize)
                    .unwrap_or(25);
                opts.diff_ref = args
                    .get("diff_ref")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                opts.write_artifact = false;
                verify_project(&opts).map(|report| {
                    let fixes = suggest_remediations(&report);
                    json!({
                        "project": report.project_name,
                        "verdict": report.verdict,
                        "trust_score": report.trust_score,
                        "remediations_count": fixes.len(),
                        "remediations": fixes
                    })
                })
            }
            "discover_requirements" => {
                let fmt = args
                    .get("format")
                    .and_then(|v| v.as_str())
                    .unwrap_or("json");
                scan_only(&root, None).and_then(|scan| {
                    let items = discover_requirements(&root, &scan.config)?;
                    if fmt.eq_ignore_ascii_case("toml") {
                        let toml_text = render_discovered_toml(
                            &scan.config.project.name,
                            scan.config.project.test_command.as_deref(),
                            &items,
                        );
                        Ok(json!({
                            "project": scan.config.project.name,
                            "requirements_count": items.len(),
                            "unanalyzed": unanalyzed_json(&scan.unanalyzed),
                            "toml": toml_text
                        }))
                    } else {
                        Ok(json!({
                            "project": scan.config.project.name,
                            "requirements_count": items.len(),
                            "unanalyzed": unanalyzed_json(&scan.unanalyzed),
                            "requirements": items
                        }))
                    }
                })
            }
            "check_dataflow" => {
                let source = std::fs::read_to_string(&root)
                    .with_context(|| format!("Failed to read {}", root.display()))?;
                let lang = Language::from_path(&root).ok_or_else(|| {
                    anyhow::anyhow!("Unsupported source language for {}", root.display())
                })?;
                let rel = root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                let analysis = analyze_source(&rel, lang, &source)?;
                Ok(json!({
                    "file": analysis.path,
                    "language": analysis.language.display_name(),
                    "tests_found": analysis.tests.len(),
                    "unanalyzed": unanalyzed_json(&unanalyzed_files(std::slice::from_ref(&analysis))),
                    "findings": analysis.findings
                }))
            }
            "run_contracts" => {
                if cfg.read_only {
                    anyhow::bail!(
                        "Execution denied: the MCP server is read-only (restart it with --allow-exec)"
                    );
                }
                let (config, _) = CodeProofConfig::load(&root, None)?;
                let run_cfg = ContractRunConfig {
                    enabled: true,
                    root: root.clone(),
                    policy: ExecutionPolicy::trusted_local(),
                    base_url: args
                        .get("contract_base_url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .or_else(|| config.contract_config.base_url.clone()),
                    // Both the caller and the repository must opt in: a repository
                    // config alone can never widen network reach.
                    allow_remote: args
                        .get("allow_remote_contracts")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                        && config.contract_config.allow_remote,
                    default_timeout_ms: config.contract_config.default_timeout_ms,
                };
                let results = run_requirement_contracts(
                    &config.contracts,
                    &ExecutionPolicy::trusted_local(),
                    &run_cfg,
                );
                Ok(json!({
                    "contracts_count": results.len(),
                    "results": results
                }))
            }
            unknown => anyhow::bail!("Unknown tool: {unknown}"),
        }
    })();

    match call_result {
        Ok(payload) => {
            // Compact JSON keeps agent context small; structuredContent lets
            // clients consume the result without re-parsing text.
            let text = serde_json::to_string(&payload).unwrap_or_else(|_| payload.to_string());
            let redacted = redact_secrets(&text);
            let structured: Value =
                serde_json::from_str(&redacted).unwrap_or_else(|_| json!({ "text": redacted }));
            let structured = if structured.is_object() {
                structured
            } else {
                json!({ "result": structured })
            };
            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": redacted
                }],
                "structuredContent": structured,
                "isError": false
            }))
        }
        Err(err) => Ok(json!({
            "content": [{
                "type": "text",
                "text": redact_secrets(&format!("Error executing `{name}`: {err:#}"))
            }],
            "isError": true
        })),
    }
}
