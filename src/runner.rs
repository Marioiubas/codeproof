use crate::exec::{
    ExecutionPolicy, IsolatedWorkspace, probe_container_runtime, redact_secrets, sanitized_env,
};
use crate::model::{ExecutionMode, TestRunSummary};
use crate::paths::PathExt as _;
use crate::plain::plain;
use anyhow::{Context, Result};
use std::borrow::Cow;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wait_timeout::ChildExt;

/// Output of executing a shell test command under an `ExecutionPolicy`.
#[derive(Debug, Clone)]
pub struct CommandExecution {
    pub exit_code: i32,
    pub passed: bool,
    pub timed_out: bool,
    pub zero_tests_detected: bool,
    pub output_truncated: bool,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    /// `ExecutionMode::Brokered`: the broker's evidence digest, if it gave
    /// one (validated). Not yet in the report: adding it to
    /// `TestRunSummary` is a breaking library-API change, so it waits for
    /// the next breaking release.
    pub broker_evidence: Option<String>,
    /// The two outputs as every reader gets them, where that is not as they
    /// were printed: see `crate::plain`.
    plain: [Option<String>; 2],
    /// A signal of a crash ended it, such as SIGSEGV or SIGABRT.
    pub(crate) by_signal: bool,
    /// What the output says of failures, whatever the exit code is.
    pub(crate) failures: crate::run_outcome::Failures,
}

impl CommandExecution {
    /// What the command printed, without what is only for a terminal: the
    /// standard output and the standard error.
    pub(crate) fn output(&self) -> [&str; 2] {
        let [out, err] = &self.plain;
        [
            out.as_ref().unwrap_or(&self.stdout),
            err.as_ref().unwrap_or(&self.stderr),
        ]
    }

    /// What the runner says of failures although the command exited 0.
    pub(crate) fn says_failed(&self, command: &str) -> Option<String> {
        crate::run_outcome::judge(command, &self.failures, None).failed
    }

    pub fn into_summary(self, command: &str) -> TestRunSummary {
        self.into_summary_in(command, None, false)
    }

    /// [`CommandExecution::into_summary`] of a command that ran in `root`, or on
    /// a copy of it.
    pub fn into_summary_in(
        self,
        command: &str,
        root: Option<&Path>,
        on_copy: bool,
    ) -> TestRunSummary {
        let [stdout, stderr] = self.output();
        TestRunSummary {
            command: command.to_string(),
            passed: self.passed,
            exit_code: self.exit_code,
            duration_ms: self.duration_ms,
            timed_out: self.timed_out,
            zero_tests_detected: self.zero_tests_detected,
            output_truncated: self.output_truncated,
            stdout_tail: tail_lines(&redact_secrets(&self.stdout), 40),
            stderr_tail: tail_lines(&redact_secrets(&self.stderr), 40),
            observed_tests: crate::observed::parse_plain(
                root,
                Some(if on_copy { "" } else { command }),
                &whole_part(stdout, self.output_truncated),
                &whole_part(stderr, self.output_truncated),
                !self.output_truncated,
            ),
            refused_results: Vec::new(),
            skips: crate::observed_match::read_skips(stdout, stderr),
            failures: self.failures,
        }
    }
}

/// Runs `command` in `working_dir` via [`shell_command`] (`sh -c` on Unix) under `policy`, using hardened container
/// isolation (for `ExecutionMode::Isolated`) or sanitized host env with process-group kill
/// and bounded pipe buffers (for `ExecutionMode::TrustedLocal`).
///
/// In `ExecutionMode::Isolated` the container works on a private copy of
/// `working_dir` (see [`IsolatedWorkspace`]), which is removed when this
/// returns: use [`run_command_keeping_workspace`] to read what the command
/// wrote (coverage, results files).
pub fn run_command_with_policy(
    command: &str,
    working_dir: &Path,
    policy: &ExecutionPolicy,
    timeout_override: Option<Duration>,
    extra_env: &[(&str, &Path)],
) -> Result<CommandExecution> {
    run_command_keeping_workspace(command, working_dir, policy, timeout_override, extra_env)
        .map(|(exec, _workspace)| exec)
}

/// [`run_command_with_policy`], also returning the copy the command ran on
/// in `ExecutionMode::Isolated` (`None` in the other modes, where it ran in
/// `working_dir` itself), so that outputs it wrote can be read from there.
/// The copy is deleted when the returned workspace is dropped.
pub fn run_command_keeping_workspace(
    command: &str,
    working_dir: &Path,
    policy: &ExecutionPolicy,
    timeout_override: Option<Duration>,
    extra_env: &[(&str, &Path)],
) -> Result<(CommandExecution, Option<Workspace>)> {
    run_command_leaving_out(
        command,
        working_dir,
        policy,
        timeout_override,
        extra_env,
        &[],
    )
}

