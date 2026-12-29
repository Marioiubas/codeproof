//! Remote test execution on a ComputeMesh worker pool (`codeproof remote`).
//!
//! CodeProof shells out to the `cmesh` CLI, as it does with git and docker.
//! The flow:
//!
//! 1. Bundle the files of `HEAD`, checked-out submodules included, together with a wrapper (`cp-task.sh`) and
//!    the test command (`cp-command.sh`), then compute an input digest over
//!    the bundle.
//! 2. `cmesh submit` with a request id derived from that digest, the command
//!    and the job spec. ComputeMesh does not compare the spec of a repeated
//!    request id, so the key has to bind the content.
//! 3. `cmesh wait` under an outer deadline. On expiry the job is cancelled.
//! 4. `cmesh fetch` the wrapper's `out/result.json` and decide the verdict
//!    from it.
//!
//! The wrapper always exits 0 after running the tests and records the test
//! command's real exit code in `result.json`, because ComputeMesh collects
//! outputs only from successful tasks. A failed task therefore means an
//! infrastructure failure (inconclusive), never a test failure.
//!
//! Trust: the coordinator is pinned by fingerprint and transfers are checked
//! by SHA-256, but ComputeMesh has no worker attestation and no result
//! signing. A remote result is trusted exactly as far as the worker pool is.
//! Every check says so.
//!
//! Only these outcomes are `pass` or `fail`: the job completed with one
//! successful task and no cancellation, `result.json` was fetched, it is
//! schema-valid, and it names this job, task 0 and this bundle's input
//! digest. Everything else is `inconclusive`.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use wait_timeout::ChildExt;

pub const RESULT_SCHEMA: &str = "codeproof-remote-result/1";
pub const TRUST_STATEMENT: &str = "result integrity: TLS-pinned coordinator, SHA-256 verified transfer; worker attestation: none (ComputeMesh provides none); trusted only as far as every holder of a worker token for this pool";

/// The wrapper run on the worker. It computes the input digest of its own
/// staged bundle before running anything, so CodeProof can tell whether the
/// worker ran the bundle that was sent.
pub const WRAPPER: &str = r#"#!/bin/sh
# Written by CodeProof. Runs cp-command.sh and records the result in
# ../out/result.json. Exits 0 whenever the tests ran, whatever their outcome:
# ComputeMesh publishes outputs only from successful tasks.
set -u
cd "$(dirname "$0")" || exit 70
out=../out
mkdir -p "$out" || exit 71
if command -v sha256sum >/dev/null 2>&1; then h='sha256sum'; else h='shasum -a 256'; fi
digest=$(find . -type f -print0 | LC_ALL=C sort -z | xargs -0 $h | sed 's#  \./#  #' | $h | cut -c1-64)
num() { case "${1:-}" in ''|*[!0-9]*) echo null ;; *) echo "$1" ;; esac; }
start=$(date +%s)
sh ./cp-command.sh >"$out/stdout.log" 2>"$out/stderr.log" </dev/null
code=$?
end=$(date +%s)
printf '{"schema":"%s","input_manifest_sha256":"%s","exit_code":%s,"job":%s,"task":%s,"attempt":%s,"duration_s":%s}\n' \
  "codeproof-remote-result/1" "$digest" "$code" "$(num "${CMESH_JOB:-}")" "$(num "${CMESH_TASK_INDEX:-}")" \
  "$(num "${CMESH_ATTEMPT:-}")" "$((end - start))" >"$out/result.json" || exit 72
exit 0
"#;

#[derive(Debug, Clone)]
pub struct RemoteOptions {
    /// The project root (a git repository with a commit).
    pub root: PathBuf,
    pub project: String,
    pub command: String,
    /// Worker tag the job requires (`--require`).
    pub require: String,
    /// Per-task timeout passed to ComputeMesh, in seconds.
    pub task_timeout_secs: u64,
    /// Outer wall-clock deadline for the wait, in seconds.
    pub deadline_secs: u64,
    /// The `cmesh` executable.
    pub cmesh: PathBuf,
}

