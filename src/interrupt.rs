//! Cleanup when CodeProof is interrupted (SIGINT, SIGTERM, SIGHUP, SIGQUIT).
//!
//! A test command runs in its own process group (so a timeout can kill
//! everything it started), which also means a terminal's Ctrl-C never
//! reaches it; an isolated run's container is not a child at all. Without
//! this module, interrupting CodeProof would leave the command, the
//! container and the workspace copy behind.
//!
//! While a run is in progress the runner registers what it started
//! ([`register`]): the command's process group, the container's name, the
//! workspace copy or mutation sandbox. [`install`] (called by the
//! `codeproof` binary, never by the library on its own) handles these four:
//! a watcher thread kills the registered process groups, removes
//! the registered containers (`<runtime> rm -f`) and directories, then
//! re-raises the signal with its default action, so CodeProof exits with
//! the usual status (130 for SIGINT, 143 for SIGTERM in a shell). A second
//! signal during the cleanup exits at once.
//!
//! What must not end halfway, an entry of the transparency log, is written
//! under a [`hold`]: a signal waits until it is whole, or taken back, but no
//! longer than [`HOLD_AT_MOST`]. What there is to say then says the watcher
//! ([`Hold::say`]), and only for as long as [`SAY_AT_MOST`]: nobody may be
//! reading. So nothing that waits for a reader belongs under a hold.
//!
//! SIGXFSZ, which ends a process that writes beyond its file-size limit
//! (`ulimit -f`), does nothing: the write fails instead, like one on a full
//! disk. It is handled rather than ignored, because the programs CodeProof
//! starts would inherit that it is ignored; a handler is reset for them.
//!
//! SIGKILL cannot be handled: see docs/ISOLATED_EXECUTION.md for what is
//! left then and how the next isolated run removes stale containers.
//!
//! On Windows, [`install`] does nothing: a test command runs in a job
//! object that is killed when CodeProof's handle to it closes, which the
//! system does when CodeProof exits however it exits.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

/// Something to undo if CodeProof is interrupted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cleanup {
    /// A process group to SIGKILL (Unix).
    ProcessGroup(i32),
    /// A container to remove: the runtime binary and the container's name.
    Container { runtime: String, name: String },
    /// A program to run, with its arguments (`cmesh cancel 7`), before
    /// anything is removed.
    Command(PathBuf, Vec<String>),
    /// A directory tree to remove (made writable first).
    Tree(PathBuf),
    /// A temporary file to remove.
    Temporary(PathBuf),
    /// A file set aside for the run, to write back if it is not there.
    File(crate::paths::SavedFile),
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static REGISTRY: Mutex<Vec<(u64, Cleanup)>> = Mutex::new(Vec::new());
static SIGNALLED: AtomicI32 = AtomicI32::new(0);
/// How many [`Hold`]s there are.
static HELD: AtomicUsize = AtomicUsize::new(0);
/// How long an interrupt waits for a [`Hold`]: a disk may never answer.
pub const HOLD_AT_MOST: Duration = Duration::from_secs(5);
/// How long the end of CodeProof waits for its last words to be read.
pub const SAY_AT_MOST: Duration = Duration::from_millis(500);
/// What is true if CodeProof ends now.
static LAST_WORDS: Mutex<Option<String>> = Mutex::new(None);

/// Keeps an interrupt from ending CodeProof until it is dropped.
#[derive(Debug)]
#[must_use = "the interrupt goes on when this is dropped"]
pub struct Hold(());

