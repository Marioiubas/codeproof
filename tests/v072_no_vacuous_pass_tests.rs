//! v0.7.2 regressions: CodeProof must never report PASS without evidence, and
//! must never crash on non-ASCII source.

use codeproof::analyzer::{analyze_source, extract_requirement_ids};
use codeproof::language::Language;
use codeproof::model::{EvidenceStatus, Verdict};
use codeproof::verifier::{VerifyOptions, scan_only, verify_project};
use std::fs;
use std::path::{Path, PathBuf};

fn opts(root: PathBuf) -> VerifyOptions {
    let mut o = VerifyOptions::for_path(root);
    o.write_artifact = false;
    o.run_mutation = false;
    o
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name == "target" || name == "Cargo.lock" || name == ".codeproof" {
            continue;
        }
        let to = dst.join(&name);
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

// @req(CP-31)
#[test]
fn missing_path_is_an_error_and_is_never_created() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("does-not-exist");
    assert!(verify_project(&opts(missing.clone())).is_err());
    assert!(scan_only(&missing, None).is_err());
    assert!(
        !missing.exists(),
        "verify must never create the target path"
    );
}

// @req(CP-31)
#[test]
fn empty_tree_is_inconclusive_not_pass() {
    let temp = tempfile::tempdir().unwrap();
    let report = verify_project(&opts(temp.path().to_path_buf())).unwrap();
    assert_eq!(report.verdict, Verdict::Inconclusive);
}

// @req(CP-31)
#[test]
fn orphan_test_that_never_compiles_is_not_verified() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("orphan-test");
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/regressions/orphan-test"),
        &repo,
    );
    let report = verify_project(&opts(repo)).unwrap();

    let sum = report
        .requirements
        .iter()
        .find(|r| r.id == "SUM-1")
        .unwrap();
    let mul = report
        .requirements
        .iter()
        .find(|r| r.id == "MUL-1")
        .unwrap();
    assert_eq!(sum.status, EvidenceStatus::NotTested);
    assert!(
        sum.reasons
            .iter()
            .any(|r| r.contains("never observed running"))
    );
    assert_eq!(mul.status, EvidenceStatus::Verified);
    assert_ne!(report.verdict, Verdict::Pass);
}

// @req(CP-32)
#[test]
fn non_ascii_comments_do_not_panic() {
    let src = "// café req: AUTH-1 — naïve ünïcödé\npub fn f() -> u32 { 1 }\n#[test]\nfn t() { // req: AUTH-2 ✓\n assert_eq!(f(), 1); }\n";
    let ids = extract_requirement_ids(src);
    assert_eq!(ids, vec!["AUTH-1".to_string(), "AUTH-2".to_string()]);
    let analysis = analyze_source("src/lib.rs", Language::Rust, src).unwrap();
    assert_eq!(analysis.tests.len(), 1);

    let long = format!("// {}\nfn g() {{ todo!() }}\n", "é".repeat(200));
    assert!(analyze_source("src/g.rs", Language::Rust, &long).is_ok());
}
