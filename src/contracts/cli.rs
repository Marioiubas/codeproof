use crate::config::ContractSpec;
use crate::contracts::{ContractAdapter, ContractRunConfig, check_json_fields};
use crate::exec::redact_secrets;
use crate::model::{ContractOutcome, ContractResult};
use crate::runner::run_command_with_policy;
use std::time::{Duration, Instant};

/// Behavioral contract adapter executing repository/local CLI commands via `ExecutionPolicy`.
pub struct CliContractAdapter;

impl ContractAdapter for CliContractAdapter {
    fn kind(&self) -> &str {
        "cli"
    }

    fn evaluate(&self, spec: &ContractSpec, cfg: &ContractRunConfig) -> ContractResult {
        let start = Instant::now();
        let Some(cmd) = spec
            .command
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        else {
            return ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: "<missing cli command>".to_string(),
                outcome: ContractOutcome::Error,
                status_code: None,
                duration_ms: 0,
                message: "CLI contract requires `command` field".to_string(),
            };
        };

        let timeout_ms = if spec.timeout_ms > 0 {
            spec.timeout_ms
        } else {
            cfg.default_timeout_ms
        }
        .clamp(100, 60_000);
        let timeout = Duration::from_millis(timeout_ms);

        let exec = match run_command_with_policy(cmd, &cfg.root, &cfg.policy, Some(timeout), &[]) {
            Ok(res) => res,
            Err(err) => {
                return ContractResult {
                    name: spec.name.clone(),
                    requirement_id: spec.requirement_id.clone(),
                    target: cmd.to_string(),
                    outcome: ContractOutcome::Error,
                    status_code: None,
                    duration_ms: start.elapsed().as_millis() as u64,
                    message: redact_secrets(&format!("CLI contract execution error: {err:#}")),
                };
            }
        };

        let duration_ms = exec.duration_ms;
        if exec.timed_out {
            return ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: cmd.to_string(),
                outcome: ContractOutcome::Error,
                status_code: None,
                duration_ms,
                message: format!("CLI contract timed out after {timeout_ms} ms"),
            };
        }

        let status_code = u16::try_from(exec.exit_code).ok();
        let expected_exit = spec.expected_exit_code.unwrap_or(0);
        if exec.exit_code != expected_exit {
            return ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: cmd.to_string(),
                outcome: ContractOutcome::Failed,
                status_code,
                duration_ms,
                message: redact_secrets(&format!(
                    "Expected exit code {expected_exit}, got {} (stderr: {})",
                    exec.exit_code,
                    exec.stderr.trim()
                )),
            };
        }

        if let Some(substr) = &spec.expect_stdout_contains
            && !exec.stdout.contains(substr.as_str())
        {
            return ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: cmd.to_string(),
                outcome: ContractOutcome::Failed,
                status_code,
                duration_ms,
                message: redact_secrets(&format!(
                    "CLI stdout did not contain expected text `{substr}`"
                )),
            };
        }

        if let Some(substr) = &spec.expect_stderr_contains
            && !exec.stderr.contains(substr.as_str())
        {
            return ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: cmd.to_string(),
                outcome: ContractOutcome::Failed,
                status_code,
                duration_ms,
                message: redact_secrets(&format!(
                    "CLI stderr did not contain expected text `{substr}`"
                )),
            };
        }

        if !spec.expect_json_fields.is_empty() {
            match serde_json::from_str::<serde_json::Value>(&exec.stdout) {
                Ok(val) => {
                    if let Err(msg) = check_json_fields(&val, &spec.expect_json_fields) {
                        return ContractResult {
                            name: spec.name.clone(),
                            requirement_id: spec.requirement_id.clone(),
                            target: cmd.to_string(),
                            outcome: ContractOutcome::Failed,
                            status_code,
                            duration_ms,
                            message: redact_secrets(&msg),
                        };
                    }
                }
                Err(err) => {
                    return ContractResult {
                        name: spec.name.clone(),
                        requirement_id: spec.requirement_id.clone(),
                        target: cmd.to_string(),
                        outcome: ContractOutcome::Failed,
                        status_code,
                        duration_ms,
                        message: redact_secrets(&format!(
                            "CLI stdout is not valid JSON for field assertions: {err}"
                        )),
                    };
                }
            }
        }

        ContractResult {
            name: spec.name.clone(),
            requirement_id: spec.requirement_id.clone(),
            target: cmd.to_string(),
            outcome: ContractOutcome::Passed,
            status_code,
            duration_ms,
            message: format!("CLI exited {expected_exit} and satisfied all contract assertions"),
        }
    }
}
