//! Judges many small projects without starting a dozen programs for each.
//!
//! `verify` of one project makes about forty processes, nearly all of them
//! git: what is tracked, ignored and committed. A case about what a runner
//! printed, or about the source of a test, has nothing to do with that, and
//! on Windows each process takes about a tenth of a second. So these projects
//! are in no repository, and `codeproof api` judges them one after another in
//! one process, which has no git on its `PATH`: to a project outside of any
//! repository that is the same answer. What is judged is the same code:
//! `verifier::verify_project` and `verifier::scan_only`.

use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

/// A `codeproof api`; it ends when its input does.
struct Server {
    process: Child,
    asks: Option<ChildStdin>,
    says: BufReader<ChildStdout>,
    /// `run`, which is empty and where it runs: a command that ran here and
    /// not in its project must not write into the checkout. And `stderr`.
    dir: tempfile::TempDir,
}

impl Server {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("run")).unwrap();
        let stderr = std::fs::File::create(dir.path().join("stderr")).unwrap();
        let mut api = quiet(Command::new(env!("CARGO_BIN_EXE_codeproof")));
        inherits_nothing(&mut api);
        let mut process = api
            .args(["api", "--allow-exec"])
            .current_dir(dir.path().join("run"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .unwrap();
        Server {
            asks: process.stdin.take(),
            says: BufReader::new(process.stdout.take().unwrap()),
            process,
            dir,
        }
    }

    /// The answer to a request, or what is wrong with it.
    fn answer(&mut self, request: &Value) -> Result<Value, String> {
        // When it has crashed, that shows in the answer.
        let _ = writeln!(self.asks.as_ref().unwrap(), "{request}");
        let mut line = String::new();
        let read = self.says.read_line(&mut line);
        read.map_err(|e| e.to_string())?;
        let mut answer: Value =
            serde_json::from_str(&line).map_err(|e| format!("{e}: {line:?}"))?;
        if answer["ok"] != true {
            return Err(answer["error"].to_string());
        }
        let mut left = std::fs::read_dir(self.dir.path().join("run")).unwrap();
        match left.next() {
            Some(file) => Err(format!("{file:?} is not in the project")),
            None => Ok(answer["result"].take()),
        }
    }

    /// Ends it: how it ended, and the last that it said on stderr.
    fn end(&mut self) -> String {
        self.asks = None;
        let how = match self.process.wait() {
            Ok(status) => status.to_string(),
            Err(e) => e.to_string(),
        };
        let said = std::fs::read(self.dir.path().join("stderr")).unwrap_or_default();
        let said = String::from_utf8_lossy(&said);
        let from = said.lines().count().saturating_sub(40);
        let last: Vec<&str> = said.lines().skip(from).collect();
        format!("{how}, stderr:\n{}", last.join("\n"))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // On Windows its directory cannot be removed before. No thread may be
        // waited for here: the thread that ends holds a lock that others need
        // to end, too.
        self.end();
    }
}

