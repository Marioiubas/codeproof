//! 1.0.0-rc.7: which test, and which subtest, a runner's result is about
//! (CP-75, the outputs part of the 1.0.0-rc.6 audit).
//!
//! The cases are in `tests/data/rc7_outputs`: small projects with what a
//! real runner printed or reported for them, so no runner is needed here.
//! Every refusal has valid work beside it that must still be credited.
//! A case is
//!
//! ```text
//! === go: what it is
//! ran a_test.go::TestA        what each test must be said to have done
//! no @A-1                     the same for the tests with this tag
//! noted @A-1                  as `ran`, and the report says what is not known
//! traced @A-2                 the suite passed and names no test
//! command go test ./...       the command, when it matters
//! exclude src/a.rs            `[project] exclude`
//! @@@ file a_test.go          a file of the project
//! @@@ console                 what the command prints
//! @@@ report out/junit.xml    a results file that it writes
//! ```

use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

#[path = "support/served.rs"]
mod served;

#[derive(Default)]
struct Case<'a> {
    name: &'a str,
    /// The word expected of each test, and the test.
    tests: Vec<(&'a str, &'a str)>,
    command: &'a str,
    exclude: Vec<&'a str>,
    files: Vec<(&'a str, String)>,
    console: String,
    reports: Vec<(&'a str, String)>,
}

fn cases(text: &str) -> Vec<Case<'_>> {
    enum To {
        Head,
        File,
        Console,
        Report,
    }
    let mut out: Vec<Case> = Vec::new();
    let mut to = To::Head;
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("=== ").filter(|n| n.contains(": ")) {
            out.push(Case {
                name,
                ..Case::default()
            });
            to = To::Head;
            continue;
        }
        let Some(case) = out.last_mut() else {
            continue;
        };
        if let Some(part) = line.strip_prefix("@@@ ") {
            let (kind, path) = part.split_once(' ').unwrap_or((part, ""));
            to = match kind {
                "file" => {
                    case.files.push((path, String::new()));
                    To::File
                }
                "report" => {
                    case.reports.push((path, String::new()));
                    To::Report
                }
                "console" => To::Console,
                _ => panic!("{line}"),
            };
            continue;
        }
        let into = match to {
            To::Head => {
                match line.split_once(' ') {
                    Some(("command", c)) => case.command = c,
                    Some(("exclude", e)) => case.exclude.push(e),
                    Some((word @ ("ran" | "noted" | "no" | "failed" | "traced"), test)) => {
                        case.tests.push((word, test));
                    }
                    // Recorded on Unix. On Windows the results could be those
                    // of a container, so nobody can tell.
                    Some(("ran-on-unix", test)) => {
                        let word = if cfg!(unix) { "ran" } else { "no" };
                        case.tests.push((word, test));
                    }
                    _ => assert!(line.is_empty(), "{line}"),
                }
                continue;
            }
            To::File => &mut case.files.last_mut().unwrap().1,
            To::Report => &mut case.reports.last_mut().unwrap().1,
            To::Console => &mut case.console,
        };
        into.push_str(line);
        into.push('\n');
    }
    out
}

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {o:?}");
}

/// The text as a runner writes it now: a report of an earlier day is stale.
fn of_today(text: &str) -> String {
    let now = jiff::Timestamp::now();
    let stamp = regex::Regex::new(r#"timestamp="20[^"]*""#).unwrap();
    let text = stamp.replace_all(text, format!("timestamp=\"{now}\""));
    let ctrf = regex::Regex::new(r#""(start|stop)": ?\d{13}\b"#).unwrap();
    let ms = now.as_millisecond();
    ctrf.replace_all(&text, format!("\"$1\": {ms}"))
        .into_owned()
}

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// The project of a case, whose command gives what was recorded with `print`.
fn project(case: &Case, print: &str) -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    for (path, text) in &case.files {
        write(dir, path, text);
    }
    let mut run = Vec::new();
    for (i, (path, text)) in case.reports.iter().enumerate() {
        write(dir, &format!("recorded/{i}"), &of_today(text));
        std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        run.push(format!("{print}recorded/{i} > {path}"));
    }
    if !case.console.is_empty() {
        write(dir, "recorded/console", &case.console);
        run.push(format!("{print}recorded/console"));
    }
    let mut command = run.join(" && ");
    if !case.command.is_empty() {
        command += &format!(" # {}", case.command);
    }
    let results: Vec<&str> = case.reports.iter().map(|(p, _)| *p).collect();
    let mut toml = format!(
        "[project]\nname = \"p\"\ntest_command = {}\nresults = {}\nexclude = {}\n",
        json!(command),
        json!(results),
        json!(case.exclude)
    );
    for (i, (_, test)) in case.tests.iter().enumerate() {
        // `@A-1` is what a tag in the source gives.
        let (id, tests) = match test.strip_prefix('@') {
            Some(id) => (id.to_string(), json!([])),
            None => (format!("T-{i}"), json!([test])),
        };
        toml += &format!(
            "[[requirements]]\nid = \"{id}\"\ntitle = \"t\"\ncriticality = \"high\"\nfiles = []\ntests = {tests}\n",
        );
    }
    write(dir, "codeproof.toml", &toml);
    project
}

/// The report of `verify` on a case. What it is about has nothing to do with
/// git, so the project is in no repository: see `support/served.rs`.
fn report(case: &Case) -> Value {
    served::verify(project(case, "cat ").path())
}

/// The same with the whole command, in a repository whose files git prints.
fn report_of_command(case: &Case) -> Value {
    let project = project(case, "git show :");
    let dir = project.path();
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["add", "-A", "-f"]);
    let mut verify = Command::new(env!("CARGO_BIN_EXE_codeproof"));
    verify
        .args(["--color", "never", "verify", ".", "--format", "json"])
        .current_dir(dir)
        .env_remove("GOFLAGS");
    let o = verify.output().unwrap();
    serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("{}: {e}: {}", case.name, String::from_utf8_lossy(&o.stderr)))
}

