//! 1.0.0-rc.6: tests and helpers that check nothing, and valid tests that
//! were refused (CP-74, the static part of the 1.0.0-rc.5 audit).
//!
//! The cases are in `fixtures/static/rc6_cases.json`, by subject: small
//! repositories, each scanned on its own, with every finding expected as
//! `kind:symbol`. Each defect is beside controls that keep their credit.

use serde_json::Value;
use std::process::Command;
use std::time::{Duration, Instant};

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn with(files: &[(&str, &str)]) -> Self {
        let repo = Self::new();
        for (path, text) in files {
            repo.write(path, text);
        }
        repo
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// Exit status, standard output and standard error of `codeproof`.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(args)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    /// The report of `scan` with `args` added, and its notes.
    fn scan(&self, args: &[&str]) -> (Value, String) {
        let base = ["scan", ".", "--format", "json", "--no-cache"];
        let (_, out, err) = self.run(&[&base, args].concat());
        let report = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}\n{err}"));
        (report, err)
    }

    fn git(&self, dir: &str, args: &[&str]) {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .current_dir(self.0.path().join(dir))
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    fn commit(&self, dir: &str) {
        self.git(dir, &["add", "-A"]);
        self.git(dir, &["commit", "-qm", "c"]);
    }
}

/// The findings of a report, as `kind:symbol`.
fn found(report: &Value) -> Vec<String> {
    let mut all: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let text = |key: &str| f[key].as_str().unwrap_or("");
            format!("{}:{}", text("kind"), text("symbol"))
        })
        .collect();
    all.sort();
    all
}

