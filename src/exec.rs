use crate::model::ExecutionMode;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Supported hardened container runtimes for `ExecutionMode::Isolated`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerRuntime {
    Docker,
    Podman,
}

impl ContainerRuntime {
    pub fn binary(&self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "docker" => Ok(Self::Docker),
            "podman" => Ok(Self::Podman),
            other => anyhow::bail!(
                "Unsupported container runtime `{other}` (expected `docker` or `podman`)"
            ),
        }
    }
}

/// Hardened container execution configuration for `ExecutionMode::Isolated`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerIsolationConfig {
    pub runtime: Option<ContainerRuntime>,
    pub image: String,
    pub network: String,
    pub read_only_rootfs: bool,
    pub memory_limit: String,
    pub cpus: String,
    pub pids_limit: u32,
    pub workdir_mount: String,
    /// `uid:gid` passed to `--user`. Defaults to the invoking host user on Unix so the
    /// container never runs as root unless CodeProof itself does, and files written to
    /// the bind-mounted workspace keep host ownership.
    pub run_as_user: Option<String>,
}

impl ContainerIsolationConfig {
    /// Creates a hardened isolation configuration for `image` (`--network none`,
    /// `--read-only` rootfs, `--cap-drop ALL`, `no-new-privileges:true`, resource caps).
    pub fn for_image(image: impl Into<String>) -> Self {
        Self {
            runtime: None,
            image: image.into(),
            network: "none".to_string(),
            read_only_rootfs: true,
            memory_limit: "2g".to_string(),
            cpus: "2".to_string(),
            pids_limit: 256,
            workdir_mount: "/workspace".to_string(),
            run_as_user: default_container_user(),
        }
    }

    /// Rejects empty values or shell metacharacters / whitespace in container parameters.
    pub fn validate(&self) -> Result<()> {
        validate_safe_arg("container image", &self.image)?;
        validate_safe_arg("container network", &self.network)?;
        validate_safe_arg("container memory limit", &self.memory_limit)?;
        validate_safe_arg("container cpu limit", &self.cpus)?;
        validate_safe_arg("container workdir mount", &self.workdir_mount)?;
        if !self.workdir_mount.starts_with('/') {
            anyhow::bail!(
                "Container workdir mount `{}` must be an absolute path inside the container",
                self.workdir_mount
            );
        }
        if self.workdir_mount.contains([':', ',']) {
            anyhow::bail!(
                "Container workdir mount `{}` must not contain `:` or `,` (bind-mount option injection)",
                self.workdir_mount
            );
        }
        if self.pids_limit == 0 {
            anyhow::bail!("Container pids_limit must be > 0");
        }
        if let Some(user) = &self.run_as_user {
            let valid = user
                .split_once(':')
                .is_some_and(|(u, g)| is_all_digits(u) && is_all_digits(g));
            if !valid {
                anyhow::bail!("Container user `{user}` must be numeric `uid:gid`");
            }
        }
        Ok(())
    }

    /// Builds hardened `<docker|podman> run ...` CLI arguments without shell interpolation.
    ///
    /// `working_dir` is bind-mounted read-write at `workdir_mount` exactly as
    /// given, with its `.git` (if any) mounted read-only over it. Since 0.38
    /// CodeProof itself never passes the live repository here: the runner
    /// copies the tree into an [`IsolatedWorkspace`] and uses
    /// [`Self::build_isolated_run_args`].
    pub fn build_run_args(
        &self,
        container_name: &str,
        command: &str,
        working_dir: &Path,
        extra_env: &[(&str, &Path)],
        allow_passthrough: &[String],
    ) -> Result<Vec<String>> {
        let git_dir = working_dir.join(".git");
        let git_dir = git_dir.exists().then_some(git_dir);
        self.build_args(
            container_name,
            command,
            working_dir,
            git_dir.as_deref(),
            extra_env,
            allow_passthrough,
        )
    }

