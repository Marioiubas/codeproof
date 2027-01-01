//! 1.0.0-rc.15: which result a tag is about (CP-82).
//!
//! The results are what `go test -v` of Go 1.24, `node --test` of Node 22 and
//! pytest 9 print for these tests; none of them is needed here.
#![cfg(unix)]

use codeproof::verifier::{VerifyOptions, verify_project};
use std::path::Path;

const GO_HEAD: &str = r#"package pay

import (
	"os"
	"testing"
)

type row struct {
	name string
	in   int
}

func check(t *testing.T, got, want int) {
	t.Helper()
	if got != want {
		t.Fatal(got)
	}
}

func integration(t *testing.T, name string, f func(t *testing.T)) {
	t.Helper()
	t.Run(name, func(t *testing.T) {
		if os.Getenv("PAY_DB") == "" {
			t.Skip("no database")
		}
		f(t)
	})
}

func again(t *testing.T, name string, f func(t *testing.T)) {
	integration(t, name, f)
}

func withStore(t *testing.T, f func(t *testing.T)) {
	t.Setenv("STORE", "memory")
	f(t)
}

"#;

fn write(root: &Path, path: &str, text: &str) {
    let p = root.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// The level of `R1`, and the first reason why it is no higher.
fn level(command: &str, files: &[(&str, &str)], results: &str) -> (String, String) {
    let repo = tempfile::tempdir().unwrap();
    for (path, text) in files {
        write(repo.path(), path, text);
    }
    write(repo.path(), "saved.txt", results);
    write(
        repo.path(),
        "ci.sh",
        &format!("cat saved.txt\nexit 0\n# {command}\n"),
    );
    write(
        repo.path(),
        "codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"sh ci.sh\"\n[[requirements]]\nid = \"R1\"\ntitle = \"refunds\"\n",
    );
    let mut o = VerifyOptions::for_path(repo.path().to_path_buf());
    o.use_cache = false;
    o.write_artifact = false;
    let report = verify_project(&o).unwrap();
    let r = &report.requirements[0];
    let why = [&r.limitations, &r.reasons]
        .map(|l| l.join("\n"))
        .join("\n");
    (r.evidence_level.label().to_lowercase(), why)
}

/// `=== RUN`, and the results of the subtests of `TestRefund`.
fn go_ran(subtests: &[(&str, &str)]) -> String {
    let lines: String = subtests
        .iter()
        .map(|(name, said)| format!("    --- {said}: TestRefund/{name} (0.00s)\n"))
        .collect();
    format!(
        "=== RUN   TestRefund\n--- PASS: TestRefund (0.00s)\n{lines}PASS\nok  \tex.com/pay\t0.003s\n"
    )
}

fn go(body: &str, ran: &str) -> (String, String) {
    let test = format!("{GO_HEAD}func TestRefund(t *testing.T) {{\n{body}\n}}\n");
    let files = [
        ("go.mod", "module ex.com/pay\n\ngo 1.24\n"),
        (
            "pay.go",
            "package pay\n\nfunc Refund(x int) int { return x }\n",
        ),
        ("pay_test.go", &test),
    ];
    level("go test -v ./...", &files, ran)
}

/// Compares each case with what is wanted, and reports all that differ.
fn each(cases: Vec<(&str, (String, String), &str)>) {
    let mut wrong = Vec::new();
    for (name, (got, why), want) in cases {
        if got != want {
            wrong.push(format!("{name}: want {want}, got {got}: {why}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// `integration(t, "partial", …)` starts a subtest that is not written where the
// tag is. The tag was judged by the whole test, which passes when that subtest is
// skipped, so what never ran was `tested`.
// @req(CP-82)
#[test]
fn a_subtest_that_a_function_starts_has_to_have_run() {
    let full = "\tt.Run(\"full\", func(t *testing.T) { check(t, Refund(3), 3) })\n";
    let by = |call: &str| {
        format!(
            "{full}\t// @req(R1)\n\t{call}(t, \"partial\", func(t *testing.T) {{ check(t, Refund(2), 2) }})"
        )
    };
    let run_case = "\trunCase := func(c row) {\n\t\tt.Run(c.name, func(t *testing.T) {\n\t\t\tif c.in > 3 {\n\t\t\t\tt.Skip(\"later\")\n\t\t\t}\n\t\t\tcheck(t, Refund(c.in), c.in)\n\t\t})\n\t}\n";
    let rows = format!(
        "{run_case}\tcases := []row{{\n\t\t{{\"small\", 1}},\n\t\t// @req(R1)\n\t\t{{\"large\", 9}},\n\t}}\n\tfor _, c := range cases {{\n\t\trunCase(c)\n\t}}"
    );
    let skipped = go_ran(&[("full", "PASS"), ("partial", "SKIP")]);
    let passed = go_ran(&[("full", "PASS"), ("partial", "PASS")]);
    let quiet = "ok  \tex.com/pay\t0.003s\n";
    each(vec![
        (
            "a helper, skipped",
            go(&by("integration"), &skipped),
            "none",
        ),
        (
            "a helper, passed",
            go(&by("integration"), &passed),
            "tested",
        ),
        (
            "a helper of a helper, skipped",
            go(&by("again"), &skipped),
            "none",
        ),
        (
            "a helper of a helper, passed",
            go(&by("again"), &passed),
            "tested",
        ),
        (
            "a helper, no name in the results",
            go(&by("integration"), &go_ran(&[("full", "PASS")])),
            "none",
        ),
        (
            "a helper of a library, skipped",
            go(&by("kit.Integration"), &skipped),
            "none",
        ),
        (
            "a helper of a library, passed",
            go(&by("kit.Integration"), &passed),
            "tested",
        ),
        (
            "a name that is computed, skipped",
            go(
                &by("integration").replace("\"partial\"", "\"part\" + kind"),
                &skipped,
            ),
            "none",
        ),
        (
            "a row, skipped",
            go(&rows, &go_ran(&[("small", "PASS"), ("large", "SKIP")])),
            "none",
        ),
        (
            "another row, skipped",
            go(&rows, &go_ran(&[("small", "SKIP"), ("large", "PASS")])),
            "tested",
        ),
        (
            "all rows passed",
            go(&rows, &go_ran(&[("small", "PASS"), ("large", "PASS")])),
            "tested",
        ),
        // Controls: no subtest is started from the line of the tag.
        (
            "a check beside a skipped subtest",
            go(
                &format!("{full}\t// @req(R1)\n\tcheck(t, Refund(2), 2)"),
                &go_ran(&[("full", "SKIP")]),
            ),
            "tested",
        ),
        (
            "a check beside skipped rows",
            go(
                &format!(
                    "\tfor _, c := range []row{{{{\"a\", 9}}}} {{\n\t\tt.Run(c.name, func(t *testing.T) {{ t.Skip(\"later\") }})\n\t}}\n\t// @req(R1)\n\tcheck(t, Refund(2), 2)"
                ),
                &go_ran(&[("a", "SKIP")]),
            ),
            "tested",
        ),
        (
            "a function that runs it in the test itself",
            go(
                "\t// @req(R1)\n\twithStore(t, func(t *testing.T) { check(t, Refund(2), 2) })",
                &go_ran(&[]),
            ),
            "tested",
        ),
        (
            "a run that names no test",
            go(&by("integration"), quiet),
            "traced",
        ),
    ]);
}

// @req(CP-82)
#[test]
fn a_subtest_that_a_function_starts_has_to_have_run_in_node_and_python() {
    let node = |said: &str| {
        let test = "const test = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('./pay');\n\nconst integration = (t, name, run) => t.test(name, { skip: !process.env.PAY_DB }, run);\n\ntest('refund', async (t) => {\n  await t.test('full', () => { assert.strictEqual(refund(3), 3); });\n  // @req(R1)\n  await integration(t, 'partial', () => { assert.strictEqual(refund(2), 2); });\n});\n";
        let skip = if said == "SKIP" { " # SKIP" } else { "" };
        let ran = format!(
            "TAP version 13\n# Subtest: refund\n    # Subtest: full\n    ok 1 - full\n      ---\n      duration_ms: 0.4\n      ...\n    # Subtest: partial\n    ok 2 - partial{skip}\n      ---\n      duration_ms: 0.1\n      ...\n    1..2\nok 1 - refund\n  ---\n  duration_ms: 1.8\n  ...\n1..1\n# tests 3\n# suites 0\n# pass {}\n# fail 0\n# cancelled 0\n# skipped {}\n# todo 0\n# duration_ms 50.1\n",
            if skip.is_empty() { 3 } else { 2 },
            u8::from(!skip.is_empty()),
        );
        let files = [
            ("package.json", "{\"name\":\"pay\"}"),
            ("pay.js", "exports.refund = (x) => x;\n"),
            ("pay.test.js", test),
        ];
        level("node --test --test-reporter=tap", &files, &ran)
    };
    let python = |said: &str| {
        let test = "import os\nimport unittest\n\nfrom pay import refund\n\n\nclass TestRefund(unittest.TestCase):\n    def integration(self, name, want):\n        with self.subTest(name):\n            if not os.environ.get(\"PAY_DB\"):\n                self.skipTest(\"no database\")\n            self.assertEqual(refund(want), want)\n\n    def test_refund(self):\n        self.assertEqual(refund(3), 3)\n        # @req(R1)\n        self.integration(\"partial\", 2)\n";
        // pytest counts the subtests of `unittest`, and names none.
        let end = match said {
            "SKIP" => "1 passed, 1 skipped",
            _ => "1 passed, 1 subtests passed",
        };
        let ran = format!(
            "============================= test session starts ==============================\nplatform linux -- Python 3.13.1, pytest-9.1.1, pluggy-1.6.0\nrootdir: /r\ncollecting ... collected 1 item\n\ntest_pay.py::TestRefund::test_refund \ntest_pay.py::TestRefund::test_refund PASSED                              [100%]\n\n========================= {end} in 0.02s =========================\n"
        );
        let files = [
            ("pay.py", "def refund(x):\n    return x\n"),
            ("test_pay.py", test),
        ];
        level("pytest -v", &files, &ran)
    };
    each(vec![
        ("node, skipped", node("SKIP"), "none"),
        ("node, passed", node("PASS"), "tested"),
        ("python, skipped", python("SKIP"), "none"),
        // As for one that is written in the test.
        ("python, passed", python("PASS"), "none"),
    ]);
}
