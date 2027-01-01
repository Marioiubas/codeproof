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
                "\tfor _, c := range []row{{\"a\", 9}} {\n\t\tt.Run(c.name, func(t *testing.T) { t.Skip(\"later\") })\n\t}\n\t// @req(R1)\n\tcheck(t, Refund(2), 2)",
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

// A call that only looks like the start of a subtest: `cmd.Run()`, a regular
// expression's `test`, or a function of the same last name elsewhere.
// @req(CP-82)
#[test]
fn a_call_that_starts_no_subtest_leaves_the_tag_to_the_test() {
    let go = |top: &str, body: &str| {
        let test = format!("{GO_HEAD}{top}\nfunc TestRefund(t *testing.T) {{\n{body}\n}}\n");
        let files = [
            ("go.mod", "module ex.com/pay\n\ngo 1.24\n"),
            (
                "pay.go",
                "package pay\n\nfunc Refund(x int) int { return x }\n",
            ),
            // Another package has a `New` that starts subtests.
            (
                "kit/kit_test.go",
                "package kit\n\nimport \"testing\"\n\nfunc New(t *testing.T) {\n\tt.Run(\"kit\", func(t *testing.T) { t.Skip() })\n}\n",
            ),
            ("pay_test.go", &test),
        ];
        level("go test -v ./...", &files, &go_ran(&[("full", "PASS")]))
    };
    let full = "\tt.Run(\"full\", func(t *testing.T) { check(t, Refund(3), 3) })\n\t// @req(R1)\n";
    let helper = |body: &str| {
        format!(
            "func refunded(t *testing.T, x int) {{\n\tt.Helper()\n{body}\tcheck(t, Refund(x), x)\n}}\n"
        )
    };
    let command = helper(
        "\tcmd := exec.Command(\"true\")\n\tif err := cmd.Run(); err != nil {\n\t\tt.Fatal(err)\n\t}\n",
    );
    let app =
        helper("\tif err := (&app{}).Run([]string{\"x\"}); err != nil {\n\t\tt.Fatal(err)\n\t}\n");
    let clash = helper("\tif x < 0 {\n\t\tt.Fatal(errors.New(\"negative\"))\n\t}\n");
    let node = {
        let test = "const test = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('./pay');\n\nconst isId = (s) => assert.ok(/^id-\\d$/.test(s));\n\ntest('refund', () => {\n  // @req(R1)\n  isId(`id-${refund(3)}`);\n});\n";
        let ran = "TAP version 13\n# Subtest: refund\nok 1 - refund\n  ---\n  duration_ms: 1.8\n  ...\n1..1\n# tests 1\n# suites 0\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 50.1\n";
        let files = [
            ("package.json", "{\"name\":\"pay\"}"),
            ("pay.js", "exports.refund = (x) => x;\n"),
            ("pay.test.js", test),
        ];
        level("node --test --test-reporter=tap", &files, ran)
    };
    let python = |own: &str| {
        let test = format!(
            "import unittest\n\nfrom pay import refund\n\n\nclass TestRefund(unittest.TestCase):\n{own}\n    def test_refund(self):\n        # @req(R1)\n        self.check_all([1, 2])\n"
        );
        let other = "import unittest\n\n\nclass TestOther(unittest.TestCase):\n    def check_all(self, rows):\n        for r in rows:\n            with self.subTest(r=r):\n                self.skipTest(\"later\")\n\n    def test_other(self):\n        self.check_all([1])\n";
        let files = [
            ("pay.py", "def refund(x):\n    return x\n"),
            ("test_pay.py", test.as_str()),
            ("test_other.py", other),
        ];
        let ran = "test_refund (test_pay.TestRefund.test_refund) ... ok\n\n----------------------------------------------------------------------\nRan 1 test in 0.000s\n\nOK\n";
        level("python3 -m unittest -v -b", &files, ran)
    };
    let plain = "    def check_all(self, rows):\n        for r in rows:\n            self.assertEqual(refund(r), r)\n";
    let named = "    def check_all(self, rows, skip_zero=False):\n        for r in rows:\n            if skip_zero and r == 0:\n                continue\n            with self.subTest(r=r):\n                self.assertEqual(refund(r), r)\n";
    let skips = "    def check_all(self, rows):\n        for r in rows:\n            with self.subTest(r=r):\n                if r > 1:\n                    self.skipTest(\"later\")\n                self.assertEqual(refund(r), r)\n";
    each(vec![
        (
            "a command",
            go(&command, &format!("{full}\trefunded(t, 2)")),
            "tested",
        ),
        (
            "an app",
            go(&app, &format!("{full}\trefunded(t, 2)")),
            "tested",
        ),
        (
            "another package",
            go(&clash, &format!("{full}\trefunded(t, 2)")),
            "tested",
        ),
        ("a regular expression", node, "tested"),
        ("a method of another class", python(plain), "tested"),
        ("a parameter called so", python(named), "tested"),
        // Control: that output does not say whether the subtest was skipped.
        ("one that can skip", python(skips), "traced"),
    ]);
}

