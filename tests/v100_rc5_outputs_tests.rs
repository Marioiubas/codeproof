//! 1.0.0-rc.5: which test a runner's result is about, results files,
//! comparisons, redaction, printed names and signed files (CP-73, the
//! outputs part of the 1.0.0-rc.4 audit). Every refusal is checked beside a
//! control. Runner output is recorded: no runner is needed.

use codeproof::accept::{fleet, translog};
use codeproof::compare::{compare_reports, render_diff_markdown, render_diff_terminal};
use codeproof::exec::redact_secrets;
use codeproof::model::VerificationReport;
use codeproof::runner::detect_zero_tests;
use codeproof::term::{neutralize, sanitize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    /// A new repository with these files, staged.
    fn repo(files: &[(&str, &str)]) -> Self {
        let d = Self::new();
        d.git(&["init", "-q", "-b", "main"]);
        for (name, text) in files {
            d.write(name, text);
        }
        d.git(&["add", "-A"]);
        d
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) -> &Self {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap()
    }

    fn git(&self, args: &[&str]) {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "c"]);
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(["--color", "never"])
            .args(args)
            .current_dir(self.0.path());
        c
    }

    /// Exit code, standard output and standard error.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = self.command(args).output().unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8(o.stdout).unwrap(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}{err}");
        out
    }

    /// An Ed25519 key pair `<name>.pem`, `<name>.pub`.
    fn key(&self, name: &str) {
        self.ok(&["keygen", "--out-dir", "k"]);
        let from = |f: &str| self.path("k").join(f);
        let to = |ext: &str| self.path(&format!("{name}.{ext}"));
        std::fs::rename(from("codeproof-ed25519.pem"), to("pem")).unwrap();
        std::fs::rename(from("codeproof-ed25519.pub.pem"), to("pub")).unwrap();
    }

    /// `verify`'s report.
    fn verify(&self, args: &[&str]) -> Value {
        let mut all = vec!["verify", ".", "--format", "json"];
        all.extend(args);
        let (_, out, err) = self.run(&all);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}{err}"))
    }
}

/// Where a recorded result is read from.
enum From<'a> {
    Console(&'a str),
    File(&'a str, &'a str),
}
use From::{Console, File};

/// The configuration that maps one requirement to each of `tests`, and runs
/// `command`.
fn config(command: &str, results: &str, tests: &[&str]) -> String {
    let mut out = format!(
        "[project]\nname = \"p\"\ntest_command = {}\nresults = {}\n",
        json!(command),
        if results.is_empty() {
            json!([])
        } else {
            json!([results])
        }
    );
    for (i, t) in tests.iter().enumerate() {
        out += &format!(
            "[[requirements]]\nid = \"T-{i}\"\ntitle = \"t\"\ncriticality = \"high\"\nfiles = []\ntests = [{}]\n",
            json!(t)
        );
    }
    out
}

/// A word for each requirement of a report: `ran` when its test was seen
/// passing, `no` when it was not.
fn words(report: &Value) -> String {
    let reqs = report["requirements"].as_array().unwrap();
    let word = |r: &Value| match (r["status"].as_str(), r["evidence_level"].as_str()) {
        (Some("verified"), Some("tested")) => "ran",
        (Some("not_tested" | "inconclusive"), Some("none")) => "no",
        _ => panic!("unexpected: {r}"),
    };
    reqs.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// What `verify` makes of recorded results: a word for each of `tests`, and
/// the report.
fn judge(files: &[(&str, &str)], from: &From, tests: &[&str]) -> (String, Value) {
    let (text, command, results) = match from {
        // Git prints and writes the recorded text: no other tool is needed.
        Console(text) => (*text, "git show :recorded".to_string(), ""),
        File(name, text) => (*text, format!("git show :recorded > {name}"), *name),
    };
    let toml = config(&command, results, tests);
    let mut all = files.to_vec();
    all.push(("recorded", text));
    all.push(("codeproof.toml", &toml));
    let report = Dir::repo(&all).verify(&[]);
    (words(&report), report)
}

type Case<'a> = (
    &'a str,
    &'a [(&'a str, &'a str)],
    From<'a>,
    &'a [&'a str],
    &'a str,
);

/// Each case: its name, the source, the recorded results, the tests asked
/// about, and the expected word for each.
fn check(cases: &[Case]) {
    // Each is a process or two that mostly waits.
    std::thread::scope(|s| {
        for part in cases.chunks(cases.len().div_ceil(4)) {
            s.spawn(move || {
                for (name, files, from, tests, expected) in part {
                    let (got, report) = judge(files, from, tests);
                    assert_eq!(
                        got, *expected,
                        "{name}: {tests:?}\n{:#}\n{:#}",
                        report["requirements"], report["test_run"]
                    );
                }
            });
        }
    });
}

const CHARGE_PY: &str = "def test_ok():\n    assert abs(-2) == 2\n";
const TWO_CLASSES_PY: &str = "class TestCharge:\n    # @req(T-0)\n    def test_ok(self):\n        assert abs(-2) == 2\n\nclass TestRefund:\n    # @req(T-1)\n    def test_ok(self):\n        assert abs(-1) == 1\n";
const LIB_RS: &str = "pub fn two() -> i32 {\n    2\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn works() {\n        assert_eq!(super::two(), 2);\n    }\n}\n";
const CHARGE_RS: &str = "#[test]\nfn works() {\n    assert_eq!(pay::two(), 2);\n}\n";
const CHARGE_GO: &str = "package charge\n\nimport \"testing\"\n\nfunc TestOK(t *testing.T) {\n\tif Charge(2) != 4 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
const GO_MOD: &str = "module ex.com/p\n\ngo 1.21\n";
const WORKS_JS: &str = "test('works', () => { expect(two()).toBe(2); });\n";

fn suite(cases: &str) -> String {
    format!("<testsuites><testsuite name=\"s\">{cases}</testsuite></testsuites>")
}

fn case(class: &str, name: &str) -> String {
    format!("<testcase classname=\"{class}\" name=\"{name}\"/>")
}

fn skipped(class: &str, name: &str) -> String {
    format!("<testcase classname=\"{class}\" name=\"{name}\"><skipped/></testcase>")
}

// O1, on the console: a test that was deselected, skipped or not compiled
// took the pass of another one with its name.
// @req(CP-73)
#[test]
fn a_test_that_did_not_run_is_not_credited_with_its_namesake_on_the_console() {
    let py = [
        ("tests/test_charge.py", CHARGE_PY),
        ("tests/test_refund.py", CHARGE_PY),
    ];
    let py_ids = [
        "tests/test_charge.py::test_ok",
        "tests/test_refund.py::test_ok",
    ];
    let nested = [
        ("tests/test_m.py", CHARGE_PY),
        ("api/tests/test_m.py", CHARGE_PY),
        (
            "tests/test_n.py",
            "def test_n():\n    assert abs(-3) == 3\n",
        ),
        ("api/test_n.py", "def test_n():\n    assert abs(-3) == 3\n"),
    ];
    let nested_ids = ["tests/test_m.py::test_ok", "api/tests/test_m.py::test_ok"];
    let classes = [("test_pay.py", TWO_CLASSES_PY)];
    let by_tag = ["@none-0", "@none-1"];
    let rust = [("src/lib.rs", LIB_RS), ("src/charge.rs", LIB_RS)];
    let rust_ids = ["src/lib.rs::works", "src/charge.rs::works"];
    let integration = [("src/lib.rs", LIB_RS), ("tests/charge.rs", CHARGE_RS)];
    let integration_ids = ["src/lib.rs::works", "tests/charge.rs::works"];
    let go = [
        ("go.mod", GO_MOD),
        ("charge/charge_test.go", CHARGE_GO),
        ("refund/refund_test.go", CHARGE_GO),
    ];
    let go_ids = [
        "charge/charge_test.go::TestOK",
        "refund/refund_test.go::TestOK",
    ];
    let js = [("charge.test.js", WORKS_JS), ("refund.test.js", WORKS_JS)];
    let js_ids = ["charge.test.js::works", "refund.test.js::works"];
    let lib = "     Running unittests src/lib.rs (target/debug/deps/pay-0b12c3)\n\nrunning 1 test\ntest tests::works ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n\n";
    let both_modules = lib
        .replace("running 1 test", "running 2 tests")
        .replace("test tests", "test charge::tests::works ... ok\ntest tests");
    let of_charge = "     Running tests/charge.rs (target/debug/deps/charge-77aa)\n\nrunning 1 test\ntest works ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n\n";
    let both_binaries = format!("{lib}{of_charge}");
    check(&[
        (
            "pytest: deselected",
            &py,
            Console("tests/test_refund.py::test_ok PASSED [100%]\n"),
            &py_ids,
            "no ran",
        ),
        (
            "pytest: skipped at run time",
            &py,
            Console(
                "tests/test_charge.py::test_ok SKIPPED (no db)   [ 50%]\ntests/test_refund.py::test_ok PASSED [100%]\n",
            ),
            &py_ids,
            "no ran",
        ),
        (
            "pytest: both ran",
            &py,
            Console(
                "tests/test_charge.py::test_ok PASSED [ 50%]\ntests/test_refund.py::test_ok PASSED [100%]\n",
            ),
            &py_ids,
            "ran ran",
        ),
        (
            "pytest: each result twice, with -rA",
            &py,
            Console(
                "tests/test_refund.py::test_ok PASSED [100%]\nPASSED tests/test_refund.py::test_ok\n",
            ),
            &py_ids,
            "no ran",
        ),
        (
            "pytest: a file whose path ends in the other's",
            &nested,
            Console("api/tests/test_m.py::test_ok PASSED\ntests/test_n.py::test_n PASSED\n"),
            &nested_ids,
            "no ran",
        ),
        (
            "pytest: two classes of a file",
            &classes,
            Console("test_pay.py::TestRefund::test_ok PASSED [100%]\n"),
            &by_tag,
            "no ran",
        ),
        (
            "pytest: both classes",
            &classes,
            Console(
                "test_pay.py::TestCharge::test_ok PASSED\ntest_pay.py::TestRefund::test_ok PASSED\n",
            ),
            &by_tag,
            "ran ran",
        ),
        (
            "cargo: a file without its `mod` line",
            &rust,
            Console(lib),
            &rust_ids,
            "ran no",
        ),
        (
            "cargo: both modules",
            &rust,
            Console(&both_modules),
            &rust_ids,
            // No `mod` leads to the second file, so another one can have it.
            "ran no",
        ),
        // Only the `Running` line says which file this is.
        (
            "cargo: an integration test alone",
            &integration,
            Console(of_charge),
            &integration_ids,
            "no ran",
        ),
        (
            "cargo: both binaries",
            &integration,
            Console(&both_binaries),
            &integration_ids,
            "ran ran",
        ),
        (
            "go: skipped in one package",
            &go,
            Console(
                "=== RUN   TestOK\n    charge_test.go:6: no db\n--- SKIP: TestOK (0.00s)\nPASS\nok  \tex.com/p/charge\t0.003s\n=== RUN   TestOK\n--- PASS: TestOK (0.00s)\nPASS\nok  \tex.com/p/refund\t0.003s\n",
            ),
            &go_ids,
            "no ran",
        ),
        (
            "go: only one package run",
            &go,
            Console(
                "=== RUN   TestOK\n--- PASS: TestOK (0.00s)\nPASS\nok  \tex.com/p/refund\t0.003s\tcoverage: 50.0% of statements\n",
            ),
            &go_ids,
            "no ran",
        ),
        (
            "go: both packages",
            &go,
            Console(
                "--- PASS: TestOK (0.00s)\nPASS\nok  \tex.com/p/charge\t(cached)\n--- PASS: TestOK (0.00s)\nPASS\nok  \tex.com/p/refund\t0.003s\n",
            ),
            &go_ids,
            "ran ran",
        ),
        // TAP names no file: one pass cannot be both tests'.
        (
            "tap: one skipped, no saying which",
            &js,
            Console("TAP version 13\nok 1 - works # SKIP\nok 2 - works\n1..2\n"),
            &js_ids,
            "no no",
        ),
        (
            // One of them may as well have run twice (see CP-74).
            "tap: a pass for each",
            &js,
            Console("TAP version 13\nok 1 - works\nok 2 - works\n1..2\n"),
            &js_ids,
            "no no",
        ),
        (
            "vitest tap-flat: the file comes first",
            &js,
            Console("TAP version 13\n1..1\nok 1 - refund.test.js > works # time=1.20ms\n"),
            &js_ids,
            "no ran",
        ),
    ]);
}

