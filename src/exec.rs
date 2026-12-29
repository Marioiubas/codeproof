use crate::model::ExecutionMode;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The script the container runs (`sh -c CONTAINER_WRAPPER sh COMMAND`):
/// it runs `COMMAND` (as `$1`, never interpolated into the script) with
/// stdin from `/dev/null` and returns its exit status, while a watchdog
/// reads the container's stdin, kept open by CodeProof. When the client
/// goes away, whatever the reason (CodeProof killed with SIGKILL, the
/// client killed on timeout), stdin reaches end-of-file and the watchdog
/// kills every process in the container (`kill -9 -1`), so the container
/// does not outlive its client. Only `sh` builtins are used, so it works
/// with any image that has `sh`.
pub const CONTAINER_WRAPPER: &str = "exec 3<&0; sh -c \"$1\" </dev/null & p=$!; { while read -r _; do :; done; kill -9 -1; } <&3 3<&- & exec 3<&-; wait \"$p\"";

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
            // Stdin stays attached (the runner holds a pipe to it and never
            // writes): it reaches end-of-file when the client dies, which
            // the watchdog in `CONTAINER_WRAPPER` turns into the end of the
            // container.
            "--interactive".to_string(),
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
        ]);
        // Leftovers of a CodeProof that was killed (SIGKILL) are found by
        // these labels: see `sweep_stale_containers`.
        for label in run_labels() {
            args.extend(["--label".to_string(), label]);
        }
        args.extend([
            "--mount".to_string(),
            bind_mount(working_dir, &self.workdir_mount, false)?,
        ]);
        // The repository's git metadata is never writable from the
        // container: hooks, config and refs cannot be planted or rewritten.
        if let Some(git_dir) = git_dir {
            args.extend([
                "--mount".to_string(),
                bind_mount(
                    git_dir,
                    &format!("{}/.git", self.workdir_mount.trim_end_matches('/')),
                    true,
                )?,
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
                args.extend(["--mount".to_string(), bind_mount(p, &target, false)?]);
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
        args.push(CONTAINER_WRAPPER.to_string());
        args.push("sh".to_string());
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
///
/// The copy lives in a directory only its owner can enter (mode `0700` on
/// Unix), whatever the modes inside it, so other users of the host cannot
/// read the repository through it.
#[derive(Debug)]
pub struct IsolatedWorkspace {
    dir: tempfile::TempDir,
    root: PathBuf,
    git_dir: Option<PathBuf>,
    /// Removes the copy if CodeProof is interrupted (see `crate::interrupt`).
    _cleanup: crate::interrupt::Registration,
}

impl IsolatedWorkspace {
    /// Copies `src` into a fresh private temporary directory (under the
    /// system temp dir, `TMPDIR` on Unix). See [`copy_tree_for_isolation`]
    /// for what is copied and how.
    ///
    /// Refuses when the system temp dir lies inside `src`: the copy would
    /// sit in the tree it copies, alongside other runs' copies and every
    /// other temporary file. Set `TMPDIR` outside the repository.
    pub fn copy_of(src: &Path) -> Result<Self> {
        Self::copy_of_in(src, &std::env::temp_dir())
    }

    /// [`Self::copy_of`], making the copy under `parent` instead of the
    /// system temp dir.
    #[doc(hidden)]
    pub fn copy_of_in(src: &Path, parent: &Path) -> Result<Self> {
        if let (Ok(p), Ok(s)) = (
            crate::paths::canonicalize(parent),
            crate::paths::canonicalize(src),
        ) && crate::paths::is_inside(&s, &p)
        {
            anyhow::bail!(
                "Isolated mode copies {} into the temporary directory {}, which is inside it; set TMPDIR to a directory outside the repository",
                src.display(),
                parent.display()
            );
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix("codeproof-isolated-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir_in(parent).with_context(|| {
            format!(
                "Failed to create the isolated-mode workspace directory in {}",
                parent.display()
            )
        })?;
        let root = dir.path().join("workspace");
        let cleanup =
            crate::interrupt::register(crate::interrupt::Cleanup::Tree(dir.path().to_path_buf()));
        // Built before anything is copied, so that every error below drops
        // it, and its `Drop` removes the partial copy, read-only
        // directories included.
        let mut ws = Self {
            dir,
            root,
            git_dir: None,
            _cleanup: cleanup,
        };
        copy_tree_for_isolation(src, &ws.root).with_context(|| {
            format!(
                "Failed to copy {} into the isolated-mode workspace {}",
                src.display(),
                ws.root.display()
            )
        })?;
        ws.git_dir = ws.add_git_mount_point(src).with_context(|| {
            format!(
                "Failed to prepare the .git mount point in {}",
                ws.root.display()
            )
        })?;
        Ok(ws)
    }

    /// The mount point for the original `.git`: created here, as the
    /// invoking user, rather than by the container runtime, as a directory
    /// or an empty file like the original (a worktree's `.git` is a file).
    /// A `.git` that is a symbolic link is copied as a link, like every
    /// other link, and not mounted: mounting it would expose whatever it
    /// points to. Returns the `.git` to mount, if any.
    fn add_git_mount_point(&self, src: &Path) -> Result<Option<PathBuf>> {
        let git = src.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&git) else {
            return Ok(None);
        };
        let at = self.root.join(".git");
        with_owner_write(&self.root, || {
            if meta.file_type().is_symlink() {
                copy_symlink(&git, &at)?;
            } else if meta.is_dir() {
                std::fs::create_dir(&at)?;
            } else {
                std::fs::write(&at, b"")?;
            }
            Ok(())
        })?;
        Ok((!meta.file_type().is_symlink()).then_some(git))
    }

    /// The copy's root: the directory mounted at the container's workdir.
    pub fn path(&self) -> &Path {
        &self.root
    }

    /// The original repository's `.git`, if it has one that is mounted.
    pub fn source_git_dir(&self) -> Option<&Path> {
        self.git_dir.as_deref()
    }
}

/// Runs `f` with owner write access on directory `dir`, restoring its mode
/// afterwards (a faithful copy of a read-only root is read-only).
fn with_owner_write(dir: &Path, f: impl FnOnce() -> Result<()>) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::symlink_metadata(dir)?.permissions().mode();
        if mode & 0o300 == 0o300 {
            return f();
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode | 0o700))?;
        let r = f();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode))?;
        r
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        f()
    }
}

