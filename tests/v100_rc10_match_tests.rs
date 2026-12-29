//! 1.0.0-rc.10: what the results say of skips (CP-76, findings O1, O3, O4,
//! O6, O7 and T5 of the 1.0.0-rc.9 audit).
//!
//! The cases are in `tests/data/rc10_match`: small projects with what a runner
//! printed or reported for them, so no runner is needed here. Go, Gradle,
//! Maven, node, pytest and cargo were run for theirs; those of Vitest, Jest,
//! Mocha, .NET, RSpec and gotestsum are written by hand after their formats.
//! The format is that of `tests/v100_rc7_outputs_tests.rs`. Those whose name
//! has `control` are valid work, which must stay credited.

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
    /// What the reasons of the tests that are not credited say.
    why: &'a str,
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
        if let Some(name) = line.strip_prefix("=== ").filter(|n| {
            // gotestsum has `=== SKIP: pay TestAdd`.
            n.contains(": ") && !n.starts_with("SKIP")
        }) {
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
                    Some(("why", text)) => case.why = text,
                    Some((word @ ("ran" | "no" | "failed" | "traced" | "noted"), test)) => {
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

/// What `verify` prints, and how many seconds all its threads have worked:
/// other tests run at the same time.
#[cfg(unix)]
fn output(mut verify: Command) -> (Vec<u8>, f64) {
    use std::io::Read;
    #[allow(clippy::zombie_processes, reason = "`wait4` below waits for it")]
    let mut child = verify.stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut out = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    let pid = child.id() as libc::pid_t;
    // SAFETY: nobody else waits for this child, and zeros are a valid value.
    let mut used: libc::rusage = unsafe { std::mem::zeroed() };
    let ended = unsafe { libc::wait4(pid, std::ptr::null_mut(), 0, &mut used) };
    assert_eq!(ended, pid);
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    (out, seconds(used.ru_utime) + seconds(used.ru_stime))
}

#[cfg(not(unix))]
fn output(mut verify: Command) -> (Vec<u8>, f64) {
    let start = std::time::Instant::now();
    let out = verify.output().unwrap().stdout;
    (out, start.elapsed().as_secs_f64())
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
        run.push(format!("{print}recorded/{i} > '{path}'"));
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
        "[project]\nname = \"p\"\ntest_command = {}\nresults = {}\n",
        json!(command),
        json!(results)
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

/// The report of the whole command, and how long that took.
fn judged(case: &Case) -> (Value, f64) {
    let project = project(case, "cat ");
    let mut verify = served::quiet(Command::new(env!("CARGO_BIN_EXE_codeproof")));
    verify
        .args(["--color", "never", "verify", ".", "--format", "json"])
        .current_dir(project.path());
    let (out, took) = output(verify);
    let report = serde_json::from_slice(&out);
    (
        report.unwrap_or_else(|e| panic!("{}: {e}", case.name)),
        took,
    )
}

/// `ran` when the test was seen passing, `no` when that is not known. When the
/// exit code is the evidence, `noted` with a remark that the test can have been
/// skipped, and `traced` without one.
fn word(requirement: &Value) -> &str {
    let notes = requirement["limitations"].to_string();
    let noted = notes.contains("its output does not tell whether");
    match (
        requirement["status"].as_str(),
        requirement["evidence_level"].as_str(),
    ) {
        (Some("verified"), Some("tested")) => "ran",
        (Some("verified"), Some("traced")) if noted => "noted",
        (Some("verified"), Some("traced")) => "traced",
        (Some("not_tested" | "inconclusive"), Some("none")) => "no",
        (Some("failed"), _) => "failed",
        _ => "?",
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
                        let told = *expected != "no" || r["reasons"].to_string().contains(case.why);
                        if word(r) != *expected || !told {
                            wrong.lock().unwrap().push(format!(
                                "{}: {test} is not `{expected}` {}: {:#}\n{:#}",
                                case.name,
                                case.why,
                                r["reasons"],
                                report["test_run"]["observed_tests"]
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

// O4: a pass of a case or of another test that has the name of a skipped one
// in the same suite was taken for its own: a value, a title from a loop or a
// function's name are not in the source as a title.
// @req(CP-77)
#[test]
fn a_name_with_a_skip_and_a_pass_in_one_run_credits_nobody() {
    check(include_str!("data/rc10_match/both.txt"), 40);
}

// O1: a test that the output names as skipped was credited by the exit code,
// and so was one that a count of skips must be about.
// @req(CP-77)
#[test]
fn a_skip_that_the_output_names_or_counts_is_not_credited_by_the_exit_code() {
    check(include_str!("data/rc10_match/outputs.txt"), 32);
}

// T5: a tag on a row was verified although the results name that row, by its
// values, as skipped, or the row is marked as skipped in the source.
// @req(CP-77)
#[test]
fn a_tag_on_a_row_is_about_that_row() {
    check(include_str!("data/rc10_match/rows.txt"), 20);
}

// O6: repeated and inherited parameterized tests were refused, and a method
// beside one of its name with parameters. The report has no name for them, but
// it shows that all of them ran.
// @req(CP-77)
#[test]
fn cases_without_a_name_are_credited_when_all_of_them_ran() {
    check(include_str!("data/rc10_match/cases.txt"), 8);
}

// O3: results that were not read, or read by chance: behind what a test
// prints, of `#[ignore]` tests that ran, of a mixin, with a letter as a
// number, and of two crates that have the same test.
// @req(CP-77)
#[test]
fn valid_results_in_other_shapes_are_read() {
    check(include_str!("data/rc10_match/shapes.txt"), 8);
}

// The review of O1, O3 and T5: valid work was refused for the skip of another
// test, project, browser, framework or row, and for how a line was cut in two.
// Each control stands beside the case that it must be told from.
// @req(CP-77)
#[test]
fn a_skip_is_held_against_no_other_test_run_or_row() {
    check(include_str!("data/rc10_match/review.txt"), 55);
}

// A skip left every test without a remark: a count when some other test has a
// mark in the source, a class that Maven gives a line, a name that is there in
// each run, or a pass of another package. And a row was taken as run for the
// mark of a row that ran, or that is no code.
// @req(CP-77)
#[test]
fn an_output_that_shows_a_skip_says_so_of_each_test_that_it_can_be() {
    check(include_str!("data/rc10_match/notes.txt"), 64);
}

// Of an output that is cut, only events behind other events are results: the
// line of `go test -v` before one that a test printed can be in the part that
// is left out.
// @req(CP-77)
#[test]
fn an_event_behind_the_cut_of_another_output_is_no_result() {
    let test = |name| {
        format!(
            "func {name}(t *testing.T) {{\n\tif Add(1, 2) != 3 {{\n\t\tt.Fatal(\"no\")\n\t}}\n}}\n"
        )
    };
    let test = format!(
        "package pay\n\nimport \"testing\"\n\n{}{}",
        test("TestAdd"),
        test("TestSub")
    );
    let event = |action| {
        format!(
            "{{\"Action\":\"{action}\",\"Package\":\"example.org/pay\",\"Test\":\"TestAdd\"}}\n"
        )
    };
    let said = format!(
        "{}=== RUN   TestSub\n{}{}{}--- PASS: TestSub (0.00s)\nPASS\nok  \texample.org/pay\t0.01s\n",
        "a line of a build\n".repeat(40_000),
        "a line of a log\n".repeat(50_000),
        event("run"),
        event("pass"),
    );
    let report = report_of_command(&Case {
        name: "noise",
        tests: vec![("traced", "TestAdd"), ("traced", "TestSub")],
        command: "go test -v ./...",
        files: vec![
            ("go.mod", "module example.org/pay\n\ngo 1.24\n".into()),
            (
                "pay.go",
                "package pay\n\nfunc Add(a, b int) int { return a + b }\n".into(),
            ),
            ("pay_test.go", test),
        ],
        console: said,
        ..Case::default()
    });
    for r in report["requirements"].as_array().unwrap() {
        assert_ne!(word(r), "ran", "{:#}", r);
    }
}

// The events of `go test -json` for some thousand tests are more than what is
// kept of an output: every test was said not to be known.
// @req(CP-77)
#[test]
fn only_the_tests_of_the_part_that_is_left_out_are_not_known() {
    let mut test = "package pay\n\nimport \"testing\"\n\n".to_string();
    let mut said = String::new();
    for i in 0..4000 {
        let tag = match i {
            0 | 2000 | 3998 | 3999 => format!("// @req(T-{i})\n"),
            _ => String::new(),
        };
        test += &format!(
            "{tag}func TestAdd{i}(t *testing.T) {{\n\tif Add(1, 2) != 3 {{\n\t\tt.Fatal(\"no\")\n\t}}\n}}\n"
        );
        let did = if i == 3998 { "skip" } else { "pass" };
        for action in ["run", "output", did] {
            let output = match action {
                "output" => format!(
                    ",\"Output\":\"=== RUN   TestAdd{i} {}\\n\"",
                    "x".repeat(200)
                ),
                _ => String::new(),
            };
            said += &format!(
                "{{\"Action\":\"{action}\",\"Package\":\"example.org/pay\",\"Test\":\"TestAdd{i}\"{output}}}\n"
            );
        }
    }
    said += "{\"Action\":\"pass\",\"Package\":\"example.org/pay\",\"Elapsed\":0.1}\n";
    assert!(said.len() > 3 << 19);
    let report = report_of_command(&Case {
        name: "cut",
        tests: vec![
            ("ran", "@T-0"),
            ("no", "@T-2000"),
            ("no", "@T-3998"),
            ("ran", "@T-3999"),
        ],
        command: "go test -json ./...",
        files: vec![
            ("go.mod", "module example.org/pay\n\ngo 1.24\n".into()),
            (
                "pay.go",
                "package pay\n\nfunc Add(a, b int) int { return a + b }\n".into(),
            ),
            ("pay_test.go", test),
        ],
        console: said,
        ..Case::default()
    });
    let of: Vec<&str> = report["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .map(word)
        .collect();
    assert_eq!(
        of,
        ["ran", "no", "no", "ran"],
        "{:#}",
        report["requirements"]
    );
    let why = report["requirements"][1]["reasons"].to_string();
    assert!(why.contains("a part in its middle is left out"), "{why}");
}

/// Eight times the parts take less than 16 times as long: see `stays_linear`
/// in `tests/v100_rc7_outputs_tests.rs`. The whole command is measured.
fn stays_linear(case: impl Fn(usize) -> Case<'static>) {
    let (small, large) = (case(300), case(2400));
    let (mut few, mut many) = (f64::MAX, f64::MAX);
    for _ in 0..3 {
        for (case, best) in [(&small, &mut few), (&large, &mut many)] {
            let (report, took) = judged(case);
            *best = best.min(took);
            for ((expected, _), r) in case
                .tests
                .iter()
                .zip(report["requirements"].as_array().unwrap())
            {
                assert_eq!(word(r), *expected, "{}: {:#}", case.name, r["reasons"]);
            }
        }
        eprintln!("{}: {few:.2} s for 300, {many:.2} s for 2400", small.name);
        if many < 16.0 * few.max(0.02) {
            return;
        }
    }
    panic!("{}: {few} {many}", small.name);
}

// Each result, each line of an output and each row of a table is looked at
// once.
// @req(CP-77)
#[test]
fn skips_and_rows_are_read_in_linear_time() {
    // One suite in which each name has a skip and a pass.
    stays_linear(|n| {
        let mut test =
            "import { it, expect } from 'vitest';\nimport { add } from './pay';\n".to_string();
        let mut said = String::new();
        for i in 0..n {
            let tag = if i == 0 { "// @req(T-0)\n" } else { "" };
            test += &format!(
                "{tag}it('adds {i}', (ctx) => {{ if (add(1, i) == 0) ctx.skip(); expect(add(1, 2)).toBe(3); }});\n"
            );
            for skip in ["<skipped/>", ""] {
                said += &format!(
                    "<testcase classname=\"a.test.ts\" name=\"adds {i}\">{skip}</testcase>\n"
                );
            }
        }
        Case {
            name: "both",
            tests: vec![("no", "@T-0")],
            files: vec![
                (
                    "pay.ts",
                    "export const add = (a: number, b: number) => a + b;\n".into(),
                ),
                ("a.test.ts", test),
            ],
            reports: vec![(
                "o.xml",
                format!(
                    "<testsuites><testsuite name=\"a.test.ts\">\n{said}</testsuite></testsuites>\n"
                ),
            )],
            ..Case::default()
        }
    });
    // An output that names each test, and events of `go test -json`.
    for json in [false, true] {
        stays_linear(|n| {
            let mut test = "package pay\n\nimport (\n\t\"os\"\n\t\"testing\"\n)\n\n".to_string();
            let mut said = String::new();
            for i in 0..n {
                let tag = if i < 2 {
                    format!("// @req(T-{i})\n")
                } else {
                    String::new()
                };
                test += &format!(
                    "{tag}func TestRefund{i}(t *testing.T) {{\n\tif os.Getenv(\"DB\") == \"\" {{\n\t\tt.Skip(\"db\")\n\t}}\n\tif Add(1, 2) != 3 {{\n\t\tt.Fatal(\"no\")\n\t}}\n}}\n"
                );
                let (one, two) = if i % 2 == 0 {
                    ("PASS", "pass")
                } else {
                    ("SKIP", "skip")
                };
                if json {
                    for action in ["run", two] {
                        said += &format!(
                            "{{\"Action\":\"{action}\",\"Package\":\"example.org/pay\",\"Test\":\"TestRefund{i}\"}}\n"
                        );
                    }
                } else {
                    said += &format!("{one} . TestRefund{i} (0.00s)\n");
                }
            }
            said += &if json {
                "{\"Action\":\"pass\",\"Package\":\"example.org/pay\",\"Elapsed\":0.1}\n"
                    .to_string()
            } else {
                format!("PASS .\n\nDONE {n} tests, {} skipped in 0.210s\n", n / 2)
            };
            Case {
                name: if json { "events" } else { "lines" },
                tests: vec![
                    (if json { "ran" } else { "traced" }, "@T-0"),
                    ("no", "@T-1"),
                ],
                command: "go test ./...",
                files: vec![
                    ("go.mod", "module example.org/pay\n\ngo 1.24\n".into()),
                    (
                        "pay.go",
                        "package pay\n\nfunc Add(a, b int) int { return a + b }\n".into(),
                    ),
                    ("pay_test.go", test),
                ],
                console: said,
                ..Case::default()
            }
        });
    }
    // A table with a tag on one or each row, and results that name every row.
    for each in [false, true] {
        stays_linear(|n| {
            let mut rows = String::new();
            let mut said = String::new();
            for i in 0..n {
                let tag = match i {
                    1 => "    // @req(T-0)\n".to_string(),
                    _ if each => format!("    // @req(X-{i})\n"),
                    _ => String::new(),
                };
                rows += &format!("{tag}    [InlineData({i}, {})]\n", i * 2);
                let skip = if i == 0 { "<skipped/>" } else { "" };
                said += &format!(
                    "<testcase classname=\"Pay.PayTests\" name=\"Doubles(n: {i}, w: {})\">{skip}</testcase>\n",
                    i * 2
                );
            }
            Case {
            name: if each { "tagged rows" } else { "rows" },
            tests: vec![("ran", "@T-0")],
            files: vec![
                ("Pay.cs", "namespace Pay;\npublic static class Calc { public static int Twice(int n) => n * 2; }\n".into()),
                ("PayTests.cs", format!("using Xunit;\nnamespace Pay;\npublic class PayTests {{\n    [Theory]\n{rows}    public void Doubles(int n, int w) {{ Assert.Equal(w, Calc.Twice(n)); }}\n}}\n")),
            ],
            reports: vec![("o.xml", format!("<testsuites><testsuite name=\"Pay.PayTests\">\n{said}</testsuite></testsuites>\n"))],
            ..Case::default()
        }
        });
    }
    // Classes with repeated tests that the report does not name.
    stays_linear(|n| {
        let mut files = vec![(
            "src/main/java/a/Calc.java",
            "package a;\npublic class Calc { public static int add(int a, int b) { return a + b; } }\n".to_string(),
        )];
        let mut said = String::new();
        let mut classes = String::new();
        for i in 0..n {
            let tag = if i == 0 { "  // @req(T-0)\n" } else { "" };
            classes += &format!(
                "  @Nested class C{i} {{\n{tag}  @RepeatedTest(2) void adds() {{ assertEquals(3, Calc.add(1, 2)); }}\n  }}\n"
            );
            said += &format!(
                "<testsuite name=\"a.PayTest$C{i}\" tests=\"2\"><testcase name=\"repetition 1 of 2\" classname=\"a.PayTest$C{i}\"/><testcase name=\"repetition 2 of 2\" classname=\"a.PayTest$C{i}\"/></testsuite>\n"
            );
        }
        files.push(("src/test/java/a/PayTest.java", format!("package a;\nimport org.junit.jupiter.api.*;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nclass PayTest {{\n{classes}}}\n")));
        Case {
            name: "repetitions",
            tests: vec![("ran", "@T-0")],
            files,
            reports: vec![("o.xml", format!("<testsuites>\n{said}</testsuites>\n"))],
            ..Case::default()
        }
    });
    // What tests print before their results, and mixins.
    stays_linear(|n| {
        let mut test = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n".to_string();
        let mut said = format!(
            "     Running unittests src/lib.rs (target/debug/deps/pay-0123456789abcdef)\n\nrunning {n} tests\n"
        );
        for i in 0..n {
            let tag = if i == 0 { "    // @req(T-0)\n" } else { "" };
            test += &format!(
                "{tag}    #[test]\n    fn adds_{i}() {{\n        print!(\"x\");\n        assert_eq!(add(1, 2), 3);\n    }}\n"
            );
            said += &format!("xtest tests::adds_{i} ... ok\n");
        }
        said += &format!(
            "\ntest result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
        );
        Case {
            name: "printed",
            tests: vec![("ran", "@T-0")],
            command: "cargo test -- --nocapture",
            files: vec![
                (
                    "Cargo.toml",
                    "[package]\nname = \"pay\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".into(),
                ),
                ("src/lib.rs", test + "}\n"),
            ],
            console: said,
            ..Case::default()
        }
    });
    stays_linear(|n| {
        let mut base = "from pay import add\n\n\n".to_string();
        let mut test = "from contracts import *\n\n\n".to_string();
        let mut said =
            "============================= test session starts ==============================\n"
                .to_string();
        for i in 0..n {
            let tag = if i == 0 { "    # @req(T-0)\n" } else { "" };
            base += &format!(
                "class Contract{i}:\n{tag}    def test_adds(self):\n        assert add(1, 2) == 3\n\n\n"
            );
            test += &format!("class TestPay{i}(Contract{i}):\n    pass\n\n\n");
            said += &format!("test_pay.py::TestPay{i}::test_adds PASSED [ 50%]\n");
        }
        Case {
            name: "mixins",
            tests: vec![("ran", "@T-0")],
            command: "pytest -v",
            files: vec![
                ("pay.py", "def add(a, b):\n    return a + b\n".into()),
                ("contracts.py", base),
                ("test_pay.py", test),
            ],
            console: said
                + &format!(
                    "============================== {n} passed in 0.01s ===============================\n"
                ),
            ..Case::default()
        }
    });
}

// What is looked up for each skip: the fixtures of pytest, the classes of
// Maven, and the marked rows of a table.
// @req(CP-77)
#[test]
fn the_places_of_skips_are_read_in_linear_time() {
    stays_linear(|n| {
        let mut test = "import pytest\nfrom pay import add\n\n@pytest.fixture(params=[1, 2])\ndef f0(request):\n    return 1\n\n".to_string();
        for i in 1..n {
            test += &format!("@pytest.fixture\ndef f{i}(f{}):\n    return 1\n\n", i - 1);
        }
        let mut line = test.lines().count();
        let mut said = String::new();
        for i in 0..n {
            test += &format!(
                "def test_{i}():\n    if add({i}, 0) < 0:\n        pytest.skip('x')\n    assert add(1, 2) == 3\n\n"
            );
            said += &format!("SKIPPED [1] test_pay.py:{}: x\n", line + 3);
            line += 5;
        }
        Case {
            name: "fixtures",
            tests: vec![("no", "test_1")],
            command: "pytest -q -rs",
            files: vec![
                ("pay.py", "def add(a, b):\n    return a + b\n".into()),
                ("test_pay.py", test),
            ],
            console: said + &format!("{n} skipped in 0.01s\n"),
            ..Case::default()
        }
    });
    stays_linear(|n| {
        let mut test = "package a;\nimport org.junit.jupiter.api.*;\n".to_string();
        let mut said = String::new();
        for i in 0..n {
            test += &format!(
                "class A{i}Test {{ @Test void t{i}() {{ Assertions.assertEquals(3, Calc.add(1, 2)); }} }}\n"
            );
            said += &format!(
                "[INFO] Running a.A{i}Test\n[WARNING] Tests run: 1, Failures: 0, Errors: 0, Skipped: {}, Time elapsed: 0.1 s -- in a.A{i}Test\n",
                i % 2
            );
        }
        Case {
            name: "classes",
            tests: vec![("traced", "t0"), ("no", "t1")],
            command: "mvn test",
            files: vec![
                (
                    "src/main/java/a/Calc.java",
                    "package a;\npublic class Calc { public static int add(int a, int b) { return a + b; } }\n".into(),
                ),
                ("src/test/java/a/PayTest.java", test),
            ],
            console: said
                + &format!(
                    "[INFO] Results:\n[WARNING] Tests run: {n}, Failures: 0, Errors: 0, Skipped: {}\n",
                    n / 2
                ),
            ..Case::default()
        }
    });
    stays_linear(|n| {
        let (mut rows, mut said) = (String::new(), String::new());
        for i in 0..n {
            let tag = if i == 0 {
                "T-0".into()
            } else {
                format!("X-{i}")
            };
            rows += &format!(
                "    [InlineData({i}.50, Skip = \"no\")]\n    // @req({tag})\n    [InlineData({i}.250)]\n"
            );
            said += &format!(
                "<testcase classname=\"Pay.PayTests\" name=\"Halves(n: {i}.5)\"><skipped/></testcase>\n<testcase classname=\"Pay.PayTests\" name=\"Halves(n: {i}.25)\"></testcase>\n"
            );
        }
        Case {
            name: "marked rows",
            tests: vec![("ran", "@T-0")],
            files: vec![
                ("Pay.cs", "namespace Pay;\npublic static class Calc { public static double Same(double n) => n; }\n".into()),
                ("PayTests.cs", format!("using Xunit;\nnamespace Pay;\npublic class PayTests {{\n    [Theory]\n{rows}    public void Halves(double n) {{ Assert.Equal(n, Calc.Same(n)); }}\n}}\n")),
            ],
            reports: vec![("o.xml", format!("<testsuites><testsuite name=\"Pay.PayTests\">\n{said}</testsuite></testsuites>\n"))],
            ..Case::default()
        }
    });
}

// A tag at one row of a test's data was fulfilled by the other rows when the
// source says that this one is skipped.
// @req(CP-77)
#[test]
fn a_tag_at_a_row_that_the_source_skips_is_not_fulfilled() {
    let tagged = |path: &'static str, source: &str| {
        let case = Case {
            files: vec![(path, source.to_string())],
            console: "done\n".to_string(),
            tests: vec![("", "@PAY-02")],
            ..Case::default()
        };
        let report = report(&case);
        let requirement = &report["requirements"][0];
        let refused = "that the tag is about is marked as skipped";
        match word(requirement) {
            "no" if requirement["reasons"].to_string().contains(refused) => false,
            "traced" => true,
            _ => panic!("{source}: {requirement:#}"),
        }
    };
    let csharp = [
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = null)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4)]\n  [InlineData(3, 6, Skip = \"later\")]",
            true,
        ),
        // A reason that only begins like `null`.
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = nullReason)]",
            false,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = falseAlarm)]",
            false,
        ),
        // Above all of them it is about the test.
        (
            "// @req(PAY-02)\n  [Theory]\n  [InlineData(2, 4, Skip = \"later\")]\n  [InlineData(1, 2)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = \"later\")]",
            false,
        ),
        (
            "[InlineData(1, 2)]\n  [InlineData(2, 4, Skip = \"later\")] // @req(PAY-02)",
            false,
        ),
        (
            "[TestCase(1, 2)]\n  // @req(PAY-02)\n  [TestCase(2, 4, Ignore = \"later\")]",
            false,
        ),
        (
            "[TestCase(1, 2)]\n  // @req(PAY-02)\n  [TestCase(2, 4, Explicit = true)]",
            false,
        ),
        (
            "[DataRow(1, 2)]\n  // @req(PAY-02)\n  [DataRow(2, 4, IgnoreMessage = \"later\")]",
            false,
        ),
        // One of the rows there runs.
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = \"later\"), InlineData(3, 6)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = \"later\")] [InlineData(3, 6)]",
            true,
        ),
        (
            "[InlineData(1, 2)]\n  // @req(PAY-02)\n  [InlineData(2, 4, Skip = \"later\"), InlineData(3, 6, Skip = \"later\")]",
            false,
        ),
        (
            "[TestCase(1, 2)]\n  // @req(PAY-02)\n  [TestCase(2, 4, Ignore = \"later\", Until = \"2020-01-31\")]",
            true,
        ),
        (
            "[TestCase(1, 2)]\n  // @req(PAY-02)\n  [TestCase(2, 4, Ignore = \"later\", Until = \"2999-01-31 12:00:00Z\")]",
            false,
        ),
    ];
    for (rows, want) in csharp {
        let head = match () {
            _ if rows.contains("[Theory]") => "",
            _ if rows.contains("InlineData") => "[Theory]\n  ",
            _ if rows.contains("DataRow") => "[DataTestMethod]\n  ",
            _ => "",
        };
        let source = format!(
            "using Xunit;\npublic class ShopTests {{\n  {head}{rows}\n  public void Doubles(int n, int want) {{ Assert.Equal(want, Shop.Price(n)); }}\n}}\n"
        );
        assert_eq!(tagged("tests/ShopTests.cs", &source), want, "{rows}");
    }
    let rust = [
        ("=> 4 ; \"two\"", true),
        ("=> 4 ; \"x => ignore\"", true),
        ("=> ignore 4 ; \"two\"", false),
        ("=> ignore[\"later\"] 4", false),
        ("=> inconclusive 4", false),
    ];
    for (gives, want) in rust {
        let source = format!(
            "#[test_case(1 => 2 ; \"one\")]\n// @req(PAY-02)\n#[test_case(2 {gives})]\nfn doubles(n: u32) -> u32 {{ price(n) }}\n"
        );
        assert_eq!(tagged("tests/a.rs", &source), want, "{gives}");
    }
}