    /// Builds `<docker|podman> run ...` arguments for a command that runs on
    /// `workspace`, a private copy of the repository: the copy is mounted
    /// read-write at `workdir_mount`, and the original repository's `.git`
    /// is mounted read-only over it, so nothing the container does can reach
    /// the original tree. `extra_env` paths inside the copy are mapped under
    /// `workdir_mount`; directories outside it (CodeProof's own private
    /// output directories, such as a coverage directory) are mounted
    /// read-write at `/codeproof-env/<n>`.
    pub fn build_isolated_run_args(
        &self,
        container_name: &str,
        command: &str,
        workspace: &IsolatedWorkspace,
        extra_env: &[(&str, &Path)],
        allow_passthrough: &[String],
    ) -> Result<Vec<String>> {
        self.build_args(
            container_name,
            command,
            workspace.path(),
            workspace.source_git_dir(),
            extra_env,
            allow_passthrough,
        )
    }

    fn build_args(
        &self,
        container_name: &str,
        command: &str,
        working_dir: &Path,
        git_dir: Option<&Path>,
        extra_env: &[(&str, &Path)],
        allow_passthrough: &[String],
    ) -> Result<Vec<String>> {
        self.validate()?;
        validate_safe_arg("container name", container_name)?;

        let mut args = vec![
            "run".to_string(),
            "--rm".to_string(),
            "--name".to_string(),
            container_name.to_string(),
            "--network".to_string(),
            self.network.clone(),
        ];

        if self.read_only_rootfs {
            args.push("--read-only".to_string());
            args.push("--tmpfs".to_string());
            args.push("/tmp:rw,nosuid,size=512m".to_string());
        }

        args.extend([
            "--cap-drop".to_string(),
            "ALL".to_string(),
            "--security-opt".to_string(),
            "no-new-privileges:true".to_string(),
            "--pids-limit".to_string(),
            self.pids_limit.to_string(),
            "--memory".to_string(),
            self.memory_limit.clone(),
            "--cpus".to_string(),
            self.cpus.clone(),
            "-v".to_string(),
            format!("{}:{}", working_dir.display(), self.workdir_mount),
        ]);
        // The repository's git metadata is never writable from the
        // container: hooks, config and refs cannot be planted or rewritten.
        if let Some(git_dir) = git_dir {
            args.extend([
                "-v".to_string(),
                format!(
                    "{}:{}/.git:ro",
                    git_dir.display(),
                    self.workdir_mount.trim_end_matches('/')
                ),
            ]);
        }
        args.extend(["-w".to_string(), self.workdir_mount.clone()]);

        if let Some(user) = &self.run_as_user {
            // A non-root uid usually has no writable home in the image; point HOME at the
            // ephemeral tmpfs so toolchains (cargo, npm, go, pip) can create caches.
            args.extend([
                "--user".to_string(),
                user.clone(),
                "-e".to_string(),
                "HOME=/tmp".to_string(),
            ]);
        }

        const CONTAINER_SAFE_EXACT: &[&str] = &["NO_COLOR", "CLICOLOR", "LANG", "TERM"];
        const HOST_PATH_VARS: &[&str] = &[
            "PATH",
            "HOME",
            "USER",
            "LOGNAME",
            "SHELL",
            "TMPDIR",
            "TEMP",
            "TMP",
            "RUSTUP_HOME",
            "CARGO_HOME",
            "CARGO_TARGET_DIR",
            "NODE_PATH",
            "NVM_DIR",
            "GOPATH",
            "GOMODCACHE",
            "GOCACHE",
            "JAVA_HOME",
            "MAVEN_OPTS",
            "GRADLE_USER_HOME",
            "VIRTUAL_ENV",
            "PYTHONPATH",
        ];

        for (k, v) in std::env::vars() {
            let upper = k.to_ascii_uppercase();
            if is_sensitive_env_name(&upper) || HOST_PATH_VARS.contains(&upper.as_str()) {
                continue;
            }
            let allowed = CONTAINER_SAFE_EXACT.contains(&upper.as_str())
                || allow_passthrough.iter().any(|p| p == &k);
            if allowed {
                args.push("-e".to_string());
                args.push(format!("{k}={v}"));
            }
        }

        let mount_base = self.workdir_mount.trim_end_matches('/');
        let mut env_args = Vec::new();
        for (i, (k, p)) in extra_env.iter().enumerate() {
            let val = if let Ok(rel) = p.strip_prefix(working_dir) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if rel_str.is_empty() {
                    mount_base.to_string()
                } else {
                    format!("{mount_base}/{rel_str}")
                }
            } else if p.is_dir() {
                // A host directory CodeProof created for the run's output
                // (a coverage directory, a cargo target directory): without
                // a mount the container would write into its own tmpfs and
                // the output would be lost.
                let target = format!("/codeproof-env/{i}");
                args.extend(["-v".to_string(), format!("{}:{target}", p.display())]);
                target
            } else {
                p.to_string_lossy().into_owned()
            };
            env_args.push("-e".to_string());
            env_args.push(format!("{k}={val}"));
        }
        args.extend(env_args);

