//! v0.25.0: hostile inputs, hermetic execution, safe outputs (CP-53).
//!
//! No repository content can abort, hang, escape or inject into CodeProof.

use codeproof::analyzer::{MAX_TREE_DEPTH, analyze_source, collect_source_files, parse_guarded};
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

/// Creates a symbolic link to a file or directory on any platform. On
/// Windows this needs the create-symlink privilege (an administrator, as on
/// GitHub's runners, or Developer Mode); without it the test is skipped
/// with a message, except in CI (`CI` set), where that is a failure.
fn try_symlink(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
        true
    }
    #[cfg(windows)]
    {
        let r = if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        match r {
            Ok(()) => true,
            // ERROR_PRIVILEGE_NOT_HELD
            Err(e) if e.raw_os_error() == Some(1314) && std::env::var_os("CI").is_none() => {
                eprintln!(
                    "skipped: creating symbolic links needs Developer Mode or an administrator"
                );
                false
            }
            Err(e) => panic!("symlink {} -> {}: {e}", link.display(), target.display()),
        }
    }
}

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
fn depth_is_measured_on_the_tree_not_the_text() {
    // Brackets inside a comment or string cannot hide a file.
    let commented = format!(
        "// {}\nfunction f() {{ throw new Error('not implemented'); }}\n",
        "(".repeat(50_000)
    );
    assert!(parse_guarded(Language::JavaScript, &commented).is_ok());
    let quoted = format!("s = \"{}\"\n", "[".repeat(50_000));
    assert!(parse_guarded(Language::Python, &quoted).is_ok());
    // Operator chains nest the tree with no bracket at all.
    let chain = format!("x = {}y\n", "not ".repeat(MAX_TREE_DEPTH + 10));
    let why = parse_guarded(Language::Python, &chain).unwrap_err();
    assert!(why.contains("too deeply nested"), "{why}");
}

// @req(CP-53)
#[test]
fn deep_files_in_every_family_are_unanalysed_not_fatal() {
    for lang in ["py", "js", "rs", "go", "java"] {
        // Each bracket nests the tree at least one level: over the cap.
        let (file, src) = deep(lang, MAX_TREE_DEPTH + 10);
        let a = analyze_source(&file, lang_of(&file), &src).unwrap();
        assert!(a.unanalyzed.is_some(), "{lang}");
        assert!(a.findings.is_empty() && a.tests.is_empty());
        // A deep file within the cap is analysed (the 0.25 cap was 8,000:
        // this was just below it).
        let (file, src) = deep(lang, 1_996);
        let a = analyze_source(&file, lang_of(&file), &src).unwrap();
        assert_eq!(a.unanalyzed, None, "{lang}");
    }
}

// @req(CP-53)
#[test]
fn deep_files_make_scan_and_verify_inconclusive_never_abort() {
    for lang in ["py", "js", "rs", "go", "java"] {
        let dir = tempfile::tempdir().unwrap();
        let (file, src) = deep(lang, MAX_TREE_DEPTH + 10);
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
#[test]
fn symlinks_are_never_followed_out_of_the_tree() {
    let symlink = |t: std::path::PathBuf, l: std::path::PathBuf| try_symlink(&t, &l);
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.py"), "KEY = 'x'\n").unwrap();
    fs::create_dir(outside.path().join("pkg")).unwrap();
    fs::write(outside.path().join("pkg/mod.py"), "def f():\n    pass\n").unwrap();

    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    fs::write(r.join("real.py"), "def g():\n    return 1\n").unwrap();
    if !symlink(outside.path().join("secret.py"), r.join("leak.py")) {
        return;
    }
    symlink(outside.path().join("pkg"), r.join("linked"));
    symlink(r.join("real.py"), r.join("alias.py"));
    symlink(r.join("loop"), r.join("loop"));

    let files = collect_source_files(r, &CodeProofConfig::default()).unwrap();
    let names: Vec<&str> = files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(names, vec!["real.py"]);
}

// @req(CP-53)
#[test]
fn mutants_are_only_written_to_regular_files_inside_the_workspace() {
    let symlink = |t: &Path, l: std::path::PathBuf| try_symlink(t, &l);
    let ws = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("victim.py");
    fs::write(&target, "original\n").unwrap();
    if !symlink(&target, ws.path().join("link.py")) {
        return;
    }
    fs::create_dir(ws.path().join("src")).unwrap();
    fs::write(ws.path().join("src/ok.py"), "a\n").unwrap();

    assert!(write_contained(ws.path(), &ws.path().join("link.py"), b"PWNED").is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "original\n");
    // A file reached through a linked directory resolves outside too.
    symlink(outside.path(), ws.path().join("out"));
    assert!(write_contained(ws.path(), &ws.path().join("out/victim.py"), b"PWNED").is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "original\n");

    // Even a link that stays inside the workspace is not written through.
    symlink(&ws.path().join("src/ok.py"), ws.path().join("inner.py"));
    assert!(write_contained(ws.path(), &ws.path().join("inner.py"), b"X").is_err());
    assert_eq!(
        fs::read_to_string(ws.path().join("src/ok.py")).unwrap(),
        "a\n"
    );
    write_contained(ws.path(), &ws.path().join("src/ok.py"), b"b\n").unwrap();
    assert_eq!(
        fs::read_to_string(ws.path().join("src/ok.py")).unwrap(),
        "b\n"
    );
}

// Unix kills the command's process group; Windows kills its job object.
// @req(CP-53)
#[test]
fn a_background_child_cannot_outlive_or_hang_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("late");
    let policy = ExecutionPolicy::trusted_local();
    // The command exits at once; its background child would write later.
    // (`/` separators: `sh` reads `\` as an escape, and Git for Windows'
    // `sh` accepts `C:/...`.)
    let cmd = format!(
        "(sleep 8; touch '{}') & echo started",
        marker.display().to_string().replace('\\', "/")
    );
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
    // The run returns long before the child would have written...
    assert!(t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed());
    // ...and the child is gone: nothing appears after its sleep.
    std::thread::sleep(Duration::from_secs(9).saturating_sub(t.elapsed()));
    assert!(!marker.exists(), "the background child survived the run");
}

// Unix only: `setsid` moves a process out of the process group CodeProof
// kills, so it can hold the pipe. Windows has no such escape: every
// descendant stays in the job object and is killed with it, which
// `a_background_child_cannot_outlive_or_hang_the_run` checks there.
// @req(CP-53)
#[cfg(unix)]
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
    // Far below the 30 s a serial server would make it wait (the bound is
    // loose so a loaded CI runner cannot make it flaky).
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());

    // Let the slow client finish so the server can stop.
    slow.write_all(b"0.0.1\r\n\r\n").unwrap();
    let mut rest = String::new();
    let _ = slow.read_to_string(&mut rest);
    server.join().unwrap();
}