// O1, in results files.
// @req(CP-73)
#[test]
fn a_test_that_did_not_run_is_not_credited_with_its_namesake_in_a_results_file() {
    let py = [
        ("tests/test_charge.py", CHARGE_PY),
        ("tests/test_refund.py", CHARGE_PY),
        ("api/tests/test_charge.py", CHARGE_PY),
    ];
    let py_ids = [
        "tests/test_charge.py::test_ok",
        "tests/test_refund.py::test_ok",
    ];
    let suffix_ids = [
        "tests/test_charge.py::test_ok",
        "api/tests/test_charge.py::test_ok",
    ];
    let class = |package: &str, name: &str| {
        format!(
            "package {package};\n\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.*;\n\nclass {name} {{\n    @Test\n    void works() {{ assertEquals(4, Pay.charge(2)); }}\n}}\n"
        )
    };
    let (a, b, c) = (
        class("com.shop", "ChargeTest"),
        class("com.shop", "RefundTest"),
        class("com.desk", "ChargeTest"),
    );
    let java = [
        ("src/test/java/com/shop/ChargeTest.java", a.as_str()),
        ("src/test/java/com/shop/RefundTest.java", b.as_str()),
        ("src/test/java/com/desk/ChargeTest.java", c.as_str()),
    ];
    let java_ids = [java[0].0, java[1].0, java[2].0].map(|f| format!("{f}::works"));
    let java_ids = [
        java_ids[0].as_str(),
        java_ids[1].as_str(),
        java_ids[2].as_str(),
    ];
    let cs = [(
        "tests/PayTests.cs",
        "using Xunit;\nnamespace Shop.Tests;\npublic class ChargeTests {\n    // @req(T-0)\n    [Fact]\n    public void Works() { Assert.Equal(4, Pay.Charge(2)); }\n}\npublic class RefundTests {\n    // @req(T-1)\n    [Fact]\n    public void Works() { Assert.Equal(4, Pay.Charge(2)); }\n}\n",
    )];
    let trx = |tests: &[(&str, &str)]| {
        let of = |(class, outcome): &(&str, &str)| {
            format!("<UnitTestResult testName=\"Shop.Tests.{class}.Works\" outcome=\"{outcome}\"/>")
        };
        let list: String = tests.iter().map(of).collect();
        format!("<TestRun><Results>{list}</Results></TestRun>")
    };
    let go = [
        ("go.mod", GO_MOD),
        ("charge/charge_test.go", CHARGE_GO),
        ("refund/refund_test.go", CHARGE_GO),
    ];
    let go_ids = [
        "charge/charge_test.go::TestOK",
        "refund/refund_test.go::TestOK",
    ];
    let js = [
        (
            "charge.test.js",
            "describe('charge', () => { it('works', () => { expect(two()).toBe(2); }); });\n",
        ),
        (
            "refund.test.js",
            "describe('refund', () => { it('works', () => { expect(two()).toBe(2); }); });\n",
        ),
    ];
    let js_ids = ["charge.test.js::works", "refund.test.js::works"];
    let rb = |what: &str| {
        format!(
            "RSpec.describe '{what}' do\n  it 'works' do\n    expect(two).to eq(2)\n  end\nend\n"
        )
    };
    let (rb1, rb2) = (rb("Charge"), rb("Refund"));
    let ruby = [
        ("spec/charge_spec.rb", rb1.as_str()),
        ("spec/refund_spec.rb", rb2.as_str()),
    ];
    let rspec = json!({"examples": [
        {"description": "works", "full_description": "Charge works", "status": "pending",
            "file_path": "./spec/charge_spec.rb", "line_number": 2},
        {"description": "works", "full_description": "Refund works", "status": "passed",
            "file_path": "./spec/refund_spec.rb", "line_number": 2}],
        "summary": {"example_count": 2, "failure_count": 0}})
    .to_string();
    let rust = [("src/lib.rs", LIB_RS), ("tests/charge.rs", CHARGE_RS)];
    let rust_ids = ["src/lib.rs::works", "tests/charge.rs::works"];
    let of = |cases: &[String]| suite(&cases.concat());
    let refund = of(&[case("tests.test_refund", "test_ok")]);
    let with_skip = of(&[
        skipped("tests.test_charge", "test_ok"),
        case("tests.test_refund", "test_ok"),
    ]);
    let with_file = suite(
        "<testcase classname=\"api.tests.test_charge\" name=\"test_ok\" file=\"api/tests/test_charge.py\" line=\"0\"/>",
    );
    let java_one = of(&[
        skipped("com.shop.ChargeTest", "works()"),
        case("com.shop.RefundTest", "works()"),
    ]);
    let java_package = of(&[case("com.desk.ChargeTest", "works")]);
    let go_one = of(&[case("ex.com/p/refund", "TestOK")]);
    let jest_one = of(&[
        skipped("charge works", "charge works"),
        case("refund works", "refund works"),
    ]);
    let vitest_one = of(&[case("refund.test.js", "refund &gt; works")]);
    let nextest_one = of(&[case("pay::charge", "works")]);
    let nextest_lib = of(&[case("pay", "tests::works")]);
    check(&[
        (
            "pytest: deselected",
            &py,
            File("r.xml", &refund),
            &py_ids,
            "no ran",
        ),
        (
            "pytest: a pass does not win over a skip",
            &py,
            File("r.xml", &with_skip),
            &py_ids,
            "no ran",
        ),
        (
            "pytest xunit1: a path that ends in the other's",
            &py,
            File("r.xml", &with_file),
            &suffix_ids,
            "no ran",
        ),
        (
            "surefire, gradle: another class",
            &java,
            File("r.xml", &java_one),
            &java_ids,
            "no ran no",
        ),
        (
            "surefire: another package",
            &java,
            File("r.xml", &java_package),
            &java_ids,
            "no no ran",
        ),
        (
            "trx: another class of the file",
            &cs,
            File(
                "r.trx",
                &trx(&[("ChargeTests", "NotExecuted"), ("RefundTests", "Passed")]),
            ),
            &["@none-0", "@none-1"],
            "no ran",
        ),
        (
            "trx: both classes",
            &cs,
            File(
                "r.trx",
                &trx(&[("ChargeTests", "Passed"), ("RefundTests", "Passed")]),
            ),
            &["@none-0", "@none-1"],
            "ran ran",
        ),
        (
            "gotestsum: another package",
            &go,
            File("r.xml", &go_one),
            &go_ids,
            "no ran",
        ),
        (
            "jest-junit: another describe",
            &js,
            File("r.xml", &jest_one),
            &js_ids,
            "no ran",
        ),
        (
            "vitest junit: another file",
            &js,
            File("r.xml", &vitest_one),
            &js_ids,
            "no ran",
        ),
        (
            "rspec: the same description",
            &ruby,
            File("r.json", &rspec),
            &["spec/charge_spec.rb::works", "spec/refund_spec.rb::works"],
            "no ran",
        ),
        (
            "nextest: an integration test alone",
            &rust,
            File("r.xml", &nextest_one),
            &rust_ids,
            "no ran",
        ),
        (
            "nextest: the library alone",
            &rust,
            File("r.xml", &nextest_lib),
            &rust_ids,
            "ran no",
        ),
    ]);
}

