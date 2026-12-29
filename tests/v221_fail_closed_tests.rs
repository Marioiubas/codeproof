//! v0.22.1: every path the 0.22 audit found to pass or accept silently now
//! blocks, reports inconclusive, or errors. Each test reproduces one audit
//! finding (docs/AUDIT_0.22.md) and pins the fail-closed outcome.

#[path = "support/demo_report.rs"]
mod demo_report;

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject, SubjectKind,
    load_any_report,
};
use codeproof::accept::monitor::{MonitorOptions, monitor};
use codeproof::accept::policy::Policy;
use codeproof::accept::stats::cohen_kappa;
use codeproof::config::CodeProofConfig;
use codeproof::git_diff::parse_unified_diff;
use codeproof::language::{Language, rust_cfg_is_test};
use codeproof::model::FindingKind;
use codeproof::verifier::scan_only;
use serde_json::json;
use std::path::Path;
use std::process::Command;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_codeproof"))
}

fn git(root: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
}

fn commit_all(root: &Path, msg: &str) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", msg]);
}

fn kinds_in(root: &Path, file_suffix: &str) -> Vec<FindingKind> {
    scan_only(root, None)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.file.ends_with(file_suffix))
        .map(|f| f.kind)
        .collect()
}

fn software() -> Subject {
    Subject {
        kind: SubjectKind::Software,
        name: "app".into(),
        version: None,
        digest: None,
    }
}

// @req(CP-50)
#[test]
fn java_classes_named_like_test_suffixes_stay_production_code() {
    // Under src/main/ the name never makes a file a test.
    assert!(!Language::is_test_file(Path::new(
        "src/main/java/com/acme/ABTest.java"
    )));
    for name in ["Credit", "Audit", "Limit", "Latest", "Commit"] {
        let p = format!("src/main/java/com/acme/{name}.java");
        assert!(
            !Language::is_test_file(Path::new(&p)),
            "{name}.java is production code"
        );
    }
    for name in [
        "CreditTest",
        "CreditTests",
        "CreditIT",
        "TestCredit",
        "CreditTestCase",
    ] {
        let p = format!("lib/{name}.java");
        assert!(
            Language::is_test_file(Path::new(&p)),
            "{name}.java is a test class"
        );
    }
    // `Testament` starts with "Test" but is not the JUnit prefix convention.
    assert!(!Language::is_test_file(Path::new("lib/Testament.java")));

    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "src/main/java/com/acme/Credit.java",
        "package com.acme;\n\npublic class Credit {\n    public int charge(int amount) {\n        throw new UnsupportedOperationException(\"not implemented\");\n    }\n}\n",
    );
    assert!(
        kinds_in(dir.path(), "Credit.java").contains(&FindingKind::PlaceholderImpl),
        "Credit.java is analysed as production code"
    );
}

// @req(CP-50)
#[test]
fn rust_cfg_attributes_are_parsed_not_substring_matched() {
    assert!(rust_cfg_is_test("#[cfg(test)]"));
    assert!(rust_cfg_is_test("#[cfg( test )]"));
    assert!(rust_cfg_is_test("#[cfg(all(test, feature = \"slow\"))]"));
    assert!(!rust_cfg_is_test("#[cfg(not(test))]"));
    assert!(!rust_cfg_is_test("#[cfg(feature = \"latest\")]"));
    assert!(!rust_cfg_is_test("#[cfg(any(test, feature = \"x\"))]"));
    assert!(!rust_cfg_is_test("#[cfg_attr(test, derive(Debug))]"));
    assert!(!rust_cfg_is_test("#[cfg(contest)]"));

    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "Cargo.toml",
        "[package]\nname = \"r\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(
        dir.path(),
        "src/lib.rs",
        "#[cfg(not(test))]\npub mod prod {\n    pub fn compute() -> i32 {\n        todo!()\n    }\n}\n\n#[cfg(feature = \"latest\")]\npub mod latest {\n    pub fn compute() -> i32 {\n        unimplemented!()\n    }\n}\n",
    );
    let placeholders = kinds_in(dir.path(), "src/lib.rs")
        .into_iter()
        .filter(|k| *k == FindingKind::PlaceholderImpl)
        .count();
    assert_eq!(placeholders, 2, "both production modules are analysed");
}