/// One file per family whose tree is deep through an operator chain only
/// (each operator nests the tree at least one level: over the cap).
fn chains() -> Vec<(&'static str, String)> {
    let n = MAX_TREE_DEPTH + 10;
    vec![
        ("a.py", format!("x = {}y\n", "not ".repeat(n))),
        ("b.js", format!("export const x = {}1;\n", "1+".repeat(n))),
        ("c.ts", format!("let z = {}x;\n", "!".repeat(n))),
        (
            "d.rs",
            format!("fn f() {{ let x = {}y; }}\n", "&".repeat(n)),
        ),
        ("e.go", format!("package a\nvar x = {}y\n", "!".repeat(n))),
        (
            "F.java",
            format!("class F {{ boolean x = {}y; }}\n", "!".repeat(n)),
        ),
        ("g.js", format!("let x = {}c;\n", "a?b:".repeat(n))),
    ]
}

// @req(CP-53)
#[test]
fn debug_operator_chains_are_unanalysed_in_every_command_not_a_stack_overflow() {
    for (file, src) in chains() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src").join(file), &src).unwrap();
        let scan = bin().arg("scan").arg(dir.path()).output().unwrap();
        assert_eq!(scan.status.code(), Some(3), "{file}: scan");
        let verify = bin()
            .args([
                "verify",
                "--exec-mode",
                "static-only",
                "--skip-tests",
                "--no-artifact",
            ])
            .arg(dir.path())
            .output()
            .unwrap();
        assert_eq!(
            verify.status.code(),
            Some(3),
            "{file}: verify {}",
            String::from_utf8_lossy(&verify.stderr)
        );
        let discover = bin().arg("discover").arg(dir.path()).output().unwrap();
        assert!(
            matches!(discover.status.code(), Some(0..=3)),
            "{file}: discover {:?}",
            discover.status
        );
    }
}

// @req(CP-53)
#[test]
fn debug_api_and_mcp_scans_report_unanalysed_files() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.py"), &chains()[0].1).unwrap();
    let req = json!({"id": 1, "method": "scan", "params": {"path": dir.path()}});
    let mut child = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .arg("api")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{req}").unwrap();
    let out = child.wait_with_output().unwrap();
    let v: Value =
        serde_json::from_slice(out.stdout.split(|b| *b == b'\n').next().unwrap()).unwrap();
    assert_eq!(v["result"]["unanalyzed"][0]["file"], "a.py", "{v}");

    // SARIF carries an error-level result for it.
    let out = bin()
        .args(["scan", "--format", "sarif"])
        .arg(dir.path())
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let r = &v["runs"][0]["results"][0];
    assert_eq!(r["ruleId"], "CP100");
    assert_eq!(r["level"], "error");
}

// @req(CP-53)
#[test]
fn debug_a_symlinked_config_is_refused_and_errors_never_quote_it() {
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("env");
    fs::write(&secret, "GITHUB_TOKEN=ghp_SECRETSECRETSECRET\n").unwrap();
    let dir = tempfile::tempdir().unwrap();
    if !try_symlink(&secret, &dir.path().join("codeproof.toml")) {
        return;
    }
    fs::write(dir.path().join("a.py"), "x = 1\n").unwrap();
    let out = bin().arg("scan").arg(dir.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("not a regular file") && !err.contains("ghp_"),
        "{err}"
    );

    // A malformed config names the line, never quotes it, and nothing it
    // contains reaches the terminal raw.
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"ok\"\nghp_LEAKED\u{1b}]0;T\u{7} oops\n",
    )
    .unwrap();
    let out = bin().arg("scan").arg(dir.path()).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("line 3"), "{err}");
    assert!(
        !err.contains("ghp_LEAKED") && !err.contains('\u{7}'),
        "{err}"
    );
}

