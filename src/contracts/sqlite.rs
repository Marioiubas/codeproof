use crate::config::ContractSpec;
use crate::contracts::{ContractAdapter, ContractRunConfig, check_json_fields};
use crate::exec::redact_secrets;
use crate::model::{ContractOutcome, ContractResult};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use wait_timeout::ChildExt;

/// Behavioral contract adapter running read-only queries against workspace-confined SQLite DBs.
pub struct SqliteContractAdapter;

impl ContractAdapter for SqliteContractAdapter {
    fn kind(&self) -> &str {
        "sqlite"
    }

    fn evaluate(&self, spec: &ContractSpec, cfg: &ContractRunConfig) -> ContractResult {
        let start = Instant::now();
        let Some(raw_db) = spec
            .db_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return error_result(
                spec,
                "<missing db_path>",
                start,
                "SQLite contract requires `db_path`",
            );
        };
        let Some(query) = spec
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return error_result(spec, raw_db, start, "SQLite contract requires `query`");
        };

        // Dot-commands (`.shell`, `.system`, `.output`, `.load`, ...) are sqlite3 CLI
        // directives, not SQL. Contracts may only run SQL.
        if query.lines().any(|l| l.trim_start().starts_with('.')) {
            return error_result(
                spec,
                raw_db,
                start,
                "SQLite contract queries must be SQL; sqlite3 dot-commands are not allowed",
            );
        }

        if is_only_comments(query) {
            return error_result(
                spec,
                raw_db,
                start,
                "the query is only a comment, so it asks nothing",
            );
        }

        let db_path = match resolve_confined_db(&cfg.root, raw_db) {
            Ok(p) => p,
            Err(msg) => return error_result(spec, raw_db, start, &msg),
        };

        let timeout_ms = if spec.timeout_ms > 0 {
            spec.timeout_ms
        } else {
            cfg.default_timeout_ms
        }
        .clamp(100, 60_000);

        let mut cmd = Command::new("sqlite3");
        // -safe disables .shell/.system, ATTACH, load_extension and file I/O functions;
        // -init /dev/null and -batch keep sqlite3 from reading rc files or prompting.
        cmd.arg("-safe")
            .arg("-readonly")
            .arg("-batch")
            .arg("-bail")
            .arg("-init")
            .arg(if cfg!(windows) { "NUL" } else { "/dev/null" })
            .arg("-json")
            .arg(&db_path)
            // Below a line break: one that starts with `-`, as a comment
            // does, would be taken for an option.
            .arg(format!("\n{query}"))
            .current_dir(&cfg.root)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Ok(path_env) = std::env::var("PATH") {
            cmd.env("PATH", path_env);
        }
        // sqlite3.exe needs `SystemRoot` and friends once the environment is cleared.
        #[cfg(windows)]
        cmd.envs(crate::runner::windows_system_env(std::env::vars()));

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                return error_result(
                    spec,
                    raw_db,
                    start,
                    &format!("Failed to launch sqlite3: {err}"),
                );
            }
        };

        // Drain both pipes while waiting: a result larger than the pipe
        // buffer would otherwise block sqlite3 and read as a timeout.
        const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
        let out_pipe = child.stdout.take();
        let err_pipe = child.stderr.take();
        let out_reader =
            std::thread::spawn(move || crate::runner::read_bounded(out_pipe, MAX_RESULT_BYTES));
        let err_reader =
            std::thread::spawn(move || crate::runner::read_bounded(err_pipe, 64 * 1024));

        let status = match child.wait_timeout(Duration::from_millis(timeout_ms)) {
            Ok(Some(st)) => st,
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return error_result(
                    spec,
                    raw_db,
                    start,
                    &format!("SQLite query timed out after {timeout_ms} ms"),
                );
            }
            Err(err) => {
                return error_result(spec, raw_db, start, &format!("SQLite wait failed: {err}"));
            }
        };

        let (stdout, out_truncated) = out_reader.join().unwrap_or_default();
        let (stderr, _) = err_reader.join().unwrap_or_default();
        if out_truncated {
            return error_result(
                spec,
                raw_db,
                start,
                &format!("SQLite result exceeds {MAX_RESULT_BYTES} bytes; narrow the query"),
            );
        }
        let stdout = stdout.trim().to_string();
        let stderr = stderr.trim().to_string();

        if !status.success() {
            return ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: raw_db.to_string(),
                outcome: ContractOutcome::Failed,
                status_code: status.code().and_then(|c| u16::try_from(c).ok()),
                duration_ms: start.elapsed().as_millis() as u64,
                message: redact_secrets(&format!("sqlite3 failed: {stderr}")),
            };
        }

        let rows: Vec<serde_json::Value> = if stdout.is_empty() {
            Vec::new()
        } else {
            match serde_json::from_str(&stdout) {
                Ok(v) => v,
                Err(err) => {
                    return ContractResult {
                        name: spec.name.clone(),
                        requirement_id: spec.requirement_id.clone(),
                        target: raw_db.to_string(),
                        outcome: ContractOutcome::Failed,
                        status_code: Some(0),
                        duration_ms: start.elapsed().as_millis() as u64,
                        message: redact_secrets(&format!(
                            "Failed parsing sqlite3 JSON output: {err}"
                        )),
                    };
                }
            }
        };

        // It would pass whatever is in the database (1.0.0-rc.8 audit).
        if spec.expect_row_count.is_none() && spec.expect_json_fields.is_empty() {
            return error_result(
                spec,
                raw_db,
                start,
                &format!(
                    "the contract says nothing about the rows it expects, so any answer would satisfy it (this one had {}): add `expect_row_count` or `expect_json_fields`",
                    rows.len()
                ),
            );
        }

        if let Some(expected_rows) = spec.expect_row_count
            && rows.len() != expected_rows
        {
            return ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: raw_db.to_string(),
                outcome: ContractOutcome::Failed,
                status_code: Some(0),
                duration_ms: start.elapsed().as_millis() as u64,
                message: format!("Expected {expected_rows} row(s), got {}", rows.len()),
            };
        }

        if !spec.expect_json_fields.is_empty() {
            let Some(first_row) = rows.first() else {
                return ContractResult {
                    name: spec.name.clone(),
                    requirement_id: spec.requirement_id.clone(),
                    target: raw_db.to_string(),
                    outcome: ContractOutcome::Failed,
                    status_code: Some(0),
                    duration_ms: start.elapsed().as_millis() as u64,
                    message: "Expected at least 1 row for JSON field assertions, got 0".to_string(),
                };
            };
            if let Err(msg) = check_json_fields(first_row, &spec.expect_json_fields) {
                return ContractResult {
                    name: spec.name.clone(),
                    requirement_id: spec.requirement_id.clone(),
                    target: raw_db.to_string(),
                    outcome: ContractOutcome::Failed,
                    status_code: Some(0),
                    duration_ms: start.elapsed().as_millis() as u64,
                    message: redact_secrets(&msg),
                };
            }
        }

        ContractResult {
            name: spec.name.clone(),
            requirement_id: spec.requirement_id.clone(),
            target: raw_db.to_string(),
            outcome: ContractOutcome::Passed,
            status_code: Some(0),
            duration_ms: start.elapsed().as_millis() as u64,
            message: format!(
                "SQLite read-only query returned {} row(s) and satisfied all assertions",
                rows.len()
            ),
        }
    }
}