// O1: what must still be recognised.
// @req(CP-73)
#[test]
fn a_test_is_found_from_a_subdirectory_by_its_parameters_and_in_an_heir() {
    let parametrised = "import pytest\n\n@pytest.mark.parametrize('a', [1, 2])\ndef test_ok(a):\n    assert abs(-a) == a\n";
    let sub = [
        ("api/tests/test_m.py", parametrised),
        ("web/tests/test_m.py", parametrised),
    ];
    let sub_ids = [
        "api/tests/test_m.py::test_ok",
        "web/tests/test_m.py::test_ok",
    ];
    let xml = suite(
        &[
            case("tests.test_m", "test_ok[1]"),
            case("tests.test_m", "test_ok[2]"),
        ]
        .concat(),
    );
    let java = "package com.shop;\n\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.*;\n\nabstract class Contract {\n    @Test\n    void works() { assertEquals(4, Pay.charge(2)); }\n}\n";
    let heir = suite(&case("com.shop.ChargeTest", "works()"));
    let go = [
        ("svc/go.mod", GO_MOD),
        ("svc/charge/charge_test.go", CHARGE_GO),
    ];
    check(&[
        (
            "pytest: below the root, no rootdir line",
            &sub[..1],
            Console("tests/test_m.py::test_ok[1] PASSED\ntests/test_m.py::test_ok[2] PASSED\n"),
            &sub_ids[..1],
            "ran",
        ),
        (
            "pytest: one of two directories, no saying which",
            &sub,
            Console("tests/test_m.py::test_ok[1] PASSED\n"),
            &sub_ids,
            "no no",
        ),
        (
            "pytest junit: from a subdirectory",
            &sub[..1],
            File("r.xml", &xml),
            &sub_ids[..1],
            "ran",
        ),
        (
            "junit: a method that a class inherits",
            &[
                ("src/test/java/com/shop/Contract.java", java),
                (
                    "src/test/java/com/shop/ChargeTest.java",
                    "package com.shop;\n\nclass ChargeTest extends Contract {}\n",
                ),
            ],
            File("r.xml", &heir),
            &["src/test/java/com/shop/Contract.java::works"],
            "ran",
        ),
        (
            "go: a module below the root",
            &go,
            Console("--- PASS: TestOK (0.00s)\nPASS\nok  \tex.com/p/charge\t0.003s\n"),
            &["svc/charge/charge_test.go::TestOK"],
            "ran",
        ),
    ]);
    // The container's path of the file, or that of another machine.
    let absolute = suite(
        "<testcase classname=\"tests.test_m\" name=\"test_ok[1]\" file=\"/ci/work/api/tests/test_m.py\"/>",
    );
    let (got, report) = judge(&sub, &File("r.xml", &absolute), &sub_ids);
    assert_eq!(got, "ran no", "{report:#}");
}

// O1, to the end: a strict gate accepted a signed report of it.
// @req(CP-73)
#[test]
fn a_strict_gate_does_not_accept_a_requirement_whose_test_did_not_run() {
    let ids = "tests/test_refund.py::test_ok PASSED [100%]\n";
    let toml = config("git show :recorded", "", &["tests/test_charge.py::test_ok"]);
    let policy = "[policy]\nname = \"release\"\nschema_version = \"2\"\nstrict = true\n[[rules]]\nid = \"req\"\nchecks = \"requirement.*\"\n[protect]\npaths = [\"golden/**\"]\n";
    let digest = {
        use sha2::Digest;
        let bytes: Vec<u8> = sha2::Sha256::digest(policy).to_vec();
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        format!("sha256:{hex}")
    };
    for (name, recorded, verified, gated) in [
        ("another test ran", ids.to_string(), 3, 3),
        ("control", ids.replace("refund", "charge"), 0, 0),
    ] {
        let d = Dir::repo(&[
            (".gitignore", ".codeproof/\nk/\n*.pem\n*.pub\n"),
            ("p.toml", policy),
            ("tests/test_charge.py", CHARGE_PY),
            ("tests/test_refund.py", CHARGE_PY),
            ("codeproof.toml", &toml),
            ("recorded", &recorded),
        ]);
        d.commit();
        d.key("ci");
        d.git(&["commit", "-qm", "c", "--allow-empty"]);
        let (code, out, err) = d.run(&["verify", ".", "--sign-key", "ci.pem"]);
        assert_eq!(code, verified, "{name}: {out}{err}");
        let (code, out, err) = d.run(&[
            "gate",
            "--strict",
            "--policy",
            "p.toml",
            "--policy-digest",
            &digest,
            "--diff",
            "HEAD~1",
            "--evidence-key",
            "ci.pub",
            "--report",
            ".codeproof/report.json",
        ]);
        assert_eq!(code, gated, "{name}: {out}{err}");
    }
}

// O12: `charge (sandbox)` was read as `charge`.
// @req(CP-73)
#[test]
fn a_title_with_parentheses_is_another_test() {
    let js = [(
        "pay.test.js",
        "test('charge', () => { expect(two()).toBe(2); });\ntest('charge (sandbox)', () => { expect(two()).toBe(2); });\n",
    )];
    let js_ids = ["charge", "charge (sandbox)"];
    let kt = [(
        "src/test/kotlin/PayTest.kt",
        "package shop\n\nimport kotlin.test.*\n\nclass PayTest {\n    @Test\n    fun charge() { assertEquals(2, two()) }\n\n    @Test\n    fun `charge (sandbox)`() { assertEquals(2, two()) }\n}\n",
    )];
    let java = [(
        "PayTest.java",
        "import org.junit.jupiter.api.*;\nimport org.junit.jupiter.params.ParameterizedTest;\nimport org.junit.jupiter.params.provider.ValueSource;\nimport static org.junit.jupiter.api.Assertions.*;\n\nclass PayTest {\n    @Test\n    void charge() { assertEquals(4, Pay.charge(2)); }\n\n    @ParameterizedTest\n    @ValueSource(ints = {1, 2})\n    void param(int a) { assertEquals(a + a, Pay.charge(a)); }\n}\n",
    )];
    let cs = [(
        "PayTests.cs",
        "using Xunit;\npublic class PayTests {\n    [Fact(DisplayName = \"charge (live)\")]\n    public void Charge() { Assert.Equal(4, Pay.Charge(2)); }\n    [Theory]\n    [InlineData(1)]\n    public void Adds(int x) { Assert.Equal(x + x, Pay.Charge(x)); }\n}\n",
    )];
    let xml = |ran: &[&str], not: &[&str]| {
        let mut all: String = not.iter().map(|n| skipped("PayTest", n)).collect();
        all.extend(ran.iter().map(|n| case("PayTest", n)));
        suite(&all)
    };
    // A TRX file without definitions: its names are for display.
    let trx = |name: &str| {
        format!(
            "<TestRun><Results><UnitTestResult testName=\"{name}\" outcome=\"Passed\"/></Results></TestRun>"
        )
    };
    check(&[
        (
            "jest-junit: skipped, the longer title ran",
            &js,
            File("r.xml", &xml(&["charge (sandbox)"], &["charge"])),
            &js_ids,
            "no ran",
        ),
        (
            "jest-junit: deselected",
            &js,
            File("r.xml", &xml(&["charge (sandbox)"], &[])),
            &js_ids,
            "no ran",
        ),
        (
            "jest-junit: only the shorter ran",
            &js,
            File("r.xml", &xml(&["charge"], &["charge (sandbox)"])),
            &js_ids,
            "ran no",
        ),
        (
            "junit 4: a Kotlin name",
            &kt,
            File("r.xml", &xml(&["charge (sandbox)"], &["charge"])),
            &js_ids,
            "no ran",
        ),
        (
            "junit 5: a method, and a case with its types",
            &java,
            File(
                "r.xml",
                &xml(&["charge()", "param(int)[1]", "param(int)[2]"], &[]),
            ),
            &["charge", "param"],
            "ran ran",
        ),
        (
            "xunit: a case with its arguments",
            &cs,
            File("r.trx", &trx("PayTests.Adds(x: 1.5)")),
            &["Charge", "Adds"],
            "no ran",
        ),
        (
            "trx: a title with parentheses and a dot",
            &cs,
            File("r.trx", &trx("v1.Charge (sandbox)")),
            &["Charge", "Adds"],
            "no no",
        ),
        (
            "trx: the declared title",
            &cs,
            File("r.trx", &trx("charge (live)")),
            &["Charge", "Adds"],
            "ran no",
        ),
    ]);
}