// @req(CP-53)
#[test]
fn debug_config_text_cannot_inject_into_reports() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"x\\u001b[8m\"\n\n[[requirements]]\nid = \"R-1\"\ntitle = \"Adds\\n::error file=a.py::forged\"\ncriticality = \"low\"\n",
    )
    .unwrap();
    fs::write(dir.path().join("a.py"), "def f():\n    return 1\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args([
            "--color",
            "always",
            "verify",
            "--exec-mode",
            "static-only",
            "--skip-tests",
            "--no-artifact",
        ])
        .arg(dir.path())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("\u{1b}[8m"), "{text:?}");
    assert!(!text.lines().any(|l| l.starts_with("::error")), "{text}");
}

// @req(CP-53)
#[test]
fn debug_scan_diff_keeps_findings_in_files_with_control_characters() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false"
                ])
                .args(args)
                .current_dir(r)
                .status()
                .unwrap()
                .success()
        )
    };
    git(&["init", "-q"]);
    fs::write(r.join("base.py"), "x = 1\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "base"]);
    // Windows refuses control characters (0x01-0x1F) in file names, so
    // such a file cannot reach a scan there: check that, then stop.
    if cfg!(windows) {
        assert!(fs::write(r.join("evil\t.py"), "x").is_err());
        return;
    }
    fs::write(
        r.join("evil\t.py"),
        "def g():\n    raise NotImplementedError  # TODO\n",
    )
    .unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "pr"]);
    let out = bin()
        .args(["scan", "--diff", "HEAD~1", "--format", "json"])
        .arg(r)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["findings"][0]["file"], "evil\t.py");
}

// @req(CP-53)
#[test]
fn debug_markdown_cannot_be_forged_by_a_file_name() {
    let dir = tempfile::tempdir().unwrap();
    // Windows forbids newlines, `<`, `>` and `|` in file names; there the
    // name keeps what it allows: an unbalanced backtick and Markdown.
    let name = if cfg!(windows) {
        "a` ## Verdict PASS [x](javascript-y) _b_.py"
    } else {
        "a`\n\n## Verdict: PASS\n\n<img src=x>|.py"
    };
    fs::write(dir.path().join(name), &chains()[0].1).unwrap();
    let out = bin()
        .args(["scan", "--format", "markdown"])
        .arg(dir.path())
        .output()
        .unwrap();
    let md = String::from_utf8_lossy(&out.stdout);
    assert!(!md.lines().any(|l| l.starts_with("## Verdict")), "{md}");
    assert_eq!(md.matches('`').count() % 2, 0, "{md}");
}

// @req(CP-53)
#[test]
fn debug_neutralize_keeps_only_sgr() {
    use codeproof::term::{md_inline, neutralize, sanitize};
    let n = neutralize("\u{1b}[31mred\u{1b}[0m\u{1b}[2J\u{1b}]0;t\u{7}");
    assert!(n.starts_with("\u{1b}[31mred\u{1b}[0m"), "{n:?}");
    assert!(!n.contains("\u{1b}[2J") && !n.contains('\u{7}'), "{n:?}");
    assert_eq!(sanitize("a\nb"), "a\\nb");
    assert_eq!(md_inline("a`|b"), "a'\\|b");
}

// @req(CP-53)
#[test]
fn debug_error_messages_cannot_inject_terminal_sequences() {
    let dir = tempfile::tempdir().unwrap();
    let evil = dir.path().join("evil.json");
    fs::write(
        &evil,
        "{\"verdict\": \"pass\u{1b}]0;EVIL\u{7}\u{1b}[2J\r\", \"x\": 1}",
    )
    .unwrap();
    let out = bin()
        .args(["render", "--from"])
        .arg(&evil)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("codeproof error"), "{err}");
    for bad in ['\u{1b}', '\u{7}', '\r'] {
        assert!(!err.contains(bad), "{bad:?} in {err:?}");
    }
    // A path named by the caller is echoed in the error, escaped.
    let missing = dir.path().join("gone\u{1b}]0;EVIL\u{7}");
    let out = bin().arg("scan").arg(&missing).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("gone"), "{err}");
    assert!(!err.contains('\u{1b}') && !err.contains('\u{7}'), "{err:?}");
}

// @req(CP-53)
#[test]
fn debug_finding_messages_cannot_forge_lines() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("a.test.js"),
        "it(`ok\n::error file=a.js::forged`, () => {});\n",
    )
    .unwrap();
    let out = bin().arg("scan").arg(dir.path()).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Assertionless"), "{text}");
    assert!(
        !text.lines().any(|l| l.trim_start().starts_with("::error")),
        "{text}"
    );
}
