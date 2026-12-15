//! `--exec-mode brokered` against a real Sandbox broker. Runs only when
//! `CODEPROOF_BROKER` names a `broker` binary (with `BROKER_HOME` set up);
//! otherwise each test prints why it skipped. The unit tests in
//! `src/broker_exec/tests.rs` cover the contract handling without a broker.

use codeproof::broker_exec::BrokerConfig;
use codeproof::exec::ExecutionPolicy;
use codeproof::runner::run_command_with_policy;
use std::path::Path;
use std::time::Duration;

fn policy() -> Option<ExecutionPolicy> {
    if std::env::var_os("CODEPROOF_BROKER").is_none() {
        eprintln!("skipped: set CODEPROOF_BROKER to a broker binary to run");
        return None;
    }
    Some(ExecutionPolicy::brokered(BrokerConfig::from_env()))
}

/// A project tree that is itself a git checkout, as CodeProof sees it.
fn project() -> tempfile::TempDir {
    let d = tempfile::Builder::new()
        .prefix("cp-broker.")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::create_dir_all(d.path().join(".git/hooks")).unwrap();
    std::fs::write(d.path().join(".git/hooks/pre-commit"), "#!/bin/sh\n").unwrap();
    std::fs::write(d.path().join("data.txt"), "42\n").unwrap();
    d
}

fn run(p: &ExecutionPolicy, root: &Path, cmd: &str) -> codeproof::runner::CommandExecution {
    run_command_with_policy(cmd, root, p, Some(Duration::from_secs(60)), &[]).unwrap()
}

#[test]
fn commands_run_on_a_copy_without_git_and_report_their_exit() {
    let Some(p) = policy() else { return };
    let root = project();
    let ok = run(
        &p,
        root.path(),
        "grep -q 42 data.txt && test ! -e .git && echo seen",
    );
    assert!(ok.passed, "{ok:?}");
    assert!(ok.stdout.contains("seen"));
    let failed = run(&p, root.path(), "exit 3");
    assert_eq!((failed.passed, failed.exit_code), (false, 3));
}

#[test]
fn the_sandbox_keeps_the_project_and_home_out_of_reach() {
    let Some(p) = policy() else { return };
    let root = project();
    let home = std::env::var("HOME").unwrap();
    let marker = Path::new(&home).join(".codeproof-broker-probe");
    let cmd = format!(
        "echo changed > {0}/data.txt; touch {1}; exit 0",
        root.path().display(),
        marker.display()
    );
    let _ = run(&p, root.path(), &cmd);
    assert_eq!(
        std::fs::read_to_string(root.path().join("data.txt")).unwrap(),
        "42\n"
    );
    assert!(!marker.exists(), "the sandbox wrote to $HOME");
}

#[test]
fn coverage_with_host_paths_is_refused_not_run_outside() {
    let Some(p) = policy() else { return };
    let root = project();
    let cov = tempfile::tempdir().unwrap();
    let err = run_command_with_policy(
        "true",
        root.path(),
        &p,
        None,
        &[("NODE_V8_COVERAGE", cov.path())],
    )
    .unwrap_err();
    assert!(err.to_string().contains("unsupported"), "{err}");
}
