use codeproof::artifact::verify_proof_artifact;
use codeproof::bench::run_benchmark;
use codeproof::exec::{ExecutionPolicy, redact_secrets, sanitized_env};
use codeproof::mcp::{McpConfig, handle_rpc_value, resolve_allowed_path};
use codeproof::model::{
    EvidenceStatus, ExecutionMode, Mutant, MutantResult, MutantStatus, Verdict,
};
use codeproof::mutation::{classify_execution, summarize_results};
use codeproof::runner::{detect_zero_tests, run_command_with_policy};
use codeproof::verifier::{VerifyOptions, verify_project};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

fn write_minimal_rust_repo(dir: &Path, src_lib: &str, codeproof_toml: &str) {
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .unwrap();
    fs::write(dir.join("src/lib.rs"), src_lib).unwrap();
    fs::write(dir.join("codeproof.toml"), codeproof_toml).unwrap();
}

/// These tests compile and run cargo projects (mutation runs have a
/// timeout of 4x the baseline); run side by side they can starve each
/// other into timeouts and an INCONCLUSIVE verdict, so they run one at a
/// time.
fn heavy() -> std::sync::MutexGuard<'static, ()> {
    static HEAVY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    HEAVY.lock().unwrap_or_else(|e| e.into_inner())
}

// @req(CP-12)
#[test]
fn test_absent_or_zero_tests_and_missing_mutation_are_never_verified_or_pass() {
    let _serial = heavy();
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("sample");
    write_minimal_rust_repo(
        &repo,
        r#"
pub fn add(a: i32, b: i32) -> i32 { a + b }

#[cfg(test)]
mod tests {
    use super::*;
    // @req(REQ-1)
    #[test]
    fn test_add() {
        assert_eq!(add(1, 2), 3);
    }
}
"#,
        r#"
[project]
name = "sample"
test_command = "cargo test"

[thresholds]
min_mutation_score = 80.0
require_all_requirements = true

[[requirements]]
id = "REQ-1"
title = "Addition works"
files = ["src/lib.rs"]
tests = ["REQ-1"]
min_assertions = 1
"#,
    );

    // 1. --skip-tests must NOT mark REQ-1 Verified or Verdict Pass
    let mut skip_opts = VerifyOptions::for_path(repo.clone());
    skip_opts.run_tests = false;
    skip_opts.run_mutation = false;
    skip_opts.write_artifact = false;
    let skip_rep = verify_project(&skip_opts).unwrap();
    assert_eq!(skip_rep.verdict, Verdict::Inconclusive);
    assert_eq!(skip_rep.requirements[0].status, EvidenceStatus::NotTested);
    assert!(!skip_rep.inconclusive_gates.is_empty());

    // 2. Running baseline tests WITHOUT mutation when min_mutation_score is set must be Inconclusive (cannot bypass gate)
    let mut no_mut_opts = VerifyOptions::for_path(repo.clone());
    no_mut_opts.run_tests = true;
    no_mut_opts.run_mutation = false;
    no_mut_opts.write_artifact = false;
    let no_mut_rep = verify_project(&no_mut_opts).unwrap();
    assert_eq!(no_mut_rep.verdict, Verdict::Inconclusive);
    assert!(
        no_mut_rep
            .inconclusive_gates
            .iter()
            .any(|g| g.contains("min_mutation_score"))
    );

    // 3. Running a test command that executes 0 tests (cargo test -- non_existent) must be Inconclusive
    fs::write(
        repo.join("codeproof.toml"),
        r#"
[project]
name = "sample"
test_command = "cargo test non_existent_filter_xyz"

[thresholds]
require_all_requirements = true

[[requirements]]
id = "REQ-1"
title = "Addition works"
files = ["src/lib.rs"]
tests = ["REQ-1"]
min_assertions = 1
"#,
    )
    .unwrap();
    let zero_rep = verify_project(&no_mut_opts).unwrap();
    assert_eq!(zero_rep.verdict, Verdict::Inconclusive);
    assert_eq!(
        zero_rep.requirements[0].status,
        EvidenceStatus::Inconclusive
    );
    assert!(detect_zero_tests(
        "test result: ok. 0 passed; 0 failed; 0 ignored;",
        ""
    ));
}

