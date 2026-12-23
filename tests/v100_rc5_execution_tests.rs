//! 1.0.0-rc.5: which coverage, results and changes are read, and what the
//! servers and integrations accept (CP-73, the execution part of the
//! 1.0.0-rc.4 audit). Every refusal is checked beside a control.

use codeproof::model::MutantStatus;
use codeproof::mutation::classify_execution;
use codeproof::runtime::{load_runtime_coverage, parse_istanbul_json, parse_v8_coverage_json};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

struct Repo {
    dir: tempfile::TempDir,
}

impl Repo {
    fn new() -> Self {
        let r = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(r.path("")).unwrap();
        r.git(&["init", "-q", "-b", "main"]);
        r
    }

    /// `rel` in the repository, which is not the temporary directory itself.
    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join("repo").join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn git(&self, args: &[&str]) -> String {
        git_in(&self.path(""), args)
    }

    fn commit(&self) {
        self.git(&["add", "-A", "-f"]);
        self.git(&["commit", "-qm", "c"]);
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(["--color", "never"])
            .args(args)
            .current_dir(self.path(""));
        c
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        finish(self.command(args))
    }
}

fn git_in(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {o:?}");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn finish(mut c: Command) -> (i32, String) {
    let o = c.output().unwrap();
    let text = [o.stdout, o.stderr].concat();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

#[cfg(unix)]
fn script(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `calc.py`, of which a real run executes 4 of 10 lines, and a requirement
/// that wants 80%. `made.info` is what the coverage command writes out.
fn coverage_repo(command: &str, extra: &str) -> Repo {
    let r = Repo::new();
    r.write("src/calc.py", "def used(a):\n    b = a + 1\n    return b\n\n\ndef unused(a):\n    x = a * 2\n    if x > 10:\n        x = x - 3\n    else:\n        x = x + 4\n    y = x * x\n    return y\n");
    r.write(
        "tests/test_calc.py",
        "from src.calc import used\n\n\ndef test_used():\n    assert used(1) == 2\n",
    );
    r.write("made.info", &lcov(4));
    r.write("codeproof.toml", &format!("[project]\nname = \"x\"\ntest_command = \"echo 1 passed\"\ncoverage_command = \"{command}\"\n{extra}\n[[requirements]]\nid = \"REQ-1\"\ntitle = \"calc\"\nfiles = [\"src/calc.py\"]\ntests = [\"test_used\"]\n[requirements.evidence]\nruntime_required = true\nmin_line_coverage = 80\n"));
    r
}

/// A report in which the first `hit` of the ten lines were executed.
fn lcov(hit: usize) -> String {
    let lines: String = [1, 2, 3, 6, 7, 8, 9, 11, 12, 13]
        .iter()
        .enumerate()
        .map(|(i, l)| format!("DA:{l},{}\n", u8::from(i < hit)))
        .collect();
    format!("SF:src/calc.py\n{lines}end_of_record\n")
}

// Commands run in `sh`, on Windows in the one that Git brings.
const COPY: &str = "cp made.info lcov.info";

/// How many lines of `src/calc.py` the coverage used for the verdict has.
fn executed(r: &Repo, more: &[&str]) -> (i32, Option<usize>) {
    let mut args = vec![
        "verify",
        ".",
        "--collect-coverage",
        "--no-artifact",
        "--format",
        "json",
    ];
    args.extend(more);
    let o = r.command(&args).output().unwrap();
    let report: Value = serde_json::from_slice(&o.stdout).unwrap_or_default();
    let lines = report["runtime_evidence"]["files"][0]["executed_lines"]
        .as_array()
        .map(Vec::len);
    (o.status.code().unwrap_or(-1), lines)
}

/// A report that was there before the coverage command ran says nothing
/// about this run, wherever it lies and however old it is.
// @req(CP-73)
#[test]
fn only_coverage_the_command_wrote_is_used() {
    // Control, and the finding: a committed report found before the real one.
    let r = coverage_repo(COPY, "");
    assert_eq!(executed(&r, &[]), (1, Some(4)));
    r.write("coverage/lcov.info", &lcov(10));
    r.commit();
    assert_eq!(executed(&r, &[]), (1, Some(4)));
    let kept = std::fs::read_to_string(r.path("coverage/lcov.info")).unwrap();
    assert_eq!(kept, lcov(10), "the file set aside is back");

    // The command writes nothing.
    let r = coverage_repo("echo done", "");
    r.write("lcov.info", &lcov(10));
    r.commit();
    let (code, out) = r.run(&["verify", ".", "--collect-coverage"]);
    assert!(
        code == 2 && out.contains("a report was there before the command ran"),
        "{code} {out}"
    );
    assert_eq!(
        std::fs::read_to_string(r.path("lcov.info")).unwrap(),
        lcov(10)
    );
    // Naming it is a choice, and is honoured.
    let (code, out) = r.run(&["verify", ".", "--coverage", "lcov.info"]);
    assert_eq!(code, 0, "{out}");

    // The same with a configured path.
    let r = coverage_repo("echo done", "coverage_path = \"made.info\"");
    r.write("made.info", &lcov(10));
    r.commit();
    let (code, out) = r.run(&["verify", ".", "--collect-coverage"]);
    assert!(
        code == 2 && out.contains("before the command ran"),
        "{code} {out}"
    );
}

/// A command that only looks at the report of the test run is told why not.
// @req(CP-73)
#[test]
fn a_coverage_command_that_wants_the_old_report_says_so() {
    let r = coverage_repo("cat lcov.info", "");
    r.write("lcov.info", &lcov(10));
    r.commit();
    let (code, out) = r.run(&["verify", ".", "--collect-coverage"]);
    assert!(
        code == 2 && out.contains("was out of the way"),
        "{code} {out}"
    );
}

/// A report of another version of a file has lines past its end. Those it
/// calls run count for nothing, and those that never ran still count.
// @req(CP-73)
#[test]
fn a_report_gets_no_better_by_being_of_another_version() {
    let r = coverage_repo("unused", "");
    r.commit();
    let verify = |hit: usize, past: &str| {
        let extra: String = (20..60).map(|l| format!("DA:{l},{past}\n")).collect();
        r.write(
            "old.info",
            &lcov(hit).replace("end_of_record", &format!("{extra}end_of_record")),
        );
        r.run(&["verify", ".", "--coverage", "old.info"])
    };
    r.write("old.info", &lcov(10));
    assert_eq!(r.run(&["verify", ".", "--coverage", "old.info"]).0, 0);
    for (hit, past) in [(10, "0"), (4, "1")] {
        let (code, out) = verify(hit, past);
        assert_eq!(code, 1, "{past}: {out}");
    }
}

/// A broker that runs `run.sh` of the workspace and answers `$RESULT`, or
/// what the script's exit code means.
#[cfg(unix)]
const BROKER: &str = r#"#!/bin/sh
if [ "$1" = capabilities ]; then
  zeros=$(printf '%064d' 0)
  echo '{"contract_versions":["broker.exec/v1"],"isolation":["broker"],"layers":[{"name":"landlock","ok":true}],"policy_digest":"sha256:'"$zeros"'"}'
  exit 0
fi
while [ $# -gt 0 ]; do
  case "$1" in
    --request) request="$2"; shift ;;
    --result) result="$2"; shift ;;
  esac
  shift
done
field() { tr -d '\n' <"$request" | sed 's/.*"'"$1"'": *"\([^"]*\)".*/\1/'; }
cd "$(field workspace)" || exit 70
sh ./run.sh "$(tr -d '\n' <"$request")"
code=$?
if [ -n "${RESULT:-}" ]; then echo "$RESULT" >"$result"
elif [ $code = 0 ]; then echo '{"version":"broker.exec/v1","state":"succeeded","exit_code":0,"attempt_id":"'"$(field attempt_id)"'"}' >"$result"
else echo '{"version":"broker.exec/v1","state":"failed","exit_code":'$code',"failure":{"reason":"nonzero_exit"}}' >"$result"
fi
"#;

#[cfg(unix)]
fn brokered(r: &Repo, args: &[&str], result: &str) -> (i32, String) {
    let broker = r.dir.path().join("broker");
    script(&broker, BROKER);
    let mut c = r.command(&["verify", ".", "--exec-mode", "brokered"]);
    c.args(args)
        .env("CODEPROOF_BROKER", broker)
        .env("RESULT", result);
    finish(c)
}

/// The same holds in the copy a brokered command runs on.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn a_brokered_run_reads_no_coverage_that_was_there_before() {
    let r = coverage_repo("unused", "coverage_path = \"lcov.info\"");
    r.write("lcov.info", &lcov(10));
    r.write("run.sh", "echo 1 passed\n");
    r.commit();
    let (code, out) = brokered(&r, &["--collect-coverage"], "");
    assert!(
        code == 2 && out.contains("before the command ran"),
        "{code} {out}"
    );
    // Control: the command writes one.
    r.write("run.sh", "echo 1 passed\ncp made.info lcov.info\n");
    let (code, out) = brokered(&r, &["--collect-coverage"], "");
    assert!(code == 1 && out.contains("40"), "{code} {out}");
}

