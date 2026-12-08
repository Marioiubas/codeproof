use codeproof::analyzer::{ScannedFile, analyze_source};
use codeproof::artifact::{verify_proof_artifact, write_report_artifact};
use codeproof::compare::{compare_reports, render_diff_markdown, render_diff_terminal};
use codeproof::config::CodeProofConfig;
use codeproof::discover::{discover_requirements, render_discovered_toml};
use codeproof::git_diff::parse_unified_diff;
use codeproof::html::render_html;
use codeproof::language::Language;
use codeproof::model::{FindingKind, MutantStatus, RequirementStatus, Verdict};
use codeproof::mutation::operators::generate_mutants;
use codeproof::sarif::render_sarif;
use codeproof::verifier::{VerifyOptions, suggest_remediations, verify_project};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn demo_auth_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-auth")
}

fn demo_polyglot_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-polyglot")
}

// @req(CP-01)
#[test]
fn test_ast_integrity_across_seven_languages_and_suppressions() {
    let rust_bad = r#"
pub fn pending_work() {
    todo!("implement later");
}

pub fn suppressed_work() {
    // codeproof:ignore[placeholder_impl]
    todo!("intentionally deferred");
}

pub fn silent_err(r: Result<(), ()>) {
    match r {
        Ok(()) => {}
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn skipped_case() {
        assert_eq!(1, 1);
    }

    #[test]
    fn tautology_case() {
        assert!(true);
    }
}
"#;
    let rust_res = analyze_source("src/bad.rs", Language::Rust, rust_bad).expect("parse rust");
    assert_eq!(rust_res.suppressed_findings, 1);
    assert_eq!(
        rust_res
            .findings
            .iter()
            .filter(|f| f.kind == FindingKind::PlaceholderImpl)
            .count(),
        1
    );
    assert!(
        rust_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::SwallowedError)
    );
    assert!(
        rust_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::SkippedTest)
    );
    assert!(
        rust_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::TautologicalAssertion)
    );

    // Synthetic test token constructed without raw literal triggers
    let synthetic_key = format!(
        "const API_KEY = \"{}{}\";",
        concat!("sk", "-"),
        "test1234567890abcdef12345"
    );
    let secret_res = analyze_source("src/secrets.ts", Language::TypeScript, &synthetic_key)
        .expect("parse secret");
    assert!(
        secret_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::HardcodedSecret)
    );

    // TS excessive mocking + skipped + tautology
    let ts_test = r#"
test("over mocked", () => {
    jest.mock("./db");
    jest.fn().mockReturnValue(1);
    expect(1).toBe(1);
});
"#;
    let ts_res = analyze_source("src/billing.test.ts", Language::TypeScript, ts_test)
        .expect("parse ts test");
    assert!(
        ts_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::ExcessiveMocking)
    );

    // Go & Java
    let go_src = r#"
package main
func Run(fn func() error) {
    if err := fn(); err != nil {
    }
}
func Pending() { panic("not implemented") }
"#;
    let go_res = analyze_source("pkg/service.go", Language::Go, go_src).expect("parse go");
    assert!(
        go_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::PlaceholderImpl)
    );
    assert!(
        go_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::SwallowedError)
    );

    let go_test = r#"
package main
import "testing"
// @req(GO-01)
func TestAuth(t *testing.T) {
    t.Fatal("fail")
}
func TestSkipped(t *testing.T) {
    t.Skip("skip")
}
"#;
    let go_test_res =
        analyze_source("pkg/service_test.go", Language::Go, go_test).expect("parse go test");
    assert_eq!(go_test_res.tests.len(), 2);
    assert!(
        go_test_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::SkippedTest)
    );

    let java_src = r#"
public class Svc {
    public void work() {
        throw new UnsupportedOperationException("todo");
    }
    public void handle() {
        try { run(); } catch (Exception e) {}
    }
}
"#;
    let java_res = analyze_source("src/Svc.java", Language::Java, java_src).expect("parse java");
    assert!(
        java_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::PlaceholderImpl)
    );
    assert!(
        java_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::SwallowedError)
    );

    let py_src = r#"
def process_order():
    raise NotImplementedError("todo")

def test_broken():
    assert True
"#;
    let py_res = analyze_source("app.py", Language::Python, py_src).expect("parse py");
    assert!(
        py_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::PlaceholderImpl)
    );
    assert!(
        py_res
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::TautologicalAssertion)
    );
}

// @req(CP-01)
#[test]
fn test_polyglot_fixture_scan_succeeds() {
    let scan = codeproof::verifier::scan_only(&demo_polyglot_dir(), None).expect("scan polyglot");
    assert_eq!(scan.files.len(), 8);
    assert!(
        scan.findings.len() >= 10,
        "expected polyglot issues across TS, Py, Go, Java"
    );
}