/// [`run_command_keeping_workspace`], where the copy of the tree that an
/// isolated or brokered run works on does not hold the files `left_out`
/// (relative to it). A run in the tree itself ignores `left_out`.
pub(crate) fn run_command_leaving_out(
    command: &str,
    working_dir: &Path,
    policy: &ExecutionPolicy,
    timeout_override: Option<Duration>,
    extra_env: &[(&str, &Path)],
    left_out: &[std::path::PathBuf],
) -> Result<(CommandExecution, Option<Workspace>)> {
    // Never through a link that leads out of the copy.
    let leave_out = |copy: &Path| -> Result<()> {
        let within = crate::paths::canonicalize(copy)?;
        for rel in left_out {
            let path = copy.join(rel);
            let inside = path
                .parent()
                .and_then(|d| crate::paths::canonicalize(d).ok())
                .is_some_and(|d| d.starts_with(&within));
            if inside && std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir()) {
                std::fs::remove_file(&path)
                    .with_context(|| format!("Failed to remove {} from the copy", rel.display()))?;
            }
        }
        Ok(())
    };
    policy.ensure_can_execute()?;

    let timeout = timeout_override.unwrap_or(policy.timeout);
    let max_bytes = policy.max_output_bytes.max(1024);

    let mut container_cleanup: Option<(&'static str, String)> = None;
    let mut isolated_workspace: Option<IsolatedWorkspace> = None;
    // Brokered: the staged workspace, beside the request and result files.
    let mut brokered: Option<(StagedWorkspace, serde_json::Value, std::path::PathBuf)> = None;
    let mut wait_for = timeout;
    let mut cmd = if policy.mode == ExecutionMode::Brokered {
        let cfg = policy
            .broker
            .as_ref()
            .context("ExecutionMode::Brokered missing its broker configuration")?;
        if !extra_env.is_empty() {
            anyhow::bail!(
                "ExecutionMode::Brokered does not pass host paths into the sandbox (needed for {}); per-test coverage is unsupported in this mode",
                extra_env
                    .iter()
                    .map(|(k, _)| *k)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let digest = crate::broker_exec::probe(cfg)?;
        let io = tempfile::tempdir().context("Failed to create broker request dir")?;
        // The broker requires the workspace, canonical, as its working directory.
        let staged = StagedWorkspace {
            _cleanup: crate::interrupt::register(crate::interrupt::Cleanup::Tree(
                io.path().to_path_buf(),
            )),
            root: io.path().canonical()?.join("workspace"),
            io,
        };
        let (io, ws) = (&staged.io, &staged.root);
        std::fs::create_dir(ws)?;
        crate::broker_exec::stage_workspace(working_dir, ws)?;
        leave_out(ws)?;
        let env: Vec<(String, String)> = policy
            .allow_env_passthrough
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v)))
            .collect();
        let req = crate::broker_exec::build_request(cfg, command, ws, &env, timeout, &digest);
        let req_path = io.path().join("request.json");
        let res_path = io.path().join("result.json");
        std::fs::write(&req_path, serde_json::to_vec(&req)?)?;
        // The broker enforces the deadline itself; ours is a backstop.
        wait_for = timeout + Duration::from_secs(15);
        let mut c = Command::new(&cfg.binary);
        c.current_dir(ws)
            .arg("exec")
            .arg("--request")
            .arg(&req_path)
            .arg("--result")
            .arg(&res_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        brokered = Some((staged, req, res_path));
        c
    } else if policy.mode == ExecutionMode::Isolated {
        let cfg = policy
            .isolation
            .as_ref()
            .context("ExecutionMode::Isolated missing ContainerIsolationConfig")?;
        let rt = probe_container_runtime(cfg.runtime)?;
        // Containers a killed CodeProof could not remove (see
        // docs/ISOLATED_EXECUTION.md): once per process.
        crate::exec::sweep_stale_containers(rt);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let container_name = format!("codeproof-{}-{nanos}", std::process::id());
        // The container never sees the original tree writable: it works on
        // a private copy (S11). Paths the caller gave inside the tree are
        // moved into the copy.
        let ws = IsolatedWorkspace::copy_of(working_dir)?;
        leave_out(ws.path())?;
        let rebased: Vec<(&str, std::path::PathBuf)> = extra_env
            .iter()
            .map(|(k, p)| match p.strip_prefix(working_dir) {
                Ok(rel) => (*k, ws.path().join(rel)),
                Err(_) => (*k, p.to_path_buf()),
            })
            .collect();
        let rebased: Vec<(&str, &Path)> = rebased.iter().map(|(k, p)| (*k, p.as_path())).collect();
        let args = cfg.build_isolated_run_args(
            &container_name,
            command,
            &ws,
            &rebased,
            &policy.allow_env_passthrough,
        )?;
        isolated_workspace = Some(ws);
        container_cleanup = Some((rt.binary(), container_name));
        let mut c = Command::new(rt.binary());
        // Stdin is a pipe held open until the run ends: see
        // `crate::exec::CONTAINER_WRAPPER`.
        c.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    } else {
        let mut c = shell_command(command);
        c.current_dir(working_dir)
            .env_clear()
            .envs(sanitized_env(extra_env, &policy.allow_env_passthrough));
        // Windows programs (cargo, node, cmd itself) fail without the system
        // variables a cleared environment drops; none of them is a secret.
        #[cfg(windows)]
        c.envs(windows_system_env(std::env::vars()));
        // Nothing to read, for every command: that of `codeproof api` and `mcp`
        // are the requests that wait, and a terminal would stop a command in
        // a group of its own (1.0.0-rc.8 audit).
        c.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    };

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    // Undone if CodeProof is interrupted (SIGINT, SIGTERM) while the
    // command runs: see `crate::interrupt`.
    let _container_registration = container_cleanup.as_ref().map(|(bin, name)| {
        crate::interrupt::register(crate::interrupt::Cleanup::Container {
            runtime: (*bin).to_string(),
            name: name.clone(),
        })
    });

    // The deadline, and the reported duration, run from the spawn: copying
    // or staging a workspace before it must not count as the command's time.
    let spawned_at = Instant::now();
    #[cfg(unix)]
    let spawned = crate::interrupt::spawn_group(&mut cmd);
    #[cfg(not(unix))]
    let spawned = cmd.spawn().map(|child| (child, ()));
    let shown = crate::exec::redact_command(command);
    let (mut child, _group_registration) =
        spawned.with_context(|| format!("Failed to spawn test command: {shown}"))?;
    // The Windows counterpart of the process group: every process the
    // command starts joins this job, and the whole job is killed below.
    #[cfg(windows)]
    let job = win_job::Job::new().filter(|j| j.assign(&child));

    let child_pid = child.id();
    // Held, never written, until the run is over (isolated mode only).
    let container_stdin = child.stdin.take();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = out_tx.send(read_output(stdout_pipe, max_bytes));
    });
    std::thread::spawn(move || {
        let _ = err_tx.send(read_output(stderr_pipe, max_bytes));
    });

    let wait_res = child
        .wait_timeout(wait_for)
        .with_context(|| format!("Failed waiting on test command: {shown}"));
    // Interrupted: the command was killed by the cleanup, which ends the
    // process; report nothing about the run meanwhile.
    crate::interrupt::park_if_interrupted();
    let wait_res = wait_res?;

    #[cfg(unix)]
    let signal = wait_res
        .and_then(|s| std::os::unix::process::ExitStatusExt::signal(&s))
        .unwrap_or(0);
    #[cfg(not(unix))]
    let signal = 0;
    let (mut timed_out, exit_code) = match wait_res {
        Some(status) => (false, status.code().unwrap_or(1)),
        None => {
            let _ = child.kill();
            let _ = child.wait();
            (true, -1)
        }
    };
    // Always kill the whole process group, even after a normal exit: a
    // background descendant (`cmd &`) must not outlive the run, hold the
    // output pipes open, or keep writing to the tree.
    #[cfg(unix)]
    kill_process_group(child_pid as libc::pid_t);
    #[cfg(windows)]
    if let Some(job) = &job {
        job.kill();
    }
    let _ = child_pid;
    drop(container_stdin);
    // `--rm` removes a container that exits; one whose client was killed
    // (timeout) or that is still being torn down is removed here, before
    // its workspace copy is deleted.
    if let Some((bin, name)) = container_cleanup
        && (timed_out || exit_code != 0)
    {
        let _ = Command::new(bin).args(["rm", "-f", &name]).output();
    }

    // Reader joins are bounded by what is left of the deadline (plus a short
    // grace for buffered output): a pipe still held open is a timeout, never
    // a pass.
    let deadline = spawned_at + wait_for + Duration::from_secs(2);
    let mut recv = |rx: std::sync::mpsc::Receiver<Output>| {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(v) => v,
            Err(_) => {
                timed_out = true;
                Output::default()
            }
        }
    };
    let (out, err) = (recv(out_rx), recv(err_rx));
    let output_truncated = timed_out || out.cut.is_some() || err.cut.is_some();
    let cut = [out.cut, err.cut];
    let copy = isolated_workspace.as_ref().map(|w| w.path());
    let copy = copy.or(brokered.as_ref().map(|(w, ..)| w.root.as_path()));
    let [stdout, stderr] = [out.text, err.text].map(|text| match copy {
        Some(copy) => in_project(text, copy, policy, working_dir, true),
        None => text,
    });
    let mut exit_code = if timed_out { -1 } else { exit_code };
    let mut broker_evidence = None;
    if let Some((_, request, res_path)) = &brokered {
        if timed_out {
            anyhow::bail!("ExecutionMode::Brokered: `broker exec` did not finish by its deadline");
        }
        let raw = std::fs::read(res_path)
            .context("ExecutionMode::Brokered: `broker exec` wrote no result")?;
        let result: serde_json::Value = serde_json::from_slice(&raw)
            .context("ExecutionMode::Brokered: unparseable `broker exec` result")?;
        crate::broker_exec::check_attempt(request, &result)?;
        let outcome = crate::broker_exec::interpret_result(&result)?;
        timed_out = outcome.timed_out;
        exit_code = outcome.exit_code;
        broker_evidence = outcome.evidence_digest;
    }
    // `docker run` / `podman run` exit 125 when the runtime itself fails
    // (an invalid mount, a missing image, a daemon error): the command
    // never ran, which is an execution error, not a failing test. (A test
    // command that itself exits 125 is reported the same way: never a pass.)
    if isolated_workspace.is_some() && !timed_out && exit_code == 125 {
        anyhow::bail!(
            "The container runtime could not run the command (exit 125): {}",
            tail_lines(&redact_secrets(&stderr), 12)
        );
    }
    let duration_ms = spawned_at.elapsed().as_millis() as u64;
    let cleaned = [&stdout, &stderr].map(|text| match plain(text) {
        Cow::Borrowed(_) => None,
        Cow::Owned(text) => Some(text),
    });
    let mut zero_tests_detected = false;
    let mut failures = crate::run_outcome::Failures::default();
    if !timed_out && exit_code == 0 {
        use crate::zero_tests::{go_named_no_test, said, seen};
        let [out, err] = &cleaned;
        let out = out.as_ref().unwrap_or(&stdout);
        let err = err.as_ref().unwrap_or(&stderr);
        let mut said = said(Some(working_dir), out, err);
        // The part that was left out was read for it, as far as it goes.
        for (stream, c) in cut.iter().enumerate() {
            if let Some(c) = c {
                said.add_cut(&c.said, c.all_read);
                said.fill(stream, &c.said, c.all_read);
            }
        }
        let (none_ran, seen) = seen(command, Some(working_dir), &said);
        zero_tests_detected =
            none_ran || cut.iter().all(Option::is_none) && go_named_no_test(command, out, err);
        failures = said.into_failures(command, Some(working_dir));
        failures.seen = seen;
    }

    Ok((
        CommandExecution {
            exit_code,
            passed: !timed_out && exit_code == 0,
            // A shell adds 128 to that of what it started. SIGKILL and SIGTERM
            // come from outside. On Windows a crash has a negative code.
            by_signal: exit_code < 0
                || [signal, exit_code.wrapping_sub(128)]
                    .iter()
                    .any(|s| (4..=11).contains(s) && *s != 9),
            timed_out,
            zero_tests_detected,
            output_truncated,
            duration_ms,
            stdout,
            stderr,
            broker_evidence,
            plain: cleaned,
            failures,
        },
        isolated_workspace
            .map(Workspace::Isolated)
            .or(brokered.map(|(ws, _, _)| Workspace::Staged(ws))),
    ))
}