/// A result that contradicts itself, or is about another command, is none.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn a_broker_result_must_be_consistent_and_about_this_command() {
    let r = Repo::new();
    r.write("test_a.py", "def test_a():\n    assert f() == 1\n");
    r.write("run.sh", "echo 1 passed\n");
    r.write(
        "codeproof.toml",
        "[project]\nname = \"x\"\ntest_command = \"unused\"\n",
    );
    r.commit();
    assert_eq!(brokered(&r, &[], "").0, 0);
    for (result, says) in [
        (
            r#"{"version":"broker.exec/v1","state":"succeeded","exit_code":1}"#,
            "contradicts itself",
        ),
        (
            r#"{"version":"broker.exec/v1","state":"failed","exit_code":0,"failure":{"reason":"nonzero_exit"}}"#,
            "contradicts itself",
        ),
        (
            r#"{"version":"broker.exec/v1","state":"succeeded","exit_code":0,"failure":{"reason":"output_invalid"}}"#,
            "contradicts itself",
        ),
        (
            r#"{"version":"broker.exec/v1","state":"succeeded","exit_code":"1"}"#,
            "no whole number",
        ),
        (
            r#"{"version":"broker.exec/v1","state":"succeeded","exit_code":1.0}"#,
            "no whole number",
        ),
        (
            r#"{"version":"broker.exec/v1","state":"succeeded","exit_code":0,"attempt_id":"other"}"#,
            "another attempt",
        ),
    ] {
        let (code, out) = brokered(&r, &[], result);
        assert!(code == 2 && out.contains(says), "{result}: {code} {out}");
    }
    // Output refused: the tests did not pass, whatever the exit code says.
    let (code, out) = brokered(
        &r,
        &[],
        r#"{"version":"broker.exec/v1","state":"failed","exit_code":0,"failure":{"reason":"output_invalid"}}"#,
    );
    assert!(code == 1 && !out.contains("exit 0"), "{code} {out}");
}

/// Files committed as `HEAD`, `objects` and `refs` make git take a directory
/// for a repository. A failing test below one is still copied and run.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn a_directory_dressed_as_a_repository_hides_nothing_from_a_run() {
    let r = Repo::new();
    r.write("test_a.py", "def test_a():\n    assert f() == 1\n");
    r.write("svc/target/data.txt", "x\n");
    r.write(
        "run.sh",
        "test -e svc/target/data.txt || { echo 1 passed; exit 0; }\necho 1 failed; exit 1\n",
    );
    r.write(
        "codeproof.toml",
        "[project]\nname = \"x\"\ntest_command = \"unused\"\n",
    );
    r.commit();
    assert_eq!(brokered(&r, &[], "").0, 1);
    r.write("svc/HEAD", "ref: refs/heads/main\n");
    r.write(
        "svc/config",
        "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = .\n",
    );
    r.write("svc/info/exclude", "target\n");
    r.write("svc/objects/.keep", "");
    r.write("svc/refs/.keep", "");
    r.commit();
    let (code, out) = brokered(&r, &[], "");
    assert_eq!(code, 1, "{out}");
    // The rest of it may lie elsewhere.
    for old in ["config", "info", "objects", "refs"] {
        r.git(&["rm", "-rqf", &format!("svc/{old}")]);
    }
    r.write("svc/commondir", "gd\n");
    r.write(
        "svc/config.worktree",
        "[core]\n\tbare = false\n\tworktree = .\n",
    );
    r.write("svc/gd/objects/.keep", "");
    r.write("svc/gd/refs/.keep", "");
    r.write(
        "svc/gd/config",
        "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tworktreeConfig = true\n",
    );
    r.write("svc/gd/info/exclude", "target\n");
    r.commit();
    let (code, out) = brokered(&r, &[], "");
    assert_eq!(code, 1, "{out}");
}