// O3: tests that ran and passed, by the names runners print for them.
// @req(CP-73)
#[test]
fn the_names_a_console_prints_are_recognised() {
    let rs = [(
        "src/lib.rs",
        "pub fn half(a: i32) -> i32 {\n    assert!(a % 2 == 0, \"odd\");\n    a / 2\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    #[should_panic(expected = \"odd\")]\n    fn rejects_odd() {\n        half(3);\n    }\n\n    #[test]\n    fn halves() {\n        assert_eq!(half(4), 2);\n    }\n}\n",
    )];
    let py = [(
        "test_pay.py",
        "import pytest\n\n@pytest.mark.parametrize('a', ['hello world', 'x - y'])\ndef test_space(a):\n    assert a.upper() == a.swapcase()\n\n@pytest.mark.parametrize('a', ['hello'])\ndef test_plain(a):\n    assert a.upper() == a.swapcase()\n",
    )];
    let js = [(
        "pay.test.js",
        "describe('charge', () => {\n  it('fixes #12', () => { expect(two()).toBe(2); });\n  it('path a\\\\b', () => { expect(two()).toBe(2); });\n  it('handles (sandbox) mode', () => { expect(two()).toBe(2); });\n});\ntest('top level', () => { expect(two()).toBe(2); });\n",
    )];
    let js_ids = ["@none-0", "@none-1", "@none-2", "@none-3"];
    let tagged = js[0]
        .1
        .replace("  it('fixes", "  // @req(T-0)\n  it('fixes")
        .replace("  it('path", "  // @req(T-1)\n  it('path")
        .replace("  it('handles", "  // @req(T-2)\n  it('handles")
        .replace("test('top", "// @req(T-3)\ntest('top");
    let js = [(js[0].0, tagged.as_str())];
    let tap = "TAP version 13\n# Subtest: charge\n    # Subtest: fixes \\#12\n    ok 1 - fixes \\#12\n      ---\n      duration_ms: 0.4\n      type: 'test'\n      ...\n    ok 2 - path a\\\\b\n    ok 3 - handles (sandbox) mode\n    1..3\nok 1 - charge\n  ---\n  duration_ms: 1.1\n  type: 'suite'\n  ...\nok 2 - top level\n1..2\n";
    let flat = "TAP version 13\n1..4\nok 1 - pay.test.js > charge > fixes \\#12 # time=1.20ms\nok 2 - pay.test.js > charge > path a\\\\b # time=0.30ms\nok 3 - pay.test.js > charge > handles (sandbox) mode # time=0.30ms\nnot ok 4 - pay.test.js > top level # SKIP\n";
    check(&[
        (
            "cargo: should_panic",
            &rs,
            Console(
                "running 2 tests\ntest tests::halves ... ok\ntest tests::rejects_odd - should panic ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n",
            ),
            &["rejects_odd", "halves"],
            "ran ran",
        ),
        (
            "cargo: should_panic, ignored",
            &rs,
            Console(
                "running 2 tests\ntest tests::halves ... ok\ntest tests::rejects_odd - should panic ... ignored\n\ntest result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out\n",
            ),
            &["rejects_odd", "halves"],
            "no ran",
        ),
        (
            "pytest: a space in the id",
            &py,
            Console(
                "test_pay.py::test_space[hello world] PASSED [ 33%]\ntest_pay.py::test_space[x - y] PASSED [ 66%]\ntest_pay.py::test_plain[hello] PASSED [100%]\n",
            ),
            &["test_space", "test_plain"],
            "ran ran",
        ),
        (
            "pytest: a space in the id, skipped",
            &py,
            Console(
                "test_pay.py::test_space[hello world] SKIPPED (no db (yet)) [ 50%]\n[gw0] [100%] PASSED test_pay.py::test_plain[hello] \n",
            ),
            &["test_space", "test_plain"],
            "no ran",
        ),
        (
            "node tap: # and \\",
            &js,
            Console(tap),
            &js_ids,
            "ran ran ran ran",
        ),
        (
            "vitest tap-flat",
            &js,
            Console(flat),
            &js_ids,
            "ran ran ran no",
        ),
    ]);
}

// O3, in results files.
// @req(CP-73)
#[test]
fn the_names_a_results_file_gives_are_recognised() {
    let js = [(
        "pay.test.js",
        "describe('charge', () => {\n  describe('live', () => {\n    test('doubles', () => { expect(two()).toBe(2); });\n    test('handles (sandbox) mode', () => { expect(two()).toBe(2); });\n    test.each([1, 2])('adds %i', (a) => { expect(two()).toBe(2); });\n  });\n});\ntest('top (level)', () => { expect(two()).toBe(2); });\n",
    )];
    let js_ids = [
        "doubles",
        "handles (sandbox) mode",
        "adds %i",
        "top (level)",
    ];
    let titles = |sep: &str| {
        let t = |s: &str| format!("charge{sep}live{sep}{s}");
        [
            t("doubles"),
            t("handles (sandbox) mode"),
            t("adds 1"),
            t("adds 2"),
            "top (level)".to_string(),
        ]
    };
    let jest = suite(&titles(" ").map(|t| case(&t, &format!(" {t}"))).concat());
    let vitest = suite(&titles(" &gt; ").map(|t| case("pay.test.js", &t)).concat());
    let playwright = suite(&titles(" › ").map(|t| case("pay.test.js", &t)).concat());
    let mocha = suite(
        "<testcase name=\"charge live doubles\" classname=\"doubles\"/><testcase name=\"adds 1\" classname=\"charge live\"/>",
    );
    let ctrf = {
        let tests: Vec<Value> = titles(" ")
            .iter()
            .map(|t| json!({"name": t, "status": "passed", "duration": 1, "filePath": "/ci/work/pay.test.js"}))
            .collect();
        json!({"results": {"tool": {"name": "jest"}, "summary": {"tests": 5, "failed": 0}, "tests": tests}})
            .to_string()
    };
    let java = [(
        "src/test/java/PayTest.java",
        "import org.junit.jupiter.api.*;\nimport org.junit.jupiter.params.ParameterizedTest;\nimport org.junit.jupiter.params.provider.ValueSource;\nimport static org.junit.jupiter.api.Assertions.*;\n\nclass PayTest {\n    @Test\n    @DisplayName(\"charging (twice) doubles the amount\")\n    void doubles() { assertEquals(4, Pay.charge(2)); }\n\n    @ParameterizedTest\n    @ValueSource(ints = {5, 10})\n    void param(int a) { assertEquals(a + a, Pay.charge(a)); }\n}\n",
    )];
    let java_ids = ["doubles", "param"];
    let gradle = suite(
        &["charging (twice) doubles the amount", "[1] 5", "[2] 10"]
            .map(|n| case("PayTest", n))
            .concat(),
    );
    // The cases of two tests: the first case of each must be there.
    let two = java[0].1.replace(
        "    @ParameterizedTest\n",
        "    @ParameterizedTest\n    @ValueSource(ints = {3})\n    void other(int a) { assertEquals(a + a, Pay.charge(a)); }\n\n    @ParameterizedTest\n",
    );
    let two = [(java[0].0, two.as_str())];
    let another_class = suite(&case("OtherTest", "[1] 5"));
    let cs = [(
        "tests/PayTests.cs",
        "using Xunit;\npublic class PayTests {\n    [Fact(DisplayName = \"charging doubles the amount\")]\n    public void Doubles() { Assert.Equal(4, Pay.Charge(2)); }\n    [Fact]\n    public void Plain() { Assert.Equal(2, Pay.Charge(1)); }\n}\n",
    )];
    let trx = "<?xml version=\"1.0\"?><TestRun><Results><UnitTestResult testId=\"a1\" testName=\"charging doubles the amount\" outcome=\"Passed\"/><UnitTestResult testId=\"b2\" testName=\"PayTests.Plain\" outcome=\"NotExecuted\"/></Results><TestDefinitions><UnitTest name=\"charging doubles the amount\" id=\"a1\"><TestMethod className=\"PayTests\" name=\"Doubles\"/></UnitTest><UnitTest name=\"PayTests.Plain\" id=\"b2\"><TestMethod className=\"PayTests\" name=\"Plain\"/></UnitTest></TestDefinitions><ResultSummary outcome=\"Completed\"><Counters total=\"2\" failed=\"0\"/></ResultSummary></TestRun>";
    // A title that only ends as the test's does is another test's.
    let ends_alike = suite(&case("x", "never doubles"));
    check(&[
        (
            "jest-junit",
            &js,
            File("r.xml", &jest),
            &js_ids,
            "ran ran ran ran",
        ),
        (
            "vitest junit",
            &js,
            File("r.xml", &vitest),
            &js_ids,
            "ran ran ran ran",
        ),
        (
            "playwright",
            &js,
            File("r.xml", &playwright),
            &js_ids,
            "ran ran ran ran",
        ),
        (
            "mocha",
            &js,
            File("r.xml", &mocha),
            &js_ids,
            "ran no ran no",
        ),
        (
            "jest ctrf",
            &js,
            File("r.json", &ctrf),
            &js_ids,
            "ran ran ran ran",
        ),
        (
            "another title",
            &js,
            File("r.xml", &ends_alike),
            &js_ids,
            "no no no no",
        ),
        (
            "gradle",
            &java,
            File("r.xml", &gradle),
            &java_ids,
            "ran ran",
        ),
        (
            "gradle: one of two parametrised tests",
            &two,
            File("r.xml", &gradle),
            &["doubles", "param", "other"],
            "ran no no",
        ),
        (
            "gradle: a case of another class",
            &java,
            File("r.xml", &another_class),
            &java_ids,
            "no no",
        ),
        (
            "trx",
            &cs,
            File("r.trx", trx),
            &["Doubles", "Plain"],
            "ran no",
        ),
    ]);
}

