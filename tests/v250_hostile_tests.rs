//! v0.25.0: hostile inputs, hermetic execution, safe outputs (CP-53).
//!
//! No repository content can abort, hang, escape or inject into CodeProof.

use codeproof::analyzer::{
    MAX_NESTING_DEPTH, analyze_source, collect_source_files, depth_refusal, nesting_depth,
};
use codeproof::api_http::{self, HttpConfig};
use codeproof::config::{CodeProofConfig, ContractSpec};
use codeproof::contracts::{ContractRunConfig, run_requirement_contracts};
use codeproof::exec::ExecutionPolicy;
use codeproof::language::Language;
use codeproof::model::ContractOutcome;
use codeproof::mutation::write_contained;
use codeproof::runner::run_command_with_policy;
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
    c.args(["--color", "never"]);
    c
}

/// A source file nested `n` levels deep, for each of the five families.
fn deep(lang: &str, n: usize) -> (String, String) {
    let o = "(".repeat(n);
    let c = ")".repeat(n);
    match lang {
        "py" => ("a.py".into(), format!("x = {o}1{c}\n")),
        "js" => (
            "b.js".into(),
            format!("let x = {}1{};\n", "[".repeat(n), "]".repeat(n)),
        ),
        "rs" => ("c.rs".into(), format!("fn f() {{ let x = {o}1{c}; }}\n")),
        "go" => ("d.go".into(), format!("package a\nvar x = {o}1{c}\n")),
        _ => ("E.java".into(), format!("class E {{ int x = {o}1{c}; }}\n")),
    }
}

fn lang_of(file: &str) -> Language {
    Language::from_path(Path::new(file)).unwrap()
}

// @req(CP-53)
#[test]
fn nesting_depth_counts_brackets_and_indentation() {
    assert_eq!(nesting_depth("f(a[b{c}])"), 3);
    assert_eq!(nesting_depth(")))((("), 3);
    assert_eq!(nesting_depth("def f():\n    if x:\n        pass\n"), 2);
    // Comments and blank lines do not open blocks.
    assert_eq!(nesting_depth("a\n\n        # c\nb\n"), 0);
    assert!(depth_refusal(&"(".repeat(MAX_NESTING_DEPTH)).is_none());
    let r = depth_refusal(&"(".repeat(MAX_NESTING_DEPTH + 1)).unwrap();
    assert!(r.contains("too deeply nested"), "{r}");
}

// @req(CP-53)
#[test]
fn deep_files_in_every_family_are_unanalysed_not_fatal() {
    for lang in ["py", "js", "rs", "go", "java"] {
        let (file, src) = deep(lang, 20_000);
        let a = analyze_source(&file, lang_of(&file), &src).unwrap();
        assert!(a.unanalyzed.is_some(), "{lang}");
        assert!(a.findings.is_empty() && a.tests.is_empty());
        // Just below the cap is analysed, on the large stack.
        let (file, src) = deep(lang, MAX_NESTING_DEPTH - 4);
        let a = analyze_source(&file, lang_of(&file), &src).unwrap();
        assert_eq!(a.unanalyzed, None, "{lang}");
    }
}

// @req(CP-53)
#[test]
fn deep_files_make_scan_and_verify_inconclusive_never_abort() {
    for lang in ["py", "js", "rs", "go", "java"] {
        let dir = tempfile::tempdir().unwrap();
        let (file, src) = deep(lang, 50_000);
        fs::write(dir.path().join(&file), src).unwrap();
        let out = bin().arg("scan").arg(dir.path()).output().unwrap();
        assert_eq!(out.status.code(), Some(3), "{lang}: scan");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("not analysed"), "{text}");

        let out = bin()
            .args(["scan", "--format", "json"])
            .arg(dir.path())
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["unanalyzed"][0]["file"], json!(file));

        let out = bin()
            .args(["verify", "--format", "json"])
            .arg(dir.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(3), "{lang}: verify");
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["verdict"], "inconclusive");
        let gates = v["inconclusive_gates"].to_string();
        assert!(gates.contains(&format!("{file}: not analysed")), "{gates}");
    }
}