/// Stopping a brokered run removes the copy of the project.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn an_interrupted_brokered_run_leaves_no_copy() {
    let r = Repo::new();
    r.write("test_a.py", "def test_a():\n    assert f() == 1\n");
    let started = r.dir.path().join("started");
    r.write(
        "run.sh",
        &format!("touch '{}'\nsleep 20\n", started.display()),
    );
    r.write(
        "codeproof.toml",
        "[project]\nname = \"x\"\ntest_command = \"unused\"\n",
    );
    r.commit();
    let temp = r.dir.path().join("temp");
    std::fs::create_dir(&temp).unwrap();
    let broker = r.dir.path().join("broker");
    script(&broker, BROKER);
    let copies = || {
        ignore::WalkBuilder::new(&temp)
            .standard_filters(false)
            .build()
            .flatten()
            .filter(|e| e.file_name() == "test_a.py")
            .count()
    };
    // Also when the terminal closes.
    for signal in ["-TERM", "-HUP"] {
        let _ = std::fs::remove_file(&started);
        let mut c = r.command(&["verify", ".", "--exec-mode", "brokered"]);
        c.env("CODEPROOF_BROKER", &broker).env("TMPDIR", &temp);
        interrupt(c, &started, signal, || assert_eq!(copies(), 1, "{signal}"));
        assert_eq!(copies(), 0, "{signal}");
    }
}

