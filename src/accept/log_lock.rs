//! The lock that serialises writers of a transparency log.
//!
//! The operating system holds the lock, on `<log>.lock`, and gives it up
//! when the writer ends, however it ends. The file also names its writer
//! and is removed afterwards, because that is all that releases up to
//! 1.0.0-rc.7 look at: for them the lock is held while the file is there.

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a file that names no writer, or that cannot be opened, is given
/// to become one that can be judged.
const SETTLE: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(20);
/// The fifth word of a lock file whose writer holds a lock of the system.
const BY_SYSTEM: &str = "os-lock";

/// How long a writer waits, in all: 30 s, or `CODEPROOF_LOG_LOCK_WAIT_SECS`
/// (0 to 3600).
pub(super) struct Patience {
    start: Instant,
    wait: Duration,
}

impl Patience {
    pub(super) fn new() -> Self {
        let secs = std::env::var("CODEPROOF_LOG_LOCK_WAIT_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map_or(30, |v| v.min(3600));
        Self {
            start: Instant::now(),
            wait: Duration::from_secs(secs),
        }
    }

    pub(super) fn left(&self) -> Duration {
        self.wait.saturating_sub(self.start.elapsed())
    }
}

/// An exclusive lock on a log, so two writers cannot both link to the same
/// head and fork the chain. Released when dropped.
pub(super) struct Lock {
    path: PathBuf,
    file: LockFile,
}

struct LockFile {
    file: File,
    /// Not so for one that another user left behind.
    writable: bool,
}

impl Lock {
    pub(super) fn acquire(log: &Path, patience: &Patience) -> Result<Self> {
        let path = lock_path(log);
        let me = Me::new();
        let mut unsettled: Option<Instant> = None;
        loop {
            let holder = match try_open(&path, &me) {
                Ok(Some(file)) => match judge(&path, file, &me)? {
                    Found::Free(file) => return Ok(Self { path, file }),
                    Found::Again => continue,
                    Found::Unnamed(file) => {
                        if unsettled.get_or_insert_with(Instant::now).elapsed() > SETTLE {
                            match claim(&path, file, &me) {
                                Some(file) => return Ok(Self { path, file }),
                                None => continue,
                            }
                        }
                        String::new()
                    }
                    Found::Held(holder) => {
                        unsettled = None;
                        holder
                    }
                },
                // Another writer has it, or has just removed it.
                Ok(None) => match std::fs::read_to_string(&path) {
                    // Others that wait lock a file that names nobody, too,
                    // to look at it: that settles nothing.
                    Ok(text) if text.is_empty() => text,
                    Ok(text) => {
                        unsettled = None;
                        text
                    }
                    Err(e) => {
                        if e.kind() == ErrorKind::NotFound {
                            unsettled = None;
                        }
                        String::new()
                    }
                },
                // Windows says this of a file that is being removed, too.
                Err(e)
                    if cfg!(windows)
                        && e.kind() == ErrorKind::PermissionDenied
                        && unsettled.get_or_insert_with(Instant::now).elapsed() < SETTLE =>
                {
                    String::new()
                }
                Err(e) => return Err(e).with_context(|| format!("cannot lock {}", log.display())),
            };
            if patience.left().is_zero() {
                bail!(
                    "{} is locked by another writer ({}); if that writer is gone and was on another host, remove {} by hand",
                    log.display(),
                    crate::term::sanitize(holder.trim()),
                    path.display()
                );
            }
            std::thread::sleep(PAUSE);
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Still locked: whoever opened this file meanwhile sees, once it has
        // the lock, that the file is no longer the one at the path.
        if is_at(&self.path, &self.file.file) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// `<log>.lock`. Writers that reach one log through a link and by its own
/// name must meet at the same lock.
fn lock_path(log: &Path) -> PathBuf {
    let linked = std::fs::symlink_metadata(log).is_ok_and(|m| m.file_type().is_symlink());
    let real = if linked {
        std::fs::canonicalize(log).unwrap_or_else(|_| log.to_path_buf())
    } else {
        log.to_path_buf()
    };
    let mut name = real.into_os_string();
    name.push(".lock");
    PathBuf::from(name)
}

enum Found {
    /// Locked by this process now.
    Free(LockFile),
    /// The file was replaced or removed meanwhile.
    Again,
    /// Locked, but the file names nobody: a release up to 1.0.0-rc.7 is
    /// about to write its name, or a writer died before it had.
    Unnamed(LockFile),
    /// Held by a writer that takes no lock of the system.
    Held(String),
}

/// Opens the lock file, or makes it, and locks it. `None` if another writer
/// holds it.
fn try_open(path: &Path, me: &Me) -> std::io::Result<Option<LockFile>> {
    let (file, writable) = match options().write(true).create_new(true).open(path) {
        Ok(mut f) => {
            let _ = f.write_all(me.line.as_bytes());
            (f, true)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            match std::fs::symlink_metadata(path) {
                Ok(m) if !m.is_file() => {
                    return Err(std::io::Error::other(format!(
                        "{} is not a regular file",
                        path.display()
                    )));
                }
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
                _ => {}
            }
            let opened = match options().write(true).open(path) {
                // Left behind by another user: enough to lock it.
                Err(e) if cfg!(unix) && e.kind() == ErrorKind::PermissionDenied => {
                    options().open(path).map(|f| (f, false))
                }
                other => other.map(|f| (f, true)),
            };
            match opened {
                Ok(opened) => opened,
                Err(e) if e.kind() == ErrorKind::NotFound || in_use(&e) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        Err(e) if in_use(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    match system_lock(&file) {
        Ok(()) => Ok(Some(LockFile { file, writable })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Whether the lock file that this process has just locked is free.
fn judge(path: &Path, mut lock: LockFile, me: &Me) -> Result<Found> {
    let file = &mut lock.file;
    if !is_at(path, file) {
        return Ok(Found::Again);
    }
    let mut text = Vec::new();
    let read = file
        .rewind()
        .and_then(|()| file.take(4096).read_to_end(&mut text));
    read.with_context(|| format!("cannot read {}", path.display()))?;
    let text = String::from_utf8_lossy(&text).into_owned();
    if text == me.line {
        return Ok(Found::Free(lock));
    }
    if text.trim().is_empty() {
        return Ok(Found::Unnamed(lock));
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let [pid, host, _, namespace, rest @ ..] = &words[..] else {
        return Ok(Found::Held(text));
    };
    let Ok(pid) = pid.parse::<u32>() else {
        return Ok(Found::Held(text));
    };
    // The lock of one system says nothing about a writer on another one.
    if *host != me.host {
        return Ok(Found::Held(text));
    }
    if rest.first() != Some(&BY_SYSTEM) {
        // Written by a release up to 1.0.0-rc.7: only its process tells.
        let comparable =
            *namespace == me.namespace && (me.namespace != "-" || !cfg!(target_os = "linux"));
        if !comparable || !process_gone(pid) {
            return Ok(Found::Held(text));
        }
        eprintln!(
            "taking over {}: its writer (pid {pid} on {}) is gone",
            path.display(),
            me.host
        );
    }
    Ok(claim(path, lock, me).map_or(Found::Again, Found::Free))
}

/// Puts this writer's name into a lock file it has locked. One that it may
/// not write is removed instead, to be made anew.
fn claim(path: &Path, mut lock: LockFile, me: &Me) -> Option<LockFile> {
    if !lock.writable {
        return std::fs::remove_file(path).is_err().then_some(lock);
    }
    // Only older releases need the name: the lock holds without it.
    let f = &mut lock.file;
    let _ = f
        .set_len(0)
        .and_then(|()| f.rewind())
        .and_then(|()| f.write_all(me.line.as_bytes()));
    Some(lock)
}

/// This writer, as the lock file names it.
struct Me {
    line: String,
    host: String,
    namespace: String,
}

impl Me {
    fn new() -> Self {
        // One word: the file is read word by word.
        let host = host_name().replace(char::is_whitespace, "_");
        let namespace = pid_namespace();
        // The thread tells two writers of one process apart.
        let line = format!(
            "{} {host} {} {namespace} {BY_SYSTEM} {:?}\n",
            std::process::id(),
            Timestamp::now(),
            std::thread::current().id(),
        );
        Self {
            line,
            host,
            namespace,
        }
    }
}

fn host_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|h| h.trim().to_string())
        })
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown-host".into())
}

/// This process's PID namespace (Linux), so a pid is compared only with
/// pids from the same namespace: containers can share a host name.
fn pid_namespace() -> String {
    std::fs::read_link("/proc/self/ns/pid")
        .map(|p| p.to_string_lossy().replace(char::is_whitespace, ""))
        .unwrap_or_else(|_| "-".into())
}

/// Whether process `pid` on this host is gone. Unknown counts as alive.
fn process_gone(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // Zero and what wraps to a negative number name process groups.
        let Some(pid) = libc::pid_t::try_from(pid).ok().filter(|p| *p > 0) else {
            return false;
        };
        // SAFETY: signal 0 checks existence without sending anything.
        let r = unsafe { libc::kill(pid, 0) };
        r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn options() -> OpenOptions {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    // On Windows the open file is the lock: nobody else can open it, and
    // only its name can be removed (FILE_SHARE_DELETE).
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(4);
    }
    o
}

/// ERROR_SHARING_VIOLATION: another writer has the file open.
fn in_use(e: &std::io::Error) -> bool {
    cfg!(windows) && e.raw_os_error() == Some(32)
}

fn system_lock(file: &File) -> std::result::Result<(), std::fs::TryLockError> {
    #[cfg(unix)]
    return file.try_lock();
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(())
    }
}

/// Whether `file` is still the one at `path`. On Windows nobody else can
/// have opened it, so it can only be this writer's own.
fn is_at(path: &Path, file: &File) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::symlink_metadata(path), file.metadata()) {
            (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, file);
        true
    }
}