/// What a run in a copy of the project printed, or a path in a results file, with
/// the paths of the project itself: those below the copy, or below the place
/// where a container has it. A path that is elsewhere stays as it is.
///
/// A space, a colon, a quote or a bracket ends a path; any other character makes
/// it a longer name (`/workspace2`, `/workspace@2`). In a line of JSON or XML on the
/// console the root is written as that has it.
pub(crate) fn in_project(
    mut text: String,
    copy: &Path,
    policy: &ExecutionPolicy,
    root: &Path,
    is_console: bool,
) -> String {
    let real = crate::paths::canonicalize(copy).unwrap_or_default();
    let mounted = policy
        .isolation
        .as_ref()
        .filter(|_| policy.mode == ExecutionMode::Isolated);
    let mounted = Path::new(mounted.map_or("", |c| c.workdir_mount.trim_end_matches('/')));
    let root = root.to_string_lossy();
    let json = root.replace('\\', "\\\\").replace('"', "\\\"");
    let xml = root.replace('&', "&amp;").replace('<', "&lt;");
    let xml = xml.replace('"', "&quot;");
    let is_apart = |c: char| c.is_whitespace() || "'\"`()[]{}<>,;|".contains(c);
    // `/private/var/x` has `/var/x` in it.
    for from in [real.as_path(), copy, mounted] {
        let from = from.to_string_lossy();
        if from.is_empty() || from == root || !text.contains(&*from) {
            continue;
        }
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let to = match line.trim_start().chars().next().filter(|_| is_console) {
                Some('{') => json.as_str(),
                Some('<') => xml.as_str(),
                _ => &root,
            };
            let mut rest = line;
            while let Some(at) = rest.find(&*from) {
                let (before, behind) = (&rest[..at], &rest[at + from.len()..]);
                // `/workspace.` ends a sentence.
                let ends = |c: char| is_apart(c) || matches!(c, '/' | '\\' | ':');
                let more = behind.trim_start_matches('.').chars().next();
                let begins = before.chars().next_back();
                let is_it =
                    begins.is_none_or(|c| is_apart(c) || c == '=') || before.ends_with("://");
                out.push_str(before);
                out.push_str(if is_it && more.is_none_or(ends) {
                    to
                } else {
                    &from
                });
                rest = behind;
            }
            out.push_str(rest);
        }
        text = out;
    }
    text
}