// @req(CP-02)
#[test]
fn test_demo_auth_verification_and_proof_integrity() {
    let temp_dir = tempfile::tempdir().expect("temp dir");
    let demo_copy = temp_dir.path().join("demo");
    copy_dir_recursive(&demo_auth_dir(), &demo_copy);

    let mut opts = VerifyOptions::for_path(demo_copy.clone());
    opts.run_mutation = false;
    opts.write_artifact = true;

    let report = verify_project(&opts).expect("verify demo-auth");
    let test_run = report.test_run.as_ref().expect("baseline test run");
    assert!(test_run.passed, "baseline cargo test should pass");
    assert_eq!(report.verdict, Verdict::Fail);
    assert_eq!(report.source_tree_hash.len(), 64);
    assert_eq!(report.proof_hash.len(), 64);

    let status_of = |id: &str| {
        report
            .requirements
            .iter()
            .find(|r| r.id == id)
            .expect("req present")
            .status
    };
    assert_eq!(status_of("AUTH-01"), RequirementStatus::Verified);
    assert_eq!(status_of("AUTH-03"), RequirementStatus::Failed);
    assert_eq!(status_of("AUTH-04"), RequirementStatus::Failed);
    assert_eq!(status_of("BOOK-01"), RequirementStatus::Failed);

    let artifact_path = demo_copy.join(".codeproof/report.json");
    assert!(artifact_path.exists());

    // Fresh untouched artifact verifies clean
    let check_ok = verify_proof_artifact(&artifact_path, &demo_copy, None).expect("check proof");
    assert!(check_ok.proof_hash_valid);
    assert!(check_ok.source_tree_fresh);

    // Modify a source file -> source_tree_fresh becomes false while proof_hash_valid remains true
    fs::write(
        demo_copy.join("src/tenant.rs"),
        "pub fn can_read_record(_a: &str, _b: &str) -> bool { true }\n",
    )
    .expect("mutate source");
    let check_stale = verify_proof_artifact(&artifact_path, &demo_copy, None).expect("check stale");
    assert!(check_stale.proof_hash_valid);
    assert!(!check_stale.source_tree_fresh);

    // Tamper the proof artifact -> proof_hash_valid becomes false
    let tampered = fs::read_to_string(&artifact_path)
        .unwrap()
        .replace("\"verdict\": \"fail\"", "\"verdict\": \"pass\"");
    fs::write(&artifact_path, tampered).expect("tamper proof");
    let check_tampered =
        verify_proof_artifact(&artifact_path, &demo_copy, None).expect("check tampered");
    assert!(!check_tampered.proof_hash_valid);
}

// @req(CP-03)
#[test]
fn test_parallel_mutation_and_unary_operators() {
    let mut opts = VerifyOptions::for_path(demo_auth_dir());
    opts.run_mutation = true;
    opts.max_mutants = 20;
    opts.jobs = 2;
    opts.write_artifact = false;

    let report = verify_project(&opts).expect("verify demo-auth with parallel mutation");
    let mutation = report.mutation.as_ref().expect("mutation summary");
    assert!(mutation.tested > 0);
    assert!(mutation.killed > 0);
    assert!(mutation.survived > 0);
    let score = mutation.conclusive_score_pct.expect("conclusive score");
    assert!(score > 0.0 && score < 100.0);

    let password_survivor = mutation.results.iter().any(|r| {
        r.status == MutantStatus::Survived
            && r.mutant.file.contains("password.rs")
            && r.mutant.original == ">="
            && r.mutant.replacement == ">"
    });
    assert!(
        password_survivor,
        "expected boundary mutant >= -> > in password.rs to survive"
    );

    let auth02 = report
        .requirements
        .iter()
        .find(|r| r.id == "AUTH-02")
        .expect("AUTH-02");
    assert_eq!(auth02.status, RequirementStatus::Weak);

    // Verify Go, Java, Python, and TS unary + binary mutant generation
    let poly_files = vec![
        ScannedFile {
            abs_path: PathBuf::from("a.go"),
            rel_path: "a.go".to_string(),
            language: Language::Go,
            source: "package p\nfunc check(x int, ok bool) bool { return !ok && x >= 1 }\n"
                .to_string(),
        },
        ScannedFile {
            abs_path: PathBuf::from("A.java"),
            rel_path: "A.java".to_string(),
            language: Language::Java,
            source: "class A { boolean check(int x, boolean ok) { return !ok && x >= 1; } }\n"
                .to_string(),
        },
        ScannedFile {
            abs_path: PathBuf::from("a.py"),
            rel_path: "a.py".to_string(),
            language: Language::Python,
            source: "def check(x, ok):\n    return (not ok) and x >= 1\n".to_string(),
        },
    ];
    let mutants = generate_mutants(&poly_files, None, 30, None).selected;
    assert!(
        mutants
            .iter()
            .any(|m| m.file == "a.go" && m.operator == "unary_not_remove")
    );
    assert!(
        mutants
            .iter()
            .any(|m| m.file == "A.java" && m.operator == "boundary_rel_ge_to_gt")
    );
    assert!(
        mutants
            .iter()
            .any(|m| m.file == "a.py" && m.operator == "unary_not_remove")
    );
}