/// Lets the command have its own three streams and nothing else. macOS cannot
/// make a pipe that is closed in other programs from the start, so one that is
/// started at that moment by another thread gets both its ends. A server that
/// held the input of another one kept it from ending, and its test waited for
/// that for ever: each ends only after the one before.
fn inherits_nothing(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: both calls may be made between `fork` and `exec`.
        unsafe {
            command.pre_exec(|| {
                let most = libc::sysconf(libc::_SC_OPEN_MAX).clamp(256, 4096);
                for fd in 3..most as libc::c_int {
                    // One that is not open gives an error that says nothing.
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// Those that nobody is using.
static IDLE: Mutex<Vec<Server>> = Mutex::new(Vec::new());

/// A thread that asks. The last one to end ends the servers, as nothing is
/// dropped when the tests are over.
struct User;

static USERS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static USER: User = {
        USERS.fetch_add(1, Ordering::SeqCst);
        User
    };
}

impl Drop for User {
    fn drop(&mut self) {
        if USERS.fetch_sub(1, Ordering::SeqCst) == 1 {
            let idle = std::mem::take(&mut *IDLE.lock().unwrap_or_else(|e| e.into_inner()));
            drop(idle);
        }
    }
}

/// Makes this thread, that of a test, one of those that ask. A test whose
/// threads ask says it before it starts them: nobody waits until such a thread
/// has cleaned up, so the tests could be over first and leave directories.
#[allow(dead_code, reason = "not every user of this file has it")]
pub fn hold() {
    USER.with(|_| ());
}

fn ask(method: &str, dir: &Path) -> Value {
    hold();
    let idle = IDLE.lock().unwrap().pop();
    let mut server = idle.unwrap_or_else(Server::start);
    let request = json!({"id": 1, "method": method, "params": {"path": dir}});
    match server.answer(&request) {
        Ok(result) => {
            IDLE.lock().unwrap().push(server);
            result
        }
        Err(why) => panic!("{method}: {why}\n`codeproof api`: {}", server.end()),
    }
}

/// The report of `verify` on the project in `dir`.
#[allow(dead_code, reason = "not every user of this file has both")]
pub fn verify(dir: &Path) -> Value {
    ask("verify", dir)["report"].take()
}

/// What `scan` finds in `dir`: `findings` and `tests_found`, among others.
#[allow(dead_code, reason = "not every user of this file has both")]
pub fn scan(dir: &Path) -> Value {
    ask("scan", dir)
}

/// The command with a `PATH` on which there is `sh` with what the recorded
/// commands use, and no git. Without a place for that it stays as it is.
pub fn quiet(mut command: Command) -> Command {
    static TOOLS: LazyLock<Option<OsString>> = LazyLock::new(tools);
    if let Some(path) = &*TOOLS {
        command.env("PATH", path);
    }
    command.env_remove("GOFLAGS");
    command
}

/// Whether this is the process that [`again_without_git`] started.
#[allow(dead_code, reason = "not every user of this file has it")]
pub fn is_without_git() -> bool {
    std::env::var_os(WITHOUT_GIT).is_some()
}

/// Runs the test `name` of this file again, alone, in a process with no git
/// on its `PATH`: for one that asks the library about hundreds of projects,
/// which starts git twice for each. What it says is shown when it fails.
#[allow(dead_code, reason = "not every user of this file has it")]
pub fn again_without_git(name: &str) {
    let o = quiet(Command::new(std::env::current_exe().unwrap()))
        .args([name, "--exact", "--nocapture"])
        .env(WITHOUT_GIT, "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&o.stdout);
    let more = String::from_utf8_lossy(&o.stderr);
    // A name that is none of a test would run nothing, and well.
    let ran = said.contains("test result: ok. 1 passed;");
    assert!(o.status.success() && ran, "{name}:\n{said}\n{more}");
}

const WITHOUT_GIT: &str = "CODEPROOF_TEST_WITHOUT_GIT";

/// The programs that the recorded commands use.
const USED: [&str; 4] = ["sh", "cat", "cp", "mkdir"];

/// A directory of links to them.
#[cfg(unix)]
fn tools() -> Option<OsString> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("tools-without-git");
    std::fs::create_dir_all(&dir).ok()?;
    let path = std::env::var_os("PATH")?;
    for name in USED {
        let program = std::env::split_paths(&path)
            .map(|d| d.join(name))
            .find(|p| p.is_file())?;
        // Other tests make it at the same time.
        let _ = std::os::unix::fs::symlink(program, dir.join(name));
        dir.join(name).is_file().then_some(())?;
    }
    Some(dir.into())
}

/// `usr\bin` of Git for Windows, where they are; `git.exe` is elsewhere.
#[cfg(windows)]
fn tools() -> Option<OsString> {
    let var = std::env::var_os;
    let sh = codeproof::runner::windows_sh(var("PATH"), var("ProgramFiles"))?;
    let near = sh.ancestors().skip(1).take(3);
    let mut all = near.flat_map(|d| [PathBuf::from(d), d.join("usr").join("bin")]);
    let has = |d: &PathBuf, name: &str| d.join(format!("{name}.exe")).is_file();
    all.find(|d| USED.iter().all(|name| has(d, name)) && !has(d, "git"))
        .map(Into::into)
}
