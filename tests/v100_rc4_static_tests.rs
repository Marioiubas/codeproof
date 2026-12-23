//! 1.0.0-rc.4: tests that check nothing or never run, and valid tests that
//! were refused (CP-72, the static part of the 1.0.0-rc.3 audit).
//!
//! The cases are in `fixtures/static/rc4_cases.json`, by the audit's item:
//! small repositories, each scanned on its own, with every finding expected.
//! Each defect is beside controls that keep their credit. `{{KEY}}` stands
//! for a made-up token, assembled here so that no file holds one.

use codeproof::analyzer::analyze_source;
use codeproof::language::Language;
use codeproof::observed::{Observation, parse_observed_tests};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

fn scan(files: &Value) -> (i32, Value) {
    let dir = tempfile::tempdir().unwrap();
    let key = ["sk", "abcdefghijklmnopqrstuvwx1234"].join("-");
    for (path, text) in files.as_object().unwrap() {
        let p = dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text.as_str().unwrap().replace("{{KEY}}", &key)).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["scan", ".", "--format", "json", "--no-cache"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    (
        o.status.code().unwrap_or(-1),
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}")),
    )
}

fn found(report: &Value) -> Vec<String> {
    let mut all: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let file = Path::new(f["file"].as_str().unwrap());
            format!(
                "{}:{}:{}",
                f["kind"].as_str().unwrap(),
                file.file_name().unwrap().to_string_lossy(),
                f["line"]
            )
        })
        .collect();
    all.sort();
    all
}