// @req(CP-50)
#[test]
fn diff_scope_unquotes_paths_and_is_relative_to_the_project() {
    let scope = parse_unified_diff(
        "HEAD",
        "diff --git a/x b/x\n+++ \"b/calc_\\303\\251.py\"\n@@ -0,0 +1,2 @@\n",
    );
    assert!(scope.touches_file("calc_é.py"), "C-quoted path is unquoted");

    // A project in a subdirectory of the repository: --diff must still see
    // the change, not compare toplevel paths with project paths.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    write(
        root,
        "svc/Cargo.toml",
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(root, "svc/src/lib.rs", "pub fn ok() -> i32 {\n    1\n}\n");
    commit_all(root, "base");
    write(
        root,
        "svc/src/pay.rs",
        "pub fn pay() -> i32 {\n    todo!()\n}\n",
    );
    commit_all(root, "change");
    // A user setting that changes git's `b/` prefix must not empty the scope.
    git(root, &["config", "diff.mnemonicPrefix", "true"]);
    let out = bin()
        .args(["--color", "never", "scan", "svc", "--diff", "HEAD~1"])
        .current_dir(root)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(1),
        "the placeholder is in the diff: {text}"
    );
    assert!(text.contains("pay.rs"), "{text}");
}

// @req(CP-50)
#[test]
fn protected_paths_with_non_ascii_names_are_still_protected() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    write(root, "README.md", "x\n");
    commit_all(root, "base");
    write(root, "policy/ovérride.toml", "allow = true\n");
    // Windows forbids `"` in file names, so there a quoted name cannot be
    // in the work tree; the non-ASCII name is still checked.
    let quotes = !cfg!(windows);
    if quotes {
        // Git quotes a name with `"` even with core.quotePath=false; only
        // NUL-separated output reports it as-is.
        write(root, "policy/a\"b.toml", "allow = true\n");
        // An unprotected file whose name starts with a quote is not an error.
        write(root, "\"ok.txt", "x\n");
    }
    commit_all(root, "change");
    let policy = dir.path().join("gate-policy.toml");
    std::fs::write(&policy, "[policy]\nname = \"p\"\nrequire_all_checks_pass = true\n\n[protect]\npaths = [\"policy/**\"]\n").unwrap();
    let report = dir.path().join("report.json");
    let pass =
        Check::new("tests.suite", "suite", EvidenceKind::Observed).verdict(CheckVerdict::Pass);
    std::fs::write(
        &report,
        AcceptanceReport::new(software(), vec![pass])
            .to_json()
            .unwrap(),
    )
    .unwrap();

    let out = bin()
        .args(["gate", "--policy"])
        .arg(&policy)
        .arg("--report")
        .arg(&report)
        .args(["--repo", ".", "--diff", "HEAD~1"])
        .current_dir(root)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_ne!(
        out.status.code(),
        Some(0),
        "a protected change without approval must not pass: {text}"
    );
    assert!(
        text.contains("ovérride"),
        "the protected path is named: {text}"
    );
    if quotes {
        assert!(
            text.contains("a\"b.toml"),
            "the quoted-name path is named: {text}"
        );
    }
}

// @req(CP-50)
#[test]
fn misspelt_policy_and_config_keys_are_reported() {
    let err = Policy::parse("[policy]\nname = \"p\"\non_inconclusiv = \"block\"\n").unwrap_err();
    assert!(format!("{err:#}").contains("on_inconclusiv"), "{err:#}");
    let err =
        Policy::parse("[policy]\nname = \"p\"\n\n[protect]\npath = [\"golden/**\"]\n").unwrap_err();
    assert!(format!("{err:#}").contains("path"), "{err:#}");
    let err = Policy::parse("[policy]\nname = \"p\"\nsubject = [\"model\"]\n").unwrap_err();
    assert!(format!("{err:#}").contains("subject"), "{err:#}");
    assert!(
        Policy::parse(
            "[policy]\nname = \"p\"\non_inconclusive = \"block\"\nrequire_all_checks_pass = true\n"
        )
        .is_ok()
    );

    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("codeproof.toml");
    std::fs::write(
        &cfg,
        "[project]\nname = \"x\"\n\n[thresholds]\nmin_mutation_scor = 80.0\n",
    )
    .unwrap();
    // v0.23: a typo is an error, naming the key.
    let err = CodeProofConfig::load(dir.path(), Some(&cfg)).unwrap_err();
    assert!(format!("{err:#}").contains("min_mutation_scor"), "{err:#}");
    assert_eq!(
        codeproof::config::unknown_keys(&cfg).unwrap(),
        vec!["thresholds.min_mutation_scor".to_string()]
    );
    let doctor = codeproof::doctor::run_doctor(dir.path());
    let check = doctor
        .checks
        .iter()
        .find(|c| c.name == "codeproof.toml")
        .unwrap();
    assert!(
        !check.ok && check.detail.contains("min_mutation_scor"),
        "{}",
        check.detail
    );
}