/// The coordinator settings, read from the environment, never from argv.
#[derive(Debug, Clone)]
pub struct Coordinator {
    pub address: String,
    /// Canonical `sha256:<64 lowercase hex>`.
    pub fingerprint: String,
}

/// Normalises a coordinator fingerprint as ComputeMesh does: trim, ignore
/// case, optional `sha256:` prefix, colons allowed, exactly 64 hex digits.
pub fn normalize_fingerprint(raw: &str) -> Result<String> {
    let t = raw.trim().to_ascii_lowercase();
    let body = match t.split_once(':') {
        Some((p, rest)) if p.len() > 2 && p.chars().all(|c| c.is_ascii_alphanumeric()) => {
            if p != "sha256" {
                bail!("coordinator fingerprint must be SHA-256, not {p}");
            }
            rest.to_string()
        }
        _ => t,
    };
    let hex: String = body.chars().filter(|c| *c != ':').collect();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("coordinator fingerprint must be 64 hex digits after normalisation");
    }
    Ok(format!("sha256:{hex}"))
}

impl Coordinator {
    pub fn from_env() -> Result<Self> {
        let address = std::env::var("CMESH_COORDINATOR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .context("CMESH_COORDINATOR is not set")?;
        let fp = std::env::var("CMESH_FINGERPRINT")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let Some(fp) = fp else {
            bail!(
                "CMESH_FINGERPRINT is not set: remote runs need a pinned coordinator (configure it out of band, never trust on first use)"
            );
        };
        if std::env::var("CMESH_ADMIN_TOKEN").map_or(true, |s| s.trim().is_empty()) {
            bail!("CMESH_ADMIN_TOKEN is not set (pass tokens through the environment, never argv)");
        }
        Ok(Self {
            address,
            fingerprint: normalize_fingerprint(&fp)?,
        })
    }
}

/// The input digest: SHA-256 over `sha256sum`-format lines (`<hex>  <path>`)
/// for every regular file under `dir`, sorted bytewise by path. The wrapper
/// computes the same value on the worker.
pub fn bundle_digest(dir: &Path) -> Result<String> {
    let mut files = Vec::new();
    collect(dir, dir, &mut files)?;
    files.sort();
    let mut lines = Vec::new();
    for rel in files {
        let bytes = std::fs::read(dir.join(&rel))?;
        lines.extend_from_slice(format!("{}  ", sha256_hex(&bytes)).as_bytes());
        lines.extend_from_slice(rel.as_bytes());
        lines.push(b'\n');
    }
    Ok(sha256_hex(&lines))
}

fn collect(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let ft = e.file_type()?;
        let p = e.path();
        if ft.is_dir() {
            collect(base, &p, out)?;
        } else if ft.is_file() {
            let rel = p.strip_prefix(base)?;
            let s = rel
                .to_str()
                .with_context(|| format!("{} is not UTF-8", rel.display()))?;
            let s = if cfg!(windows) {
                s.replace('\\', "/")
            } else {
                s.to_string()
            };
            // `sha256sum` on the worker writes such a name in another way,
            // so the two digests could not agree.
            if s.contains(['\\', '\n', '\r']) {
                bail!(
                    "{s:?} has a backslash or a line break in its name, which a remote run cannot confirm; rename it"
                );
            }
            out.push(s);
        }
    }
    Ok(())
}