// @req(CP-04)
#[test]
fn test_mcp_stdio_all_seven_tools_and_remediations() {
    let bin = env!("CARGO_BIN_EXE_codeproof");
    let mut child = Command::new(bin)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn codeproof mcp");

    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);

    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2024-11-05","capabilities":{{}},"clientInfo":{{"name":"test","version":"0.3"}}}}}}"#
    )
    .unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();

    let demo_path = demo_auth_dir().display().to_string();
    writeln!(
        stdin,
        "{}",
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "suggest_fixes",
                "arguments": { "path": demo_path, "mutate": false }
            }
        })
    )
    .unwrap();
    writeln!(
        stdin,
        "{}",
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "discover_requirements",
                "arguments": { "path": demo_path, "format": "toml" }
            }
        })
    )
    .unwrap();
    stdin.flush().unwrap();
    drop(stdin);

    let mut lines = Vec::new();
    let mut buf = String::new();
    while reader.read_line(&mut buf).unwrap() > 0 {
        lines.push(buf.trim().to_string());
        buf.clear();
    }

    let status = child.wait().expect("wait mcp");
    assert!(status.success());
    assert_eq!(lines.len(), 4);

    let r1: Value = serde_json::from_str(&lines[0]).expect("valid json 1");
    assert_eq!(r1["result"]["serverInfo"]["name"], "codeproof");

    let r2: Value = serde_json::from_str(&lines[1]).expect("valid json 2");
    let tools = r2["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 9);

    let r3: Value = serde_json::from_str(&lines[2]).expect("valid json 3");
    assert_eq!(r3["result"]["isError"], false);
    let payload: Value =
        serde_json::from_str(r3["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(payload["remediations_count"].as_u64().unwrap() >= 4);

    let r4: Value = serde_json::from_str(&lines[3]).expect("valid json 4");
    assert_eq!(r4["result"]["isError"], false);
    let disc: Value =
        serde_json::from_str(r4["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(disc["requirements_count"], 5);
    assert!(disc["toml"].as_str().unwrap().contains("[[requirements]]"));
}

// @req(CP-05)
#[test]
fn test_unified_diff_parsing_and_mutant_scoping() {
    let diff = r#"diff --git a/src/auth.rs b/src/auth.rs
--- a/src/auth.rs
+++ b/src/auth.rs
@@ -1,0 +2,2 @@
+// added line
+    return x >= 8;
"#;
    let scope = parse_unified_diff("HEAD", diff);
    assert!(scope.touches_file("src/auth.rs"));
    assert!(!scope.touches_file("src/other.rs"));
    assert!(scope.touches_line("src/auth.rs", 2));
    assert!(scope.touches_line("src/auth.rs", 3));
    assert!(!scope.touches_line("src/auth.rs", 10));

    let files = vec![ScannedFile {
        abs_path: PathBuf::from("src/auth.rs"),
        rel_path: "src/auth.rs".to_string(),
        language: Language::Rust,
        source: "fn a() -> bool { 1 == 1 }\nfn b(x: usize) -> bool {\n    x >= 8\n}\n".to_string(),
    }];
    let scoped = generate_mutants(&files, None, 20, Some(&scope)).selected;
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].line, 3);
    assert_eq!(scoped[0].original, ">=");
}

// @req(CP-06)
#[test]
fn test_sarif_and_html_reporting() {
    let mut opts = VerifyOptions::for_path(demo_auth_dir());
    opts.run_mutation = false;
    opts.write_artifact = false;
    let report = verify_project(&opts).expect("verify demo-auth");

    let sarif_str = render_sarif(&report).expect("render sarif");
    let sarif_json: Value = serde_json::from_str(&sarif_str).expect("valid sarif json");
    assert_eq!(sarif_json["version"], "2.1.0");
    assert_eq!(sarif_json["runs"][0]["tool"]["driver"]["name"], "CodeProof");
    assert!(
        !sarif_json["runs"][0]["results"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let html = render_html(&report);
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("CodeProof Verification Report"));
    assert!(html.contains(&report.proof_hash));
    assert!(html.contains("AUTH-01"));

    let fixes = suggest_remediations(&report);
    assert!(!fixes.is_empty());
}

// @req(CP-07)
#[test]
fn test_report_comparison_detects_regressions() {
    let mut opts = VerifyOptions::for_path(demo_auth_dir());
    opts.run_mutation = false;
    opts.write_artifact = false;
    let failing = verify_project(&opts).expect("verify demo-auth");

    // Simulate an improved baseline by modifying a cloned report
    let mut clean = failing.clone();
    clean.trust_score = 100;
    clean.findings.clear();
    for r in &mut clean.requirements {
        r.status = RequirementStatus::Verified;
    }

    let regressed = compare_reports(&clean, &failing);
    assert!(regressed.has_regressions);
    assert!(regressed.trust_score_delta < 0);
    assert!(!regressed.new_findings.is_empty());
    assert!(!regressed.regressed_requirements.is_empty());
    assert!(render_diff_terminal(&regressed).contains("REGRESSION DETECTED"));

    let improved = compare_reports(&failing, &clean);
    assert!(!improved.has_regressions);
    assert!(improved.trust_score_delta > 0);
    assert!(!improved.resolved_findings.is_empty());
    assert!(render_diff_markdown(&improved).contains("CLEAN"));
}

// @req(CP-08)
#[test]
fn test_cli_subcommands_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_codeproof");
    let temp = tempfile::tempdir().expect("tempdir");

    // init
    let init_out = Command::new(bin)
        .args(["init", temp.path().to_str().unwrap()])
        .output()
        .expect("run init");
    assert!(init_out.status.success());
    assert!(temp.path().join("codeproof.toml").exists());

    // compare via CLI on two report JSONs
    let mut opts = VerifyOptions::for_path(demo_auth_dir());
    opts.run_mutation = false;
    opts.write_artifact = false;
    let rep = verify_project(&opts).expect("verify");
    let p1 = temp.path().join("r1.json");
    let p2 = temp.path().join("r2.json");
    fs::write(&p1, serde_json::to_string_pretty(&rep).unwrap()).unwrap();
    fs::write(&p2, serde_json::to_string_pretty(&rep).unwrap()).unwrap();

    let cmp_out = Command::new(bin)
        .args(["compare", p1.to_str().unwrap(), p2.to_str().unwrap()])
        .output()
        .expect("run compare");
    assert!(cmp_out.status.success());

    // check-proof via CLI
    let demo_copy = temp.path().join("demo");
    copy_dir_recursive(&demo_auth_dir(), &demo_copy);
    let _ = write_report_artifact(&demo_copy, &rep).expect("write artifact");
    let chk_out = Command::new(bin)
        .args(["check-proof", demo_copy.to_str().unwrap()])
        .output()
        .expect("run check-proof");
    assert!(chk_out.status.success());
}

// @req(CP-09)
#[test]
fn test_content_addressed_mutant_cache_hit_and_invalidation() {
    let temp = tempfile::tempdir().expect("tempdir");
    let demo_copy = temp.path().join("demo");
    copy_dir_recursive(&demo_auth_dir(), &demo_copy);

    let mut opts = VerifyOptions::for_path(demo_copy.clone());
    opts.run_mutation = true;
    opts.max_mutants = 6;
    opts.jobs = 2;
    opts.use_cache = true;
    opts.write_artifact = true;

    // Run 1: cold cache -> 0 hits, cache file created
    let rep1 = verify_project(&opts).expect("run 1");
    let mut1 = rep1.mutation.expect("mutation 1");
    assert_eq!(mut1.cached_hits, 0);
    assert!(mut1.tested > 0);
    // The cache lives outside the repository so the repository cannot pre-seed it.
    assert!(codeproof::cache::default_cache_path(&demo_copy).exists());
    assert!(!demo_copy.join(".codeproof/cache.json").exists());

    // Run 2: warm cache -> all mutants served from cache instantly
    let rep2 = verify_project(&opts).expect("run 2");
    let mut2 = rep2.mutation.expect("mutation 2");
    assert_eq!(mut2.cached_hits, mut2.tested);
    assert_eq!(mut2.conclusive_score_pct, mut1.conclusive_score_pct);

    // Modify a source file -> source_tree_hash changes, cache entries invalidated
    fs::write(
        demo_copy.join("src/password.rs"),
        "pub fn is_valid_password(password: &str) -> bool {\n    password.len() >= 10 && password.chars().any(|c| c.is_ascii_digit())\n}\n",
    )
    .expect("edit password.rs");
    let rep3 = verify_project(&opts).expect("run 3");
    let mut3 = rep3.mutation.expect("mutation 3");
    assert_eq!(mut3.cached_hits, 0);
    assert!(mut3.tested > 0);
}

// @req(CP-05)
#[test]
fn test_real_git_repo_diff_scoped_mutation() {
    let temp = tempfile::tempdir().expect("tempdir");
    let repo = temp.path().join("git-demo");
    copy_dir_recursive(&demo_auth_dir(), &repo);

    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run_git(&["init"]);
    run_git(&["add", "."]);
    run_git(&[
        "-c",
        "user.name=CodeProof Test",
        "-c",
        "user.email=test@codeproof.local",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-m",
        "initial",
    ]);

    // Edit only src/password.rs after commit
    let orig = fs::read_to_string(repo.join("src/password.rs")).unwrap();
    let updated = orig.replace("password.len() >= 8", "password.len() >= 9");
    fs::write(repo.join("src/password.rs"), updated).unwrap();

    let mut opts = VerifyOptions::for_path(repo.clone());
    opts.run_mutation = true;
    opts.max_mutants = 20;
    opts.diff_ref = Some("HEAD".to_string());
    opts.write_artifact = false;

    let report = verify_project(&opts).expect("verify git diff");
    assert_eq!(report.diff_base.as_deref(), Some("HEAD"));
    let mutation = report.mutation.expect("mutation summary");
    assert!(mutation.tested > 0);
    assert!(
        mutation
            .results
            .iter()
            .all(|r| r.mutant.file == "src/password.rs"),
        "expected diff-scoped mutation to only test src/password.rs"
    );
}

// @req(CP-10)
#[test]
fn test_discover_requirements_and_quality_metrics() {
    let (cfg, _) = CodeProofConfig::load(&demo_auth_dir(), None).unwrap();
    let items = discover_requirements(&demo_auth_dir(), &cfg).expect("discover demo-auth");
    assert_eq!(items.len(), 5);
    assert!(items.iter().all(|i| i.covered));

    let generated = render_discovered_toml("demo-auth", Some("cargo test"), &items);
    let parsed: CodeProofConfig = toml::from_str(&generated).expect("valid generated toml");
    assert_eq!(parsed.requirements.len(), 5);

    let mut opts = VerifyOptions::for_path(demo_auth_dir());
    opts.run_mutation = false;
    opts.write_artifact = false;
    let report = verify_project(&opts).expect("verify");
    let qm = report.quality_metrics.expect("quality metrics present");
    assert!(qm.avg_assertions_per_test > 0.0);
    assert!(qm.max_function_complexity >= 1);
}

// @req(CP-11)
#[test]
fn test_cli_dx_subcommands_explain_doctor_discover_watch() {
    let bin = env!("CARGO_BIN_EXE_codeproof");

    let explain_one = Command::new(bin)
        .args(["explain", "CP001"])
        .output()
        .expect("explain CP001");
    assert!(explain_one.status.success());
    let explain_txt = String::from_utf8_lossy(&explain_one.stdout);
    assert!(explain_txt.contains("Placeholder Implementation"));

    let explain_all = Command::new(bin)
        .args(["explain", "all"])
        .output()
        .expect("explain all");
    assert!(explain_all.status.success());
    assert!(String::from_utf8_lossy(&explain_all.stdout).contains("CP101"));

    let doctor_out = Command::new(bin)
        .args(["doctor", demo_auth_dir().to_str().unwrap()])
        .output()
        .expect("doctor");
    assert!(doctor_out.status.success());
    assert!(String::from_utf8_lossy(&doctor_out.stdout).contains("tree-sitter grammars"));

    let discover_out = Command::new(bin)
        .args([
            "discover",
            demo_auth_dir().to_str().unwrap(),
            "--format",
            "toml",
        ])
        .output()
        .expect("discover");
    assert!(discover_out.status.success());
    assert!(String::from_utf8_lossy(&discover_out.stdout).contains("[[requirements]]"));

    let watch_out = Command::new(bin)
        .args([
            "watch",
            demo_auth_dir().to_str().unwrap(),
            "--max-cycles",
            "1",
        ])
        .output()
        .expect("watch");
    assert_eq!(watch_out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&watch_out.stdout).contains("Watch Cycle #1"));
}

fn copy_dir_recursive(src: &PathBuf, dst: &PathBuf) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name == "target" || name == ".codeproof" {
            continue;
        }
        let target = dst.join(&name);
        if entry.path().is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}