// @req(CP-53)
#[cfg(unix)]
#[test]
fn symlinks_are_never_followed_out_of_the_tree() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.py"), "KEY = 'x'\n").unwrap();
    fs::create_dir(outside.path().join("pkg")).unwrap();
    fs::write(outside.path().join("pkg/mod.py"), "def f():\n    pass\n").unwrap();

    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    fs::write(r.join("real.py"), "def g():\n    return 1\n").unwrap();
    symlink(outside.path().join("secret.py"), r.join("leak.py")).unwrap();
    symlink(outside.path().join("pkg"), r.join("linked")).unwrap();
    symlink(r.join("real.py"), r.join("alias.py")).unwrap();
    symlink(r.join("loop"), r.join("loop")).unwrap();

    let files = collect_source_files(r, &CodeProofConfig::default()).unwrap();
    let names: Vec<&str> = files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(names, vec!["real.py"]);
}

// @req(CP-53)
#[cfg(unix)]
#[test]
fn mutants_are_only_written_to_regular_files_inside_the_workspace() {
    use std::os::unix::fs::symlink;
    let ws = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("victim.py");
    fs::write(&target, "original\n").unwrap();
    symlink(&target, ws.path().join("link.py")).unwrap();
    fs::create_dir(ws.path().join("src")).unwrap();
    fs::write(ws.path().join("src/ok.py"), "a\n").unwrap();

    assert!(write_contained(ws.path(), &ws.path().join("link.py"), b"PWNED").is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "original\n");
    // A file reached through a linked directory resolves outside too.
    symlink(outside.path(), ws.path().join("out")).unwrap();
    assert!(write_contained(ws.path(), &ws.path().join("out/victim.py"), b"PWNED").is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "original\n");

    write_contained(ws.path(), &ws.path().join("src/ok.py"), b"b\n").unwrap();
    assert_eq!(
        fs::read_to_string(ws.path().join("src/ok.py")).unwrap(),
        "b\n"
    );
}

// @req(CP-53)
#[cfg(unix)]
#[test]
fn a_background_child_cannot_outlive_or_hang_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("late");
    let policy = ExecutionPolicy::trusted_local();
    // The command exits at once; its background child would write later.
    let cmd = format!("(sleep 3; touch {}) & echo started", marker.display());
    let t = Instant::now();
    let r = run_command_with_policy(
        &cmd,
        dir.path(),
        &policy,
        Some(Duration::from_secs(20)),
        &[],
    )
    .unwrap();
    assert!(r.passed && !r.timed_out, "{r:?}");
    assert!(r.stdout.contains("started"));
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    std::thread::sleep(Duration::from_secs(4));
    assert!(!marker.exists(), "the background child survived the run");
}

// @req(CP-53)
#[cfg(target_os = "linux")]
#[test]
fn a_pipe_held_open_past_the_deadline_is_a_timeout_not_a_pass() {
    let has_setsid = Command::new("sh")
        .args(["-c", "command -v setsid"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_setsid {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let policy = ExecutionPolicy::trusted_local();
    // `setsid` leaves the process group and keeps stdout open.
    let t = Instant::now();
    let r = run_command_with_policy(
        "setsid sleep 30 & sleep 1; echo ok",
        dir.path(),
        &policy,
        Some(Duration::from_secs(3)),
        &[],
    )
    .unwrap();
    assert!(r.timed_out && !r.passed, "{r:?}");
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}

// @req(CP-53)
#[test]
fn repository_text_cannot_inject_terminal_sequences() {
    let dir = tempfile::tempdir().unwrap();
    // OSC 8 hyperlink, window title, clear screen and BEL in a test name,
    // which a finding then quotes.
    let payload =
        "\u{1b}]0;owned\u{7}\u{1b}]8;;https://evil\u{7}x\u{1b}]8;;\u{7}\u{1b}[2J\u{9b}31m\u{202e}";
    fs::write(
        dir.path().join("a.test.js"),
        format!("it(\"{payload}\", () => {{}});\n"),
    )
    .unwrap();
    for colour in ["never", "always"] {
        let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", colour, "scan"])
            .arg(dir.path())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("Assertionless"), "{text}");
        for bad in ["\u{1b}]", "\u{1b}[2J", "\u{7}", "\u{9b}", "\u{202e}"] {
            assert!(!text.contains(bad), "{colour}: {bad:?} in {text:?}");
        }
        if colour == "never" {
            assert!(!text.contains('\u{1b}'), "{text:?}");
        }
    }
}

// @req(CP-53)
#[test]
fn sarif_paths_are_repository_relative_and_percent_encoded() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo)
            .status()
            .unwrap()
            .success()
    );
    let proj = repo.join("svc a");
    fs::create_dir_all(proj.join("tests dir")).unwrap();
    fs::write(
        proj.join("tests dir/test_é#1.py"),
        "def test_x():\n    pass\n",
    )
    .unwrap();
    let out = bin()
        .args(["scan", "--format", "sarif"])
        .arg(&proj)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let run = &v["runs"][0];
    assert!(run["originalUriBaseIds"]["%SRCROOT%"].is_object());
    let loc = &run["results"][0]["locations"][0]["physicalLocation"]["artifactLocation"];
    assert_eq!(loc["uriBaseId"], "%SRCROOT%");
    assert_eq!(loc["uri"], "svc%20a/tests%20dir/test_%C3%A9%231.py");
}

