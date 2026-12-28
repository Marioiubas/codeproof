//! The lock that serialises writers of a transparency log.
//!
//! The operating system holds the lock, on `<log>.lock`, and gives it up
//! when the writer ends, however it ends. The file also names its writer
//! and is removed afterwards, because that is all that releases up to
//! 1.0.0-rc.7 look at: for them the lock is held while the file is there.
//!
//! A file that says nothing, and that nobody holds, is free after a wait
//! ([`unsaid`]). Any other text is somebody's, and stays.

use crate::output::same_file;
use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// How long a file that names no writer, or that cannot be opened, is given
/// to become one that can be judged.
const SETTLE: Duration = Duration::from_secs(5);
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
    /// Under another name (a hard link, a file mounted on its own) the log
    /// has another lock file, so it is locked itself, too.
    _log: Option<File>,
    _names: Vec<Name>,
}

/// The lock file of one name of the log.
struct Name {
    path: PathBuf,
    file: LockFile,
}

struct LockFile {
    file: File,
    /// Not so for one that another user left behind.
    writable: bool,
    /// This writer has just made it.
    made: bool,
}

impl Lock {
    pub(super) fn acquire(log: &Path, patience: &Patience) -> Result<Self> {
        let me = Me::new();
        // Writers that reach one log through a link and by its own name must
        // meet, and older releases go by the name they are given. Always
        // along the links, or two writers could wait for each other.
        let there = match std::fs::metadata(log) {
            Ok(_) => true,
            Err(e) if e.kind() == ErrorKind::NotFound => false,
            Err(e) => {
                return Err(e).with_context(|| format!("Failed to open {}", log.display()));
            }
        };
        let mut names = vec![Name::acquire(log, &me, patience)?];
        for name in links_from(log) {
            match Name::acquire(&name, &me, patience) {
                Ok(name) => names.push(name),
                // No file can be made next to the log: the lock on the log itself
                // will do, and it is taken below. codeproof:ignore[swallowed_error]
                Err(e) if there && locks_logs(log) && not_allowed(&e) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Self {
            _log: lock_itself(log, patience)?,
            _names: names,
        })
    }
}

impl Name {
    fn acquire(log: &Path, me: &Me, patience: &Patience) -> Result<Self> {
        let path = lock_file(log);
        // Since when this very file has named nobody.
        let mut unnamed: Option<(SystemTime, Instant)> = None;
        let mut denied: Option<Instant> = None;
        let mut again = 0;
        loop {
            let unsaid_since = std::fs::symlink_metadata(&path)
                .ok()
                .filter(|m| {
                    m.is_file() && (m.len() == 0 || m.len() <= 4096 && unsaid_at(&path, me))
                })
                .and_then(|m| m.modified().ok());
            unnamed = match (unsaid_since, unnamed) {
                (Some(now), Some((then, since))) if now == then => Some((then, since)),
                (Some(now), _) => Some((now, Instant::now())),
                (None, _) => None,
            };
            let settled = unnamed.is_some_and(|(_, since)| since.elapsed() > SETTLE);
            let holder = match try_open(&path, me, settled) {
                Ok(Some(file)) => match judge(&path, file, me, settled)? {
                    Found::Free(file) => return Ok(Self { path, file }),
                    Found::Again if again < 100 => {
                        again += 1;
                        continue;
                    }
                    Found::Again => String::new(),
                    Found::Held(holder) => holder,
                },
                // Another writer has it, or has just removed it.
                Ok(None) => {
                    denied = None;
                    match std::fs::read_to_string(&path) {
                        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                            "this user may not read who that is".into()
                        }
                        text => text.unwrap_or_default(),
                    }
                }
                // Windows says this of a file that is being removed, too.
                Err(e)
                    if cfg!(windows)
                        && e.kind() == ErrorKind::PermissionDenied
                        && denied.get_or_insert_with(Instant::now).elapsed() < SETTLE =>
                {
                    String::new()
                }
                Err(e) => return Err(e).with_context(|| format!("cannot lock {}", log.display())),
            };
            if patience.left().is_zero() {
                let says = crate::term::sanitize(holder.trim_matches(['\0', ' ', '\n', '\r']));
                let freed = unsaid(&holder, me);
                if freed || says.split_whitespace().nth(1).is_none() {
                    let says = match (says.is_empty(), holder.trim_end_matches('\0')) {
                        (false, _) => says,
                        (_, "") if holder.is_empty() => "it is empty".into(),
                        (_, "") => "it holds NUL bytes only".into(),
                        _ => "it holds white space only".into(),
                    };
                    let wait = if freed {
                        format!(
                            "wait longer (CODEPROOF_LOG_LOCK_WAIT_SECS, more than {}) or ",
                            SETTLE.as_secs()
                        )
                    } else {
                        String::new()
                    };
                    bail!(
                        "{} is locked by another writer: {} is there and does not name it ({says}). If no writer is at work, {wait}remove that file by hand",
                        log.display(),
                        path.display(),
                    );
                }
                bail!(
                    "{} is locked by another writer ({says}); if that writer is gone and was on another host, remove {} by hand",
                    log.display(),
                    path.display()
                );
            }
            std::thread::sleep(PAUSE);
        }
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        // Still locked: whoever opened this file meanwhile sees, once it has
        // the lock, that the file is no longer the one at the path.
        if is_at(&self.path, &self.file.file) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The paths that a log leads to when it is a link, one by one, also when
/// nothing is there yet.
fn links_from(log: &Path) -> Vec<PathBuf> {
    let mut names: Vec<PathBuf> = Vec::new();
    let mut path = log;
    // As many as Linux follows.
    while names.len() < 40
        && let Ok(target) = std::fs::read_link(path)
    {
        names.push(match path.parent() {
            Some(dir) => dir.join(target),
            None => target,
        });
        path = &names[names.len() - 1];
    }
    names
}

fn lock_file(log: &Path) -> PathBuf {
    let mut path = log.as_os_str().to_owned();
    path.push(".lock");
    PathBuf::from(path)
}

/// Whether writing `out` would replace the log or a lock file of any of its
/// names. The file system tells, which knows what names it takes for one:
/// where nothing is yet, a file is made for the question and removed.
/// Directories that `out` needs are made, and stay.
pub(super) fn is_file_of(log: &Path, out: &Path) -> std::io::Result<bool> {
    let taken = |p: &Path| {
        // Anew each time: links can be followed once directories are there.
        let mut files = links_from(log);
        files.push(log.to_path_buf());
        files.extend(files.clone().iter().map(|name| lock_file(name)));
        files.iter().any(|f| same_name(f, p) || same_file(f, p))
    };
    if taken(out) {
        return Ok(true);
    }
    let mut above: Vec<&Path> = out.ancestors().skip(1).collect();
    above.reverse();
    for dir in above {
        if dir.as_os_str().is_empty() || dir.exists() {
            continue;
        }
        match std::fs::create_dir(dir) {
            // Another gate was faster.
            Err(_) if dir.is_dir() => continue,
            made => made?,
        }
        if taken(dir) {
            std::fs::remove_dir(dir)?;
            return Ok(true);
        }
    }
    if taken(out) {
        return Ok(true);
    }
    // What a link in the repository leads to is not written, the link is
    // replaced.
    let there = std::fs::metadata(out).map_or_else(|e| e.kind() != ErrorKind::NotFound, |_| true);
    let links = links_from(out);
    if there || !links.is_empty() && crate::output::is_in_checkout(out) {
        return Ok(false);
    }
    let end = links.last().map_or(out, |p| p.as_path());
    match OpenOptions::new().write(true).create_new(true).open(end) {
        Ok(file) => {
            let answer = taken(end);
            // Not what another gate has put in its place meanwhile.
            let empty = std::fs::symlink_metadata(end).is_ok_and(|m| m.len() == 0);
            if empty && is_at(end, &file) {
                drop(file);
                match std::fs::remove_file(end) {
                    // Another gate has removed it.
                    Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            Ok(answer)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(taken(end)),
        Err(e) => Err(e),
    }
}

/// Whether two paths are the same name in the same directory.
fn same_name(a: &Path, b: &Path) -> bool {
    a.file_name().is_some() && a.file_name() == b.file_name() && same_file(parent(a), parent(b))
}

fn parent(p: &Path) -> &Path {
    match p.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

/// An error if the directory that `path` is in is not there.
pub(super) fn directory(path: &Path) -> std::io::Result<()> {
    std::fs::metadata(parent(path)).map(|_| ())
}

fn not_allowed(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>().is_some_and(|e| {
        matches!(
            e.kind(),
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
        )
    })
}

/// Whether the log itself is locked. On Windows, and on SMB file systems,
/// such a lock would keep its readers out.
fn locks_logs(log: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(log.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `path` ends with a zero byte, and `fs` is only read once
        // the call has filled it in.
        let kind = unsafe {
            let mut fs = std::mem::MaybeUninit::<libc::statfs>::zeroed();
            if libc::statfs(path.as_ptr(), fs.as_mut_ptr()) != 0 {
                return false;
            }
            fs.assume_init().f_type as u32
        };
        // smbfs, cifs, smb2
        !matches!(kind, 0x517B | 0xFF53_4D42 | 0xFE53_4D42)
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(log.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: as above.
        let kind = unsafe {
            let mut fs = std::mem::MaybeUninit::<libc::statfs>::zeroed();
            if libc::statfs(path.as_ptr(), fs.as_mut_ptr()) != 0 {
                return false;
            }
            fs.assume_init().f_fstypename
        };
        !kind.iter().map(|c| *c as u8).take(5).eq(*b"smbfs")
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = log;
        cfg!(unix)
    }
}

/// Locks the log, if it is there and can be.
fn lock_itself(log: &Path, patience: &Patience) -> Result<Option<File>> {
    if !std::fs::metadata(log).is_ok_and(|m| m.is_file()) || !locks_logs(log) {
        return Ok(None);
    }
    let file = OpenOptions::new()
        .append(true)
        .open(log)
        .with_context(|| format!("Failed to open {}", log.display()))?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if patience.left().is_zero() => {
                bail!(
                    "{} is locked by another writer, which reaches it by another name, or by a program that holds it for this one (`flock`)",
                    log.display()
                )
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(PAUSE),
            Err(TryLockError::Error(e)) => {
                return Err(e).with_context(|| format!("cannot lock {}", log.display()));
            }
        }
    }
}

enum Found {
    /// Locked by this process now.
    Free(LockFile),
    /// The file was replaced or removed meanwhile.
    Again,
    /// Held by a writer that takes no lock of the system, as far as the file
    /// tells.
    Held(String),
}

/// Opens the lock file, or makes it, and locks it. `None` if another writer
/// holds it.
fn try_open(path: &Path, me: &Me, settled: bool) -> std::io::Result<Option<LockFile>> {
    let mut made = false;
    let (file, writable) = match options().write(true).create_new(true).open(path) {
        Ok(mut f) => {
            made = true;
            me.sign(&mut f);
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
            // An older writer reads its file before it removes it, and leaves
            // it for good when it cannot: do not open that for this one alone.
            if cfg!(windows)
                && !settled
                && std::fs::read_to_string(path)
                    .is_ok_and(|text| !text.is_empty() && !text.contains(BY_SYSTEM))
            {
                return Ok(None);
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
                // The writer keeps its files to itself.
                Err(e) if cfg!(unix) && e.kind() == ErrorKind::PermissionDenied => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        Err(e) if in_use(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    match system_lock(&file) {
        Ok(()) => Ok(Some(LockFile {
            file,
            writable,
            made,
        })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => {
            // No lock of the system can be had here, by nobody.
            if made {
                let _ = std::fs::remove_file(path);
            }
            Err(e)
        }
    }
}

/// Whether the lock file that this process has just locked is free. One
/// that says nothing ([`unsaid`]) is once that has `settled`: a release up to
/// 1.0.0-rc.7 is about to write its name, or a writer died before it had.
fn judge(path: &Path, mut lock: LockFile, me: &Me, settled: bool) -> Result<Found> {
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
    // One that this writer made is its own even if the disk was too full for
    // the whole name.
    if text == me.line || lock.made && me.line.starts_with(&text) {
        return Ok(Found::Free(lock));
    }
    if unsaid(&text, me) {
        return Ok(if settled {
            claim(path, lock, me, String::new())
        } else {
            Found::Held(text)
        });
    }
    let words: Vec<&str> = text.trim_end_matches('\0').split_whitespace().collect();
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
        if *namespace != me.namespace || !me.sees_gone(pid) {
            return Ok(Found::Held(text));
        }
        eprintln!(
            "taking over {}: its writer (pid {pid} on {}) is gone",
            path.display(),
            me.host
        );
    }
    Ok(claim(path, lock, me, text))
}

/// Whether the text of a lock file says nothing about who holds it: there is
/// none, or only what a crash of the machine leaves of the name of a writer on
/// this host. A file system may keep the length of a file and lose its
/// contents, which then are NUL bytes, or keep the first part (1.0.0-rc.10
/// audit). Every release ends the name with the line, so a name without that
/// end is a part. The host must be there in full, and nothing but the time
/// follow it: a file of another host or with words by hand does say something.
/// So does one whose process is not known to be gone, or that shows another
/// PID namespace: a script may write a name without the end of the line.
fn unsaid(text: &str, me: &Me) -> bool {
    let text = text.trim_end_matches('\0');
    let part_of_a_name = || {
        let (pid, rest) = text.split_once(' ')?;
        let rest = rest.strip_prefix(me.host.as_str())?.strip_prefix(' ')?;
        let time = rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit());
        let namespace = rest.split(' ').nth(1).unwrap_or_default();
        let gone = me.namespace.starts_with(namespace) && me.sees_gone(pid.parse().ok()?);
        Some(time && gone)
    };
    text.is_empty()
        || !text.ends_with('\n')
            // One of a release from 1.0.0-rc.8 on is free at once.
            && !text.contains(BY_SYSTEM)
            && part_of_a_name() == Some(true)
}

/// [`unsaid`] of the file at `path`. Looking at it keeps nobody else from it:
/// an older writer that cannot read its file leaves it for good.
fn unsaid_at(path: &Path, me: &Me) -> bool {
    #[cfg(unix)]
    let look = options();
    #[cfg(not(unix))]
    let look = {
        // Any mode of sharing, unlike `options`.
        let mut o = OpenOptions::new();
        o.read(true);
        o
    };
    let mut text = Vec::new();
    let read = look
        .open(path)
        .and_then(|f| f.take(4096).read_to_end(&mut text));
    read.is_ok() && unsaid(&String::from_utf8_lossy(&text), me)
}

/// Puts this writer's name into a lock file that it has locked and that says
/// `text`. One that it may not write is removed, to be made anew.
fn claim(path: &Path, mut lock: LockFile, me: &Me, text: String) -> Found {
    let f = &mut lock.file;
    if !lock.writable {
        return match std::fs::remove_file(path) {
            Ok(()) => Found::Again,
            // For older releases an empty file is held, and one that names a
            // writer that is gone is free.
            Err(_) if text.is_empty() => Found::Free(lock),
            Err(_) => Found::Held(text),
        };
    }
    if f.set_len(0).and_then(|()| f.rewind()).is_err() {
        return Found::Held(text);
    }
    me.sign(f);
    Found::Free(lock)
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

    /// Whether process `pid` of this PID namespace is gone. Where Linux does
    /// not say which that is, nobody knows.
    fn sees_gone(&self, pid: u32) -> bool {
        (self.namespace != "-" || !cfg!(target_os = "linux")) && process_gone(pid)
    }

    /// Writes the name into an empty lock file, all of it or nothing: with a
    /// part of a name the file belongs to somebody unknown, for good, and
    /// nobody could write to the log again (1.0.0-rc.9 audit). An empty one is
    /// held for older releases just as well.
    fn sign(&self, file: &mut File) {
        if file.write_all(self.line.as_bytes()).is_err() {
            let _ = file.set_len(0);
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

fn system_lock(file: &File) -> std::result::Result<(), TryLockError> {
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
