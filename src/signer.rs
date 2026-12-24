//! Where a signing key lives (v0.33).
//!
//! Every option that takes a private key (`--sign-key`, `attest sign
//! --key`, `audit checkpoint --sign-key`, ...) accepts one of:
//!
//! - a path to an Ed25519 private key PEM (as before);
//! - `pkcs11:<RFC 7512 URI>`: a key held in an HSM or token, used through
//!   OpenSSL's PKCS#11 provider, so the private key never leaves the
//!   device. The provider, module and PIN come from the operator's OpenSSL
//!   configuration (`OPENSSL_CONF`), not from CodeProof;
//! - `command:<program>`: an external signer, for cloud KMS or anything
//!   else. CodeProof runs `<program> public-key` and expects the Ed25519
//!   public key PEM on stdout, then `<program> sign` with the message on
//!   stdin and expects the signature on stdout, hex-encoded.
//!
//! A signature from a device or a command is verified against its public
//! key before it is used, so a misbehaving signer is refused rather than
//! producing records that fail later. These references are read only from
//! the command line: no repository file or API request can name a signer.

use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long an external signer may take for one operation.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// The time limit for one signer call: 60 s, or
/// `CODEPROOF_SIGNER_TIMEOUT_SECS` (1 to 3600).
fn command_timeout() -> Duration {
    std::env::var("CODEPROOF_SIGNER_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(COMMAND_TIMEOUT, |v| Duration::from_secs(v.clamp(1, 3600)))
}
/// Most output read from an external signer.
const MAX_OUTPUT: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignerRef {
    /// An Ed25519 private key PEM file.
    File(PathBuf),
    /// A PKCS#11 URI (`pkcs11:token=...;object=...`).
    Pkcs11(String),
    /// An external signing program.
    Command(PathBuf),
}

impl SignerRef {
    pub fn parse(key: &Path) -> Result<Self> {
        let s = key.to_string_lossy();
        if let Some(rest) = s.strip_prefix("command:") {
            if rest.trim().is_empty() {
                bail!("`command:` needs a program path");
            }
            if !Path::new(rest).is_absolute() {
                bail!(
                    "`command:{rest}` must name the program by absolute path, so it is not looked up on PATH"
                );
            }
            return Ok(Self::Command(PathBuf::from(rest)));
        }
        if s.starts_with("pkcs11:") {
            if s.len() == "pkcs11:".len() {
                bail!("`pkcs11:` needs a URI naming the key (pkcs11:token=...;object=...)");
            }
            return Ok(Self::Pkcs11(s.into_owned()));
        }
        Ok(Self::File(key.to_path_buf()))
    }

    /// Whether this names a key outside the filesystem.
    pub fn is_external(&self) -> bool {
        !matches!(self, Self::File(_))
    }

    /// The Ed25519 public key PEM.
    pub fn public_key_pem(&self) -> Result<Vec<u8>> {
        match self {
            Self::File(p) => {
                if !p.exists() {
                    bail!("Signing private key not found: {}", p.display());
                }
                refuse_replaceable_key(p)?;
                openssl_pubout(p.as_os_str(), &p.display().to_string())
            }
            Self::Pkcs11(uri) => openssl_pubout(std::ffi::OsStr::new(uri), uri),
            Self::Command(prog) => {
                let out = run_signer(prog, "public-key", None)?;
                if !String::from_utf8_lossy(&out).contains("BEGIN PUBLIC KEY") {
                    bail!(
                        "signer {} `public-key` did not print a public key PEM",
                        prog.display()
                    );
                }
                Ok(out)
            }
        }
    }

    /// Signs `message`; returns `(key_id, raw signature bytes)`.
    pub fn sign(&self, message: &[u8]) -> Result<(String, Vec<u8>)> {
        let pem = self.public_key_pem()?;
        let key_id = crate::artifact::compute_public_key_id(&pem);
        let sig = match self {
            Self::File(p) => openssl_sign(p.as_os_str(), message)?,
            Self::Pkcs11(uri) => openssl_sign(std::ffi::OsStr::new(uri), message)?,
            Self::Command(prog) => {
                let out = run_signer(prog, "sign", Some(message))?;
                let text = String::from_utf8_lossy(&out);
                hex::decode(text.trim()).with_context(|| {
                    format!(
                        "signer {} `sign` did not print a hex signature",
                        prog.display()
                    )
                })?
            }
        };
        if self.is_external() && !verify_with_pem(message, &sig, &pem)? {
            bail!(
                "the signature from {} does not verify against its own public key: refusing to use it",
                self.describe()
            );
        }
        Ok((key_id, sig))
    }

    pub fn describe(&self) -> String {
        match self {
            Self::File(p) => p.display().to_string(),
            Self::Pkcs11(uri) => uri.clone(),
            Self::Command(p) => format!("command:{}", p.display()),
        }
    }
}

fn openssl_pubout(key: &std::ffi::OsStr, what: &str) -> Result<Vec<u8>> {
    let out = Command::new("openssl")
        .args(["pkey", "-in"])
        .arg(key)
        .arg("-pubout")
        .output()
        .context("Failed to derive Ed25519 public key via `openssl pkey`")?;
    if !out.status.success() {
        bail!(
            "Failed to read Ed25519 private key {what}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

fn openssl_sign(key: &std::ffi::OsStr, message: &[u8]) -> Result<Vec<u8>> {
    let mut msg_file = tempfile::NamedTempFile::new()?;
    msg_file.write_all(message)?;
    msg_file.flush()?;
    let sig_file = tempfile::NamedTempFile::new()?;
    let out = Command::new("openssl")
        .args(["pkeyutl", "-sign", "-inkey"])
        .arg(key)
        .args(["-rawin", "-in"])
        .arg(msg_file.path())
        .arg("-out")
        .arg(sig_file.path())
        .output()
        .context("Failed to run `openssl pkeyutl -sign`")?;
    if !out.status.success() {
        bail!(
            "Ed25519 signing failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(std::fs::read(sig_file.path())?)
}

fn verify_with_pem(message: &[u8], sig: &[u8], pem: &[u8]) -> Result<bool> {
    let mut key_file = tempfile::NamedTempFile::new()?;
    key_file.write_all(pem)?;
    key_file.flush()?;
    let id = crate::artifact::compute_public_key_id(pem);
    crate::artifact::verify_message_ed25519(message, &id, &hex::encode(sig), key_file.path())
}

/// Spawns `cmd`, retrying briefly while the program is "text file busy".
///
/// On Linux a script that was just written can be refused with `ETXTBSY`
/// for a moment: another thread's fork inherited the writer's descriptor
/// and holds it until that child execs. The window is short, so a few
/// retries over about a second cover it; any other error is returned at
/// once.
///
/// Stopped too if CodeProof is interrupted: see `crate::interrupt`.
fn spawn_retrying_busy(cmd: &mut Command) -> std::io::Result<Spawned> {
    #[cfg(unix)]
    let spawn = crate::interrupt::spawn_group;
    #[cfg(not(unix))]
    let spawn = |cmd: &mut Command| cmd.spawn().map(|child| (child, ()));
    let mut wait = std::time::Duration::from_millis(5);
    for _ in 0..8 {
        match spawn(cmd) {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            other => return other,
        }
    }
    spawn(cmd)
}

#[cfg(unix)]
type Spawned = (std::process::Child, crate::interrupt::Registration);
#[cfg(not(unix))]
type Spawned = (std::process::Child, ());

/// Runs `prog op`, feeding `input` on stdin; bounded in time and output.
fn run_signer(prog: &Path, op: &str, input: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut cmd = Command::new(prog);
    cmd.arg(op)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Its own process group, so a timeout also stops anything it started.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let (mut child, _registration) = spawn_retrying_busy(&mut cmd)
        .with_context(|| format!("Failed to run signer {}", prog.display()))?;
    let pid = child.id();
    let kill_group = || {
        #[cfg(unix)]
        // SAFETY: signals the process group this function created.
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
        #[cfg(not(unix))]
        let _ = pid;
    };
    let mut stdin = child.stdin.take();
    let data = input.unwrap_or_default().to_vec();
    let writer = std::thread::spawn(move || {
        if let Some(s) = stdin.as_mut() {
            let _ = s.write_all(&data);
        }
        drop(stdin);
    });
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stdout {
            let _ = s.take(MAX_OUTPUT).read_to_end(&mut buf);
        }
        buf
    });
    let stderr = child.stderr.take();
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stderr {
            let _ = s.take(MAX_OUTPUT).read_to_end(&mut buf);
        }
        buf
    });
    let start = Instant::now();
    let limit = command_timeout();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if start.elapsed() > limit {
            kill_group();
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "signer {} `{op}` did not finish within {} s",
                prog.display(),
                limit.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // Interrupted: the cleanup killed it and ends the process.
    crate::interrupt::park_if_interrupted();
    // A program that exits while something it started keeps the pipes
    // open must not hold us past the deadline.
    while !(reader.is_finished() && err_reader.is_finished()) {
        if start.elapsed() > limit {
            kill_group();
            bail!(
                "signer {} `{op}` left a process holding its output open past {} s",
                prog.display(),
                limit.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = writer.join();
    let out = reader.join().unwrap_or_default();
    let err = err_reader.join().unwrap_or_default();
    if !status.success() {
        bail!(
            "signer {} `{op}` failed ({status}): {}",
            prog.display(),
            crate::term::sanitize(String::from_utf8_lossy(&err).trim())
        );
    }
    Ok(out)
}

/// A signing key that another user can write could be swapped for theirs, so
/// CodeProof would sign with a key it does not control. Like OpenSSH, refuse
/// (on Unix) a key that:
///
/// - is group- or world-writable;
/// - is owned by another user (other than root), who could change it;
/// - sits in a directory that is group- or world-writable without the sticky
///   bit, where another user could replace the file itself.
///
/// The check reads the key's metadata once, following links like the read
/// that follows; a key swapped between the two is outside what it covers.
fn refuse_replaceable_key(p: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta =
            std::fs::metadata(p).with_context(|| format!("Failed to read {}", p.display()))?;
        let mode = meta.permissions().mode();
        if mode & 0o022 != 0 {
            bail!(
                "signing key {} is writable by other users (mode {:04o}); run `chmod 600` on it",
                p.display(),
                mode & 0o7777
            );
        }
        // SAFETY: geteuid has no preconditions and cannot fail.
        let me = unsafe { libc::geteuid() };
        if meta.uid() != me && meta.uid() != 0 {
            bail!(
                "signing key {} is owned by another user (uid {}), who could replace it; use a key you own",
                p.display(),
                meta.uid()
            );
        }
        let real = std::fs::canonicalize(p)
            .with_context(|| format!("Failed to resolve {}", p.display()))?;
        if let Some(dir) = real.parent() {
            let dm = std::fs::metadata(dir)
                .with_context(|| format!("Failed to read {}", dir.display()))?;
            let dmode = dm.permissions().mode();
            if dmode & 0o022 != 0 && dmode & 0o1000 == 0 {
                bail!(
                    "signing key {} is in {}, which other users can write (mode {:04o}) and so could replace the key; move it to a directory only you can write",
                    p.display(),
                    dir.display(),
                    dmode & 0o7777
                );
            }
        }
    }
    #[cfg(not(unix))]
    let _ = p;
    Ok(())
}