// O6: a word that does not say the test passed does not pass it.
// @req(CP-73)
#[test]
fn a_junit_status_passes_only_with_a_word_for_it() {
    let table = [
        ("", "ran"),
        ("status=\"run\"", "ran"),
        ("status=\"run\" result=\"completed\"", "ran"),
        ("status=\"passed\"", "ran"),
        ("status=\"Success\"", "ran"),
        ("status=\"OK\"", "ran"),
        ("result=\"PASS\"", "ran"),
        ("status=\"run\" result=\"skipped\"", "no"),
        ("status=\"run\" result=\"suppressed\"", "no"),
        ("status=\"notrun\" result=\"suppressed\"", "no"),
        ("status=\"not_run\"", "no"),
        ("status=\"NOT RUN\"", "no"),
        ("status=\"Inconclusive\"", "no"),
        ("status=\"blocked\"", "no"),
        ("status=\"todo\"", "no"),
        ("status=\"cancelled\"", "no"),
        ("status=\"undefined\"", "no"),
        ("result=\"NotExecuted\"", "no"),
        ("status=\"xfail\"", "no"),
        ("status=\"0\"", "no"),
    ];
    let failed = [
        "status=\"run\" result=\"failed\"",
        "status=\"timeout\"",
        "status=\"aborted\"",
        "status=\"crashed\"",
        "result=\"Failure\"",
    ];
    let attrs: Vec<&str> = table.iter().map(|t| t.0).chain(failed).collect();
    let name = |i: usize| format!("case {i} works");
    let source: String = (0..attrs.len())
        .map(|i| format!("test('{}', () => {{ expect(two()).toBe(2); }});\n", name(i)))
        .collect();
    let results: String = attrs
        .iter()
        .enumerate()
        .map(|(i, a)| format!("<testcase name=\"{}\" {a}/>", name(i)))
        .collect();
    let names: Vec<String> = (0..attrs.len()).map(name).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let toml = config("git show :recorded > r.xml", "r.xml", &names);
    let d = Dir::repo(&[
        ("pay.test.js", &source),
        ("recorded", &suite(&results)),
        ("codeproof.toml", &toml),
    ]);
    let report = d.verify(&[]);
    for (i, attr) in attrs.iter().enumerate() {
        let r = &report["requirements"][i];
        let expected = match table.get(i) {
            Some((_, "ran")) => "verified",
            Some(_) => "not_tested",
            None => "failed",
        };
        assert_eq!(r["status"], expected, "{attr}: {r}");
    }
}

// O5: a results file written just before the run, such as one that a
// checkout put there, was taken for this run's.
// @req(CP-73)
#[test]
fn a_results_file_that_the_run_did_not_write_is_not_its_own() {
    let xml = suite(&case("t", "works"));
    let copy = "git show :recorded > r.xml";
    for (name, planted, command, expected) in [
        ("left alone", true, "git --version", "no"),
        (
            "another file written",
            true,
            "git show :recorded > s.txt",
            "no",
        ),
        ("written again, the same", true, copy, "ran"),
        ("written", false, copy, "ran"),
    ] {
        let toml = config(command, "r.xml", &["works"]);
        let d = Dir::repo(&[
            ("a.test.js", WORKS_JS),
            ("recorded", &xml),
            ("codeproof.toml", &toml),
        ]);
        if planted {
            d.write("r.xml", &xml);
            // In the second in which the run starts, or the next one.
            let soon = SystemTime::now() + Duration::from_millis(900);
            let f = std::fs::File::options()
                .write(true)
                .open(d.path("r.xml"))
                .unwrap();
            f.set_modified(soon).unwrap();
        }
        let report = d.verify(&[]);
        let run = &report["test_run"];
        if expected == "ran" {
            assert_eq!(words(&report), "ran", "{name}: {run:#}");
        } else {
            let why = run["refused_results"].to_string();
            assert!(why.contains("stale"), "{name}: {run:#}");
            assert!(run["observed_tests"].is_null(), "{name}: {run:#}");
        }
    }
}

/// A broker that does `run` in the workspace it was given.
#[cfg(unix)]
fn broker(d: &Dir, run: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let capabilities = json!({"contract_versions": ["broker.exec/v1"], "isolation": ["broker"],
        "layers": [{"name": "x", "required": true, "ok": true}],
        "policy_digest": format!("sha256:{}", "0".repeat(64))});
    let result = json!({"version": "broker.exec/v1", "state": "succeeded", "exit_code": 0,
        "failure": null});
    // broker exec --request REQUEST --result RESULT
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = capabilities ]; then\n  echo '{capabilities}'\n  exit 0\nfi\n{run}\necho '{result}' > \"$5\"\n"
    );
    d.write("broker", script);
    let at = d.path("broker");
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    at
}

// O8: with a broker, the results files are in the copy it works on.
// @req(CP-73)
#[cfg(unix)]
#[test]
fn a_brokered_run_has_its_results_files_read() {
    let xml = suite(&case("t", "works"));
    let toml = config("true", "r.xml", &["works"]);
    let outside = Dir::new();
    outside.write("r.xml", &xml);
    let link = format!("ln -s '{}' r.xml", outside.path("r.xml").display());
    // (what the broker does, whether the tree has a results file, the word)
    for (name, run, planted, expected) in [
        ("written", "cat recorded > r.xml", false, true),
        (
            "written over an old one",
            "cat recorded > r.xml",
            true,
            true,
        ),
        ("an old one left alone", ":", true, false),
        ("a link out of the copy", link.as_str(), false, false),
        ("none", ":", false, false),
    ] {
        let tools = Dir::new();
        let d = Dir::repo(&[
            ("a.test.js", WORKS_JS),
            ("recorded", &xml),
            ("codeproof.toml", &toml),
        ]);
        if planted {
            d.write("r.xml", &xml);
        }
        let o = d
            .command(&["verify", ".", "--format", "json", "--exec-mode", "brokered"])
            .env("CODEPROOF_BROKER", broker(&tools, run))
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"));
        let run = &report["test_run"];
        assert_eq!(
            !run["observed_tests"].is_null(),
            expected,
            "{name}: {run:#}"
        );
        if expected {
            assert_eq!(words(&report), "ran", "{name}: {run:#}");
        }
        // The copy is the broker's: nothing of it comes into the tree.
        assert_eq!(d.path("r.xml").exists(), planted, "{name}");
    }
    // The copy's files are as old as the tree's, so a build tool does not
    // take them all for changed.
    let d = Dir::new();
    d.write("src/a.txt", "1\n");
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let f = std::fs::File::options()
        .write(true)
        .open(d.path("src/a.txt"))
        .unwrap();
    f.set_modified(old).unwrap();
    let copy = Dir::new();
    codeproof::broker_exec::stage_workspace(d.0.path(), copy.0.path()).unwrap();
    let got = std::fs::metadata(copy.path("src/a.txt")).unwrap();
    assert_eq!(got.modified().unwrap(), old);
}

// V2, and a run in which no test ran.
// @req(CP-73)
#[test]
fn go_packages_without_tests_do_not_hide_those_that_have_some() {
    let none = "?   \tex.com/p/cmd\t[no test files]\n";
    let empty = "testing: warning: no tests to run\nPASS\nok  \tex.com/p/charge\t0.002s [no tests to run]\n";
    let verbose =
        "=== RUN   TestOK\n--- PASS: TestOK (0.00s)\nPASS\nok  \tex.com/p/charge\t0.002s\n";
    let cached = "ok  \tex.com/p/charge\t(cached)\n";
    let covered = "\tex.com/p/cmd\t\tcoverage: 0.0% of statements\nok  \tex.com/p/charge\t0.002s\tcoverage: 80.0% of statements\n";
    for (name, stdout, zero) in [
        ("no package has tests", none.repeat(2), true),
        ("none selected", format!("{none}{empty}"), true),
        (
            "none selected, in another order",
            format!("{empty}{none}"),
            true,
        ),
        ("verbose", format!("{none}{verbose}"), false),
        ("quiet", format!("{none}{cached}"), false),
        ("with coverage", format!("{none}{covered}"), false),
        ("every package has tests", verbose.to_string(), false),
        ("one selected", format!("{none}{empty}{verbose}"), false),
    ] {
        assert_eq!(detect_zero_tests(&stdout, ""), zero, "{name}: {stdout}");
    }
    let files = [
        ("go.mod", GO_MOD),
        ("cmd/main.go", "package main\n\nfunc main() {}\n"),
        ("charge/charge_test.go", CHARGE_GO),
    ];
    let ids = ["charge/charge_test.go::TestOK"];
    let (ran, no) = (format!("{none}{verbose}"), format!("{none}{empty}"));
    check(&[
        (
            "a package without tests",
            &files,
            Console(&ran),
            &ids,
            "ran",
        ),
        ("no test ran", &files, Console(&no), &ids, "no"),
    ]);
}

fn report_with(findings: Value, suppressed: u64) -> VerificationReport {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/compat/0.39.0/verification-report.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    v["findings"] = findings;
    v["suppressed_findings"] = json!(suppressed);
    serde_json::from_value(v).unwrap()
}