// A method of one type was taken for the helper of another that has its name, and a
// `TODO` in a comment for something that skips. Helpers of a suite's base, of
// another file and under another name were not found.
// @req(CP-82)
#[test]
fn a_helper_is_found_by_its_type_and_its_import() {
    let harness = "type harness struct{ t *testing.T }\n\nfunc (h *harness) Run(name string, f func(t *testing.T)) {\n\th.t.Run(name, func(t *testing.T) {\n\t\tif os.Getenv(\"PAY_DB\") == \"\" {\n\t\t\tt.Skip(\"no database\")\n\t\t}\n\t\tf(t)\n\t})\n}\n\ntype suite struct{ harness }\n";
    let go = |body: &str, said: &str| {
        let head = GO_HEAD.replace(
            "\t\"os\"\n",
            "\tkit \"ex.com/pay/pkg/store\"\n\t\"os\"\n\t\"os/exec\"\n",
        );
        let test = format!(
            "{head}{harness}\nvar _ = exec.Command\nvar _ = kit.Case\n\nfunc TestRefund(t *testing.T) {{\n\tcheck(t, Refund(3), 3)\n{body}\n}}\n"
        );
        let files = [
            ("go.mod", "module ex.com/pay\n\ngo 1.24\n"),
            (
                "pay.go",
                "package pay\n\ntype App struct{}\n\nfunc (a *App) Run() error { return nil }\n\nfunc Refund(x int) int { return x }\n",
            ),
            (
                "pkg/store/case.go",
                "package store\n\nimport \"testing\"\n\nfunc Case(t *testing.T, name string, skip bool) {\n\tt.Run(name, func(t *testing.T) {\n\t\tif skip {\n\t\t\tt.Skip()\n\t\t}\n\t})\n}\n",
            ),
            ("pay_test.go", &test),
        ];
        let ran = match said {
            "" => go_ran(&[]),
            _ => go_ran(&[("partial", said)]),
        };
        level("go test -v ./...", &files, &ran)
    };
    let held = "\t// @req(R1)\n\th.Run(\"partial\", func(t *testing.T) { check(t, Refund(2), 2) })";
    let python = |body: &str| {
        let test = format!(
            "import unittest\n\nfrom pay import App, Todo, refund\n\n\nclass TestRefund(unittest.TestCase):\n{body}"
        );
        let files = [
            (
                "pay.py",
                "class App:\n    def check(self, x):\n        return x\n\n    def skip(self, x):\n        return x\n\n\nclass Todo:\n    pass\n\n\ndef refund(x):\n    return x\n",
            ),
            ("test_pay.py", test.as_str()),
        ];
        let ran = "test_refund (test_pay.TestRefund.test_refund) ... ok\n\n----------------------------------------------------------------------\nRan 1 test in 0.000s\n\nOK\n";
        level("python3 -m unittest -v -b", &files, ran)
    };
    let sub = |first: &str, call: &str| {
        python(&format!(
            "    def check(self, name, got, want, todo=None):\n{first}        with self.subTest(name):\n            self.assertEqual(got, want)\n\n    def test_refund(self):\n        self.{call}  # @req(R1)\n"
        ))
    };
    each(vec![
        (
            "a command beside a method of that name",
            go(
                "\tcmd := exec.Command(\"true\")\n\t// @req(R1)\n\tif err := cmd.Run(); err != nil {\n\t\tt.Fatal(err)\n\t}",
                "",
            ),
            "tested",
        ),
        (
            "an app of the package",
            go(
                "\tapp := &App{}\n\t// @req(R1)\n\tif err := app.Run(); err != nil {\n\t\tt.Fatal(err)\n\t}",
                "",
            ),
            "tested",
        ),
        (
            "the method itself, skipped",
            go(&format!("\th := &harness{{t}}\n{held}"), "SKIP"),
            "none",
        ),
        (
            "the method itself, passed",
            go(&format!("\th := &harness{{t}}\n{held}"), "PASS"),
            "tested",
        ),
        (
            "by a type that has it in it, skipped",
            go(&format!("\th := &suite{{harness{{t}}}}\n{held}"), "SKIP"),
            "none",
        ),
        (
            "a package under another name, skipped",
            go("\t// @req(R1)\n\tkit.Case(t, \"partial\", true)", "SKIP"),
            "none",
        ),
        (
            "a package under another name, passed",
            go("\t// @req(R1)\n\tkit.Case(t, \"partial\", false)", "PASS"),
            "tested",
        ),
        (
            "a comment with a TODO",
            sub(
                "        # TODO: skip (this) for the currency\n",
                "check(\"a\", refund(1), 1)",
            ),
            "tested",
        ),
        (
            "an argument called so",
            sub("", "check(\"a\", refund(1), 1, todo=Todo())"),
            "tested",
        ),
        (
            "a method of the app called so",
            sub("        App().skip(3)\n", "check(\"a\", refund(1), 1)"),
            "tested",
        ),
        (
            "a method of the app beside a helper of that name",
            python(
                "    def check(self, got):\n        with self.subTest(got):\n            self.skipTest(\"later\")\n\n    def test_refund(self):\n        got = App().check(1)  # @req(R1)\n        self.assertEqual(got, refund(1))\n",
            ),
            "tested",
        ),
    ]);
}