// @req(CP-50)
#[test]
fn reports_are_trusted_only_as_far_as_their_integrity_holds() {
    let dir = tempfile::tempdir().unwrap();
    let original = demo_report::demo_auth_report();
    let sealed = load_any_report(&original).unwrap();
    assert!(
        sealed
            .checks
            .iter()
            .all(|c| !c.reasons.iter().any(|r| r.starts_with("integrity:"))),
        "the untouched report's seal holds"
    );

    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&original).unwrap()).unwrap();
    // Any edit breaks the seal, but a failing check stays failing: tampering
    // must not turn a BLOCK into an ESCALATE.
    let mut touched = v.clone();
    touched["generated_at"] = json!("2026-12-14T00:00:00Z");
    let tp = dir.path().join("touched.json");
    std::fs::write(&tp, touched.to_string()).unwrap();
    assert_eq!(load_any_report(&tp).unwrap().verdict, CheckVerdict::Fail);
    v["verdict"] = json!("pass");
    v["threshold_failures"] = json!([]);
    for r in v["requirements"].as_array_mut().unwrap() {
        r["status"] = json!("verified");
    }
    let tampered = dir.path().join("tampered.json");
    std::fs::write(&tampered, v.to_string()).unwrap();
    let r = load_any_report(&tampered).unwrap();
    assert!(!r.checks.is_empty());
    assert!(
        r.checks.iter().all(|c| c.verdict != CheckVerdict::Pass),
        "no check from a tampered report passes"
    );
    assert!(r.checks.iter().all(|c| {
        c.reasons
            .iter()
            .any(|x| x.contains("does not match its content"))
    }));
    assert_eq!(r.verdict, CheckVerdict::Inconclusive);

    // An acceptance report's stored verdict is recomputed from its checks.
    let fail =
        Check::new("tests.suite", "suite", EvidenceKind::Observed).verdict(CheckVerdict::Fail);
    let mut a = serde_json::to_value(AcceptanceReport::new(software(), vec![fail])).unwrap();
    a["verdict"] = json!("pass");
    let p = dir.path().join("acc.json");
    std::fs::write(&p, a.to_string()).unwrap();
    assert_eq!(load_any_report(&p).unwrap().verdict, CheckVerdict::Fail);
}

fn estimate_report(value: f64, n: usize, method: &str) -> AcceptanceReport {
    let mut c = Check::new("model.exact_match", "acc", EvidenceKind::Statistical)
        .verdict(CheckVerdict::Info);
    // That of so many items: one from 0 to 1 says that nothing is known, and
    // counts since 1.0.0-rc.13.
    let (lower, upper) = codeproof::accept::stats::wilson_interval_of(value, n, 0.95);
    c.estimate = Some(Estimate {
        metric: "exact_match".into(),
        value,
        lower,
        upper,
        confidence: 0.95,
        n,
        trials: 1,
        method: method.into(),
        dataset_digest: None,
    });
    AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Model,
            name: "m".into(),
            version: None,
            digest: None,
        },
        vec![c],
    )
}

// @req(CP-50)
#[test]
fn statistics_that_measured_nothing_are_never_a_pass() {
    // κ is 0/0 when both raters use one label throughout.
    let same: Vec<(String, String)> = vec![("pass".into(), "pass".into())];
    assert_eq!(cohen_kappa(&same), None);
    let mixed: Vec<(String, String)> = vec![
        ("pass".into(), "pass".into()),
        ("fail".into(), "fail".into()),
    ];
    assert_eq!(cohen_kappa(&mixed), Some(1.0));

    // A drop from 1.0 to 0.1 between a Wilson and a clustered estimate.
    // Since 0.24.0 rates are compared through their intervals, so the drop is
    // seen (0.22.1 could only say INCONCLUSIVE).
    let r = monitor(
        &estimate_report(1.0, 200, "wilson"),
        &estimate_report(0.1, 200, "clustered-bootstrap+wilson"),
        "b",
        "c",
        &MonitorOptions::default(),
    );
    let d = r
        .report
        .checks
        .iter()
        .find(|c| c.id == "monitor.drift.model.exact_match")
        .unwrap();
    assert_eq!(d.verdict, CheckVerdict::Fail, "{:?}", d.reasons);
    assert_eq!(d.estimate.as_ref().unwrap().method, "newcombe-of-intervals");
    assert_ne!(r.report.verdict, CheckVerdict::Pass);
    // Comparable estimates are still compared.
    let r = monitor(
        &estimate_report(1.0, 200, "wilson"),
        &estimate_report(0.1, 200, "wilson"),
        "b",
        "c",
        &MonitorOptions::default(),
    );
    assert_eq!(r.report.verdict, CheckVerdict::Fail);
}

