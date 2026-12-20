use crate::model::ExecutionMode;
use anyhow::{Context, Result};
use std::path::Path;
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
    pub fn build_run_args(
        &self,
        container_name: &str,
        command: &str,
        working_dir: &Path,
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
        let git_dir = working_dir.join(".git");
        if git_dir.exists() {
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
        for (k, p) in extra_env {
            let val = if let Ok(rel) = p.strip_prefix(working_dir) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if rel_str.is_empty() {
                    mount_base.to_string()
                } else {
                    format!("{mount_base}/{rel_str}")
                }
            } else {
                p.to_string_lossy().into_owned()
            };
            args.push("-e".to_string());
            args.push(format!("{k}={val}"));
        }

        // `--` ends option parsing so nothing after it can be read as a `run` flag.
        args.push("--".to_string());
        args.push(self.image.clone());
        args.push("sh".to_string());
        args.push("-c".to_string());
        args.push(command.to_string());

        Ok(args)
    }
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
