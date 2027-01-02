//! 1.0.0-rc.11: what a runner says of the tests that it ran (CP-78, findings
//! O1, O3, O4, O6, O7, O8 and T5 of the 1.0.0-rc.10 audit).
//!
//! The cases are in `tests/data/rc11_match`, in the format of
//! `tests/v100_rc10_match_tests.rs`. Those that say `recorded` are what
//! pytest, unittest, Django, Minitest, cargo (also with rstest and test_case),
//! go, node, bun, Maven and Gradle printed for the project of
//! the case. All others are written by hand after the formats: Vitest, Jest,
//! Mocha, AVA, Jasmine, Karma, Deno, nextest, .NET and RSpec were not there to
//! be run. `␛`, `␏`, `␍` and `␇` stand for the control characters. Those whose
//! name has `control` are valid work, which must stay as it was. The cases of
//! `outside.txt` are of a repository with several members, `in` one of them;
//! `{top}` is where it is.

use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

#[path = "support/served.rs"]
mod served;

#[derive(Default)]
struct Case<'a> {
    name: &'a str,
    /// The member of the repository that is verified.
    member: &'a str,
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
                    Some(("in", member)) => case.member = member,
                    Some((
                        word @ ("ran" | "ran-on-unix" | "no" | "failed" | "traced" | "noted"
                        | "open"),
                        test,
                    )) => {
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
        for c in line.chars() {
            into.push(match c {
                '␛' => '\u{1b}',
                '␏' => '\u{f}',
                '␍' => '\r',
                '␇' => '\u{7}',
                c => c,
            });
        }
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
/// skipped, and `traced` without one. `open` when it was seen passing, and not
/// whether the row of its tag did.
fn word(requirement: &Value) -> &str {
    let notes = requirement["limitations"].to_string();
    let noted = notes.contains("its output does not tell whether");
    match (
        requirement["status"].as_str(),
        requirement["evidence_level"].as_str(),
    ) {
        (Some("verified"), Some("tested"))
            if notes.contains("they do not tell whether the row") =>
        {
            "open"
        }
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

// O3: each reader removed the colours that it knew by itself, and some none: a
// skip in colour was credited, and `cargo test -- --color=always` had no
// result at all.
// @req(CP-78)
#[test]
fn output_in_colour_says_what_it_says_without() {
    check(include_str!("data/rc11_match/colours.txt"), 18);
}

/// The text as a runner writes it to a terminal, each line in one of the ways
/// that they have. The lines of a document or of events have no colour.
fn coloured(text: &str) -> String {
    use regex::Regex;
    let words = Regex::new(
        r"\b(?:\d+ )?(?:PASSED|FAILED|SKIPPED|XFAIL|XPASS|PASS|FAIL|SKIP|ok|ignored|passed|failed|skipped|passing|pending|deselected)\b|[✓✔↓﹣✖×○]",
    )
    .unwrap();
    let path = Regex::new(r"\S*/\S+\.(?:py|js|ts|rs|go|rb|java|cs)\b").unwrap();
    let line = |(i, l): (usize, &str)| {
        let start = l.trim_start();
        if start.is_empty() || start.starts_with(['{', '<']) {
            return l.to_string();
        }
        let indent = &l[..l.len() - start.len()];
        match i % 5 {
            // pytest.
            0 => {
                let l = words.replace_all(l, "\u{1b}[32m\u{1b}[1m$0\u{1b}[0m\u{1b}[32m");
                format!("{l}\u{1b}[0m")
            }
            // libtest, for two kinds of terminal.
            1 => {
                let l = words.replace_all(l, "\u{1b}[38;5;9m$0\u{1b}(B\u{1b}[m");
                l.into_owned()
            }
            2 => format!("{indent}\u{1b}[33m{start}\u{1b}[m\u{f}"),
            // Links, and lines that are cleared to their end.
            3 => {
                let link = "\u{1b}]8;;file:///w/$0\u{1b}\\$0\u{1b}]8;;\u{7}";
                format!("{}\u{1b}[K\r", path.replace_all(l, link))
            }
            _ => format!("\u{1b}[0m{l}\u{1b}[39m\u{1b}[49m"),
        }
    };
    let lines: Vec<String> = text.split('\n').enumerate().map(line).collect();
    lines.join("\n")
}

// O3: what is known of a run must not depend on its colours. This holds for
// the outputs of all runners that the tests have; `CODEPROOF_ALL_CASES=1`
// takes each case and not one of seven.
// @req(CP-78)
#[test]
fn each_recorded_output_is_judged_the_same_in_colour() {
    let of = [
        "rc6_outputs",
        "rc7_outputs",
        "rc9_match",
        "rc10_match",
        "rc11_match",
    ];
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let mut files: Vec<_> = of
        .iter()
        .flat_map(|dir| std::fs::read_dir(data.join(dir)).unwrap())
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .collect();
    files.sort();
    let read = |p| std::fs::read_to_string(p).unwrap().replace("\r\n", "\n");
    // The older ones have a line for what the project leaves out.
    let line = |l: &&str| !l.starts_with("exclude ");
    let text = |p| read(p).split_inclusive('\n').filter(line).collect();
    let texts: Vec<String> = files.iter().map(text).collect();
    let all = texts.iter().flat_map(|t| cases(t));
    let all: Vec<Case> = all
        .filter(|c| !c.console.is_empty() && !c.tests.is_empty())
        .filter(|c| !c.console.contains('\u{1b}'))
        .collect();
    assert!(all.len() > 700, "{}", all.len());
    let every = std::env::var_os("CODEPROOF_ALL_CASES").map_or(7, |_| 1);
    let some: Vec<Case> = all.into_iter().step_by(every).collect();
    let judged = |case: &Case| {
        let r = report(case);
        let of = |q: &Value| {
            ["id", "status", "evidence_level", "reasons", "limitations"].map(|k| q[k].clone())
        };
        let requirements = r["requirements"].as_array().unwrap().iter().map(of);
        (r["verdict"].clone(), requirements.collect::<Vec<_>>())
    };
    served::hold();
    std::thread::scope(|s| {
        for part in some.chunks(some.len().div_ceil(4)) {
            s.spawn(move || {
                for case in part {
                    let plain = judged(case);
                    let in_colour = judged(&Case {
                        name: case.name,
                        member: case.member,
                        tests: case.tests.clone(),
                        command: case.command,
                        why: case.why,
                        files: case.files.clone(),
                        console: coloured(&case.console),
                        reports: case.reports.clone(),
                    });
                    assert_eq!(in_colour, plain, "{}", case.name);
                }
            });
        }
    });
}

// O3: the report has the output as the runner printed it, and what is left out
// of a long one is read in colour, too.
// @req(CP-78)
#[test]
fn the_report_keeps_the_colours_and_a_long_output_is_read_in_them() {
    let text = include_str!("data/rc11_match/colours.txt");
    let all = cases(text);
    let mut case = all
        .into_iter()
        .find(|c| c.name.starts_with("cargo: `-- --color=always`"))
        .unwrap();
    let r = report_of_command(&case);
    let tail = r["test_run"]["stdout_tail"].as_str().unwrap();
    assert!(tail.contains("ok\u{1b}(B\u{1b}[m"), "{tail}");
    // Longer than what is kept, with a run in the part that is left out.
    let noise = "a line that a test printed, as long as it likes to be\n".repeat(60_000);
    let mut plain = cases(text)
        .into_iter()
        .find(|c| c.name.starts_with("cargo: control without colour"))
        .unwrap();
    let [in_colour, plain] = [&mut case, &mut plain].map(|case| {
        let run = case.console.clone();
        case.console = format!("{noise}{run}{noise}{run}");
        let r = report_of_command(case);
        assert_eq!(r["test_run"]["output_truncated"], json!(true));
        r["requirements"].clone()
    });
    assert_eq!(in_colour, plain);
}

// O1: with `N deselected` or `N filtered out` in the runner's sum and no name
// of a test, a mapped test that was left out was verified without a remark.
// @req(CP-78)
#[test]
fn a_test_that_a_filter_can_have_left_out_has_a_remark() {
    check(include_str!("data/rc11_match/left_out.txt"), 18);
}

// O4: a skip was not seen behind the note that Vitest writes, in Mocha's TAP
// 12, from .NET's terminal logger and Microsoft.Testing.Platform, and from any
// runner whose sum is not known.
// @req(CP-78)
#[test]
fn a_skip_in_any_format_is_refused_or_has_a_remark() {
    check(include_str!("data/rc11_match/reporters.txt"), 29);
}

// T5: a tag on a row that no result names was verified by the other rows.
// @req(CP-78)
#[test]
fn a_row_that_the_results_do_not_name_is_not_credited_by_the_others() {
    check(include_str!("data/rc11_match/rows.txt"), 44);
}

// O7: `console_output_style = "count"` and `"times"` hid the results of
// `pytest -v`. O8: a suite that counts a skip and marks no test credited all.
// @req(CP-78)
#[test]
fn styles_of_pytest_and_the_sums_of_suites_are_read() {
    check(include_str!("data/rc11_match/formats.txt"), 9);
}

// O6: a finding in a test was given to each test of its file with that name:
// a requirement was not verified for a skip in another class.
// @req(CP-78)
#[test]
fn a_finding_is_about_the_test_it_stands_in() {
    let source = |second: &str| {
        format!(
            "import pytest\nfrom pay import refund\n\n\nclass TestCard:\n    # @req(R-1)\n    def test_refund(self):\n        assert refund(2) == -2\n\n\nclass TestCash:\n    # @req(R-2)\n    @pytest.mark.skip(reason=\"later\")\n    def {second}(self):\n        assert refund(2) == -2\n"
        )
    };
    for second in ["test_refund", "test_refund_cash"] {
        let case = Case {
            name: second,
            tests: vec![("ran", "@R-1"), ("failed", "@R-2")],
            command: "pytest -v",
            files: vec![
                ("pay.py", "def refund(n):\n    return -n\n".to_string()),
                ("tests/test_pay.py", source(second)),
            ],
            console: format!(
                "tests/test_pay.py::TestCard::test_refund PASSED [ 50%]\ntests/test_pay.py::TestCash::{second} SKIPPED (later) [100%]\n\n========= 1 passed, 1 skipped in 0.01s =========\n"
            ),
            ..Case::default()
        };
        let r = report(&case);
        let of = |i: usize| {
            (
                word(&r["requirements"][i]),
                &r["requirements"][i]["related_findings"],
            )
        };
        assert_eq!(
            of(0),
            ("ran", &json!(0)),
            "{second}: {:#}",
            r["requirements"]
        );
        assert_eq!(
            of(1),
            ("failed", &json!(1)),
            "{second}: {:#}",
            r["requirements"]
        );
    }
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

// Each row, each name of a result and each finding is looked at once.
// @req(CP-77)
#[test]
fn rows_and_findings_are_read_in_linear_time() {
    // A table with a tag on each row, one of which did not run.
    stays_linear(|n| {
        let mut table = String::new();
        let mut said = String::new();
        for i in 0..n {
            table += &format!("    // @req(R-1)\n    [InlineData({i}, {i}5)]\n");
            if i > 0 {
                said += &format!(
                    "<testcase classname=\"Shop.Tests.PayTests\" name=\"Refunds(paid: {i}, left: {i}5)\"/>\n"
                );
            }
        }
        Case {
            name: "rows",
            tests: vec![("no", "@R-1")],
            files: vec![(
                "tests/PayTests.cs",
                format!(
                    "using Xunit;\nnamespace Shop.Tests;\npublic class PayTests\n{{\n    [Theory]\n{table}    public void Refunds(int paid, int left)\n    {{\n        Assert.Equal(left, Pay.Refund(paid, 5));\n    }}\n}}\n"
                ),
            )],
            reports: vec![(
                "o.xml",
                format!("<testsuites><testsuite name=\"s\">\n{said}</testsuite></testsuites>\n"),
            )],
            ..Case::default()
        }
    });
    // A test of one name in each class, and a finding in each.
    stays_linear(|n| {
        let mut source = "import pytest\nfrom pay import refund\n".to_string();
        let mut said = String::new();
        for i in 0..n {
            source += &format!(
                "\n\nclass TestPay{i}:\n    @pytest.mark.skip(reason=\"later\")\n    def test_refund(self):\n        assert refund(2) == -2\n"
            );
            said += &format!("tests/test_pay.py::TestPay{i}::test_refund SKIPPED (later) [ 50%]\n");
        }
        Case {
            name: "findings",
            tests: vec![("no", "tests/test_pay.py::TestPay7::test_refund")],
            command: "pytest -v",
            files: vec![("tests/test_pay.py", source)],
            console: format!("{said}\n====== {n} skipped in 0.01s ======\n"),
            ..Case::default()
        }
    });
}

// The levels: `unittest -v` and `minitest -v` name each test that passed, and
// were read for skips only, so their tests never got beyond `traced`.
// @req(CP-78)
#[test]
fn a_pass_that_unittest_or_minitest_names_is_seen() {
    check(include_str!("data/rc11_match/lines.txt"), 40);
}

// H1 of the joint review: a test that was skipped, or that never ran, had the
// credit of its namesake in another member of the repository, when the command
// started the runner there or above both. Each has twins that keep theirs.
// @req(CP-78)
#[test]
fn a_run_that_starts_elsewhere_credits_no_namesake() {
    use codeproof::observed::{Observation, parse_observed_tests_in};
    let cases = cases(include_str!("data/rc11_match/outside.txt"));
    assert!(cases.len() >= 48, "{} cases", cases.len());
    let mut wrong = Vec::new();
    for case in &cases {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        git(top, &["init", "-q", "-b", "main"]);
        for (path, text) in &case.files {
            write(top, path, text);
        }
        let real = codeproof::paths::canonicalize(top).unwrap();
        let real = real.to_string_lossy().replace('\\', "/");
        let root = top.join(case.member);
        let (_, analyses) = codeproof::analyzer::analyze_repo(&root, &Default::default()).unwrap();
        let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
        let observed = match case.reports.first() {
            Some((path, text)) => {
                write(&root, path, &text.replace("{top}", &real));
                let since = std::time::SystemTime::UNIX_EPOCH;
                codeproof::results_import::import(&root, &[path.to_string()], since).observed
            }
            None => {
                let console = case.console.replace("{top}", &real);
                parse_observed_tests_in(Some(&root), &console, "", true)
            }
        };
        let observed = observed.unwrap_or_else(|| panic!("{}", case.name));
        let command = Some(case.command);
        let matches =
            codeproof::observed_match::match_results_of(Some(&root), command, &observed, &tests);
        for (expected, tag) in &case.tests {
            let tag = tag.trim_start_matches('@');
            let test = tests.iter().find(|t| t.requirement_ids[..] == [tag]);
            let test = test.unwrap_or_else(|| panic!("{}: {tag}", case.name));
            let said = matches.of(test);
            let why = matches.why(test).unwrap_or_default();
            if (said == Observation::Passed) != (*expected == "ran") || !why.contains(case.why) {
                wrong.push(format!("{}: {said:?} {why}", case.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The requirements after `verify` of `member` in a repository of `files`,
/// where the programs in `tools` are scripts that print what a runner does.
#[cfg(unix)]
fn with_tools(
    member: &str,
    files: &[(&str, &str)],
    command: &str,
    more: &str,
    tools: &[(&str, String)],
) -> Vec<Value> {
    let report = report_with_tools(member, files, command, more, tools);
    report["requirements"].as_array().unwrap().clone()
}

/// The whole report of the same.
#[cfg(unix)]
fn report_with_tools(
    member: &str,
    files: &[(&str, &str)],
    command: &str,
    more: &str,
    tools: &[(&str, String)],
) -> Value {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (top, bin) = (dir.path().join("repo"), dir.path().join("bin"));
    for (path, text) in files {
        write(&top, path, text);
    }
    for (name, script) in tools {
        write(&bin, name, &format!("#!/bin/sh\n{script}\n"));
        let all = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(bin.join(name), all).unwrap();
    }
    let root = top.join(member);
    let toml = format!(
        "[project]\nname = \"p\"\ntest_command = {}\n{more}\n",
        json!(command)
    );
    let ids: Vec<&str> = ["A-1", "A-2"]
        .into_iter()
        .filter(|id| {
            files
                .iter()
                .any(|(_, t)| t.contains(&format!("@req({id})")))
        })
        .collect();
    let of = |id: &&str| {
        format!("[[requirements]]\nid = \"{id}\"\ntitle = \"t\"\nfiles = []\ntests = []\n")
    };
    let requirements: String = ids.iter().map(of).collect();
    write(&root, "codeproof.toml", &(toml + &requirements));
    git(&top, &["init", "-q", "-b", "main"]);
    git(&top, &["add", "-A", "-f"]);
    let path = std::env::var("PATH").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never", "verify", ".", "--format", "json"])
        .env("PATH", format!("{}:{path}", bin.display()))
        .current_dir(&root)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
}

/// A script that prints `text`.
#[cfg(unix)]
fn prints(text: &str) -> String {
    format!("cat <<'END'\n{text}END")
}

#[cfg(unix)]
const UNIT: &str = "import unittest\nimport calc\n\n\nclass TestCalc(unittest.TestCase):\n    # @req(A-1)\n    def test_adds(self):\n        self.assertEqual(calc.add(1, 2), 3)\n";
#[cfg(unix)]
const UNIT_RAN: &str = "test_adds (test_calc.TestCalc.test_adds) ... ok\n\n----------------------------------------------------------------------\nRan 1 test in 0.000s\n\nOK\n";

// H1: a result without a path credits nobody by its name.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_result_without_a_path_of_a_run_that_starts_elsewhere_is_no_evidence() {
    let ruby = "require 'minitest/autorun'\n\nclass CalcTest < Minitest::Test\n  # @req(A-1)\n  def test_adds\n    assert_equal 3, add(1, 2)\n  end\nend\n";
    let ruby_ran = "Run options: -v --seed 1\n\n# Running:\n\nCalcTest#test_adds = 0.00 s = .\n\nFinished in 0.000400s, 2500.0000 runs/s, 2500.0000 assertions/s.\n\n1 runs, 1 assertions, 0 failures, 0 errors, 0 skips\n";
    let other = |text: &str| text.replace("A-1", "B-1");
    let (unit_b, ruby_b) = (other(UNIT), other(ruby));
    let files = [
        ("a/test_calc.py", UNIT),
        ("b/test_calc.py", &unit_b),
        ("a/test/calc_test.rb", ruby),
        ("b/test/calc_test.rb", &ruby_b),
        ("a/calc.py", "def add(a, b):\n    return a + b\n"),
    ];
    let tools = [("python3", prints(UNIT_RAN)), ("ruby", prints(ruby_ran))];
    for (own, command, level) in [
        ("py", "cd ../b && python3 -m unittest -v", "traced"),
        ("py", "python3 -m unittest -v", "tested"),
        ("py", "cd .. && cd a && python3 -m unittest -v", "tested"),
        ("rb", "cd ../b && ruby test/calc_test.rb -v", "traced"),
        ("rb", "ruby ../b/test/calc_test.rb -v", "traced"),
        ("rb", "ruby test/calc_test.rb -v", "tested"),
        ("rb", "cd .. && ruby a/test/calc_test.rb -v", "tested"),
    ] {
        let files = files.iter().filter(|(p, _)| p.ends_with(own));
        let files: Vec<_> = files.copied().collect();
        let r = with_tools("a", &files, command, "", &tools);
        assert_eq!(r[0]["status"], "verified", "{command}: {}", r[0]);
        assert_eq!(r[0]["evidence_level"], level, "{command}: {}", r[0]);
        let said = r[0]["limitations"].to_string();
        let advice = "Start the runner in the directory of this project";
        assert_eq!(
            said.contains(advice),
            level == "traced",
            "{command}: {said}"
        );
    }
}

// M2 of the joint review: a test that one run named as failed was `tested` by
// a later run of it, in a suite whose exit code hid the failure.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_failure_that_the_exit_code_hides_stays_one() {
    let js = "const test = require('node:test');\n// @req(A-1)\ntest('adds', () => { assert.strictEqual(add(1, 2), 3); });\n";
    let spec = "✖ adds (1.2ms)\nℹ tests 1\nℹ suites 0\nℹ pass 0\nℹ fail 1\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\nℹ duration_ms 40\n\n✖ failing tests:\n\n✖ adds (1.2ms)\n  AssertionError\n";
    let tap = "TAP version 13\n# Subtest: adds\nok 1 - adds\n  ---\n  duration_ms: 0.5\n  type: 'test'\n  ...\n1..1\n# tests 1\n# suites 0\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 50\n";
    let node = format!(
        "case \"$*\" in *tap*) {}\n;; *) {}\nexit 1;; esac",
        prints(tap),
        prints(spec)
    );
    let files = [("test/a.test.js", js)];
    let tools = [("node", node)];
    let r = with_tools(
        "",
        &files,
        "node --test; node --test --test-reporter=tap",
        "",
        &tools,
    );
    assert_eq!(r[0]["status"], "failed", "{}", r[0]);
    let r = with_tools("", &files, "node --test --test-reporter=tap", "", &tools);
    assert_eq!(r[0]["evidence_level"], "tested", "{}", r[0]);

    // unittest names it in its list of failures.
    let bad = "F\n======================================================================\nFAIL: test_adds (test_calc.TestCalc.test_adds)\n----------------------------------------------------------------------\nTraceback (most recent call last):\nAssertionError: 4 != 3\n\n----------------------------------------------------------------------\nRan 1 test in 0.001s\n\nFAILED (failures=1)\n";
    let pytest = "============================= test session starts ==============================\ncollected 1 item\n\ntest_calc.py::TestCalc::test_adds PASSED [100%]\n\n============================== 1 passed in 0.01s ===============================\n";
    let files = [("test_calc.py", UNIT)];
    let tools = [
        ("python3", format!("{}\nexit 1", prints(bad))),
        ("pytest", prints(pytest)),
    ];
    let command = "python3 -m unittest; pytest -v";
    let r = with_tools("", &files, command, "", &tools);
    assert_eq!(r[0]["status"], "failed", "{}", r[0]);

    // Of another test, the requirement says what its evidence is of.
    let other = bad.replace("test_adds", "test_subtracts");
    let tools = [
        ("python3", format!("{}\nexit 1", prints(&other))),
        ("pytest", prints(pytest)),
    ];
    let r = with_tools("", &files, command, "", &tools);
    assert_eq!(r[0]["evidence_level"], "tested", "{}", r[0]);
    let said = r[0]["limitations"].to_string();
    assert!(said.contains("The test command exited 0, but"), "{said}");
}

// M3 of the joint review: a report that was copied, touched or checked out is
// new to the file system.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_report_of_an_earlier_day_that_is_copied_is_stale() {
    let xml = |stamp: &str| {
        format!(
            "<testsuite name=\"pytest\" tests=\"1\" failures=\"0\"{stamp}><testcase classname=\"test_calc.TestCalc\" name=\"test_adds\"/></testsuite>\n"
        )
    };
    let today = of_today(" timestamp=\"2026\"");
    for (stamp, level) in [
        (" timestamp=\"2026-01-02T03:04:05.123456+00:00\"", "traced"),
        (" timestamp=\"Fri, 02 Jan 2026 03:04:05 GMT\"", "traced"),
        (
            " timestamp=\"Fri Jan 02 2026 03:04:05 GMT+0000 (UTC)\"",
            "traced",
        ),
        (" timestamp=\"1767323045000\"", "traced"),
        (" timestamp=\"1767323045\"", "traced"),
        (today.as_str(), "tested"),
        ("", "tested"),
    ] {
        let old = xml(stamp);
        let files = [("test_calc.py", UNIT), ("kept/r.xml", old.as_str())];
        let more = "results = [\"r.xml\"]";
        let r = with_tools("", &files, "cp kept/r.xml r.xml", more, &[]);
        assert_eq!(r[0]["evidence_level"], level, "{stamp}: {}", r[0]);
    }
    // One of two is old: the report names it.
    let (new, old) = (xml(&today), xml(" timestamp=\"2026-01-02T03:04:05\""));
    let new = new.replace("test_adds", "test_other");
    for (old, has) in [(&old, true), (&new, false)] {
        let files = [
            ("test_calc.py", UNIT),
            ("kept/a.xml", new.as_str()),
            ("kept/b.xml", old.as_str()),
        ];
        let more = "results = [\"out/*.xml\"]";
        let command = "mkdir -p out && cp kept/*.xml out";
        let report = report_with_tools("", &files, command, more, &[]);
        let said = report["limitations"].to_string();
        let names = said.contains("Results that were not read: ") && said.contains("b.xml");
        assert_eq!(names, has, "{said}");
    }
}

// M6 of the joint review: who followed the advice to name each test in both
// runs of a command was refused, since only one of the outputs was looked at.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_run_beside_one_that_names_its_tests_is_heard_too() {
    let plain =
        "import calc\n\n\n# @req(A-2)\ndef test_doubles():\n    assert calc.add(2, 2) == 4\n";
    let files = [("test_calc.py", UNIT), ("checks/test_more.py", plain)];
    let pytest = "============================= test session starts ==============================\ncollected 1 item\n\nchecks/test_more.py::test_doubles PASSED [100%]\n\n============================== 1 passed in 0.01s ===============================\n";
    let quiet = ".\n----------------------------------------------------------------------\nRan 1 test in 0.000s\n\nOK\n";
    let go = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\nPASS\nok  \texample.com/p\t0.002s\n";
    let go_test = "package p\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tif Add(1, 2) != 3 {\n\t\tt.Fatal()\n\t}\n}\n";
    let python = format!(
        "case \"$*\" in *-v*) {}\n;; *) {}\n;; esac",
        prints(UNIT_RAN),
        prints(quiet)
    );
    let tools = [
        ("pytest", prints(pytest)),
        ("python3", python),
        ("go", prints(go)),
    ];
    let files = [
        &files[..],
        &[("p_test.go", go_test), ("go.mod", "module example.com/p\n")],
    ]
    .concat();
    for (command, levels) in [
        (
            "pytest -v checks && python3 -m unittest -v",
            ["tested", "tested"],
        ),
        (
            "pytest -v checks && python3 -m unittest",
            ["traced", "tested"],
        ),
        (
            "go test -v ./... && python3 -m unittest -v",
            ["tested", "none"],
        ),
        (
            "go test -v ./... && python3 -m unittest",
            ["traced", "none"],
        ),
        // Nothing else can have run it.
        ("pytest -v checks", ["none", "tested"]),
        ("go test -v ./...", ["none", "none"]),
    ] {
        let r = with_tools("", &files, command, "", &tools);
        // unittest runs no function outside of a class.
        for (r, level) in r.iter().zip(levels) {
            assert_eq!(r["evidence_level"], level, "{command}: {r}");
        }
    }
}

// The last review of 1.0.0-rc.11: a runner that a script only mentions, or
// that ran in another member, excused a mapped test that never ran.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_runner_that_is_only_mentioned_has_not_run() {
    let node = "const test = require('node:test');\n// @req(A-1)\ntest('adds', () => { assert.equal(add(1, 2), 3); });\n";
    let pytest = "============================= test session starts ==============================\ncollected 1 item\n\ntest_other.py::test_other PASSED [100%]\n\n============================== 1 passed in 0.01s ===============================\n";
    let jest = "PASS ./b.test.js\n\nTests:       1 passed, 1 total\n";
    let none = "No tests found, exiting with code 0\n";
    let tap = "TAP version 13\n# Subtest: other\nok 1 - other\n  ---\n  type: 'test'\n  ...\n1..1\n# tests 1\n# pass 1\n# fail 0\n";
    let tools = [
        ("pytest", prints(pytest)),
        (
            "jest",
            format!(
                "case \"$*\" in --version) echo 30.0.0;; none) {}\n;; *) {}\n;; esac",
                prints(none),
                prints(jest)
            ),
        ),
        ("node", prints(tap)),
    ];
    let files = [
        ("a/a.test.js", node),
        (
            "a/ci.sh",
            "#!/bin/sh\ncase $1 in\njs) jest;;\npy) pytest -v;;\nesac\n",
        ),
        (
            "a/uncalled.sh",
            "#!/bin/sh\njs() { jest; }\npytest -v\nexit 0\njest\n",
        ),
        ("b/b.test.js", "test('other', () => {});\n"),
        ("a/old.log", jest),
    ];
    for (command, level) in [
        ("sh ci.sh py", "none"),
        ("sh uncalled.sh", "none"),
        ("jest --version && pytest -v", "none"),
        ("jest none && pytest -v", "none"),
        ("(cd ../b && jest) && pytest -v", "none"),
        (
            "(cd ../b && node --test --test-reporter=tap) && pytest -v",
            "none",
        ),
        // Its sum says that it ran, and not which tests.
        ("jest && pytest -v", "traced"),
        ("sh ci.sh js && pytest -v", "traced"),
        // An old log is no run.
        ("cat old.log && pytest -v", "none"),
    ] {
        let r = with_tools("a", &files, command, "", &tools);
        assert_eq!(r[0]["evidence_level"], level, "{command}: {}", r[0]);
    }
}

// The same review: a fuzz target that failed in a run whose exit code nobody
// sees was left out beside a test that passed.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_fuzz_target_beside_a_test_needs_the_exit_code_of_its_run() {
    let go = "package p\n\nimport \"testing\"\n\n// @req(A-1)\nfunc TestAdd(t *testing.T) {\n\tif Add(1, 2) != 3 {\n\t\tt.Fatal()\n\t}\n}\n\n// @req(A-1)\nfunc FuzzAdd(f *testing.F) {\n\tf.Fuzz(func(t *testing.T, a int) {\n\t\tif Add(a, 0) != a {\n\t\t\tt.Fatal()\n\t\t}\n\t})\n}\n";
    let ran = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\nPASS\nok  \texample.com/p\t0.002s\n";
    let xml = "<testsuites><testsuite name=\"example.com/p\" tests=\"1\"><testcase classname=\"example.com/p\" name=\"TestAdd\" time=\"0.0\"/></testsuite></testsuites>\n";
    let tools = [
        (
            "go",
            format!("case \"$*\" in *-fuzz*) exit 1;; esac\n{}", prints(ran)),
        ),
        (
            "go-junit-report",
            format!("cat > /dev/null\n{}", prints(xml)),
        ),
    ];
    let files = [("p_test.go", go), ("go.mod", "module example.com/p\n")];
    let first = "go test -v -run ^Test ./...";
    let fuzz = "(go test -run ^$ -fuzz FuzzAdd . >/dev/null 2>&1 || true)";
    for (command, level) in [
        (first.to_string(), "tested"),
        (format!("{first} && {fuzz}"), "none"),
        // What it says is there to be read.
        (format!("{first} | tee out.log"), "tested"),
        (format!("for d in .; do {first} || exit 1; done"), "tested"),
        (format!("if [ -f go.mod ]; then {first}; fi"), "tested"),
        (format!("{first} | grep -v Fuzz"), "none"),
        (
            format!("{first} 2>&1 | go-junit-report -set-exit-code > report.xml"),
            "tested",
        ),
    ] {
        let more = match command.contains("report.xml") {
            true => "results = [\"report.xml\"]\n",
            false => "",
        };
        let r = with_tools("", &files, &command, more, &tools);
        assert_eq!(r[0]["evidence_level"], level, "{command}: {}", r[0]);
    }
}

// The review of the last corrections: sums that show no run of a mapped test.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_sum_that_is_not_that_of_the_test_excuses_nothing() {
    let pytest = "============================= test session starts ==============================\ncollected 1 item\n\ntest_other.py::test_other PASSED [100%]\n\n============================== 1 passed in 0.01s ===============================\n";
    let other = "test_o (test_o.TestO.test_o) ... ok\n\n----------------------------------------------------------------------\nRan 1 test in 0.000s\n\nOK\n";
    let most = "Ran 1 test in 0.000s\n\nOK (skipped=18446744073709551615, expected failures=5)\n";
    let go = "package p\n\nimport \"testing\"\n\n// @req(A-2)\nfunc TestAdd(t *testing.T) {\n\tif Add(1, 2) != 3 {\n\t\tt.Fatal()\n\t}\n}\n";
    let list = "case \"$*\" in *-list*) printf 'TestAdd\\nok  \\texample.com/p\\t0.002s\\n';; *) printf 'ok  \\texample.com/p\\t0.002s\\n';; esac";
    let tools = [
        ("pytest", prints(pytest)),
        (
            "python3",
            format!(
                "case \"$*\" in *most*) {}\n;; *) {}\n;; esac",
                prints(most),
                prints(other)
            ),
        ),
        ("go", list.to_string()),
    ];
    let files = [
        ("test_calc.py", UNIT),
        ("p_test.go", go),
        ("go.mod", "module example.com/p\n"),
    ];
    for (command, id, level) in [
        // It lists its tests, and this one is not there.
        (
            "pytest -v test_other.py && python3 -m unittest -v test_o",
            "A-1",
            "none",
        ),
        ("pytest -v && python3 most.py", "A-1", "none"),
        ("pytest -v && go test -list . ./...", "A-2", "none"),
        ("pytest -v && go test ./...", "A-2", "traced"),
    ] {
        let r = with_tools("", &files, command, "", &tools);
        let r = r.iter().find(|r| r["id"] == id).expect("the requirement");
        assert_eq!(r["evidence_level"], level, "{command}: {r}");
    }
}

// The same review: where the start of a run cannot be read, and another member
// has the same test file, the report says that it can be of that one.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_start_that_is_not_read_has_a_remark_beside_a_namesake() {
    let node = "const test = require('node:test');\n// @req(A-1)\ntest('adds', () => { assert.equal(add(1, 2), 3); });\n";
    let tap = "TAP version 13\n# Subtest: adds\nok 1 - adds\n  ---\n  type: 'test'\n  ...\n1..1\n# tests 1\n# pass 1\n# fail 0\n";
    let tools = [
        ("node", prints(tap)),
        ("make", prints(tap)),
        ("python3", prints(UNIT_RAN)),
    ];
    let unit_b = UNIT.replace("A-1", "B-1");
    let unit = [
        ("a/test_calc.py", UNIT),
        ("b/test_calc.py", unit_b.as_str()),
    ];
    let own = [("a/a.test.js", node), ("b/other.js", "\n")];
    let other = node.replace("A-1", "B-1");
    let both = [own[0], ("b/a.test.js", other.as_str())];
    let run = "node --test --test-reporter=tap";
    let make = format!(".ONESHELL:\ntest:\n\tcd ../b\n\t{run}\n");
    let make = [both[0], both[1], ("a/Makefile", make.as_str())];
    for (files, command, has) in [
        (&both[..], format!("D=../b; cd $D && {run}"), true),
        (&own, format!("D=../b; cd $D && {run}"), false),
        (&both, run.to_string(), false),
        // One shell for all lines.
        (&make, "make test".to_string(), true),
        (
            &both,
            format!("find .. -name b -exec sh -c 'cd $0 && {run}' {{}} \\;"),
            true,
        ),
        // Its lines are evidence of another kind.
        (&unit, "cd $D && python3 -m unittest -v".to_string(), true),
        (&unit, "python3 -m unittest -v".to_string(), false),
    ] {
        let r = with_tools("a", files, &command, "", &tools);
        assert_eq!(r[0]["evidence_level"], "tested", "{command}: {}", r[0]);
        let said = r[0]["limitations"].to_string();
        assert_eq!(
            said.contains("may be those of that one"),
            has,
            "{command}: {said}"
        );
    }
    // Here the command says that it is the other one (rc.12).
    let command = "D=../b; cd $D && python3 -m unittest -v";
    let r = with_tools("a", &unit, command, "", &tools);
    assert_eq!(r[0]["evidence_level"], "traced", "{}", r[0]);
}

// The same review: a Makefile whose variables double each other took all the
// memory there was.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn a_makefile_that_grows_without_end_is_not_read_to_its_end() {
    let mut make: String = (0..40)
        .map(|i| format!("a{i} = $(a{0})$(a{0})\n", i + 1))
        .collect();
    make += "a40 = x\ntest:\n\tpytest -v\n\t@: $(if ,$(a0))\n";
    let mut wide: String = (0..12_000)
        .map(|i| format!("v{i} = $(v{})x\n", i + 1))
        .collect();
    wide += "test:\n";
    wide.extend((0..3_000).map(|i| format!("\t@: $(v{i})\n")));
    let pytest = "test_a.py::test_adds PASSED [100%]\n\n============================== 1 passed in 0.01s ===============================\n";
    let test = "import calc\n\n\n# @req(A-1)\ndef test_adds():\n    assert calc.add(1, 2) == 3\n";
    // None of these ends.
    let open = format!("test:\n\tpytest -v {}\n", "$(".repeat(200_000));
    for text in [make, wide, open] {
        let start = std::time::Instant::now();
        let files = [("test_a.py", test), ("Makefile", text.as_str())];
        let r = with_tools("", &files, "make test", "", &[("make", prints(pytest))]);
        assert_eq!(r[0]["evidence_level"], "tested", "{}", r[0]);
        assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
    }
}

// L7 of the joint review: the advice named the runner of another language or
// project.
// @req(CP-78)
#[cfg(unix)]
#[test]
fn the_advice_names_the_runner_that_the_test_is_for() {
    let js = |from: &str| {
        format!("{from}\n// @req(A-1)\ntest('adds', () => {{ expect(add(1, 2)).toBe(3); }});\n")
    };
    let unit = "test_other (test_calc.TestCalc.test_other) ... ok\n\n----------------------------------------------------------------------\nRan 1 test in 0.000s\n\nOK\n";
    let rspec = "RSpec.describe 'add' do\n  # @req(A-1)\n  it 'adds' do\n    expect(add(1, 2)).to eq(3)\n  end\nend\n";
    let (vitest, plain) = (js("import { test, expect } from 'vitest';"), js(""));
    let package = "{\"scripts\": {\"test\": \"jest\"}}\n";
    for (file, text, command, says, not) in [
        (
            "a.test.js",
            vitest.as_str(),
            "make",
            "--reporter=junit",
            "node --test",
        ),
        ("a.test.js", &plain, "npm test", "jest-junit", "node --test"),
        (
            "a.test.js",
            &plain,
            "mocha",
            "mocha --reporter xunit --reporter-option output=",
            "node --test",
        ),
        (
            "a.test.js",
            &plain,
            "node --test",
            "--test-reporter=tap",
            "jest",
        ),
        (
            "spec/a_spec.rb",
            rspec,
            "rspec",
            "rspec --format json",
            "Minitest",
        ),
        (
            "test_calc.py",
            UNIT,
            "python3 -m unittest -v -k other",
            "does not name these mapped test(s): test_adds",
            "-b",
        ),
        (
            "test_calc.py",
            UNIT,
            "python3 -m unittest",
            "python -m unittest -v -b",
            "cargo",
        ),
    ] {
        let quiet = "true".to_string();
        let mut tools: Vec<(&str, String)> = ["make", "npm", "mocha", "node", "rspec"]
            .map(|t| (t, quiet.clone()))
            .to_vec();
        let said = if command.contains("-v") {
            prints(unit)
        } else if command.contains("unittest") {
            // It always ends with a sum (1.0.0-rc.12).
            prints("Ran 1 test in 0.000s\n\nOK\n")
        } else {
            quiet
        };
        tools.push(("python3", said));
        let files = [(file, text), ("package.json", package)];
        let r = with_tools("", &files, command, "", &tools);
        assert_eq!(r[0]["evidence_level"], "traced", "{command}: {}", r[0]);
        let said = r[0]["limitations"].to_string();
        assert!(
            said.contains(says) && !said.contains(not),
            "{command}: {said}"
        );
    }
}
