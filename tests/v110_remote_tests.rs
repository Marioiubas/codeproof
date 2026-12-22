//! v0.11 remote execution on ComputeMesh, against a fake `cmesh` that runs
//! the submitted task locally the way a worker would.
//!
//! The fake `cmesh` is a `#!/bin/sh` script run as an executable, which
//! Windows cannot do, so the end-to-end tests are Unix-only and their
//! helpers unused on Windows; the parsing tests run everywhere.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use codeproof::accept::remote::{
    bundle_digest, normalize_fingerprint, parse_cancelled, parse_job_id, request_id,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

const FAKE_CMESH: &str = r#"#!/bin/sh
# Fake cmesh: one worker, job 7, task 0. FAKE_STATE holds the workspace.
set -u
st="$FAKE_STATE"; mode="${FAKE_MODE:-ok}"
echo "$*" >>"$st/calls"
sub="$1"; shift
case "$sub" in
submit)
  input=""; cmd=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --input) input="$2"; shift 2 ;;
      --) shift; cmd="$*"; break ;;
      -n|--request-id|--require|--collect|--attempts|--timeout|-r) shift 2 ;;
      *) shift ;;
    esac
  done
  src="${input%%:*}"; dst="${input#*:}"
  rm -rf "$st/ws"; mkdir -p "$st/ws"; cp -R "$src" "$st/ws/$dst"
  [ "$mode" = tamper ] && echo extra >"$st/ws/$dst/injected.txt"
  job=7; [ "$mode" = wrongjob ] && job=8
  cmd=$(echo "$cmd" | sed 's/{i}/0/g')
  (cd "$st/ws" && CMESH_JOB=$job CMESH_TASK_INDEX=0 CMESH_ATTEMPT=1 sh -c "$cmd")
  echo $? >"$st/task_exit"
  [ "$mode" = nosubmit ] && { echo "error: invalid token" >&2; exit 1; }
  echo "inputs sha256:abc: uploaded" >&2
  echo "submitted job 7 (1 tasks)"
  ;;
wait)
  [ "$mode" = hang ] && sleep 30
  if [ "$mode" = cancel ]; then
    echo 'job 7 "codeproof-tests": 0 succeeded, 0 failed, 1 cancelled, 0 running, 0 pending of 1 (finished in 1s)'; exit 0
  fi
  if [ "$(cat "$st/task_exit")" != 0 ]; then
    echo 'job 7 "codeproof-tests": 0 succeeded, 1 failed, 0 running, 0 pending of 1 (finished in 1s)'; exit 2
  fi
  echo 'job 7 "codeproof-tests": 1 succeeded, 0 failed, 0 running, 0 pending of 1 (finished in 1s)'
  ;;
cancel) touch "$st/cancelled" ;;
fetch)
  out=""
  while [ $# -gt 0 ]; do case "$1" in --out) out="$2"; shift 2 ;; *) shift ;; esac; done
  [ -d "$st/ws/out" ] || exit 2
  mkdir -p "$out/0"; cp -R "$st/ws/out" "$out/0/out"
  ;;
esac
"#;

struct Fixture {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    state: PathBuf,
    cmesh: PathBuf,
}

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(repo)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let state = dir.path().join("state");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(repo.join("lib.txt"), "hello\n").unwrap();
    std::fs::write(
        repo.join("codeproof.toml"),
        "[project]\nname = \"demo\"\ntest_command = \"grep -q hello lib.txt\"\n",
    )
    .unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let cmesh = dir.path().join("cmesh");
    std::fs::write(&cmesh, FAKE_CMESH).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&cmesh, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    Fixture {
        _dir: dir,
        repo,
        state,
        cmesh,
    }
}

const FP: &str = "AB:12:cd:34:ef:56:78:90:ab:12:cd:34:ef:56:78:90:ab:12:cd:34:ef:56:78:90:ab:12:cd:34:ef:56:78:90";

fn remote(f: &Fixture, mode: &str, extra: &[&str]) -> (i32, Value, String) {
    let out = f.state.join("report.json");
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never", "remote"])
        .arg(&f.repo)
        .arg("--cmesh")
        .arg(&f.cmesh)
        .arg("-o")
        .arg(&out)
        .args(extra)
        .env("CMESH_COORDINATOR", "mesh.example.invalid:7070")
        .env("CMESH_FINGERPRINT", FP)
        .env("CMESH_ADMIN_TOKEN", "a_00000000000000000000000000000000")
        .env("FAKE_STATE", &f.state)
        .env("FAKE_MODE", mode)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
    let report = std::fs::read(&out)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    (o.status.code().unwrap_or(-1), report, stderr)
}

fn check(r: &Value) -> &Value {
    &r["checks"][0]
}

