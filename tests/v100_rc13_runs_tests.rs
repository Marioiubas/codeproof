//! 1.0.0-rc.13: what a run is taken to mean (CP-80, the part on runs of the
//! 1.0.0-rc.12 audit). Files of Node's runner that ended themselves passed,
//! healthy runs of `pytest -q a && pytest -qq b` and of `pytest -v` in the
//! broker did not. Each refusal is checked beside a control. The outputs are as
//! Node 22.23 and pytest 9.1 print them; neither is needed here.
#![cfg(unix)]

use codeproof::verifier::{VerifyOptions, verify_project};
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

struct Dir(tempfile::TempDir);

impl Dir {
    /// A project whose `test_command` is `command`, with `bin` before all other
    /// programs.
    fn new(command: &str, more: &str, files: &[(&str, &str)]) -> Self {
        let d = Self(tempfile::tempdir().unwrap());
        let config = format!(
            "[project]\nname = \"x\"\ntest_command = '''PATH=\"$PWD/bin:$PATH\"; {command}'''\n{more}"
        );
        d.write("codeproof.toml", &config);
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

    fn report(&self) -> Value {
        let mut opts = VerifyOptions::for_path(self.path(""));
        opts.write_artifact = false;
        serde_json::to_value(verify_project(&opts).unwrap()).unwrap()
    }
}

/// Prints what the file beside it has.
const PRINTS: &str = "#!/bin/sh\ncat \"$0.out\"\n";
const NO: &str = "inconclusive";
/// A pass with a remark on what is not certain, or on the exit code alone.
const MAYBE: &str = "pass, and it says what is open";
const BY_CODE: &str = "pass, by the exit code alone";

/// What a report says, in one of these words.
fn said(report: &Value) -> &'static str {
    let limits = report["limitations"].to_string();
    match report["verdict"].as_str().unwrap() {
        "pass" if limits.contains("Node's runner does not list each test") => MAYBE,
        "pass" if limits.contains("printed no sum of its tests") => BY_CODE,
        "pass" => "pass",
        "inconclusive" => NO,
        _ => "fail",
    }
}

const SMALL: &str = "import { test } from \"node:test\";\nimport assert from \"node:assert\";\nimport { small } from \"../src/pay.js\";\ntest(\"small stays\", () => { assert.strictEqual(small(1), 1); });\n";
const HEAD: &str = "import { test, describe, it, after } from \"node:test\";\nimport assert from \"node:assert\";\nimport { small } from \"../src/pay.js\";\n";
const PAY: &str = "export function small(a) { return a; }\n";
const MAPPED: &str = "[thresholds]\nmax_skipped_tests = 9\n[[requirements]]\nid = \"R-1\"\ntitle = \"stays\"\ntests = [\"small stays\"]\n";

fn declares(title: &str) -> String {
    format!("test(\"{title}\", () => {{ assert.strictEqual(small(2), 2); }});\n")
}

/// What a reporter of Node 22 prints of these titles. One that begins with two
/// spaces is in a suite.
fn listed(reporter: &str, titles: &[&str]) -> String {
    let mut out = String::new();
    let n = titles.len();
    let indent = |t: &str| t.len() - t.trim_start().len();
    for (i, title) in titles.iter().enumerate() {
        let (by, title, i) = (indent(title), title.trim_start(), i + 1);
        let (name, mark) = title.split_once(" # ").unwrap_or((title, ""));
        let mark = if mark.is_empty() {
            String::new()
        } else {
            format!(" # {mark}")
        };
        out += &match reporter {
            "spec" => {
                let point = if mark == " # SKIP" { "﹣" } else { "✔" };
                format!("{:by$}{point} {name} (0.80{i}ms){mark}\n", "")
            }
            "tap" => {
                let p = " ".repeat(2 * by);
                format!(
                    "{p}# Subtest: {name}\n{p}ok {i} - {name}{mark}\n{p}  ---\n{p}  duration_ms: 0.80{i}\n{p}  type: 'test'\n{p}  ...\n"
                )
            }
            _ => {
                let p = if by > 0 { "\t\t" } else { "\t" };
                format!("{p}<testcase name=\"{name}\" time=\"0.00080{i}\" classname=\"test\"/>\n")
            }
        };
    }
    let sum = [
        ("tests", n),
        ("suites", 0),
        ("pass", n),
        ("fail", 0),
        ("cancelled", 0),
        ("skipped", 0),
        ("todo", 0),
    ];
    let sum = |a: &str, z: &str| sum.map(|(k, n)| format!("{a} {k} {n}{z}\n")).concat();
    match reporter {
        "spec" => out + &sum("ℹ", ""),
        "tap" => format!("TAP version 13\n{out}1..{n}\n{}", sum("#", "")),
        _ => format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuites>\n{out}{}</testsuites>\n",
            sum("\t<!--", " -->")
        ),
    }
}