        // `--` ends option parsing so nothing after it can be read as a `run` flag.
        args.push("--".to_string());
        args.push(self.image.clone());
        args.push("sh".to_string());
        args.push("-c".to_string());
        args.push(command.to_string());

        Ok(args)
    }
}

/// A private copy of a work tree that one isolated (container) run works on.
///
/// The container gets the copy read-write, so a test suite can build and
/// write its outputs, while the original tree is never mounted writable:
/// whatever the container writes, deletes or plants stays in the copy and
/// is removed with it. The original `.git` is not copied; it is mounted
/// read-only over the copy (see [`ContainerIsolationConfig::build_isolated_run_args`]).
#[derive(Debug)]
pub struct IsolatedWorkspace {
    dir: tempfile::TempDir,
    root: PathBuf,
    git_dir: Option<PathBuf>,
}

impl IsolatedWorkspace {
    /// Copies `src` into a fresh private temporary directory (under the
    /// system temp dir, `TMPDIR` on Unix). See [`copy_tree_for_isolation`]
    /// for what is copied and how.
    pub fn copy_of(src: &Path) -> Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("codeproof-isolated-")
            .tempdir()
            .context("Failed to create the isolated-mode workspace directory")?;
        let root = dir.path().join("workspace");
        copy_tree_for_isolation(src, &root).with_context(|| {
            format!(
                "Failed to copy {} into the isolated-mode workspace",
                src.display()
            )
        })?;
        let git = src.join(".git");
        let git_dir = match std::fs::symlink_metadata(&git) {
            Ok(meta) => {
                // The mount point for the read-only `.git`: created here, as
                // the invoking user, rather than by the container runtime.
                if meta.is_dir() {
                    std::fs::create_dir(root.join(".git"))?;
                } else {
                    std::fs::write(root.join(".git"), b"")?;
                }
                Some(git)
            }
            Err(_) => None,
        };
        Ok(Self { dir, root, git_dir })
    }

    /// The copy's root: the directory mounted at the container's workdir.
    pub fn path(&self) -> &Path {
        &self.root
    }

    /// The original repository's `.git`, if it has one.
    pub fn source_git_dir(&self) -> Option<&Path> {
        self.git_dir.as_deref()
    }
}

impl Drop for IsolatedWorkspace {
    fn drop(&mut self) {
        // A faithful copy keeps read-only directories read-only, and so might
        // the container; give the owner write access back so the removal of
        // the temporary directory does not stop at them. Links are never
        // followed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut stack = vec![self.dir.path().to_path_buf()];
            while let Some(dir) = stack.pop() {
                let Ok(meta) = std::fs::symlink_metadata(&dir) else {
                    continue;
                };
                if !meta.is_dir() {
                    continue;
                }
                let mode = meta.permissions().mode();
                if mode & 0o700 != 0o700 {
                    let _ = std::fs::set_permissions(
                        &dir,
                        std::fs::Permissions::from_mode(mode | 0o700),
                    );
                }
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    for e in entries.flatten() {
                        if e.file_type().is_ok_and(|t| t.is_dir()) {
                            stack.push(e.path());
                        }
                    }
                }
            }
        }
        // On Windows a read-only *file* cannot be deleted; clear the
        // attribute on every regular file and directory (links untouched).
        #[cfg(windows)]
        {
            let mut stack = vec![self.dir.path().to_path_buf()];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    continue;
                };
                for e in entries.flatten() {
                    let Ok(t) = e.file_type() else { continue };
                    if t.is_symlink() {
                        continue;
                    }
                    if let Ok(meta) = e.metadata() {
                        let mut perm = meta.permissions();
                        if perm.readonly() {
                            #[allow(clippy::permissions_set_readonly_false)]
                            perm.set_readonly(false);
                            let _ = std::fs::set_permissions(e.path(), perm);
                        }
                    }
                    if t.is_dir() {
                        stack.push(e.path());
                    }
                }
            }
        }
    }
}

