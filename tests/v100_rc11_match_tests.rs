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
//! name has `control` are valid work, which must stay as it was.

use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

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

fn report(case: &Case) -> Value {
    judged(case).0
}

/// The report of `verify` on a case, whose command gives what was recorded,
/// and how long it took.
fn judged(case: &Case) -> (Value, f64) {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (path, text) in &case.files {
        write(dir, path, text);
    }
    // Git prints the recorded text: no other tool is needed.
    let mut run = Vec::new();
    for (i, (path, text)) in case.reports.iter().enumerate() {
        write(dir, &format!("recorded/{i}"), text);
        if let Some((above, _)) = path.rsplit_once('/') {
            run.push(format!("mkdir -p {above}"));
        }
        run.push(format!("git show :recorded/{i} > '{path}'"));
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
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["add", "-A", "-f"]);
    let mut verify = Command::new(env!("CARGO_BIN_EXE_codeproof"));
    verify
        .args(["--color", "never", "verify", ".", "--format", "json"])
        .current_dir(dir)
        .env_remove("GOFLAGS");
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
    std::thread::scope(|s| {
        for part in some.chunks(some.len().div_ceil(4)) {
            s.spawn(move || {
                for case in part {
                    let plain = judged(case);
                    let in_colour = judged(&Case {
                        name: case.name,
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
    let r = report(&case);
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
        let r = report(case);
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
    check(include_str!("data/rc11_match/reporters.txt"), 25);
}

// T5: a tag on a row that no result names was verified by the other rows.
// @req(CP-78)
#[test]
fn a_row_that_the_results_do_not_name_is_not_credited_by_the_others() {
    check(include_str!("data/rc11_match/rows.txt"), 37);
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
    check(include_str!("data/rc11_match/lines.txt"), 32);
}
