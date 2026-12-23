//! 1.0.0-rc.6: which coverage counts, when no test ran, what a change to a
//! workspace reaches, and what the contracts and integrations do (CP-74, the
//! execution part of the 1.0.0-rc.5 audit). Every refusal is checked beside
//! a control.

use codeproof::config::ContractSpec;
use codeproof::contracts::{ContractRunConfig, run_requirement_contracts};
use codeproof::exec::ExecutionPolicy;
use codeproof::model::{ContractOutcome, ExecutionMode};
use codeproof::runner::detect_zero_tests;
use codeproof::runtime::load_runtime_coverage;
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

/// A report in which the first `hit` of the ten lines were executed.
#[cfg(unix)]
fn lcov(hit: usize) -> String {
    let lines: String = [1, 2, 3, 6, 7, 8, 9, 11, 12, 13]
        .iter()
        .enumerate()
        .map(|(i, l)| format!("DA:{l},{}\n", u8::from(i < hit)))
        .collect();
    format!("SF:src/calc.py\n{lines}end_of_record\n")
}

#[cfg(unix)]
fn interrupt(mut c: Command, started: &Path, signal: &str, look: impl FnOnce()) {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Stdio;
    let number = match signal {
        "-TERM" => libc::SIGTERM,
        "-KILL" => libc::SIGKILL,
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

/// `src/pricing.ts`, whose `refund` (lines 16 to 21) no test calls.
const PRICING: &str = r#"// Prices are integers, in cents. All the rounding rules are in this module.
// See the finance handbook for the meaning of every tier; keep in step with it.
export interface Order {
  id: string;
  cents: number;
  tier: "gold" | "silver" | "none";
  country: string;
  createdAt: Date;
}

export function total(o: Order): number {
  return o.cents;
}

export function refund(o: Order): number {
  if (o.tier === "gold") {
    return o.cents;
  }
  return o.cents * 2;
}
"#;

/// The executed and the missed lines of `src/pricing.ts` by the document
/// that Node wrote for it under a loader.
fn lines_by(document: &str) -> Result<(Vec<usize>, Vec<usize>), String> {
    lines_of(document, "src/pricing.ts", PRICING)
}

fn lines_of(document: &str, file: &str, text: &str) -> Result<(Vec<usize>, Vec<usize>), String> {
    let r = Repo::new();
    r.write(file, text);
    let root = r.path("").canonicalize().unwrap();
    let root = root.display().to_string().replace('\\', "/");
    let root = root.trim_start_matches("//?/").trim_end_matches('/');
    let slash = if root.starts_with('/') { "" } else { "/" };
    let mut document: Value =
        serde_json::from_str(&document.replace("{ROOT}", &format!("{slash}{root}"))).unwrap();
    // Below a text without its types Node adds a comment with the name of the
    // script, which is as long as the path of the directory makes it.
    let length = text.encode_utf16().count();
    let mapped = document["source-map-cache"].clone();
    for script in document["result"].as_array_mut().unwrap() {
        let url = script["url"].as_str().unwrap().to_string();
        let end = &mut script["functions"][0]["ranges"][0]["endOffset"];
        if mapped[&url]["data"].is_null() && end.as_u64() > Some(length as u64) {
            *end = json!(length + "\n\n//# sourceURL=".len() + url.encode_utf16().count());
        }
    }
    let document = document.to_string();
    // In a directory, as Node writes them, and as one file.
    r.write("cov/coverage-1-1-0.json", &document);
    let of = |path: &str| {
        let got = load_runtime_coverage(&r.path(""), Path::new(path));
        let got = got.map_err(|e| format!("{e:#}"))?;
        let file = got.summary.files.iter().find(|f| f.file == file);
        let file = file.expect("the file");
        Ok((file.executed_lines.clone(), file.missed_lines.clone()))
    };
    let both = [of("cov"), of("cov/coverage-1-1-0.json")];
    if let [Ok(a), Ok(b)] = &both {
        assert_eq!(a, b);
    }
    assert_eq!(both[0].is_ok(), both[1].is_ok());
    both.into_iter().next().unwrap()
}

const PYTEST_RAN: &str = "collected 2 items\n\n====== 1 passed, 1 deselected in 0.01s ======\n";

// E1: the offsets are of the text that the loader made, and were looked up
// in the file on disk: a function no test calls stood there as executed.
// @req(CP-74)
#[test]
fn v8_coverage_of_a_transformed_file_is_mapped_back() {
    for (loader, document) in [
        // Types are replaced with spaces: every offset stays.
        (
            "--experimental-strip-types",
            include_str!("data/rc6_coverage/strip.json"),
        ),
        (
            "--experimental-transform-types",
            include_str!("data/rc6_coverage/transform.json"),
        ),
        ("tsx", include_str!("data/rc6_coverage/tsx.json")),
    ] {
        let (executed, missed) = lines_by(document).unwrap();
        assert!(executed.contains(&12), "{loader}: {executed:?}");
        for line in [16, 17, 19] {
            assert!(missed.contains(&line), "{loader}: {missed:?}");
            assert!(!executed.contains(&line), "{loader}: {executed:?}");
        }
    }
    // Without the map nothing leads back: an error, not a guess.
    let mut document: Value =
        serde_json::from_str(include_str!("data/rc6_coverage/tsx.json")).unwrap();
    for (_, kept) in document["source-map-cache"].as_object_mut().unwrap() {
        kept["data"] = Value::Null;
    }
    let why = lines_by(&document.to_string()).unwrap_err();
    assert!(why.contains("nyc"), "{why}");
    // What a compiler wrote to disk has a map too, and its own offsets.
    let mut document: Value =
        serde_json::from_str(include_str!("data/rc6_coverage/strip.json")).unwrap();
    let url = document["result"][0]["url"].as_str().unwrap().to_string();
    let lengths: Vec<usize> = PRICING.lines().map(str::len).collect();
    document["source-map-cache"] = json!({ url: { "lineLengths": lengths, "data": null } });
    let plain = lines_by(include_str!("data/rc6_coverage/strip.json")).unwrap();
    assert_eq!(lines_by(&document.to_string()).unwrap(), plain);
}

// Review of E1: a map says nothing of the lines within one token, and a name
// that the loader added below a function made its line one that ran.
// @req(CP-74)
#[test]
fn no_line_of_a_function_that_was_not_called_is_left_out() {
    for (loader, document, file, text) in [
        (
            "tsx",
            include_str!("data/rc6_coverage/tokens_tsx.json"),
            "src/pay.tsx",
            include_str!("data/rc6_coverage/pay.tsx.txt"),
        ),
        (
            "--experimental-transform-types",
            include_str!("data/rc6_coverage/tokens_transform.json"),
            "src/pay.ts",
            include_str!("data/rc6_coverage/pay.ts.txt"),
        ),
    ] {
        let (executed, missed) = lines_of(document, file, text).unwrap();
        // The one-line `fee`, and `refund`: a template string, a comment and
        // a text of two lines are in it.
        for line in std::iter::once(4).chain(15..=26) {
            assert!(missed.contains(&line), "{loader}: {line} of {missed:?}");
            assert!(!executed.contains(&line), "{loader}: {line}");
        }
        for line in 7..=10 {
            assert!(executed.contains(&line), "{loader}: {line} of {executed:?}");
        }
        // Types are neither, also below a function that was not called.
        for line in [30, 31, 32] {
            assert!(!missed.contains(&line), "{loader}: {line} of {missed:?}");
        }
        // Nothing is left of a file of types, and its map is empty.
        let types = "export interface Money {\n  amount: number;\n}\n";
        assert_eq!(
            lines_of(document, "src/money.ts", types).unwrap(),
            (Vec::new(), Vec::new()),
            "{loader}"
        );
        // An empty map of a file with functions hides them.
        let mut hidden: Value = serde_json::from_str(document).unwrap();
        for (_, kept) in hidden["source-map-cache"].as_object_mut().unwrap() {
            kept["data"]["mappings"] = json!("");
        }
        let why = lines_of(&hidden.to_string(), file, text).unwrap_err();
        assert!(why.contains("source map"), "{why}");
    }
}

// E9: an HTML report made "0 of 0 lines" of a run that measured well.
// @req(CP-74)
#[test]
fn a_directory_without_a_coverage_document_is_an_error() {
    let r = Repo::new();
    r.write("coverage/index.html", "<html></html>\n");
    r.write("coverage/notes.json", "{\"a\": 1}\n");
    let why = load_runtime_coverage(&r.path(""), Path::new("coverage")).unwrap_err();
    assert!(format!("{why:#}").contains("coverage_path"), "{why:#}");
}

/// A project whose coverage command is `command`.
#[cfg(unix)]
fn coverage_repo(command: &str) -> Repo {
    let r = Repo::new();
    r.write("src/calc.py", "def used(a):\n    b = a + 1\n    return b\n\n\ndef unused(a):\n    x = a * 2\n    if x > 10:\n        x = x - 3\n    else:\n        x = x + 4\n    y = x * x\n    return y\n");
    r.write("codeproof.toml", &format!("[project]\nname = \"x\"\ntest_command = \"echo 1 passed\"\ncoverage_command = \"{command}\"\n"));
    r.write("lcov.info", &lcov(10));
    r.commit();
    r
}

// E8: a run that was killed lost the report it had set aside.
// @req(CP-74)
#[cfg(unix)]
#[test]
fn the_old_report_survives_a_killed_run() {
    let r = coverage_repo("touch started; sleep 20");
    let c = r.command(&["verify", ".", "--collect-coverage", "--no-artifact"]);
    interrupt(c, &r.path("started"), "-KILL", || {
        assert!(!r.path("lcov.info").exists());
    });
    let left = r.path(".codeproof/aside/lcov.info");
    assert_eq!(std::fs::read_to_string(&left).unwrap(), lcov(10));
    // The next run puts it back, and still does not take it for its own.
    r.write(
        "codeproof.toml",
        "[project]\nname = \"x\"\ntest_command = \"echo 1 passed\"\ncoverage_command = \"true\"\n",
    );
    let (code, out) = r.run(&["verify", ".", "--collect-coverage", "--no-artifact"]);
    assert!(code == 2 && out.contains("it is not used"), "{code} {out}");
    let back = std::fs::read_to_string(r.path("lcov.info")).unwrap();
    assert_eq!(back, lcov(10));
    assert!(!r.path(".codeproof").exists());
}

// Review of E8: next to the report, what was set aside was still read by a
// tool that takes a whole directory, and any file with such a name was moved.
// @req(CP-74)
#[cfg(unix)]
#[test]
fn a_report_set_aside_is_out_of_the_directory() {
    let r = coverage_repo("ls -A coverage > seen; rm -rf coverage; exit 1");
    r.write(
        "codeproof.toml",
        &format!(
            "{}coverage_path = \"coverage\"\n",
            std::fs::read_to_string(r.path("codeproof.toml")).unwrap()
        ),
    );
    let v8 = "{\"result\":[{\"scriptId\":\"1\",\"url\":\"file:///x.js\",\"functions\":[]}]}";
    r.write("coverage/coverage-1-1-0.json", v8);
    r.write("coverage/keep.txt", "mine\n");
    r.write(".conftest.py.codeproof-aside", "mine\n");
    r.write("coverage/.keep.txt.codeproof-aside", "mine\n");
    r.write(".codeproof/aside/src/calc.py", "planted\n");
    let calc = std::fs::read_to_string(r.path("src/calc.py")).unwrap();
    std::fs::remove_file(r.path("src/calc.py")).unwrap();
    let run = || r.run(&["verify", ".", "--collect-coverage", "--no-artifact"]);
    run();
    let seen = std::fs::read_to_string(r.path("seen")).unwrap();
    assert!(
        seen.contains("keep.txt") && !seen.contains("coverage-"),
        "{seen}"
    );
    // The command removed the directory, and still loses no report.
    let back = std::fs::read_to_string(r.path("coverage/coverage-1-1-0.json"));
    assert_eq!(back.unwrap(), v8);
    assert!(!r.path("conftest.py").exists() && r.path(".conftest.py.codeproof-aside").exists());
    // Only a coverage report is ever put back.
    assert!(!r.path("src/calc.py").exists());
    r.write("src/calc.py", &calc);
    // Nothing is written through a link.
    std::fs::remove_dir_all(r.path(".codeproof")).unwrap();
    r.write("elsewhere/x", "");
    std::os::unix::fs::symlink("elsewhere", r.path(".codeproof")).unwrap();
    let (code, out) = run();
    assert!(code == 2 && out.contains("symbolic link"), "{code} {out}");
    assert!(!r.path("elsewhere/aside").exists());
}

// E7: of two runs at once, one took the report that the other put back.
// @req(CP-74)
#[cfg(unix)]
#[test]
fn two_coverage_runs_in_one_directory_do_not_mix() {
    let r = coverage_repo("touch started; sleep 20");
    let c = r.command(&["verify", ".", "--collect-coverage", "--no-artifact"]);
    interrupt(c, &r.path("started"), "-TERM", || {
        let (code, out) = r.run(&["verify", ".", "--collect-coverage", "--no-artifact"]);
        assert!(
            code == 2 && out.contains("Another CodeProof run"),
            "{code} {out}"
        );
        // One that measures nothing is not in the way.
        let (_, out) = r.run(&["verify", ".", "--no-artifact"]);
        assert!(!out.contains("Another CodeProof run"), "{out}");
    });
    assert_eq!(
        std::fs::read_to_string(r.path("lcov.info")).unwrap(),
        lcov(10)
    );
}

// E2: only Cargo, Go and pytest were known to have run nothing.
// @req(CP-74)
#[test]
fn a_runner_that_says_it_ran_nothing_is_believed() {
    const NODE: &str = "TAP version 13\n1..0\n# tests 0\n# suites 0\n# pass 0\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n";
    const NODE_RAN: &str =
        "ok 1 - adds\n1..1\n# tests 1\n# suites 0\n# pass 1\n# fail 0\n# skipped 0\n";
    const MAVEN: &str = "[INFO] --- maven-resources-plugin:3.3.1:testResources (default-testResources) @ z ---\n[INFO] --- surefire:3.2.5:test (default-test) @ z ---\n[INFO] BUILD SUCCESS\n";
    const MAVEN_RAN: &str = "[INFO] --- surefire:3.2.5:test (default-test) @ z ---\n[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 1, Time elapsed: 0.03 s -- in z.AddTest\n[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 1\n[INFO] BUILD SUCCESS\n";
    let table: &[(&str, &str, bool)] = &[
        ("node", NODE, true),
        ("node", NODE_RAN, false),
        (
            "node: spec",
            "ℹ tests 0\nℹ suites 0\nℹ pass 0\nℹ fail 0\nℹ skipped 0\n",
            true,
        ),
        (
            "node: spec",
            "✔ adds (0.5ms)\nℹ tests 1\nℹ pass 1\nℹ fail 0\n",
            false,
        ),
        (
            "node: all skipped",
            "ok 1 - adds # SKIP\n# tests 1\n# pass 0\n# fail 0\n# skipped 1\n",
            true,
        ),
        (
            "minitest",
            "Run options: --seed 1\n\n0 runs, 0 assertions, 0 failures, 0 errors, 0 skips\n",
            true,
        ),
        (
            "minitest",
            "1 runs, 1 assertions, 0 failures, 0 errors, 0 skips\n",
            false,
        ),
        (
            "minitest: all skipped",
            "2 runs, 0 assertions, 0 failures, 0 errors, 2 skips\n",
            true,
        ),
        (
            "test-unit",
            "0 tests, 0 assertions, 0 failures, 0 errors, 0 pendings, 0 omissions, 0 notifications\n",
            true,
        ),
        (
            "test-unit",
            "3 tests, 5 assertions, 0 failures, 0 errors, 0 pendings, 1 omissions, 0 notifications\n",
            false,
        ),
        ("mocha", "\n\n  0 passing (1ms)\n\n", true),
        (
            "mocha",
            "\n  adds\n    ✔ works\n\n  1 passing (3ms)\n  2 pending\n",
            false,
        ),
        (
            "jest: no file",
            "No tests found, exiting with code 0\n",
            true,
        ),
        (
            "jest: no name",
            "Test Suites: 1 skipped, 0 of 1 total\nTests:       1 skipped, 1 total\nSnapshots:   0 total\n",
            true,
        ),
        (
            "jest",
            "Test Suites: 1 passed, 1 total\nTests:       1 skipped, 1 passed, 2 total\n",
            false,
        ),
        (
            "vitest: no file",
            "No test files found, exiting with code 0\n",
            true,
        ),
        (
            "vitest: no name",
            " Test Files  1 skipped (1)\n      Tests  1 skipped (1)\n   Start at  10:00:00\n",
            true,
        ),
        (
            "vitest",
            " Test Files  1 passed (1)\n      Tests  2 passed | 1 skipped (3)\n",
            false,
        ),
        ("maven", MAVEN, true),
        ("maven", MAVEN_RAN, false),
        (
            "maven: the tests are skipped",
            "[INFO] --- surefire:3.2.5:test (default-test) @ z ---\n[INFO] Tests are skipped.\n",
            true,
        ),
        ("maven: quiet", "", false),
        (
            "maven: only compiled",
            "[INFO] --- compiler:3.11.0:testCompile (default-testCompile) @ z ---\n[INFO] BUILD SUCCESS\n",
            false,
        ),
        (
            "gradle",
            "> Task :compileTestJava NO-SOURCE\n> Task :test NO-SOURCE\n\nBUILD SUCCESSFUL in 1s\n",
            true,
        ),
        (
            "gradle",
            "> Task :compileTestJava\n> Task :test\n\nBUILD SUCCESSFUL in 1s\n",
            false,
        ),
        (
            "gradle: nothing changed",
            "> Task :test UP-TO-DATE\n\nBUILD SUCCESSFUL in 1s\n",
            false,
        ),
        (
            "gradle: from the cache",
            "> Task :app:testDebugUnitTest FROM-CACHE\n",
            false,
        ),
        (
            "gradle: a module without tests",
            "> Task :api:test NO-SOURCE\n> Task :core:test\n",
            false,
        ),
        (
            "pytest",
            "collected 0 items\n\n====== no tests ran in 0.01s ======\n",
            true,
        ),
        ("pytest: none selected", "1 deselected in 0.01s\n", true),
        (
            "pytest: all skipped",
            "s   [100%]\n1 skipped in 0.01s\n",
            true,
        ),
        ("pytest", PYTEST_RAN, false),
        (
            "pytest: two runs",
            "collected 0 items\n\n==== no tests ran in 0.01s ====\ncollected 1 item\n\n==== 1 passed in 0.01s ====\n",
            false,
        ),
        ("unittest", "\n----\nRan 0 tests in 0.000s\n\nOK\n", true),
        (
            "unittest",
            "..\n----\nRan 2 tests in 0.000s\n\nOK (skipped=1)\n",
            false,
        ),
        (
            "unittest: all skipped",
            "ss\n----\nRan 0 tests in 0.000s\n\nNO TESTS RAN (skipped=2)\n",
            true,
        ),
        (
            // A class that was skipped, and a test that ran beside it.
            "unittest: a skipped class",
            "s.\n----\nRan 1 test in 0.000s\n\nOK (skipped=1)\n",
            false,
        ),
        (
            "tape",
            "TAP version 13\n\n1..0\n# tests 0\n# pass  0\n\n# ok\n",
            true,
        ),
        ("tape", "1..2\n# tests 2\n# pass  2\n\n# ok\n", false),
        ("turbo", "api:test: # tests 0\napi:test: # pass 0\n", true),
        (
            "turbo: jest in one of two",
            "types:test: No tests found, exiting with code 0\napi:test: Tests:       1 passed, 1 total\n",
            false,
        ),
        (
            "turbo: a package that ran before",
            "types:test: No tests found, exiting with code 0\napi:test: cache hit, suppressing logs 0a1b\n",
            false,
        ),
        (
            "pnpm -r",
            "packages/types test: No tests found, exiting with code 0\npackages/api test: Tests:       1 passed, 1 total\n",
            false,
        ),
        (
            "yarn workspaces foreach",
            "[types]: No tests found, exiting with code 0\n[api]: 3 passing (4ms)\n",
            false,
        ),
        (
            "go test -json",
            "{\"Action\":\"output\",\"Package\":\"x/a\",\"Output\":\"?   \\tx/a\\t[no test files]\\n\"}\n{\"Action\":\"output\",\"Package\":\"x/b\",\"Output\":\"ok  \\tx/b\\t0.002s\\n\"}\n",
            false,
        ),
        (
            "go test -json",
            "{\"Action\":\"output\",\"Package\":\"x/a\",\"Output\":\"?   \\tx/a\\t[no test files]\\n\"}\n",
            true,
        ),
        (
            "gradle: another task",
            "> Task :test NO-SOURCE\n> Task :integrationTests\n\nBUILD SUCCESSFUL in 1s\n",
            false,
        ),
        (
            "rspec",
            "No examples found.\n\n0 examples, 0 failures\n",
            true,
        ),
        ("rspec", "3 examples, 0 failures, 1 pending\n", false),
        ("phpunit", "No tests executed!\n", true),
        ("phpunit", "OK (3 tests, 4 assertions)\n", false),
        (
            "dotnet",
            "No test matches the given testcase filter `x` in /b/t.dll\n",
            true,
        ),
        (
            "dotnet",
            "Passed!  - Failed:     0, Passed:     3, Skipped:     0, Total:     3, Duration: 5 ms - t.dll (net8.0)\n",
            false,
        ),
        (
            "nextest",
            "     Summary [   0.010s] 0 tests run: 0 passed, 4 skipped\n",
            true,
        ),
        (
            "nextest",
            "     Summary [   0.010s] 4 tests run: 4 passed, 0 skipped\n",
            false,
        ),
        (
            "cargo: a binary without tests",
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n",
            false,
        ),
        ("ctest", "No tests were found!!!\n", true),
        (
            "ctest",
            "100% tests passed, 0 tests failed out of 4\n",
            false,
        ),
        (
            "googletest",
            "[==========] Running 0 tests from 0 test suites.\n[  PASSED  ] 0 tests.\n",
            true,
        ),
        ("deno", "ok | 0 passed | 0 failed (1ms)\n", true),
        ("deno", "ok | 2 passed (1 step) | 0 failed (1ms)\n", false),
        (
            "xctest beside swift testing",
            "Executed 0 tests, with 0 failures (0 unexpected) in 0.000 (0.001) seconds\n✔ Test run with 5 tests in 1 suite passed after 0.001 seconds.\n",
            false,
        ),
        // No runner says so: that nothing is said of tests is no zero.
        ("a wrapper", "all good\n", false),
        (
            "a wrapper",
            "building\n0 warnings, 0 errors\ndone in 0.1s\n",
            false,
        ),
        ("a report on speed", "handled 0 requests in 0.1s\n", false),
    ];
    let mut wrong = Vec::new();
    for (runner, out, zero) in table {
        // Colour changes nothing, and nor does the stream.
        let coloured: String = out
            .split_inclusive('\n')
            .map(|l| match l.trim_end() {
                "" => l.to_string(),
                t => format!("\u{1b}[32m{t}\u{1b}[39m\n"),
            })
            .collect();
        for (stdout, stderr) in [(*out, ""), ("", *out), (coloured.as_str(), "")] {
            if detect_zero_tests(stdout, stderr) != *zero {
                wrong.push(format!("{runner}: not {zero}: {stdout:?} {stderr:?}"));
            }
        }
    }
    // What one runner did not run, another did.
    for (out, _) in [(NODE, 0), (MAVEN, 0)] {
        assert!(
            !detect_zero_tests(&format!("{out}{PYTEST_RAN}"), ""),
            "{out}"
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A `TestMain` that never calls `m.Run` ends with `ok`, and `go test -v`
// names no test. It passed as "traced".
// @req(CP-74)
#[test]
fn a_verbose_go_run_that_names_no_test_ran_none() {
    const OK: &str = "ok  \texample.com/pay\t0.002s\n";
    const RAN: &str = "=== RUN   TestPay\n--- PASS: TestPay (0.00s)\nPASS\n";
    let json = |s: &str| {
        format!(
            "{}\n",
            serde_json::json!({"Action": "output", "Package": "p", "Output": s})
        )
    };
    for (command, out, zero) in [
        ("go test -v ./...", OK.to_string(), true),
        ("cd api && go test -count=1 -v .", OK.to_string(), true),
        ("go test -json ./...", json(OK), true),
        ("go test -v ./...", format!("{RAN}{OK}"), false),
        ("go test -v ./...", format!("{OK}{RAN}{OK}"), false),
        (
            "go test -json ./...",
            json("=== RUN   TestPay\n") + &json(OK),
            false,
        ),
        // Go says no more without `-v`, or what it says is not shown.
        ("go test ./...", OK.to_string(), false),
        ("go vet -v ./... && go test ./...", OK.to_string(), false),
        ("go test ./... -args -v", OK.to_string(), false),
        ("go test -v ./... | grep -v RUN", OK.to_string(), false),
        (
            "go test -v ./... > all.log; tail -1 all.log",
            OK.to_string(),
            false,
        ),
        // Another runner ran some.
        (
            "go test -v ./... && pytest",
            format!("{OK}{PYTEST_RAN}"),
            false,
        ),
    ] {
        for (stdout, stderr) in [(out.as_str(), ""), ("", out.as_str())] {
            assert_eq!(
                codeproof::runner::no_test_ran(command, stdout, stderr),
                zero,
                "{command}: {out}"
            );
        }
    }
}

// @req(CP-74)
#[test]
fn a_run_without_tests_is_inconclusive() {
    let r = Repo::new();
    r.write("src/add.js", "exports.add = (a, b) => a + b;\n");
    r.write("test/add.test.js", "const { test } = require('node:test');\nconst assert = require('node:assert');\nconst { add } = require('../src/add.js');\n\ntest('adds', () => { assert.equal(add(1, 2), 3); });\n");
    r.write(
        "junit.txt",
        "<testsuites><testcase name=\"adds\" classname=\"test\"/></testsuites>\n",
    );
    let verify = |command: &str, results: &str| {
        r.write("codeproof.toml", &format!("[project]\nname = \"x\"\ntest_command = \"{command}\"\nresults = [{results}]\n\n[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\nfiles = [\"src/add.js\"]\ntests = [\"adds\"]\n"));
        r.run(&["verify", ".", "--no-artifact"])
    };
    let (code, out) = verify("echo '# tests 0'; echo '# pass 0'", "");
    assert_eq!(code, 3, "{out}");
    let (code, out) = verify("echo '# tests 1'; echo '# pass 1'", "");
    assert_eq!(code, 0, "{out}");
    // What is missing from a long output may be the count.
    r.write(
        "long.sh",
        "echo '# pass 0'; head -c 1200000 /dev/zero | tr '\\0' 'x'; echo; echo '# pass 1'\n",
    );
    let (code, out) = verify("sh long.sh", "");
    assert_eq!(code, 0, "{out}");
    // The results say more than the console.
    let (code, out) = verify("echo '# pass 0'; cp junit.txt out.xml", "\"out.xml\"");
    assert_eq!(code, 0, "{out}");
}

/// Two members, and data between them that `api` reads.
fn workspace() -> Repo {
    let r = Repo::new();
    for m in ["api", "web"] {
        r.write(
            &format!("ws/{m}/calc.py"),
            "def add(a, b):\n    return a + b\n",
        );
        r.write(
            &format!("ws/{m}/test_calc.py"),
            "from calc import add\n\n\ndef test_add():\n    assert add(1, 2) == 3\n",
        );
        r.write(
            &format!("ws/{m}/codeproof.toml"),
            &format!("[project]\nname = \"{m}\"\ntest_command = \"echo 1 passed\"\n"),
        );
    }
    r.write("ws/api/codeproof.toml", "[project]\nname = \"api\"\ntest_command = \"grep -q 8 ../shared/rates.json && echo 1 passed\"\n");
    r.write("ws/shared/rates.json", "{\"rate\": 8}\n");
    r.write(
        "ws/codeproof.toml",
        "[workspace]\nmembers = [\"api\", \"web\"]\n",
    );
    r.write("README.md", "hello\n");
    r.write("other/data.csv", "1\n");
    r.commit();
    r
}

fn affected(r: &Repo) -> (i32, String, Value) {
    let c = r.command(&[
        "verify",
        "ws",
        "--affected",
        "HEAD",
        "--format",
        "json",
        "--no-artifact",
    ]);
    let o = { c }.output().unwrap();
    let text = String::from_utf8_lossy(&[&o.stdout[..], &o.stderr[..]].concat()).into_owned();
    let report = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{text}"));
    (o.status.code().unwrap_or(-1), text, report)
}

// E3: a changed file that every member may read, and none owns, passed with
// nothing run.
// @req(CP-74)
#[test]
fn a_change_outside_the_members_reaches_all_of_them() {
    let ran = |report: &Value| {
        let members = report["members"].as_array().unwrap();
        members.iter().filter(|m| !m["verdict"].is_null()).count()
    };
    // (the changed file, its text, how many members run, the exit code)
    for (file, text, members, code) in [
        ("ws/shared/rates.json", "{\"rate\": 0}\n", 2, 1),
        ("ws/shared/rates.json", "{\"rate\": 88}\n", 2, 0),
        ("ws/pytest.ini", "[pytest]\naddopts = -k nomatch\n", 2, 0),
        ("ws/requirements.txt", "x==1\n", 2, 0),
        // Outside the workspace, in the same repository.
        ("other/data.csv", "2\n", 2, 0),
        ("other/tool.py", "X = 1\n", 2, 0),
        // Source that nothing verifies, as before.
        ("ws/shared/util.py", "X = 1\n", 0, 3),
        // For readers alone.
        ("ws/docs/guide.md", "hello\n", 0, 0),
        ("README.md", "hello you\n", 0, 0),
        ("ws/LICENSE", "MIT\n", 0, 0),
        ("ws/shared/README.md", "hello\n", 0, 0),
        // A text that tests may read.
        ("ws/shared/prompt.md", "Say 9.\n", 2, 0),
        // Of one member alone.
        ("ws/web/data.json", "{}\n", 1, 0),
    ] {
        let r = workspace();
        r.write(file, text);
        let (got, out, report) = affected(&r);
        assert_eq!((got, ran(&report)), (code, members), "{file}: {out}");
        if members == 2 {
            assert!(
                out.contains(file.trim_start_matches("ws/")),
                "{file}: {out}"
            );
        }
    }
    let r = workspace();
    let (code, out, report) = affected(&r);
    assert_eq!((code, ran(&report)), (0, 0), "{out}");
    // A deleted one, and the plain run beside it.
    std::fs::remove_file(r.path("ws/shared/rates.json")).unwrap();
    assert_eq!(affected(&r).0, 1);
    assert_eq!(r.run(&["verify", "ws", "--no-artifact"]).0, 1);
}

// E6: requirements beside `[workspace]` were dropped without a word.
// @req(CP-74)
#[test]
fn a_workspace_root_has_no_rules_of_its_own() {
    let r = workspace();
    let with = |more: &str| {
        r.write(
            "ws/codeproof.toml",
            &format!("{more}\n[workspace]\nmembers = [\"api\", \"web\"]\n"),
        );
        r.run(&["verify", "ws", "--no-artifact"])
    };
    for (more, name) in [
        (
            "[project]\nname = \"x\"\ntest_command = \"false\"",
            "test_command",
        ),
        ("[thresholds]\nmin_mutation_score = 99", "`thresholds`"),
        (
            "[[requirements]]\nid = \"R-1\"\ntitle = \"t\"\nfiles = []\ntests = []",
            "`requirements`",
        ),
        (
            "[[contracts]]\nname = \"c\"\nrequirement_id = \"R-1\"\nkind = \"cli\"\ncommand = \"false\"",
            "`contracts`",
        ),
        (
            "[contract_config]\nbase_url = \"http://127.0.0.1:1\"",
            "`contract_config`",
        ),
    ] {
        let (code, out) = with(more);
        assert!(code == 2 && out.contains(name), "{more}: {code} {out}");
    }
    for more in [
        "",
        "[project]\nname = \"x\"\nexclude = [\"build/**\"]",
        "[project]\nname = \"x\"",
    ] {
        let (code, out) = with(more);
        assert_eq!(code, 0, "{more}: {out}");
    }
}

/// `main` and `pr` that merged each other. The newer of their two merge
/// bases is where the change took a file back to. Returns the tip of `main`.
#[cfg(unix)]
fn criss_cross() -> (Repo, String) {
    let r = Repo::new();
    let test = |how: &str| r.write("test_a.py", &format!("def test_a():\n    {how}\n"));
    let commit = |date: &str| {
        r.git(&["add", "-A", "-f"]);
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "commit", "-qm", "c"])
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .current_dir(r.path(""))
            .status();
        assert!(o.unwrap().success());
    };
    test("assert True");
    commit("2026-01-01T00:00:00Z");
    r.git(&["checkout", "-qb", "pr"]);
    r.write("b.txt", "f1\n");
    commit("2026-01-03T00:00:00Z");
    let f1 = r.git(&["rev-parse", "HEAD"]);
    r.git(&["checkout", "-q", "main"]);
    test("assert calc() == 3");
    commit("2026-01-02T00:00:00Z");
    let b1 = r.git(&["rev-parse", "HEAD"]);
    r.git(&["merge", "-q", "--no-edit", &f1]);
    let tip = r.git(&["rev-parse", "HEAD"]);
    r.git(&["checkout", "-q", "pr"]);
    // The other way, and the good test is gone.
    r.git(&["merge", "-q", "--no-edit", "-s", "ours", &b1]);
    let bases = r.git(&["merge-base", "--all", "main", "pr"]);
    assert_eq!(bases.lines().count(), 2, "{bases}");
    assert_eq!(r.git(&["merge-base", "main", "pr"]), f1);
    (r, tip)
}

// E4: with several merge bases, the first can be one that has what the
// change brings back.
// @req(CP-74)
#[cfg(unix)]
#[test]
fn of_several_merge_bases_none_is_chosen() {
    let (r, tip) = criss_cross();
    let plugin = r.dir.path().join("plugin");
    let hook = plugin.join("integrations/buildkite/hooks/command");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("integrations/buildkite/hooks/command");
    script(&hook, &std::fs::read_to_string(source).unwrap());
    script(
        &plugin.join("scripts/install.sh"),
        "printf '#!/bin/sh\\necho \"ran $*\"\\n' > \"$CODEPROOF_INSTALL_DIR/codeproof\"\nchmod 755 \"$CODEPROOF_INSTALL_DIR/codeproof\"\n",
    );
    let url = format!("file://{}", r.path("").display());
    let url = url.trim_end_matches('/');
    git_in(r.dir.path(), &["clone", "-q", "-b", "pr", url, "co"]);
    let mut c = Command::new("bash");
    c.arg(&hook).current_dir(r.dir.path().join("co"));
    for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("BUILDKITE")) {
        c.env_remove(k);
    }
    c.env("BUILDKITE_PULL_REQUEST_BASE_BRANCH", "main");
    let (code, out) = finish(c);
    assert!(
        code == 0 && out.contains(&format!("--diff {tip} ")),
        "{code} {out}"
    );

    // The action, with the head of the pull request checked out.
    let temp = r.dir.path().join("temp");
    std::fs::create_dir(&temp).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_codeproof")).parent().unwrap();
    let verdict = |base: &str| {
        std::fs::write(temp.join("out"), "").unwrap();
        let mut c = Command::new("bash");
        c.args(["-c", &action_step("Run CodeProof")])
            .current_dir(r.path(""))
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("RUNNER_TEMP", &temp)
            .env("GITHUB_OUTPUT", temp.join("out"))
            .env("GITHUB_STEP_SUMMARY", temp.join("summary"))
            .env("CP_PATH", ".")
            .env("CP_MODE", "scan")
            .env("CP_BASE", base)
            .env("CP_FAIL_ON", "fail")
            .env("CP_MUTATE", "false")
            .env("CP_ANNOTATE", "false")
            .env("CP_SARIF", temp.join("c.sarif"));
        finish(c);
        std::fs::read_to_string(temp.join("out")).unwrap()
    };
    let out = verdict(&tip);
    assert!(out.contains("verdict=FAIL"), "{out}");
    // With one merge base, what the base did since is still not of the change.
    r.git(&["checkout", "-q", "-b", "next", "main"]);
    r.write("c.txt", "next\n");
    r.commit();
    r.git(&["checkout", "-q", "main"]);
    r.write(
        "test_a.py",
        "def test_a():\n    assert calc() == 3\n    assert calc(1) == 4\n",
    );
    r.commit();
    let base = r.git(&["rev-parse", "HEAD"]);
    r.git(&["checkout", "-q", "next"]);
    let out = verdict(&base);
    assert!(out.contains("verdict=PASS"), "{out}");
}

fn contract(value: Value) -> ContractSpec {
    let mut all = json!({ "name": "c", "requirement_id": "R-1" });
    let (all_map, more) = (all.as_object_mut().unwrap(), value.as_object().unwrap());
    all_map.extend(more.clone());
    serde_json::from_value(all).unwrap()
}

fn evaluate(root: &Path, spec: ContractSpec, policy: ExecutionPolicy) -> (ContractOutcome, String) {
    let cfg = ContractRunConfig {
        enabled: true,
        root: root.to_path_buf(),
        policy,
        ..ContractRunConfig::default()
    };
    let mut got = run_requirement_contracts(&[spec], &cfg.policy, &cfg);
    let got = got.remove(0);
    (got.outcome, got.message)
}

// E5: the broker never saw them, and the host was asked.
// @req(CP-74)
#[test]
fn contracts_that_run_on_the_host_are_skipped_with_a_broker() {
    let dir = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    for mode in [ExecutionMode::Brokered, ExecutionMode::Isolated] {
        for spec in [
            json!({"kind": "http", "path": format!("http://127.0.0.1:{port}/x"), "timeout_ms": 200}),
            json!({"kind": "sqlite", "db_path": "a.db", "query": "SELECT 1"}),
        ] {
            let mut policy = ExecutionPolicy::trusted_local();
            policy.mode = mode;
            let (outcome, message) = evaluate(dir.path(), contract(spec), policy);
            assert_eq!(outcome, ContractOutcome::Skipped, "{message}");
        }
    }
    assert!(listener.accept().is_err(), "nothing was sent");
}

/// Serves one connection with `text`, keeps it open, and returns its port.
fn serve(text: &'static str) -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = l.accept() {
            let _ = s.read(&mut [0; 4096]);
            // In two parts, cut in the middle.
            let (a, b) = text.as_bytes().split_at(text.len() / 2);
            let _ = s.write_all(a);
            std::thread::sleep(Duration::from_millis(30));
            let _ = s.write_all(b);
            std::thread::sleep(Duration::from_secs(8));
        }
    });
    port
}