// A tagged row that Gradle names without its test, `[2] "2", "4"`, was credited
// when it was skipped; so was one of a `[TestMethod]`, and one that stands for
// a source of rows. Rows that all have a condition were taken as skipped, and
// so was one with a mark in a comment, or that the results show to have run.
// @req(CP-77)
#[test]
fn a_tagged_row_has_the_result_that_names_its_values() {
    check(include_str!("data/rc10_match/joint.txt"), 61);
}

// The cases that Gradle reports without their test are looked at for each test
// and each row of a class.
// @req(CP-77)
#[test]
fn cases_without_a_test_are_read_in_linear_time() {
    for one in [false, true] {
        stays_linear(|n| {
            let method = |i: usize, rows: &str| {
                format!(
                    "  @ParameterizedTest\n  @CsvSource({{\n{rows}  }})\n  void t{i}(int n, int w) {{ Assertions.assertEquals(w, Calc.twice(n)); }}\n"
                )
            };
            let (mut test, mut rows, mut said) = (String::new(), String::new(), String::new());
            for i in 0..n {
                let row = format!("    // @req(T-{i})\n    \"{i}, {}\",\n", i * 2);
                match one {
                    true => rows += &row,
                    false => test += &method(i, &format!("    \"-1, -2\",\n{row}")),
                }
                let skip = if i == 1 { "<skipped/>" } else { "" };
                let first = if one {
                    ""
                } else {
                    "<testcase classname=\"a.PayTest\" name=\"[1] -1, -2\"/>\n"
                };
                said += &format!(
                    "{first}<testcase classname=\"a.PayTest\" name=\"[{}] {i}, {}\">{skip}</testcase>\n",
                    if one { i + 1 } else { 2 },
                    i * 2
                );
            }
            if one {
                test = method(0, &rows);
            }
            Case {
                name: if one { "one table" } else { "tables" },
                tests: vec![("ran", "@T-0"), ("no", "@T-1")],
                files: vec![
                    (
                        "src/main/java/a/Calc.java",
                        "package a;\npublic class Calc { public static int twice(int n) { return n * 2; } }\n".into(),
                    ),
                    (
                        "src/test/java/a/PayTest.java",
                        format!("package a;\nimport org.junit.jupiter.api.*;\nclass PayTest {{\n{test}}}\n"),
                    ),
                ],
                reports: vec![(
                    "o.xml",
                    format!("<testsuites><testsuite name=\"a.PayTest\">\n{said}</testsuite></testsuites>\n"),
                )],
                ..Case::default()
            }
        });
    }
}