// @req(CP-13)
#[test]
fn test_mutation_scoring_never_fakes_100_and_timeouts_never_count_as_killed() {
    let _serial = heavy();
    // Zero mutants -> None (never 100.0)
    let empty_summary = summarize_results(0, 0, 0, vec![]);
    assert_eq!(empty_summary.conclusive_score_pct, None);
    assert_eq!(empty_summary.conclusive_rate_pct, None);

    // Mix of killed, survived, and timeouts: timeouts must NOT inflate killed score
    let sample_m = Mutant {
        id: "m".into(),
        file: "src/lib.rs".into(),
        line: 1,
        column: 1,
        start_byte: 0,
        end_byte: 1,
        original: "+".into(),
        replacement: "-".into(),
        operator: "arith".into(),
        description: "m".into(),
    };
    let summary = summarize_results(
        5,
        5,
        0,
        vec![
            MutantResult {
                mutant: sample_m.clone(),
                status: MutantStatus::Killed,
                duration_ms: 10,
            },
            MutantResult {
                mutant: sample_m.clone(),
                status: MutantStatus::Survived,
                duration_ms: 10,
            },
            MutantResult {
                mutant: sample_m.clone(),
                status: MutantStatus::Timeout,
                duration_ms: 5000,
            },
            MutantResult {
                mutant: sample_m,
                status: MutantStatus::Timeout,
                duration_ms: 5000,
            },
        ],
    );
    assert_eq!(summary.killed, 1);
    assert_eq!(summary.survived, 1);
    assert_eq!(summary.timeouts, 2);
    assert_eq!(summary.conclusive_score_pct, Some(50.0));
    assert_eq!(summary.conclusive_rate_pct, Some(50.0));

    assert_eq!(
        classify_execution(true, false, false, -1, "", ""),
        MutantStatus::Timeout
    );
    assert_eq!(
        classify_execution(false, true, true, 0, "", ""),
        MutantStatus::InfraError
    );

    // Cross-mutant contamination cleanup & dependency cache invalidation test
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("contaminated");
    write_minimal_rust_repo(
        &repo,
        r#"
pub fn check(x: i32) -> bool { x >= 5 }

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    // @req(REQ-1)
    #[test]
    fn test_check() {
        if std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .contains("repo-")
        {
            assert!(
                !std::path::Path::new("side_effect.txt").exists(),
                "workspace contaminated!"
            );
            fs::write("side_effect.txt", "dirty").unwrap();
        }
        assert!(check(5));
        assert!(!check(4));
    }
}
"#,
        r#"
[project]
name = "contaminated"
test_command = "cargo test"

[thresholds]
require_all_requirements = true

[[requirements]]
id = "REQ-1"
title = "Clean workspace per mutant"
files = ["src/lib.rs"]
tests = ["REQ-1"]
min_assertions = 2
"#,
    );

    let mut opts = VerifyOptions::for_path(repo.clone());
    opts.run_mutation = true;
    opts.max_mutants = 5;
    opts.jobs = 1;
    opts.write_artifact = true;
    let rep1 = verify_project(&opts).unwrap();
    assert_eq!(rep1.verdict, Verdict::Pass);
    let m1 = rep1.mutation.unwrap();
    assert_eq!(m1.cached_hits, 0);
    assert!(m1.killed > 0);

    // Modify Cargo.toml (dependency manifest) -> must invalidate cache even though src/lib.rs is untouched!
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"sample\"\nversion = \"0.1.1\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .unwrap();
    let rep2 = verify_project(&opts).unwrap();
    let m2 = rep2.mutation.unwrap();
    assert_eq!(m2.cached_hits, 0);
}