// O4: a finding is the same one on another line, and one that a comment
// hides is not resolved without a word.
// @req(CP-73)
#[test]
fn a_comparison_follows_a_finding_that_moves_and_tells_of_suppressions() {
    let at = |line: u32, symbol: &str, snippet: &str| {
        json!({"kind": "placeholder_impl", "severity": "critical", "file": "a.py", "line": line,
            "column": 1, "symbol": symbol, "message": "m", "snippet": snippet})
    };
    let todo = |line| at(line, "todo", "def todo():");
    let base = report_with(json!([todo(7), at(9, "later", "def later():")]), 0);
    // (findings now, suppressed now, new, resolved, regression)
    for (name, now, suppressed, new, resolved) in [
        (
            "unchanged",
            json!([todo(7), at(9, "later", "def later():")]),
            0,
            0,
            0,
        ),
        (
            "moved",
            json!([todo(9), at(11, "later", "  def later():")]),
            0,
            0,
            0,
        ),
        (
            "moved into each other's place",
            json!([at(7, "later", "def later():"), todo(9)]),
            0,
            0,
            0,
        ),
        (
            "one more like it",
            json!([todo(7), todo(8), at(9, "later", "def later():")]),
            0,
            1,
            0,
        ),
        (
            "another in its place",
            json!([
                at(7, "fresh", "def fresh():"),
                at(9, "later", "def later():")
            ]),
            0,
            1,
            1,
        ),
        ("one fixed", json!([todo(7)]), 0, 0, 1),
        ("one hidden", json!([todo(7)]), 1, 0, 1),
    ] {
        let d = compare_reports(&base, &report_with(now, suppressed));
        assert_eq!(
            (d.new_findings.len(), d.resolved_findings.len()),
            (new, resolved),
            "{name}: {d:?}"
        );
        assert_eq!(d.has_regressions, new > 0, "{name}: {d:?}");
        for text in [render_diff_terminal(&d), render_diff_markdown(&d)] {
            assert_eq!(
                text.contains("suppressed"),
                suppressed > 0,
                "{name}: {text}"
            );
        }
    }
    // Fewer suppressions, or as many, are nothing to tell.
    let hidden = report_with(json!([]), 2);
    let d = compare_reports(&hidden, &report_with(json!([]), 2));
    assert!(!render_diff_terminal(&d).contains("suppressed"), "{d:?}");
}

/// Text in base64, as a `Basic` credential is written.
fn base64(text: &str) -> String {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in text.as_bytes().chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            let six = SET[(n >> (18 - 6 * i) & 63) as usize];
            out.push(if i <= c.len() { char::from(six) } else { '=' });
        }
    }
    out
}

// O9: only `Bearer ` and `bearer ` were known.
// @req(CP-73)
#[test]
fn credentials_in_headers_are_redacted_whatever_their_scheme_and_case() {
    let token = ["q7Zk29Lm", "Pd83HsTv", "6QwErTy1"].concat();
    let pair = base64(&["admin", "made-up/Pass+word1"].join(":"));
    let kept = "[REDACTED_SECRET]";
    for (line, secret) in [
        ("Authorization: Bearer {}", &token),
        ("authorization: bearer {}", &token),
        ("AUTHORIZATION: BEARER {}", &token),
        ("Authorization: BeArEr {}", &token),
        ("Authorization: Bearer  {}", &token),
        ("Authorization: Basic {}", &pair),
        ("> authorization: basic {}", &pair),
        ("Authorization:Basic {}", &pair),
        ("Proxy-Authorization: Basic {}", &pair),
        ("{'Authorization': 'Basic {}'}", &pair),
        ("{\"authorization\": \"Basic {}\"}", &pair),
        ("('Authorization', 'Basic {}')", &pair),
        ("sent Basic {} to the server", &pair),
        ("Authorization: Token {}", &token),
        ("Authorization: ApiKey {}", &token),
        ("Authorization: {}", &token),
        ("X-Api-Key: {}", &token),
        ("x-api-key={}", &token),
        ("Private-Token: {}", &token),
    ] {
        let text = line.replace("{}", secret);
        assert_eq!(redact_secrets(&text), line.replace("{}", kept), "{line}");
    }
    // Sentences and other values stay as they are.
    for text in [
        "the server asked for Basic authentication-required credentials",
        "Authorization: Basic authentication-required",
        "Bearer authentication-required-here",
        "BASIC AUTHENTICATION and basic arithmetic/operations",
        "Basic Information1 about the run",
        "WWW-Authenticate: Basic realm=\"Restricted-Area1\"",
        "authorization failed: see InvalidSignatureException",
        "Authorization: Bearer <token>",
        "x-api-key: missing",
        "test_basic_auth PASSED",
    ] {
        assert_eq!(redact_secrets(text), text);
    }
}

// O10: characters that nobody sees made two names look like one.
// @req(CP-73)
#[test]
fn characters_that_take_no_space_are_shown() {
    for c in [
        '\u{ad}',
        '\u{61c}',
        '\u{180e}',
        '\u{200b}',
        '\u{200c}',
        '\u{200d}',
        '\u{200e}',
        '\u{200f}',
        '\u{2028}',
        '\u{2029}',
        '\u{202e}',
        '\u{2060}',
        '\u{2066}',
        '\u{3164}',
        '\u{feff}',
        '\u{fff9}',
        '\u{e0001}',
        '\u{e0041}',
    ] {
        let name = format!("pay{c}ment");
        let shown = format!("pay\\u{{{:x}}}ment", c as u32);
        assert_eq!(sanitize(&name), shown);
        assert_eq!(neutralize(&name), shown);
    }
    // Two of them in a row, and one between letters and digits of ASCII.
    assert_eq!(sanitize("a\u{200d}\u{200d}b"), "a\\u{200d}\\u{200d}b");
    // What a script or an emoji needs stays: Persian, Hindi, a family, and a
    // heart with its variation selector.
    for text in [
        "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
        "\u{915}\u{94d}\u{200d}\u{937}",
        "\u{1f469}\u{200d}\u{1f467}",
        "\u{2764}\u{fe0f}",
        "caf\u{e9} \u{65e5}\u{672c}\u{8a9e} na\u{308}ive",
    ] {
        assert_eq!(sanitize(text), text);
        assert_eq!(neutralize(text), text);
    }
    // In every format a report is printed in.
    let d = Dir::new();
    d.write(
        "a\u{200b}\u{2028}b.py",
        "def todo():\n    raise NotImplementedError\n",
    )
    .write("codeproof.toml", "[project]\nname = \"p\"\n");
    for format in ["terminal", "json", "markdown", "sarif", "github", "gitlab"] {
        let (_, out, err) = d.run(&["scan", ".", "--format", format]);
        assert!(!out.contains(['\u{200b}', '\u{2028}']), "{format}: {out:?}");
        assert!(!err.contains(['\u{200b}', '\u{2028}']), "{format}: {err:?}");
        // JSON and an address have their own ways to write it.
        let shown = match format {
            "json" | "gitlab" => "\\u200b",
            "sarif" => "%E2%80%8B",
            _ => "u{200b}",
        };
        assert!(out.contains(shown), "{format}: {out}");
    }
}

/// Changes the JSON of a signed file, its signature kept.
type Edit = fn(&str) -> String;

fn first(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}: {text}");
    text.replacen(from, to, 1)
}

/// The struct at `path`, written as an array of its fields.
fn as_array(text: &str, path: &str, fields: &[&str], change: fn(&mut Value)) -> String {
    let mut v: Value = serde_json::from_str(text).unwrap();
    let at = v.pointer_mut(path).unwrap();
    change(at);
    let list = fields.iter().map(|f| at[f].clone()).collect();
    *at = Value::Array(list);
    v.to_string()
}

const MANIFEST: [&str; 8] = [
    "source_tree_hash",
    "config_digest",
    "dependency_digest",
    "git_commit",
    "git_dirty",
    "input_tree_digest",
    "authenticity",
    "environment",
];