fn git_text(mut git: Command, args: &[&str], what: &str) -> Result<String> {
    let out = git
        .args(args)
        .output()
        .with_context(|| format!("running git to {what}"))?;
    if !out.status.success() {
        bail!(
            "git could not {what}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .trim_end_matches(['\n', '\r'])
        .to_string())
}

/// Checks every file of `tree`, of the repository `root` is in, out into
/// `dst`, with the submodules it names. `git` starts git in a directory.
///
/// Not `git archive`: that leaves out the paths the repository marks
/// `export-ignore` and rewrites those marked `export-subst`, so a change
/// could keep a failing test from the worker (1.0.0-rc.3 audit).
fn export_tree(
    git: fn(&Path) -> Command,
    root: &Path,
    tree: &str,
    staging: &Path,
    dst: &Path,
    depth: usize,
) -> Result<()> {
    if depth > 16 {
        bail!("submodules are nested too deeply");
    }
    let index = staging.join(format!("index-{depth}"));
    let _ = std::fs::remove_file(&index);
    let top = PathBuf::from(git_text(
        git(root),
        &["rev-parse", "--show-toplevel"],
        "find the work tree",
    )?);
    // At the top: from a subdirectory git would only handle that part of
    // the index, whose paths are relative to `root`.
    let with_index = || {
        let mut c = git(&top);
        c.env("GIT_INDEX_FILE", &index);
        c
    };
    git_text(with_index(), &["read-tree", tree], "read the commit")?;
    // The trailing separator makes it a directory, not a name prefix.
    let prefix = format!(
        "--prefix={}/",
        dst.to_str().context("the staging directory is not UTF-8")?
    );
    git_text(
        with_index(),
        &["checkout-index", "--all", "--force", &prefix],
        "export the commit's files",
    )?;
    let listed = with_index()
        .args(["ls-files", "-s", "-z"])
        .output()
        .context("running git ls-files")?;
    if !listed.status.success() {
        bail!("git could not list the commit's files");
    }
    let mut missing = Vec::new();
    for entry in String::from_utf8_lossy(&listed.stdout).split('\0') {
        let Some((meta, rel)) = entry.split_once('\t') else {
            continue;
        };
        let out = dst.join(rel);
        let mut fields = meta.split(' ');
        if fields.next() != Some("160000") {
            if std::fs::symlink_metadata(&out).is_err() {
                missing.push(rel.to_string());
            }
            continue;
        }
        let commit = fields.next().unwrap_or_default();
        let sub = root.join(rel);
        if std::fs::symlink_metadata(sub.join(".git")).is_err() {
            bail!(
                "the submodule {rel} is not checked out, so the worker would run without it; run `git submodule update --init --recursive`"
            );
        }
        std::fs::create_dir_all(&out)?;
        export_tree(
            crate::git::hardened_git_in_submodule,
            &sub,
            commit,
            staging,
            &out,
            depth + 1,
        )
        .with_context(|| format!("in the submodule {rel}"))?;
    }
    let _ = std::fs::remove_file(&index);
    if let Some(first) = missing.first() {
        bail!(
            "{} file(s) of the commit could not be exported (first: {first})",
            missing.len()
        );
    }
    Ok(())
}

/// What the bundle was made from.
struct Bundle {
    commit: String,
    /// The tree of the project's directory in `commit`.
    tree: String,
    /// Whether the working tree had uncommitted changes.
    dirty: bool,
}

/// Builds `<staging>/bundle` from the files of `HEAD`, the wrapper and the
/// command.
fn build_bundle(root: &Path, staging: &Path, command: &str) -> Result<Bundle> {
    let bundle = staging.join("bundle");
    std::fs::create_dir_all(&bundle)?;
    let commit = git_text(
        crate::git::hardened_git(root),
        &["rev-parse", "--verify", "HEAD^{commit}"],
        "find the commit to test",
    )?;
    // `HEAD:./` is the tree of the directory the project is in.
    let tree = git_text(
        crate::git::hardened_git(root),
        &["rev-parse", "--verify", &format!("{commit}:./")],
        "find the commit to test",
    )?;
    export_tree(crate::git::hardened_git, root, &tree, staging, &bundle, 0)?;
    // Created new, never through what the commit holds: a committed link
    // `cp-command.sh -> ~/.profile` to a file that does not exist yet would
    // otherwise have the repository write its command there.
    for (name, text) in [
        ("cp-task.sh", WRAPPER.to_string()),
        ("cp-command.sh", format!("{command}\n")),
    ] {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(bundle.join(name))
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => anyhow::anyhow!(
                    "the repository already contains {name}; refusing to overwrite it"
                ),
                _ => anyhow::Error::new(e).context(format!("Failed to write {name}")),
            })?;
        std::io::Write::write_all(&mut file, text.as_bytes())?;
    }
    let dirty = crate::git::is_dirty(root).unwrap_or(true);
    Ok(Bundle {
        commit,
        tree,
        dirty,
    })
}