fn resolve_confined_db(root: &Path, raw_db: &str) -> Result<PathBuf, String> {
    let canon_root = crate::paths::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let candidate = if Path::new(raw_db).is_absolute() {
        PathBuf::from(raw_db)
    } else {
        canon_root.join(raw_db)
    };
    let canon_db = crate::paths::canonicalize(&candidate)
        .map_err(|_| format!("SQLite database `{raw_db}` does not exist or cannot be resolved"))?;
    if !crate::paths::is_inside(&canon_root, &canon_db) {
        return Err(format!(
            "Refused SQLite path `{raw_db}` outside workspace root `{}`",
            canon_root.display()
        ));
    }
    if !canon_db.is_file() {
        return Err(format!("SQLite path `{raw_db}` is not a regular file"));
    }
    Ok(canon_db)
}

fn error_result(spec: &ContractSpec, target: &str, start: Instant, msg: &str) -> ContractResult {
    ContractResult {
        name: spec.name.clone(),
        requirement_id: spec.requirement_id.clone(),
        target: target.to_string(),
        outcome: ContractOutcome::Error,
        status_code: None,
        duration_ms: start.elapsed().as_millis() as u64,
        message: redact_secrets(msg),
    }
}

/// Whether no statement is left when the comments are taken away.
fn is_only_comments(query: &str) -> bool {
    let mut rest = query;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ';');
        let end = if rest.starts_with("--") {
            rest.find('\n')
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.find("*/").map(|i| i + 3)
        } else {
            return rest.is_empty();
        };
        rest = end.map_or("", |i| &rest[i + 1..]);
    }
}