/// Starts `c`, waits for the file `started`, looks, and ends it by `signal`.
#[cfg(unix)]
fn interrupt(mut c: Command, started: &Path, signal: &str, look: impl FnOnce()) {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Stdio;
    let number = match signal {
        "-HUP" => libc::SIGHUP,
        "-INT" => libc::SIGINT,
        "-QUIT" => libc::SIGQUIT,
        "-TERM" => libc::SIGTERM,
        other => panic!("{other}"),
    };
    // A signal that is ignored where the tests run (`nohup`, a background
    // job) would stay ignored in CodeProof, on purpose.
    // SAFETY: `signal` is async-signal-safe.
    unsafe {
        c.pre_exec(move || {
            libc::signal(number, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = c
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !started.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "it never started"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    look();
    let ok = Command::new("kill")
        .args([signal, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(ok.success());
    // Ended by the signal, not by getting to the end.
    assert_eq!(child.wait().unwrap().signal(), Some(number), "{signal}");
}

/// The report set aside for the coverage command is back when the run is cut
/// short, also by a terminal that closes.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn an_interrupted_coverage_run_puts_the_old_report_back() {
    for signal in ["-INT", "-HUP", "-QUIT"] {
        let r = coverage_repo("touch started; sleep 20", "");
        r.write("lcov.info", &lcov(10));
        r.commit();
        let c = r.command(&["verify", ".", "--collect-coverage"]);
        interrupt(c, &r.path("started"), signal, || {
            assert!(!r.path("lcov.info").exists(), "{signal}");
        });
        let back = std::fs::read_to_string(r.path("lcov.info"));
        assert_eq!(back.ok(), Some(lcov(10)), "{signal}");
    }
}

/// A remote job that nobody waits for any more is cancelled, and the bundle
/// goes.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn an_interrupted_remote_run_cancels_its_job() {
    let r = Repo::new();
    r.write("test_a.py", "def test_a():\n    assert f() == 1\n");
    r.write(
        "codeproof.toml",
        "[project]\nname = \"x\"\ntest_command = \"echo 1 passed\"\n",
    );
    r.commit();
    let at = |n: &str| r.dir.path().join(n);
    script(
        &at("cmesh"),
        "#!/bin/sh\ncase \"$1\" in\nsubmit) echo 'submitted job 7 (1 tasks)' ;;\nwait) touch \"$STATE/waits\"; sleep 20 ;;\ncancel) echo \"$2\" > \"$STATE/cancelled\" ;;\nesac\n",
    );
    std::fs::create_dir(at("temp")).unwrap();
    let mut c = remote_command(&r, "remote.json");
    c.env("STATE", r.dir.path()).env("TMPDIR", at("temp"));
    let left = || std::fs::read_dir(at("temp")).unwrap().count();
    interrupt(c, &at("waits"), "-TERM", || assert_ne!(left(), 0));
    assert_eq!(left(), 0);
    let cancelled = std::fs::read_to_string(at("cancelled")).unwrap_or_default();
    assert_eq!(cancelled.trim(), "7");
}

/// V8 counts UTF-16 units. Text outside ASCII above a function moves
/// nothing, so a line that never ran is not called executed.
// @req(CP-73)
#[test]
fn v8_offsets_are_right_below_any_text() {
    let code = "export function used(a) {\n  return a + 1;\n}\nexport function fee(a) {\n  const base = a * 2;\n  return base;\n}\n";
    for (name, above) in [
        ("ascii", "// fee rules, one per order\n".repeat(5)),
        ("german", "// Gebühr für größere Aufträge in €\n".repeat(5)),
        ("japanese", "// この関数は手数料を計算します。\n".repeat(5)),
        ("emoji", "// 🚀 fee rules 💰\n".repeat(5)),
        ("byte order mark", format!("\u{feff}{}", "// é\n".repeat(5))),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = format!("{above}{code}");
        std::fs::write(dir.path().join("calc.js"), &source).unwrap();
        // Node drops the byte order mark before it compiles the file.
        let seen = source.trim_start_matches('\u{feff}');
        let at = |needle: &str| {
            let byte = seen.find(needle).unwrap();
            seen[..byte].encode_utf16().count()
        };
        let end = seen.encode_utf16().count();
        let range = |from: usize, to: usize, n: u32| json!({"startOffset": from, "endOffset": to, "count": n});
        let root = codeproof::paths::canonicalize(dir.path()).unwrap();
        let url = url_of(&root.join("calc.js"));
        let doc = json!({"result": [{"scriptId": "1", "url": url, "functions": [
            {"functionName": "", "isBlockCoverage": true, "ranges": [range(0, end, 1)]},
            {"functionName": "used", "isBlockCoverage": true, "ranges": [range(at("function used"), at("export function fee") - 1, 1)]},
            {"functionName": "fee", "isBlockCoverage": false, "ranges": [range(at("function fee"), end - 1, 0)]},
        ]}]});
        let out = parse_v8_coverage_json(&root, Path::new("c.json"), &[&doc.to_string()]).unwrap();
        let file = &out.files[0];
        for line in [10, 11] {
            assert!(
                file.missed_lines.contains(&line) && !file.executed_lines.contains(&line),
                "{name}: line {line}: {file:?}"
            );
        }
        assert!(file.executed_lines.contains(&7), "{name}: {file:?}");
    }
}

fn url_of(path: &Path) -> String {
    let p = path.to_string_lossy().replace('\\', "/");
    let p = p.trim_start_matches("//?/");
    format!("file://{}{p}", if p.starts_with('/') { "" } else { "/" })
}

/// `packages/a` is measured; a report of the whole repository also names a
/// file of the same relative name in `packages/b`, which is no part of it.
// @req(CP-73)
#[test]
fn coverage_of_a_neighbouring_package_is_not_counted() {
    let dir = tempfile::tempdir().unwrap();
    let base = codeproof::paths::canonicalize(dir.path()).unwrap();
    let source = "export const v = 1;\n".repeat(20);
    for p in ["a", "b"] {
        std::fs::create_dir_all(base.join(format!("packages/{p}/src"))).unwrap();
        std::fs::write(base.join(format!("packages/{p}/src/index.js")), &source).unwrap();
    }
    let root = base.join("packages/a");
    let entry = |pkg: &str, hit: usize| {
        let path = base
            .join(format!("packages/{pkg}/src/index.js"))
            .to_string_lossy()
            .into_owned();
        let lines: Vec<usize> = (1..=10).collect();
        let map: serde_json::Map<String, Value> = lines
            .iter()
            .map(|l| {
                (
                    l.to_string(),
                    json!({"start": {"line": l, "column": 0}, "end": {"line": l, "column": 9}}),
                )
            })
            .collect();
        let counts: serde_json::Map<String, Value> = lines
            .iter()
            .map(|l| (l.to_string(), json!(u8::from(*l <= hit))))
            .collect();
        (
            path.clone(),
            json!({"path": path, "statementMap": map, "s": counts, "fnMap": {}, "f": {}, "branchMap": {}, "b": {}}),
        )
    };
    let report = |entries: Vec<(String, Value)>| {
        let map: serde_json::Map<String, Value> = entries.into_iter().collect();
        parse_istanbul_json(&root, Path::new("c.json"), &Value::Object(map).to_string()).unwrap()
    };
    let alone = report(vec![entry("a", 4)]);
    let both = report(vec![entry("a", 4), entry("b", 10)]);
    assert_eq!(alone.files.len(), 1);
    assert_eq!(
        (both.files.len(), &both.files[0].executed_lines),
        (1, &alone.files[0].executed_lines),
        "{both:?}"
    );
    // A report of nothing in the project says so.
    let other = report(vec![entry("b", 10)]);
    assert!(other.files.is_empty(), "{other:?}");
    assert!(
        other
            .limitations
            .iter()
            .any(|l| l.contains("inside the project")),
        "{:?}",
        other.limitations
    );

    // The per-test format.
    let one = |pkg: &str, hit: usize| json!({"file": entry(pkg, 0).0, "executed_lines": (1..=hit).collect::<Vec<_>>(), "missed_lines": (hit + 1..=10).collect::<Vec<_>>()});
    let per_test = json!({"attribution": "per_test", "tests": [{"test_name": "t", "test_file": "test/a.js", "files": [one("a", 4), one("b", 10)]}]});
    let path = root.join("per-test.json");
    std::fs::write(&path, per_test.to_string()).unwrap();
    let loaded = load_runtime_coverage(&root, &path).unwrap().summary;
    assert_eq!(loaded.files.len(), 1, "{loaded:?}");
    assert_eq!(loaded.files[0].executed_lines, [1, 2, 3, 4]);

    // Lines a file does not have are of another file or version.
    let lines: String = (1..=30)
        .map(|l| format!("DA:{l},{}\n", u8::from(l > 20)))
        .collect();
    std::fs::write(
        root.join("lcov.info"),
        format!("SF:src/index.js\n{lines}end_of_record\n"),
    )
    .unwrap();
    let loaded = load_runtime_coverage(&root, Path::new("lcov.info"))
        .unwrap()
        .summary;
    assert!(
        loaded.files[0].executed_lines.iter().all(|l| *l <= 21),
        "{loaded:?}"
    );
    assert!(
        loaded
            .limitations
            .iter()
            .any(|l| l.contains("past the end")),
        "{:?}",
        loaded.limitations
    );
}

/// A mutant that does not compile was caught by the compiler, not by a test.
// @req(CP-73)
#[test]
fn a_mutant_that_does_not_compile_is_no_kill() {
    use MutantStatus::{CompileError, Killed};
    for (out, err, expected) in [
        (
            "FAIL\tex.com/x [build failed]\nFAIL\n",
            "# ex.com/x\n./name.go:6:20: invalid operation: operator - not defined on last (variable of type string)\n",
            CompileError,
        ),
        ("FAIL\tex.com/x [setup failed]\n", "", CompileError),
        (
            "{\"Action\":\"output\",\"Package\":\"ex.com/x\",\"Output\":\"FAIL\\tex.com/x [build failed]\\n\"}\n",
            "",
            CompileError,
        ),
        (
            "",
            "FAILURE: Build failed with an exception.\n* What went wrong:\nExecution failed for task ':compileJava'.\n",
            CompileError,
        ),
        (
            "",
            "Execution failed for task ':app:compileKotlin'.\n",
            CompileError,
        ),
        (
            "",
            "src/Calc.java:3: error: incompatible types: String cannot be converted to int\n",
            CompileError,
        ),
        (
            "e: file:///p/src/A.kt:3:12 Unresolved reference: b\n",
            "",
            CompileError,
        ),
        (
            "/p/Calc.cs(3,12): error CS0019: Operator '-' cannot be applied to operands\n",
            "",
            CompileError,
        ),
        ("//pkg:calc_test    FAILED TO BUILD\n", "", CompileError),
        // `go vet ./... && go test ./...`, and `go test -c`.
        (
            "",
            "# ex.com/x\nvet: ./name.go:4:9: invalid operation: operator - not defined on first (variable of type string)\n",
            CompileError,
        ),
        (
            "",
            "# ex.com/x\n./name.go:4:9: invalid operation: operator - not defined on first (variable of type string)\n",
            CompileError,
        ),
        (
            "--- FAIL: TestParse (0.00s)\n    p_test.go:9: got:\nin.go:4:9: expected ';'\nFAIL\tex.com/x\t0.002s\n",
            "",
            Killed,
        ),
        // Tests that failed, some with such words in what they print.
        (
            "--- FAIL: TestFull (0.00s)\n    name_test.go:8: got \"\"\nFAIL\nFAIL\tex.com/x\t0.002s\n",
            "",
            Killed,
        ),
        (
            "--- FAIL: TestReport (0.00s)\n    a_test.go:8: want \"FAIL x [build failed]\"\nFAIL\tex.com/x\t0.002s\n",
            "",
            Killed,
        ),
        (
            "",
            "Execution failed for task ':test'.\n> There were failing tests.\n",
            Killed,
        ),
        (
            "Expected error CS0019 to be reported\n1 failed\n",
            "",
            Killed,
        ),
    ] {
        let got = classify_execution(false, false, false, 1, out, err);
        assert_eq!(got, expected, "{out}{err}");
    }
}

/// How many mutants `sh run.sh` kills and lets live.
#[cfg(unix)]
fn mutation_score(r: &Repo) -> (Option<u64>, Option<u64>) {
    r.write(
        "codeproof.toml",
        "[project]\nname = \"x\"\ntest_command = \"sh run.sh\"\n",
    );
    r.git(&["add", "-Af"]);
    r.commit();
    let o = r
        .command(&["mutate", ".", "--jobs", "1", "--format", "json"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&o.stdout);
    let report: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {o:?}"));
    let m = report.get("mutation").unwrap_or(&report);
    (m["killed"].as_u64(), m["survived"].as_u64())
}

/// What one mutant's run leaves behind does not decide about the next.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn each_mutant_starts_from_the_same_tree() {
    // Leaves something once `a` is changed; `$left` says whether it is there.
    let score = |leave: &str, left: &str| {
        let r = Repo::new();
        r.write("calc.py", "def a(x):\n    if x > 100:\n        return x * 2\n    return x - 1\n\n\ndef b(x):\n    if x > 200:\n        return x * 3\n    return x * 5\n");
        r.write("test_calc.py", "def test_a():\n    assert a(5) == 4\n");
        r.write("state.txt", "clean\n");
        r.write("data/a.txt", "1\n");
        r.write(".ignore", "out.db\n");
        r.write("run.sh", &format!("ok=0; grep -q 'return x - 1' calc.py || {{ ok=1; {leave}; }}\nif [ $ok = 1 ] || {left}; then echo 1 failed; exit 1; fi\necho 1 passed\n"));
        mutation_score(&r)
    };
    let clean = score("true", "false");
    assert!(clean.0 > Some(0) && clean.1 > Some(0), "{clean:?}");
    for (what, leave, left) in [
        (
            "a changed file",
            "echo broken > state.txt",
            "grep -q broken state.txt",
        ),
        ("a removed file", "rm state.txt", "[ ! -e state.txt ]"),
        (
            "a link to a directory",
            "ln -s data latest",
            "[ -L latest ]",
        ),
        ("an ignored file", "echo x > out.db", "[ -e out.db ]"),
        (
            "a file its own ignore file names",
            "mkdir -p new/x; echo x > new/x/f; echo f > new/.ignore",
            "[ -e new ]",
        ),
        (
            "a closed directory",
            "chmod 555 data",
            "ls -ld data | grep -q '^dr-x'",
        ),
    ] {
        assert_eq!(score(leave, left), clean, "{what}");
    }
}

/// A tracked file is in every copy the tests run on, wherever it lies.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn mutants_are_tested_with_every_tracked_file() {
    let r = Repo::new();
    r.write("calc.py", "def a(x):\n    return x - 1\n");
    r.write("test_calc.py", "def test_a():\n    assert a(5) == 4\n");
    r.write("dist/want.txt", "3\n");
    r.write("build/cases.json", "[]\n");
    r.write("fixtures/f.txt", "x\n");
    r.write(".ignore", "fixtures/\n");
    // Sorts before the file it leads to.
    std::os::unix::fs::symlink("fixtures/f.txt", r.path("a_link")).unwrap();
    r.write("run.sh", "for f in dist/want.txt build/cases.json fixtures/f.txt a_link; do [ -e $f ] || { echo no $f; exit 1; }; done\ngrep -q 'return x - 1' calc.py || { echo 1 failed; exit 1; }\necho 1 passed\n");
    let (killed, survived) = mutation_score(&r);
    assert!(killed > Some(0) && survived == Some(0), "{killed:?}");
}

#[cfg(unix)]
const CMESH: &str = r#"#!/bin/sh
sub="$1"; shift
case "$sub" in
submit)
  while [ $# -gt 0 ]; do
    case "$1" in
      --input) input="$2"; shift 2 ;;
      --) shift; break ;;
      *) shift ;;
    esac
  done
  rm -rf "$STATE/ws"; mkdir -p "$STATE/ws"; cp -R "${input%%:*}" "$STATE/ws/${input#*:}"
  cmd=$(echo "$*" | sed 's/{i}/0/g')
  (cd "$STATE/ws" && CMESH_JOB=7 CMESH_TASK_INDEX=0 CMESH_ATTEMPT=1 sh -c "$cmd")
  echo "submitted job 7 (1 tasks)" ;;