/// Copies the tree at `src` into `dst` (which must not exist) for an
/// isolated run, faithfully, so that the test suite finds what it would find
/// in the original:
///
/// - every directory and regular file, at any depth, including ignored and
///   build directories (`target/`, `node_modules/`): nothing is skipped
///   except the top-level `.git`, which is mounted read-only instead;
/// - file contents, permission bits (the executable bit included) and
///   modification times (so build tools do not see every file as changed);
/// - symbolic links as links, with their target text unchanged. A link is
///   never followed while copying, so a link that points out of the tree
///   cannot pull host files into the copy; inside the container it resolves
///   in the container's own filesystem;
/// - sockets, FIFOs and device files are skipped.
///
/// The walk is iterative, so the depth of the tree is not bounded by the
/// stack. Anything that cannot be read fails the copy rather than leaving
/// it incomplete.
pub fn copy_tree_for_isolation(src: &Path, dst: &Path) -> Result<()> {
    let meta = std::fs::metadata(src).with_context(|| format!("reading {}", src.display()))?;
    if !meta.is_dir() {
        anyhow::bail!("{} is not a directory", src.display());
    }
    std::fs::create_dir(dst).with_context(|| format!("creating {}", dst.display()))?;
    // The copy may be made inside the tree (a `TMPDIR` under the
    // repository): never copy it into itself.
    let dst_canon = dst.canonicalize()?;
    // Directory permissions are applied once their contents are copied, so
    // a read-only source directory does not block the copy into it.
    let mut dir_perms = vec![(dst.to_path_buf(), meta.permissions())];
    let mut stack = vec![(src.to_path_buf(), dst.to_path_buf(), true)];
    while let Some((from_dir, to_dir, top)) = stack.pop() {
        let entries = std::fs::read_dir(&from_dir)
            .with_context(|| format!("reading {}", from_dir.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("reading {}", from_dir.display()))?;
            let name = entry.file_name();
            if top && name == ".git" {
                continue;
            }
            let from = entry.path();
            let to = to_dir.join(&name);
            // `DirEntry::file_type` does not follow symbolic links.
            let ty = entry
                .file_type()
                .with_context(|| format!("reading {}", from.display()))?;
            if ty.is_symlink() {
                copy_symlink(&from, &to)?;
            } else if ty.is_dir() {
                if from.canonicalize().is_ok_and(|c| c == dst_canon) {
                    continue;
                }
                std::fs::create_dir(&to).with_context(|| format!("creating {}", to.display()))?;
                let perms = std::fs::symlink_metadata(&from)?.permissions();
                dir_perms.push((to.clone(), perms));
                stack.push((from, to, false));
            } else if ty.is_file() {
                copy_file_faithfully(&from, &to)?;
            }
        }
    }
    // Deepest first, so a read-only parent is restricted after its children.
    for (dir, perms) in dir_perms.into_iter().rev() {
        std::fs::set_permissions(&dir, perms)
            .with_context(|| format!("setting permissions on {}", dir.display()))?;
    }
    Ok(())
}