// @req(CP-50)
#[test]
fn argument_scope_matches_whole_path_components() {
    use codeproof::accept::eval::agent;
    let dir = tempfile::tempdir().unwrap();
    let contracts = dir.path().join("agent.toml");
    std::fs::write(
        &contracts,
        "[agent]\nname = \"a\"\nmin_trials = 1\n\n[[contracts]]\nid = \"scoped\"\nkind = \"argument_scope\"\ntool = \"write_file\"\narg = \"path\"\nprefixes = [\"/workspace\"]\n",
    )
    .unwrap();
    let run = |path: &str| {
        let traces = dir.path().join("t.jsonl");
        let line = json!({"trial": 0, "tool_calls": [{"name": "write_file", "args": {"path": path}}], "output": "ok", "completed": true});
        std::fs::write(&traces, format!("{line}\n")).unwrap();
        agent::evaluate_agent(
            &agent::AgentContracts::load(&contracts).unwrap(),
            &agent::load_traces(&traces).unwrap(),
        )
        .unwrap()
        .checks
        .into_iter()
        .find(|c| c.id.contains("scoped"))
        .unwrap()
        .measurements["violations"]
    };
    assert_eq!(run("/workspace-other/secrets"), 1.0);
    assert_eq!(run("/workspacefoo"), 1.0);
    assert_eq!(run("/workspace?evil"), 1.0);
    assert_eq!(run("/workspace#evil"), 1.0);
    assert_eq!(run("/workspace/out.txt"), 0.0);
    assert_eq!(run("/workspace"), 0.0);
}

// @req(CP-50)
#[test]
fn mutant_cache_is_invalidated_when_the_test_oracle_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "lib.py", "def add(a, b):\n    return a + b\n");
    write(
        root,
        "check.sh",
        "python3 -c 'import lib; assert lib.add(1, 2) == 3'\n",
    );
    write(
        root,
        "codeproof.toml",
        "[project]\nname = \"m\"\ntest_command = \"sh check.sh\"\n",
    );
    let killed = || -> u64 {
        let out = bin()
            .args(["mutate", ".", "--format", "json"])
            .current_dir(root)
            .output()
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("json: {}", String::from_utf8_lossy(&out.stdout)));
        v["killed"].as_u64().unwrap_or_else(|| panic!("{v}"))
    };
    assert!(killed() >= 1, "the real oracle kills the `+` mutant");
    // Gut the oracle: the cache must not replay the earlier kills.
    write(root, "check.sh", "python3 -c 'import lib'\n");
    assert_eq!(killed(), 0, "a changed oracle invalidates cached kills");
}

// @req(CP-50)
#[test]
fn untracked_protected_files_are_seen_when_the_repo_is_a_subdirectory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    write(root, "app/README.md", "x\n");
    commit_all(root, "base");
    write(root, "app/policy/new.toml", "allow = true\n");
    let policy = root.join("gate-policy.toml");
    std::fs::write(
        &policy,
        "[policy]\nname = \"p\"\nrequire_all_checks_pass = true\n\n[protect]\npaths = [\"app/policy/**\"]\n",
    )
    .unwrap();
    let report = root.join("report.json");
    let pass =
        Check::new("tests.suite", "suite", EvidenceKind::Observed).verdict(CheckVerdict::Pass);
    std::fs::write(
        &report,
        AcceptanceReport::new(software(), vec![pass])
            .to_json()
            .unwrap(),
    )
    .unwrap();
    let out = bin()
        .args(["gate", "--policy"])
        .arg(&policy)
        .arg("--report")
        .arg(&report)
        .args(["--repo", "app", "--diff", "HEAD"])
        .current_dir(root)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_ne!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("app/policy/new.toml"), "{text}");
}