// @req(CP-14)
#[test]
fn test_execution_security_policies_process_group_kill_env_and_mcp_containment() {
    let _serial = heavy();
    // 1. StaticOnly and Isolated refuse command execution
    assert!(ExecutionPolicy::static_only().ensure_can_execute().is_err());
    assert!(ExecutionPolicy::isolated().ensure_can_execute().is_err());

    // 2. Env sanitization strips sensitive variables while keeping PATH
    unsafe {
        std::env::set_var("AWS_SECRET_ACCESS_KEY", "supersecretvalue");
        std::env::set_var("OPENAI_API_KEY", "sk-testsecretvalue1234567890");
    }
    let clean_env = sanitized_env(&[], &[]);
    assert!(!clean_env.iter().any(|(k, _)| k == "AWS_SECRET_ACCESS_KEY"));
    assert!(!clean_env.iter().any(|(k, _)| k == "OPENAI_API_KEY"));
    assert!(clean_env.iter().any(|(k, _)| k == "PATH"));

    // 3. Secret redaction masks tokens
    let synthetic = format!("leak={}{}", concat!("sk", "-"), "abcdefghij1234567890abcd");
    let redacted = redact_secrets(&synthetic);
    assert!(!redacted.contains("abcdefghij1234567890abcd"));
    assert!(redacted.contains("[REDACTED_SECRET]"));

    // 4. Bounded output truncation
    let temp = tempfile::tempdir().unwrap();
    let mut policy = ExecutionPolicy::trusted_local();
    policy.max_output_bytes = 2048;
    let noisy = run_command_with_policy(
        "python3 -c 'print(\"A\" * 10000)' || printf '%10000s' ''",
        temp.path(),
        &policy,
        Some(Duration::from_secs(5)),
        &[],
    )
    .unwrap();
    assert!(noisy.output_truncated);
    assert!(noisy.stdout.len() <= 2048);

    // 5. Timeout kills entire process group (descendant sleep does not hold stdout open)
    let started = Instant::now();
    let timed = run_command_with_policy(
        "sleep 20 & wait",
        temp.path(),
        &policy,
        Some(Duration::from_millis(250)),
        &[],
    )
    .unwrap();
    assert!(timed.timed_out);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "process-group timeout took too long: {:?}",
        started.elapsed()
    );

    // 6. MCP workspace containment & read-only enforcement
    let workspace = temp.path().join("ws");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&outside).unwrap();

    assert!(resolve_allowed_path(&workspace, "../outside").is_err());
    assert!(resolve_allowed_path(&workspace, outside.to_str().unwrap()).is_err());
    assert!(resolve_allowed_path(&workspace, ".").is_ok());

    let ro_cfg = McpConfig {
        allow_root: workspace,
        read_only: true,
    };
    let ro_resp = handle_rpc_value(
        &json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "run_mutations",
                "arguments": { "path": "." }
            }
        }),
        &ro_cfg,
    )
    .unwrap();
    assert_eq!(ro_resp["result"]["isError"], true);
}

// @req(CP-15)
#[test]
fn test_manifest_freshness_checks_and_60_case_benchmark() {
    let _serial = heavy();
    // 1. Manifest captures config_digest & dependency_digest and detects changes
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("manifest-demo");
    write_minimal_rust_repo(
        &repo,
        "pub fn ok() -> bool { true }\n#[cfg(test)]\nmod t { #[test] fn t1() { assert!(super::ok()); } }\n",
        "[project]\nname = \"m\"\ntest_command = \"cargo test\"\n",
    );
    let mut opts = VerifyOptions::for_path(repo.clone());
    opts.write_artifact = true;
    let rep = verify_project(&opts).unwrap();
    assert_eq!(rep.manifest.authenticity, "unsigned_sha256_integrity_only");
    assert_eq!(
        rep.manifest.environment.execution_mode,
        ExecutionMode::TrustedLocal
    );
    assert!(!rep.limitations.is_empty());

    let art_path = repo.join(".codeproof/report.json");
    let chk1 = verify_proof_artifact(&art_path, &repo, None).unwrap();
    assert!(chk1.proof_hash_valid);
    assert!(chk1.source_tree_fresh);
    assert!(chk1.config_fresh);
    assert!(chk1.dependencies_fresh);

    // Mutate Cargo.toml -> dependencies_fresh becomes false
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"sample\"\nversion = \"0.2.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .unwrap();
    let chk2 = verify_proof_artifact(&art_path, &repo, None).unwrap();
    assert!(!chk2.dependencies_fresh);

    // 2. Run the regression bench (60 locked cases, plus the 48
    // test-declaration cases of 0.26.0) and verify real measured metrics
    let bench = run_benchmark();
    // ... plus 16 cases per language compiled in since 0.30.0.
    let (pd, pc) = polyglot_cases();
    assert_eq!(bench.total_cases, 144 + pd + pc);
    assert_eq!(bench.defective_cases, 77 + pd);
    assert_eq!(bench.clean_cases, 67 + pc);
    // Scored per (case, rule) since 0.24.0: the five CP003 detections that
    // co-occur with an expected CP004 count against precision.
    assert!(bench.precision.unwrap() >= 0.85);
    assert!(bench.recall.unwrap() >= 0.90);
}

/// The 0.30 and 0.37 regression cases per compiled-in language:
/// (defective, clean).
fn polyglot_cases() -> (usize, usize) {
    let mut d = 0;
    let mut c = 0;
    if cfg!(feature = "lang-kotlin") {
        d += 12;
        c += 10;
    }
    if cfg!(feature = "lang-csharp") {
        d += 12;
        c += 10;
    }
    if cfg!(feature = "lang-ruby") {
        d += 13;
        c += 9;
    }
    (d, c)
}