/// Scans every case of a subject and reports all that differ.
fn cases(subject: &str, at_least: usize) {
    let text = include_str!("../fixtures/static/rc6_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases = all[subject].as_object().unwrap();
    assert!(cases.len() >= at_least, "{subject}: {} cases", cases.len());
    let mut wrong = Vec::new();
    for (name, case) in cases {
        let repo = Repo::new();
        for (path, text) in case["files"].as_object().unwrap() {
            repo.write(path, text.as_str().unwrap());
        }
        let (report, _) = repo.scan(&[]);
        let mut expected: Vec<&str> = case["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        expected.sort_unstable();
        let (tests, got) = (report["test_cases_found"].as_u64(), found(&report));
        if tests != case["tests"].as_u64() || got != expected {
            wrong.push(format!(
                "{name}: got {got:?} in {tests:?} tests, expected {expected:?} in {}",
                case["tests"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{subject}:\n{}", wrong.join("\n"));
}

// A helper named `assert…` was credited whatever its body did: emptied,
// commented out or left with a log line, its tests still passed.
// @req(CP-74)
#[test]
fn a_projects_own_helper_is_judged_by_what_it_does() {
    cases("helpers", 100);
}

// An empty `verify` in a fake made Mockito's `verify(repo)` worthless: a call
// was the project's wherever the project had a function of that name.
// @req(CP-74)
#[test]
fn a_librarys_assertion_is_not_a_fakes_method_of_the_same_name() {
    cases("visible_names", 31);
}

// A helper that fails by `unreachable!()`, or an override of `assert_equal`
// that calls `super`, was taken for one that checks nothing.
// @req(CP-74)
#[test]
fn a_helper_that_can_fail_keeps_its_credit() {
    cases("ways_to_fail", 8);
}

// `assertThat(order).isPaid()`, `x shouldBePaid 5` and `x.ShouldBePaid()`
// kept their credit when the project's own `isPaid` had been emptied.
// @req(CP-74)
#[test]
fn an_emptied_step_of_the_projects_own_chain_checks_nothing() {
    cases("fluent", 16);
}

// `t.Run("a", testA)` was reported as checking nothing, though `testA` does.
// And one in a table earned its credit although nothing ran the table: the
// loop's `t.Run(c.name, c.fn)` had been commented out.
// @req(CP-74)
#[test]
fn a_go_function_handed_on_by_name_is_run() {
    cases("go_named_functions", 37);
}

// `tt.wantErr(t, err)`, as gotests writes it, was not seen as an assertion.
// @req(CP-74)
#[test]
fn a_field_of_testifys_function_types_asserts() {
    cases("go_assertion_values", 12);
}

// A table filled by `json.Unmarshal(data, &cases)` was taken for empty.
// @req(CP-74)
#[test]
fn a_table_whose_address_is_taken_may_be_filled() {
    cases("go_filled_tables", 7);
}

// A `TestMain` that never calls `m.Run`, or keeps its result and exits 0,
// was not reported: no test of the package could fail. Nor was one whose
// `m.Run` stands below a `return` or in a block comment.
// @req(CP-74)
#[test]
fn a_test_main_that_cannot_fail_is_reported() {
    cases("go_test_main", 29);
}

// A closure of the test was given the credit of the package's function of
// the same name.
// @req(CP-74)
#[test]
fn a_local_closure_is_not_the_packages_function() {
    cases("go_shadowed_helpers", 3);
}

// `let _ = handle.join();` drops the panic of a failed assertion, and
// `var ex = Record.Exception(…)` keeps it where nobody looks.
// @req(CP-74)
#[test]
fn a_failure_left_in_a_result_nobody_reads_is_no_check() {
    cases("ignored_results", 18);
}

// Tests that check through a common library were reported as checking
// nothing: wiremock, mockito, expect_test, proptest's closure form, …
// @req(CP-74)
#[test]
fn common_rust_libraries_assert() {
    cases("rust_libraries", 38);
}

// The same for Go: golden files, snapshots, httpexpect, quicktest, …
// @req(CP-74)
#[test]
fn common_go_libraries_assert() {
    cases("go_libraries", 16);
}

// One skipped subtest made the whole test count as skipped, with no
// assertion. The skip is still reported.
// @req(CP-74)
#[test]
fn a_skipped_subtest_does_not_skip_its_siblings() {
    cases("go_skipped_subtests", 5);
    let subtest = |name: &str, first: &str| {
        format!(
            "\tt.Run(\"{name}\", func(t *testing.T) {{\n{first}\t\tif Pay(1) != 1 {{\n\t\t\tt.Fatal(\"bad\")\n\t\t}}\n\t}})\n"
        )
    };
    for (body, assertions, skipped) in [
        (subtest("a", "") + &subtest("b", "\t\tt.Skip()\n"), 1, false),
        (subtest("b", "\t\tt.Skip()\n"), 0, true),
        (subtest("a", "") + &subtest("b", ""), 2, false),
    ] {
        let source = format!(
            "package pay\n\nimport \"testing\"\n\nfunc TestPay(t *testing.T) {{\n{body}}}\n"
        );
        let a = codeproof::analyzer::analyze_source(
            "pay_test.go",
            codeproof::language::Language::Go,
            &source,
        )
        .unwrap();
        let got: Vec<_> = a.tests.iter().map(|t| (t.assertions, t.skipped)).collect();
        assert_eq!(got, [(assertions, skipped)], "{source}");
    }
}

// The file of `#[cfg(all(test, unix))] mod checks;` was judged as
// production code.
// @req(CP-74)
#[test]
fn an_out_of_line_test_module_is_test_code_under_any_cfg_that_needs_test() {
    cases("rust_cfg_test_modules", 4);
}

// `codeproof:ignore(assertionles_test)`, naming no rule, hid every finding.
// @req(CP-74)
#[test]
fn a_misspelt_rule_in_a_suppression_covers_nothing() {
    cases("suppressions", 14);
}

// A commit that moved a submodule to a helper that asserts nothing passed
// `scan --diff`, with a note that the findings were there before it.
// @req(CP-74)
#[test]
fn a_changed_submodule_is_part_of_the_change() {
    let helper = |check: &str| {
        format!(
            "const assert = require('assert');\nexports.checkPay = (got, want) => {{\n  {check};\n}};\n"
        )
    };
    let repo = Repo::with(&[
        ("shared/helpers.js", &helper("assert.equal(got, want)")),
        ("main/src/pay.js", "exports.pay = (c) => c;\n"),
        (
            "main/test/pay.test.js",
            "const { pay } = require('../src/pay');\nconst { checkPay } = require('./shared/helpers');\ntest('pays', () => {\n  checkPay(pay(5), 5);\n});\ntest('old', () => {\n  log(1);\n});\n",
        ),
    ]);
    repo.git("shared", &["init", "-q"]);
    repo.commit("shared");
    repo.git("main", &["init", "-q"]);
    repo.git(
        "main",
        &["submodule", "--quiet", "add", "../shared", "test/shared"],
    );
    repo.commit("main");
    let main = repo.0.path().join("main");
    let scan = |base: &str| {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["scan", ".", "--format", "json", "--no-cache", "--diff"])
            .arg(base)
            .current_dir(&main)
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&o.stdout).unwrap();
        (
            found(&report),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    let caused = |found: &[String]| found.contains(&"assertionless_test:pays".to_string());
    let old = |found: &[String]| found.contains(&"assertionless_test:old".to_string());

    let (got, notes) = scan("HEAD");
    assert!(
        got.is_empty() && notes.contains("1 finding(s)"),
        "{got:?}: {notes}"
    );

    // Edited in place, then committed there and in the project.
    repo.write(
        "main/test/shared/helpers.js",
        &helper("console.log(got, want)"),
    );
    let (got, notes) = scan("HEAD");
    assert!(caused(&got) && !old(&got), "edited: {got:?}: {notes}");
    repo.commit("main/test/shared");
    repo.commit("main");
    let (got, notes) = scan("HEAD~1");
    assert!(caused(&got) && !old(&got), "moved: {got:?}: {notes}");

    // Moved again, without a change to the helper: it was so before.
    repo.write("main/test/shared/notes.txt", "x\n");
    repo.commit("main/test/shared");
    repo.commit("main");
    let (got, notes) = scan("HEAD~1");
    assert!(!caused(&got) && !old(&got), "unrelated: {got:?}: {notes}");

    // Not checked out, it has files on neither side.
    std::fs::rename(main.join("test/shared"), repo.0.path().join("gone")).unwrap();
    let (got, notes) = scan("HEAD~1");
    assert!(
        got.is_empty() && notes.contains("not checked out"),
        "gone: {got:?}: {notes}"
    );
}

// A pull request that moved a submodule failed on every old finding in a clone
// without submodules, and so did one that removed it.
// @req(CP-74)
#[test]
fn a_submodule_that_cannot_be_compared_blames_only_what_uses_it() {
    let test =
        |name: &str, line: &str| format!("{line}\ntest('{name}', () => {{\n  log(1);\n}});\n");
    let repo = Repo::with(&[
        ("theme/style.js", "exports.a = 1;\n"),
        ("main/src/pay.js", "exports.pay = (c) => c;\n"),
        (
            "main/test/legacy.test.js",
            &test("legacy", "// Our theme: paying."),
        ),
        (
            "main/test/uses.test.js",
            &test("uses", "const { a } = require('../lib/theme/style');"),
        ),
    ]);
    repo.git("theme", &["init", "-q"]);
    repo.commit("theme");
    repo.git("main", &["init", "-q"]);
    let add = ["submodule", "--quiet", "add", "../theme", "lib/theme"];
    repo.git("main", &add);
    repo.commit("main");
    repo.write("main/lib/theme/style.js", "exports.a = 2;\n");
    repo.commit("main/lib/theme");
    repo.commit("main");
    let main = repo.0.path().join("main");
    let scan = || {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["scan", ".", "--format", "json", "--no-cache", "--diff"])
            .arg("HEAD~1")
            .current_dir(&main)
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&o.stdout).unwrap();
        let notes = String::from_utf8_lossy(&o.stderr).into_owned();
        (o.status.success(), found(&report), notes)
    };

    let (passed, got, notes) = scan();
    assert!(passed && got.is_empty(), "control: {got:?}: {notes}");
    assert!(!notes.contains("submodule"), "control: {notes}");

    // A clone without submodules: an empty directory.
    let theme = main.join("lib/theme");
    std::fs::rename(&theme, repo.0.path().join("away")).unwrap();
    std::fs::create_dir(&theme).unwrap();
    let (passed, got, notes) = scan();
    assert!(
        passed && got.is_empty(),
        "not checked out: {got:?}: {notes}"
    );
    assert!(notes.contains("lib/theme, which is not"), "{notes}");

    // Checked out without the commit it was at before.
    repo.write("main/lib/theme/style.js", "exports.a = 2;\n");
    repo.git("main/lib/theme", &["init", "-q"]);
    repo.commit("main/lib/theme");
    let (_, got, notes) = scan();
    assert_eq!(got, ["assertionless_test:uses"], "shallow: {notes}");
    assert!(notes.contains("could not be read"), "{notes}");

    // Removed by the change.
    std::fs::remove_dir_all(&theme).unwrap();
    repo.git("main", &["rm", "-q", "--cached", "lib/theme"]);
    std::fs::remove_file(main.join(".gitmodules")).unwrap();
    repo.git("main", &["add", "-A"]);
    repo.commit("main");
    let (_, got, notes) = scan();
    assert_eq!(got, ["assertionless_test:uses"], "removed: {notes}");
}

// The findings of an untracked repository inside the project were said to
// have been there before the change.
// @req(CP-74)
#[test]
fn an_untracked_repository_in_the_project_is_part_of_the_change() {
    let repo = Repo::with(&[("src/pay.js", "exports.pay = (c) => c;\n")]);
    repo.git(".", &["init", "-q"]);
    repo.commit(".");
    repo.write("tools/n/n.test.js", "test('new', () => {\n  log(1);\n});\n");
    repo.git("tools/n", &["init", "-q"]);
    repo.commit("tools/n");
    let (report, notes) = repo.scan(&["--diff", "HEAD"]);
    assert_eq!(found(&report), ["assertionless_test:new"], "{notes}");
}

// A tag that binds to no test was dropped without a word.
// @req(CP-74)
#[test]
fn a_tag_that_binds_to_no_test_is_named() {
    let test = "func TestZero(t *testing.T) {\n\tif Pay(0) != 0 {\n\t\tt.Fatal(\"bad\")\n\t}\n}\n";
    let config = "[project]\nname = \"pay\"\ntest_command = \"true\"\n\n[[requirements]]\nid = \"PAY-2\"\ntitle = \"pays\"\nfiles = [\"pay.go\"]\n";
    for (between, bound) in [("\n", false), ("", true)] {
        let source =
            format!("package pay\n\nimport \"testing\"\n\n// @req(PAY-2)\n{between}{test}");
        let repo = Repo::with(&[
            (
                "pay.go",
                "package pay\n\nfunc Pay(c int) int { return c }\n",
            ),
            ("pay_test.go", &source),
            ("codeproof.toml", config),
        ]);
        let (report, notes) = repo.scan(&[]);
        let tags = report["unbound_tags"].as_array().map_or(0, Vec::len);
        assert_eq!(tags, usize::from(!bound), "{report}");
        for (command, text) in [("scan", notes), ("verify", repo.run(&["verify", "."]).2)] {
            let named = text.contains("PAY-2") && text.contains("pay_test.go:5");
            assert_eq!(named, !bound, "{command}: {text}");
        }
    }
}

// An id no tag can be written for left its requirement untested, and nothing
// said why.
// @req(CP-74)
#[test]
fn the_doctor_names_an_id_that_no_tag_can_hold() {
    for (id, named) in [("PAY 2", true), ("PAY-2", false), ("pay.v2/3", false)] {
        let config = format!(
            "[project]\nname = \"pay\"\ntest_command = \"true\"\n\n[[requirements]]\nid = \"{id}\"\ntitle = \"pays\"\nfiles = [\"pay.go\"]\n"
        );
        let repo = Repo::with(&[("codeproof.toml", &config)]);
        let (_, out, _) = repo.run(&["doctor", "."]);
        let said = out.contains("No test can be tagged with") && out.contains(id);
        assert_eq!(said, named, "{id}: {out}");
    }
}

// Every test of a file copied the names of all its empty tables.
// @req(CP-74)
#[test]
fn many_empty_tables_are_read_in_linear_time() {
    let time = |n: usize| {
        let mut source = String::from("package pay\n\nimport \"testing\"\n\n");
        for i in 0..n {
            source.push_str(&format!(
                "var t{i} = []int{{}}\n\nfunc Test{i}(t *testing.T) {{\n\tfor _, x := range t{i} {{\n\t\tif x > 1 {{\n\t\t\tt.Fatal(x)\n\t\t}}\n\t}}\n}}\n"
            ));
        }
        let repo = Repo::with(&[("pay_test.go", &source)]);
        let one = || {
            let started = Instant::now();
            let (report, _) = repo.scan(&[]);
            assert_eq!(found(&report).len(), n);
            started.elapsed()
        };
        one().min(one())
    };
    let small = time(1_000).max(Duration::from_millis(50));
    let large = time(4_000);
    assert!(large < small * 12, "1000 in {small:?}, 4000 in {large:?}");
}

// `add(E e) { throw new AssertionError("not used"); }` in a test double made
// every `list.add(x)` of the repository an assertion. Found in gson.
// @req(CP-74)
#[test]
fn a_stub_that_only_throws_is_no_check() {
    cases("stubs", 12);
}