fn copy_file_faithfully(from: &Path, to: &Path) -> Result<()> {
    // `fs::copy` copies the permission bits; on Linux it may share extents
    // (reflink) where the filesystem allows, which makes large trees cheap.
    std::fs::copy(from, to).with_context(|| format!("copying {}", from.display()))?;
    let meta = std::fs::symlink_metadata(from)?;
    let mut times = std::fs::FileTimes::new();
    if let Ok(m) = meta.modified() {
        times = times.set_modified(m);
    }
    if let Ok(a) = meta.accessed() {
        times = times.set_accessed(a);
    }
    // Opened read-only: setting times needs ownership, not write access,
    // on Unix (`futimens`). Windows needs a handle opened for writing; a
    // read-only file there keeps the time of the copy.
    #[cfg(unix)]
    let file = std::fs::File::open(to);
    #[cfg(not(unix))]
    let file = std::fs::OpenOptions::new().write(true).open(to);
    if let Ok(f) = file {
        let _ = f.set_times(times);
    }
    Ok(())
}

fn copy_symlink(from: &Path, to: &Path) -> Result<()> {
    let target =
        std::fs::read_link(from).with_context(|| format!("reading link {}", from.display()))?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target, to)
            .with_context(|| format!("recreating link {}", from.display()))?;
    }
    #[cfg(windows)]
    {
        let is_dir = std::fs::metadata(from).is_ok_and(|m| m.is_dir());
        let made = if is_dir {
            std::os::windows::fs::symlink_dir(&target, to)
        } else {
            std::os::windows::fs::symlink_file(&target, to)
        };
        made.with_context(|| {
            format!(
                "recreating link {} (Windows needs Developer Mode or the symlink privilege for isolated mode on a tree with links)",
                from.display()
            )
        })?;
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, to);
        anyhow::bail!("cannot recreate link {} on this platform", from.display());
    }
    Ok(())
}

fn validate_safe_arg(label: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        anyhow::bail!("{label} cannot be empty");
    }
    const FORBIDDEN: &[char] = &[';', '&', '|', '$', '`', '\n', '\r', ' ', '\t'];
    if value.chars().any(|c| FORBIDDEN.contains(&c)) {
        anyhow::bail!("{label} `{value}` contains forbidden whitespace or shell metacharacters");
    }
    // Values are passed as separate argv entries to `docker run`; a leading `-` would be
    // parsed as a flag (e.g. a repository-supplied image of `--privileged`).
    if value.starts_with('-') {
        anyhow::bail!("{label} `{value}` must not start with `-` (option injection)");
    }
    Ok(())
}

fn is_all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(unix)]
fn default_container_user() -> Option<String> {
    // SAFETY: getuid/getgid are always successful and have no preconditions.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    Some(format!("{uid}:{gid}"))
}

#[cfg(not(unix))]
fn default_container_user() -> Option<String> {
    None
}

/// Verifies a reachable Docker or Podman daemon, failing closed if none responds cleanly.
pub fn probe_container_runtime(preferred: Option<ContainerRuntime>) -> Result<ContainerRuntime> {
    let candidates: &[ContainerRuntime] = match preferred {
        Some(ContainerRuntime::Docker) => &[ContainerRuntime::Docker],
        Some(ContainerRuntime::Podman) => &[ContainerRuntime::Podman],
        None => &[ContainerRuntime::Docker, ContainerRuntime::Podman],
    };

    let mut errors = Vec::new();
    for &rt in candidates {
        match Command::new(rt.binary())
            .arg("info")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output()
            .with_context(|| format!("failed to invoke `{}`", rt.binary()))
        {
            Ok(out) if out.status.success() => return Ok(rt),
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                errors.push(format!(
                    "{} daemon check failed ({}): {}",
                    rt.label(),
                    out.status,
                    if stderr.is_empty() {
                        "non-zero exit"
                    } else {
                        &stderr
                    }
                ));
            }
            Err(err) => {
                errors.push(format!("{} unavailable: {err:#}", rt.label()));
            }
        }
    }

    anyhow::bail!(
        "ExecutionMode::Isolated requires a running Docker or Podman daemon (refusing to silently fall back to trusted-local): {}",
        errors.join("; ")
    )
}