// @req(CP-53)
#[test]
fn scan_fail_on_sets_the_blocking_severity() {
    let dir = tempfile::tempdir().unwrap();
    // A swallowed error is a Medium finding.
    fs::write(
        dir.path().join("svc.py"),
        "def f():\n    try:\n        g()\n    except Exception:\n        pass\n",
    )
    .unwrap();
    let code = |args: &[&str]| {
        bin()
            .arg("scan")
            .args(args)
            .arg(dir.path())
            .status()
            .unwrap()
            .code()
    };
    assert_eq!(code(&[]), Some(0), "default is high");
    assert_eq!(code(&["--fail-on", "medium"]), Some(1));
    assert_eq!(code(&["--fail-on", "low"]), Some(1));
    assert_eq!(code(&["--fail-on", "critical"]), Some(0));
    assert_eq!(code(&["--fail-on", "none"]), Some(0));
}

// @req(CP-53)
#[test]
fn a_large_sqlite_result_is_read_not_mistaken_for_a_timeout() {
    if Command::new("sqlite3").arg("-version").output().is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("big.db");
    let st = Command::new("sqlite3")
        .arg(&db)
        .arg(
            "CREATE TABLE t(v TEXT); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 20000) INSERT INTO t SELECT printf('%0100d', i) FROM n;",
        )
        .status()
        .unwrap();
    assert!(st.success());
    let spec: ContractSpec = serde_json::from_value(json!({
        "name": "big",
        "requirement_id": "R-1",
        "kind": "sqlite",
        "db_path": "big.db",
        "query": "SELECT v FROM t;",
        "expect_row_count": 20000,
        "timeout_ms": 20000,
    }))
    .unwrap();
    let cfg = ContractRunConfig {
        enabled: true,
        root: dir.path().to_path_buf(),
        policy: ExecutionPolicy::trusted_local(),
        ..ContractRunConfig::default()
    };
    let res = run_requirement_contracts(std::slice::from_ref(&spec), &cfg.policy, &cfg);
    assert_eq!(res[0].outcome, ContractOutcome::Passed, "{:?}", res[0]);
}

// @req(CP-53)
#[test]
fn a_slow_client_does_not_block_other_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let cfg = HttpConfig::default();
    let server = std::thread::spawn(move || api_http::serve(listener, &cfg, Some(2)).unwrap());

    // A client that sends part of its headers and then stalls.
    let mut slow = TcpStream::connect(&addr).unwrap();
    slow.write_all(b"GET /v1/version HTTP/1.1\r\nHost: 127.")
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));

    let t = Instant::now();
    let mut fast = TcpStream::connect(&addr).unwrap();
    fast.write_all(b"GET /v1/version HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .unwrap();
    let mut resp = String::new();
    fast.read_to_string(&mut resp).unwrap();
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());

    // Let the slow client finish so the server can stop.
    slow.write_all(b"0.0.1\r\n\r\n").unwrap();
    let mut rest = String::new();
    let _ = slow.read_to_string(&mut rest);
    server.join().unwrap();
}
