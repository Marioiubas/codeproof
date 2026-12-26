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
// @req(CP-76)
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
// @req(CP-76)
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
// INCONCLUSIVE and named, and a test that passed when it was run again is no
// failure, mapped (it was a FAIL) or not. `rerunFailure` without a last
// result tells nothing.
// @req(CP-76)
#[test]
fn a_results_file_decides_with_the_last_result_of_a_test() {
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
            "other flaky",
            junit(&format!("{ok}{}{}", case("fee", FAILS), case("fee", "")), 1),
            "pass",
            "",
        ),
        (
            "mapped flaky",
            junit(&format!("{}{ok}", case("test_add", FAILS)), 1),
            "pass",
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
        if what.ends_with(" flaky") {
            assert!(
                r["limitations"].to_string().contains("again"),
                "{what}: {}",
                r["limitations"]
            );
        }
    }
}

// E1: the same run was judged otherwise by each command that reads it. The
// remote runner's result, the evidence and `compare` said that it passed.
// @req(CP-76)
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
        // What is true of every report is not repeated in each.
        assert!(!shown.contains("Limitations"), "{shown}");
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
// @req(CP-76)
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
// @req(CP-76)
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
// @req(CP-76)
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
// @req(CP-76)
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
// @req(CP-76)
#[test]
fn a_name_that_matches_no_test_is_told() {
    const GONE: &str = "are not found";
    const NOTE: &str = "no test that was found matches";
    let say = "echo 'test_a.py::test_add PASSED [100%]'; echo '1 passed in 0.01s'";
    let quiet = "true";
    // Another file, the entry, the command, and what is said of the entry.
    type Case<'a> = (&'a [(&'a str, &'a str)], &'a str, &'a str, &'a str);
    let cases: &[Case<'_>] = &[
        (&[], "test_limit", quiet, GONE),
        (&[], "refund above the limit is refused", quiet, GONE),
        (&[], "test_limit", say, GONE),
        // It is written about, and nowhere tested.
        (
            &[("notes.md", "test_limit was removed\n")],
            "test_limit",
            quiet,
            GONE,
        ),
        // Controls: these match.
        (&[], "test_add", quiet, ""),
        (&[], "test_*", quiet, ""),
        (&[], "test_a.py", quiet, ""),
        (&[], "test_a.py::test_add", quiet, ""),
        (&[], "R-1", quiet, ""),
        // Of what is no plain name, it cannot be told whether it has to.
        (&[], "test_limit*", quiet, NOTE),
        (&[], "tests/limits.py", quiet, NOTE),
        (&[], "test_a.py::test_limit", quiet, NOTE),
        (&[], "AUTH-01", quiet, NOTE),
        (&[], "@smoke", quiet, NOTE),
        (&[], "test_limit2", quiet, GONE),
        // It can stand in what is not analysed, or be put together.
        (
            &[("limits.bats", "@test \"test_limit\" { true; }\n")],
            "test_limit",
            quiet,
            NOTE,
        ),
        (
            &[("member/limit_test.lua", "function test_limit() end\n")],
            "test_limit",
            quiet,
            NOTE,
        ),
        (
            &[("tests.yaml", "test_name: test_limit\n")],
            "test_limit",
            quiet,
            NOTE,
        ),
        // It is the case of a test, or what one may be called.
        (&[], "test_add[1-2]", quiet, NOTE),
        (
            &[(
                "b.test.js",
                "for (const n of [1, 2]) test(`adds ${n} to it`, () => { expect(f(n)).toBe(3); });\n",
            )],
            "adds 1 to it",
            quiet,
            NOTE,
        ),
        (
            &[("gen.py", "NAMES = ['test_limit']\n")],
            "test_limit",
            quiet,
            NOTE,
        ),
        // Only the runner knows it.
        (
            &[],
            "test_limit",
            "echo 'test_a.py::test_add PASSED [ 50%]'; echo 'x.py::test_limit PASSED [100%]'; echo '2 passed in 0.01s'",
            "",
        ),
    ];
    let mut wrong = Vec::new();
    for (files, entry, command, said) in cases {
        let d = Dir::new(&PY);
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
// @req(CP-76)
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
// @req(CP-76)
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