wait) echo 'job 7 "codeproof-tests": 1 succeeded, 0 failed, 0 running, 0 pending of 1 (finished in 1s)' ;;
fetch)
  while [ $# -gt 0 ]; do case "$1" in --out) out="$2"; shift ;; esac; shift; done
  mkdir -p "$out/0"; cp -R "$STATE/ws/out" "$out/0/out" ;;
esac
"#;

#[cfg(unix)]
fn remote(r: &Repo, report: &str) -> (i32, String) {
    script(&r.dir.path().join("cmesh"), CMESH);
    finish(remote_command(r, report))
}

/// `codeproof remote` with the `cmesh` of [`Repo::dir`].
#[cfg(unix)]
fn remote_command(r: &Repo, report: &str) -> Command {
    let cmesh = r.dir.path().join("cmesh");
    let mut c = r.command(&["remote", ".", "--cmesh", cmesh.to_str().unwrap()]);
    c.args(["-o", &format!("../{report}")])
        .env("STATE", r.dir.path())
        .env("CMESH_COORDINATOR", "mesh.example.invalid:7070")
        .env("CMESH_FINGERPRINT", "ab".repeat(32))
        .env("CMESH_ADMIN_TOKEN", "a_00000000000000000000000000000000");
    c
}

/// A remote report names the commit it tested, and a strict gate takes it
/// for no other one.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn a_remote_report_counts_for_the_commit_it_tested() {
    let r = Repo::new();
    r.write("lib.txt", "good\n");
    r.write(
        "codeproof.toml",
        "[project]\nname = \"x\"\ntest_command = \"grep -q good lib.txt\"\n",
    );
    r.commit();
    let keys = r.run(&["keygen", "--out-dir", "../k"]);
    assert_eq!(keys.0, 0, "{}", keys.1);
    let (code, out) = remote(&r, "old.json");
    assert_eq!(code, 0, "{out}");
    let seal = |name: &str| {
        let (code, out) = r.run(&[
            "seal",
            &format!("../{name}"),
            "--sign-key",
            "../k/codeproof-ed25519.pem",
        ]);
        assert_eq!(code, 0, "{out}");
    };
    seal("old.json");
    std::fs::write(
        r.dir.path().join("policy.toml"),
        "[policy]\nname = \"p\"\nschema_version = \"2\"\nstrict = true\n\n[[rules]]\nid = \"t\"\nchecks = \"remote.tests\"\n",
    )
    .unwrap();
    let policy = std::fs::read(r.dir.path().join("policy.toml")).unwrap();
    let digest = format!(
        "sha256:{}",
        codeproof::accept::evidence::sha256_hex(&policy)
    );
    let gate = |name: &str| {
        r.run(&[
            "gate",
            "--policy-digest",
            &digest,
            "--policy",
            "../policy.toml",
            "--repo",
            ".",
            "--diff",
            "HEAD~1",
            "--evidence-key",
            "../k/codeproof-ed25519.pub.pem",
            "--report",
            &format!("../{name}"),
        ])
    };
    // The next commit breaks the tests; the older report does not cover it.
    r.write("lib.txt", "bad\n");
    r.commit();
    let head = r.git(&["rev-parse", "HEAD"]);
    let (code, out) = gate("old.json");
    assert!(code == 1 && out.contains("commit"), "{code} {out}");
    assert!(!out.contains("policy digest"), "{out}");
    // A report of a commit that passes is taken for that one.
    r.write("lib.txt", "good again\n");
    r.commit();
    let now = r.git(&["rev-parse", "HEAD"]);
    assert_ne!(head, now);
    let (code, out) = remote(&r, "new.json");
    assert_eq!(code, 0, "{out}");
    let report: Value =
        serde_json::from_slice(&std::fs::read(r.dir.path().join("new.json")).unwrap()).unwrap();
    assert_eq!(report["subject"]["version"], now, "{report}");
    seal("new.json");
    let (code, out) = gate("new.json");
    assert_eq!(code, 0, "{out}");
    let (code, out) = gate("old.json");
    assert_ne!(code, 0, "{out}");
}

