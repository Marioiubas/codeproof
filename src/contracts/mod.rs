pub mod cli;
pub mod http;
pub mod sqlite;

use crate::config::ContractSpec;
use crate::exec::ExecutionPolicy;
use crate::model::{ContractOutcome, ContractResult, ExecutionMode};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Runtime options controlling behavioral contract execution.
#[derive(Debug, Clone)]
pub struct ContractRunConfig {
    pub enabled: bool,
    pub root: PathBuf,
    pub policy: ExecutionPolicy,
    pub base_url: Option<String>,
    pub allow_remote: bool,
    pub default_timeout_ms: u64,
}

impl Default for ContractRunConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            root: PathBuf::from("."),
            policy: ExecutionPolicy::trusted_local(),
            base_url: None,
            allow_remote: false,
            default_timeout_ms: 5000,
        }
    }
}

/// Pluggable interface for executing behavioral contract checks (HTTP, CLI, SQLite).
pub trait ContractAdapter {
    fn kind(&self) -> &str;
    fn evaluate(&self, spec: &ContractSpec, cfg: &ContractRunConfig) -> ContractResult;
}

/// Executes configured behavioral contracts when explicitly enabled and allowed by `ExecutionPolicy`.
pub fn run_requirement_contracts(
    specs: &[ContractSpec],
    policy: &ExecutionPolicy,
    cfg: &ContractRunConfig,
) -> Vec<ContractResult> {
    if specs.is_empty() {
        return Vec::new();
    }
    if !cfg.enabled {
        return specs
            .iter()
            .map(|s| ContractResult {
                name: s.name.clone(),
                requirement_id: s.requirement_id.clone(),
                target: resolve_target_label(s, cfg),
                outcome: ContractOutcome::Skipped,
                status_code: None,
                duration_ms: 0,
                message: "Contracts skipped (pass --run-contracts to enable)".to_string(),
            })
            .collect();
    }
    if let Err(err) = policy.ensure_can_execute() {
        return specs
            .iter()
            .map(|s| ContractResult {
                name: s.name.clone(),
                requirement_id: s.requirement_id.clone(),
                target: resolve_target_label(s, cfg),
                outcome: ContractOutcome::Skipped,
                status_code: None,
                duration_ms: 0,
                message: format!("Blocked by execution policy: {err}"),
            })
            .collect();
    }

    let mut effective_cfg = cfg.clone();
    effective_cfg.policy = policy.clone();

    let http_adapter = http::HttpContractAdapter;
    let cli_adapter = cli::CliContractAdapter;
    let sqlite_adapter = sqlite::SqliteContractAdapter;

    specs
        .iter()
        .map(|spec| match spec.kind.to_ascii_lowercase().as_str() {
            // HTTP and SQLite adapters run on the host, outside the container
            // and past the broker. Report them as skipped instead.
            kind @ ("http" | "sqlite")
                if matches!(
                    policy.mode,
                    ExecutionMode::Isolated | ExecutionMode::Brokered
                ) =>
            {
                ContractResult {
                    name: spec.name.clone(),
                    requirement_id: spec.requirement_id.clone(),
                    target: resolve_target_label(spec, cfg),
                    outcome: ContractOutcome::Skipped,
                    status_code: None,
                    duration_ms: 0,
                    message: format!(
                        "`{kind}` contracts run on the host and are not available in {} mode",
                        if policy.mode == ExecutionMode::Brokered {
                            "brokered"
                        } else {
                            "isolated"
                        }
                    ),
                }
            }
            "http" => http_adapter.evaluate(spec, &effective_cfg),
            "cli" => cli_adapter.evaluate(spec, &effective_cfg),
            "sqlite" => sqlite_adapter.evaluate(spec, &effective_cfg),
            _ => ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: resolve_target_label(spec, cfg),
                outcome: ContractOutcome::Error,
                status_code: None,
                duration_ms: 0,
                message: format!("Unsupported contract adapter kind `{}`", spec.kind),
            },
        })
        .collect()
}

pub(crate) fn check_json_fields(
    root_val: &serde_json::Value,
    expected_fields: &BTreeMap<String, serde_json::Value>,
) -> Result<(), String> {
    for (field_path, expected) in expected_fields {
        match lookup_json_path(root_val, field_path) {
            Some(actual) if actual == expected => {}
            Some(actual) => {
                return Err(format!(
                    "JSON field `{field_path}` expected {expected}, got {actual}"
                ));
            }
            None => {
                return Err(format!("Missing expected JSON field `{field_path}`"));
            }
        }
    }
    Ok(())
}

pub(crate) fn lookup_json_path<'a>(
    val: &'a serde_json::Value,
    path: &str,
) -> Option<&'a serde_json::Value> {
    let mut cur = val;
    for seg in path.split('.') {
        cur = cur.get(seg)?;
    }
    Some(cur)
}

fn resolve_target_label(spec: &ContractSpec, cfg: &ContractRunConfig) -> String {
    match spec.kind.to_ascii_lowercase().as_str() {
        "cli" => spec
            .command
            .clone()
            .unwrap_or_else(|| "<cli command>".to_string()),
        "sqlite" => spec
            .db_path
            .clone()
            .unwrap_or_else(|| "<sqlite db>".to_string()),
        _ => {
            if spec.path.starts_with("http://") || spec.path.starts_with("https://") {
                spec.path.clone()
            } else if let Some(base) = &cfg.base_url {
                format!(
                    "{}/{}",
                    base.trim_end_matches('/'),
                    spec.path.trim_start_matches('/')
                )
            } else {
                spec.path.clone()
            }
        }
    }
}
