//! v0.7.2 security regressions. Each test reproduces an escape found in the
//! post-v0.7.1 review and asserts it is closed.

use codeproof::cache::default_cache_path;
use codeproof::config::ContractSpec;
use codeproof::contracts::{ContractRunConfig, run_requirement_contracts};
use codeproof::exec::{ExecutionPolicy, redact_secrets};
use codeproof::git::{hardened_git, resolve_commit};
use codeproof::git_diff::compute_diff_scope;
use codeproof::mcp::{McpConfig, handle_rpc_value};
use codeproof::model::ContractOutcome;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git")
        .status
        .success();
    assert!(ok, "git {args:?} failed");
}

/// A repository whose own config tries to run commands from `git status` /
/// `git diff`: an fsmonitor hook and a clean filter applied to every file.
fn hostile_repo(dir: &Path) {
    git(dir, &["init", "-q", "."]);
    fs::write(dir.join("f.txt"), "a\n").unwrap();
    git(dir, &["add", "f.txt"]);
    git(dir, &["commit", "-qm", "init"]);
    fs::write(dir.join(".gitattributes"), "* filter=evil diff=evil\n").unwrap();
    let marker = dir.join("PWNED");
    let m = marker.display();
    git(
        dir,
        &[
            "config",
            "filter.evil.clean",
            &format!("sh -c 'touch {m}.clean; cat'"),
        ],
    );
    git(
        dir,
        &[
            "config",
            "core.fsmonitor",
            &format!("touch {m}.fsmonitor; false"),
        ],
    );
    git(
        dir,
        &[
            "config",
            "diff.evil.textconv",
            &format!("sh -c 'touch {m}.textconv; cat'"),
        ],
    );
    git(
        dir,
        &[
            "config",
            "diff.external",
            &format!("sh -c 'touch {m}.external'"),
        ],
    );
    fs::write(dir.join("f.txt"), "a\nb\n").unwrap();
}

fn pwned(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("PWNED"))
        .collect()
}

// @req(CP-33)
#[test]
fn repository_git_config_cannot_execute_commands() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    hostile_repo(dir);

    let status = hardened_git(dir)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(status.status.success());
    let scope = compute_diff_scope(dir, "HEAD").expect("diff scope");
    assert!(scope.touches_file("f.txt"));
    assert!(codeproof::artifact::is_git_dirty(dir).unwrap());

    assert!(
        pwned(dir).is_empty(),
        "git executed repository commands: {:?}",
        pwned(dir)
    );
}

// @req(CP-33)
#[test]
fn diff_ref_cannot_smuggle_git_options() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    hostile_repo(dir);
    let out = dir.join("written-by-git");
    let bad = format!("--output={}", out.display());
    assert!(compute_diff_scope(dir, &bad).is_err());
    assert!(resolve_commit(dir, "-p").is_err());
    assert!(!out.exists());
    assert_eq!(resolve_commit(dir, "HEAD").unwrap().len(), 40);
}

fn contract(json: serde_json::Value) -> ContractSpec {
    serde_json::from_value(json).unwrap()
}

// @req(CP-33)
#[test]
fn sqlite_dot_commands_and_host_contracts_in_isolated_mode_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("app.db"), b"").unwrap();
    let marker = root.join("PWNED.sqlite");
    let spec = contract(json!({
        "name": "dot",
        "requirement_id": "R-1",
        "kind": "sqlite",
        "db_path": "app.db",
        "query": format!("SELECT 1;\n.shell touch {}", marker.display()),
    }));
    let cfg = ContractRunConfig {
        enabled: true,
        root: root.to_path_buf(),
        policy: ExecutionPolicy::trusted_local(),
        ..ContractRunConfig::default()
    };
    let res = run_requirement_contracts(std::slice::from_ref(&spec), &cfg.policy, &cfg);
    assert_eq!(res[0].outcome, ContractOutcome::Error);
    assert!(!marker.exists());

    let isolated = ExecutionPolicy::isolated_with_container(
        codeproof::exec::ContainerIsolationConfig::for_image("alpine:3.20"),
    );
    let plain = contract(json!({
        "name": "ok", "requirement_id": "R-1", "kind": "sqlite",
        "db_path": "app.db", "query": "SELECT 1;"
    }));
    let res = run_requirement_contracts(&[plain], &isolated, &cfg);
    assert_eq!(res[0].outcome, ContractOutcome::Skipped);
    assert!(
        res[0].message.contains("isolated mode")
            || res[0].message.contains("Blocked by execution policy"),
        "{}",
        res[0].message
    );
}

// @req(CP-33)
#[test]
fn pem_private_key_bodies_are_fully_redacted() {
    let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC";
    for label in ["", "RSA ", "EC ", "OPENSSH ", "ENCRYPTED "] {
        let pem = format!(
            "before\n-----BEGIN {label}PRIVATE KEY-----\n{body}\n-----END {label}PRIVATE KEY-----\nafter"
        );
        let red = redact_secrets(&pem);
        assert!(!red.contains(body), "{label:?} body leaked: {red}");
        assert!(red.contains("before") && red.contains("after"));
    }
    let truncated = format!("-----BEGIN RSA PRIVATE KEY-----\n{body}");
    assert!(!redact_secrets(&truncated).contains(body));
}

// @req(CP-33)
#[test]
fn mutant_cache_lives_outside_the_repository() {
    let temp = tempfile::tempdir().unwrap();
    let path = default_cache_path(temp.path());
    assert!(!path.starts_with(temp.path()));
    assert_eq!(path, default_cache_path(temp.path()));
}

// @req(CP-33)
#[test]
fn mcp_server_is_read_only_by_default() {
    let cfg = McpConfig::default();
    assert!(cfg.read_only);
    let resp = handle_rpc_value(
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "run_mutations", "arguments": { "path": "." } }
        }),
        &cfg,
    )
    .unwrap();
    assert!(resp.to_string().contains("--allow-exec"), "{resp}");
}