// E10: every answer on an open connection took the whole time limit, and an
// interim one was taken for the answer.
// @req(CP-74)
#[test]
fn an_answer_ends_where_it_says() {
    let dir = tempfile::tempdir().unwrap();
    for (text, method, status, passes, quick) in [
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
            "GET",
            200,
            true,
            true,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n0\r\n\r\n",
            "GET",
            200,
            true,
            true,
        ),
        ("HTTP/1.1 204 No Content\r\n\r\n", "GET", 204, true, true),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n",
            "HEAD",
            200,
            true,
            true,
        ),
        (
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
            "GET",
            200,
            true,
            true,
        ),
        (
            "HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\nHTTP/1.1 500 No\r\nContent-Length: 2\r\n\r\nno",
            "GET",
            103,
            false,
            true,
        ),
        ("HTTP/1.1 100 Continue\r\n\r\n", "GET", 100, false, false),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nok",
            "GET",
            200,
            false,
            false,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n",
            "GET",
            200,
            false,
            false,
        ),
    ] {
        let port = serve(text);
        let start = Instant::now();
        let (outcome, message) = evaluate(
            dir.path(),
            contract(json!({
                "kind": "http",
                "method": method,
                "path": format!("http://127.0.0.1:{port}/x"),
                "expected_status": status,
                "timeout_ms": if quick { 6000 } else { 400 },
            })),
            ExecutionPolicy::trusted_local(),
        );
        let passed = outcome == ContractOutcome::Passed;
        assert_eq!(passed, passes, "{method} {text:?}: {message}");
        if quick {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{text:?}: {message}"
            );
        }
    }
}