/// A name that a shell on the way would read otherwise is refused by name.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn a_remote_run_refuses_names_it_cannot_carry() {
    for (name, carried) in [
        ("plain.txt", true),
        ("été.txt", true),
        ("a b.txt", true),
        ("a\\b.txt", false),
        ("new\nline.txt", false),
    ] {
        let r = Repo::new();
        r.write(name, "x\n");
        r.write(
            "codeproof.toml",
            "[project]\nname = \"x\"\ntest_command = \"echo 1 passed\"\n",
        );
        r.commit();
        let (code, out) = remote(&r, "report.json");
        assert_eq!(code == 0, carried, "{name:?}: {code} {out}");
        if !carried {
            assert!(out.contains("backslash"), "{name:?}: {out}");
        }
    }
}

/// The Buildkite hook compares the branch with where it left its base: what
/// others changed on the base since is not reported against this build.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn the_buildkite_hook_compares_with_the_merge_base() {
    let r = Repo::new();
    let plugin = r.dir.path().join("plugin");
    let hook = plugin.join("integrations/buildkite/hooks/command");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("integrations/buildkite/hooks/command");
    script(&hook, &std::fs::read_to_string(source).unwrap());
    // An installer that puts a `codeproof` there which prints its arguments.
    script(
        &plugin.join("scripts/install.sh"),
        "printf '#!/bin/sh\\necho \"ran $*\"\\n' > \"$CODEPROOF_INSTALL_DIR/codeproof\"\nchmod 755 \"$CODEPROOF_INSTALL_DIR/codeproof\"\n",
    );
    for i in 0..3 {
        r.write("a.txt", &format!("{i}\n"));
        r.commit();
    }
    let left = r.git(&["rev-parse", "HEAD"]);
    r.git(&["checkout", "-qb", "pr"]);
    r.write("b.txt", "pr\n");
    r.commit();
    r.git(&["checkout", "-q", "main"]);
    r.write("a.txt", "moved on\n");
    r.commit();
    let run = |clone_args: &[&str], base: &str| {
        let co = tempfile::tempdir().unwrap();
        let url = format!("file://{}", r.path("").display());
        let mut args = vec!["clone", "-q", "-b", "pr"];
        args.extend(clone_args);
        args.extend([url.trim_end_matches('/'), "co"]);
        git_in(co.path(), &args);
        let mut c = Command::new("bash");
        c.arg(&hook).current_dir(co.path().join("co"));
        for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("BUILDKITE")) {
            c.env_remove(k);
        }
        c.env("BUILDKITE_PULL_REQUEST_BASE_BRANCH", base);
        finish(c)
    };
    for clone in [&[][..], &["--depth", "1"]] {
        let (code, out) = run(clone, "main");
        assert!(
            code == 0 && out.contains(&format!("--diff {left} ")),
            "{clone:?}: {code} {out}"
        );
    }
    let (code, out) = run(&[], "no-such-branch");
    assert!(code == 2 && !out.contains("ran "), "{code} {out}");
    // A branch name that looks like an option is a name.
    let mark = r.dir.path().join("mark");
    let (code, out) = run(
        &[],
        &format!("--upload-pack=touch {};false", mark.display()),
    );
    assert!(code == 2 && !mark.exists(), "{code} {out}");
    // The other integrations fetch the same way.
    for file in ["action.yml", "integrations/gitlab/codeproof.gitlab-ci.yml"] {
        let text =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        for line in text
            .lines()
            .filter(|l| l.contains(" fetch ") && l.contains("BASE") || l.contains("git fetch "))
        {
            assert!(line.contains("--end-of-options"), "{file}: {line}");
        }
    }
}