/// The copy of the tree a command ran in, where it left its files. Removed
/// when dropped.
pub enum Workspace {
    /// What the container mounted.
    Isolated(IsolatedWorkspace),
    /// What the broker was given.
    Staged(StagedWorkspace),
}

impl Workspace {
    pub fn path(&self) -> &Path {
        match self {
            Self::Isolated(w) => w.path(),
            Self::Staged(w) => &w.root,
        }
    }
}

/// A copy of the tree for the broker, with the request and the result
/// beside it.
pub struct StagedWorkspace {
    io: tempfile::TempDir,
    root: std::path::PathBuf,
    /// Removes the copy if CodeProof is interrupted.
    _cleanup: crate::interrupt::Registration,
}

impl Drop for StagedWorkspace {
    fn drop(&mut self) {
        crate::confined::make_tree_removable(self.io.path());
    }
}

/// The command that runs a shell `command` line: `sh -c COMMAND` on Unix.
/// On Windows, `sh -c COMMAND` with the `sh.exe` found on `PATH` (Git for
/// Windows puts one there) or in `%ProgramFiles%\Git\bin`, so the same
/// `test_command` means the same on every platform; without one,
/// `cmd.exe /d /s /c "COMMAND"`. See docs/WINDOWS.md.
pub fn shell_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        match windows_sh(std::env::var_os("PATH"), std::env::var_os("ProgramFiles")) {
            Some(sh) => {
                let mut c = Command::new(sh);
                c.arg("-c").arg(command);
                c
            }
            None => {
                use std::os::windows::process::CommandExt;
                let mut c = Command::new("cmd.exe");
                c.args(["/d", "/s", "/c"]);
                if command.contains(['\n', '\r']) {
                    // cmd runs only the first line of a multi-line command,
                    // which could pass while the rest never ran: fail it.
                    c.raw_arg(
                        "\"echo codeproof: cmd.exe cannot run a multi-line command; install Git for Windows so sh.exe is available 1>&2 & exit 1\"",
                    );
                } else {
                    // `/s` strips exactly the outer quotes, so the line
                    // reaches cmd unchanged whatever quotes it contains.
                    c.raw_arg(format!("\"{command}\""));
                }
                c
            }
        }
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("sh");
        c.arg("-c").arg(command);
        c
    }
}