impl Drop for IsolatedWorkspace {
    fn drop(&mut self) {
        // A faithful copy keeps read-only directories read-only, and so might
        // the container; give the owner write access back so the removal of
        // the temporary directory (by `TempDir`, next) does not stop at them.
        // Links are never followed.
        crate::confined::make_tree_removable(self.dir.path());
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
/// On Unix the walk goes through directory descriptors: every directory and
/// file is opened relative to its parent's descriptor with `O_NOFOLLOW`, so
/// a directory or file swapped for a link while the copy runs is never
/// followed (the copy fails instead). Permission bits are copied as
/// `rwxrwxrwx` (set-id bits are dropped).
///
/// The walk is iterative, so the depth of the tree is not bounded by the
/// stack. Anything that cannot be read fails the copy rather than leaving
/// it incomplete.
pub fn copy_tree_for_isolation(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        crate::confined::copy_tree_unix(src, dst)
    }
    #[cfg(not(unix))]
    {
        copy_tree_by_path(src, dst)
    }
}

/// [`copy_tree_for_isolation`] where there are no directory descriptors to
/// walk: by path. Each directory is checked to be a directory (not a link)
/// when it is reached, but a directory swapped for a link while the copy
/// runs can still be read through it.
#[cfg(not(unix))]
fn copy_tree_by_path(src: &Path, dst: &Path) -> Result<()> {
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

pub(crate) fn copy_file_faithfully(from: &Path, to: &Path) -> Result<()> {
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

/// A `--mount` value binding host directory `source` at `target`:
/// `type=bind,source=…,target=…[,readonly]`. Docker and Podman read the
/// value as one CSV record, so a field holding `,` or `"` is quoted (with
/// `"` doubled); `:` needs no quoting, unlike in `-v`, so a temporary
/// directory such as `/tmp/a:b` works. A path holding a line break (or
/// NUL) is refused.
pub fn bind_mount(source: &Path, target: &str, readonly: bool) -> Result<String> {
    let src = source.to_string_lossy();
    if src.contains(['\n', '\r', '\0']) || target.contains(['\n', '\r', '\0']) {
        anyhow::bail!(
            "cannot bind-mount {} into the container: the path contains a line break",
            source.display()
        );
    }
    fn field(f: String) -> String {
        if f.contains([',', '"']) || f.starts_with(' ') {
            format!("\"{}\"", f.replace('"', "\"\""))
        } else {
            f
        }
    }
    let mut v = format!(
        "type=bind,{},{}",
        field(format!("source={src}")),
        field(format!("target={target}"))
    );
    if readonly {
        v.push_str(",readonly");
    }
    Ok(v)
}

/// Label naming the CodeProof process that started a container.
pub const RUN_LABEL: &str = "org.codeproof.run";
/// Label naming the host (and, on Linux, the PID namespace) that started it.
pub const HOST_LABEL: &str = "org.codeproof.host";

/// `<RUN_LABEL>=<pid>` and `<HOST_LABEL>=<host>/<pid namespace>`.
fn run_labels() -> Vec<String> {
    vec![
        format!("{RUN_LABEL}={}", std::process::id()),
        format!("{HOST_LABEL}={}", host_identity()),
    ]
}

/// This host's name and PID namespace: a pid is only meaningful on the
/// host, and in the namespace, it came from.
fn host_identity() -> String {
    #[cfg(unix)]
    let host = {
        let mut buf = [0u8; 256];
        // SAFETY: the buffer is valid for its full length.
        let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        if ok {
            String::from_utf8_lossy(&buf[..end]).into_owned()
        } else {
            String::new()
        }
    };
    #[cfg(not(unix))]
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    let ns = std::fs::read_link("/proc/self/ns/pid")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "-".into());
    let id = format!("{host}/{ns}");
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-._/:[]".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Removes containers left behind by a CodeProof process that no longer
/// exists (it was killed with SIGKILL, so it could not remove them itself).
/// Only containers carrying this host's [`HOST_LABEL`] and named
/// `codeproof-<pid>-…` are considered, and only when process `<pid>` is gone
/// from this host; a container of a live process, of another host, or of
/// another PID namespace is never touched. Runs at most once per process
/// and runtime; failures are ignored (this is housekeeping). Unix only: on
/// other platforms no process is ever considered gone.
pub fn sweep_stale_containers(runtime: ContainerRuntime) {
    static SWEPT: std::sync::Mutex<Vec<ContainerRuntime>> = std::sync::Mutex::new(Vec::new());
    if let Ok(mut done) = SWEPT.lock() {
        if done.contains(&runtime) {
            return;
        }
        done.push(runtime);
    }
    let Ok(out) = Command::new(runtime.binary())
        .args([
            "ps",
            "-a",
            "--filter",
            &format!("label={HOST_LABEL}={}", host_identity()),
            "--format",
            "{{.Names}}",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    for name in stale_container_names(&String::from_utf8_lossy(&out.stdout), process_gone) {
        let _ = Command::new(runtime.binary())
            .args(["rm", "-f", &name])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// The names in `ps_names` (one per line) of CodeProof containers
/// (`codeproof-<pid>-<suffix>`) whose process `gone` says has exited, never
/// this process's own.
pub fn stale_container_names(ps_names: &str, gone: impl Fn(u32) -> bool) -> Vec<String> {
    let me = std::process::id();
    ps_names
        .lines()
        .map(str::trim)
        .filter_map(|n| {
            let rest = n.strip_prefix("codeproof-")?;
            let (pid, suffix) = rest.split_once('-')?;
            let pid: u32 = pid.parse().ok()?;
            (!suffix.is_empty() && pid != me && gone(pid)).then(|| n.to_string())
        })
        .collect()
}

/// Whether process `pid` is gone from this host (in this PID namespace).
/// Unknown counts as alive.
fn process_gone(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        // SAFETY: signal 0 only checks that the process exists.
        let r = unsafe { libc::kill(pid, 0) };
        r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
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

/// Token shapes that providers document: the prefix, the least number of
/// characters after it, and which ones besides letters and digits.
const TOKENS: &[(&str, usize, &str)] = &[
    (concat!("sk", "-"), 20, "_-"),
    (concat!("sk", "_live_"), 16, ""),
    (concat!("sk", "_test_"), 16, ""),
    (concat!("rk", "_live_"), 16, ""),
    (concat!("ghp", "_"), 20, ""),
    (concat!("gho", "_"), 20, ""),
    (concat!("ghu", "_"), 20, ""),
    (concat!("ghs", "_"), 20, "_-."),
    (concat!("ghr", "_"), 20, ""),
    (concat!("github", "_pat_"), 20, "_"),
    (concat!("glpat", "-"), 16, "_-."),
    (concat!("xox", "b-"), 10, "-"),
    (concat!("xox", "p-"), 10, "-"),
    (concat!("xox", "a-"), 10, "-"),
    (concat!("xox", "r-"), 10, "-"),
    (concat!("xox", "s-"), 10, "-"),
    (concat!("xapp", "-"), 10, "-"),
    (concat!("AK", "IA"), 16, ""),
    (concat!("AS", "IA"), 16, ""),
    (concat!("AI", "za"), 30, "_-"),
    (concat!("npm", "_"), 30, ""),
    (concat!("pypi", "-"), 40, "_-"),
    (concat!("hf", "_"), 30, ""),
    (concat!("dop", "_v1_"), 40, ""),
    // A JSON web token.
    (concat!("ey", "J"), 30, "_-."),
];

/// Redacts credentials of well-known shapes from command output, logs and
/// responses: private keys, provider tokens, bearer tokens and passwords in
/// URLs. A secret of no known shape is not recognised.
pub fn redact_secrets(input: &str) -> String {
    let mut out = redact_url_passwords(&redact_pem_private_keys(input));
    out = redact_authorization(&out);
    for (prefix, min, extra) in TOKENS {
        out = redact_prefixed(&out, prefix, *min, extra);
    }
    out
}

/// Whether what is given to this variable, option or header is a secret, by the
/// words of its name: `DB_PASSWORD`, `--api-key`, `accessToken`. Not `AUTHOR`,
/// and not what the words beside it make another thing: `--max-token`,
/// `PASSWORD_FILE`, but `DB_URL_PASSWORD`.
fn names_a_secret(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let words: Vec<&str> = upper.split(['_', '-']).filter(|w| !w.is_empty()).collect();
    let is_in = |list: &str, w: &str| list.split(' ').any(|l| l == w);
    let ends = "PASSWORD PASSWD PASSPHRASE SECRET TOKEN CREDENTIAL APIKEY SECRETKEY ACCESSKEY";
    let of_key = "API APP ACCESS SECRET PRIVATE AUTH ENCRYPTION SIGNING MASTER DEPLOY LICENSE \
                  STRIPE OPENAI JWT STORAGE";
    let is_one = |i: &usize| {
        let (w, is_last) = (words[*i], i + 1 == words.len());
        ends.split(' ')
            .any(|e| w.trim_end_matches('S').ends_with(e))
            || is_in("PASS SSHPASS AUTHORIZATION", w)
            || w == "PWD" && name != "PWD"
            || w == "AUTH" && is_last
            || w == "KEY" && words.iter().any(|w| is_in(of_key, w))
    };
    (0..words.len()).rfind(is_one).is_some_and(|i| {
        let before = i.checked_sub(1).map_or("", |b| words[b]);
        let after = "NO COUNT LIMIT FILE PATH DIR URL TYPE TTL HASHER";
        !is_in("NO MAX MIN NUM", before) && !words[i + 1..].iter().any(|w| is_in(after, w))
    })
}

/// [`redact_secrets`] for a command as it is shown: also what it gives a name
/// that [`names_a_secret`]. That is no more than a name, so it is not done to
/// other texts. What is run, and what a digest or a key is made of, is the
/// command itself.
pub fn redact_command(input: &str) -> String {
    let regex = |p: &str| regex::Regex::new(p).expect("a valid pattern");
    static GIVEN: std::sync::OnceLock<[regex::Regex; 3]> = std::sync::OnceLock::new();
    let [given, value, script] = GIVEN.get_or_init(|| {
        [
            regex(r#"([A-Za-z_][A-Za-z0-9_-]*)(\+?=|["']?:[ \t]*|(?:[ \t]|\\\r?\n)+)"#),
            regex(r#"^(?:\\"[^"\\]*\\"|"(?:[^"\\]|\\.)*"|'[^']*'|\\.|[^\s;&|"'\\)`])+"#),
            regex(r"-[a-z]*c[ \t]+$"),
        ]
    });
    const HIDDEN: &str = "[REDACTED_SECRET]";
    let input = redact_secrets(input);
    let mut out = String::with_capacity(input.len());
    let (mut from, mut at) = (0, 0);
    while let Some(c) = given.captures_at(&input, at) {
        let (name, start) = (c.get(1).expect("a group"), c.get(0).expect("all").end());
        at = start;
        let (before, sign, rest) = (&input[..name.start()], &c[2], &input[start..]);
        let by_colon = sign.contains(':');
        // `--token x`, but not `echo TOKEN x` or `npm run token:refund`.
        let gives = match by_colon {
            true => sign.ends_with([' ', '\t']) || sign.len() > 1 || name.as_str().contains('-'),
            false => sign.ends_with('=') || before.ends_with('-') && !rest.starts_with('-'),
        };
        if !gives || !names_a_secret(name.as_str()) {
            continue;
        }
        // `env "DB_PASSWORD=a b"`, `-H 'X-Api-Key: a'`, but not `sh -c '…'`.
        let around = before.strip_suffix(['"', '\'']);
        let around = around.filter(|b| !script.is_match(b));
        let to = around.and_then(|b| rest.find(&before[b.len()..]));
        let to = to.filter(|n| *n > 0);
        let len = to.or_else(|| Some(value.find(rest)?.end())).unwrap_or(0);
        let whole = &rest[..len];
        let plain = whole.trim_matches(['"', '\'', '\\']);
        let last = plain.rsplit(' ').next().filter(|_| by_colon);
        let var = last.unwrap_or(plain).trim_end_matches('}');
        // `${X:-a}` holds what is taken without `X`.
        let other = var
            .starts_with("${")
            .then(|| var.split_once(['-', '=', '+']));
        let has_other = other
            .flatten()
            .is_some_and(|(_, o)| !o.is_empty() && !o.starts_with('$'));
        let is_put_in = var.starts_with('$')
            && !(has_other || var.contains(['"', '}']) || whole.starts_with('\''))
            || plain.len() > 2 && plain.starts_with('%') && plain.ends_with('%');
        // `TOKENS=20` counts them.
        let is_number = plain.bytes().all(|b| b.is_ascii_digit());
        let says_nothing = plain.len() < 2
            || matches!(plain, "true" | "false" | "yes" | "no" | "on" | "off")
            || is_number && name.as_str().ends_with(['s', 'S']);
        if !is_put_in && !says_nothing && !plain.ends_with(HIDDEN) {
            out.push_str(&input[from..start]);
            out.push_str(HIDDEN);
            from = start + len;
            at = from;
        }
    }
    out.push_str(&input[from..]);
    out
}

/// The value of a header that carries a credential, with the scheme before
/// it kept (`Authorization: Basic …`), and a bearer token anywhere.
fn redact_authorization(input: &str) -> String {
    static HEADER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r#"(?i)\b((?:proxy-)?authorization|x-api-key|api-key|x-auth-token|x-access-token|private-token)(["']?[ \t]*[:=][ \t]*["']?)(?:([a-z][a-z0-9-]*)([ \t]+))?([a-z0-9._~+/=-]{8,})"#,
        )
        .expect("a valid pattern")
    });
    static BEARER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(bearer[ \t]+)([a-z0-9._~+/=-]{16,})").expect("a valid pattern")
    });
    static BASIC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(basic[ \t]+)([a-z0-9+/]{8,}={0,2})").expect("a valid pattern")
    });
    // `Bearer authentication-required` is a sentence, not a token.
    let words = |t: &str| {
        t.chars()
            .all(|c| c.is_ascii_lowercase() || matches!(c, '-' | '_' | '.'))
    };
    let out = HEADER.replace_all(input, |c: &regex::Captures| {
        if words(&c[5]) {
            return c[0].to_string();
        }
        let of = |i: usize| c.get(i).map_or("", |m| m.as_str());
        format!("{}{}{}{}[REDACTED_SECRET]", &c[1], &c[2], of(3), of(4))
    });
    let out = BEARER.replace_all(&out, |c: &regex::Captures| {
        if words(&c[2]) {
            c[0].to_string()
        } else {
            format!("{}[REDACTED_SECRET]", &c[1])
        }
    });
    // Only what decodes to `user:password` is one, in any sentence.
    BASIC
        .replace_all(&out, |c: &regex::Captures| {
            let pair = crate::accept::attest::base64_decode(&c[2])
                .and_then(|b| String::from_utf8(b).ok())
                .is_some_and(|t| t.contains(':') && !t.chars().any(char::is_control));
            if pair {
                format!("{}[REDACTED_SECRET]", &c[1])
            } else {
                c[0].to_string()
            }
        })
        .into_owned()
}

/// `scheme://user:password@host`: the password.
fn redact_url_passwords(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(i) = rest.find("://") {
        let (before, after) = rest.split_at(i + 3);
        out.push_str(before);
        rest = after;
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '<' | '>'))
            .unwrap_or(after.len());
        if let Some(at) = after[..end].rfind('@')
            && let Some(colon) = after[..at].find(':')
            && colon + 1 < at
        {
            out.push_str(&after[..=colon]);
            out.push_str("[REDACTED_SECRET]");
            rest = &after[at..];
        }
    }
    out.push_str(rest);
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
        // A label is a few words. Looking no further keeps this linear.
        let header_end = after
            .char_indices()
            .take_while(|(i, c)| *c != '\n' && *i < 128)
            .last()
            .map_or(0, |(i, c)| i + c.len_utf8());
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

/// Replaces each `prefix` followed by at least `min_tail` characters that are
/// letters, digits or in `extra`, and those characters, by a marker. A prefix in the middle of a word is not one.
fn redact_prefixed(input: &str, prefix: &str, min_tail: usize, extra: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut inside_word = false;
    while let Some(i) = rest.find(prefix) {
        let before = rest[..i].chars().next_back();
        inside_word = before.map_or(inside_word, |c| c.is_ascii_alphanumeric());
        let tail = &rest[i + prefix.len()..];
        // Not measured inside a word: output that repeats a prefix would be
        // read again from each one to its end.
        let len = if inside_word {
            0
        } else {
            tail.find(|c: char| !(c.is_ascii_alphanumeric() || extra.contains(c)))
                .unwrap_or(tail.len())
        };
        out.push_str(&rest[..i]);
        if len >= min_tail {
            out.push_str("[REDACTED_SECRET]");
            rest = &tail[len..];
        } else {
            out.push_str(prefix);
            rest = tail;
        }
        inside_word = prefix.ends_with(|c: char| c.is_ascii_alphanumeric());
    }
    out.push_str(rest);
    out
}