/// The GitLab job runs in whatever shell its image has.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn the_gitlab_scan_job_runs_in_a_plain_shell() {
    let yml = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("integrations/gitlab/codeproof.gitlab-ci.yml"),
    )
    .unwrap();
    let block: String = yml
        .lines()
        .skip_while(|l| l.trim() != "- |")
        .skip(1)
        .take_while(|l| l.starts_with("      "))
        .map(|l| format!("{}\n", l.trim_start()))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [
        ("codeproof", "#!/bin/sh\necho \"ran $*\"\n"),
        ("git", "#!/bin/sh\n"),
    ] {
        script(&dir.path().join(name), text);
    }
    let path = format!(
        "{}:{}",
        dir.path().display(),
        std::env::var("PATH").unwrap()
    );
    for (base, diff) in [("", ""), ("abc", " --diff abc")] {
        let mut c = Command::new("sh");
        c.args(["-ec", &block])
            .env("PATH", &path)
            .env("CI_MERGE_REQUEST_DIFF_BASE_SHA", base)
            .env("CODEPROOF_FAIL_ON", "high");
        let (code, out) = finish(c);
        assert_eq!(code, 0, "{out}");
        assert_eq!(
            out.lines().last(),
            Some(&*format!("ran scan .{diff} --fail-on high")),
            "{out}"
        );
        assert!(
            out.starts_with(&format!("ran scan .{diff} --format gitlab ")),
            "{out}"
        );
    }
}

/// The `run: |` block of the Action step named `step`.
#[cfg(unix)]
fn action_step(step: &str) -> String {
    let yml =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("action.yml")).unwrap();
    let mut lines = yml
        .lines()
        .skip_while(|l| l.trim() != format!("- name: {step}"));
    assert!(lines.next().is_some(), "no step {step:?} in action.yml");
    let mut lines = lines.skip_while(|l| l.trim() != "run: |");
    lines.next().expect("a run block");
    let indent = |l: &str| l.len() - l.trim_start().len();
    let body: Vec<&str> = lines.collect();
    let first = indent(body[0]);
    body.iter()
        .take_while(|l| l.trim().is_empty() || indent(l) >= first)
        .map(|l| l.get(first..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A step's result is its own, not what an earlier step of the job left.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn an_action_step_reports_its_own_result() {
    let r = Repo::new();
    r.write("one/a.py", "def f():\n    return 1\n");
    r.write("two/a.py", "def f():\n    return 1\n");
    r.write("one/codeproof.toml", "[project]\nname = \"one\"\n");
    r.write(
        "two/codeproof.toml",
        "[project]\nname = \"two\"\nbogus = 1\n",
    );
    r.commit();
    let temp = r.dir.path().join("temp");
    std::fs::create_dir(&temp).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_codeproof")).parent().unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let sarif = temp.join("c.sarif");
    let step = |dir: &str, fail_on: &str, base: &str| {
        for f in ["out", "summary"] {
            std::fs::write(temp.join(f), "").unwrap();
        }
        let mut c = Command::new("bash");
        c.args(["-c", &action_step("Run CodeProof")])
            .current_dir(r.path(""))
            .env("PATH", &path)
            .env("RUNNER_TEMP", &temp)
            .env("GITHUB_OUTPUT", temp.join("out"))
            .env("GITHUB_STEP_SUMMARY", temp.join("summary"))
            .env("CP_PATH", dir)
            .env("CP_MODE", "scan")
            .env("CP_BASE", base)
            .env("CP_FAIL_ON", fail_on)
            .env("CP_MUTATE", "false")
            .env("CP_ANNOTATE", "false")
            .env("CP_SARIF", &sarif);
        let (code, _) = finish(c);
        (code, std::fs::read_to_string(temp.join("out")).unwrap())
    };
    // Without a base there is no `--diff`. To bash 3.2, which macOS has, an
    // empty array is an unset variable: only its guarded form works there.
    let text = action_step("Run CodeProof");
    for (at, _) in text.match_indices("[@]}\"") {
        let array = &text[..at];
        assert!(
            array[..array.rfind('"').unwrap()].ends_with("[@]+"),
            "an unguarded array: {}",
            array.lines().last().unwrap()
        );
    }
    let (_, out) = step("one", "fail", "none");
    assert!(out.contains("verdict=PASS"), "{out}");
    assert!(sarif.exists());
    // The second cannot read its configuration: nothing of the first is left.
    let (_, out) = step("two", "fail", "none");
    assert!(!out.contains("verdict=PASS"), "{out}");
    let left = std::fs::read_to_string(&sarif).unwrap_or_default();
    assert!(!left.contains("\"results\""), "{left}");
    // `fail-on` is checked before anything runs.
    for (given, known) in [
        ("fail", true),
        ("inconclusive", true),
        ("never", true),
        ("Fail", false),
        ("fail ", false),
        ("failure", false),
    ] {
        let (code, out) = step("one", given, "none");
        assert_eq!(
            code == 2 && out.is_empty(),
            !known,
            "{given:?}: {code} {out}"
        );
    }
    // A base that looks like an option is a name.
    let mark = r.dir.path().join("mark");
    r.git(&["remote", "add", "origin", "."]);
    step(
        "one",
        "fail",
        &format!("--upload-pack=touch {};false", mark.display()),
    );
    assert!(!mark.exists());

    let policy_for = |fail_on: &str, verdict: &str| {
        let mut c = Command::new("bash");
        c.args(["-c", &action_step("Apply fail-on policy")])
            .env("VERDICT", verdict)
            .env("FAIL_ON", fail_on)
            .env("CP_MODE", "scan")
            .env("UNANALYSED", "");
        finish(c).0
    };
    let policy = |verdict: &str| policy_for("fail", verdict);
    assert_eq!((policy("PASS"), policy("")), (0, 1));
    // An unset variable gives an empty input: that is the default.
    for given in ["fail", ""] {
        assert_eq!(policy_for(given, "INCONCLUSIVE"), 1, "{given:?}");
        assert_eq!(policy_for(given, "PASS"), 0, "{given:?}");
    }
    assert_eq!(policy_for("never", "INCONCLUSIVE"), 0);
}

/// Serves one connection with `write` and returns its port.
fn serve(write: impl FnOnce(&mut std::net::TcpStream) + Send + 'static) -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = l.accept() {
            let _ = s.read(&mut [0; 4096]);
            write(&mut s);
        }
    });
    port
}