/// Which `sh.exe` runs commands on Windows: the first in `path` (entries
/// separated by `;`), else `<program_files>\Git\bin\sh.exe`; `None` when
/// neither exists. Takes its inputs as arguments so it can be tested on
/// any platform.
pub fn windows_sh(
    path: Option<std::ffi::OsString>,
    program_files: Option<std::ffi::OsString>,
) -> Option<std::path::PathBuf> {
    let from_path = path.into_iter().flat_map(|p| {
        p.to_string_lossy()
            .split(';')
            .map(|d| d.trim().trim_matches('"'))
            // Only absolute entries: a relative one (`.`, `tools`) resolves
            // against the working directory, which is the scanned
            // repository, so a committed `sh.exe` would run.
            .filter(|d| is_absolute_dir(d))
            .map(|d| std::path::Path::new(d).join("sh.exe"))
            .collect::<Vec<_>>()
    });
    let git = program_files.map(|p| {
        std::path::Path::new(&p)
            .join("Git")
            .join("bin")
            .join("sh.exe")
    });
    from_path.chain(git).find(|c| c.is_file())
}

/// Whether a PATH entry is absolute: `C:\\…` or `C:/…`, a UNC `\\\\server…`,
/// or (for tests on Unix) `/…`. Drive-relative `C:x` is not.
fn is_absolute_dir(d: &str) -> bool {
    let b = d.as_bytes();
    d.starts_with("\\\\")
        || d.starts_with("//")
        || d.starts_with('/')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/'))
}

/// The Windows system variables a command needs after `env_clear`
/// (`SystemRoot`, `ComSpec`, `PATHEXT`, the profile and program
/// directories, ...), taken from `vars`. None of them carries a secret;
/// names are matched without regard to case, as Windows does.
pub fn windows_system_env(vars: impl Iterator<Item = (String, String)>) -> Vec<(String, String)> {
    const NEEDED: &[&str] = &[
        "SYSTEMROOT",
        "SYSTEMDRIVE",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "OS",
        "USERPROFILE",
        "USERNAME",
        "HOMEDRIVE",
        "HOMEPATH",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "ALLUSERSPROFILE",
        "PUBLIC",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "PROGRAMW6432",
        "COMMONPROGRAMFILES",
        "COMMONPROGRAMFILES(X86)",
        "COMMONPROGRAMW6432",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_IDENTIFIER",
    ];
    vars.filter(|(k, _)| NEEDED.contains(&k.to_ascii_uppercase().as_str()))
        .collect()
}

#[cfg(windows)]
mod win_job {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    /// A job object that kills every process in it when killed, or (but for
    /// [`Job::loose`]) closed.
    pub struct Job(HANDLE);

    impl Job {
        pub fn new() -> Option<Self> {
            Self::with_limits(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
        }

        /// One whose processes go on when it is closed.
        pub fn loose() -> Option<Self> {
            Self::with_limits(0)
        }

        fn with_limits(limits: u32) -> Option<Self> {
            // SAFETY: plain Win32 calls on a handle this struct owns; the
            // limit struct is zero-initialised (valid for this C struct) and
            // passed with its exact size.
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = limits;
                let ok = SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    CloseHandle(h);
                    return None;
                }
                Some(Self(h))
            }
        }