// S4: a query that begins with `-` was an option of sqlite3.
// @req(CP-74)
#[cfg(unix)]
#[test]
fn a_query_is_never_an_option() {
    // A `sqlite3` that writes down its last argument: none is needed here.
    let r = Repo::new();
    let bin = r.dir.path().join("bin");
    script(
        &bin.join("sqlite3"),
        "#!/bin/sh\nfor last; do :; done\nprintf '%s' \"$last\" > \"$PWD/asked\"\necho '[{\"v\":7}]'\n",
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    r.write("a.db", "");
    for query in [
        "-- the only row\nSELECT v FROM t",
        "-noheader",
        "SELECT v FROM t",
    ] {
        r.write("codeproof.toml", &format!("[project]\nname = \"x\"\ntest_command = \"echo 1 passed\"\n\n[[contracts]]\nname = \"q\"\nrequirement_id = \"R-1\"\nkind = \"sqlite\"\ndb_path = \"a.db\"\nquery = {}\n", json!(query)));
        let mut c = r.command(&["verify", ".", "--run-contracts", "--no-artifact"]);
        c.env("PATH", &path);
        let (_, out) = finish(c);
        let asked = std::fs::read_to_string(r.path("asked")).unwrap_or_else(|_| panic!("{out}"));
        assert_eq!(asked.trim_start_matches('\n'), query);
        assert!(!asked.starts_with('-'), "{asked:?}");
        std::fs::remove_file(r.path("asked")).unwrap();
        // One that asks nothing has no rows, so nothing about them is wrong.
        for nothing in [
            "--help",
            "-- the only row",
            "/* a */ ;\n--b\n",
            "/*/ SELECT 1",
        ] {
            r.write("codeproof.toml", &format!("[project]\nname = \"x\"\ntest_command = \"echo 1 passed\"\n\n[[contracts]]\nname = \"q\"\nrequirement_id = \"R-1\"\nkind = \"sqlite\"\ndb_path = \"a.db\"\nquery = {}\n", json!(nothing)));
            let mut c = r.command(&["verify", ".", "--run-contracts", "--no-artifact"]);
            c.env("PATH", &path);
            let (code, out) = finish(c);
            assert!(
                code != 0 && out.contains("only a comment"),
                "{nothing}: {out}"
            );
            assert!(!r.path("asked").exists(), "{nothing}");
        }
    }
}

// S1: the pre-commit hook could not check a repository's first commit.
// @req(CP-74)
#[test]
fn before_the_first_commit_everything_is_new() {
    let r = Repo::new();
    let scan = || r.run(&["scan", ".", "--diff", "HEAD", "--fail-on", "high"]);
    r.write("a.py", "def f():\n    return 1\n");
    r.git(&["add", "-A"]);
    let (code, out) = scan();
    assert_eq!(code, 0, "{out}");
    r.write("test_a.py", "def test_a():\n    assert True\n");
    let (code, out) = scan();
    assert_eq!(code, 1, "untracked, and new: {out}");
    r.commit();
    let (code, out) = scan();
    assert_eq!(code, 0, "{out}");
    // A name that is not there is still an error.
    assert_eq!(r.run(&["scan", ".", "--diff", "HAED"]).0, 2);
}

// The API and the MCP server verified the empty root of a workspace, and said
// that it passed.
// @req(CP-74)
#[test]
fn a_workspace_root_is_not_verified_as_a_project() {
    let r = workspace();
    r.write("ws/shared/rates.json", "{\"rate\": 0}\n");
    let mut o = codeproof::verifier::VerifyOptions::for_path(r.path("ws"));
    o.write_artifact = false;
    let why = codeproof::verifier::verify_project(&o).unwrap_err();
    assert!(format!("{why:#}").contains("(api, web)"), "{why:#}");
    let line = "{\"id\":1,\"method\":\"verify\",\"params\":{\"path\":\"ws\"}}\n";
    let mut child = r
        .command(&["api", "--allow-exec"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(line.as_bytes()).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.contains("\"ok\":false") && out.contains("is a workspace"),
        "{out}"
    );
}

// S3: a misspelt parameter was ignored.
// @req(CP-74)
#[test]
fn the_api_refuses_parameters_it_does_not_know() {
    let r = Repo::new();
    r.write("a.py", "def f():\n    return 1\n");
    let ask = |method: &str, extra: &str| {
        let line =
            format!("{{\"id\":1,\"method\":\"{method}\",\"params\":{{\"path\":\".\"{extra}}}}}\n");
        let mut child = r
            .command(&["api"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
        String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into_owned()
    };
    let good = ask("scan", "");
    assert!(good.contains("\"ok\":true"), "{good}");
    for (method, extra) in [
        ("scan", ",\"confg\":\"x\""),
        ("verify", ",\"skip_test\":true"),
    ] {
        let bad = ask(method, extra);
        assert!(
            bad.contains("\"ok\":false") && bad.contains("unknown field"),
            "{bad}"
        );
    }
}