pub fn request_id(input_digest: &str, command: &str, spec: &str) -> String {
    let h = sha256_hex(format!("{input_digest}\0{command}\0{spec}").as_bytes());
    format!("codeproof-{}", &h[..32])
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

fn run(cmd: &mut Command, staging: &Path, tag: &str, limit: Duration) -> Result<Run> {
    let out_path = staging.join(format!("{tag}.stdout"));
    let err_path = staging.join(format!("{tag}.stderr"));
    let mut child = cmd
        .current_dir(staging)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out_path)?)
        .stderr(std::fs::File::create(&err_path)?)
        .spawn()
        .context("could not start cmesh (use --cmesh to give its path)")?;
    let (code, timed_out) = match child.wait_timeout(limit)? {
        Some(s) => (s.code(), false),
        None => {
            let _ = child.kill();
            let _ = child.wait();
            (None, true)
        }
    };
    Ok(Run {
        code,
        stdout: std::fs::read_to_string(&out_path).unwrap_or_default(),
        stderr: std::fs::read_to_string(&err_path).unwrap_or_default(),
        timed_out,
    })
}

fn tail(s: &str, lines: usize) -> String {
    let v: Vec<&str> = s.lines().collect();
    v[v.len().saturating_sub(lines)..].join(" | ")
}

/// `submitted job <id>` (relied on by ComputeMesh's own examples, not promised).
pub fn parse_job_id(text: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        l.trim()
            .strip_prefix("submitted job ")?
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    })
}

/// The number of cancelled tasks in a `cmesh wait` summary, if it says.
pub fn parse_cancelled(text: &str) -> usize {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == ',' || c == '\r')
        .filter(|w| !w.is_empty())
        .collect();
    words
        .windows(2)
        .filter(|w| w[1].starts_with("cancelled"))
        .filter_map(|w| w[0].parse::<usize>().ok())
        .max()
        .unwrap_or(0)
}

/// The program that `name` is where CodeProof was started. It is run in the
/// staging directory, from where a relative path, given or an entry of `PATH`,
/// leads to nothing (1.0.0-rc.9 audit).
fn from_here(name: &Path) -> PathBuf {
    let absolute = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    if name.components().count() > 1 || name.starts_with(".") {
        return absolute(name);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| absolute(&Path::new(".").join(dir).join(name)))
        .find(|p| is_program(p))
        .unwrap_or_else(|| name.to_path_buf())
}

fn is_program(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let runs = true;
    meta.is_file() && runs
}

/// What a pass of `remote.tests` does not show.
const ONLY_THE_COMMAND: &str = "`remote.tests` shows how the test command ended as a whole, and no single test: whether the tests of a requirement ran and passed is in the report of `codeproof verify`.";