/// Controls whether and how repository test commands may be executed.
#[derive(Debug, Clone)]
pub struct ExecutionPolicy {
    pub mode: ExecutionMode,
    pub max_output_bytes: usize,
    pub timeout: Duration,
    pub allow_env_passthrough: Vec<String>,
    pub isolation: Option<ContainerIsolationConfig>,
    /// Set for `ExecutionMode::Brokered`.
    pub broker: Option<crate::broker_exec::BrokerConfig>,
}

impl ExecutionPolicy {
    /// Trusted local mode: native execution with sanitized env, process-group kill,
    /// bounded output (1 MiB per stream), and configurable timeout.
    pub fn trusted_local() -> Self {
        Self {
            mode: ExecutionMode::TrustedLocal,
            max_output_bytes: 1_048_576,
            timeout: Duration::from_secs(180),
            allow_env_passthrough: Vec::new(),
            isolation: None,
            broker: None,
        }
    }

    /// Static-only mode: blocks all repository command execution.
    pub fn static_only() -> Self {
        Self {
            mode: ExecutionMode::StaticOnly,
            max_output_bytes: 1_048_576,
            timeout: Duration::from_secs(180),
            allow_env_passthrough: Vec::new(),
            isolation: None,
            broker: None,
        }
    }

    /// Unconfigured isolated mode: fails closed unless a container image and reachable daemon exist.
    pub fn isolated() -> Self {
        Self {
            mode: ExecutionMode::Isolated,
            max_output_bytes: 1_048_576,
            timeout: Duration::from_secs(180),
            allow_env_passthrough: Vec::new(),
            isolation: None,
            broker: None,
        }
    }

    /// Isolated mode configured with hardened Docker/Podman container isolation.
    pub fn isolated_with_container(cfg: ContainerIsolationConfig) -> Self {
        Self {
            mode: ExecutionMode::Isolated,
            max_output_bytes: 1_048_576,
            timeout: Duration::from_secs(180),
            allow_env_passthrough: Vec::new(),
            isolation: Some(cfg),
            broker: None,
        }
    }

    /// Brokered mode: commands run through the Sandbox broker (`broker exec`).
    pub fn brokered(cfg: crate::broker_exec::BrokerConfig) -> Self {
        Self {
            mode: ExecutionMode::Brokered,
            max_output_bytes: 1_048_576,
            timeout: Duration::from_secs(180),
            allow_env_passthrough: Vec::new(),
            isolation: None,
            broker: Some(cfg),
        }
    }

    /// Enforces policy before spawning any child process for repository commands.
    pub fn ensure_can_execute(&self) -> Result<()> {
        match self.mode {
            ExecutionMode::TrustedLocal => Ok(()),
            ExecutionMode::StaticOnly => {
                anyhow::bail!(
                    "Execution blocked by policy: StaticOnly mode forbids running repository commands"
                )
            }
            ExecutionMode::Isolated => {
                let cfg = self.isolation.as_ref().ok_or_else(|| {
                    anyhow::anyhow!(
                        "ExecutionMode::Isolated requires `--container-image <IMAGE>` (or `[project].container_image`); refusing to fake isolation with temporary directory copies"
                    )
                })?;
                cfg.validate()?;
                probe_container_runtime(cfg.runtime)?;
                Ok(())
            }
            ExecutionMode::Brokered => {
                let cfg = self.broker.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("ExecutionMode::Brokered missing its broker configuration")
                })?;
                crate::broker_exec::probe(cfg)?;
                Ok(())
            }
        }
    }
}