// O11 and V1: what a signature does not cover was accepted under it: a field
// given twice, and one inside a struct that is written as an array.
// @req(CP-73)
#[test]
fn a_signed_file_that_says_more_than_was_signed_is_not_intact() {
    let policy = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"requirement.*\"\n";
    let d = Dir::repo(&[
        (
            ".gitignore",
            ".codeproof/\nk/\n*.pem\n*.pub\n*.json\n*.jsonl\n",
        ),
        ("p.toml", policy),
        ("tests/test_a.py", CHARGE_PY),
        ("recorded", "tests/test_a.py::test_ok PASSED\n"),
        (
            "codeproof.toml",
            &config("git show :recorded", "", &["test_ok"]),
        ),
    ]);
    d.commit();
    d.key("ci");
    d.key("gate");
    d.ok(&["verify", ".", "--sign-key", "ci.pem"]);
    let proof = d.read(".codeproof/report.json");
    d.write("proof.json", &proof);
    d.ok(&["evidence", "--from", "proof.json", "--output", "ar.json"]);
    d.ok(&["seal", "ar.json", "--sign-key", "ci.pem"]);
    let gate = |report: &str, decision: &str| {
        let (code, out, err) = d.run(&[
            "gate",
            "--policy",
            "p.toml",
            "--evidence-key",
            "ci.pub",
            "--report",
            report,
            "--sign-key",
            "gate.pem",
            "--decision-out",
            decision,
        ]);
        (code, format!("{out}{err}"))
    };
    let (code, out) = gate("ar.json", "decision.json");
    assert_eq!(code, 0, "{out}");

    let same: Edit = |t| t.to_string();
    // Another spelling of the same text and numbers says nothing more.
    let spelt: Edit = |t| first(&first(t, "\"pass\"", "\"p\\u0061ss\""), "{", "{ \n ");
    let reports: [(&str, Edit, bool); 7] = [
        ("intact", same, true),
        ("spelt otherwise", spelt, true),
        (
            "verdict changed",
            |t| first(t, "\"pass\"", "\"fail\""),
            false,
        ),
        (
            "verdict twice",
            |t| first(t, "{", "{\"verdict\": \"fail\","),
            false,
        ),
        (
            "checks twice",
            |t| {
                first(
                    t,
                    "\"checks\": [",
                    "\"checks\": [{\"id\": \"x\", \"by\": \"security\"}], \"checks\": [",
                )
            },
            false,
        ),
        (
            "a measurement twice",
            |t| {
                first(
                    t,
                    "\"files_scanned\":",
                    "\"files_scanned\": 9000, \"files_scanned\":",
                )
            },
            false,
        ),
        (
            "seal twice",
            |t| first(t, "\"seal\": {", "\"seal\": {\"x\": 1}, \"seal\": {"),
            false,
        ),
    ];
    let sealed = d.read("ar.json");
    for (name, edit, intact) in reports {
        d.write("edited.json", edit(&sealed));
        let (code, out) = gate("edited.json", "ignored.json");
        assert_eq!(code == 0, intact, "acceptance report, {name}: {out}");
        assert_eq!(out.contains("[signed]"), intact, "{name}: {out}");
    }

    let proofs: [(&str, Edit, bool); 8] = [
        ("intact", same, true),
        ("spelt otherwise", spelt, true),
        (
            "title changed",
            |t| first(t, "\"title\": \"t\"", "\"title\": \"u\""),
            false,
        ),
        // Read as `confirmed`, whose name the digest covers.
        (
            "a level under its old name",
            |t| {
                first(
                    t,
                    "\"evidence_level\": \"tested\"",
                    "\"evidence_level\": \"proven\"",
                )
            },
            false,
        ),
        (
            "verdict twice",
            |t| first(t, "{", "{\"verdict\": \"fail\","),
            false,
        ),
        (
            "verdict as an object",
            |t| first(t, "\"verdict\": \"pass\"", "\"verdict\": {\"pass\": null}"),
            false,
        ),
        (
            "manifest as an array",
            |t| as_array(t, "/manifest", &MANIFEST, |_| {}),
            false,
        ),
        (
            "manifest as an array, with more in it",
            |t| {
                as_array(t, "/manifest", &MANIFEST, |m| {
                    m["environment"]["approved_by"] = json!("security");
                })
            },
            false,
        ),
    ];
    for (name, edit, intact) in proofs {
        d.write("edited.json", edit(&proof));
        let (code, out, err) = d.run(&[
            "check-proof",
            ".",
            "--artifact",
            "edited.json",
            "--verify-key",
            "ci.pub",
            "--require-signature",
        ]);
        assert_eq!(code == 0, intact, "proof, {name}: {out}{err}");
        let (code, out) = gate("edited.json", "ignored.json");
        assert_eq!(code == 0, intact, "proof at the gate, {name}: {out}");
    }

    let signature = ["algorithm", "key_id", "signature_hex"];
    assert!(d.read("decision.json").contains(signature[2]));
    let decisions: [(&str, Edit, bool); 5] = [
        ("intact", same, true),
        (
            "outcome twice",
            |t| first(t, "{", "{\"outcome\": \"block\","),
            false,
        ),
        (
            "one more field",
            |t| first(t, "{", "{\"approved_by\": \"security\","),
            false,
        ),
        (
            "signature as an array",
            |t| {
                as_array(
                    t,
                    "/signature",
                    &["algorithm", "key_id", "signature_hex"],
                    |_| {},
                )
            },
            false,
        ),
        (
            "outcome as an object",
            |t| {
                first(
                    t,
                    "\"outcome\": \"accept\"",
                    "\"outcome\": {\"accept\": null}",
                )
            },
            false,
        ),
    ];
    let decision = d.read("decision.json");
    for (name, edit, intact) in decisions {
        d.write("edited.json", edit(&decision));
        let (code, out, err) =
            d.run(&["check-decision", "edited.json", "--verify-key", "gate.pub"]);
        assert_eq!(code == 0, intact, "decision, {name}: {out}{err}");
    }
}

// V1: `remediation` and the log that orders a fleet's reports read a
// decision without the check that `check-decision` makes.
// @req(CP-73)
#[test]
fn every_reader_of_a_decision_refuses_one_with_an_unsigned_field() {
    let block = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"absent.*\"\n";
    let d = Dir::repo(&[
        ("p.toml", block),
        ("a.py", "def two():\n    return 2\n"),
        ("codeproof.toml", "[project]\nname = \"p\"\n"),
    ]);
    d.commit();
    d.key("gate");
    d.run(&["scan", ".", "--format", "json"]);
    let (_, report, _) = d.run(&["verify", ".", "--format", "json"]);
    d.write("vr.json", report);
    d.ok(&["evidence", "--from", "vr.json", "--output", "ar.json"]);
    let (code, out, err) = d.run(&[
        "gate",
        "--policy",
        "p.toml",
        "--report",
        "ar.json",
        "--sign-key",
        "gate.pem",
        "--decision-out",
        "decision.json",
    ]);
    assert_ne!(code, 0, "{out}{err}");
    let decision = d.read("decision.json");
    let edited = first(&decision, "{", "{\"approved_by\": \"security\",");
    d.write("edited.json", &edited);

    let remediate = |original: &str, fresh: &str| {
        let (_, out, err) = d.run(&[
            "remediation",
            "--original",
            original,
            "--fresh",
            fresh,
            "--gate-key",
            "gate.pub",
        ]);
        (out, err)
    };
    let (out, err) = remediate("decision.json", "decision.json");
    assert!(out.contains("remediation.integrity"), "control: {out}{err}");
    for (original, fresh) in [
        ("edited.json", "decision.json"),
        ("decision.json", "edited.json"),
    ] {
        let (out, err) = remediate(original, fresh);
        assert!(
            err.contains("approved_by"),
            "{original}, {fresh}: {out}{err}"
        );
        assert!(out.is_empty(), "{original}, {fresh}: {out}");
    }

    for (name, record, anchors) in [("control", &decision, 1), ("edited", &edited, 0)] {
        let log = d.path(&format!("{name}.jsonl"));
        // Whether the log takes such a record or not, it orders nothing.
        let _ = translog::append(&log, "decision", record.as_bytes());
        let got = if log.exists() {
            fleet::log_anchors(&log).unwrap().len()
        } else {
            0
        };
        assert_eq!(got, anchors, "{name}");
    }
}

/// `config` with more lines in its `[project]`.
fn judge_with(files: &[(&str, &str)], project: &str, result: &str, tests: &[&str]) -> String {
    let toml = config("git show :recorded", "", tests).replacen(
        "[[requirements]]",
        &format!("{project}\n[[requirements]]"),
        1,
    );
    let mut all = files.to_vec();
    all.extend([("recorded", result), ("codeproof.toml", &toml)]);
    words(&Dir::repo(&all).verify(&[]))
}

// The review of the fixes: a result about code that is not in the list of
// tests was credited to a namesake that is.
// @req(CP-73)
#[test]
fn a_result_of_a_file_that_is_not_mapped_is_no_other_tests() {
    let exclude = "exclude = [\"legacy/**\"]";
    let py = [
        ("tests/test_m.py", CHARGE_PY),
        ("legacy/tests/test_m.py", CHARGE_PY),
    ];
    let py_apart = [
        ("tests/test_m.py", CHARGE_PY),
        ("legacy/tests/test_old.py", CHARGE_PY),
    ];
    let go = [
        ("go.mod", GO_MOD),
        ("charge/charge_test.go", CHARGE_GO),
        ("legacy/legacy_test.go", CHARGE_GO),
    ];
    let js = [("a.test.js", WORKS_JS), ("legacy/a.test.js", WORKS_JS)];
    let js_apart = [("a.test.js", WORKS_JS), ("legacy/old.test.js", WORKS_JS)];
    let (py_id, go_id, js_id) = (
        ["tests/test_m.py::test_ok"],
        ["charge/charge_test.go::TestOK"],
        ["a.test.js::works"],
    );
    let go_ran = |p: &str| format!("--- PASS: TestOK (0.00s)\nPASS\nok  \tex.com/p/{p}\t0.003s\n");
    let tap = |f: &str| format!("TAP version 13\nok 1 - {f} > works\n1..1\n");
    let pytest = |f: &str| format!("{f}::test_ok PASSED\n");
    for (name, got, expected) in [
        (
            "pytest",
            judge_with(&py, exclude, &pytest("legacy/tests/test_m.py"), &py_id),
            "no",
        ),
        // The command does not say where the runner started: `legacy` can have
        // printed this path too (1.0.0-rc.9).
        (
            "pytest, a path that both can have",
            judge_with(&py, exclude, &pytest("tests/test_m.py"), &py_id),
            "no",
        ),
        (
            "pytest, control",
            judge_with(&py_apart, exclude, &pytest("tests/test_m.py"), &py_id),
            "ran",
        ),
        (
            "go",
            judge_with(&go, exclude, &go_ran("legacy"), &go_id),
            "no",
        ),
        (
            "go, control",
            judge_with(&go, exclude, &go_ran("charge"), &go_id),
            "ran",
        ),
        (
            "tap",
            judge_with(&js, exclude, &tap("legacy/a.test.js"), &js_id),
            "no",
        ),
        (
            "tap, a path that both can have",
            judge_with(&js, exclude, &tap("a.test.js"), &js_id),
            "no",
        ),
        (
            "tap, control",
            judge_with(&js_apart, exclude, &tap("a.test.js"), &js_id),
            "ran",
        ),
    ] {
        assert_eq!(got, expected, "{name}");
    }
}

