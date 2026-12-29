//! 1.0.0-rc.6: which test a runner's result is about (CP-74, the outputs
//! part of the 1.0.0-rc.5 audit).
//!
//! The cases are in `tests/data/rc6_outputs`: small projects with what a
//! real runner printed or reported for them, so no runner is needed here.
//! Every refusal has valid work beside it that must still be credited.
//! A case is
//!
//! ```text
//! === what it is
//! ran a_test.go::TestA        what each test must be said to have done
//! no b_test.go::TestA
//! command go test ./...       the command, when it matters
//! exclude src/a.rs            `[project] exclude`
//! @@@ file a_test.go          a file of the project
//! @@@ console                 what the command prints
//! @@@ report out/junit.xml    a results file that it writes
//! ```

use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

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
                    Some((word @ ("ran" | "no" | "failed"), test)) => case.tests.push((word, test)),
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

/// The report of `verify` on a case, whose command gives what was recorded.
fn report(case: &Case) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (path, text) in &case.files {
        write(dir, path, text);
    }
    // Git prints the recorded text: no other tool is needed.
    let mut run = Vec::new();
    for (i, (path, text)) in case.reports.iter().enumerate() {
        write(dir, &format!("recorded/{i}"), &of_today(text));
        if let Some((above, _)) = path.rsplit_once('/') {
            run.push(format!("mkdir -p {above}"));
        }
        run.push(format!("git show :recorded/{i} > {path}"));
    }
    if !case.console.is_empty() {
        write(dir, "recorded/console", &case.console);
        run.push("git show :recorded/console".to_string());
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
        toml += &format!(
            "[[requirements]]\nid = \"T-{i}\"\ntitle = \"t\"\ncriticality = \"high\"\nfiles = []\ntests = [{}]\n",
            json!(test)
        );
    }
    write(dir, "codeproof.toml", &toml);
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["add", "-A", "-f"]);
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never", "verify", ".", "--format", "json"])
        .current_dir(dir)
        .env_remove("GOFLAGS")
        .output()
        .unwrap();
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
        (Some("not_tested" | "inconclusive"), Some("none")) => "no",
        (Some("failed"), _) => "failed",
        _ => panic!("unexpected: {requirement}"),
    }
}