/// Runs the project's tests on a ComputeMesh worker and returns one
/// `observed` check, `remote.tests`.
pub fn run_remote(coord: &Coordinator, opts: &RemoteOptions) -> Result<AcceptanceReport> {
    let cmesh = from_here(&opts.cmesh);
    let staging = tempfile::Builder::new()
        .prefix("codeproof-remote-")
        .tempdir()
        .context("creating a staging directory")?;
    let _staging = crate::interrupt::register(crate::interrupt::Cleanup::Tree(
        staging.path().to_path_buf(),
    ));
    let staging = staging.path();
    let Bundle {
        commit,
        tree,
        dirty,
    } = build_bundle(&opts.root, staging, &opts.command)?;
    let input = bundle_digest(&staging.join("bundle"))?;
    let spec = format!(
        "require={};timeout={};attempts=1;tasks=0:0",
        opts.require, opts.task_timeout_secs
    );
    // The input digest covers regular files; the tree id also binds links
    // and file modes.
    let rid = request_id(&input, &opts.command, &format!("{spec};tree={tree}"));

    let base = Check::new(
        "remote.tests",
        format!(
            "Test command run on a ComputeMesh worker tagged `{}`",
            opts.require
        ),
        EvidenceKind::Observed,
    )
    .attr("execution_mode", "remote")
    .attr("coordinator", coord.address.clone())
    .attr("coordinator_fingerprint", coord.fingerprint.clone())
    .attr("request_id", rid.clone())
    .attr("input_manifest_sha256", input.clone())
    .attr("trust", TRUST_STATEMENT);
    let base = if dirty {
        base.reason("the working tree had uncommitted changes; the remote run tested HEAD only")
    } else {
        base
    };
    let report = |c: Check| -> AcceptanceReport {
        let mut r = AcceptanceReport::new(
            Subject {
                kind: SubjectKind::Software,
                name: opts.project.clone(),
                // The gate compares it with the commit it judges.
                version: Some(commit.clone()),
                digest: Some(format!("sha256:{input}")),
            },
            vec![c],
        );
        r.refresh_verdict();
        r
    };
    let inconclusive =
        |c: Check, why: String| report(c.verdict(CheckVerdict::Inconclusive).reason(why));

    // Submit (the CLI retries once itself with the same request id).
    let submit = run(
        Command::new(&cmesh)
            .args([
                "submit",
                "-n",
                "codeproof-tests",
                "--request-id",
                &rid,
                "--require",
            ])
            .arg(&opts.require)
            .args([
                "--input",
                "./bundle:bundle",
                "--collect",
                "out/**",
                "--attempts",
                "1",
            ])
            .args([
                "--timeout",
                &opts.task_timeout_secs.to_string(),
                "-r",
                "0:0",
                "--",
            ])
            .arg("sh ./bundle/cp-task.sh {i}"),
        staging,
        "submit",
        Duration::from_secs(300),
    )?;
    let job = match (
        submit.code,
        parse_job_id(&format!("{}\n{}", submit.stdout, submit.stderr)),
    ) {
        (Some(0), Some(id)) => id,
        _ => {
            return Ok(inconclusive(
                base,
                format!(
                    "cmesh submit did not report a job (exit {:?}{}): {}",
                    submit.code,
                    if submit.timed_out { ", timed out" } else { "" },
                    tail(&submit.stderr, 3)
                ),
            ));
        }
    };
    let job_cancel = crate::interrupt::register(crate::interrupt::Cleanup::Command(
        cmesh.clone(),
        vec!["cancel".to_string(), job.to_string()],
    ));
    let base = base
        .attr("job_id", job.to_string())
        .measure("job_id", job as f64);

    // Wait under the outer deadline; `cmesh wait` does not reconnect, so
    // an exit 1 is retried while time remains.
    let deadline = Instant::now() + Duration::from_secs(opts.deadline_secs);
    let wait = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break None;
        }
        let w = run(
            Command::new(&cmesh).args(["wait", &job.to_string()]),
            staging,
            "wait",
            left,
        )?;
        if w.timed_out {
            break None;
        }
        if w.code == Some(1) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_secs(1).min(left));
            continue;
        }
        break Some(w);
    };
    drop(job_cancel);
    let Some(wait) = wait else {
        let _ = run(
            Command::new(&cmesh).args(["cancel", &job.to_string()]),
            staging,
            "cancel",
            Duration::from_secs(60),
        );
        return Ok(inconclusive(
            base,
            format!(
                "job {job} did not finish within {} s; it was cancelled (no workers with tag `{}`, or the run is too slow)",
                opts.deadline_secs, opts.require
            ),
        ));
    };
    let summary = format!("{}\n{}", wait.stdout, wait.stderr);
    if wait.code != Some(0) {
        return Ok(inconclusive(
            base,
            format!(
                "cmesh wait exited {:?}: the task failed in the infrastructure (the wrapper exits 0 whenever the tests ran): {}",
                wait.code,
                tail(&summary, 3)
            ),
        ));
    }
    if parse_cancelled(&summary) > 0 {
        return Ok(inconclusive(base, format!("job {job} was cancelled")));
    }

    // Fetch and read the wrapper's result.
    let fetched = staging.join("fetched");
    let fetch = run(
        Command::new(&cmesh)
            .args(["fetch", &job.to_string(), "--out"])
            .arg(&fetched)
            .arg("--force"),
        staging,
        "fetch",
        Duration::from_secs(600),
    )?;
    if fetch.code != Some(0) {
        return Ok(inconclusive(
            base,
            format!(
                "cmesh fetch exited {:?}: {}",
                fetch.code,
                tail(&fetch.stderr, 3)
            ),
        ));
    }
    let out_dir = fetched.join("0").join("out");
    let Ok(raw) = std::fs::read(out_dir.join("result.json")) else {
        return Ok(inconclusive(
            base,
            "the job published no out/result.json".into(),
        ));
    };
    let mut base = base.attr("result_sha256", sha256_hex(&raw));
    for log in ["stdout.log", "stderr.log"] {
        if let Ok(b) = std::fs::read(out_dir.join(log)) {
            base.evidence
                .push(format!("{log} sha256:{}", sha256_hex(&b)));
        }
    }
    let Ok(res) = serde_json::from_slice::<Value>(&raw) else {
        return Ok(inconclusive(base, "out/result.json is not JSON".into()));
    };
    let field = |k: &str| res.get(k).and_then(Value::as_u64);
    let mut problems = Vec::new();
    if res.get("schema").and_then(Value::as_str) != Some(RESULT_SCHEMA) {
        problems.push(format!("result schema is not {RESULT_SCHEMA}"));
    }
    if res.get("input_manifest_sha256").and_then(Value::as_str) != Some(input.as_str()) {
        problems.push("the worker ran a different bundle (input digest mismatch)".to_string());
    }
    if field("job") != Some(job) {
        problems.push(format!("result names job {:?}, not {job}", field("job")));
    }
    if field("task") != Some(0) {
        problems.push("result does not name task 0".to_string());
    }
    let exit = res.get("exit_code").and_then(Value::as_i64);
    if exit.is_none() {
        problems.push("result has no exit code".to_string());
    }
    if !problems.is_empty() {
        let mut c = base;
        for p in problems {
            c = c.reason(p);
        }
        return Ok(report(c.verdict(CheckVerdict::Inconclusive)));
    }
    let exit = exit.unwrap_or(-1);
    let mut c = base.measure("exit_code", exit as f64).measure("task", 0.0);
    if let Some(a) = field("attempt") {
        c = c.measure("attempt", a as f64);
    }
    if let Some(d) = field("duration_s") {
        c = c.measure("duration_s", d as f64);
    }
    let log = |name: &str| {
        std::fs::read(out_dir.join(name))
            .map(|b| crate::plain::plain(&String::from_utf8_lossy(&b)).into_owned())
            .unwrap_or_default()
    };
    // As for a run here: by the command too, and what it reads in the bundle.
    let bundle = staging.join("bundle");
    let (out, err) = match exit {
        0 => (log("stdout.log"), log("stderr.log")),
        _ => Default::default(),
    };
    let none_ran = || crate::zero_tests::no_test_ran_by(&opts.command, Some(&bundle), &out, &err);
    let outcome = crate::run_outcome::judge_text(&opts.command, Some(&bundle), &out, &err);
    c = if exit == 0 && none_ran() {
        c.verdict(CheckVerdict::Inconclusive)
            .reason("the test command exited 0 on the worker but ran no tests")
    } else if exit == 0
        && let Some(gate) = outcome.gate()
    {
        c.verdict(CheckVerdict::Inconclusive).reason(gate)
    } else if exit == 0 {
        let mut c = c
            .verdict(CheckVerdict::Pass)
            .reason("the test command exited 0 on the worker");
        // The gate makes a warning of each.
        for limit in std::iter::once(ONLY_THE_COMMAND.to_string()).chain(outcome.notes()) {
            c = c.reason(format!("{}{limit}", crate::limitations::MARK));
        }
        c
    } else {
        let mut c = c
            .verdict(CheckVerdict::Fail)
            .reason(format!("the test command exited {exit} on the worker"));
        if let Ok(e) = std::fs::read_to_string(out_dir.join("stderr.log")) {
            let t = tail(&e, 5);
            if !t.is_empty() {
                c = c.reason(format!("stderr: {t}"));
            }
        }
        c
    };
    let mut r = report(c);
    r.sources.push(SourceRef {
        kind: "computemesh-result".into(),
        path: format!("job:{job}/0/out/result.json"),
        digest: format!("sha256:{}", sha256_hex(&raw)),
    });
    Ok(r)
}
