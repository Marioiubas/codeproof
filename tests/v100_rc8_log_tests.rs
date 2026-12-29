//! v1.0.0-rc.8: the transparency log under failures. A command that
//! reports success never leaves a log that does not verify.

use codeproof::accept::{evidence::sha256_hex, translog};
use jiff::{SignedDuration, Timestamp};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::Duration;

struct Log {
    dir: tempfile::TempDir,
    path: PathBuf,
}

fn record(n: usize) -> Vec<u8> {
    format!("{{\"n\":{n}}}").into_bytes()
}

impl Log {
    /// A log of `n` entries, and a record to append.
    fn new(n: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.jsonl");
        std::fs::write(dir.path().join("r.json"), record(99)).unwrap();
        for i in 0..n {
            translog::append(&path, "policy", &record(i)).unwrap();
        }
        Self { dir, path }
    }

    fn lock(&self) -> PathBuf {
        self.dir.path().join("audit.jsonl.lock")
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(&self.path).unwrap()
    }

    fn audit(&self, wait: u32) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(["audit", "append"])
            .arg(&self.path)
            .args(["--kind", "policy"])
            .arg(self.dir.path().join("r.json"))
            .env("HOSTNAME", "here")
            .env("CODEPROOF_LOG_LOCK_WAIT_SECS", wait.to_string());
        c
    }

    /// Entries, if the log verifies.
    fn valid(&self) -> usize {
        let v = translog::verify(&self.path, None).unwrap();
        assert!(v.valid, "{:?}", v.reason);
        assert_eq!(self.bytes().last(), Some(&b'\n'));
        v.entries
    }

    /// Adds an intact entry appended at `at`, without its newline.
    fn add_at(&self, at: Timestamp) {
        let last = translog::read(&self.path).unwrap().pop().unwrap();
        let mut e = last.clone();
        (e.seq, e.prev, e.appended_at) = (last.seq + 1, last.hash, at);
        e.hash = sha256_hex(
            format!(
                "{}\n{}\n{}\n{}\n{}\n{}\n",
                translog::SCHEMA,
                e.seq,
                e.prev,
                e.kind,
                e.record_sha256,
                e.appended_at
            )
            .as_bytes(),
        );
        let mut all = self.bytes();
        all.extend(serde_json::to_string(&e).unwrap().into_bytes());
        std::fs::write(&self.path, all).unwrap();
    }
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

// @req(CP-60)
#[test]
fn an_append_after_a_missing_newline_starts_a_line_of_its_own() {
    let log = Log::new(2);
    let before = log.bytes();
    std::fs::write(&log.path, &before[..before.len() - 1]).unwrap();
    assert_eq!(
        translog::append(&log.path, "policy", &record(2))
            .unwrap()
            .seq,
        2
    );
    assert_eq!(log.valid(), 3);
    assert!(log.bytes().starts_with(&before));
}

// @req(CP-60)
#[test]
fn an_append_with_a_clock_far_behind_the_last_entry_changes_nothing() {
    let log = Log::new(1);
    log.add_at(Timestamp::now() + SignedDuration::from_hours(24 * 365));
    let before = log.bytes();
    let o = log.audit(1).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("but the last entry was appended at"),
        "{}",
        stderr(&o)
    );
    assert_eq!(log.bytes(), before);
    assert!(!log.lock().exists());
}

// While it waits for the clock the writer has the lock: its file is what
// releases up to 1.0.0-rc.7 expect, and its name can be made by nobody else.
// @req(CP-60)
#[test]
fn a_clock_slightly_behind_is_waited_for_under_the_lock() {
    let log = Log::new(1);
    let last = Timestamp::now() + SignedDuration::from_secs(8);
    log.add_at(last);
    let mut all = log.bytes();
    all.push(b'\n');
    std::fs::write(&log.path, &all).unwrap();
    let child = log.audit(30).spawn().unwrap();
    while !log.lock().exists() && Timestamp::now() < last {
        std::thread::sleep(Duration::from_millis(5));
    }
    if cfg!(unix) {
        std::thread::sleep(Duration::from_millis(50));
        let text = std::fs::read_to_string(log.lock()).unwrap();
        let words: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(words[..2], [child.id().to_string().as_str(), "here"]);
        assert!(words[2].parse::<Timestamp>().is_ok(), "{text}");
    }
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(log.lock());
    assert!(made.is_err());
    let second = log.audit(0).output().unwrap();
    assert_eq!(second.status.code(), Some(2));
    assert!(stderr(&second).contains("locked by another writer"));
    let o = child.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(translog::read(&log.path).unwrap()[2].appended_at >= last);
    assert_eq!(log.valid(), 3);
    assert!(!log.lock().exists());
}