/// Scans every case of an audit item and reports all that differ.
fn item(id: &str, at_least: usize) {
    let text = include_str!("../fixtures/static/rc4_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases = all[id].as_object().unwrap();
    assert!(cases.len() >= at_least, "{id}: {} cases", cases.len());
    let mut wrong = Vec::new();
    for (name, case) in cases {
        let (exit, report) = scan(&case["files"]);
        let expected: Vec<&str> = case["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        let got = (exit, report["test_cases_found"].as_u64(), found(&report));
        if got.0 != case["exit"] || got.1 != case["tests"].as_u64() || got.2 != expected {
            wrong.push(format!(
                "{name}: got {got:?}, expected exit {} with {} tests and {expected:?}",
                case["exit"], case["tests"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{id}:\n{}", wrong.join("\n"));
}

// @req(CP-72)
#[test]
fn a_disabled_kotlin_class_skips_its_tests_however_it_is_laid_out() {
    item("S1", 59);
}

// @req(CP-72)
#[test]
fn an_assertion_only_a_failure_reaches_checks_nothing() {
    item("S2", 74);
}

// @req(CP-72)
#[test]
fn a_test_another_definition_replaces_never_runs() {
    item("S5", 9);
}

// @req(CP-72)
#[test]
fn library_assertions_under_other_names_count() {
    item("S6", 26);
}

// @req(CP-72)
#[test]
fn a_condition_or_its_opposite_is_no_check() {
    item("S7", 12);
}

// @req(CP-72)
#[test]
fn only_a_comment_suppresses_a_finding() {
    item("S8", 9);
}

// @req(CP-72)
#[test]
fn a_private_field_or_an_attribute_is_not_a_comment() {
    item("S9", 12);
}

// @req(CP-72)
#[test]
fn a_function_named_like_a_method_lends_it_no_credit() {
    item("S10", 21);
}

// @req(CP-72)
#[test]
fn tests_that_never_run_get_no_credit() {
    item("S11", 32);
}

// @req(CP-72)
#[test]
fn syntax_newer_than_the_grammar_is_read_or_reported() {
    item("S12", 29);
}

fn case(files: &[(&str, &str)]) -> (i32, Vec<String>) {
    let files: serde_json::Map<String, Value> = files
        .iter()
        .map(|(p, t)| (p.to_string(), Value::from(*t)))
        .collect();
    let (exit, report) = scan(&Value::Object(files));
    (exit, found(&report))
}

// @req(CP-72)
#[test]
fn a_testify_suite_may_be_run_from_another_file_or_through_a_variable() {
    const SUITE: &str = "package a\n\nimport \"github.com/stretchr/testify/suite\"\n\ntype S struct { suite.Suite }\n\nfunc (s *S) TestA() {\n\ts.Equal(3, Add(1, 2))\n}\n";
    let run = |body: &str| {
        let text = format!(
            "package a\n\nimport (\n\t\"testing\"\n\n\t\"github.com/stretchr/testify/suite\"\n)\n\n{body}\n"
        );
        case(&[("s_test.go", SUITE), ("run_test.go", &text)])
    };
    let never = (1, vec!["skipped_test:s_test.go:7".to_string()]);
    assert_eq!(case(&[("s_test.go", SUITE)]), never);
    for body in [
        "func TestS(t *testing.T) { suite.Run(t, new(S)) }",
        "func TestS(t *testing.T) { suite.Run(t, &S{}) }",
        "func TestS(t *testing.T) {\n\ts := new(S)\n\tsuite.Run(t, s)\n}",
        "type All struct{ S }\n\nfunc TestS(t *testing.T) { suite.Run(t, new(All)) }",
    ] {
        assert_eq!(run(body), (0, vec![]), "{body}");
    }
    let other =
        "type Other struct{ suite.Suite }\n\nfunc TestO(t *testing.T) { suite.Run(t, new(Other)) }";
    // `TestO` runs a suite without a test: that checks nothing either.
    let empty = "assertionless_test:run_test.go:11".to_string();
    assert_eq!(run(other), (1, vec![empty, never.1[0].clone()]));
}

// What the review of the fixes found: valid tests they refused, and tests
// that check nothing which still got credit.
// @req(CP-72)
#[test]
fn a_test_is_known_by_how_it_can_fail() {
    item("review-1", 43);
}

// @req(CP-72)
#[test]
fn helpers_suites_and_guards_are_read_in_their_other_forms() {
    item("review-2", 50);
}

const STORE: &str = "package a\n\nimport (\n\t\"testing\"\n\n\t\"github.com/stretchr/testify/suite\"\n)\n\ntype S struct{ suite.Suite }\n\n// @req(REQ-1)\nfunc (s *S) TestGet() { s.Equal(1, run()) }\n\nfunc TestStore(t *testing.T) { suite.Run(t, new(S)) }\n\n// @req(REQ-2)\nfunc TestPut(t *testing.T) { if run() != 1 { t.Fatal(\"x\") } }\n";

/// A suite's method is reported below the test that runs the suite. A
/// subtest that only has a test's name says nothing about that test.
// @req(CP-72)
#[test]
fn a_testify_suite_method_is_observed_under_the_test_that_runs_it() {
    let file = analyze_source("store_test.go", Language::Go, STORE).unwrap();
    let seen = |name: &str, out: &str| {
        let test = file.tests.iter().find(|t| t.name == name).unwrap();
        parse_observed_tests(out, "", true)
            .unwrap()
            .observe_test(test)
    };
    use Observation::{Failed, Ignored, NotObserved, Passed};
    for (name, out, expected) in [
        ("TestGet", "--- PASS: TestStore/TestGet (0.00s)", Passed),
        ("TestGet", "--- FAIL: TestStore/TestGet (0.00s)", Failed),
        ("TestGet", "--- SKIP: TestStore/TestGet (0.00s)", Ignored),
        (
            "TestGet",
            "--- PASS: TestCache/TestGet (0.00s)",
            NotObserved,
        ),
        (
            "TestGet",
            "--- PASS: TestStore/a/TestGet (0.00s)",
            NotObserved,
        ),
        ("TestGet", "--- PASS: TestGet (0.00s)", NotObserved),
        ("TestPut", "--- PASS: TestPut (0.00s)", Passed),
        // It was skipped, or never compiled; another test has such a case.
        (
            "TestPut",
            "--- PASS: TestCache/TestPut (0.00s)",
            NotObserved,
        ),
        (
            "TestPut",
            "--- SKIP: TestPut (0.00s)\n--- PASS: TestCache/TestPut (0.00s)",
            Ignored,
        ),
    ] {
        assert_eq!(seen(name, out), expected, "{name}: {out}");
    }
}

/// One file of a package does not say which suites the package runs.
// @req(CP-72)
#[test]
fn a_suite_is_not_judged_from_one_file() {
    let alone = STORE.replace("suite.Run(t, new(S))", "t.Log(1)");
    let file = analyze_source("store_test.go", Language::Go, &alone).unwrap();
    assert!(file.tests.iter().all(|t| !t.skipped), "{:?}", file.findings);
    // The whole package does.
    let (_, found) = case(&[("store_test.go", &alone)]);
    assert!(
        found.iter().any(|f| f.starts_with("skipped_test")),
        "{found:?}"
    );
}