/// Runs the project of `test/a.test.js`, which has one test, and of `b`.
fn node(command: &str, b: &str, more: &[(&str, &str)], out: &str) -> (&'static str, String) {
    let base = [
        ("src/pay.js", PAY),
        ("test/a.test.js", SMALL),
        ("test/b.test.js", b),
        ("bin/node", PRINTS),
        ("bin/make", PRINTS),
        ("bin/node.out", out),
        ("bin/make.out", out),
    ];
    let d = Dir::new(command, MAPPED, &[&base, more].concat());
    let report = d.report();
    (said(&report), report.to_string())
}

// A file of Node's runner that ended itself with `process.exit(0)` counted as
// one test that passed, or the rest of its tests was not missed at all.
// @req(CP-80)
#[test]
fn a_test_that_nodes_runner_does_not_list_did_not_run() {
    let file = "test/b.test.js";
    let refund = declares("refund back");
    let body = |text: &str| format!("{HEAD}{text}");
    let two = body(&(declares("one") + &refund));
    let named = |import: &str, text: &str| {
        format!(
            "{import}\nimport assert from \"node:assert\";\nimport {{ small }} from \"../src/pay.js\";\n{text}"
        )
    };
    let suite =
        "describe(\"s\", () => { it(\"refund back\", () => { assert.ok(small(1)); }); });\n";
    let whole = vec!["small stays", file];
    let part = vec!["small stays", "one"];
    let bad = [
        // Nothing in it was reported.
        (body(&refund), whole.clone()),
        (
            body(&format!("after(() => process.exit(0));\n{refund}")),
            whole.clone(),
        ),
        (
            body(&format!("const at = import.meta.url;\n{refund}")),
            whole.clone(),
        ),
        (body(suite), whole.clone()),
        (body(&format!("await {refund}")), whole.clone()),
        (
            body("test(\"refund back\", { timeout: 9 }, () => { assert.ok(small(1)); });\n"),
            whole.clone(),
        ),
        (
            named(
                "import { test as check } from \"node:test\";",
                "check('refund back', () => { assert.ok(small(1)); });\n",
            ),
            whole.clone(),
        ),
        (
            named(
                "import nt from \"node:test\";",
                "nt.it(`refund back`, () => { assert.ok(small(1)); });\n",
            ),
            whole.clone(),
        ),
        // It has the title of a test elsewhere.
        (body(&declares("small stays")), whole.clone()),
        // It ended partway.
        (two.clone(), part.clone()),
        (body(&format!("{}{suite}", declares("one"))), part.clone()),
        (
            body(&(declares("one") + &declares("small stays") + &refund)),
            vec!["small stays", "one", "small stays"],
        ),
    ];
    let mut wrong = Vec::new();
    let mut expect = |got: (&str, String), want: &str, says: &str, what: String| {
        if got.0 != want || !got.1.contains(says) {
            wrong.push(format!("{what}\n  {} {}", got.0, got.1));
        }
    };
    for (i, (b, titles)) in bad.iter().enumerate() {
        // Each form with one reporter, and the first and the last with all.
        let all = ["spec", "tap", "junit"];
        let some = if i == 0 || i + 3 == bad.len() {
            &all[..]
        } else {
            &all[i % 3..=i % 3]
        };
        for r in some {
            let got = node(
                &format!("node --test --test-reporter={r}"),
                b,
                &[],
                &listed(r, titles),
            );
            expect(
                got,
                NO,
                "`test/b.test.js` (\\\"",
                format!("{r} {titles:?} {b}"),
            );
        }
    }
    let good = [
        // Each is listed, whatever it is called.
        (two.clone(), vec!["small stays", "one", "refund back"]),
        (body(suite), vec!["small stays", "  refund back", "s"]),
        (
            body(&format!("{}{}", declares("small stays"), declares("one"))),
            vec!["small stays", "small stays", "one"],
        ),
        (
            body("test('it\\'s #1', () => { assert.ok(small(1)); });\n"),
            vec!["small stays", "it's \\#1"],
        ),
        // Nothing in it is a test, or what is there was left out.
        (
            "import assert from \"node:assert\";\nassert.ok(1);\n".into(),
            whole.clone(),
        ),
        (
            body("test(\"later\", { skip: true }, () => { assert.ok(small(1)); });\n"),
            whole.clone(),
        ),
        (
            body("test(\"later\", { skip: true }, () => { assert.ok(small(1)); });\n"),
            vec!["small stays", "later # SKIP"],
        ),
        (
            body(
                "describe.skip(\"s\", () => { test(\"later\", () => { assert.ok(small(1)); }); });\n",
            ),
            whole.clone(),
        ),
        // The run was not given the file.
        (two.clone(), vec!["small stays"]),
        // The titles are made when it runs.
        (
            body("for (const n of [1, 2]) test(`adds ${n}`, () => { assert.ok(small(n)); });\n"),
            vec!["small stays", "adds 1", "adds 2"],
        ),
    ];
    for (i, (b, titles)) in good.iter().enumerate() {
        let r = ["spec", "tap"][i % 2];
        let got = node(
            &format!("node --test --test-reporter={r}"),
            b,
            &[],
            &listed(r, titles),
        );
        expect(got, "pass", "", format!("{r} {titles:?} {b}"));
    }
    // Whether it had to run is not certain: the report says so.
    let open = [
        (
            "node --test",
            body(&format!("if (process.platform === \"win32\") {refund}")),
            whole.clone(),
        ),
        (
            "node --test",
            body(&format!("if (!process.env.DB) process.exit(0);\n{refund}")),
            whole.clone(),
        ),
        (
            "node --test",
            body(&format!("process.env.DB || process.exit(0);\n{refund}")),
            whole.clone(),
        ),
        (
            "node --test",
            body(&format!("export const helper = () => {{ {refund} }};\n")),
            whole.clone(),
        ),
        (
            "node --test",
            body("test(\"later\", { skip: !process.env.DB }, () => { assert.ok(small(1)); });\n"),
            whole.clone(),
        ),
        (
            "node --test test/a.test.js",
            body(&(declares("small stays") + &refund)),
            vec!["small stays"],
        ),
        (
            "node --test --test-name-pattern=small",
            body(&refund),
            whole.clone(),
        ),
        (
            "node --test --test-name-pattern=one",
            two.clone(),
            part.clone(),
        ),
        (
            "NODE_OPTIONS=--test-only node --test",
            two.clone(),
            part.clone(),
        ),
        ("node --test $ARGS", two.clone(), part.clone()),
        (
            "node --test --test-reporter=./own.js",
            two.clone(),
            part.clone(),
        ),
        ("make test", two.clone(), part.clone()),
    ];
    for (command, b, titles) in &open {
        let got = node(command, b, &[], &listed("spec", titles));
        expect(
            got,
            MAYBE,
            "`process.exit(0)`",
            format!("{command} {titles:?} {b}"),
        );
    }
    // Beside another runner, in a script, and in two packages of one layout.
    let mocha = (
        "bin/mocha",
        "#!/bin/sh\necho '  ✔ refund back'\necho; echo '  1 passing (5ms)'\n",
    );
    let script = (
        "package.json",
        "{\"scripts\": {\"test\": \"node --test\"}}\n",
    );
    let npm = (
        "bin/npm",
        "#!/bin/sh\nprintf '\\n> x@1.0.0 test\\n> node --test\\n\\n'\nnode --test\n",
    );
    let gone = listed("spec", &whole);
    for (command, more) in [
        ("node --test && mocha spec", vec![mocha]),
        ("npm test", vec![script, npm]),
        ("make test # node --test", vec![]),
    ] {
        let got = node(command, &body(&refund), &more, &gone);
        expect(got, NO, "test/b.test.js", format!("{command}: ended"));
        let all = listed("spec", &["small stays", "refund back"]);
        let got = node(command, &body(&refund), &more, &all);
        expect(got, "pass", "", format!("{command}: whole"));
    }
    let other = body(&declares("other"));
    for (more, want) in [
        ("web/test/c.test.js", NO),
        ("web/test/c.test.js.txt", "pass"),
    ] {
        let plain = "import assert from \"node:assert\";\nassert.ok(1);\n";
        let got = node(
            "node --test",
            plain,
            &[(more, &other)],
            &listed("spec", &["small stays", "test/c.test.js"]),
        );
        expect(got, want, "", format!("below {more}"));
    }
    // It prints points only, or nothing: then the exit code is all there is.
    let got = node(
        "node --test --test-reporter=dot",
        &body(&refund),
        &[],
        "..\n",
    );
    expect(got, BY_CODE, "", "dot".into());
    let alone = "node --test --experimental-test-isolation=none";
    let got = node(alone, &body(&refund), &[], "");
    expect(got, BY_CODE, "", "nothing at all".into());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A results file of Node lists the file that ended itself as well.
// @req(CP-80)
#[test]
fn a_results_file_of_node_is_compared_with_the_source_too() {
    let b = format!("{HEAD}{}", declares("refund back"));
    let whole = listed("junit", &["small stays", "refund back"]);
    // A test with subtests.
    let (from, to) = ("<testcase name=\"refund", "<testsuite name=\"refund");
    let suite = whole.replace(from, to);
    assert_ne!(suite, whole);
    let junit = "node --test --test-reporter=junit";
    let to_file = format!("{junit} --test-reporter-destination=r.xml");
    let by_shell = format!("{junit} > r.xml");
    for (list, want) in [
        (&listed("junit", &["small stays", "test/b.test.js"]), NO),
        (&whole, "pass"),
        (&suite, "pass"),
    ] {
        let writes = "#!/bin/sh\ncat \"$0.out\" > r.xml\n";
        for (command, node) in [(&to_file, writes), (&by_shell, PRINTS)] {
            let more = format!("results = [\"r.xml\"]\n{MAPPED}");
            let files = [
                ("src/pay.js", PAY),
                ("test/a.test.js", SMALL),
                ("test/b.test.js", &b),
                ("bin/node", node),
                ("bin/node.out", list),
            ];
            let report = Dir::new(command, &more, &files).report();
            assert_eq!(said(&report), want, "{command} {list} {report}");
        }
        let (got, report) = node(junit, &b, &[], list);
        assert_eq!(got, want, "{list} {report}");
    }
}

// Each title is looked for once, whatever the number of files.
// @req(CP-80)
#[test]
fn comparing_the_list_with_the_source_grows_with_the_files() {
    let scan = |n: usize| {
        let names: Vec<String> = (0..n).map(|i| format!("test/f{i}.test.js")).collect();
        let texts: Vec<String> = (0..n)
            .map(|i| {
                format!(
                    "{HEAD}{}{}",
                    declares(&format!("first {i}")),
                    declares(&format!("last {i}"))
                )
            })
            .collect();
        let files: Vec<(&str, &str)> = names
            .iter()
            .zip(&texts)
            .map(|(n, t)| (n.as_str(), t.as_str()))
            .collect();
        let firsts: Vec<String> = (0..n).map(|i| format!("first {i}")).collect();
        let mut titles: Vec<&str> = firsts.iter().map(String::as_str).collect();
        titles.push("small stays");
        let start = Instant::now();
        let got = node(
            "node --test",
            &format!("{HEAD}{}", declares("b")),
            &files,
            &listed("spec", &titles),
        );
        assert_eq!(got.0, NO, "{}", got.1);
        start.elapsed()
    };
    let within = |small: Duration, large: Duration| large < small * 8 + Duration::from_secs(1);
    let (mut small, mut large) = (Duration::MAX, Duration::MAX);
    for _ in 0..4 {
        small = small.min(scan(50));
        large = large.min(scan(200));
        if within(small, large) {
            break;
        }
    }
    assert!(
        within(small, large),
        "50 files took {small:?}, 200 took {large:?}"
    );
}

const DOTS: &str =
    "..                                                                       [100%]\n";
const SUM: &str = "2 passed in 0.01s\n";

const ADD: &str = "def add(a, b):\n    return a + b\n";
const TEST_ADD: &str = "from a import add\n\ndef test_add():\n    assert add(1, 2) == 3\n";

/// Prints what the directory that it is given, or is in, has for it.
const PYTEST: &str = "#!/bin/sh\nfor a; do :; done\n[ -d \"$a\" ] || a=.\ncat \"$a/out\"\n";

// The points of a run that prints no sum were taken for those of a run that did
// not end, if another run beside it has one; and if that run did not end, the
// report did not say that nothing showed it.
// @req(CP-80)
#[test]
fn each_run_of_pytest_is_asked_for_what_it_prints() {
    let whole = &format!("{DOTS}{SUM}");
    let quiet = "[pytest]\naddopts = -qq\n";
    let q = "[pytest]\naddopts = -q\n";
    let red = &DOTS.replace("..", "F.");
    let short = &DOTS.replace("[100%]", "[ 50%]");
    let twice = &format!("{DOTS}{DOTS}");
    let mut wrong = Vec::new();
    for (command, ini, a, b, want) in [
        ("pytest -q a && pytest -qq b", "", whole, DOTS, BY_CODE),
        ("pytest -qq b && pytest -q a", "", whole, DOTS, BY_CODE),
        ("pytest a && pytest b", quiet, whole, DOTS, BY_CODE),
        ("pytest -q a && pytest -q b", q, whole, DOTS, BY_CODE),
        (
            "(cd a && pytest -q) && (cd b && pytest)",
            quiet,
            whole,
            DOTS,
            BY_CODE,
        ),
        (
            "(cd a && pytest -q) && (cd b && pytest -q)",
            q,
            whole,
            DOTS,
            BY_CODE,
        ),
        ("pytest -v a && pytest -qq b", "", whole, DOTS, BY_CODE),
        (
            "pytest -qq a && pytest -qq b",
            "",
            &DOTS.to_string(),
            DOTS,
            BY_CODE,
        ),
        ("pytest -q a && pytest -q b", "", whole, whole, "pass"),
        // It ended after a test, and only the remark tells.
        ("pytest -q a && pytest -qq b", "", whole, ".", BY_CODE),
        ("pytest -v a && pytest -qq b", "", whole, "", BY_CODE),
        // A failure among the points, or points that stop.
        ("pytest -q a && pytest -qq b", "", whole, red, NO),
        ("pytest -q a && pytest -qq b", "", whole, "F", NO),
        ("pytest -q a && pytest -qq b", "", whole, short, NO),
        ("pytest -qq b", "", whole, red, NO),
        // One of them had to print a sum.
        ("pytest -q a && pytest -q b", "", whole, DOTS, NO),
        ("pytest -q a && pytest -q b", "", whole, ".", NO),
        (
            "pytest -q a && pytest -qq b",
            "",
            &DOTS.to_string(),
            DOTS,
            NO,
        ),
        (
            "pytest -qq b && pytest -q a",
            "",
            &DOTS.to_string(),
            DOTS,
            NO,
        ),
        ("pytest -q a && pytest -qq b", "", whole, twice, NO),
    ] {
        let d = Dir::new(
            command,
            "",
            &[
                ("a.py", ADD),
                ("a/test_a.py", TEST_ADD),
                ("a/out", a),
                ("b/out", b),
                ("b/pytest.ini", ini),
                ("bin/pytest", PYTEST),
            ],
        );
        let report = d.report();
        let limits = report["limitations"].to_string();
        // The remark names the run that it is about.
        let is_named = want != BY_CODE || limits.contains("`pytest");
        if said(&report) != want || !is_named {
            wrong.push(format!("{command} {ini:?} {a:?} {b:?}: {report}"));
        }
    }
    // Of other runners, too: each run that prints none is named.
    let dot = (
        "node --test --test-reporter=dot && pytest -q a",
        "`node --test --test-reporter=dot` printed no sum",
    );
    let mvn = ("mvn -q test && pytest -q a", "`mvn -q test` printed no sum");
    for (command, says) in [dot, mvn] {
        let d = Dir::new(
            command,
            "",
            &[
                ("a.py", ADD),
                ("a/test_a.py", TEST_ADD),
                ("a/out", whole),
                ("bin/pytest", PYTEST),
                ("bin/node", "#!/bin/sh\necho ..\n"),
                ("bin/mvn", "#!/bin/sh\n"),
            ],
        );
        let report = d.report();
        if said(&report) != BY_CODE || !report["limitations"].to_string().contains(says) {
            wrong.push(format!("{command}: {report}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A broker that runs the command where it is told to, without a sandbox.
const BROKER: &str = r#"#!/bin/sh
if [ "$1" = capabilities ]; then
  zeros=0000000000000000000000000000000000000000000000000000000000000000
  echo '{"contract_versions":["broker.exec/v1"],"isolation":["broker"],"layers":[{"name":"x","ok":true}],"policy_digest":"sha256:'$zeros'"}'
  exit
fi
PATH="$PWD/bin:$PATH"; pytest >&1
echo '{"version":"broker.exec/v1","state":"succeeded","exit_code":0}' > "$5"
"#;

// In the broker the tests run in a copy of the project, and the `rootdir` that
// pytest prints was taken for that of another project.
// @req(CP-80)
#[test]
fn a_run_in_the_broker_is_in_the_project() {
    let run = |rootdir: &str, results: &str| {
        let pytest = format!(
            "#!/bin/sh\nd=$(cd \"{rootdir}\" && pwd -P)\necho '============================= test session starts =============================='\necho \"rootdir: $d\"\necho 'collected 1 item'\necho\necho \"tests/test_a.py::test_add PASSED [100%]\"\necho\necho '============================== 1 passed in 0.01s ==============================='\n{results}"
        );
        let more = "results = [\"r.xml\"]\n[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\ntests = [\"test_add\"]\n";
        let d = Dir::new(
            "pytest -v",
            more,
            &[
                ("a.py", ADD),
                ("tests/test_a.py", TEST_ADD),
                ("bin/pytest", &pytest),
                ("bin/broker", BROKER),
            ],
        );
        // The same test in a directory that is not in the project.
        std::fs::create_dir_all(d.path("../other/tests")).unwrap();
        let test = std::fs::read(d.path("tests/test_a.py")).unwrap();
        std::fs::write(d.path("../other/tests/test_a.py"), test).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["verify", ".", "--format", "json", "--exec-mode", "brokered"])
            .current_dir(d.path(""))
            .env("CODEPROOF_BROKER", d.path("bin/broker"))
            .env("CODEPROOF_CACHE_DIR", d.path("../cache"))
            .env("OTHER", d.path("../other"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let report: Value = serde_json::from_str(&text)
            .unwrap_or_else(|_| panic!("{text} {}", String::from_utf8_lossy(&out.stderr)));
        let r = &report["requirements"][0];
        let root = d.path("").canonicalize().unwrap();
        (
            r["evidence_level"].as_str().unwrap_or_default().to_string(),
            report.to_string(),
            root,
        )
    };
    let (level, report, root) = run(".", "");
    assert_eq!(level, "tested", "{report}");
    // The report names the project, and not the copy, which is gone.
    assert!(
        report.contains(&format!("rootdir: {}\\n", root.display())),
        "{report}"
    );
    // One that is elsewhere is none of this project.
    let (level, report, _) = run("$OTHER", "");
    assert_ne!(level, "tested", "{report}");
    // Also in a results file.
    let file = "echo '<testsuites><testsuite name=\"p\" tests=\"1\" failures=\"0\" errors=\"0\" skipped=\"0\"><testcase name=\"test_add\" file=\"'$PWD'/tests/test_a.py\" time=\"0.1\"/></testsuite></testsuites>' > r.xml\n";
    let (level, report, _) = run(".", file);
    assert_eq!(level, "tested", "{report}");
}

// `if code > 1` lets a failure pass, which `m.Run` tells with 1.
// @req(CP-80)
#[test]
fn a_test_main_that_only_stops_at_more_than_a_failure_is_reported() {
    for (body, drops) in [
        (
            "code := m.Run(); if code > 1 { os.Exit(code) }; os.Exit(0)",
            true,
        ),
        (
            "code := m.Run(); if code >= 2 { os.Exit(code) }; os.Exit(0)",
            true,
        ),
        (
            "code := m.Run(); if code == 2 { panic(code) }; os.Exit(0)",
            true,
        ),
        (
            "code := m.Run(); if code > 0 { os.Exit(code) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code >= 1 { os.Exit(1) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code == 1 { os.Exit(1) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code > 1 { stop() } else { os.Exit(code) }; os.Exit(0)",
            false,
        ),
        (
            "code := m.Run(); if code > 1 { stop() }; os.Exit(code)",
            false,
        ),
        ("code := m.Run(); if code > 1 { stop() }", false),
        (
            "n := count(); if n > 1 { os.Exit(m.Run()) }; os.Exit(0)",
            false,
        ),
        ("if !hasDB() { return }; os.Exit(m.Run())", false),
    ] {
        let source = format!(
            "package x\n\nimport (\n\t\"os\"\n\t\"testing\"\n)\n\nfunc TestMain(m *testing.M) {{ {body} }}\n\nfunc TestAdd(t *testing.T) {{\n\tif add(1, 2) != 3 {{\n\t\tt.Fatal(\"add\")\n\t}}\n}}\n"
        );
        let found = codeproof::analyzer::analyze_source(
            "x_test.go",
            codeproof::language::Language::Go,
            &source,
        )
        .unwrap();
        let is_found = format!("{:?}", found.findings).contains("exits 0 whatever `m.Run` returns");
        assert_eq!(is_found, drops, "{body}: {:?}", found.findings);
    }
}

// `min_line_coverage = 0.9` asks for 0.9 %, and nothing said so.
// @req(CP-80)
#[test]
fn a_share_in_the_place_of_a_percentage_is_pointed_out() {
    for (value, says) in [
        ("0.9", Some("(write 90 for 90 %)")),
        ("0.005", Some("(write 0.5 for 0.5 %)")),
        ("0", None),
        ("1", None),
        ("90", None),
    ] {
        for (key, table) in [
            ("min_line_coverage", "[requirements.evidence]"),
            ("min_branch_coverage", "[requirements.evidence]"),
            ("min_mutation_score", "[requirements.evidence]"),
            ("min_mutation_score", "[thresholds]"),
        ] {
            let more = format!(
                "[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\n{table}\n{key} = {value}\n"
            );
            let d = Dir::new("true", &more, &[]);
            let doctor = codeproof::doctor::run_doctor(&d.path(""));
            let config = doctor
                .checks
                .iter()
                .find(|c| c.name == "codeproof.toml")
                .unwrap();
            assert!(config.ok, "{config:?}");
            let limits = d.report()["limitations"].to_string();
            for text in [&config.detail, &limits] {
                let is_told = text.contains(&format!("{key} = {value} is a percentage"));
                assert_eq!(is_told, says.is_some(), "{key} = {value}: {text}");
                assert!(says.is_none_or(|s| text.contains(s)), "{text}");
            }
        }
    }
}