/// Checks every case of a file, and says all that are wrong.
fn check(text: &str, least: usize) {
    let cases = cases(text);
    assert!(cases.len() >= least, "{} cases", cases.len());
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for part in cases.chunks(cases.len().div_ceil(4)) {
            let wrong = &wrong;
            s.spawn(move || {
                for case in part {
                    let report = report(case);
                    let requirements = report["requirements"].as_array().unwrap();
                    assert_eq!(requirements.len(), case.tests.len(), "{}", case.name);
                    for ((expected, test), r) in case.tests.iter().zip(requirements) {
                        if word(r) != *expected {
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

// O1, O4: as many passes as tests with the name was taken for each having
// run, but one test had them all.
// @req(CP-74)
#[test]
fn passes_are_not_counted_against_the_tests_that_share_a_name() {
    check(include_str!("data/rc6_outputs/twins.txt"), 23);
}

// O2: the pass of a test whose subtests were all skipped.
// @req(CP-74)
#[test]
fn a_test_whose_subtests_were_all_skipped_did_not_pass() {
    check(include_str!("data/rc6_outputs/subtests.txt"), 10);
}

// O3, O8: a class with the same simple name in another package or module.
// @req(CP-74)
#[test]
fn a_class_is_told_from_its_namesake_in_another_package() {
    check(include_str!("data/rc6_outputs/heirs.txt"), 22);
}

// O5, O6: the only known test with the name was not the one that ran.
// @req(CP-74)
#[test]
fn the_pass_of_a_test_that_is_not_known_is_no_other_ones() {
    check(include_str!("data/rc6_outputs/unlisted.txt"), 14);
}

// V1: a separator of jest-junit moved a pass to another suite's test.
// @req(CP-74)
#[test]
fn suites_are_compared_whatever_joins_them() {
    check(include_str!("data/rc6_outputs/suites.txt"), 9);
}

// Forms of the above that the review of the fixes found, and valid work that
// the fixes refused.
// @req(CP-74)
#[test]
fn the_forms_that_the_review_found_are_told_apart() {
    check(include_str!("data/rc6_outputs/review.txt"), 22);
}

// Matching compared every result with every package for each test: 400
// crates took more than a minute.
// @req(CP-74)
#[test]
fn many_crates_with_tests_of_one_name_are_matched_quickly() {
    let mut files = vec![(
        "Cargo.toml".to_string(),
        "[workspace]\nmembers = [\"c/*\"]\n".to_string(),
    )];
    let mut console = String::new();
    for i in 0..400 {
        files.push((
            format!("c/k{i}/Cargo.toml"),
            format!("[package]\nname = \"k{i}\"\nversion = \"0.1.0\"\n"),
        ));
        files.push((
            format!("c/k{i}/src/lib.rs"),
            "#[test]\nfn works() {\n    assert_eq!(1 + 1, 2);\n}\n".to_string(),
        ));
        if i != 7 {
            console += &format!(
                "     Running unittests src/lib.rs (target/debug/deps/k{i}-{i:016x})\n\nrunning 1 test\ntest works ... ok\n\n"
            );
        }
    }
    let run = |console: String| {
        let case = Case {
            name: "cargo: many crates",
            files: files.iter().map(|(p, t)| (p.as_str(), t.clone())).collect(),
            console,
            tests: vec![
                ("ran", "c/k3/src/lib.rs::works"),
                ("no", "c/k7/src/lib.rs::works"),
            ],
            ..Case::default()
        };
        let start = std::time::Instant::now();
        let report = report(&case);
        let took = start.elapsed();
        let said: Vec<String> = report["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| word(r).to_string())
            .collect();
        (said, took)
    };
    // To write, add and read 800 files takes most of a minute on Windows. The
    // same project with one result shows how long that is on this machine.
    let one = console.split_inclusive("ok\n\n").next().unwrap();
    let (_, files_only) = run(one.to_string());
    let (said, took) = run(console);
    assert_eq!(said, ["ran", "no"]);
    let matching = took.saturating_sub(files_only);
    assert!(
        matching.as_secs() < 60,
        "{took:?}, and {files_only:?} with one result"
    );
}

// The person has to know what to change.
// @req(CP-74)
#[test]
fn a_refused_result_says_why() {
    for (file, name, says) in [
        (
            include_str!("data/rc6_outputs/unlisted.txt"),
            "node: in an excluded file",
            "its result names another suite",
        ),
        (
            include_str!("data/rc6_outputs/twins.txt"),
            "jest: a file that two projects run",
            "Give each its own name, or use results that name the file",
        ),
        (
            include_str!("data/rc6_outputs/subtests.txt"),
            "go: each subtest skipped",
            "every subtest was skipped",
        ),
    ] {
        let cases = cases(file);
        let case = cases.iter().find(|c| c.name == name).expect(name);
        let report = report(case);
        let reasons = report["requirements"][0]["reasons"].to_string();
        assert!(reasons.contains(says), "{name}: {reasons}");
    }
}

// O7: a parameter that is a credential stood in the report in full.
// @req(CP-74)
#[test]
fn credentials_in_the_names_of_tests_are_redacted() {
    let token = |end: &str| format!("{}{}{end}", "gh", "p_A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7");
    let (one, two) = (token("r8"), token("s9"));
    let source = "import pytest\n\n@pytest.mark.parametrize('t', keys())\ndef test_a(t):\n    assert two(t) == 2\n";
    let xml = format!(
        "<testsuite name=\"pytest\"><testcase classname=\"test_a\" name=\"test_a[{one}]\"/><testcase classname=\"test_a\" name=\"test_a[{two}]\"/></testsuite>"
    );
    let console = format!("test_a.py::test_a[{one}] PASSED\ntest_a.py::test_a[{two}] PASSED\n");
    for (console, reports) in [(console, vec![]), (String::new(), vec![("r.xml", xml)])] {
        let report = report(&Case {
            name: "secret",
            tests: vec![("ran", "test_a.py::test_a")],
            files: vec![("test_a.py", source.to_string())],
            console,
            reports,
            ..Case::default()
        });
        assert_eq!(word(&report["requirements"][0]), "ran", "{report:#}");
        let text = report.to_string();
        assert!(!text.contains(&one) && !text.contains(&two), "{report:#}");
        // They are still two tests.
        let passed = report["test_run"]["observed_tests"]["passed"].as_array();
        let passed = passed.expect("a list");
        assert_eq!(passed.len(), 2, "{passed:?}");
        assert_ne!(passed[0], passed[1]);
    }
}