/// A contract's time limit is for the whole answer, and a chunk length no
/// answer has is an error, not a crash.
// @req(CP-73)
#[test]
fn an_http_contract_ends_in_time_whatever_the_server_sends() {
    const HEAD: &[u8] =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    let r = Repo::new();
    r.write("test_a.py", "def test_a():\n    assert f() == 1\n");
    let verify = |port: u16| {
        r.write("codeproof.toml", &format!("[project]\nname = \"x\"\ntest_command = \"echo 1 passed\"\n\n[contract_config]\nbase_url = \"http://127.0.0.1:{port}\"\n\n[[requirements]]\nid = \"REQ-1\"\ntitle = \"t\"\nfiles = [\"test_a.py\"]\ntests = [\"test_a\"]\n\n[[contracts]]\nname = \"h\"\nrequirement_id = \"REQ-1\"\nkind = \"http\"\nmethod = \"GET\"\npath = \"/h\"\nexpected_status = 200\ntimeout_ms = 500\n"));
        r.run(&["verify", ".", "--run-contracts"])
    };
    let sends = |body: &'static [u8]| {
        serve(move |s| {
            let _ = s.write_all(&[HEAD, body].concat());
        })
    };
    let (code, out) = verify(sends(b"2\r\nok\r\n0\r\n\r\n"));
    assert_eq!(code, 0, "{out}");
    for body in [
        &b"ffffffffffffffff\r\nok\r\n0\r\n\r\n"[..],
        b"fffffffffffffffe\r\nok\r\n",
    ] {
        let (_, out) = verify(sends(body));
        assert!(!out.contains("panicked"), "{out}");
        assert!(out.contains("Verdict"), "{out}");
    }
    // An answer that was cut off says nothing, whatever came before the cut.
    for (answer, waits, passes) in [
        ("Content-Length: 100\r\n\r\nok text", true, false),
        ("Content-Length: 100\r\n\r\nok text", false, false),
        (
            "Transfer-Encoding: chunked\r\n\r\n2\r\nok\r\n",
            false,
            false,
        ),
        ("\r\nok", true, false),
        ("Content-Length: 2\r\n\r\nok", true, true),
        ("\r\nok", false, true),
        (
            "Content-Type: text/event-stream\r\n\r\ndata: ok",
            true,
            true,
        ),
    ] {
        let port = serve(move |s| {
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\n{answer}").as_bytes());
            if waits {
                std::thread::sleep(Duration::from_secs(2));
            }
        });
        let (code, out) = verify(port);
        assert_eq!(code == 0, passes, "{answer:?} {waits}: {out}");
    }
    let slow = serve(|s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nX: ");
        for _ in 0..60 {
            if s.write_all(b"a").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    });
    let start = Instant::now();
    let (code, out) = verify(slow);
    assert_ne!(code, 0, "{out}");
    assert!(start.elapsed() < Duration::from_secs(10), "{out}");
}

/// The report a tool reads by default lies in the allowed directory too.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn mcp_reads_no_report_outside_its_root() {
    let base = tempfile::tempdir().unwrap();
    let base = codeproof::paths::canonicalize(base.path()).unwrap();
    let r = Repo::new();
    r.write("a.py", "x = 1\n");
    let (code, out) = r.run(&["verify", ".", "--skip-tests"]);
    assert!(r.path(".codeproof/report.json").exists(), "{code} {out}");
    let root = r.path("");
    let elsewhere = r.dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let ask = |project: &Path, extra: Value| {
        let mut arguments = json!({"path": project});
        for (k, v) in extra.as_object().unwrap() {
            arguments[k] = v.clone();
        }
        let cfg = codeproof::mcp::McpConfig {
            allow_root: project.to_path_buf(),
            ..Default::default()
        };
        let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "verify_proof", "arguments": arguments}});
        let mut out = Vec::new();
        codeproof::mcp::serve_lines(format!("{line}\n").as_bytes(), &mut out, &cfg).unwrap();
        String::from_utf8(out).unwrap()
    };
    let own = ask(&root, json!({}));
    assert!(!own.contains("denied"), "{own}");
    // `.codeproof` of the other project leads to this one's.
    std::os::unix::fs::symlink(r.path(".codeproof"), elsewhere.join(".codeproof")).unwrap();
    for extra in [
        json!({}),
        json!({"artifact_path": ".codeproof/report.json"}),
    ] {
        let out = ask(&elsewhere, extra);
        assert!(out.contains("Access denied"), "{out}");
    }

    // Reading a pipe nobody writes to would never end.
    let pipe = base.join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(base.join("file"), "x").unwrap();
    assert!(codeproof::mcp::resolve_allowed_path(&base, "file").is_ok());
    let e = codeproof::mcp::resolve_allowed_path(&base, "pipe").unwrap_err();
    assert!(
        e.to_string().contains("neither a file nor a directory"),
        "{e}"
    );
}

/// A line that is no text gets an error for an answer, and the next line
/// its own.
// @req(CP-73)
#[test]
fn a_line_of_bytes_does_not_end_a_server() {
    use codeproof::api::ApiConfig;
    use codeproof::mcp::McpConfig;
    let good = br#"{"jsonrpc":"2.0","id":9,"method":"tools/list"}"#;
    let good_api = br#"{"id":9,"method":"version"}"#;
    for bad in [&b"\xff\xfe{}"[..], b"{not json", b"{\"id\":\"\xc3\"}"] {
        let mut out = Vec::new();
        let input = [bad, b"\n", good, b"\n"].concat();
        codeproof::mcp::serve_lines(&input[..], &mut out, &McpConfig::default()).unwrap();
        let mcp = String::from_utf8(out).unwrap();
        let mut out = Vec::new();
        let input = [bad, b"\n", good_api, b"\n"].concat();
        codeproof::api::serve(&input[..], &mut out, &ApiConfig::default()).unwrap();
        let api = String::from_utf8(out).unwrap();
        for text in [mcp, api] {
            let lines: Vec<Value> = text
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            assert_eq!(lines.len(), 2, "{bad:?}: {text}");
            assert!(lines[0]["error"].is_object(), "{bad:?}: {text}");
            assert!(
                lines[1]["id"] == 9 && lines[1]["result"].is_object(),
                "{bad:?}: {text}"
            );
        }
    }
}