        /// Puts `child` (and so everything it starts from now on) in the job.
        /// A process the child started before this call is not in it: the
        /// window is the few instructions between spawn and assignment.
        pub fn assign(&self, child: &std::process::Child) -> bool {
            // SAFETY: both handles are valid for the duration of the call.
            unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) != 0 }
        }

        pub fn kill(&self) {
            // SAFETY: the handle is owned and open.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: closing the handle this struct owns, once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// A command and all that it starts, to be stopped together. Unlike a test
/// run, dropping it stops nothing.
pub(crate) struct Group {
    #[cfg(unix)]
    _registration: crate::interrupt::Registration,
    #[cfg(windows)]
    job: Option<win_job::Job>,
}

impl Group {
    pub(crate) fn spawn(cmd: &mut Command) -> std::io::Result<(std::process::Child, Self)> {
        #[cfg(unix)]
        {
            std::os::unix::process::CommandExt::process_group(cmd, 0);
            let (child, _registration) = crate::interrupt::spawn_group(cmd)?;
            Ok((child, Self { _registration }))
        }
        #[cfg(windows)]
        {
            let child = cmd.spawn()?;
            let job = win_job::Job::loose().filter(|j| j.assign(&child));
            Ok((child, Self { job }))
        }
    }

    /// Stops all of it, and waits for `child`, its first process.
    pub(crate) fn kill(&self, child: &mut std::process::Child) {
        #[cfg(unix)]
        kill_process_group(child.id() as libc::pid_t);
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.kill();
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// SIGKILL every process left in group `pgid`.
///
/// `kill(-pgid)` is enough on Linux. On macOS it can fail with EPERM once
/// the group leader has exited, and then nothing is signalled, so the
/// members are also listed and killed one by one, a few rounds over, to
/// catch children forked while the earlier ones were dying.
#[cfg(unix)]
fn kill_process_group(pgid: libc::pid_t) {
    // SAFETY: plain signal delivery; a stale group id only yields ESRCH/EPERM.
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
    // macOS `kill(-pgid)` is not atomic with `fork`: a member forked while
    // the group is being signalled can appear after the signal. Sweep the
    // group until it has had no live member for several passes (bounded),
    // not just one, which can come before the late member is listed.
    #[cfg(target_os = "macos")]
    let mut quiet = 0;
    #[cfg(target_os = "macos")]
    for _ in 0..100 {
        let mut pids = [0 as libc::pid_t; 1024];
        // SAFETY: the buffer is valid for its full byte length.
        let n = unsafe {
            libc::proc_listpgrppids(
                pgid,
                pids.as_mut_ptr().cast(),
                std::mem::size_of_val(&pids) as libc::c_int,
            )
        };
        if n <= 0 {
            break;
        }
        let mut signalled = false;
        for &pid in pids.iter().filter(|&&p| p > 0) {
            // SAFETY: re-check membership right before signalling so a
            // recycled pid outside the group is never touched.
            unsafe {
                if libc::getpgid(pid) == pgid && libc::kill(pid, libc::SIGKILL) == 0 {
                    signalled = true;
                }
            }
        }
        // Only zombies (or nothing) left: stop after a few quiet passes,
        // long enough for a member forked during the kill to be listed.
        quiet = if signalled { 0 } else { quiet + 1 };
        if quiet >= 4 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn read_bounded<R: Read>(pipe: Option<R>, max_bytes: usize) -> (String, bool) {
    let Some(mut reader) = pipe else {
        return (String::new(), false);
    };
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut truncated = false;

    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if kept.len() < max_bytes {
                    let take = n.min(max_bytes - kept.len());
                    kept.extend_from_slice(&chunk[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
        }
    }

    (String::from_utf8_lossy(&kept).into_owned(), truncated)
}

/// What a command printed, as far as it is kept.
#[derive(Default)]
struct Output {
    text: String,
    /// Set if the middle was left out.
    cut: Option<Cut>,
}

/// What the part of an output that is not kept says of tests.
struct Cut {
    said: crate::zero_tests::Said,
    /// The line it ends in, so far.
    line: Vec<u8>,
    /// How much of it was read, at most [`MAX_READ_OF_CUT`].
    read: usize,
    all_read: bool,
}

/// How much of a part that is not kept is read.
const MAX_READ_OF_CUT: usize = 64 * 1024 * 1024;

impl Cut {
    fn read(&mut self, bytes: &[u8]) {
        use crate::zero_tests::{MAX_LINE, read_lines};
        self.read = self.read.saturating_add(bytes.len());
        if self.read > MAX_READ_OF_CUT {
            self.all_read = false;
            return;
        }
        let Some(first) = bytes.iter().position(|b| *b == b'\n') else {
            self.keep(bytes);
            return;
        };
        self.keep(&bytes[..first]);
        read_lines(&std::mem::take(&mut self.line), &mut self.said);
        let last = bytes.iter().rposition(|b| *b == b'\n').unwrap_or(first);
        read_lines(&bytes[first..last], &mut self.said);
        self.keep(&bytes[last + 1..]);
        debug_assert!(self.line.len() <= MAX_LINE);
    }

    fn keep(&mut self, of_line: &[u8]) {
        let room = crate::zero_tests::MAX_LINE.saturating_sub(self.line.len());
        self.line
            .extend_from_slice(&of_line[..of_line.len().min(room)]);
    }
}

const CUT_MARK: &str = "\n[codeproof: this output is long, and a part of it is left out here]\n";

/// The line that [`CUT_MARK`] is.
pub(crate) const CUT_LINE: &str =
    "[codeproof: this output is long, and a part of it is left out here]";

/// The text up to the mark that [`read_output`] sets, and the events of
/// `go test -json` after it, where it had such events before and no line of
/// `go test -v`. What another line there is within is not known.
fn whole_part(text: &str, truncated: bool) -> Cow<'_, str> {
    let cut = truncated.then(|| text.rsplit_once(CUT_MARK)).flatten();
    let Some((before, after)) = cut else {
        return text.into();
    };
    use crate::go_json::{is_event, is_plain};
    let is_other = |l: &str| is_plain(l) || l.trim_start().starts_with("--- ");
    if !before.lines().any(is_event) || before.lines().chain(after.lines()).any(is_other) {
        return before.into();
    }
    let events = after.lines().filter(|l| is_event(l));
    let events: String = events.flat_map(|l| ["\n", l]).collect();
    format!("{before}{events}").into()
}

/// Reads all of `pipe` and keeps up to `max_bytes` of it: the start, and the
/// end, where runners print their sum. What lies between is only read for
/// whether tests ran, so noise cannot hide it (1.0.0-rc.6 audit).
fn read_output<R: Read>(pipe: Option<R>, max_bytes: usize) -> Output {
    let Some(mut reader) = pipe else {
        return Output::default();
    };
    let half = max_bytes / 2;
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    let mut cut: Option<Cut> = None;
    // Leaves out all but the last `half` bytes of what follows the start.
    let leave_out = |head: &mut Vec<u8>, tail: &mut Vec<u8>, cut: &mut Option<Cut>| {
        let cut = cut.get_or_insert_with(|| {
            // The line that the start ends in goes on in this part.
            let whole = head.iter().rposition(|b| *b == b'\n').map(|i| i + 1);
            let line = whole.map_or_else(Vec::new, |at| head.split_off(at));
            let mut cut = Cut {
                said: Default::default(),
                line: Vec::new(),
                read: 0,
                all_read: true,
            };
            cut.read(&line);
            cut
        });
        let out = tail.len() - half;
        cut.read(&tail[..out]);
        tail.drain(..out);
    };
    let mut chunk = [0u8; 8192];
    loop {
        let n = match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let to_head = if cut.is_some() {
            0
        } else {
            n.min(half - head.len())
        };
        head.extend_from_slice(&chunk[..to_head]);
        tail.extend_from_slice(&chunk[to_head..n]);
        // Not each time: what is kept is moved to the front.
        if tail.len() > 2 * half {
            leave_out(&mut head, &mut tail, &mut cut);
        }
    }
    if cut.is_some() || head.len() + tail.len() > max_bytes {
        leave_out(&mut head, &mut tail, &mut cut);
    }
    let Some(mut cut) = cut else {
        head.extend_from_slice(&tail);
        return Output {
            text: String::from_utf8_lossy(&head).into_owned(),
            cut: None,
        };
    };
    // The end starts with a whole line, or at least a whole word, and not in a
    // private key: redaction would not know either by its second half.
    let within = &tail[..tail.len().saturating_sub(1)];
    let whole = within
        .iter()
        .position(|b| *b == b'\n')
        .or_else(|| within.iter().position(u8::is_ascii_whitespace))
        .map_or(tail.len(), |at| at + 1);
    cut.read(&tail[..whole]);
    tail.drain(..whole);
    // Half a line says nothing.
    cut.all_read &= cut.line.is_empty();
    let mut tail = String::from_utf8_lossy(&tail).into_owned();
    if let Some((before, after)) = tail.split_once(concat!("PRIVATE KEY", "-----"))
        && before
            .rsplit("-----")
            .next()
            .is_some_and(|w| w.starts_with("END "))
    {
        tail = after.trim_start().to_string();
    }
    let head = String::from_utf8_lossy(&head);
    Output {
        text: format!("{}{CUT_MARK}{tail}", head.trim_end_matches('\n')),
        cut: Some(cut),
    }
}

/// Detects test runner outputs where zero tests actually executed despite exit code 0.
pub fn detect_zero_tests(stdout: &str, stderr: &str) -> bool {
    crate::zero_tests::no_test_ran(&plain(stdout), &plain(stderr))
}

/// [`detect_zero_tests`], also by what `command` would have printed of tests.
pub fn no_test_ran(command: &str, stdout: &str, stderr: &str) -> bool {
    crate::zero_tests::no_test_ran_by(command, None, &plain(stdout), &plain(stderr))
}

/// [`no_test_ran`] of a command that ran in `root`, with what the files of the
/// project there add to it (`addopts`, a script of `package.json`).
pub fn no_test_ran_in(root: &Path, command: &str, stdout: &str, stderr: &str) -> bool {
    crate::zero_tests::no_test_ran_by(command, Some(root), &plain(stdout), &plain(stderr))
}

fn tail_lines(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        text.trim().to_string()
    } else {
        lines[lines.len() - max_lines..].join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only whole paths are those of the copy, and only where it is.
    // @req(CP-80)
    #[test]
    fn paths_of_the_copy_are_those_of_the_project() {
        let d = tempfile::tempdir().unwrap();
        let copy = d.path().join("ws");
        std::fs::create_dir(&copy).unwrap();
        let real = crate::paths::canonicalize(&copy).unwrap();
        let mut policy = ExecutionPolicy::trusted_local();
        policy.mode = ExecutionMode::Isolated;
        policy.isolation = Some(crate::exec::ContainerIsolationConfig::for_image("x"));
        let root = Path::new("/home/me/app");
        let at = |p: &Path| p.display().to_string();
        for (from, is_it) in [
            (at(&copy), true),
            (at(&real), true),
            ("/workspace".to_string(), true),
            (at(d.path()), false),
            ("/srv/workspace".to_string(), false),
            ("/workspace2".to_string(), false),
            ("/workspace.old".to_string(), false),
            ("/workspace@2".to_string(), false),
            ("/workspace~".to_string(), false),
            ("/home/~/workspace".to_string(), false),
            ("/data:/workspace".to_string(), false),
        ] {
            let to = if is_it { "/home/me/app" } else { &from };
            let text = |p: &str| format!("rootdir: {p}\n{p}/a.py:3: x\nsee file://{p}/b, {p}.\n");
            let got = in_project(text(&from), &copy, &policy, root, true);
            assert_eq!(got, text(to), "{from}");
        }
        // JSON and XML write some signs in another way.
        let text =
            "{\"at\":\"/workspace/a\"}\n<a at=\"/workspace/a\"/>\n/workspace/a\n".to_string();
        let odd = Path::new("/C:\\a&\"b");
        let got = in_project(text, &copy, &policy, odd, true);
        let want =
            "{\"at\":\"/C:\\\\a&\\\"b/a\"}\n<a at=\"/C:\\a&amp;&quot;b/a\"/>\n/C:\\a&\"b/a\n";
        assert_eq!(got, want);
        let field = in_project("<x>/workspace".into(), &copy, &policy, odd, false);
        assert_eq!(field, "<x>/C:\\a&\"b");
        // The broker has it nowhere else.
        policy.mode = ExecutionMode::Brokered;
        let kept = in_project("rootdir: /workspace\n".into(), &copy, &policy, root, true);
        assert_eq!(kept, "rootdir: /workspace\n");
    }

    // @req(CP-66)
    #[test]
    fn windows_system_variables_are_kept_by_name_in_any_case() {
        let vars = [
            ("SystemRoot", "C:\\Windows"),
            ("COMSPEC", "C:\\Windows\\system32\\cmd.exe"),
            ("pathext", ".COM;.EXE"),
            ("ProgramFiles(x86)", "C:\\Program Files (x86)"),
            ("GITHUB_TOKEN", "ghp_x"),
            ("AWS_SECRET_ACCESS_KEY", "x"),
            ("RANDOM", "1"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let kept: Vec<String> = windows_system_env(vars.into_iter())
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(
            kept,
            ["SystemRoot", "COMSPEC", "pathext", "ProgramFiles(x86)"]
        );
    }

    // @req(CP-66)
    #[test]
    fn the_windows_shell_is_found_on_path_then_under_git() {
        let d = tempfile::tempdir().unwrap();
        let (a, b, git) = (d.path().join("a"), d.path().join("b"), d.path().join("pf"));
        for dir in [&a, &b, &git.join("Git").join("bin")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(b.join("sh.exe"), "").unwrap();
        std::fs::write(git.join("Git").join("bin").join("sh.exe"), "").unwrap();
        let path = |dirs: &[&std::path::Path]| {
            Some(std::ffi::OsString::from(
                dirs.iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(";"),
            ))
        };
        // The first `sh.exe` on PATH wins over Git's.
        assert_eq!(
            windows_sh(path(&[&a, &b]), Some(git.clone().into())),
            Some(b.join("sh.exe"))
        );
        // Not on PATH: Git for Windows' own.
        assert_eq!(
            windows_sh(path(&[&a]), Some(git.clone().into())),
            Some(git.join("Git").join("bin").join("sh.exe"))
        );
        // Neither: `cmd.exe` is used instead.
        assert_eq!(windows_sh(path(&[&a]), None), None);
        assert_eq!(windows_sh(None, None), None);
        // A relative PATH entry is never searched, even when it names a
        // directory holding `sh.exe`: it would resolve against the scanned
        // repository. (Built as a `../..`-path to `b` from the working
        // directory, on Unix where both are on one root.)
        #[cfg(unix)]
        {
            let cwd = std::env::current_dir().unwrap();
            let up = "../".repeat(cwd.components().count() - 1);
            let rel = format!("{up}{}", b.display().to_string().trim_start_matches('/'));
            assert!(std::path::Path::new(&rel).join("sh.exe").is_file());
            assert_eq!(windows_sh(Some(rel.clone().into()), None), None, "{rel}");
            assert_eq!(windows_sh(Some(format!(".;{rel}").into()), None), None);
        }
        for (d, abs) in [
            (r"C:\Windows", true),
            ("c:/git/bin", true),
            (r"\\srv\share\bin", true),
            ("/usr/bin", true),
            (".", false),
            ("tools", false),
            (r"C:tools", false),
            (r"..\bin", false),
        ] {
            assert_eq!(is_absolute_dir(d), abs, "{d}");
        }
    }

    // @req(CP-66)
    #[test]
    fn commands_run_through_sh_c_or_cmd_on_windows() {
        let c = shell_command("echo hi");
        let prog = c.get_program().to_string_lossy().into_owned();
        let args: Vec<_> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if cfg!(windows) && prog == "cmd.exe" {
            assert_eq!(args, ["/d", "/s", "/c", "\"echo hi\""]);
        } else if cfg!(windows) {
            assert!(prog.to_ascii_lowercase().ends_with("sh.exe"), "{prog}");
            assert_eq!(args, ["-c", "echo hi"]);
        } else {
            assert_eq!(prog, "sh");
            assert_eq!(args, ["-c", "echo hi"]);
        }
    }
}