// A Java class whose report has only the repetitions of another test was asked
// for the cases that it does not have, and the run ended with an internal error.
// @req(CP-82)
#[test]
fn a_report_with_repetitions_alone_is_read_for_a_tagged_row() {
    let test = "package pay;\n\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nimport org.junit.jupiter.api.RepeatedTest;\nimport org.junit.jupiter.params.ParameterizedTest;\nimport org.junit.jupiter.params.provider.CsvSource;\n\nclass PayTest {\n    @ParameterizedTest\n    @CsvSource({\n        \"1, 2\", // @req(R1)\n        \"2, 4\"\n    })\n    void doubles(int a, int b) { assertEquals(b, a * 2); }\n\n    @RepeatedTest(2)\n    void again() { assertEquals(4, 2 * 2); }\n}\n";
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/test/java/pay/PayTest.java", test);
    write(
        d.path(),
        "ci.sh",
        "mkdir -p out\ncat > out/TEST-pay.PayTest.xml <<'X'\n<testsuite name=\"pay.PayTest\" tests=\"2\" skipped=\"0\" failures=\"0\" errors=\"0\">\n<testcase name=\"repetition 1 of 2\" classname=\"pay.PayTest\" time=\"0.01\"/>\n<testcase name=\"repetition 2 of 2\" classname=\"pay.PayTest\" time=\"0.01\"/>\n</testsuite>\nX\n# gradle test\n",
    );
    write(
        d.path(),
        "codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"sh ci.sh\"\nresults = [\"out/*.xml\"]\n[[requirements]]\nid = \"R1\"\ntitle = \"doubles\"\n",
    );
    let mut o = VerifyOptions::for_path(d.path().to_path_buf());
    o.use_cache = false;
    o.write_artifact = false;
    let report = verify_project(&o).unwrap();
    let level = report.requirements[0].evidence_level.label().to_lowercase();
    assert!(level == "none" || level == "traced", "{level}");
}

// Each tag on a row read the whole test again: 1000 rows took over 100 s.
// @req(CP-82)
#[test]
fn tags_on_many_rows_of_a_table_are_read_once() {
    let rows: String = (0..1500)
        .map(|i| format!("\t\t// @req(R1)\n\t\t{{\"c{i}\", {i}}},\n"))
        .collect();
    let calls: String = (0..1500)
        .map(|i| format!("\tintegration(t, \"x{i}\", nil)\n"))
        .collect();
    let body = format!(
        "\tcases := []row{{\n{rows}\t}}\n\tfor _, c := range cases {{\n\t\tintegration(t, c.name, func(t *testing.T) {{ check(t, Refund(c.in), c.in) }})\n\t}}\n{calls}"
    );
    let began = std::time::Instant::now();
    go(&body, &go_ran(&[("c0", "PASS")]));
    let took = began.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}
