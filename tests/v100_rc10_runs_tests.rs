//! 1.0.0-rc.10: what the end of a run says (CP-76, the execution and report
//! part of the 1.0.0-rc.9 audit): a command that exits 0 although its runner
//! reports a failure, limitations that only the JSON showed, names in `tests`
//! that match nothing, and what a contract or a remote run may do. Each
//! refusal is checked beside a control. What runners print was recorded from
//! the real ones (pytest 9.1, unittest, node 22, go, cargo, Maven, Gradle,
//! minitest), and is written as they do for the others; none is needed here.
#![cfg(unix)]

use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Dir(tempfile::TempDir);

impl Dir {
    fn new(files: &[(&str, &str)]) -> Self {
        let d = Self(tempfile::tempdir().unwrap());
        for (rel, text) in files {
            d.write(rel, text);
        }
        d
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join("repo").join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        if text.starts_with("#!") {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(["--color", "never"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(self.path(""));
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn text(&self, args: &[&str]) -> String {
        let o = self.run(args);
        let both = [o.stdout, o.stderr].concat();
        String::from_utf8_lossy(&both).into_owned()
    }

    fn report(&self, more: &[&str]) -> Value {
        let mut args = vec!["verify", ".", "--format", "json", "--no-cache"];
        args.extend(more);
        let o = self.run(&args);
        serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"))
    }

    fn commit(&self) {
        for args in [&["init", "-q"][..], &["add", "-A"], &["commit", "-qm", "c"]] {
            let o = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .current_dir(self.path(""))
                .output()
                .unwrap();
            assert!(o.status.success(), "git {args:?}: {o:?}");
        }
    }
}

fn config(command: &str, more: &str) -> String {
    format!("[project]\nname = \"x\"\ntest_command = '''{command}'''\n{more}\n")
}

fn requirement(tests: &str) -> String {
    format!(
        "[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\nfiles = [\"a.py\"]\ntests = [{tests}]\n"
    )
}

const PY: [(&str, &str); 2] = [
    ("a.py", "def add(a, b):\n    return a + b\n"),
    (
        "test_a.py",
        "from a import add\n\ndef test_add():\n    assert add(1, 2) == 3\n",
    ),
];

/// A project whose command writes `out` and `err` as a runner would. The
/// command begins as `runner` does, so that it is known which one it is.
fn printing(runner: &str, out: &str, err: &str, results: Option<&str>) -> Dir {
    let program = runner.split(' ').next().unwrap();
    let d = Dir::new(&PY);
    d.write("out.txt", out);
    d.write("err.txt", err);
    let copy = results.map_or("", |_| "cp in.xml r.xml\n");
    d.write(
        &format!("bin/{program}"),
        &format!("#!/bin/sh\n{copy}cat out.txt\ncat err.txt >&2\n"),
    );
    if let Some(xml) = results {
        d.write("in.xml", xml);
    }
    let more = results.map_or("", |_| "results = [\"r.xml\"]");
    d.write(
        "codeproof.toml",
        &format!(
            "{}{}",
            config(&format!("PATH=\"$PWD/bin:$PATH\" {runner}"), more),
            requirement("\"test_add\"")
        ),
    );
    d
}

fn gates(r: &Value) -> String {
    r["inconclusive_gates"].to_string()
}

const GATE: &str = "exited 0, but";

const PYTEST_V: &str = "\
============================= test session starts ==============================
collecting ... collected 2 items

test_a.py::test_add PASSED                                               [ 50%]
test_pay.py::test_fee FAILED                                             [100%]

=================================== FAILURES ===================================
=========================== short test summary info ============================
FAILED test_pay.py::test_fee - assert (2 * 3) == 4
========================= 1 failed, 1 passed in 0.02s ==========================
";
const CARGO: &str = "
running 2 tests
test add ... ok
test fee ... FAILED

failures:
    fee

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

";
const MAVEN: &str = "\
[INFO] Running PayTest
[ERROR] Tests run: 2, Failures: 1, Errors: 0, Skipped: 0, Time elapsed: 0.004 s <<< FAILURE! -- in PayTest
[INFO] Results:
[ERROR] Failures: 
[ERROR]   PayTest.fee:7 expected: <4> but was: <6>
[ERROR] Tests run: 4, Failures: 1, Errors: 0, Skipped: 0
[INFO] BUILD SUCCESS
";
const GRADLE: &str = "\
> Task :test

PayTest > fee() FAILED
    org.opentest4j.AssertionFailedError at PayTest.java:6

4 tests completed, 1 failed
There were failing tests. See the report at: file:///x/index.html

BUILD SUCCESSFUL in 1s
";

// E1: a command that exits 0 although tests failed (`|| true`, `| tee`,
// `; echo`, Maven's and Gradle's own settings) passed: only the exit code
// decided, whatever the runner said at its end.
// @req(CP-77)
#[test]
fn a_run_that_reports_a_failure_does_not_pass_by_its_exit_code() {
    // The command, what it prints on standard output and on standard error,
    // and the same with nothing failed.
    let cases: &[(&str, &str, &str, &str, &str)] = &[
        ("pytest -v", PYTEST_V, "", "1 failed, 1 passed", "2 passed"),
        (
            "pytest -q",
            ".F [100%]\n1 failed, 1 passed in 0.01s\n",
            "",
            "1 failed, 1 passed",
            "2 passed",
        ),
        (
            "pytest -q",
            "\n1 passed, 1 error in 0.03s\n",
            "",
            "1 passed, 1 error",
            "1 passed",
        ),
        (
            "cargo test",
            CARGO,
            "",
            "FAILED. 1 passed; 1 failed",
            "ok. 2 passed; 0 failed",
        ),
        (
            "go test ./...",
            "--- FAIL: TestFee (0.00s)\n    a_test.go:6: 6 != 4\nFAIL\nFAIL\tx/a\t0.002s\nok  \tx/b\t0.002s\nFAIL\n",
            "",
            "",
            "",
        ),
        (
            "go test ./...",
            "ok  \tx/b\t0.002s\nFAIL\tx/c [build failed]\nFAIL\n",
            "",
            "",
            "",
        ),
        ("mvn test", MAVEN, "", "", ""),
        ("gradle test", GRADLE, "", "", ""),
        (
            "python3 -m unittest",
            "",
            "F..\n======\nFAIL: test_fee (t.T.test_fee)\n------\nRan 3 tests in 0.001s\n\nFAILED (failures=1)\n",
            "FAILED (failures=1)",
            "OK",
        ),
        (
            "node --test",
            "TAP version 13\nok 1 - adds\nnot ok 2 - fee\n1..2\n# tests 2\n# pass 1\n# fail 1\n# cancelled 0\n# skipped 0\n# todo 0\n",
            "",
            "",
            "",
        ),
        (
            "node --test",
            "✔ adds (0.5ms)\n✖ fee (0.66ms)\nℹ tests 2\nℹ suites 0\nℹ pass 1\nℹ fail 1\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\nℹ duration_ms 50.1\n",
            "",
            "ℹ fail 1",
            "ℹ fail 0",
        ),
        (
            "node --test --test-reporter=dot",
            ".X\n\nFailed tests:\n\n✖ fee (0.7ms)\n  AssertionError\n",
            "",
            "",
            "",
        ),
        (
            "ruby t.rb",
            "# Running:\n\n.F\n\n2 runs, 2 assertions, 1 failures, 0 errors, 0 skips\n",
            "",
            "1 failures",
            "0 failures",
        ),
        (
            "rspec",
            ".F\n\n2 examples, 1 failure\n",
            "",
            "1 failure",
            "0 failures",
        ),
        (
            "jest",
            "",
            "Test Suites: 1 failed, 1 total\nTests:       1 failed, 1 passed, 2 total\n",
            "1 failed, ",
            "",
        ),
        (
            "vitest run",
            " Test Files  1 failed (1)\n      Tests  1 failed | 1 passed (2)\n",
            "",
            "",
            "",
        ),
        (
            "mocha",
            "\n  1 passing (4ms)\n  1 failing\n",
            "",
            "  1 failing\n",
            "",
        ),
        (
            "phpunit",
            "FAILURES!\nTests: 2, Assertions: 2, Failures: 1.\n",
            "",
            "",
            "",
        ),
        (
            "dotnet test",
            "Failed!  - Failed:     1, Passed:     1, Skipped:     0, Total:     2, Duration: 4 ms - x.dll (net8.0)\n",
            "",
            "",
            "",
        ),
        (
            "ctest",
            "50% tests passed, 1 tests failed out of 2\n",
            "",
            "50% tests passed, 1 tests",
            "100% tests passed, 0 tests",
        ),
        (
            "npx playwright test",
            "Running 2 tests using 1 worker\n\n  1 failed\n    a.spec.ts:3:1 › fee\n  1 passed (1.2s)\n",
            "",
            "  1 failed\n    a.spec.ts:3:1 › fee\n",
            "",
        ),
        (
            "cargo nextest run",
            "",
            "     Summary [   0.010s] 2 tests run: 1 passed, 1 failed, 0 skipped\n",
            "1 passed, 1 failed",
            "2 passed",
        ),
        // Which runner it is, only the output tells.
        ("make test", PYTEST_V, "", "1 failed, 1 passed", "2 passed"),
        (
            "make test",
            "2 runs, 2 assertions, 1 failures, 0 errors, 0 skips\n",
            "",
            "1 failures",
            "0 failures",
        ),
    ];
    let mut wrong = Vec::new();
    for (command, out, err, from, to) in cases {
        let r = printing(command, out, err, None).report(&[]);
        if r["verdict"] != "inconclusive" || !gates(&r).contains(GATE) {
            wrong.push(format!(
                "{command}: {} {}\n{out}{err}",
                r["verdict"],
                gates(&r)
            ));
        }
        if from.is_empty() {
            continue;
        }
        let green = |s: &str| {
            let s = s
                .replace(from, to)
                .replace("F..", "...")
                .replace(" FAILED", " PASSED");
            s.replace("\nFAILED test_pay", "\nPASSED test_pay")
                .replace("✖", "✔")
        };
        let r = printing(command, &green(out), &green(err), None).report(&[]);
        if gates(&r).contains(GATE) || r["verdict"] == "fail" {
            wrong.push(format!(
                "control of {command}: {} {}",
                r["verdict"],
                gates(&r)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n---\n"));
}

// E1, what must not be read as a failure: one that was expected, one of
// another runner that a test started, a word in a log, and one that a later
// run of the same test took back.
// @req(CP-77)
#[test]
fn a_failure_that_the_runner_does_not_count_changes_nothing() {
    let session = |lines: &str, sum: &str| {
        format!(
            "===== test session starts =====\ncollected 2 items\n\ntest_a.py::test_add PASSED [ 50%]\n{lines}\n===== {sum} in 0.02s =====\n"
        )
    };
    let foreign = "test_a.py::test_tool test inner::x ... FAILED\n--- FAIL: TestInner (0.00s)\nnot ok 1 - inner\nFAILED t.py::test_z - boom\n1 failed, 2 passed in 0.10s\nTests run: 2, Failures: 1, Errors: 0, Skipped: 0\nPASSED";
    let cases: &[(&str, String)] = &[
        ("pytest -v", session("test_a.py::test_known XFAIL [100%]", "1 passed, 1 xfailed")),
        ("pytest -v -s", session(foreign, "2 passed")),
        ("pytest -v -s", session("test_a.py::test_log payment failed\n3 failed logins\nPASSED", "2 passed")),
        ("pytest -v", session("test_a.py::test_flaky RERUN [100%]\ntest_a.py::test_flaky PASSED [100%]", "2 passed, 1 rerun")),
        ("cargo nextest run", "        PASS [   0.004s] x test_add\n  TRY 1 FAIL [   0.004s] x flaky\n  TRY 2 PASS [   0.004s] x flaky\n     Summary [   0.010s] 2 tests run: 2 passed (1 flaky), 0 skipped\n".into()),
        ("npx playwright test", "Running 2 tests using 1 worker\n  1 flaky\n    a.spec.ts:3:1 › flaky\n  1 passed (1.2s)\n".into()),
        // Node's `todo`: it fails, and is counted as such, not as failed.
        ("node --test", "TAP version 13\nok 1 - test_add\nnot ok 2 - later # TODO\n1..2\n# tests 2\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 1\n".into()),
    ];
    for (command, out) in cases {
        let r = printing(command, out, "", None).report(&[]);
        assert!(!gates(&r).contains(GATE), "{command}: {}\n{out}", gates(&r));
        assert_ne!(r["verdict"], "fail", "{command}\n{out}");
    }
}

/// A project with `./pytest`, which prints these in turn, and exits 1 for the
/// first if it is to be run again.
fn in_turn(command: &str, first: &str, then: &str, mapped: &str) -> Dir {
    let d = Dir::new(&PY);
    d.write("1.txt", first);
    d.write("2.txt", then);
    d.write(
        "pytest",
        "#!/bin/sh\nif [ -e ran ]; then cat 2.txt; else : > ran; cat 1.txt; exit 1; fi\n",
    );
    d.write("ci.sh", "#!/bin/sh\n./pytest -v\n./pytest -v\n");
    let more = requirement(&format!("\"{mapped}\""));
    d.write("codeproof.toml", &format!("{}{more}", config(command, "")));
    d
}

// A failure was washed out by any later pass of the same name: of another
// configuration, of a second test with that title. It is one that was run
// again only where the command does nothing but repeat the runner.
// @req(CP-77)
#[test]
fn a_failure_is_taken_back_only_by_a_run_that_repeats_it() {
    let session = |fee: &str, sum: &str| {
        format!(
            "===== test session starts =====\ncollected 2 items\n\ntest_a.py::test_add {fee} [ 50%]\ntest_a.py::test_sub PASSED [100%]\n===== {sum} in 0.02s =====\n"
        )
    };
    let red = session("FAILED", "1 failed, 1 passed");
    let green = session("PASSED", "2 passed");
    // The command, and the verdict where the test is mapped that failed, and
    // where another one is.
    for (command, mapped, other) in [
        ("./ci.sh", "fail", "inconclusive"),
        ("./pytest -v; ./pytest -v", "fail", "inconclusive"),
        ("./pytest -v || true; ./pytest -v", "fail", "inconclusive"),
        // Another configuration is another run.
        (
            "DB=a ./pytest -v || DB=b ./pytest -v",
            "fail",
            "inconclusive",
        ),
        // Of a script it is not known whether it ran again.
        ("./ci.sh || ./ci.sh", "fail", "inconclusive"),
        // Controls.
        ("./pytest -v || ./pytest -v", "pass", "pass"),
        ("./pytest -v || ./pytest -v --lf", "pass", "pass"),
        (
            "DB=a ./pytest -v || DB=a ./pytest -v --last-failed",
            "pass",
            "pass",
        ),
    ] {
        for (test, want) in [("test_add", mapped), ("test_sub", other)] {
            let d = in_turn(command, &red, &green, test);
            d.write(
                "test_a.py",
                "from a import add\n\n\ndef test_add():\n    assert add(1, 2) == 3\n\n\ndef test_sub():\n    assert add(1, -2) == -1\n",
            );
            let r = d.report(&[]);
            assert_eq!(r["verdict"], want, "{command} {test}: {}", gates(&r));
            let again = r["limitations"].to_string().contains("run again");
            assert_eq!(again, want == "pass", "{command} {test}");
        }
    }
    // Of two tests with one title, one failed.
    let twice = "TAP version 13\nnot ok 1 - test_add\nok 2 - test_add\n1..2\n# tests 2\n# pass 1\n# fail 1\n# cancelled 0\n# skipped 0\n# todo 0\n";
    let r = printing("node --test", twice, "", None).report(&[]);
    assert_eq!(r["verdict"], "fail", "{}", gates(&r));
    // A sum that is printed behind it does not take back what is named.
    let forged = format!("{red}1 passed in 0.01s\n");
    let r = printing("pytest -v", &forged, "", None).report(&[]);
    assert_eq!(r["verdict"], "fail", "{}", gates(&r));
    assert!(gates(&r).contains(GATE), "{}", gates(&r));
}

const CARGO_CRASH: &str = "
running 2 tests
test b ... 
running 1 test
test test_add ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

";

const CARGO_GREEN: &str = "
running 1 test
test test_add ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

";

// Runs that did not end, and sums that were not read: those that count only
// errors (`1 error in 0.05s`: a file that cannot be imported), the last line
// of unittest alone, and those of Jasmine and .NET.
// @req(CP-77)
#[test]
fn a_run_that_crashed_or_counts_only_errors_does_not_pass() {
    const START: &str = "===== test session starts =====\ncollected 1 item\n\n";
    let green =
        format!("{START}test_a.py::test_add PASSED [100%]\n===== 1 passed in 0.01s =====\n");
    let after = |first: &str| format!("{first}{green}");
    let crash = after(&format!(
        "{START}u/test_u.py::test_u Fatal Python error: Segmentation fault\n"
    ));
    let cases: Vec<(&str, String, &str, bool)> = vec![
        ("pytest -v", "===== ERRORS =====\n===== 1 error in 0.05s =====\n".into(), "", true),
        ("pytest -q", "1 error in 0.05s\n".into(), "", true),
        ("make test", after("===== 2 errors in 75.50s (0:01:15) =====\n"), "", true),
        ("make test", after("2 failures in 5 minutes, backing off\n1 error in 3s\n3 errors in 2 files\n"), "", false),
        ("pytest -v", format!("{green}2 failures in 5 minutes, backing off\n"), "", false),
        // It began, and has no sum.
        ("pytest -v", format!("{START}test_a.py::test_add PASSED [ 50%]\n"), "", true),
        ("pytest -q", ".".into(), "Fatal Python error: Segmentation fault\n", true),
        ("make test", crash, "", true),
        ("make test", after(&green), "", false),
        ("cargo test --no-fail-fast", CARGO_CRASH.into(), "", true),
        ("make test", CARGO_CRASH.into(), "error: test failed, to rerun pass `-p b --lib`\nerror: 1 target failed:\n    `-p b --lib`\n", true),
        ("cargo test", CARGO_CRASH.replace("running 2 tests\ntest b ... \n", ""), "", false),
        // A test starts Cargo, which prints around the runner.
        ("cargo test", CARGO_CRASH.replace("running 2 tests\ntest b ... \n", ""), "error: could not compile `inner` (lib) due to 1 previous error\n", false),
        ("make test", after("running 12 tests\n"), "", false),
        ("mvn test", "[INFO] Tests run: 1, Failures: 0, Errors: 0, Skipped: 0\n[ERROR] COMPILATION ERROR : \n[INFO] BUILD FAILURE\n".into(), "", true),
        ("mvn test", "[INFO] BUILD FAILURE\n[INFO] Tests run: 1, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n".into(), "", false),
        ("make test", "[INFO] BUILD FAILURE\n[INFO] BUILD SUCCESS\n".into(), "", true),
        ("gradle test", "> Task :a:test\n".into(), "\nBUILD FAILED in 1s\n", true),
        ("gradle test", "> Task :a:test\n\nBUILD SUCCESSFUL in 1s\n".into(), "", false),
        // A package of Go that failed with a test that did not end, and a
        // test that prints such a line.
        ("go test -v ./...", "=== RUN   TestB\n*** Test killed with quit: ran too long (11m0s).\nFAIL\tx/b\t660.0s\n=== RUN   TestB\n--- PASS: TestB (0.00s)\nPASS\nok  \tx\t0.002s\nFAIL\n".into(), "", true),
        ("go test -v ./...", "=== RUN   TestB\nFAIL\tx/b\t0.003s\n".into(), "", true),
        ("go test -v ./...", "=== RUN   TestB\n--- FAIL: TestQ (0.00s)\nexit status 1\nFAIL\tq\t0.1s\n--- PASS: TestB (0.00s)\nPASS\nok  \tx\t0.002s\n".into(), "", false),
        // Playwright names what is not 0: here none passed.
        ("make test", format!("Running 1 test using 1 worker\n\n  1 failed\n    a.spec.ts:3:1 › fee\n  1 skipped\n{green}"), "", true),
        ("make test", format!("Running 1 test using 1 worker\n\n  1 failed\n{green}"), "", true),
        ("make test", format!("Running 1 test using 1 worker\n\n  1 skipped\n{green}"), "", false),
        ("make test", format!("Running 2 tests using 1 worker\n\n  1 flaky\n  1 passed (1.2s)\nRunning 1 test using 1 worker\n\n  1 passed (1.2s)\n{green}"), "", false),
        // The last line of unittest alone; in the middle it can be of a test.
        ("python3 -m unittest 2>&1 | tail -1", "FAILED (failures=1)\n".into(), "", true),
        ("python3 -m unittest 2>&1 | tail -4", "FAILED (failures=1)\nRan 2 tests in 0.1s\n\nOK\n".into(), "", false),
        ("jasmine", "F.\n\n2 specs, 1 failure\nFinished in 0.01 seconds\n".into(), "", true),
        ("jasmine", "..\n\n2 specs, 0 failures\nFinished in 0.01 seconds\n".into(), "", false),
        ("dotnet test", "Fehler!      – Fehler:     1, erfolgreich:     1, übersprungen:     0, gesamt:     2, Dauer: 5 ms - x.dll (net8.0)\n".into(), "", true),
        ("dotnet test", "Bestanden!   – Fehler:     0, erfolgreich:     1, übersprungen:     0, gesamt:     1, Dauer: 5 ms - x.dll (net8.0)\n".into(), "", false),
        ("dotnet test", "Test run summary: Failed!\n  total: 2\n  failed: 1\n  succeeded: 1\n".into(), "", true),
        ("dotnet test", "Test run summary: Passed!\n  total: 2\n  failed: 0\n  succeeded: 2\n".into(), "", false),
        ("dotnet test", "Failed!  - Failed:     1, Passed:     1, Skipped:     0, Total:     2, Duration: 5 ms - x.dll (net8.0)\n".into(), "", true),
        ("dotnet test", "Passed!  - Failed:     0, Passed:     2, Skipped:     0, Total:     2, Duration: 5 ms - x.dll (net8.0)\n".into(), "", false),
        // Has the form, and is no sum.
        ("make test", after("Done! - Rows: 3, Cols: 4, Cells: 12, Files: 1, ok\n"), "", false),
        // A crash is not made good by the sum of a later run, only by that of
        // its own.
        ("make test", format!("Fatal Python error: Segmentation fault\n{green}"), "", true),
        ("make test", format!("{START}Fatal Python error: Segmentation fault\n===== 1 passed in 0.01s =====\n"), "", false),
        ("pytest -v", green.clone(), "Fatal Python error: Segmentation fault\n", false),
        ("make test", format!("error: could not compile `a` (lib test) due to 1 previous error\n{CARGO_GREEN}"), "", true),
        ("make test", CARGO_GREEN.into(), "", false),
        ("make test", "TAP version 13\n1..1\nnot ok 1 - x\nTAP version 13\nok 1 - test_add\n# pass 1\n# fail 0\n".into(), "", true),
        ("make test", "TAP version 13\nok 1 - x\n# pass 1\n# fail 0\nTAP version 13\nok 1 - test_add\n# pass 1\n# fail 0\n".into(), "", false),
        // Either stream counts: a target that prints no sum of its own, a
        // reporter that goes to the other one.
        ("cargo test --no-fail-fast", CARGO_GREEN.into(), "error: test failed, to rerun pass `--test ui`\nerror: 1 target failed:\n    `--test ui`\n", true),
        ("cargo test --no-fail-fast", CARGO_GREEN.into(), "    Finished `test` profile target(s) in 0.1s\n", false),
        ("jest", "Tests:       1 failed, 1 total\n".into(), "Tests:       1 passed, 1 total\n", true),
        ("jest", "Tests:       1 passed, 1 total\n".into(), "Tests:       1 passed, 1 total\n", false),
        // Maven with the level of a line and without. In a class, a test
        // prints the latter: see the table of the green runs.
        ("mvn test", "Tests run: 1, Failures: 1, Errors: 0, Skipped: 0\n[INFO] Tests run: 1, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n".into(), "", true),
        ("mvn test", "Tests run: 1, Failures: 0, Errors: 0, Skipped: 0\n[INFO] Tests run: 1, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n".into(), "", false),
        ("dotnet test", "Total tests: 2\n     Passed: 1\n     Failed: 1\n Total time: 1.0 Seconds\n".into(), "", true),
    ];
    let mut wrong = Vec::new();
    for (command, out, err, red) in &cases {
        let r = printing(command, out, err, None).report(&[]);
        if gates(&r).contains(GATE) != *red || *red && r["verdict"] == "pass" {
            wrong.push(format!(
                "{command} {red}: {} {}\n{out}{err}",
                r["verdict"],
                gates(&r)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n---\n"));
}

// A runner that crashed before it printed anything passed, if the command hid
// its exit code: `python3 test_a.py || true` with a module that cannot be
// imported. Where the exit code is the runner's, a silent one is believed.
// @req(CP-77)
#[test]
fn a_hidden_run_without_a_sum_does_not_pass() {
    const TRACE: &str =
        "Traceback (most recent call last):\nModuleNotFoundError: No module named 'osx'\n";
    const OK: &str = "Ran 1 test in 0.000s\n\nOK\n";
    let mut wrong = Vec::new();
    for (command, err, silent) in [
        ("python3 test_a.py || true", TRACE, true),
        ("python3 test_a.py; echo done", TRACE, true),
        ("python3 test_a.py | tee log", TRACE, true),
        ("python3 test_a.py && echo ok || true", TRACE, true),
        ("(python3 test_a.py) || true", TRACE, true),
        ("python3 test_a.py || exit 0", TRACE, true),
        ("ruby test_a.rb || true", "", true),
        ("node a.test.js || true", "", true),
        ("jest || true", "Validation Error\n", true),
        ("pytest -q || true", "", true),
        ("mvn -q test || true", "", true),
        // Behind what starts a runner, with options of its own.
        (
            "timeout 300 python3 -m pytest -q 2>&1 | tee log",
            TRACE,
            true,
        ),
        (
            "timeout -k 5 -s KILL 5m python3 test_a.py | tee log",
            TRACE,
            true,
        ),
        ("python3 -u -m pytest -q 2>&1 | tee log", TRACE, true),
        ("python3 -W ignore -X dev test_a.py || true", TRACE, true),
        ("nice -n 5 python3 test_a.py || true", TRACE, true),
        ("command python3 test_a.py || true", TRACE, true),
        ("env -u X A=1 python3 test_a.py || true", TRACE, true),
        (
            "xvfb-run -a -s '-screen 0' python3 test_a.py || true",
            TRACE,
            true,
        ),
        ("sudo -n -u ci python3 test_a.py || true", TRACE, true),
        (
            "node --no-warnings node_modules/jest/bin/jest.js || true",
            "",
            true,
        ),
        ("bash -c \"python3 test_a.py || true\"", TRACE, true),
        ("bash -lc \"python3 test_a.py\" | tee log", TRACE, true),
        ("trap \"exit 0\" EXIT; python3 test_a.py", TRACE, true),
        // In a block.
        ("{ python3 -m pytest -q; } 2>&1 | tee log", TRACE, true),
        ("{ python3 test_a.py; echo done; }", TRACE, true),
        ("{ true && python3 test_a.py; } || true", TRACE, true),
        // An exit code is asked for, but not that of the runner.
        ("python3 test_a.py 2>&1 | tee log; exit $?", TRACE, true),
        ("python3 test_a.py | tee log; rc=$?; exit $rc", TRACE, true),
        ("python3 test_a.py | tee log; exit", TRACE, true),
        ("python3 test_a.py; echo done; exit $?", TRACE, true),
        (
            "python3 test_a.py; rc=$?; echo done; exit $other",
            TRACE,
            true,
        ),
        (
            "python3 test_a.py || true; [ -n \"$CI\" ] || echo local",
            TRACE,
            true,
        ),
        ("python3 test_a.py || true; test -n \"$PATH\"", TRACE, true),
        // The exit code is looked at, and nothing comes of it.
        (
            "python3 test_a.py; if [ $? -ne 0 ]; then echo failed; fi",
            TRACE,
            true,
        ),
        (
            "python3 test_a.py; [ $? -eq 0 ] || echo failed",
            TRACE,
            true,
        ),
        (
            "python3 test_a.py; [ $? -eq 0 ] && echo ok; echo done",
            TRACE,
            true,
        ),
        // It is passed on in a block that loses it.
        ("(python3 test_a.py || exit 1) 2>&1 | tee log", TRACE, true),
        ("(python3 test_a.py || exit 1); echo done", TRACE, true),
        (
            "{ python3 test_a.py; rc=$?; echo done; exit $rc; } 2>&1 | tee log",
            TRACE,
            true,
        ),
        ("{ (python3 test_a.py || exit 1); } | tee log", TRACE, true),
        // Go prints a sum for each of its packages.
        ("python3 test_a.py || true; go test ./...", TRACE, true),
        ("go test ./... | tee log; pytest -q || true", TRACE, true),
        // Two runs, one sum.
        (
            "python3 test_a.py || true; python3 test_a.py >&2; cat out.txt",
            OK,
            false,
        ),
        (
            "python3 -m unittest a | tee log; true | python3 -m unittest b",
            OK,
            false,
        ),
        ("pytest -q || true; python3 test_a.py", OK, true),
        // Controls: a sum is there.
        ("python3 test_a.py || true", OK, false),
        ("python3 test_a.py || true", "1 passed in 0.01s\n", false),
        ("jest || true", "Tests:       1 passed, 1 total\n", false),
        (
            "timeout 300 python3 -m pytest -q 2>&1 | tee log",
            "1 passed in 0.01s\n",
            false,
        ),
        (
            "{ python3 -m pytest -q; } 2>&1 | tee log",
            "1 passed in 0.01s\n",
            false,
        ),
        ("bash -c \"python3 test_a.py || true\"", OK, false),
        ("python3 test_a.py 2>&1 | tee log; exit $?", OK, false),
        ("python3 test_a.py || true; go test ./...", OK, false),
        ("go test ./... | tee log", TRACE, false),
        // The file of tests starts pytest itself.
        (
            "python3 test_a.py || true; pytest -q || true",
            "1 passed in 0.01s\n",
            false,
        ),
        // Nothing is hidden: as before.
        ("timeout 300 python3 -u test_a.py", TRACE, false),
        ("{ python3 test_a.py; }", TRACE, false),
        ("bash -c \"python3 test_a.py\"", TRACE, false),
        (
            "bash -eo pipefail -c \"python3 test_a.py | cat; echo done\"",
            TRACE,
            false,
        ),
        ("trap \"rm -f x\" EXIT; python3 test_a.py", TRACE, false),
        (
            "bash -c \"python3 test_a.py | tee log; exit \\${PIPESTATUS[0]}\"",
            TRACE,
            false,
        ),
        (
            "bash -c \"python3 test_a.py | tee log; rc=\\${PIPESTATUS[0]}; echo x; exit \\$rc\"",
            TRACE,
            false,
        ),
        ("python3 test_a.py; exit $?", TRACE, false),
        ("python3 test_a.py; exit", TRACE, false),
        ("python3 test_a.py; [ $? -eq 0 ]", TRACE, false),
        (
            "python3 test_a.py; if [ $? -ne 0 ]; then exit 1; fi",
            TRACE,
            false,
        ),
        (
            "rc=0; python3 test_a.py || rc=1; echo x; exit \"$rc\"",
            TRACE,
            false,
        ),
        (
            "python3 test_a.py || { rc=$?; echo x; exit ${rc}; }",
            TRACE,
            false,
        ),
        ("python3 test_a.py && echo ok | cat", TRACE, false),
        ("python3 test_a.py", TRACE, false),
        ("cd . && python3 test_a.py", TRACE, false),
        ("echo a; python3 test_a.py", TRACE, false),
        ("set -e; python3 test_a.py; echo done", TRACE, false),
        ("set -o pipefail; python3 test_a.py | cat", TRACE, false),
        ("python3 test_a.py || exit 1", TRACE, false),
        ("python3 test_a.py || { echo bad; exit 1; }", TRACE, false),
        ("python3 test_a.py || (echo bad; exit 1)", TRACE, false),
        (
            "python3 test_a.py; rc=$?; echo done; exit $rc",
            TRACE,
            false,
        ),
        ("python3 test_a.py 2>&1", TRACE, false),
        ("mvn -q test", "", false),
        ("python3 test_a.py; [ $? -eq 0 ] && echo ok", TRACE, false),
        (
            "python3 test_a.py; if [ $? -ne 0 ]; then bad=1; fi; exit $bad",
            TRACE,
            false,
        ),
        ("(python3 test_a.py || exit 1)", TRACE, false),
        ("(python3 test_a.py || exit 1) && echo ok", TRACE, false),
        (
            "{ python3 test_a.py; rc=$?; echo done; exit $rc; }; echo no",
            TRACE,
            false,
        ),
        (
            "set -o pipefail; (python3 test_a.py || exit 1) 2>&1 | tee log",
            TRACE,
            false,
        ),
        // No run of tests.
        ("command -v pytest || true; python3 test_a.py", OK, false),
        ("command -V jest; python3 test_a.py", OK, false),
        ("playwright install || true; python3 test_a.py", OK, false),
        ("playwright install; playwright test || true", "", true),
        ("jest --version; python3 test_a.py", OK, false),
        ("jest --clearCache || true; python3 test_a.py", OK, false),
        ("mocha --help | cat; python3 test_a.py", OK, false),
        ("which pytest; python3 test_a.py", OK, false),
        ("pytest --version; python3 test_a.py", OK, false),
        ("mvn -q clean; python3 test_a.py", OK, false),
        ("./tool || true", "", false),
    ] {
        // Of these runners, only the output counts here.
        let d = printing("python3", "", err, None);
        d.write(
            "bin/go",
            "#!/bin/sh\nprintf 'ok  \\tx/a\\t0.1s\\nok  \\tx/b\\t0.1s\\n'\n",
        );
        for name in [
            "ruby",
            "node",
            "jest",
            "mocha",
            "playwright",
            "pytest",
            "mvn",
            "sudo",
            // macOS has none.
            "timeout",
            "xvfb-run",
        ] {
            std::fs::copy(d.path("bin/python3"), d.path(&format!("bin/{name}"))).unwrap();
        }
        d.write("tool", "#!/bin/sh\n");
        let whole = format!("PATH=\"$PWD/bin:$PATH\"; {command}");
        d.write(
            "codeproof.toml",
            &format!("{}{}", config(&whole, ""), requirement("\"test_add\"")),
        );
        let r = d.report(&[]);
        let said = gates(&r).contains("hides the exit code of");
        if said != silent || silent && r["verdict"] != "inconclusive" {
            wrong.push(format!("{command}: {} {}", r["verdict"], gates(&r)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // A complete results file of this run stands in for the sum.
    let green = junit(&case("test_add", ""), 0);
    let r = printing("jest --silent || true", "", "", Some(&green)).report(&[]);
    assert_eq!(r["verdict"], "pass", "{}", gates(&r));
    let r = printing("timeout 60 jest --silent | cat", "", "", Some(&green)).report(&[]);
    assert_eq!(r["verdict"], "pass", "{}", gates(&r));
}

// `mvn test || mvn test` was refused after a green second try. What stands
// before the end of the build that failed is of the first one.
// @req(CP-77)
#[test]
fn a_build_that_is_run_again_is_judged_by_its_last_try() {
    let module = |n: usize| format!("[INFO] Tests run: 1, Failures: {n}, Errors: 0, Skipped: 0\n");
    let first = format!("{}[INFO] BUILD FAILURE\n", module(1));
    let green = format!("{}[INFO] BUILD SUCCESS\n", module(0));
    // With `testFailureIgnore`, the last try succeeds, too.
    let ignored = format!("{}{green}", module(1));
    for (command, out, passes) in [
        ("mvn test || mvn test", format!("{first}{green}"), true),
        ("mvn test || mvn test", format!("{first}{first}"), false),
        ("mvn test || mvn test", format!("{first}{ignored}"), false),
        ("mvn test || mvn test", ignored.clone(), false),
        ("mvn test; mvn test", format!("{first}{green}"), false),
        ("mvn test || mvn test -o", format!("{first}{green}"), false),
    ] {
        let d = printing("mvn test", &out, "", None);
        // `PATH=… mvn` would be another setting than that of the second try.
        let whole = format!("PATH=\"$PWD/bin:$PATH\"; {command}");
        let more = requirement("\"test_add\"");
        d.write("codeproof.toml", &format!("{}{more}", config(&whole, "")));
        let r = d.report(&[]);
        assert_eq!(
            r["verdict"] == "pass",
            passes,
            "{command}: {}\n{out}",
            gates(&r)
        );
        let again = r["limitations"].to_string().contains("run again");
        assert_eq!(again, passes, "{command}\n{out}");
    }
    // What can be done is named: a filter, and the setting of Gradle.
    let cut = "===== test session starts =====\ncollected 1 item\n";
    let r = printing("pytest | head -5", cut, "", None).report(&[]);
    assert!(gates(&r).contains("a filter"), "{}", gates(&r));
    let twice = junit(&(case("test_add", FAILS) + &case("test_add", "")), 1);
    let r = printing("gradle test", GRADLE, "", Some(&twice)).report(&[]);
    assert!(gates(&r).contains("mergeReruns"), "{}", gates(&r));
    let once = junit(&case("test_add", FAILS), 1);
    let r = printing("gradle test", GRADLE, "", Some(&once)).report(&[]);
    assert!(!gates(&r).contains("mergeReruns"), "{}", gates(&r));
}

const NODE_SPEC: &str = "\
1 failed, 2 passed in 0.1s
not ok 1 - x
Tests:       1 failed, 1 total
payment failed

1 failing
FAILED (failures=1)
✔ test_add (1.070217ms)
✖ later (0.853663ms) # TODO
✔ noisy (0.854491ms)
ℹ tests 3
ℹ suites 0
ℹ pass 2
ℹ fail 0
ℹ cancelled 0
ℹ skipped 0
ℹ todo 1
ℹ duration_ms 193.239116

✖ failing tests:

test at a.test.js:3:1
✖ later (0.853663ms) # TODO
  AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:
";
const NODE_TAP: &str = "\
TAP version 13
# 1 failed, 2 passed in 0.1s
# not ok 1 - x
# Tests:       1 failed, 1 total
# 1 failing
# Subtest: test_add
ok 1 - test_add
  ---
  duration_ms: 1.095939
  type: 'test'
  ...
# FAILED (failures=1)
# Subtest: later
not ok 2 - later # TODO
  ---
  duration_ms: 2.22803
  type: 'test'
  failureType: 'testCodeFailure'
  ...
1..2
# tests 2
# suites 0
# pass 1
# fail 0
# cancelled 0
# skipped 0
# todo 1
# duration_ms 114.661388
";
const GO_V: &str = "\
=== RUN   TestAdd
--- PASS: TestAdd (0.00s)
=== RUN   TestNoise
FAIL\tq\t0.1s
1 failed in 0.1s
--- PASS: TestNoise (0.00s)
=== RUN   TestPar
=== PAUSE TestPar
=== CONT  TestPar
FAIL\tq\t0.1s
--- PASS: TestPar (0.00s)
PASS
ok  \tx\t0.004s
";
const GO_JSON: &str = r#"{"Action":"start","Package":"x"}
{"Action":"run","Package":"x","Test":"TestNoise"}
{"Action":"output","Package":"x","Test":"TestNoise","Output":"=== RUN   TestNoise\n"}
{"Action":"output","Package":"x","Test":"TestNoise","Output":"--- FAIL: TestQ (0.00s)\n"}
{"Action":"output","Package":"x","Test":"TestNoise","Output":"FAIL\tq\t0.1s\n"}
{"Action":"output","Package":"x","Test":"TestNoise","Output":"--- PASS: TestNoise (0.00s)\n"}
{"Action":"pass","Package":"x","Test":"TestNoise","Elapsed":0}
{"Action":"output","Package":"x","Output":"PASS\n"}
{"Action":"output","Package":"x","Output":"ok  \tx\t0.004s\n"}
{"Action":"pass","Package":"x","Elapsed":0.004}
"#;
const MINITEST: &str = "\
Run options: --seed 52666

# Running:

.1 runs, 1 assertions, 1 failures, 0 errors, 0 skips
.

Finished in 0.004867s, 410.9071 runs/s, 410.9071 assertions/s.

2 runs, 2 assertions, 0 failures, 0 errors, 0 skips
";
const PYTEST_S: &str = "\
============================= test session starts ==============================
platform linux -- Python 3.13.18, pytest-9.1.1, pluggy-1.6.0 -- /usr/local/bin/python3
plugins: anyio-4.15.1
collecting ... collected 2 items

test_a.py::test_add PASSED
test_a.py::test_tool F
FAILED (failures=1)
1 failed in 0.12s
PASSED

============================== 2 passed in 0.16s ===============================
";
const UNITTEST: &str = "\
.F
======================================================================
FAIL: test_x (inner.T.test_x)
----------------------------------------------------------------------
Traceback (most recent call last):
AssertionError: None

----------------------------------------------------------------------
Ran 1 test in 0.000s

FAILED (failures=1)
.
----------------------------------------------------------------------
Ran 2 tests in 0.127s

OK
";
const SUREFIRE: &str = "\
[INFO] Running x.ATest
1 failed in 0.1s
Tests run: 2, Failures: 1, Errors: 0, Skipped: 0
[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: 0.235 s -- in x.ATest
[INFO] 
[INFO] Results:
[INFO] 
[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0
[INFO] 
[INFO] BUILD SUCCESS
";

// The outputs of green runs whose tests print those of other runners, as they
// were recorded: by the runner itself, and by what starts it.
// @req(CP-77)
#[test]
fn a_green_run_that_prints_the_failures_of_others_stays_green() {
    let echoed = format!("3 errors in 0 files\nnode --test\n{NODE_TAP}");
    let npm = format!("\n> test\n> node --test\n\n{NODE_SPEC}");
    let cases: &[(&str, &str, &str)] = &[
        ("node --test", NODE_SPEC, ""),
        ("node --test", NODE_TAP, ""),
        ("npm test", &npm, ""),
        ("make test", &echoed, ""),
        ("go test -v ./...", GO_V, ""),
        ("make test", GO_V, ""),
        ("go test -json ./...", GO_JSON, ""),
        ("ruby test_a.rb", MINITEST, ""),
        ("ruby -Itest test/a_test.rb", MINITEST, ""),
        ("pytest -v -s", PYTEST_S, UNITTEST),
        ("make test", PYTEST_S, ""),
        ("sh ci.sh", PYTEST_S, ""),
        ("python3 -m unittest", "", UNITTEST),
        ("python3 test_a.py", "", UNITTEST),
        ("python3 manage.py test", "", UNITTEST),
        ("mvn test", SUREFIRE, ""),
        ("make test", SUREFIRE, ""),
        ("sh ci.sh", SUREFIRE, ""),
    ];
    for (command, out, err) in cases {
        let r = printing(command, out, err, None).report(&[]);
        assert!(!gates(&r).contains(GATE), "{command}: {}\n{out}", gates(&r));
        assert_ne!(r["verdict"], "fail", "{command}\n{out}");
    }
    // Two of unittest in a script look like one that a test started. And a
    // program that is no file of tests may start several.
    for command in ["make test", "python3 ci.py"] {
        let r = printing(command, "", UNITTEST, None).report(&[]);
        assert!(gates(&r).contains(GATE), "{command}");
    }
    // A complete file of the runner that is known stands in for its sum.
    let green = junit(&case("test_add", ""), 0);
    let foreign = "1 failed, 2 passed in 0.10s\n";
    let r = printing("mvn -q test", foreign, "", Some(&green)).report(&[]);
    assert_eq!(r["verdict"], "pass", "{}", gates(&r));
    // It is not known whose sum this is: that of a second runner, perhaps.
    let r = printing("make test", foreign, "", Some(&green)).report(&[]);
    assert_eq!(r["verdict"], "inconclusive", "{}", gates(&r));
    // And no file outweighs the sum of the runner itself, but for tries that
    // the file marks as made good: Gradle counts them, too.
    let r = printing("gradle test", GRADLE, "", Some(&green)).report(&[]);
    assert_eq!(r["verdict"], "inconclusive", "{}", gates(&r));
    let flaky = junit(&case("test_add", "<flakyFailure message=\"x\"/>"), 0);
    let r = printing("gradle test", GRADLE, "", Some(&flaky)).report(&[]);
    assert_eq!(r["verdict"], "pass", "{}", gates(&r));
}

const FAILS: &str = "<failure message=\"x\">boom</failure>";

fn junit(cases: &str, failures: usize) -> String {
    let tests = cases.matches("<testcase").count();
    format!(
        "<testsuite name=\"t\" tests=\"{tests}\" failures=\"{failures}\" errors=\"0\" skipped=\"0\">{cases}</testsuite>"
    )
}

fn case(name: &str, inner: &str) -> String {
    format!("<testcase name=\"{name}\" classname=\"test_a\" time=\"0\">{inner}</testcase>")
}

// E1 in results files: a mapped test that failed is a FAIL, another one is
// INCONCLUSIVE and named. A test that passed when it was run again is no
// failure if the file marks it as such. A pass of the same name beside the
// failure is another test: a row of a data provider, a second configuration.
// `rerunFailure` without a last result tells nothing.
// @req(CP-77)
#[test]
fn a_results_file_decides_by_what_it_lists_as_failed() {
    let ok = case("test_add", "");
    let cases = [
        ("all pass", junit(&ok, 0), "pass", ""),
        (
            "mapped fails",
            junit(&case("test_add", FAILS), 1),
            "fail",
            "",
        ),
        (
            "other fails",
            junit(&format!("{ok}{}", case("fee", FAILS)), 1),
            "inconclusive",
            "fee",
        ),
        (
            "another one of that name passes",
            junit(&format!("{ok}{}{}", case("fee", FAILS), case("fee", "")), 1),
            "inconclusive",
            "fee",
        ),
        (
            "mapped, and another one of that name passes",
            junit(&format!("{}{ok}", case("test_add", FAILS)), 1),
            "fail",
            "",
        ),
        (
            "flakyFailure",
            junit(
                &format!(
                    "{ok}{}",
                    case("fee", "<flakyFailure message=\"x\" type=\"E\"/>")
                ),
                0,
            ),
            "pass",
            "",
        ),
        (
            "rerunFailure",
            junit(
                &format!(
                    "{ok}{}",
                    case("fee", "<rerunFailure message=\"x\" type=\"E\"/>")
                ),
                0,
            ),
            "inconclusive",
            "fee",
        ),
    ];
    for (what, xml, verdict, named) in cases {
        let r = printing("run-tests", "", "", Some(&xml)).report(&[]);
        assert_eq!(
            r["verdict"],
            verdict,
            "{what}: {} {}",
            gates(&r),
            r["requirements"]
        );
        assert!(r.to_string().contains(named), "{what}");
    }
}

// E1: the same run was judged otherwise by each command that reads it. The
// remote runner's result, the evidence and `compare` said that it passed.
// @req(CP-77)
#[test]
fn every_path_judges_such_a_run_the_same() {
    let red = printing("pytest -v", PYTEST_V, "", None);
    let green = printing(
        "pytest -v",
        &PYTEST_V
            .replace(" FAILED ", " PASSED ")
            .replace("1 failed, 1 passed", "2 passed")
            .replace("FAILED test_pay", "PASSED test_pay"),
        "",
        None,
    );
    for (d, passed) in [(&red, false), (&green, true)] {
        let o = d.run(&[
            "verify",
            ".",
            "--no-artifact",
            "--format",
            "json",
            "--output",
            "r.json",
        ]);
        assert_eq!(o.status.code(), Some(if passed { 0 } else { 3 }), "{o:?}");
        let shown = d.text(&["verify", ".", "--no-artifact"]);
        assert_eq!(shown.contains("FAILURES REPORTED"), !passed, "{shown}");
        // What is true of every report is not repeated in each. That this
        // project is in no repository is true of this one.
        let limits = shown.split("Limitations").nth(1).unwrap_or_default();
        let limits = limits.lines().filter(|l| l.contains("- "));
        // A requirement whose own tests passed says what they passed in.
        let (of_run, limits): (Vec<&str>, Vec<&str>) =
            limits.partition(|l| l.contains("The test command exited 0, but"));
        assert_eq!(of_run.len(), usize::from(!passed), "{shown}");
        assert_eq!(limits.len(), 1, "{shown}");
        assert!(limits[0].contains("No commit was recorded"), "{shown}");
        let e = d.run(&["evidence", "--from", "r.json"]);
        let e: Value = serde_json::from_slice(&e.stdout).unwrap_or_else(|_| panic!("{e:?}"));
        let suite = e["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "tests.suite");
        let want = if passed { "pass" } else { "inconclusive" };
        assert_eq!(suite.unwrap()["verdict"], want, "{e}");
    }
    let before = green.path("r.json");
    let c = red.text(&["compare", before.to_str().unwrap(), "r.json"]);
    assert!(c.contains("exits 0 although tests failed"), "{c}");
    let c = green.text(&["compare", "r.json", "r.json"]);
    assert!(!c.contains("exits 0 although"), "{c}");
}

/// A `cmesh` that runs the bundle here.
const CMESH: &str = r#"#!/bin/sh
S="$CMESH_STATE"
case $1 in
submit) rm -rf "$S"; mkdir -p "$S/0"; cp -r bundle "$S/0/"; echo "submitted job 7";;
wait) (cd "$S/0" && CMESH_JOB=7 CMESH_TASK_INDEX=0 CMESH_ATTEMPT=1 sh ./bundle/cp-task.sh 0 >/dev/null 2>&1);;
fetch) for a; do [ "$b" = "-o" ] && o=$a; b=$a; done; mkdir -p "${o:-$4}/0"; cp -r "$S/0/out" "${o:-$4}/0/";;
esac
"#;

// E2: `--cmesh ./bin/cmesh`, or a relative entry of PATH, never started: the
// program was looked for from the staging directory. E1 on that path, too.
// @req(CP-77)
#[test]
fn a_remote_run_finds_its_program_and_judges_what_it_prints() {
    let path = std::env::var("PATH").unwrap();
    for (out, verdict) in [
        ("2 passed in 0.10s", "pass"),
        ("1 failed, 1 passed in 0.10s", "inconclusive"),
    ] {
        let d = Dir::new(&PY);
        d.write("tools/cmesh", CMESH);
        d.write("codeproof.toml", &config(&format!("echo '{out}'"), ""));
        d.commit();
        let absolute = d.path("tools/cmesh");
        let ways = [
            (vec!["--cmesh", absolute.to_str().unwrap()], path.clone()),
            (vec!["--cmesh", "./tools/cmesh"], path.clone()),
            (vec!["--cmesh", "tools/cmesh"], path.clone()),
            (vec![], format!("tools:{path}")),
        ];
        for (args, path) in ways {
            let mut all = vec!["remote", ".", "-o", "remote.json"];
            all.extend(&args);
            let o = d
                .command(&all)
                .env("PATH", &path)
                .env("CMESH_STATE", d.0.path().join("state"))
                .env("CMESH_COORDINATOR", "127.0.0.1:1")
                .env("CMESH_FINGERPRINT", "aa".repeat(32))
                .env("CMESH_ADMIN_TOKEN", "none")
                .output()
                .unwrap();
            let text = std::fs::read_to_string(d.path("remote.json"))
                .unwrap_or_else(|_| panic!("{args:?}: {o:?}"));
            let r: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(r["checks"][0]["verdict"], verdict, "{args:?} {out}: {r}");
            std::fs::remove_file(d.path("remote.json")).unwrap();
        }
    }
}

// Side defect of E1: node's `spec` output under `|| true` had the failed test
// among the skipped ones. One that fails after `skip()` is skipped to node.
// @req(CP-77)
#[test]
fn a_failed_test_of_node_is_not_called_skipped() {
    let files = [
        ("a.py", "x = 1\n"),
        (
            "a.test.js",
            "const {test}=require('node:test');const assert=require('node:assert');\ntest('adds',()=>{assert.strictEqual(1,1)});\ntest('fee',()=>{assert.strictEqual(6,4)});\n",
        ),
    ];
    let spec = |line: &str, fail: usize, skipped: usize| {
        format!(
            "✔ adds (0.5ms)\n{line}\nℹ tests 2\nℹ suites 0\nℹ pass 1\nℹ fail {fail}\nℹ cancelled 0\nℹ skipped {skipped}\nℹ todo 0\nℹ duration_ms 50.1\n"
        )
    };
    let xml = |inner: &str| {
        format!(
            "<testsuites>\n<testcase name=\"adds\" time=\"0.0004\" classname=\"test\"/>\n<testcase name=\"fee\" time=\"0.0004\" classname=\"test\" failure=\"x\">{inner}<failure type=\"testCodeFailure\" message=\"x\">boom</failure></testcase>\n<!-- tests 2 -->\n</testsuites>\n"
        )
    };
    let skip = "<skipped type=\"skipped\" message=\"no db\"/>";
    for (out, skipped) in [
        (spec("✖ fee (0.66ms)", 1, 0), false),
        (spec("﹣ fee (0.66ms) # no db", 0, 1), true),
        (xml(""), false),
        (xml(skip), true),
    ] {
        let d = Dir::new(&files);
        d.write("out.txt", &out);
        d.write(
            "codeproof.toml",
            &format!("{}{}", config("cat out.txt", ""), requirement("\"fee\"")),
        );
        let r = d.report(&[]);
        assert_ne!(r["verdict"], "pass", "{out}");
        let said = r["requirements"][0]["reasons"].to_string();
        assert_eq!(said.contains("skipped"), skipped, "{out}\n{said}");
    }
}

const LIMIT: &str = "nothing in the project matches `gone.py`";

// T1b: the limitations of a requirement stood in the JSON only. Everything
// that people read shows them now, once, and no verdict changes.
// @req(CP-77)
#[test]
fn every_output_shows_the_limitations() {
    let build = |files: &str| {
        let d = Dir::new(&PY);
        let two = format!(
            "{}{}",
            requirement("\"test_add\""),
            requirement("\"test_add\"").replace("R-1", "R-2")
        );
        d.write(
            "codeproof.toml",
            &format!("{}{}", config("true", ""), two.replace("\"a.py\"", files)),
        );
        d.commit();
        d
    };
    let (d, control) = (build("\"a.py\", \"gone.py\""), build("\"a.py\""));
    let outputs: &[&[&str]] = &[
        &["verify", ".", "--no-artifact"],
        &["verify", ".", "--no-artifact", "--format", "markdown"],
        &["verify", ".", "--no-artifact", "--format", "html"],
        &["verify", ".", "--no-artifact", "--format", "sarif"],
        &["compare", "r.json", "r.json"],
        &["compare", "r.json", "r.json", "--format", "markdown"],
        &["compare", "r.json", "r.json", "--format", "json"],
        &["evidence", "--from", "r.json"],
    ];
    for d in [&d, &control] {
        d.run(&[
            "verify",
            ".",
            "--no-artifact",
            "--format",
            "json",
            "--output",
            "r.json",
        ]);
    }
    for args in outputs {
        let (with, without) = (d.run(args), control.run(args));
        assert_eq!(with.status.code(), without.status.code(), "{args:?}");
        let text = String::from_utf8_lossy(&with.stdout)
            .replace("\\`", "`")
            .replace("&#96;", "`");
        assert!(text.contains("gone.py"), "{args:?}: {text}");
        // Evidence has a check for each requirement.
        let times = if args[0] == "evidence" { 2 } else { 1 };
        assert_eq!(
            text.matches("nothing in the project matches").count(),
            times,
            "{args:?}: {text}"
        );
        assert!(!text.contains("Traceability links"), "{args:?}");
        let text = String::from_utf8_lossy(&without.stdout).into_owned();
        assert!(
            !text.contains("nothing in the project matches"),
            "{args:?}: {text}"
        );
    }
    let whole = d.report(&[]);
    assert!(
        whole["requirements"][0]["limitations"]
            .to_string()
            .contains(LIMIT)
    );
}

// T1b for the gate: what it prints and what it records.
// @req(CP-77)
#[test]
fn the_gate_warns_of_the_limitations() {
    let d = Dir::new(&PY);
    let two = requirement("\"test_add\"").replace("\"a.py\"", "\"a.py\", \"gone.py\"");
    d.write("codeproof.toml", &format!("{}{two}", config("true", "")));
    d.write(
        "policy.toml",
        "[policy]\nname = \"p\"\nrequire_all_checks_pass = true\n",
    );
    d.commit();
    d.run(&[
        "verify",
        ".",
        "--no-artifact",
        "--format",
        "json",
        "--output",
        "r.json",
    ]);
    let e = d.run(&["evidence", "--from", "r.json"]);
    std::fs::write(d.path("e.json"), &e.stdout).unwrap();
    let o = d.run(&[
        "gate",
        "--policy",
        "policy.toml",
        "--report",
        "e.json",
        "--decision-out",
        "d.json",
    ]);
    let said = String::from_utf8_lossy(&[o.stdout.clone(), o.stderr.clone()].concat()).into_owned();
    assert!(said.contains(LIMIT), "{said}");
    let decision = std::fs::read_to_string(d.path("d.json")).unwrap_or_else(|_| panic!("{said}"));
    let decision: Value = serde_json::from_str(&decision).unwrap();
    assert!(
        decision["warnings"].to_string().contains(LIMIT),
        "{decision}"
    );
}

// T2: a name in `tests` that matches nothing was not told, and the other
// names kept the requirement VERIFIED although the test was gone.
// @req(CP-77)
#[test]
fn a_name_that_matches_no_test_is_told() {
    const GONE: &str = "are not found";
    const NOTE: &str = "no test that was found matches";
    // A runner that names each test, one that does not, and a script of which
    // it is not known whether it runs another one, too.
    let names = "PATH=\"$PWD/bin:$PATH\" pytest -v";
    let quiet = "true";
    let script = "sh bin/pytest";
    // Another file, the entry, the command, and what is said of the entry.
    type Case<'a> = (&'a [(&'a str, &'a str)], &'a str, &'a str, &'a str);
    let cases: &[Case<'_>] = &[
        (&[], "test_limit", names, GONE),
        (&[], "test_limit2", names, GONE),
        (&[], "refund above the limit is refused", names, GONE),
        // It is written about, and nowhere tested.
        (
            &[("notes.md", "test_limit was removed\n")],
            "test_limit",
            names,
            GONE,
        ),
        (&[("b.py", "# test_limit\n")], "test_limit", names, GONE),
        // Where not every test is named, one may have been made that no source
        // shows.
        (&[], "test_limit", quiet, NOTE),
        (&[], "test_limit", script, NOTE),
        (
            &[("test_b.py", "setattr(T, 'test_%s' % 'limit', f)\n")],
            "test_limit",
            quiet,
            NOTE,
        ),
        // Controls: these match.
        (&[], "test_add", names, ""),
        (&[], "test_*", names, ""),
        (&[], "test_a.py", names, ""),
        (&[], "test_a.py::test_add", names, ""),
        (&[], "R-1", names, ""),
        // Of what is no plain name, it cannot be told whether it has to.
        (&[], "test_limit*", names, NOTE),
        (&[], "tests/limits.py", names, NOTE),
        (&[], "test_a.py::test_limit", names, NOTE),
        (&[], "AUTH-01", names, NOTE),
        (&[], "@smoke", names, NOTE),
        // A marker or a tag, and the title of a suite.
        (&[], "slow", names, NOTE),
        (
            &[("b.test.js", "describe('full cart', () => {});\n")],
            "full cart",
            names,
            NOTE,
        ),
        // It can stand in what is not analysed, or be put together.
        (
            &[("limits.bats", "@test \"test_limit\" { true; }\n")],
            "test_limit",
            names,
            NOTE,
        ),
        (
            &[("member/limit_test.lua", "function test_limit() end\n")],
            "test_limit",
            names,
            NOTE,
        ),
        (
            &[("tests.yaml", "test_name: test_limit\n")],
            "test_limit",
            names,
            NOTE,
        ),
        (
            &[("cases.json", "[{\"name\": \"sum of zero\"}]\n")],
            "sum of zero",
            names,
            NOTE,
        ),
        // It is the case of a test, or what one may be called.
        (&[], "test_add[1-2]", names, NOTE),
        (
            &[(
                "b.test.js",
                "for (const n of [1, 2]) test(`adds ${n} to it`, () => { expect(f(n)).toBe(3); });\n",
            )],
            "adds 1 to it",
            names,
            NOTE,
        ),
        // Only the runner knows it.
        (
            &[],
            "test_limit",
            "echo 'test_a.py::test_add PASSED [ 50%]'; echo 'x.py::test_limit PASSED [100%]'; echo '2 passed in 0.01s'",
            "",
        ),
        // Go writes `_` for a space.
        (
            &[],
            "adds zero",
            "echo 'test_a.py::test_add PASSED [ 50%]'; echo 'x.py::test_t[adds_zero] PASSED [100%]'; echo '2 passed in 0.01s'",
            "",
        ),
    ];
    let mut wrong = Vec::new();
    for (files, entry, command, said) in cases {
        let d = Dir::new(&PY);
        d.write(
            "bin/pytest",
            "#!/bin/sh\necho 'test_a.py::test_add PASSED [100%]'; echo '1 passed in 0.01s'\n",
        );
        for (rel, text) in *files {
            d.write(rel, text);
        }
        d.write(
            "codeproof.toml",
            &format!(
                "{}{}",
                config(command, ""),
                requirement(&format!("\"test_add\", \"{entry}\""))
            ),
        );
        let r = &d.report(&[])["requirements"][0];
        let (reasons, limitations) = (r["reasons"].to_string(), r["limitations"].to_string());
        let right = match *said {
            GONE => reasons.contains(GONE) && reasons.contains(entry) && r["status"] != "verified",
            NOTE => {
                limitations.contains(NOTE) && limitations.contains(entry) && !reasons.contains(GONE)
            }
            _ => !reasons.contains(GONE) && !limitations.contains(NOTE),
        };
        if !right {
            wrong.push(format!(
                "{entry} {files:?} {command}: {} {reasons} {limitations}",
                r["status"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n---\n"));
}

/// Answers every request with 200, and gives back what it was sent.
fn server() -> (u16, std::sync::mpsc::Receiver<String>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) {
                    Ok(n) if n > 0 => got.extend(&buf[..n]),
                    _ => break,
                }
            }
            let _ =
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            if tx.send(String::from_utf8_lossy(&got).into_owned()).is_err() {
                return;
            }
        }
    });
    (port, rx)
}

fn with_contract(id: &str, path: &str, more: &str) -> Dir {
    let d = Dir::new(&PY);
    let contract = format!(
        "[[contracts]]\nname = \"c\"\nrequirement_id = \"{id}\"\nkind = \"http\"\npath = \"{path}\"\n{more}\n"
    );
    d.write(
        "codeproof.toml",
        &format!(
            "{}{}{contract}",
            config("true", ""),
            requirement("\"test_add\"")
        ),
    );
    d
}

// E3: a line break in the path or the method of a contract wrote headers of
// its own, or a second request. In a header it was left out already.
// @req(CP-77)
#[test]
fn a_contract_sends_one_request_as_it_is_written() {
    let (port, got) = server();
    let base = format!("http://127.0.0.1:{port}");
    let run = |d: &Dir| {
        d.report(&["--run-contracts", "--contract-base-url", &base])["contract_results"][0].clone()
    };
    for (path, more) in [
        ("/a HTTP/1.1\\r\\nX-Injected: 1\\r\\n\\r\\nGET /second", ""),
        ("/a\\nX-Injected: 1", ""),
        ("/a\\tb", ""),
        (
            "/m",
            "method = \"GET / HTTP/1.1\\r\\nX-Injected: 1\\r\\nX:\"",
        ),
        ("/m", "method = \"GET /x\""),
    ] {
        let c = run(&with_contract("R-1", path, more));
        assert_eq!(c["outcome"], "error", "{path} {more}: {c}");
        assert!(got.try_recv().is_err(), "{path} {more} was sent");
    }
    for (path, more, first) in [
        ("/plain?a=1&b=%0D", "", "GET /plain?a=1&b=%0D HTTP/1.1"),
        ("/m", "method = \"patch\"", "PATCH /m HTTP/1.1"),
        (
            "/h",
            "[contracts.headers]\nX-A = \"1\\r\\nX-Injected: 2\"",
            "GET /h HTTP/1.1",
        ),
        // E4: the port was read as `PORT?x=1`.
        (&format!("{base}?x=1"), "", "GET /?x=1 HTTP/1.1"),
    ] {
        let c = run(&with_contract("R-1", path, more));
        assert_eq!(c["outcome"], "passed", "{path} {more}: {c}");
        let sent = got.recv().unwrap();
        assert!(sent.starts_with(first), "{sent}");
        assert!(!sent.contains("\r\nX-Injected"), "{sent}");
    }
}

// E4: a contract for a requirement that is not configured counted for none,
// and one with an address of its own did not ask the server that was given
// with `--contract-base-url`. Neither was told.
// @req(CP-77)
#[test]
fn a_contract_that_counts_for_nothing_or_asks_another_server_is_told() {
    let (port, _got) = server();
    let (other, _too) = server();
    let base = format!("http://127.0.0.1:{port}");
    let run = |d: &Dir| {
        d.report(&["--run-contracts", "--contract-base-url", &base])["limitations"].to_string()
    };
    let lost = "counts for none";
    let own = "its own address";
    for (id, path, says) in [
        ("R-1", "/p".to_string(), ""),
        ("r-1", "/p".to_string(), ""),
        ("R-01", "/p".to_string(), lost),
        ("R-1", format!("{base}/p"), ""),
        ("R-1", format!("http://127.0.0.1:{other}/p"), own),
    ] {
        let d = with_contract(id, &path, "");
        let said = run(&d);
        for text in [lost, own] {
            assert_eq!(said.contains(text), says == text, "{id} {path}: {said}");
        }
        let doctor = d.text(&["doctor", "."]);
        assert_eq!(doctor.contains(lost), says == lost, "{id}: {doctor}");
    }
}
