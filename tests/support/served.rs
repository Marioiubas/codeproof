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
use std::sync::{LazyLock, Mutex};

/// A `codeproof api`; it ends when its input does, so with the tests.
struct Server {
    _process: Child,
    asks: ChildStdin,
    says: BufReader<ChildStdout>,
}

impl Server {
    fn start() -> Self {
        let mut process = quiet(Command::new(env!("CARGO_BIN_EXE_codeproof")))
            .args(["api", "--allow-exec"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Server {
            asks: process.stdin.take().unwrap(),
            says: BufReader::new(process.stdout.take().unwrap()),
            _process: process,
        }
    }
}

/// Those that nobody is using.
static IDLE: Mutex<Vec<Server>> = Mutex::new(Vec::new());

fn ask(method: &str, dir: &Path) -> Value {
    let idle = IDLE.lock().unwrap().pop();
    let mut server = idle.unwrap_or_else(Server::start);
    let request = json!({"id": 1, "method": method, "params": {"path": dir}});
    writeln!(server.asks, "{request}").unwrap();
    let mut line = String::new();
    server.says.read_line(&mut line).unwrap();
    let mut answer: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
    assert_eq!(answer["ok"], true, "{method}: {}", answer["error"]);
    IDLE.lock().unwrap().push(server);
    answer["result"].take()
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
/// which starts git twice for each. All that it says is said again here.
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