// @req(CP-38)
#[test]
#[cfg(unix)]
fn passing_tests_on_the_worker_pass_with_trust_disclosed() {
    let f = fixture();
    let (code, r, err) = remote(&f, "ok", &[]);
    assert_eq!(code, 0, "{err}");
    let c = check(&r);
    assert_eq!(c["id"], "remote.tests");
    assert_eq!(c["kind"], "observed");
    assert_eq!(c["verdict"], "pass");
    assert_eq!(c["attributes"]["execution_mode"], "remote");
    assert_eq!(c["attributes"]["job_id"], "7");
    assert!(
        c["attributes"]["trust"]
            .as_str()
            .unwrap()
            .contains("worker attestation: none")
    );
    assert_eq!(
        c["attributes"]["coordinator_fingerprint"],
        "sha256:ab12cd34ef567890ab12cd34ef567890ab12cd34ef567890ab12cd34ef567890"
    );
    assert!(
        c["attributes"]["request_id"]
            .as_str()
            .unwrap()
            .starts_with("codeproof-")
    );
    // The wrapper's digest of its staged bundle matched CodeProof's own.
    assert_eq!(
        r["subject"]["digest"],
        format!(
            "sha256:{}",
            c["attributes"]["input_manifest_sha256"].as_str().unwrap()
        )
    );
    // The submission used the documented flags; the token never went in argv.
    let calls = std::fs::read_to_string(f.state.join("calls")).unwrap();
    assert!(calls.contains("--attempts 1") && calls.contains("--require codeproof"));
    assert!(!calls.contains("a_0000"));
}

// @req(CP-38)
#[test]
#[cfg(unix)]
fn failing_tests_fail_from_the_result_file() {
    let f = fixture();
    let (code, r, err) = remote(&f, "ok", &["--command", "echo boom >&2; exit 3"]);
    assert_eq!(code, 1, "{err}");
    let c = check(&r);
    assert_eq!(c["verdict"], "fail");
    assert_eq!(c["measurements"]["exit_code"], 3.0);
    assert!(c["reasons"].to_string().contains("boom"));
}

// @req(CP-38)
#[test]
#[cfg(unix)]
fn infrastructure_outcomes_are_inconclusive_never_pass() {
    for (mode, needle) in [
        ("tamper", "different bundle"),
        ("wrongjob", "not 7"),
        ("cancel", "cancelled"),
        ("nosubmit", "did not report a job"),
    ] {
        let f = fixture();
        let (code, r, err) = remote(&f, mode, &[]);
        assert_eq!(code, 3, "{mode}: {err}");
        let c = check(&r);
        assert_eq!(c["verdict"], "inconclusive", "{mode}");
        assert!(
            c["reasons"].to_string().contains(needle),
            "{mode}: {}",
            c["reasons"]
        );
    }
    // A repository that ships its own cp-task.sh is refused, not overwritten.
    let f = fixture();
    std::fs::write(f.repo.join("cp-task.sh"), "exit 9\n").unwrap();
    git(&f.repo, &["add", "."]);
    git(&f.repo, &["commit", "-q", "-m", "collide"]);
    let (code, _, err) = remote(&f, "ok", &[]);
    assert_eq!(
        code, 2,
        "a repository that ships cp-task.sh is refused: {err}"
    );
}

// @req(CP-38)
#[test]
#[cfg(unix)]
fn deadline_expiry_cancels_the_job() {
    let f = fixture();
    let (code, r, _) = remote(&f, "hang", &["--deadline", "1"]);
    assert_eq!(code, 3);
    assert_eq!(check(&r)["verdict"], "inconclusive");
    assert!(
        f.state.join("cancelled").exists(),
        "the job must be cancelled on expiry"
    );
}

// @req(CP-38)
#[test]
fn coordinator_must_be_pinned() {
    let f = tempfile::tempdir().unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["remote"])
        .arg(f.path())
        .env("CMESH_COORDINATOR", "mesh:7070")
        .env_remove("CMESH_FINGERPRINT")
        .env("CMESH_ADMIN_TOKEN", "a_x")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("CMESH_FINGERPRINT"));

    let fp = "sha256:".to_string() + &"AB".repeat(32);
    assert_eq!(
        normalize_fingerprint(&format!("  {fp} ")).unwrap(),
        "sha256:".to_string() + &"ab".repeat(32)
    );
    assert!(normalize_fingerprint(&"ab".repeat(31)).is_err());
    assert!(normalize_fingerprint(&format!("sha1:{}", "ab".repeat(32))).is_err());
}

// @req(CP-38)
#[test]
fn cli_text_parsing_and_request_ids() {
    assert_eq!(
        parse_job_id("inputs sha256:x: uploaded\nsubmitted job 42 (1 tasks)\n"),
        Some(42)
    );
    assert_eq!(parse_job_id("error: invalid token"), None);
    assert_eq!(
        parse_cancelled("job 1 \"x\": 0 succeeded, 0 failed, 2 cancelled, 0 running"),
        2
    );
    assert_eq!(
        parse_cancelled("job 1 \"x\": 1 succeeded, 0 failed, 0 running, 0 pending of 1"),
        0
    );
    // The request id binds the content: any change gives a new job.
    let a = request_id("d1", "cargo test", "spec");
    assert_eq!(a, request_id("d1", "cargo test", "spec"));
    assert_ne!(a, request_id("d2", "cargo test", "spec"));
    assert_ne!(a, request_id("d1", "cargo test --all", "spec"));
    assert!(a.len() <= 128);
}