// @req(CP-61)
#[test]
fn many_writers_at_once_lose_no_entry() {
    let log = Log::new(0);
    let each = 15;
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                for n in 0..each {
                    translog::append(&log.path, "policy", &record(n)).unwrap();
                    translog::read(&log.path).unwrap();
                }
            });
        }
    });
    assert_eq!(log.valid(), 8 * each);
    assert!(!log.lock().exists());
}

// The writer takes back what it could not write in full.
// @req(CP-60)
#[test]
fn a_reader_does_not_report_a_line_that_was_taken_back() {
    let log = Log::new(3);
    let whole = log.bytes();
    std::fs::write(&log.path, [&whole[..], b"{\"schema\":"].concat()).unwrap();
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(60));
            let f = std::fs::OpenOptions::new().write(true).open(&log.path);
            f.unwrap().set_len(whole.len() as u64).unwrap();
        });
        assert_eq!(translog::read(&log.path).unwrap().len(), 3);
    });
}

// @req(CP-60)
#[test]
fn a_reader_waits_for_a_line_that_is_being_written() {
    let log = Log::new(3);
    let whole = log.bytes();
    let (begun, rest) = whole.split_at(whole.len() - 40);
    std::fs::write(&log.path, begun).unwrap();
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(40));
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&log.path)
                .unwrap();
            std::io::Write::write_all(&mut f, rest).unwrap();
        });
        assert_eq!(translog::read(&log.path).unwrap().len(), 3);
    });
}

// A caller that takes the error for a record not logged would log it twice.
// @req(CP-60)
#[test]
fn an_entry_is_reported_as_logged_when_nobody_can_be_told() {
    let log = Log::new(1);
    // Nobody reads these.
    let closed = || std::io::pipe().unwrap().1;
    let mut c = log.audit(1);
    c.stdout(closed()).stderr(closed());
    assert_eq!(c.status().unwrap().code(), Some(0));
    assert_eq!(log.valid(), 2);
}

// @req(CP-60)
#[test]
fn a_record_that_nobody_could_read_again_is_not_logged() {
    let log = Log::new(1);
    let e = translog::append(&log.path, "approval", b"{\"version\":3}").unwrap_err();
    assert!(format!("{e:#}").contains("version 3 is not supported"));
    assert_eq!(log.valid(), 1);
}

