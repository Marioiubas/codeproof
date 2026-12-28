//! 1.0.0-rc.12: runs that did not end and passed all the same (CP-79, the part
//! on runs of the 1.0.0-rc.11 audit). A run that shows that it began, by a
//! header, a line of a test or its points, and prints no sum did not end.
//! Each refusal is checked beside a control. The outputs are as pytest 9.1,
//! unittest of Python 3.13 and Bun 1.4 printed them; those of pytest-sugar,
//! Mocha's `dot`, Deno and Django are written as their sources have them. None
//! is needed here.
#![cfg(unix)]

use codeproof::mcp::{McpConfig, handle_rpc_value};
use codeproof::verifier::{VerifyOptions, verify_project};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

struct Dir(tempfile::TempDir);

const TOML: &str = "[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\nfiles = [\"a.py\"]\ntests = [\"test_add\"]\n";

/// Prints what the file for its last word has, or else that for its name.
const PROGRAM: &str = "#!/bin/sh\nfor a; do :; done\ncat \"$0.$a.out\" 2>/dev/null || cat \"$0.out\" 2>/dev/null\nexit 0\n";

impl Dir {
    fn new(command: &str, more: &[(&str, &str)]) -> Self {
        let d = Self(tempfile::tempdir().unwrap());
        d.write("a.py", "def add(a, b):\n    return a + b\n");
        let test = "from a import add\n\ndef test_add():\n    assert add(1, 2) == 3\n";
        d.write("test_a.py", test);
        for (rel, text) in more {
            d.write(rel, text);
        }
        d.command(command, "");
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

    fn command(&self, command: &str, project: &str) {
        let bin = self.path("bin");
        self.write(
            "codeproof.toml",
            &format!(
                "[project]\nname = \"x\"\ntest_command = '''PATH=\"{}:$PATH\"; {command}'''\n{project}\n{TOML}",
                bin.to_str().unwrap()
            ),
        );
    }

    fn report(&self) -> Value {
        let mut opts = VerifyOptions::for_path(self.path(""));
        opts.write_artifact = false;
        serde_json::to_value(verify_project(&opts).unwrap()).unwrap()
    }
}

/// The names of the programs that stand in for runners.
const PROGRAMS: &[&str] = &[
    "pytest", "python3", "bun", "mocha", "deno", "make", "coverage", "jest", "ruby",
];

/// The verdict of a run of `command` in which each program prints what `out`
/// has for it, and all that the report says.
fn verdict(command: &str, more: &[(&str, &str)], out: &[(&str, &str)]) -> (String, String) {
    let d = Dir::new(command, more);
    for name in PROGRAMS {
        d.write(&format!("bin/{name}"), PROGRAM);
    }
    for (name, text) in out {
        d.write(&format!("bin/{name}.out"), text);
    }
    let r = d.report();
    (r["verdict"].as_str().unwrap().to_string(), r.to_string())
}

const DOTS: &str =
    "..s                                                                      [100%]\n";
const SUM: &str = "2 passed, 1 skipped in 0.01s\n";
const MANY: &str =
    "........................................................................ [ 80%]\n";

// `pytest -q` prints no header, and only a whole line of points was read: a
// suite of which a test failed, and another one ended the process with 0,
// passed.
// @req(CP-79)
#[test]
fn a_run_of_pytest_that_has_to_print_a_sum_ends_with_it() {
    let q = "[pytest]\naddopts = -q\n";
    let toml = "[tool.pytest.ini_options]\naddopts = [\"-ra\", \"-q\"]\n";
    let cfg = "[tool:pytest]\naddopts = -q\n";
    // At -1 and above.
    let sum = [
        ("pytest -q", vec![]),
        ("python3 -m pytest -q -x --tb=no", vec![]),
        ("pytest --quiet --no-summary", vec![]),
        ("pytest --verbosity=-1", vec![]),
        ("pytest -xqs", vec![]),
        ("pytest -qqv", vec![]),
        ("pytest -q -k 'qq or -q'", vec![]),
        ("PYTEST_ADDOPTS=-q pytest", vec![]),
        ("export PYTEST_ADDOPTS=-q; pytest", vec![]),
        ("sh -c 'pytest -q'", vec![]),
        ("timeout 60 pytest -q && true", vec![]),
        ("coverage run -m pytest -q", vec![]),
        ("pytest", vec![("pytest.ini", q)]),
        ("pytest", vec![("pyproject.toml", toml)]),
        ("pytest", vec![("setup.cfg", cfg)]),
        ("cd sub && pytest", vec![("sub/tox.ini", q)]),
        ("pytest sub", vec![("sub/pytest.ini", q)]),
        ("pytest -q -o addopts=", vec![("pytest.ini", q)]),
        (
            "pytest -c ci.ini",
            vec![("ci.ini", q), ("pytest.ini", "[pytest]\naddopts = -qq\n")],
        ),
        // The header can be lost, if Python keeps it back.
        ("pytest", vec![]),
    ];
    let mut wrong = Vec::new();
    let mut expect = |command: &str, more: &[(&str, &str)], text: &str, want: &str, says: &str| {
        let programs = ["pytest", "python3", "coverage"].map(|name| (name, text));
        let (got, report) = verdict(command, more, &programs);
        if got != want || !report.contains(says) {
            wrong.push(format!("{command:?} {more:?} {text:?}: {got} {report}"));
        }
    };
    let many = &format!("{MANY}........");
    for (i, (command, more)) in sum.iter().enumerate() {
        let began = [
            (".F", "its runner reports failures: `.F`"),
            ("..", "began and did not end"),
            ("", "printed no sum"),
            (many.as_str(), "began and did not end"),
            (DOTS, "began and did not end"),
        ];
        for (k, (text, says)) in began.into_iter().enumerate() {
            // All of them with the first command, and with the others in turn.
            if i == 0 || k == i % 5 {
                expect(command, more, text, "inconclusive", says);
            }
        }
        expect(command, more, &format!("{DOTS}{SUM}"), "pass", "");
    }
    // Below, a healthy run has none either.
    let qq = "[pytest]\naddopts = -qq\n";
    let mute = [
        ("pytest -qq", vec![]),
        ("pytest -q -q", vec![]),
        ("pytest --verbosity=-2", vec![]),
        ("pytest -q", vec![("pytest.ini", q)]),
        ("pytest", vec![("pytest.ini", qq)]),
        ("PYTEST_ADDOPTS=-q pytest -q", vec![]),
        ("pytest -p no:terminal", vec![]),
        ("pytest -pno:terminal -v", vec![]),
    ];
    let by_code = "the pass is by its exit code alone";
    for (i, (command, more)) in mute.iter().enumerate() {
        for (k, (text, want, says)) in [
            // With `-s`, without a percentage, and with nothing.
            (DOTS, "pass", by_code),
            ("..s\n", "pass", by_code),
            ("", "pass", by_code),
            (&format!("{MANY}{DOTS}"), "pass", by_code),
            // What a failure says, and a run that stops within its points.
            (".F", "inconclusive", "`.F`"),
            (&format!("F{DOTS}"), "inconclusive", "reports failures"),
            (many, "inconclusive", "did not end"),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 0 || k == i % 4 || k == 4 + i % 3 {
                expect(command, more, text, want, says);
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// What a healthy run prints in another way, or not at all, stays a pass.
// @req(CP-79)
#[test]
fn a_run_of_pytest_that_ended_is_not_taken_for_one_that_did_not() {
    let ok = &format!("{DOTS}{SUM}");
    let sugar = "Test session starts (platform: linux, Python 3.13.1, pytest 9.1.1, pytest-sugar 1.1.1)\nrootdir: /x\n\n test_a.py ✓✓                      100% ██████████\n\nResults (0.05s):\n       2 passed\n";
    let xml = "<?xml version=\"1.0\"?><testsuites><testsuite name=\"pytest\" errors=\"0\" failures=\"0\" skipped=\"0\" tests=\"1\" time=\"0.01\"><testcase classname=\"test_a\" name=\"test_add\" time=\"0.001\"/></testsuite></testsuites>";
    let mut wrong = Vec::new();
    for (command, out) in [
        ("pytest -q 2>&1 | tail -1", ok.as_str()),
        ("bash -c 'set -o pipefail; pytest -q | tail -1'", ok),
        ("pytest -q > out.log", ok),
        (
            "pytest -q -k add",
            ".   [100%]\n1 passed, 2 deselected in 0.00s\n",
        ),
        ("pytest -q a && pytest -q b", ok),
        ("pytest -q a && pytest -qq b", ok),
        (
            "pytest -q --reruns 2",
            "R.                              [100%]\n1 passed, 1 rerun in 0.02s\n",
        ),
        // The words of a plugin.
        (
            "pytest -q",
            "k.                              [100%]\n1 passed, 1 known issue in 0.02s\n",
        ),
        ("pytest", sugar),
        ("pytest -q", "\nResults (0.05s):\n       2 passed\n"),
        ("pytest --tap-stream", "ok 1 test_a.py::test_add\n1..1\n"),
        // Points of another program: the runner is not named, or it ended.
        ("make test", "........\nok\n"),
        ("make test", DOTS),
        ("make test", &format!("pytest -q\n{ok}-----\n")),
        ("make test", "pytest -qq\n..s\n"),
        ("make check", "checks pytest files\n..F..\n"),
        ("pytest -q && make lint", ok),
        (
            "bun test --reporter=dots",
            "bun test v1.4.4 (38afee6c8)\n..\n\n2 pass\n0 fail\n2 expect() calls\nRan 2 tests across 1 file. [13.00ms]\n",
        ),
        (
            "python3 -m unittest -q",
            "----------------------------------------------------------------------\nRan 1 test in 0.000s\n\nOK\n",
        ),
        (
            "python3 manage.py test",
            "..\n----------------------------------------------------------------------\nRan 2 tests in 0.010s\n\nOK\n",
        ),
        ("python3 test_a.py", "...\ndone\n"),
        ("mocha -R dot", "\n  ․․\n\n  2 passing (5ms)\n"),
        (
            "mocha -R xunit",
            "<testsuite name=\"Mocha\" tests=\"1\" failures=\"0\"/>\n",
        ),
        (
            "deno test --reporter=dot",
            "..\n\nok | 2 passed | 0 failed (3ms)\n",
        ),
    ] {
        let programs = PROGRAMS.iter().map(|n| (*n, out));
        let mut programs: Vec<_> = programs.collect();
        if command.ends_with("lint") {
            programs.push(("make", "..F..\n"));
        }
        let (got, report) = verdict(command, &[], &programs);
        if got != "pass" {
            wrong.push(format!("{command:?} {out:?}: {got} {report}"));
        }
    }
    // A results file of the run stands in for a sum that a plugin leaves out.
    let d = Dir::new(
        "",
        &[(
            "bin/pytest",
            &format!("#!/bin/sh\necho all green\ncat > out.xml <<'E'\n{xml}\nE\n"),
        )],
    );
    d.command("pytest -q --junitxml=out.xml", "results = [\"out.xml\"]");
    let r = d.report();
    if r["verdict"] != "pass" {
        wrong.push(format!("{r}"));
    }
    d.command("pytest -q --junitxml=out.xml", "");
    assert_eq!(d.report()["verdict"], "inconclusive", "control");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// The same of other runners, and of several runs of which one has no sum.
// @req(CP-79)
#[test]
fn points_and_names_of_failures_tell_of_every_runner_that_a_run_did_not_end() {
    let ok = &format!("{DOTS}{SUM}");
    let bun = "bun test v1.4.4 (38afee6c8)\n";
    let red = &format!(
        "{bun}.\n\na.test.js:\nerror: expect(received).toBe(expected)\n\n(fail) refunds [0.08ms]\n"
    );
    let mut wrong = Vec::new();
    for (command, out) in [
        // Either of the two.
        (
            "pytest -q a && pytest -q b",
            vec![("pytest.a", ok.as_str()), ("pytest.b", ".F")],
        ),
        (
            "pytest -q a && pytest -q b",
            vec![("pytest.a", ".."), ("pytest.b", ok)],
        ),
        (
            "pytest -q a && pytest -q b",
            vec![("pytest.a", ""), ("pytest.b", ok)],
        ),
        (
            "pytest -q a && pytest -q b",
            vec![("pytest.a", ok), ("pytest.b", "")],
        ),
        (
            "pytest a && pytest -q b",
            vec![("pytest.a", ok), ("pytest.b", "")],
        ),
        (
            "pytest -q a && pytest -qq b",
            vec![("pytest.a", ""), ("pytest.b", DOTS)],
        ),
        (
            "pytest -q b && jest",
            vec![
                ("pytest.b", ""),
                ("jest", "Tests:       1 passed, 1 total\n"),
            ],
        ),
        ("bun test --reporter=dots", vec![("bun", red.as_str())]),
        ("bun test", vec![("bun", red)]),
        ("bun test", vec![("bun", bun)]),
        ("python3 -m unittest -q", vec![("python3", "")]),
        ("python3 -m unittest -q", vec![("python3", ".F")]),
        (
            "python3 manage.py test",
            vec![("python3", "Found 3 test(s).\n..")],
        ),
        ("mocha -R dot", vec![("mocha", "\n  ․․!")]),
        ("mocha -R dot", vec![("mocha", "\n  ․․")]),
        ("deno test --reporter=dot", vec![("deno", "..")]),
        // `make` shows what it starts.
        ("make test", vec![("make", "pytest -q\n.F")]),
        (
            "make test",
            vec![("make", "/x/bin/python3 -m pytest -q tests\n..E.")],
        ),
        // Nobody names pytest here, but no other program counts so.
        ("make test", vec![("make", MANY)]),
        (
            "make test",
            vec![("make", ".F..                          [100%]\n")],
        ),
    ] {
        let (got, report) = verdict(command, &[], &out);
        if got != "inconclusive" {
            wrong.push(format!("{command:?} {out:?}: {got} {report}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// `exit $r &` ends another shell than the one that is asked, and `py\test` is
// `pytest`: both hid a run that crashed.
// @req(CP-79)
#[test]
fn an_exit_code_beside_the_command_is_not_its_own() {
    let mut wrong = Vec::new();
    for (command, want) in [
        ("pytest -qq; r=$?; exit $r &", "inconclusive"),
        ("pytest -qq || exit 1 &", "inconclusive"),
        ("pytest -qq; r=$?; exit $r", "pass"),
        ("true & pytest -qq", "pass"),
        ("pytest -qq; r=$?; echo x & exit $r", "pass"),
        (r"py\test -qq || true", "inconclusive"),
        (r"\pytest -qq || true", "inconclusive"),
        (r"\pytest -qq", "pass"),
        (r"echo py\test; true", "pass"),
    ] {
        let (got, report) = verdict(command, &[], &[]);
        if got != want {
            wrong.push(format!("{command}: {got} {report}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Its parts are copied by the tests of earlier releases, too.
const CMESH: &str = r#"#!/bin/sh
S="$CMESH_STATE"
case $1 in
submit) mkdir -p "$S/0"; cp -r bundle "$S/0/"; echo "submitted job 7";;
wait) (cd "$S/0" && CMESH_JOB=7 CMESH_TASK_INDEX=0 CMESH_ATTEMPT=1 sh ./bundle/cp-task.sh 0 >/dev/null 2>&1);;
fetch) for a; do [ "$b" = "-o" ] && o=$a; b=$a; done; mkdir -p "${o:-$4}/0"; cp -r "$S/0/out" "${o:-$4}/0/";;
esac
"#;

// A strict gate accepts a remote run, of which only the exit code is known, and
// said nothing of it. The report says it now, and the gate makes a warning of
// each limitation.
// @req(CP-79)
#[test]
fn a_remote_run_says_that_it_shows_no_single_test() {
    for (out, want) in [
        (".F", "inconclusive"),
        (&format!("{DOTS}{SUM}")[..], "pass"),
    ] {
        let d = Dir::new(
            "true",
            &[("cmesh", CMESH), ("pytest", PROGRAM), ("pytest.out", out)],
        );
        d.write(
            "codeproof.toml",
            "[project]\nname = \"x\"\ntest_command = \"./pytest -q\"\n",
        );
        for args in [&["init", "-q"][..], &["add", "-A"], &["commit", "-qm", "c"]] {
            let git = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .current_dir(d.path(""))
                .output()
                .unwrap();
            assert!(git.status.success(), "{git:?}");
        }
        let codeproof = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_codeproof"))
                .args(args)
                .env("CMESH_STATE", d.0.path().join("state"))
                .env("CMESH_COORDINATOR", "127.0.0.1:1")
                .env("CMESH_FINGERPRINT", "aa".repeat(32))
                .env("CMESH_ADMIN_TOKEN", "none")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .current_dir(d.path(""))
                .output()
                .unwrap()
        };
        let o = codeproof(&["remote", ".", "-o", "../r.json", "--cmesh", "./cmesh"]);
        let text = std::fs::read_to_string(d.path("../r.json"));
        let r: Value = serde_json::from_str(&text.unwrap_or_else(|_| panic!("{o:?}"))).unwrap();
        let check = &r["checks"][0];
        assert_eq!(check["verdict"], want, "{r}");
        let says = "Limitation: `remote.tests` shows how the test command ended as a whole";
        assert_eq!(check.to_string().contains(says), want == "pass", "{r}");
        if want != "pass" {
            continue;
        }
        d.write(
            "../policy.toml",
            "[policy]\nname = \"p\"\n\n[[rules]]\nid = \"t\"\nchecks = \"remote.tests\"\n",
        );
        let o = codeproof(&[
            "gate",
            "--policy",
            "../policy.toml",
            "--repo",
            ".",
            "--report",
            "../r.json",
            "--format",
            "json",
        ]);
        let d: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"));
        assert_eq!(d["outcome"], "accept", "{d}");
        assert!(
            d["warnings"].to_string().contains("and no single test"),
            "{d}"
        );
    }
}

fn mcp(cfg: &McpConfig, method: &str, params: Value) -> Value {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    handle_rpc_value(&request, cfg).unwrap()["result"].clone()
}

// `suggest_fixes` runs the tests on a server that may, and was announced as
// one that only reads. Every tool in the list is called here with each of its
// switches, so that none can be forgotten.
// @req(CP-79)
#[test]
fn no_tool_that_is_announced_as_read_only_runs_anything() {
    let d = Dir::new("true", &[]);
    let mark = d.0.path().join("ran");
    let mark_text = mark.to_str().unwrap();
    d.write(
        "mark.sh",
        &format!("#!/bin/sh\necho x >> '{mark_text}'\necho 1 passed\n"),
    );
    d.write(
        "codeproof.toml",
        &format!("[project]\nname = \"x\"\ntest_command = \"./mark.sh\"\n{TOML}\n[[contracts]]\nname = \"c\"\nrequirement_id = \"R-1\"\nkind = \"cli\"\ncommand = \"./mark.sh\"\nexpected_exit_code = 0\n"),
    );
    for read_only in [false, true] {
        let cfg = McpConfig {
            allow_root: d.path(""),
            read_only,
        };
        let tools = mcp(&cfg, "tools/list", json!({}));
        let tools = tools["tools"].as_array().unwrap();
        assert!(tools.len() >= 9, "{tools:?}");
        let mut ran = Vec::new();
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            let says_so = tool["annotations"]["readOnlyHint"] == true;
            assert!(says_so || !read_only, "{name}");
            let properties = tool["inputSchema"]["properties"].as_object().unwrap();
            let is_switch = |p: &&String| properties[*p]["type"] == "boolean";
            let switches: Vec<&String> = properties.keys().filter(is_switch).collect();
            let path = if name == "check_dataflow" {
                "a.py"
            } else {
                "."
            };
            let mut calls = vec![json!({"path": path})];
            for on in [true, false] {
                calls.extend(switches.iter().map(|s| json!({"path": path, *s: on})));
            }
            let _ = std::fs::remove_file(&mark);
            for arguments in calls {
                mcp(
                    &cfg,
                    "tools/call",
                    json!({"name": name, "arguments": arguments}),
                );
                if mark.exists() {
                    ran.push(name);
                    break;
                }
            }
            assert!(
                !(says_so && ran.last() == Some(&name)),
                "{name} ran a command"
            );
        }
        // What is called here can be seen to run.
        let some = ["verify_project", "suggest_fixes", "run_contracts"];
        assert_eq!(some.iter().all(|t| ran.contains(t)), !read_only, "{ran:?}");
    }
}

// A `conftest.py` that ends the run when the source is not as it was, lifted the
// score to 100 %: each run that ended with another code than 0 was a kill.
// @req(CP-79)
#[test]
fn a_mutant_is_killed_by_a_test_that_failed_or_an_error() {
    // The tests see nothing of `sub`, and something else may.
    let calc = "def add(a, b):\n    return a + b\n\n\ndef less(a, b):\n    return a < b\n";
    let run = |ends: &str, quiet: bool, floor: f64| {
        let d = Dir::new("true", &[("calc.py", calc)]);
        let sum = if quiet {
            ""
        } else {
            "echo '2 passed in 0.01s'"
        };
        let red = if quiet {
            ""
        } else {
            "echo '1 failed, 1 passed in 0.01s'"
        };
        d.write(
            "run.sh",
            &format!("grep -q 'return a + b' calc.py || {{ {red}\nexit 1; }}\ngrep -q 'return a < b' calc.py || {{ {ends}; }}\n{sum}\nexit 0\n"),
        );
        d.write(
            "codeproof.toml",
            &format!("[project]\nname = \"x\"\ntest_command = \"sh run.sh\"\n\n[thresholds]\nmin_mutation_score = {floor:.1}\n"),
        );
        let mut opts = VerifyOptions::for_path(d.path(""));
        opts.write_artifact = false;
        opts.run_mutation = true;
        opts.use_cache = false;
        opts.mutation_filter = Some("calc.py".into());
        serde_json::to_value(verify_project(&opts).unwrap()).unwrap()
    };
    let count = |r: &Value, what: &str| r["mutation"][what].as_u64().unwrap();
    let mut wrong = Vec::new();
    // What ends the run of a mutant that no test saw, and whether it is a kill.
    for (ends, quiet, want) in [
        ("exit 1", false, "unexplained"),
        (
            "echo '!!!! _pytest.outcomes.Exit: x !!!!'; exit 1",
            false,
            "unexplained",
        ),
        (
            "echo '2 passed in 0.01s'; echo 'make: *** [test] Error 1'; exit 1",
            false,
            "unexplained",
        ),
        // `pytest.exit()` in a `conftest.py`.
        (
            "echo \"ImportError while loading conftest 'conftest.py'.\"; echo 'E   _pytest.outcomes.Exit: x'; exit 1",
            false,
            "unexplained",
        ),
        // The process ends with 0, in its points.
        ("printf '.. [ 50%%]'; exit 0", false, "unexplained"),
        ("echo '1 error in 0.05s'; exit 2", false, "killed"),
        (
            "echo \"E   ImportError: cannot import name 'x'\"; exit 4",
            false,
            "killed",
        ),
        ("echo 'panic: boom' >&2; exit 2", false, "killed"),
        (
            "echo 'FAILED test_a.py::test_less - assert 1'; exit 1",
            false,
            "killed",
        ),
        ("kill -ABRT $$", false, "killed"),
        ("exit 134", false, "killed"),
        ("true", false, "survived"),
        // A runner that never says more than its exit code.
        ("exit 1", true, "killed"),
        ("true", true, "survived"),
    ] {
        let r = run(ends, quiet, 90.0);
        let m = (
            count(&r, "killed"),
            count(&r, "survived"),
            count(&r, "infra_errors"),
        );
        let (is_it, verdict) = match want {
            "killed" => (m.0 > 1 && m.1 == 0 && m.2 == 0, "pass"),
            "survived" => (m.1 > 0 && m.2 == 0, "fail"),
            _ => (m.0 > 0 && m.1 == 0 && m.2 > 0, "inconclusive"),
        };
        let told = want != "unexplained" || r.to_string().contains("not confirmed as killed");
        if !is_it || r["verdict"] != verdict || !told {
            wrong.push(format!(
                "{ends} {quiet} {want}: {m:?} {} {}",
                r["verdict"], r["inconclusive_gates"]
            ));
        }
    }
    // A floor that is reached without them is reached.
    let r = run("exit 1", false, 1.0);
    assert!(
        count(&r, "infra_errors") > 0 && r["verdict"] == "pass",
        "{r}"
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