/// `ran` when the test was seen passing, `no` when that is not known.
fn word(requirement: &Value) -> &str {
    match (
        requirement["status"].as_str(),
        requirement["evidence_level"].as_str(),
    ) {
        (Some("verified"), Some("tested")) => "ran",
        (Some("verified"), Some("traced")) => "traced",
        (Some("not_tested" | "inconclusive"), Some("none")) => "no",
        (Some("failed"), _) => "failed",
        _ => "?",
    }
}

/// Whether the report says `expected` of a test; `noted` is `ran`, with a
/// limitation that it is not known whether the test checks anything.
fn says(requirement: &Value, expected: &str) -> bool {
    let notes = requirement["limitations"].to_string();
    match expected {
        "noted" => word(requirement) == "ran" && notes.contains("it is not known whether"),
        _ => word(requirement) == expected,
    }
}

/// Checks every case of a file, and says all that are wrong.
fn check(text: &str, least: usize) {
    let cases = cases(text);
    assert!(cases.len() >= least, "{} cases", cases.len());
    let wrong = std::sync::Mutex::new(Vec::new());
    served::hold();
    std::thread::scope(|s| {
        for part in cases.chunks(cases.len().div_ceil(4)) {
            let wrong = &wrong;
            s.spawn(move || {
                for case in part {
                    let report = report(case);
                    let requirements = report["requirements"].as_array().unwrap();
                    assert_eq!(requirements.len(), case.tests.len(), "{}", case.name);
                    for ((expected, test), r) in case.tests.iter().zip(requirements) {
                        if !says(r, expected) {
                            wrong.lock().unwrap().push(format!(
                                "{}: {test} is not `{expected}`: {:#}\n{:#}",
                                case.name, r["reasons"], report["test_run"]["observed_tests"]
                            ));
                        }
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

// The other tests of this file judge their cases by a process that judges
// many. The whole command says the same, of what is proven and of what is not.
#[test]
fn a_case_is_judged_the_same_by_the_command() {
    for text in [
        include_str!("data/rc7_outputs/go_build.txt"),
        include_str!("data/rc7_outputs/heirs.txt"),
        include_str!("data/rc7_outputs/skips.txt"),
        include_str!("data/rc7_outputs/node.txt"),
    ] {
        let all = cases(text);
        let has = |c: &Case, word: &str| c.tests.iter().any(|(w, _)| *w == word);
        let both = all.iter().find(|c| has(c, "ran") && has(c, "no"));
        let case = both.expect("a case with a test that ran and one that did not");
        let project = project(case, "cat ");
        let o = served::quiet(Command::new(env!("CARGO_BIN_EXE_codeproof")))
            .args(["--color", "never", "verify", ".", "--format", "json"])
            .current_dir(project.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        let said: Value = serde_json::from_slice(&o.stdout)
            .unwrap_or_else(|e| panic!("{}: {e}: {err}", case.name));
        let served = report(case);
        for part in ["requirements", "findings", "verdict"] {
            assert_eq!(said[part], served[part], "{}: {part}", case.name);
        }
        for ((expected, test), r) in case
            .tests
            .iter()
            .zip(said["requirements"].as_array().unwrap())
        {
            assert!(says(r, expected), "{}: {test}: {r:#}", case.name);
        }
    }
}

// O4: a file that Go never builds was taken for one that ran, and one that it builds for one that did not.
// @req(CP-75)
#[test]
fn go_files_are_built_as_go_decides() {
    check(include_str!("data/rc7_outputs/go_build.txt"), 13);
}

// O5, X1: every method of a testify suite was refused, as the entry has the same prefix.
// @req(CP-75)
#[test]
fn the_methods_of_a_testify_suite_are_their_own_tests() {
    check(include_str!("data/rc7_outputs/testify.txt"), 13);
}

// O7: a helper was taken for an assertion by its name.
// @req(CP-75)
#[test]
fn a_helper_that_only_logs_asserts_nothing() {
    check(include_str!("data/rc7_outputs/subtests.txt"), 5);
}

// T1: a tag on one subtest was verified by the pass of the test around it.
// @req(CP-75)
#[test]
fn a_tag_on_a_subtest_is_about_that_subtest() {
    check(include_str!("data/rc7_outputs/focus.txt"), 65);
}

// O12: a result that shares its line with what the test printed was lost.
// @req(CP-75)
#[test]
fn a_result_is_found_behind_what_a_test_printed() {
    check(include_str!("data/rc7_outputs/lines.txt"), 6);
}

// O1: the pass of an heir went to a test of the same name in another class, and the base had none.
// @req(CP-75)
#[test]
fn an_inherited_test_is_told_from_a_namesake() {
    check(include_str!("data/rc7_outputs/heirs.txt"), 32);
}

// O2: the unnamed cases of one Gradle task were taken for those of a class that did not run.
// @req(CP-75)
#[test]
fn unnamed_cases_are_of_the_class_that_ran() {
    check(include_str!("data/rc7_outputs/cases.txt"), 6);
}

// O3: a title that a file computes was not looked for, so another file had its pass.
// @req(CP-75)
#[test]
fn a_computed_title_can_be_that_of_another_file() {
    check(include_str!("data/rc7_outputs/titles.txt"), 15);
}

// O1, O6: suites that share a title were not told apart by the class that jest-junit names.
// @req(CP-75)
#[test]
fn a_suite_is_told_from_one_with_the_same_titles() {
    check(include_str!("data/rc7_outputs/contracts.txt"), 17);
}

// O9: a package of a monorepo writes paths that are its own, and both packages were refused.
// @req(CP-75)
#[test]
fn a_results_file_of_a_package_is_about_that_package() {
    check(include_str!("data/rc7_outputs/packages.txt"), 4);
}

// O11: titles that RSpec computes and examples that groups share were never found.
// @req(CP-75)
#[test]
fn computed_and_shared_examples_of_rspec_are_found() {
    check(include_str!("data/rc7_outputs/rspec.txt"), 5);
}

// O13: a test that is still to be done was a failure, or a pass, by the format of the results.
// @req(CP-75)
#[test]
fn a_test_that_is_still_to_be_done_did_not_pass() {
    check(include_str!("data/rc7_outputs/todo.txt"), 4);
}

// T3: a suite that said which test it skipped still verified it.
// @req(CP-75)
#[test]
fn a_plain_output_that_shows_a_skip_is_believed() {
    check(include_str!("data/rc7_outputs/skips.txt"), 24);
}

// A subtest whose checks are in a local function, in a function value or in
// a table row was refused as if it checked nothing.
// @req(CP-75)
#[test]
fn a_check_in_a_local_function_counts() {
    check(include_str!("data/rc7_outputs/checks.txt"), 8);
}

// Any `x.Run(…)` or `x.test(…)` above which a tag stood was taken for a
// subtest, and the tag was refused as no such subtest was reported.
// @req(CP-75)
#[test]
fn only_a_subtest_is_taken_for_one() {
    check(include_str!("data/rc7_outputs/handles.txt"), 5);
}

// Which string of a table row names the subtest was a guess, so that a row
// that was skipped had the result of another one.
// @req(CP-75)
#[test]
fn a_table_row_is_known_by_the_field_that_names_it() {
    check(include_str!("data/rc7_outputs/rows.txt"), 14);
}

// In node's JUnit report a `describe` was taken for a test with subtests of
// the same name, which had not run.
// @req(CP-75)
#[test]
fn a_describe_is_not_a_test_of_its_name() {
    check(include_str!("data/rc7_outputs/suites.txt"), 4);
}

// One skip can stand for all tests of a class or a module, and only as many
// tests as skips were doubted.
// @req(CP-75)
#[test]
fn a_skip_of_a_class_or_module_covers_its_tests() {
    check(include_str!("data/rc7_outputs/groups.txt"), 11);
}

// A title from a function, from `join` or by `test` under another name was
// not seen, and any data file of the project was held against a test.
// @req(CP-75)
#[test]
fn a_title_is_followed_to_where_it_is_made() {
    check(include_str!("data/rc7_outputs/made_titles.txt"), 9);
}

// A test of an abstract base that is skipped there and runs in a class that
// inherits it was refused, and one that a mixin overrides was credited.
// @req(CP-75)
#[test]
fn an_inherited_test_is_the_one_that_python_runs() {
    check(include_str!("data/rc7_outputs/bases.txt"), 7);
}

// A build tag that is set where the command does not show it (a sourced
// file, `GOENV`) made a test that the runner reported count as not built.
// @req(CP-75)
#[test]
fn a_result_shows_that_a_go_file_was_built() {
    check(include_str!("data/rc7_outputs/flags.txt"), 5);
}

// Surefire writes the name that a class is displayed by and NUnit its
// arguments: neither was found. The cases of a `@ParameterizedClass` were
// counted as those of several tests.
// @req(CP-75)
#[test]
fn a_class_is_found_by_the_name_that_its_report_has() {
    check(include_str!("data/rc7_outputs/classes.txt"), 8);
}

fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (
        o.status.success(),
        text(&o.stdout) + "\n" + &text(&o.stderr),
    )
}

const GO_TEST: &str = "package a\n\nimport \"testing\"\n\nfunc TestA(t *testing.T) {\n\tif Two() != 2 {\n\t\tt.Fatal(\"no\")\n\t}\n}\n";

fn go_case(name: &'static str) -> Case<'static> {
    Case {
        name,
        tests: vec![("ran", "a_test.go::TestA")],
        files: vec![
            ("go.mod", "module m\n\ngo 1.24\n".to_string()),
            ("a_test.go", GO_TEST.to_string()),
        ],
        console: "=== RUN   TestA\n--- PASS: TestA (0.00s)\nPASS\nok  \tm\t0.002s\n".to_string(),
        ..Case::default()
    }
}

// The suspected item: `check-proof` refuses a report with a field that its
// digest does not cover, and `compare` and `render` showed it as evidence.
// @req(CP-75)
#[test]
fn compare_and_render_refuse_a_report_with_an_added_field() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let good = report_of_command(&go_case("field"));
    write(dir, "good.json", &good.to_string());
    for (at, name) in [("", "note"), ("/requirements/0", "approved_by")] {
        let mut bad = good.clone();
        bad.pointer_mut(at).unwrap()[name] = json!("reviewed by hand");
        write(dir, "bad.json", &bad.to_string());
        for args in [
            &["compare", "good.json", "bad.json"][..],
            &["compare", "bad.json", "good.json"],
            &["render", "--from", "bad.json"],
        ] {
            let (ok, text) = run(dir, args);
            assert!(!ok && text.contains(name), "{args:?}: {text}");
        }
    }
    for args in [
        &["compare", "good.json", "good.json"][..],
        &["render", "--from", "good.json"],
    ] {
        let (ok, text) = run(dir, args);
        assert!(ok, "{args:?}: {text}");
    }
}

// O8: tests that nobody mapped, and coverage, can go without a word.
// @req(CP-75)
#[test]
fn a_comparison_tells_of_fewer_tests_and_of_lower_coverage() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/compat/0.39.0/verification-report.json");
    let text = std::fs::read_to_string(file).unwrap();
    let with = |tests: u64, lines: u64| {
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v["test_cases_found"] = json!(tests);
        v["runtime_evidence"] = json!({"source_format": "lcov", "report_path": "lcov.info",
            "attribution": "aggregate_only", "files_covered": 1, "total_lines_instrumented": 100,
            "total_lines_executed": lines, "line_coverage_pct": lines as f64,
            "total_branches_instrumented": 0, "total_branches_executed": 0,
            "branch_coverage_pct": null, "files": []});
        serde_json::from_value(v).unwrap()
    };
    let notes = |was: (u64, u64), is: (u64, u64)| {
        let diff = codeproof::compare::compare_reports(&with(was.0, was.1), &with(is.0, is.1));
        assert!(!diff.has_regressions, "{was:?} {is:?}");
        diff.notes.join("\n")
    };
    assert!(notes((9, 80), (4, 80)).contains("9 tests were found before and 4 now"));
    assert!(notes((9, 80), (9, 41)).contains("line coverage was 80.0% and is now 41.0%"));
    // Control: the same, and more.
    assert_eq!(notes((9, 80), (9, 80)), "");
    assert_eq!(notes((9, 80), (12, 90)), "");
}

// O10: a credential in the title of a test was redacted in the results, and
// stood in full in the tests of the requirement and in a finding.
// @req(CP-75)
#[test]
fn a_credential_in_a_title_is_redacted_wherever_the_test_is_named() {
    let token = format!("{}{}", "gh", "p_A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    let source = format!(
        "import {{ test }} from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport {{ two }} from \"./a.js\";\n\n// @req(X-1)\ntest(\"accepts {token}\", () => {{ assert.equal(two(), 2); }});\n\n// @req(X-1)\ntest(\"refuses {token}\", () => {{ two(); }});\n\n// @req(Y-1)\ntest(\"plain\", () => {{ assert.equal(two(), 2); }});\n"
    );
    let report = report_of_command(&Case {
        name: "secret",
        tests: vec![("no", "@X-1"), ("ran", "@Y-1")],
        files: vec![
            ("a.js", "export const two = () => 2;\n".to_string()),
            ("a.test.js", source),
        ],
        console: format!(
            "TAP version 13\n# Subtest: accepts {token}\nok 1 - accepts {token}\n# Subtest: refuses {token}\nok 2 - refuses {token}\n# Subtest: plain\nok 3 - plain\n1..3\n"
        ),
        ..Case::default()
    });
    let text = report.to_string();
    assert!(!text.contains(&token), "{report:#}");
    assert!(text.contains("accepts"), "{report:#}");
    assert_eq!(word(&report["requirements"][1]), "ran", "{report:#}");
}

// O14: the help named an older version of the schema.
// @req(CP-75)
#[test]
fn the_help_of_evidence_names_the_schema_it_writes() {
    let dir = tempfile::tempdir().unwrap();
    let (_, help) = run(dir.path(), &["evidence", "--help"]);
    let version = codeproof::accept::ACCEPTANCE_SCHEMA_VERSION;
    let version = version.strip_suffix(".0").unwrap_or(version);
    assert!(help.contains(&format!("schema {version}")), "{help}");
}

// A subtest with subtests of its own is a suite in node's JUnit report, too: it was taken for a test of its name that never ran.
// @req(CP-75)
#[test]
fn a_subtest_is_not_the_test_of_its_name() {
    check(include_str!("data/rc7_outputs/nested.txt"), 11);
}

// A template of another file refused every title that begins with its one word, whatever the loop around it gives.
// @req(CP-75)
#[test]
fn a_loop_gives_a_title_only_the_values_it_has() {
    check(include_str!("data/rc7_outputs/lists.txt"), 10);
}

// A tagged subtest that never ran was verified when its name has a quote, a bracket or a dash, or when the subtest around it was skipped.
// @req(CP-75)
#[test]
fn a_name_with_signs_is_missed_like_any_other() {
    check(include_str!("data/rc7_outputs/siblings.txt"), 14);
}

// A subtest with subtests of its own did not run, and its own check did not count when they were skipped.
// @req(CP-75)
#[test]
fn a_subtest_with_subtests_ran_with_them() {
    check(include_str!("data/rc7_outputs/inner.txt"), 12);
}

// In node's JUnit file a test was never observed when a list above it, another file or a helper gives the names of its subtests.
// @req(CP-75)
#[test]
fn subtests_can_have_their_names_from_outside_the_test() {
    check(include_str!("data/rc7_outputs/above.txt"), 10);
}

// A skipped test was verified by a subtest of its name, node's tests were refused beside `pytest -v`, and a printed JUnit document counted for Python.
// @req(CP-75)
#[test]
fn a_result_counts_for_its_own_runner_and_place() {
    check(include_str!("data/rc7_outputs/apart.txt"), 21);
}

// `should return ${x}` over an imported list refused every title that begins so.
// @req(CP-75)
#[test]
fn a_title_is_not_told_by_words_that_any_has() {
    check(include_str!("data/rc7_outputs/imported.txt"), 5);
}

// A helper was not followed to the helpers that it calls, so its check was not found.
// @req(CP-75)
#[test]
fn a_check_is_found_behind_several_helpers() {
    check(include_str!("data/rc7_outputs/chains.txt"), 7);
}

// Any string of a table row was taken for the name of its subtest, and a constant or a text before the name for none.
// @req(CP-75)
#[test]
fn the_name_of_a_row_is_proof_only_when_it_is_the_rows() {
    check(include_str!("data/rc7_outputs/names.txt"), 13);
}

// The skips of doctests were counted as those of tests, and those of a class that has its tests from another were not seen.
// @req(CP-75)
#[test]
fn a_skip_is_that_of_the_tests_it_can_be_about() {
    check(include_str!("data/rc7_outputs/counts.txt"), 9);
}

// The default output of Node 24 names what was skipped, and a requirement on such a test was verified all the same.
// @req(CP-75)
#[test]
fn a_skip_that_node_prints_is_seen() {
    check(include_str!("data/rc7_outputs/node.txt"), 38);
}

// The person has to know which subtest it is, and what to change.
// @req(CP-75)
#[test]
fn a_refused_subtest_is_named() {
    let text = include_str!("data/rc7_outputs/focus.txt");
    let cases = cases(text);
    for (name, says) in [
        (
            "go: a tag above a subtest that was skipped",
            "`refund` that the tag is about did not run",
        ),
        ("go: a subtest that only logs", "no check was found in"),
        (
            "python: subTest of unittest, by pytest -rA",
            "Use an output that names subtests",
        ),
        (
            "go: a subtest that only logs",
            "Assert in the subtest or in a helper that it calls, or put the tag above the test",
        ),
    ] {
        let case = cases.iter().find(|c| c.name == name).expect(name);
        let reasons = report_of_command(case)["requirements"][1]["reasons"].to_string();
        assert!(reasons.contains(says), "{name}: {reasons}");
    }
}

/// How long `verify` takes on a project of `n` parts.
fn took(n: usize, case: impl Fn(usize) -> Case<'static>) -> f64 {
    let case = case(n);
    let start = std::time::Instant::now();
    let report = report(&case);
    let took = start.elapsed().as_secs_f64();
    for ((expected, test), r) in case
        .tests
        .iter()
        .zip(report["requirements"].as_array().unwrap())
    {
        assert!(
            says(r, expected),
            "{}: {test} is not `{expected}`: {}",
            case.name,
            r["reasons"]
        );
    }
    took
}

/// Eight times the parts take less than 16 times as long: about eight is what
/// they need, and sixty-four when it is squared. Another process can take the
/// processor from one run: the best of up to three counts.
fn stays_linear(case: impl Fn(usize) -> Case<'static>) {
    let (mut few, mut many) = (f64::MAX, f64::MAX);
    for _ in 0..3 {
        few = few.min(took(300, &case));
        many = many.min(took(2400, &case));
        eprintln!("{}: {few:.2} s for 300, {many:.2} s for 2400", case(1).name);
        if many < 16.0 * few.max(0.25) {
            return;
        }
    }
    panic!("{}: {few} {many}", case(1).name);
}

// What reads subtests, computed titles and skips goes over each file and
// each result once.
// @req(CP-75)
#[test]
fn many_subtests_titles_and_skips_are_read_in_linear_time() {
    let subtests = |n: usize| {
        let mut source =
            "package a\n\nimport \"testing\"\n\nfunc TestA(t *testing.T) {\n".to_string();
        let mut console = "=== RUN   TestA\n".to_string();
        let mut lines = String::new();
        for i in 0..n {
            source += &format!(
                "\t// @req(X-{i})\n\tt.Run(\"n{i}\", func(t *testing.T) {{\n\t\tif Two() != 2 {{\n\t\t\tt.Fatal(\"no\")\n\t\t}}\n\t}})\n\n"
            );
            console += &format!("=== RUN   TestA/n{i}\n");
            let word = if i == 1 { "SKIP" } else { "PASS" };
            lines += &format!("    --- {word}: TestA/n{i} (0.00s)\n");
        }
        Case {
            name: "subtests",
            tests: vec![("ran", "@X-0"), ("no", "@X-1")],
            files: vec![
                ("go.mod", "module m\n\ngo 1.24\n".to_string()),
                ("a_test.go", source + "}\n"),
            ],
            console: console + "--- PASS: TestA (0.00s)\n" + &lines + "PASS\nok  \tm\t0.002s\n",
            ..Case::default()
        }
    };
    let titles = |n: usize| {
        let head = "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { two } from \"./a.js\";\n\n";
        let (mut one, mut other) = (head.to_string(), head.to_string());
        let mut console = "TAP version 13\n".to_string();
        for i in 0..n {
            one += &format!("test(\"case {i} works\", () => {{ assert.equal(two(), 2); }});\n");
            other += &format!(
                "for (const w of words{i}) test(`part {i} ${{w}} holds`, () => {{ assert.equal(two(), 2); }});\n"
            );
            console += &format!("ok {} - case {i} works\n", i + 1);
        }
        other += "for (const w of [\"works\"]) test(`case 1 ${w}`, () => { assert.equal(two(), 2); });\n";
        Case {
            name: "titles",
            tests: vec![
                ("ran", "a.test.js::case 0 works"),
                ("no", "a.test.js::case 1 works"),
            ],
            files: vec![
                ("a.js", "export const two = () => 2;\n".to_string()),
                ("a.test.js", one),
                ("b.test.js", other),
            ],
            console: console + &format!("1..{n}\n"),
            ..Case::default()
        }
    };
    // Each helper calls the next, and the last checks nothing.
    let chain = |n: usize| {
        let mut helpers = String::new();
        let mut source = "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { two } from \"./a.js\";\nimport * as all from \"./helpers.js\";\n\ntest(\"all\", async (t) => {\n  assert.equal(two(), 2);\n".to_string();
        let mut console = "TAP version 13\n# Subtest: all\n".to_string();
        for i in 0..n {
            helpers += &format!(
                "export function step{i}(n) {{ return step{}(n); }}\n",
                i + 1
            );
            source += &format!(
                "  // @req(X-{i})\n  await t.test(\"n{i}\", () => {{ all.step{i}(1); }});\n"
            );
            console += &format!("    # Subtest: n{i}\n    ok {} - n{i}\n", i + 1);
        }
        helpers += &format!("export function step{n}(n) {{ return n; }}\n");
        let last: &str = Box::leak(format!("@X-{}", n - 1).into_boxed_str());
        Case {
            name: "chain",
            // Past the most that are looked into, it is not known.
            tests: vec![("noted", "@X-0"), ("no", last)],
            files: vec![
                ("a.js", "export const two = () => 2;\n".to_string()),
                ("helpers.js", helpers),
                ("a.test.js", source + "});\n"),
            ],
            console: console + &format!("    1..{n}\nok 1 - all\n1..1\n"),
            ..Case::default()
        }
    };
    // One loop over many values, and many over a list of their own.
    let lists = |n: usize| {
        let head = "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { two } from \"./a.js\";\n\n";
        let (mut one, mut rows, mut loops) = (head.to_string(), String::new(), String::new());
        let mut console = "TAP version 13\n".to_string();
        for i in 0..n {
            one += &format!("test(\"gives {i} times\", () => {{ assert.equal(two(), 2); }});\n");
            rows += &format!("  {{ name: \"{}\", n: {i} }},\n", i + 1);
            loops += &format!(
                "for (const w of [\"x{i}\"]) test(`gives ${{w}}`, () => {{ assert.equal(two(), 2); }});\n"
            );
            console += &format!("ok {} - gives {i} times\n", i + 1);
        }
        let other = format!(
            "{head}const rows = [\n{rows}];\nfor (const row of rows) test(`gives ${{row.name}} times`, () => {{ assert.equal(two(), 2); }});\n{loops}"
        );
        Case {
            name: "lists",
            tests: vec![
                ("ran", "a.test.js::gives 0 times"),
                ("no", "a.test.js::gives 1 times"),
            ],
            files: vec![
                ("a.js", "export const two = () => 2;\n".to_string()),
                ("a.test.js", one),
                ("b.test.js", other),
            ],
            console: console + &format!("1..{n}\n"),
            ..Case::default()
        }
    };
    // Each class has a test from the first one.
    let heirs = |n: usize| {
        let mut source = "import unittest\n\nfrom a import two\n\n\nclass Test0:\n    # @req(X-0)\n    def test_0(self):\n        self.assertEqual(two(), 2)\n\n\n".to_string();
        let mut console = String::new();
        for i in 1..n {
            source += &format!(
                "class Test{i}(Test0, unittest.TestCase):\n    # @req(X-{i})\n    def test_{i}(self):\n        self.assertEqual(two(), 2)\n\n\n"
            );
            console += &format!("setUpClass (test_a.Test{i}) ... skipped 'no'\n");
        }
        Case {
            name: "heirs",
            tests: vec![("no", "@X-0"), ("no", "@X-1")],
            files: vec![
                ("a.py", "def two():\n    return 2\n".to_string()),
                ("test_a.py", source),
            ],
            console: console
                + &format!(
                    "test_z (test_z.TestZ.test_z) ... ok\n\n---\nRan {n} tests in 0.1s\n\nOK (skipped={n})\n"
                ),
            ..Case::default()
        }
    };
    let skips = |n: usize| {
        let mut source = "import unittest\n\nfrom a import two\n\n\n".to_string();
        let mut console = String::new();
        for i in 0..n {
            source += &format!(
                "class TestN{i}(unittest.TestCase):\n    def setUp(self):\n        if two() == 3:\n            self.skipTest(\"no\")\n\n    # @req(X-{i})\n    def test_n(self):\n        self.assertEqual(two(), 2)\n\n\n"
            );
            let said = if i == 1 { "skipped 'no'" } else { "ok" };
            console += &format!("test_n (test_a.TestN{i}.test_n) ... {said}\n");
        }
        Case {
            name: "skips",
            tests: vec![("ran", "@X-0"), ("no", "@X-1")],
            files: vec![
                ("a.py", "def two():\n    return 2\n".to_string()),
                ("test_a.py", source),
            ],
            console: console + &format!("\n---\nRan {n} tests in 0.1s\n\nOK (skipped=1)\n"),
            ..Case::default()
        }
    };
    // node's `spec` lines: suites with a test that ran and one that did not.
    let spec = |n: usize| {
        let mut source = "import { test, describe } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { two } from \"./a.js\";\n\n".to_string();
        let mut console = String::new();
        for i in 0..n {
            source += &format!(
                "describe(\"s{i}\", () => {{\n  test(\"ran\", () => {{ assert.equal(two(), 2); }});\n  // @req(X-{i})\n  test(\"n{i}\", (t) => {{ if (off) return t.skip(); assert.equal(two(), 2); }});\n}});\n"
            );
            let last = if i == 0 {
                "✔ n0 (0.1ms)".to_string()
            } else {
                format!("﹣ n{i} (0.1ms) # no db")
            };
            console += &format!("▶ s{i}\n  ✔ ran (0.1ms)\n  {last}\n✔ s{i} (0.1ms)\n");
        }
        console += &format!(
            "ℹ tests {}\nℹ suites {n}\nℹ skipped {}\nℹ duration_ms 1\n",
            2 * n,
            n - 1
        );
        Case {
            name: "spec",
            tests: vec![("traced", "@X-0"), ("no", "@X-1")],
            files: vec![
                ("a.js", "export const two = () => 2;\n".to_string()),
                ("a.test.js", source),
            ],
            console,
            ..Case::default()
        }
    };
    let all: [&dyn Fn(usize) -> Case<'static>; 7] =
        [&subtests, &titles, &chain, &lists, &heirs, &spec, &skips];
    for case in all {
        stays_linear(case);
    }
}

// A title that is made of titles that are made of titles grew until there
// was no memory left; which tests can skip was read again for each test; and
// every tag had its own copy of all subtests of its test.
// @req(CP-75)
#[test]
fn what_is_computed_from_the_source_stays_small() {
    let doubled = |n: usize| {
        let mut source = "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { two } from \"./a.js\";\n\n".to_string();
        source += &format!("const a0 = \"{}\";\n", "x".repeat(n));
        for i in 1..5 {
            let parts = vec![format!("a{}", i - 1); 99].join(" + ");
            source += &format!("const a{i} = {parts};\n");
        }
        source += "test(\"adds\", () => { assert.equal(two(), 2); });\n";
        source += "for (const b of [a4]) test(b, () => { assert.equal(two(), 2); });\n";
        source += "test(a4, () => { assert.equal(two(), 2); });\n";
        Case {
            name: "titles of titles",
            tests: vec![("ran", "a.test.js::adds")],
            files: vec![
                ("a.js", "export const two = () => 2;\n".to_string()),
                ("a.test.js", source),
            ],
            console: "TAP version 13\nok 1 - adds\n1..1\n".to_string(),
            ..Case::default()
        }
    };
    let skips = |n: usize| {
        let mut source = "import os\n\nimport pytest\n\nfrom a import two\n".to_string();
        for i in 0..n {
            source += &format!(
                "\n\n# @req(X-{i})\ndef test_{i}():\n    if not os.environ.get(\"DB\"):\n        pytest.skip(\"no\")\n    assert two() == 2\n"
            );
        }
        Case {
            name: "tests that can skip",
            tests: vec![("traced", "@X-0"), ("traced", "test_a.py::test_1")],
            files: vec![
                ("a.py", "def two():\n    return 2\n".to_string()),
                ("test_a.py", source),
            ],
            console: format!("{} passed, 1 skipped in 0.10s\n", n - 1),
            ..Case::default()
        }
    };
    let many_of_one = |n: usize| {
        let mut console = "=== RUN   TestA\n--- PASS: TestA (0.00s)\n".to_string();
        for i in 0..n {
            console += &format!("    --- PASS: TestA/case_{i} (0.00s)\n");
        }
        Case {
            name: "one tag, many subtests",
            tests: vec![("ran", "@X-1")],
            files: vec![
                ("go.mod", "module m\n\ngo 1.24\n".to_string()),
                (
                    "a_test.go",
                    format!(
                        "package a\n\nimport \"testing\"\n\nfunc TestA(t *testing.T) {{\n\tfor i := range {n} {{\n\t\t// @req(X-1)\n\t\tt.Run(name(i), func(t *testing.T) {{\n\t\t\tif Two() != 2 {{\n\t\t\t\tt.Fatal(\"no\")\n\t\t\t}}\n\t\t}})\n\t}}\n}}\n"
                    ),
                ),
            ],
            console: console + "PASS\nok  \tm\t0.002s\n",
            ..Case::default()
        }
    };
    let groups = |n: usize| {
        let mut source = "import os\nimport unittest\n\nfrom a import two\n".to_string();
        for i in 0..n {
            source += &format!(
                "\n\nclass TestN{i}(unittest.TestCase):\n    @classmethod\n    def setUpClass(cls):\n        if os.environ.get(\"NO\"):\n            raise unittest.SkipTest(\"no\")\n\n    # @req(X-{i})\n    def test_n(self):\n        self.assertEqual(two(), 2)\n"
            );
        }
        Case {
            name: "groups that can skip",
            tests: vec![("traced", "@X-0")],
            files: vec![
                ("a.py", "def two():\n    return 2\n".to_string()),
                ("test_a.py", source),
            ],
            console: format!("Ran {n} tests in 0.1s\n\nOK (skipped=1)\n"),
            ..Case::default()
        }
    };
    let heirs = |n: usize| {
        let mut source = "from a import two\n".to_string();
        let mut console = String::new();
        for i in 0..n {
            source += &format!(
                "\n\nclass TestBase{i}:\n    __test__ = False\n\n    # @req(X-{i})\n    def test_n(self):\n        assert two() == 2\n\n\nclass TestN{i}(TestBase{i}):\n    __test__ = True\n"
            );
            console += &format!("test_a.py::TestN{i}::test_n PASSED\n");
        }
        Case {
            name: "classes that inherit",
            tests: vec![("ran", "@X-0"), ("ran", "@X-1")],
            files: vec![
                ("a.py", "def two():\n    return 2\n".to_string()),
                ("test_a.py", source),
            ],
            console: console + &format!("===== {n} passed in 0.10s =====\n"),
            ..Case::default()
        }
    };
    let all: [&dyn Fn(usize) -> Case<'static>; 5] =
        [&doubled, &skips, &many_of_one, &groups, &heirs];
    for case in all {
        stays_linear(case);
    }
}

// Lists above the tests and in other files, subtests known only by their own
// subtests, and those in a skipped one are looked up, not searched for.
// @req(CP-75)
#[test]
fn what_is_around_a_subtest_is_found_in_linear_time() {
    const HEAD: &str = "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { two } from \"./a.js\";\nimport { all } from \"./all.js\";\nimport { run } from \"./run.js\";\n\n";
    let files = |source: String| {
        vec![
            ("a.js", "export const two = () => 2;\n".to_string()),
            ("all.js", "export const all = [\"a\", \"b\"];\n".to_string()),
            (
                "run.js",
                "export async function run(t, rows, f) {\n  for (const r of rows) await t.test(r.title, () => f(r));\n}\n"
                    .to_string(),
            ),
            ("a.test.js", source),
        ]
    };
    let document = |suites: String| {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuites>\n{suites}<!-- tests 1 -->\n<!-- duration_ms 1.5 -->\n</testsuites>\n"
        )
    };
    let one = |test: &str, name: &str, file: &str| {
        format!(
            "<testsuite name=\"{test}\" disabled=\"0\"><testcase name=\"{name}\" classname=\"{test}\" file=\"/p/{file}\"/></testsuite>\n"
        )
    };
    let above = |n: usize| {
        let (mut source, mut suites) = (HEAD.to_string(), String::new());
        for i in 0..n {
            source += &format!(
                "const rows{i} = [\"x{i}\"];\n// @req(X-{i})\ntest(\"n{i}\", async (t) => {{\n  for (const r of rows{i}) await t.test(r, () => {{ assert.equal(two(), 2); }});\n  for (const r of all) await t.test(`${{r}} of {i}`, () => {{ assert.equal(two(), 2); }});\n}});\n"
            );
            suites += &one(&format!("n{i}"), &format!("x{i}"), "a.test.js");
        }
        Case {
            name: "lists above",
            tests: vec![("traced", "@X-0"), ("traced", "@X-1")],
            files: files(source),
            console: document(suites),
            ..Case::default()
        }
    };
    let helper = |n: usize| {
        let (mut source, mut suites) = (HEAD.to_string(), String::new());
        for i in 0..n {
            source += &format!(
                "// @req(X-{i})\ntest(\"n{i}\", async (t) => {{\n  await run(t, [{{ title: \"x{i}\" }}], () => {{ assert.equal(two(), 2); }});\n}});\n"
            );
            suites += &one(&format!("n{i}"), &format!("x{i}"), "run.js");
        }
        Case {
            name: "a helper",
            tests: vec![("traced", "@X-0"), ("traced", "@X-1")],
            files: files(source),
            console: document(suites),
            ..Case::default()
        }
    };
    let inner = |n: usize| {
        let mut source = format!("{HEAD}test(\"all\", async (t) => {{\n");
        let mut suites = one("z", "y", "z.test.js") + "<testsuite name=\"all\" disabled=\"0\">\n";
        for i in 0..n {
            source += &format!(
                "  // @req(X-{i})\n  await t.test(\"can't {i}\", async (t) => {{\n    assert.equal(two(), 2);\n    await t.test(\"in\", {{ skip: off }}, () => {{ assert.equal(two(), 2); }});\n  }});\n"
            );
            if i != 1 {
                suites += &format!(
                    "<testsuite name=\"can&apos;t {i}\" disabled=\"0\"><testcase name=\"in\" classname=\"all.can&apos;t {i}\" file=\"/p/a.test.js\"><skipped/></testcase></testsuite>\n"
                );
            }
        }
        Case {
            name: "subtests of subtests",
            tests: vec![("traced", "@X-0"), ("no", "@X-1")],
            files: files(source + "});\n"),
            console: document(suites + "</testsuite>\n"),
            ..Case::default()
        }
    };
    let skipped = |n: usize| {
        let mut source = format!(
            "{HEAD}test(\"all\", async (t) => {{\n  // @req(Y-1)\n  await t.test(\"near\", () => {{ assert.equal(two(), 2); }});\n  await t.test(\"far\", async (t) => {{\n    if (off) return t.skip();\n"
        );
        for i in 0..n {
            source += &format!(
                "    // @req(X-{i})\n    await t.test(\"n{i}\", () => {{ assert.equal(two(), 2); }});\n"
            );
        }
        Case {
            name: "in a skipped subtest",
            tests: vec![("ran", "@Y-1"), ("no", "@X-0"), ("no", "@X-1")],
            // Without the helper, whose subtests can have any title.
            files: files(source + "  });\n});\n")
                .into_iter()
                .filter(|(path, _)| *path != "run.js")
                .collect(),
            console: "TAP version 13\n# Subtest: all\n    # Subtest: near\n    ok 1 - near\n    # Subtest: far\n    ok 2 - far # SKIP\n    1..2\nok 1 - all\n1..1\n".to_string(),
            ..Case::default()
        }
    };
    let groups = |n: usize| {
        let mut source = format!("{HEAD}// @req(X-0)\ntest(\"all\", async (t) => {{\n");
        let mut suites = String::from("<testsuite name=\"all\" disabled=\"0\">\n");
        for i in 0..n {
            source += &format!(
                "  await t.test(\"g{i}\", async (t) => {{\n    assert.equal(two(), 2);\n    await t.test(\"db\", {{ skip: !process.env.DB }}, () => {{ assert.equal(two(), 2); }});\n  }});\n"
            );
            suites += &format!(
                "<testsuite name=\"g{i}\" disabled=\"0\"><testcase name=\"db\" classname=\"all.g{i}\" file=\"/p/a.test.js\"><skipped type=\"skipped\"/></testcase></testsuite>\n"
            );
        }
        Case {
            name: "groups that assert themselves",
            tests: vec![("traced", "@X-0")],
            files: files(source + "});\n"),
            console: document(suites + "</testsuite>\n"),
            ..Case::default()
        }
    };
    let all: [&dyn Fn(usize) -> Case<'static>; 5] = [&above, &helper, &inner, &skipped, &groups];
    for case in all {
        stays_linear(case);
    }
}

// A group of subtests was credited with the assertion of a skipped one in it, as a computed name can be any. It is no evidence at all now.
// @req(CP-75)
#[test]
fn a_group_whose_subtests_were_skipped_asserts_in_its_own_body() {
    check(include_str!("data/rc7_outputs/tables.txt"), 9);
}

// Beside a runner that names its tests, a JavaScript test that no output named was verified.
// @req(CP-75)
#[test]
fn a_test_that_node_does_not_list_did_not_run() {
    check(include_str!("data/rc7_outputs/unlisted.txt"), 12);
}

// Node's JUnit does not show that a test with subtests is a `todo` or was skipped in the end: it was taken to have passed.
// @req(CP-75)
#[test]
fn a_test_known_by_its_subtests_can_have_been_skipped() {
    check(include_str!("data/rc7_outputs/sums.txt"), 30);
}

// A subtest that passed did not run, it was said, when its name has a line break or a tab, or is empty.
// @req(CP-75)
#[test]
fn a_name_that_reporters_write_differently_is_not_told() {
    check(include_str!("data/rc7_outputs/signs.txt"), 10);
}

// A test that failed after `t.skip()`, which Node lists with both and lets pass, was verified, and so was one whose only subtest unittest had skipped.
// @req(CP-75)
#[test]
fn what_goes_on_after_a_skip_is_skipped() {
    check(include_str!("data/rc7_outputs/after_skip.txt"), 7);
}

// Beside a runner that names its tests, what node lists was evidence, also where the name is that of another test.
// It is `traced` there, as it is without the other runner.
// @req(CP-75)
#[test]
fn what_node_lists_beside_another_runner_is_no_evidence() {
    check(include_str!("data/rc7_outputs/mixed.txt"), 5);
}

// A test that a JUnit file of node has only as the suite of its subtests was verified when its skip was taken for that of a suite.
// @req(CP-75)
#[test]
fn a_suite_in_a_results_file_does_not_show_that_its_test_passed() {
    check(include_str!("data/rc7_outputs/as_suite.txt"), 11);
}

// A test whose subtests were all skipped was verified by an assertion in a subtest that did not run.
// @req(CP-75)
#[test]
fn an_assertion_in_a_group_of_skipped_subtests_is_no_evidence() {
    check(include_str!("data/rc7_outputs/asserts.txt"), 5);
}

// The pass of an heir was given to a class that has the name of the one it extends, and a skip to a file of the same name in another package.
// @req(CP-75)
#[test]
fn a_result_is_not_that_of_a_namesake() {
    check(include_str!("data/rc7_outputs/namesakes.txt"), 7);
}
