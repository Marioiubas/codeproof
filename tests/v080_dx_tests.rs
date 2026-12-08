//! v0.8.0 developer- and agent-experience surface: colour handling, `init`
//! detection, `scan --format sarif`, `render`, Go per-test evidence and the
//! MCP protocol details agents depend on.

use codeproof::config::detect_test_commands;
use codeproof::mcp::{McpConfig, handle_rpc_value};
use codeproof::observed::parse_observed_tests;
use codeproof::term::strip_ansi;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
    c.env_remove("NO_COLOR").env_remove("CLICOLOR_FORCE");
    c
}

fn demo_auth() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-auth")
}

fn rpc(req: Value, cfg: &McpConfig) -> Value {
    handle_rpc_value(&req, cfg).expect("response")
}

// @req(CP-34)
#[test]
fn piped_output_has_no_ansi_and_color_always_forces_it() {
    let plain = bin().args(["scan"]).arg(demo_auth()).output().unwrap();
    let text = String::from_utf8_lossy(&plain.stdout);
    assert!(!text.contains('\u{1b}'), "piped scan must be plain text");
    assert!(!text.is_empty());

    let forced = bin()
        .args(["--color", "always", "scan"])
        .arg(demo_auth())
        .output()
        .unwrap();
    let colored = String::from_utf8_lossy(&forced.stdout);
    assert!(colored.contains('\u{1b}'), "--color always must emit ANSI");
    assert_eq!(strip_ansi(&colored), text.as_ref());

    let no_color = bin()
        .args(["--color", "always", "scan"])
        .arg(demo_auth())
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    // An explicit flag wins over the environment.
    assert!(String::from_utf8_lossy(&no_color.stdout).contains('\u{1b}'));
}

// @req(CP-34)
#[test]
fn init_detects_commands_and_writes_parseable_config() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
    fs::write(dir.path().join("go.mod"), "module x\n").unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#,
    )
    .unwrap();
    let cmds = detect_test_commands(dir.path());
    assert_eq!(
        cmds,
        vec!["cargo test".to_string(), "go test -v ./...".to_string()]
    );

    let out = bin().arg("init").arg(dir.path()).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let written = fs::read_to_string(dir.path().join("codeproof.toml")).unwrap();
    let parsed: toml::Value = toml::from_str(&written).expect("init output must parse");
    assert_eq!(
        parsed["project"]["test_command"].as_str(),
        Some("cargo test && go test -v ./...")
    );

    // A second init must not overwrite.
    let again = bin().arg("init").arg(dir.path()).output().unwrap();
    assert!(!again.status.success());
}

// @req(CP-34)
#[test]
fn scan_emits_sarif_and_rejects_unsupported_formats() {
    let out = bin()
        .args(["scan", "--format", "sarif"])
        .arg(demo_auth())
        .output()
        .unwrap();
    let sarif: Value = serde_json::from_slice(&out.stdout).expect("valid SARIF JSON");
    assert_eq!(sarif["version"], "2.1.0");
    assert!(!sarif["runs"][0]["results"].as_array().unwrap().is_empty());

    let bad = bin()
        .args(["scan", "--format", "html"])
        .arg(demo_auth())
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
}

// @req(CP-34)
#[test]
fn render_reproduces_verdict_exit_code_from_saved_report() {
    let dir = tempfile::tempdir().unwrap();
    let json_path = dir.path().join("report.json");
    let verify = bin()
        .args(["verify", "--format", "json", "--output"])
        .arg(&json_path)
        .arg(demo_auth())
        .output()
        .unwrap();
    let code = verify.status.code();
    assert!(json_path.exists());

    let md = bin()
        .args(["render", "--format", "markdown", "--from"])
        .arg(&json_path)
        .output()
        .unwrap();
    assert_eq!(
        md.status.code(),
        code,
        "render must reuse the verdict exit code"
    );
    let text = String::from_utf8_lossy(&md.stdout);
    assert!(text.contains("**Evidence:**"), "{text}");
    assert!(text.contains("advisory, not the verdict"));
}

// @req(CP-34)
#[test]
fn go_test_verbose_output_counts_as_per_test_evidence() {
    let out = "=== RUN   TestLogin\n--- PASS: TestLogin (0.00s)\n--- FAIL: TestLogout (0.01s)\n    --- SKIP: TestLogout/sub (0.00s)\nok  \tx\t0.1s\n";
    let obs = parse_observed_tests(out, "", true).expect("go test lines");
    assert_eq!(obs.formats, vec!["go-test".to_string()]);
    assert_eq!(obs.passed, vec!["TestLogin".to_string()]);
    assert_eq!(obs.failed, vec!["TestLogout".to_string()]);
    assert_eq!(obs.ignored, vec!["TestLogout/sub".to_string()]);
}

// @req(CP-34)
#[test]
fn mcp_negotiates_version_annotates_tools_and_rejects_unknown_tools() {
    let cfg = McpConfig::default();
    let init = rpc(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        &cfg,
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    let fallback = rpc(
        json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}),
        &cfg,
    );
    assert_eq!(fallback["result"]["protocolVersion"], "2025-06-18");

    let list = rpc(json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}), &cfg);
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 9);
    for t in tools {
        assert_eq!(
            t["annotations"]["readOnlyHint"], true,
            "read-only server: {t}"
        );
    }
    let exec_cfg = McpConfig {
        read_only: false,
        ..McpConfig::default()
    };
    let list = rpc(
        json!({"jsonrpc":"2.0","id":4,"method":"tools/list"}),
        &exec_cfg,
    );
    let verify = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "verify_project")
        .unwrap();
    assert_eq!(verify["annotations"]["readOnlyHint"], false);

    let unknown = rpc(
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"rm_rf","arguments":{}}}),
        &cfg,
    );
    assert_eq!(unknown["error"]["code"], -32602);
}

// @req(CP-34)
#[test]
fn mcp_results_are_compact_and_structured() {
    let cfg = McpConfig {
        allow_root: demo_auth(),
        ..McpConfig::default()
    };
    let resp = rpc(
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"scan_integrity","arguments":{"path": demo_auth().display().to_string()}}}),
        &cfg,
    );
    let result = &resp["result"];
    assert_eq!(result["isError"], false, "{resp}");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(!text.contains("\n  "), "text should be compact JSON");
    assert!(result["structuredContent"].is_object());
}