// @req(CP-38)
#[test]
#[cfg(unix)]
fn bundle_digest_matches_sha256sum_format() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("b/sub")).unwrap();
    std::fs::write(d.path().join("b/z.txt"), "z").unwrap();
    std::fs::write(d.path().join("b/sub/a.txt"), "a").unwrap();
    let ours = bundle_digest(&d.path().join("b")).unwrap();
    let sh = Command::new("sh")
        .arg("-c")
        .arg("cd b && if command -v sha256sum >/dev/null; then h=sha256sum; else h='shasum -a 256'; fi; find . -type f -print0 | LC_ALL=C sort -z | xargs -0 $h | sed 's#  \\./#  #' | $h | cut -c1-64")
        .current_dir(d.path())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&sh.stdout).trim(), ours);
}

/// Runs the tests of a repository whose failing test the attributes try to
/// keep out of the export.
// @req(CP-72)
#[test]
#[cfg(unix)]
fn attributes_cannot_keep_a_file_from_the_worker() {
    let f = fixture();
    let command = &["--command", "for t in t/*.sh; do sh $t || exit 1; done"];
    std::fs::create_dir(f.repo.join("t")).unwrap();
    std::fs::write(f.repo.join("t/a.sh"), "exit 0\n").unwrap();
    git(&f.repo, &["add", "."]);
    git(&f.repo, &["commit", "-qm", "a"]);
    assert_eq!(remote(&f, "ok", command).0, 0);
    std::fs::write(f.repo.join("t/b.sh"), "exit 1\n").unwrap();
    std::fs::write(f.repo.join(".gitattributes"), "t/b.sh export-ignore\n").unwrap();
    git(&f.repo, &["add", "."]);
    git(&f.repo, &["commit", "-qm", "b"]);
    let (code, r, err) = remote(&f, "ok", command);
    assert_eq!(code, 1, "{r} {err}");

    // `export-subst` would rewrite this file on the way.
    std::fs::write(f.repo.join("t/b.sh"), "grep -q Format v.txt\n").unwrap();
    std::fs::write(f.repo.join("v.txt"), "$Format:%H$\n").unwrap();
    std::fs::write(f.repo.join(".gitattributes"), "v.txt export-subst\n").unwrap();
    git(&f.repo, &["add", "."]);
    git(&f.repo, &["commit", "-qm", "c"]);
    let (code, r, err) = remote(&f, "ok", command);
    assert_eq!(code, 0, "{r} {err}");
}

// @req(CP-72)
#[test]
#[cfg(unix)]
fn a_project_in_a_subdirectory_is_sent_from_there() {
    let mut f = fixture();
    let sub = f.repo.join("app");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("only-here.txt"), "x").unwrap();
    git(&f.repo, &["add", "."]);
    git(&f.repo, &["commit", "-qm", "app"]);
    f.repo = sub;
    let command = &["--command", "test -f only-here.txt && test ! -e lib.txt"];
    let (code, r, err) = remote(&f, "ok", command);
    assert_eq!(code, 0, "{r} {err}");
}

// @req(CP-72)
#[test]
#[cfg(unix)]
fn submodules_are_sent_and_a_missing_one_is_an_error() {
    let f = fixture();
    let lib = f._dir.path().join("lib");
    std::fs::create_dir(&lib).unwrap();
    std::fs::write(lib.join("dep.txt"), "one\n").unwrap();
    git(&lib, &["init", "-q"]);
    git(&lib, &["add", "."]);
    git(&lib, &["commit", "-qm", "one"]);
    let lib = lib.to_str().unwrap();
    let add = [
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        lib,
        "dep",
    ];
    git(&f.repo, &add);
    git(&f.repo, &["commit", "-qm", "dep"]);
    // What the commit names, not what the work tree has.
    std::fs::write(f.repo.join("dep/dep.txt"), "edited\n").unwrap();
    let command = &["--command", "grep -q one dep/dep.txt"];
    let (code, r, err) = remote(&f, "ok", command);
    assert_eq!(code, 0, "{r} {err}");

    std::fs::remove_dir_all(f.repo.join("dep")).unwrap();
    std::fs::create_dir(f.repo.join("dep")).unwrap();
    let (code, _, err) = remote(&f, "ok", command);
    assert_eq!(code, 2);
    assert!(err.contains("submodule dep is not checked out"), "{err}");
}

// @req(CP-72)
#[test]
#[cfg(unix)]
fn a_run_without_tests_on_the_worker_is_inconclusive() {
    let f = fixture();
    let (code, r, _) = remote(&f, "ok", &["--command", "echo 'collected 0 items'"]);
    assert_eq!(
        (code, &check(&r)["verdict"]),
        (3, &"inconclusive".into()),
        "{r}"
    );
}