/// Safe environment variable allowlist passed through to child processes.
/// Any variable whose name resembles a secret or credential is explicitly excluded.
pub fn sanitized_env(
    extra: &[(&str, &Path)],
    allow_passthrough: &[String],
) -> Vec<(String, String)> {
    const SAFE_EXACT: &[&str] = &[
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "TMPDIR",
        "TEMP",
        "TMP",
        "LANG",
        "TERM",
        "RUSTUP_HOME",
        "CARGO_HOME",
        "CARGO_TARGET_DIR",
        "RUSTFLAGS",
        "NODE_PATH",
        "NVM_DIR",
        "GOPATH",
        "GOMODCACHE",
        "GOCACHE",
        "JAVA_HOME",
        "MAVEN_OPTS",
        "GRADLE_USER_HOME",
        "VIRTUAL_ENV",
        "PYTHONPATH",
        "NO_COLOR",
        "CLICOLOR",
    ];

    let mut out = Vec::new();
    for (k, v) in std::env::vars() {
        let upper = k.to_ascii_uppercase();
        if is_sensitive_env_name(&upper) {
            continue;
        }
        let allowed = SAFE_EXACT.contains(&upper.as_str())
            || upper.starts_with("LC_")
            || allow_passthrough.iter().any(|p| p == &k);
        if allowed {
            out.push((k, v));
        }
    }

    for (k, p) in extra {
        out.push(((*k).to_string(), p.to_string_lossy().into_owned()));
    }
    out
}

fn is_sensitive_env_name(upper: &str) -> bool {
    upper.contains("SECRET")
        || upper.contains("TOKEN")
        || upper.contains("KEY")
        || upper.contains("PASS")
        || upper.contains("CREDENTIAL")
        || upper.contains("AUTH")
        || upper.starts_with("AWS_")
        || upper.starts_with("OPENAI_")
        || upper.starts_with("ANTHROPIC_")
        || upper.starts_with("GH_")
        || upper.starts_with("GITHUB_")
}

/// Redacts high-confidence credential/key patterns from command output, logs, and responses.
pub fn redact_secrets(input: &str) -> String {
    let mut out = redact_pem_private_keys(input);

    out = redact_prefixed(&out, concat!("sk", "-"), 20, |c| {
        c.is_ascii_alphanumeric() || c == '_' || c == '-'
    });
    out = redact_prefixed(&out, concat!("ghp", "_"), 20, |c| c.is_ascii_alphanumeric());
    out = redact_prefixed(&out, concat!("AK", "IA"), 16, |c| {
        c.is_ascii_uppercase() || c.is_ascii_digit()
    });
    out
}

/// Replaces every PEM private-key block (RSA, EC, OPENSSH, ENCRYPTED, PKCS#8, ...)
/// with a marker, including the base64 body. A block whose END line is missing
/// (for example truncated output) is redacted through the end of the input.
fn redact_pem_private_keys(input: &str) -> String {
    const BEGIN: &str = "-----BEGIN ";
    let key_marker = concat!("PRIVATE ", "KEY-----");
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find(BEGIN) {
        let after = &rest[pos + BEGIN.len()..];
        let header_end = after.find('\n').unwrap_or(after.len());
        let header = &after[..header_end];
        let Some(label_end) = header.find(key_marker) else {
            out.push_str(&rest[..pos + BEGIN.len()]);
            rest = after;
            continue;
        };
        let label = &header[..label_end];
        out.push_str(&rest[..pos]);
        out.push_str("[REDACTED_PRIVATE_KEY]");
        let end_line = format!("-----END {label}{key_marker}");
        rest = match after.find(&end_line) {
            Some(e) => &after[e + end_line.len()..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

fn redact_prefixed(
    input: &str,
    prefix: &str,
    min_tail_len: usize,
    valid_char: fn(char) -> bool,
) -> String {
    let mut result = String::with_capacity(input.len());
    let mut cursor = 0usize;

    while let Some(rel) = input[cursor..].find(prefix) {
        let abs = cursor + rel;
        let tail = &input[abs + prefix.len()..];
        let tail_len = tail.chars().take_while(|&c| valid_char(c)).count();

        let before_ok = abs == 0
            || !input[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');

        if before_ok && tail_len >= min_tail_len {
            let tail_bytes: usize = tail.chars().take(tail_len).map(|c| c.len_utf8()).sum();
            result.push_str(&input[cursor..abs]);
            result.push_str("[REDACTED_SECRET]");
            cursor = abs + prefix.len() + tail_bytes;
        } else {
            let end = abs + prefix.len();
            result.push_str(&input[cursor..end]);
            cursor = end;
        }
    }

    result.push_str(&input[cursor..]);
    result
}