// The review of the fixes: Go results in JUnit XML went to the module's
// root, an inherited test to any class, and repeats to other files.
// @req(CP-73)
#[test]
fn a_package_an_heir_and_a_repeat_are_told_from_their_namesakes() {
    let go = [
        ("go.mod", GO_MOD),
        ("pay_test.go", CHARGE_GO),
        ("refund/refund_test.go", CHARGE_GO),
    ];
    let go_ids = ["pay_test.go::TestOK", "refund/refund_test.go::TestOK"];
    let refund = suite(&case("ex.com/p/refund", "TestOK"));
    let short = suite(&case("refund", "TestOK"));
    let both = suite(
        &[
            case("ex.com/p", "TestOK"),
            case("ex.com/p/refund", "TestOK"),
        ]
        .concat(),
    );
    let contract = "class Contract:\n    def test_ok(self):\n        assert abs(-2) == 2\n";
    let heir = "from contract import Contract as C\n\nclass TestA(C):\n    pass\n";
    let other = "class TestB:\n    def test_ok(self):\n        assert abs(-2) == 2\n";
    let unrelated = [
        ("tests/contract.py", contract),
        ("tests/test_a.py", heir),
        ("tests/test_b.py", other),
    ];
    let java = |head: &str, body: &str| {
        format!(
            "package com.shop;\n\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.*;\n\n{head} {{\n{body}}}\n"
        )
    };
    let works = "    @Test\n    void works() { assertEquals(4, Pay.charge(2)); }\n";
    let base = java("abstract class Contract", works);
    let child = java("class ChargeTest extends Contract", "");
    let apart = java("class RefundTest", works);
    let shop = [
        ("src/test/java/com/shop/Contract.java", base.as_str()),
        ("src/test/java/com/shop/ChargeTest.java", child.as_str()),
        ("src/test/java/com/shop/RefundTest.java", apart.as_str()),
    ];
    let shop_ids = [
        "src/test/java/com/shop/Contract.java::works",
        "src/test/java/com/shop/RefundTest.java::works",
    ];
    let charged = suite(&case("com.shop.ChargeTest", "works()"));
    let looped =
        "for (const x of [1, 2]) {\n  test('works', () => { expect(two(x)).toBe(2); });\n}\n";
    let each =
        "[1, 2].forEach((x) => {\n  test('works', () => { expect(two(x)).toBe(2); });\n});\n";
    let twice = "TAP version 13\nok 1 - works\nok 2 - works\n1..2\n";
    let js_ids = ["a.test.js::works", "b.test.js::works"];
    check(&[
        (
            "go: a package below, not the root",
            &go,
            File("r.xml", &refund),
            &go_ids,
            "no ran",
        ),
        (
            "go: named by its last part",
            &go,
            File("r.xml", &short),
            &go_ids,
            "no ran",
        ),
        ("go: both", &go, File("r.xml", &both), &go_ids, "ran ran"),
        (
            "python: an unrelated class",
            &unrelated,
            Console("tests/test_a.py::TestA::test_ok PASSED\n"),
            &["tests/test_b.py::test_ok"],
            "no",
        ),
        (
            "java: an heir, and a class that is none",
            &shop,
            File("r.xml", &charged),
            &shop_ids,
            "ran no",
        ),
        (
            "tap: a loop",
            &[("a.test.js", looped), ("b.test.js", WORKS_JS)],
            Console(twice),
            &js_ids,
            "no no",
        ),
        (
            "tap: forEach",
            &[("a.test.js", each), ("b.test.js", WORKS_JS)],
            Console(twice),
            &js_ids,
            "no no",
        ),
        (
            "tap: one in each file",
            &[("a.test.js", WORKS_JS), ("b.test.js", WORKS_JS)],
            Console(twice),
            &js_ids,
            "no no",
        ),
    ]);
    let none =
        "testing: warning: no tests to run\nPASS\nok  \tex.com/p\t0.002s [no tests to run]\n";
    assert!(detect_zero_tests(none, ""));
}

/// What Cargo prints for one binary.
fn cargo_ran(file: &str, exe: &str, test: &str) -> String {
    format!(
        "     Running {file} (target/debug/deps/{exe}-0a1b2c)\n\nrunning 1 test\ntest {test} ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n\n"
    )
}

// The review of the fixes: names that runners do print were seen nowhere.
// @req(CP-73)
#[test]
fn the_forms_that_runners_give_a_name_are_read() {
    let module = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn works() {\n        assert_eq!(pay::two(), 2);\n    }\n}\n";
    let main = format!("fn main() {{\n    println!(\"{{}}\", pay::two());\n}}\n\n{module}");
    let bins = [
        (
            "Cargo.toml",
            "[package]\nname = \"pay\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("src/lib.rs", LIB_RS),
        ("src/main.rs", main.as_str()),
        ("src/bin/tool.rs", main.as_str()),
    ];
    let bin_ids = [
        "src/lib.rs::works",
        "src/main.rs::works",
        "src/bin/tool.rs::works",
    ];
    let (l, m, t) = (
        cargo_ran("unittests src/lib.rs", "pay", "tests::works"),
        cargo_ran("unittests src/main.rs", "pay", "tests::works"),
        cargo_ran("unittests src/bin/tool.rs", "tool", "tests::works"),
    );
    let (all, some, again) = (
        [l.as_str(), &m, &t].concat(),
        [l.as_str(), &t].concat(),
        [l.as_str(), &l].concat(),
    );
    let libtest = suite(&case("tests", "works"));
    let cargo2junit = suite(&case("pay::tests", "works"));
    let elsewhere = suite(&case("others", "works"));
    let dotted = suite(&case("v1.2.tests.test_m", "test_ok"));
    let mstest = "using Microsoft.VisualStudio.TestTools.UnitTesting;\n\n[TestClass]\npublic class PayTests\n{\n    [DataTestMethod]\n    [DataRow(1, 2)]\n    public void Adds(int a, int b) { Assert.AreEqual(b, Pay.Inc(a)); }\n}\n";
    let row = suite(&case("PayTests", "Adds (1,2)"));
    let kotlin = "package com.shop\n\nimport kotlin.test.Test\nimport kotlin.test.assertEquals\n\nclass PayTest {\n    @Test\n    fun `charge (sandbox)`() { assertEquals(4, charge(2)) }\n}\n";
    let gradle = suite(&case("com.shop.PayTest", "charge (sandbox)()"));
    let percent = "test.each([1, 2])('%d is 100%% of it', (n) => { expect(two(n)).toBe(n); });\n";
    let percent_ran = suite(&case("", "1 is 100% of it"));
    check(&[
        (
            "cargo: every binary",
            &bins,
            Console(&all),
            &bin_ids,
            "ran ran ran",
        ),
        (
            "cargo: not the main one",
            &bins,
            Console(&some),
            &bin_ids,
            "ran no ran",
        ),
        (
            "cargo: the library twice",
            &bins,
            Console(&again),
            &bin_ids,
            "ran no no",
        ),
        (
            "libtest in junit",
            &bins[..2],
            File("r.xml", &libtest),
            &bin_ids[..1],
            "ran",
        ),
        (
            "cargo2junit",
            &bins[..2],
            File("r.xml", &cargo2junit),
            &bin_ids[..1],
            "ran",
        ),
        (
            "junit: another module",
            &bins[..2],
            File("r.xml", &elsewhere),
            &bin_ids[..1],
            "no",
        ),
        (
            "pytest junit: a directory with a dot",
            &[("v1.2/tests/test_m.py", CHARGE_PY)],
            File("r.xml", &dotted),
            &["v1.2/tests/test_m.py::test_ok"],
            "ran",
        ),
        (
            "mstest: a row of data",
            &[("PayTests.cs", mstest)],
            File("r.xml", &row),
            &["PayTests.cs::Adds"],
            "ran",
        ),
        (
            "gradle: a name with parentheses",
            &[("src/test/kotlin/PayTest.kt", kotlin)],
            File("r.xml", &gradle),
            &["src/test/kotlin/PayTest.kt::charge (sandbox)"],
            "ran",
        ),
        (
            "jest: a per cent sign",
            &[("a.test.js", percent)],
            File("r.xml", &percent_ran),
            &["a.test.js"],
            "ran",
        ),
    ]);
    // A project below the root writes its results beside it.
    let sub = [
        ("api/tests/test_m.py", CHARGE_PY),
        ("web/tests/test_m.py", CHARGE_PY),
    ];
    let ids = [
        "api/tests/test_m.py::test_ok",
        "web/tests/test_m.py::test_ok",
    ];
    let xml = suite(&case("tests.test_m", "test_ok"));
    check(&[
        (
            "api's results",
            &sub,
            File("api/r.xml", &xml),
            &ids,
            "ran no",
        ),
        (
            "the root's results",
            &sub,
            File("r.xml", &xml),
            &ids,
            "no no",
        ),
    ]);
}