impl Hold {
    /// Sets what an interrupt is to say from now on, also when nothing is
    /// held any more: what has been done stays true.
    pub fn say(&self, words: String) {
        if let Ok(mut w) = LAST_WORDS.lock() {
            *w = Some(words);
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        HELD.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Holds an interrupt up, for something short that must not end halfway.
/// `None` if there has been one: do not begin.
pub fn hold() -> Option<Hold> {
    // Counted before the look at the signal, and the watcher looks at the
    // count after the signal: one of the two sees the other.
    HELD.fetch_add(1, Ordering::SeqCst);
    let hold = Hold(());
    signalled().is_none().then_some(hold)
}

/// Removes its entry from the registry when dropped: the run is over and
/// cleaned up by its owner.
#[derive(Debug)]
#[must_use = "the cleanup is unregistered when this is dropped"]
pub struct Registration(u64);

impl Drop for Registration {
    fn drop(&mut self) {
        if let Ok(mut r) = REGISTRY.lock() {
            r.retain(|(id, _)| *id != self.0);
        }
    }
}

/// Registers `c` to be undone if CodeProof is interrupted before the
/// returned [`Registration`] is dropped.
pub fn register(c: Cleanup) -> Registration {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut r) = REGISTRY.lock() {
        r.push((id, c));
    }
    Registration(id)
}

/// Starts `command`, whose first process leads its own process group, and
/// registers that group. An interrupt between the two waits: its cleanup
/// would miss the group, and the command would outlive CodeProof.
#[cfg(unix)]
pub fn spawn_group(
    command: &mut std::process::Command,
) -> std::io::Result<(std::process::Child, Registration)> {
    let mut registry = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    if signalled().is_some() {
        // The cleanup may be over: start nothing that it would not see.
        drop(registry);
        park_if_interrupted();
        registry = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    }
    let child = command.spawn()?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    registry.push((id, Cleanup::ProcessGroup(child.id() as i32)));
    Ok((child, Registration(id)))
}

/// The cleanups registered now, oldest first.
pub fn registered() -> Vec<Cleanup> {
    REGISTRY
        .lock()
        .map(|r| r.iter().map(|(_, c)| c.clone()).collect())
        .unwrap_or_default()
}

/// The signal that interrupted CodeProof, if one has.
pub fn signalled() -> Option<i32> {
    match SIGNALLED.load(Ordering::SeqCst) {
        0 => None,
        s => Some(s),
    }
}

/// If CodeProof has been interrupted, waits (forever) for the watcher
/// thread to finish the cleanup and end the process, so that no partial
/// result is printed or written meanwhile. Returns at once otherwise.
pub fn park_if_interrupted() {
    if signalled().is_some() {
        loop {
            std::thread::park_timeout(std::time::Duration::from_secs(1));
        }
    }
}

/// Runs every registered cleanup: process groups first (so nothing is
/// still writing), then containers, then directories.
pub fn run_cleanups() {
    let all = registered();
    #[cfg(unix)]
    for c in &all {
        if let Cleanup::ProcessGroup(pgid) = c
            && *pgid > 0
        {
            // SAFETY: plain signal delivery to a group this process created.
            unsafe {
                libc::kill(-*pgid, libc::SIGKILL);
            }
        }
    }
    for c in &all {
        let command = match c {
            Cleanup::Container { runtime, name } => {
                let mut c = std::process::Command::new(runtime);
                c.args(["rm", "-f", name]);
                Some(c)
            }
            Cleanup::Command(program, args) => {
                let mut c = std::process::Command::new(program);
                c.args(args);
                Some(c)
            }
            _ => None,
        };
        if let Some(mut command) = command {
            let _ = command
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
    for c in &all {
        if let Cleanup::Tree(p) = c {
            crate::confined::remove_tree(p);
        }
        if let Cleanup::Temporary(p) = c {
            let _ = std::fs::remove_file(p);
        }
        if let Cleanup::File(f) = c {
            f.restore();
        }
    }
}

#[cfg(unix)]
mod imp {
    use super::{HELD, HOLD_AT_MOST, LAST_WORDS, SAY_AT_MOST, SIGNALLED};
    use std::sync::Once;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

    static WRITE_FD: AtomicI32 = AtomicI32::new(-1);
    /// Whether the watcher has stopped waiting for what is held.
    static GIVEN_UP: AtomicBool = AtomicBool::new(false);
    static INSTALL: Once = Once::new();

    extern "C" fn on_signal(sig: libc::c_int) {
        // Only async-signal-safe calls here: an atomic, `write`, `_exit`.
        if SIGNALLED
            .compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            // Whatever is held is over soon, and must not end halfway.
            if HELD.load(Ordering::SeqCst) > 0 && !GIVEN_UP.load(Ordering::SeqCst) {
                return;
            }
            // A second signal while cleaning up: stop waiting.
            // SAFETY: `_exit` is async-signal-safe.
            unsafe { libc::_exit(128 + sig) };
        }
        let fd = WRITE_FD.load(Ordering::SeqCst);
        if fd >= 0 {
            let b = [sig as u8];
            // SAFETY: `write` is async-signal-safe; the pipe stays open for
            // the life of the process.
            unsafe {
                libc::write(fd, b.as_ptr().cast(), 1);
            }
        }
    }

    /// For SIGXFSZ: with a handler, the write returns an error instead of the
    /// signal ending CodeProof. Ignoring it would pass on to the test commands.
    // It is there to do nothing: codeproof:ignore[placeholder_impl]
    extern "C" fn do_nothing(_: libc::c_int) {}

    /// Handles `sig`, unless it was ignored when CodeProof started (`nohup`,
    /// a background job of a non-interactive shell): then it stays ignored,
    /// as with the default handling.
    fn handle(sig: libc::c_int, handler: extern "C" fn(libc::c_int)) {
        // SAFETY: a zeroed sigaction with a valid handler and an empty mask
        // is a valid argument.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(sig, std::ptr::null(), &mut old) == 0
                && old.sa_sigaction == libc::SIG_IGN
            {
                return;
            }
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = handler as usize;
            sa.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }

    /// Until nothing is held any more, or for as long as may be.
    fn wait_for_holds() {
        let since = std::time::Instant::now();
        while HELD.load(Ordering::SeqCst) > 0 {
            if since.elapsed() >= HOLD_AT_MOST {
                GIVEN_UP.store(true, Ordering::SeqCst);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Writes the last words to standard error, if anybody takes them soon.
    /// Not with `eprintln!`: the thread that waits for a reader holds the lock
    /// that this takes.
    fn say_last_words() {
        let words = LAST_WORDS.lock().ok().and_then(|mut w| w.take());
        let Some(words) = words else {
            return;
        };
        let line = format!("{}\n", crate::term::sanitize(&words));
        let (said, all) = std::sync::mpsc::channel();
        let writer = std::thread::Builder::new().spawn(move || {
            let mut rest = line.as_bytes();
            while !rest.is_empty() {
                // SAFETY: `rest` is valid for its length.
                let n = unsafe { libc::write(2, rest.as_ptr().cast(), rest.len()) };
                match usize::try_from(n) {
                    Ok(n) if n > 0 => rest = &rest[n..],
                    _ => break,
                }
            }
            let _ = said.send(());
        });
        if writer.is_ok() {
            let _ = all.recv_timeout(SAY_AT_MOST);
        }
    }

    pub fn install() {
        INSTALL.call_once(|| {
            handle(libc::SIGXFSZ, do_nothing);
            let mut fds = [0 as libc::c_int; 2];
            // SAFETY: `fds` is valid for two descriptors.
            if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
                return;
            }
            for fd in fds {
                // SAFETY: plain descriptor flag change on our own pipe.
                unsafe {
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                }
            }
            let (read_fd, write_fd) = (fds[0], fds[1]);
            WRITE_FD.store(write_fd, Ordering::SeqCst);
            let watcher = std::thread::Builder::new()
                .name("codeproof-interrupt".into())
                .spawn(move || {
                    let mut b = [0u8; 1];
                    loop {
                        // SAFETY: reading one byte into a valid buffer.
                        let n = unsafe { libc::read(read_fd, b.as_mut_ptr().cast(), 1) };
                        if n == 1 || SIGNALLED.load(Ordering::SeqCst) != 0 {
                            break;
                        }
                        if n == 0 {
                            return;
                        }
                    }
                    let sig = SIGNALLED.load(Ordering::SeqCst);
                    wait_for_holds();
                    say_last_words();
                    super::run_cleanups();
                    // SAFETY: restore the default action and re-raise, so the
                    // process ends with the signal's usual status.
                    unsafe {
                        libc::signal(sig, libc::SIG_DFL);
                        libc::raise(sig);
                    }
                    // Not reached for these signals; be explicit anyway.
                    std::process::exit(128 + sig);
                });
            if watcher.is_err() {
                return;
            }
            for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
                handle(sig, on_signal);
            }
        });
    }
}

/// Handles SIGINT, SIGTERM, SIGHUP and SIGQUIT by cleaning up what is
/// registered and then exiting with the signal, and lets a write beyond the
/// file-size limit fail (see the module documentation). Idempotent.
/// Does nothing on Windows.
pub fn install() {
    #[cfg(unix)]
    imp::install();
}