// A release up to 1.0.0-rc.7 reads its lock file before it removes it. When
// a waiting writer had the file for itself just then, the file stayed.
// @req(CP-61)
#[test]
fn a_waiting_writer_leaves_the_file_of_an_older_one_readable() {
    let log = Log::new(1);
    let old = "1 here 2026-01-01T00:00:00Z -\n";
    std::fs::write(log.lock(), old).unwrap();
    let mut waiting = log.audit(3).spawn().unwrap();
    while waiting.try_wait().unwrap().is_none() {
        assert_eq!(std::fs::read_to_string(log.lock()).unwrap(), old);
    }
    assert_eq!(waiting.wait().unwrap().code(), Some(2));
    std::fs::remove_file(log.lock()).unwrap();
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::fs::File;
    use std::os::unix::process::CommandExt;

    fn dead_pid() -> u32 {
        let mut c = Command::new("true").spawn().unwrap();
        c.wait().unwrap();
        c.id()
    }

    fn namespace() -> String {
        std::fs::read_link("/proc/self/ns/pid").map_or("-".into(), |p| p.display().to_string())
    }

    /// What a writer of a release up to 1.0.0-rc.7 puts into the file.
    fn old_lock(pid: u32) -> String {
        format!("{pid} here 2026-01-01T00:00:00Z {}\n", namespace())
    }

    // Two writers found one lock whose writer was gone. One removed the lock
    // that the other had just taken, and both wrote the same entry.
    // @req(CP-61)
    #[test]
    fn many_writers_that_find_one_dead_lock_all_log_their_entry() {
        let dead = old_lock(dead_pid());
        for round in 0..12 {
            let log = Log::new(1);
            std::fs::write(log.lock(), &dead).unwrap();
            let writers: Vec<_> = (0..8)
                .map(|_| {
                    let mut c = log.audit(30);
                    c.stdout(std::process::Stdio::null());
                    c.stderr(std::process::Stdio::null());
                    c.spawn().unwrap()
                })
                .collect();
            for mut w in writers {
                assert!(w.wait().unwrap().success(), "round {round}");
            }
            assert_eq!(log.valid(), 9, "round {round}");
        }
    }

    // @req(CP-61)
    #[test]
    fn a_dead_lock_that_another_writer_is_taking_over_is_left_to_it() {
        let log = Log::new(1);
        std::fs::write(log.lock(), old_lock(dead_pid())).unwrap();
        let other = File::open(log.lock()).unwrap();
        other.lock().unwrap();
        let before = log.bytes();
        let o = log.audit(1).output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
        assert_eq!(log.bytes(), before);
        assert!(log.lock().exists());
        drop(other);
        assert_eq!(log.audit(1).status().unwrap().code(), Some(0));
        assert_eq!(log.valid(), 2);
    }

    // The writer waits at a file that its holder removes, and somebody else
    // makes a new one: the lock on the old file is worth nothing then.
    // @req(CP-61)
    #[test]
    fn a_lock_on_a_file_that_was_replaced_does_not_count() {
        let log = Log::new(1);
        std::fs::write(log.lock(), "x\n").unwrap();
        let first = File::open(log.lock()).unwrap();
        first.lock().unwrap();
        let writer = log.audit(2).stderr(std::process::Stdio::piped()).spawn();
        std::thread::sleep(Duration::from_millis(300));
        // In one step: between two, there is no lock and the writer may go on.
        let new = log.dir.path().join("new.lock");
        std::fs::write(&new, old_lock(std::process::id())).unwrap();
        std::fs::rename(&new, log.lock()).unwrap();
        drop(first);
        let o = writer.unwrap().wait_with_output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
        assert_eq!(log.valid(), 1);
        assert_eq!(
            std::fs::read_to_string(log.lock()).unwrap(),
            old_lock(std::process::id())
        );
    }

    // A killed writer: the system has released its lock, whatever its pid
    // is now. A file that names nobody is given five seconds.
    // @req(CP-61)
    #[test]
    fn what_a_killed_writer_leaves_stops_nobody() {
        let log = Log::new(1);
        let mine = old_lock(std::process::id());
        let new = format!("{} os-lock ThreadId(1)\n", mine.trim());
        for (n, (text, takes)) in [
            (new.as_str(), true),
            ("", true),
            (mine.as_str(), false),
            ("something else\n", false),
            (&new.replace(" here ", " elsewhere "), false),
        ]
        .into_iter()
        .enumerate()
        {
            std::fs::write(log.lock(), text).unwrap();
            let entries = log.valid();
            let o = log.audit(if takes { 20 } else { 0 }).output().unwrap();
            assert_eq!(o.status.success(), takes, "{n}: {}", stderr(&o));
            assert_eq!(log.valid(), entries + usize::from(takes), "{n}");
            assert_eq!(log.lock().exists(), !takes, "{n}");
            if !takes {
                assert_eq!(std::fs::read_to_string(log.lock()).unwrap(), text);
            }
        }
    }

    // Writers that wait lock such a file by turns, to look at it. Each began
    // its five seconds again when it met another one's lock.
    // @req(CP-61)
    #[test]
    fn writers_that_wait_at_an_unnamed_lock_do_not_hold_each_other_up() {
        let log = Log::new(1);
        std::fs::write(log.lock(), "").unwrap();
        let other = File::open(log.lock()).unwrap();
        let mut writer = log.audit(15).spawn().unwrap();
        let status = loop {
            if let Some(status) = writer.try_wait().unwrap() {
                break status;
            }
            if other.try_lock().is_ok() {
                std::thread::sleep(Duration::from_millis(15));
                other.unlock().unwrap();
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        assert!(status.success());
        assert_eq!(log.valid(), 2);
    }

    // The five seconds are those of one file. Another one that is empty may
    // be that of an older writer, which is about to write its name.
    // @req(CP-61)
    #[test]
    fn a_new_unnamed_lock_is_given_its_own_time() {
        let log = Log::new(1);
        std::fs::write(log.lock(), "").unwrap();
        let writer = log.audit(7).stderr(std::process::Stdio::piped()).spawn();
        std::thread::sleep(Duration::from_millis(3000));
        let new = log.dir.path().join("new");
        std::fs::write(&new, "").unwrap();
        std::fs::rename(&new, log.lock()).unwrap();
        std::thread::sleep(Duration::from_millis(3500));
        let living = old_lock(std::process::id());
        std::fs::write(log.lock(), &living).unwrap();
        let o = writer.unwrap().wait_with_output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
        assert_eq!(log.valid(), 1);
        assert_eq!(std::fs::read_to_string(log.lock()).unwrap(), living);
    }

    // A dead writer's name that stays in the file would let older releases
    // take the lock over from this writer.
    // @req(CP-61)
    #[test]
    fn a_lock_file_that_can_be_neither_written_nor_removed_is_held() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: only asks for the user.
        if unsafe { libc::geteuid() } == 0 {
            return; // nothing is forbidden to root
        }
        let log = Log::new(1);
        std::fs::write(log.lock(), old_lock(dead_pid())).unwrap();
        let mode = |p: &std::path::Path, m| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(&log.lock(), 0o444);
        mode(log.dir.path(), 0o555);
        let o = log.audit(0).output().unwrap();
        mode(log.dir.path(), 0o755);
        assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
        assert_eq!(log.valid(), 1);
    }

    // Another user's writer keeps its lock file to itself, and the log is
    // reached through a link to where this user can make no lock file.
    // @req(CP-61)
    #[test]
    fn what_another_user_does_not_allow_stops_nobody_for_good() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: only asks for the user.
        if unsafe { libc::geteuid() } == 0 {
            return; // nothing is forbidden to root
        }
        let mode = |p: &std::path::Path, m| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        };
        let mut log = Log::new(1);
        std::fs::write(log.lock(), old_lock(std::process::id())).unwrap();
        mode(&log.lock(), 0);
        let mut writer = log.audit(20).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(writer.try_wait().unwrap().is_none());
        std::fs::remove_file(log.lock()).unwrap();
        assert!(writer.wait().unwrap().success());
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("a.jsonl");
        std::os::unix::fs::symlink(&log.path, &link).unwrap();
        mode(log.dir.path(), 0o555);
        let real = std::mem::replace(&mut log.path, link);
        let o = log.audit(1).output().unwrap();
        // The log itself is locked, for those that use its own name.
        let held = File::open(&real).unwrap();
        held.lock().unwrap();
        let second = log.audit(0).output().unwrap();
        mode(log.dir.path(), 0o755);
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        assert_eq!(second.status.code(), Some(2));
        assert_eq!(log.valid(), 3);
    }

    // What was read from a pipe is gone when it is read again.
    // @req(CP-60)
    #[test]
    fn a_broken_log_from_a_pipe_does_not_pass() {
        let log = Log::new(2);
        let whole = log.bytes();
        for (bytes, code) in [(&whole[..], 0), (&whole[..whole.len() - 9], 2)] {
            let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
            c.args(["audit", "verify-log", "/dev/stdin"]);
            c.stdin(std::process::Stdio::piped());
            let mut child = c.spawn().unwrap();
            let mut to = child.stdin.take().unwrap();
            std::io::Write::write_all(&mut to, bytes).unwrap();
            drop(to);
            assert_eq!(child.wait().unwrap().code(), Some(code));
        }
    }

    // A lock file that another user left can be locked and removed, not
    // written.
    // @req(CP-61)
    #[test]
    fn a_lock_file_that_may_not_be_written_is_made_anew() {
        use std::os::unix::fs::PermissionsExt;
        let log = Log::new(1);
        std::fs::write(log.lock(), old_lock(dead_pid())).unwrap();
        std::fs::set_permissions(log.lock(), std::fs::Permissions::from_mode(0o444)).unwrap();
        let o = log.audit(5).output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        assert_eq!(log.valid(), 2);
        assert!(!log.lock().exists());
    }

    // @req(CP-61)
    #[test]
    fn a_link_or_a_pipe_in_place_of_the_lock_is_refused() {
        let log = Log::new(1);
        let target = log.dir.path().join("target");
        std::fs::write(&target, "").unwrap();
        std::os::unix::fs::symlink(&target, log.lock()).unwrap();
        let o = log.audit(1).output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        assert!(stderr(&o).contains("not a regular file"), "{}", stderr(&o));
        assert_eq!(std::fs::read(&target).unwrap(), b"");
        std::fs::remove_file(log.lock()).unwrap();
        assert!(
            Command::new("mkfifo")
                .arg(log.lock())
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(log.audit(1).status().unwrap().code(), Some(2));
        assert_eq!(log.valid(), 1);
    }

    // @req(CP-61)
    #[test]
    fn a_link_to_the_log_shares_its_lock() {
        // The log is there, or only the link to it.
        for there in [1, 0] {
            let mut log = Log::new(there);
            let dir = log.dir.path().to_path_buf();
            std::fs::create_dir(dir.join("links")).unwrap();
            log.path = dir.join("links/a.jsonl");
            std::os::unix::fs::symlink("../b.jsonl", &log.path).unwrap();
            std::os::unix::fs::symlink("audit.jsonl", dir.join("b.jsonl")).unwrap();
            // Older releases that are given the same link lock its name.
            for lock in ["links/a.jsonl", "b.jsonl", "audit.jsonl"] {
                let lock = dir.join(format!("{lock}.lock"));
                std::fs::write(&lock, old_lock(std::process::id())).unwrap();
                assert_eq!(log.audit(0).status().unwrap().code(), Some(2));
                std::fs::remove_file(&lock).unwrap();
            }
            assert_eq!(log.audit(0).status().unwrap().code(), Some(0));
            assert_eq!(log.valid(), there + 1);
            assert_eq!(std::fs::read_dir(dir.join("links")).unwrap().count(), 1);
            assert!(!log.lock().exists());
        }
    }

    // A hard link, or a file that is mounted on its own into a container.
    // @req(CP-61)
    #[test]
    fn a_log_with_two_names_is_locked_itself() {
        let log = Log::new(1);
        let other = log.dir.path().join("other.jsonl");
        std::fs::hard_link(&log.path, &other).unwrap();
        let held = File::open(&other).unwrap();
        held.lock().unwrap();
        let o = log.audit(0).output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        assert!(stderr(&o).contains("by another name"), "{}", stderr(&o));
        drop(held);
        assert_eq!(log.audit(0).status().unwrap().code(), Some(0));
        assert_eq!(log.valid(), 2);
    }

    // A link in a checkout must not choose which lock file is removed.
    // @req(CP-61)
    #[test]
    fn a_link_in_a_checkout_touches_no_lock() {
        let outside = Log::new(1);
        let mut log = Log::new(0);
        std::fs::create_dir(log.dir.path().join(".git")).unwrap();
        std::os::unix::fs::symlink(&outside.path, &log.path).unwrap();
        std::fs::write(outside.lock(), old_lock(dead_pid())).unwrap();
        let o = log.audit(0).output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        assert!(stderr(&o).contains("symbolic link"), "{}", stderr(&o));
        assert!(outside.lock().exists());
        log.path = outside.path.clone();
        assert_eq!(log.valid(), 1);
    }

    // The disk is full in the middle of an entry.
    // @req(CP-60)
    #[test]
    fn an_entry_that_is_written_in_part_is_taken_back() {
        let log = Log::new(2);
        let before = log.bytes();
        // The entry alone is larger than the limit: macOS may measure an
        // append from the start of the opened file.
        let large = format!("{{\"n\":\"{}\"}}", "9".repeat(8192));
        std::fs::write(log.dir.path().join("r.json"), large).unwrap();
        let limit = before.len() as u64 + 100;
        let mut c = log.audit(1);
        // SAFETY: both calls are async-signal-safe and touch nothing shared.
        unsafe {
            c.pre_exec(move || {
                // The test itself may run where the signal is ignored.
                libc::signal(libc::SIGXFSZ, libc::SIG_DFL);
                let r = libc::rlimit {
                    rlim_cur: limit as libc::rlim_t,
                    rlim_max: limit as libc::rlim_t,
                };
                match libc::setrlimit(libc::RLIMIT_FSIZE, &r) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            });
        }
        let o = c.output().unwrap();
        let now = log.bytes().len();
        let e = format!("limit {limit}, log {now}: {}", stderr(&o));
        assert_eq!(o.status.code(), Some(2), "{e}");
        assert!(e.contains("was not logged"), "{e}");
        assert_eq!(log.bytes(), before);
        assert_eq!(log.audit(1).status().unwrap().code(), Some(0));
        assert_eq!(log.valid(), 3);
    }

    // CodeProof started the test command and registered it afterwards. An
    // interrupt in between ended CodeProof and left the command running.
    // @req(CP-66)
    #[test]
    fn a_command_is_known_to_the_cleanup_as_soon_as_it_runs() {
        use codeproof::interrupt::{Cleanup, registered, spawn_group};
        let mut c = Command::new("true");
        c.process_group(0);
        // The command exists from here on; `spawn` returns after this.
        // SAFETY: `usleep` touches no shared state.
        unsafe {
            c.pre_exec(|| {
                libc::usleep(400_000);
                Ok(())
            });
        }
        let start = std::thread::spawn(move || spawn_group(&mut c).unwrap());
        std::thread::sleep(Duration::from_millis(150));
        let seen = registered();
        let (mut child, registration) = start.join().unwrap();
        assert_eq!(seen, [Cleanup::ProcessGroup(child.id() as i32)]);
        child.wait().unwrap();
        drop(registration);
        assert!(registered().is_empty());
    }

    // @req(CP-61)
    #[test]
    fn a_directory_that_is_not_there_is_an_error_at_once() {
        let start = std::time::Instant::now();
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing/log.jsonl");
        assert!(translog::append(&missing, "policy", b"{}").is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
