//! 1.0.0-rc.9: a result credits a test only when nothing else in the project
//! can have made it (CP-76, findings O1, O2, O3, O5 and O6 of the 1.0.0-rc.8
//! audit).
//!
//! The cases are in `tests/data/rc9_match`: small projects with what a real
//! runner printed or reported for them, so no runner is needed here. The
//! format is that of `tests/v100_rc7_outputs_tests.rs`. Those whose name has
//! `control` are valid work, which must stay credited. Below them, projects
//! are made from tables of layouts of which it is known what made each result.

use codeproof::observed::{Observation, parse_observed_tests_in};
use codeproof::observed_match::match_results_of;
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
                    Some(("why", text)) => case.why = text,
                    Some((word @ ("ran" | "no" | "failed" | "traced"), test)) => {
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

// Every case of these files is judged in no repository, by a process that
// judges many. The whole command says the same of it in a repository.
#[test]
fn a_case_is_judged_the_same_by_the_command_in_a_repository() {
    for text in [
        include_str!("data/rc9_match/node.txt"),
        include_str!("data/rc9_match/python.txt"),
        include_str!("data/rc9_match/skips.txt"),
    ] {
        for case in cases(text).iter().step_by(8) {
            let (one, other) = (report(case), report_of_command(case));
            for part in ["requirements", "findings", "verdict"] {
                assert_eq!(one[part], other[part], "{}: {part}", case.name);
            }
        }
    }
}

// O1: a title that another file has written out was taken for one of that
// file, although the test's own file can have made it too, or a third one.
// @req(CP-76)
#[test]
fn a_title_that_two_calls_can_have_credits_neither() {
    check(include_str!("data/rc9_match/node.txt"), 22);
}

// O1: the same with jest, whose report names the file only when it is told to.
// @req(CP-76)
#[test]
fn a_report_of_jest_without_files_credits_only_what_is_alone() {
    check(include_str!("data/rc9_match/jest.txt"), 7);
}

// O5, O6: a title that is a constant was not read, so that its skip was not
// seen in node's plain output, and its pass counted for nothing under TAP.
// @req(CP-76)
#[test]
fn a_title_that_is_a_constant_is_read() {
    check(include_str!("data/rc9_match/constants.txt"), 27);
}

// O2: a path was matched by its end although the whole of it exists, a class
// was followed to any of its name, and an inherited method was taken for a
// function of the module.
// @req(CP-76)
#[test]
fn a_python_result_is_of_the_file_and_class_that_it_names() {
    check(include_str!("data/rc9_match/python.txt"), 29);
}

// O2: the base of a Java class was looked for by its last name.
// @req(CP-76)
#[test]
fn a_java_base_is_the_one_that_its_heir_names() {
    check(include_str!("data/rc9_match/java.txt"), 5);
}

// O3: a Rust file was given the results of the module that its directory
// makes one think of, whatever the crate declares.
// @req(CP-76)
#[test]
fn a_rust_result_is_of_the_file_that_the_crate_declares() {
    let (this, other) = if cfg!(windows) {
        ("windows", "unix")
    } else {
        ("unix", "windows")
    };
    let text = include_str!("data/rc9_match/rust.txt")
        .replace("THIS_SYSTEM", this)
        .replace("OTHER_SYSTEM", other);
    check(&text, 21);
}

// A path from a result was of the one file that lies there from the root on,
// although the command gave the directories as a pattern, a variable or what
// another command prints: a run in a directory of its own configuration
// writes the same path.
// @req(CP-76)
#[test]
fn a_path_is_of_every_directory_that_the_command_can_have_given() {
    let cases = cases(include_str!("data/rc9_match/starts.txt"));
    assert!(cases.len() >= 19, "{} cases", cases.len());
    let mut wrong = Vec::new();
    for case in &cases {
        let files = case.files.iter().map(|(p, t)| (p.to_string(), t.clone()));
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        files.for_each(|(path, text)| write(dir, &path, &text));
        let (_, analyses) = codeproof::analyzer::analyze_repo(dir, &Default::default()).unwrap();
        let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
        let observed = match case.reports.first() {
            Some((path, text)) => {
                write(dir, path, text);
                let since = std::time::SystemTime::UNIX_EPOCH;
                codeproof::results_import::import(dir, &[path.to_string()], since).observed
            }
            None => parse_observed_tests_in(Some(dir), &case.console, "", true),
        };
        // The command itself, which `check` can give only as a comment.
        let observed = observed.unwrap_or_else(|| panic!("{}", case.name));
        let matches = match_results_of(Some(dir), Some(case.command), &observed, &tests);
        for (expected, tag) in &case.tests {
            let tag = tag.trim_start_matches('@');
            let test = tests.iter().find(|t| t.requirement_ids[..] == [tag]);
            let test = test.unwrap_or_else(|| panic!("{}: {tag}", case.name));
            let ran = matches.of(test) == Observation::Passed;
            let why = matches.why(test).unwrap_or_default();
            let told = ran || why.contains(case.why);
            if ran != (*expected == "ran") || !told {
                let of = matches.of(test);
                wrong.push(format!("{}: {tag} is {of:?}: {why:?}", case.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A run that the command does not start in plain words was taken to be at the
// root when the service had no configuration of pytest, or another one than
// those that were known: the root's test had the credit of the service's. The
// outputs are those of pytest for every way to start it with every such file.
// @req(CP-76)
#[test]
fn a_start_that_is_not_said_credits_no_shorter_path() {
    let data: Value = serde_json::from_str(include_str!("data/rc9_match/matrix.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let put = |files: &Value| {
        for (path, text) in files.as_object().into_iter().flatten() {
            write(dir, path, text.as_str().unwrap());
        }
    };
    put(&data["files"]);
    let (_, analyses) = codeproof::analyzer::analyze_repo(dir, &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    let of = |tag: &str| tests.iter().find(|t| t.requirement_ids[..] == [tag]);
    let (root, pay) = (of("ROOT").unwrap(), of("PAY").unwrap());
    let (mut wrong, mut runs, mut ran) = (Vec::new(), 0, 0);
    for run in data["runs"].as_array().unwrap() {
        let [form, start, output, services] = &run.as_array().unwrap()[..] else {
            panic!("{run}");
        };
        let (form, start) = (form.as_str().unwrap(), start.as_str().unwrap());
        let output = data["outputs"][output.as_u64().unwrap() as usize].as_str();
        let output = output.unwrap().replace("@ROOT@", dir.to_str().unwrap());
        let start_files = &data["starts"][start]["files"][form];
        let command = data["starts"][start]["commands"][form].as_str().unwrap();
        let observed = if form == "junit" {
            write(dir, "out.xml", &output);
            let since = std::time::SystemTime::UNIX_EPOCH;
            codeproof::results_import::import(dir, &["out.xml".to_string()], since).observed
        } else {
            parse_observed_tests_in(Some(dir), &output, "", true)
        };
        let observed = observed.unwrap_or_else(|| panic!("{start}: {output}"));
        // A plain `cd`, or a result that has the whole path.
        let whole = [
            "services/pay/tests",
            "services.pay.tests",
            "/services/pay\n",
        ];
        let is_said = start == "cd" || whole.iter().any(|w| output.contains(w));
        for service in services.as_array().unwrap() {
            let service = service.as_str().unwrap();
            put(start_files);
            put(&data["services"][service]);
            let matches = match_results_of(Some(dir), Some(command), &observed, &tests);
            let (root, pay) = (matches.of(root), matches.of(pay));
            let is_right = match is_said {
                true => pay == Observation::Passed,
                false => pay == Observation::Ambiguous,
            };
            if !is_right || root == Observation::Passed {
                wrong.push(format!(
                    "{service}, {start}, {form}: root {root:?}, pay {pay:?}"
                ));
            }
            runs += 1;
            ran += usize::from(is_said);
            for files in [start_files, &data["services"][service]] {
                for path in files.as_object().into_iter().flatten().map(|(p, _)| p) {
                    std::fs::remove_file(dir.join(path)).unwrap();
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
    assert!(runs >= 840 && ran > 100, "{runs} runs, {ran} said");
}

/// Whether each of `tests` has a credit in `project`, for what a run said.
fn credits(
    dir: &Path,
    command: &str,
    said: &str,
    report: bool,
    tags: [&str; 2],
) -> [Observation; 2] {
    let (_, analyses) = codeproof::analyzer::analyze_repo(dir, &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    let observed = if report {
        write(dir, "out.xml", said);
        let since = std::time::SystemTime::UNIX_EPOCH;
        codeproof::results_import::import(dir, &["out.xml".to_string()], since).observed
    } else {
        parse_observed_tests_in(Some(dir), said, "", true)
    };
    let observed = observed.unwrap_or_else(|| panic!("{said}"));
    let matches = match_results_of(Some(dir), Some(command), &observed, &tests);
    tags.map(|tag| {
        matches.of(tests
            .iter()
            .find(|t| t.requirement_ids[..] == [tag])
            .unwrap())
    })
}

// `make`, `npm test` or a script lost the tests of the root when a package had
// a file of the same path, although the same run reported paths that are only
// there from the root on. The outputs are those of pytest, jest-junit and
// mocha-junit-reporter, with every place of a configuration: the root alone,
// the package alone, both, one after the other, and two reports merged.
// @req(CP-76)
#[test]
fn the_paths_of_one_run_tell_where_it_started() {
    // Each run is a project of its own, in no repository.
    if !served::is_without_git() {
        return served::again_without_git("the_paths_of_one_run_tell_where_it_started");
    }
    let data: Value = serde_json::from_str(include_str!("data/rc9_match/sessions.json")).unwrap();
    let (mut wrong, mut ran, mut open) = (Vec::new(), 0, 0);
    let runs = data["runs"].as_array().unwrap();
    for run in runs {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let of = |what: &str, i: &Value| &data[what][i.as_u64().unwrap() as usize];
        for files in [of("files", &run["files"]), &run["more"]] {
            for (path, text) in files.as_object().unwrap() {
                write(dir, path, text.as_str().unwrap());
            }
        }
        let said = of("outputs", &run["output"]).as_str().unwrap();
        let said = said.replace("@ROOT@", dir.to_str().unwrap());
        let command = run["command"].as_str().unwrap();
        let report = run["report"] == true;
        let found = credits(dir, command, &said, report, ["ROOT", "PAY"]);
        for (found, of) in found.into_iter().zip(["root", "pay"]) {
            let is_right = match run[of].as_str().unwrap() {
                "ran" => found == Observation::Passed,
                "open" => found == Observation::Ambiguous,
                "no" => found != Observation::Passed,
                word => panic!("{word}"),
            };
            if !is_right {
                let (name, word) = (&run["name"], &run[of]);
                wrong.push(format!("{name}: {of} is {found:?}, not {word}"));
            }
            ran += usize::from(run[of] == "ran");
            open += usize::from(run[of] == "open");
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
    assert!(ran > 250 && open > 150, "{ran} ran, {open} open");
}

// What is one run has to be certain: the lines of two can stand among each
// other, and a run can end early or be told of without its first line.
// @req(CP-76)
#[test]
fn what_is_not_certain_to_be_one_run_tells_no_start() {
    const S: &str =
        "============================= test session starts ==============================\n";
    const ROOT: &str = "rootdir: @ROOT@\n";
    const END: &str =
        "============================== 2 passed in 0.01s ===============================\n";
    const STORE: &str = "tests/test_store.py::test_refund PASSED [ 50%]\n";
    const SHOP: &str = "tests/test_shop.py::test_shop PASSED [100%]\n";
    const OTHER: &str = "tests/test_pay.py::test_pay PASSED [100%]\n";
    let test = |tag: &str, name: &str| format!("{tag}def {name}():\n    assert 1 + 1 == 2\n");
    let store = |tag: &str| test(&format!("# @req({tag})\n"), "test_refund");
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    write(dir, "pytest.ini", "[pytest]\n");
    write(dir, "tests/test_store.py", &store("ROOT"));
    write(dir, "tests/test_shop.py", &test("", "test_shop"));
    write(dir, "svc/tests/test_store.py", &store("SVC"));
    write(dir, "svc/tests/test_pay.py", &test("", "test_pay"));
    let one = END.replace('2', "1");
    let tail = "2 passed in 0.01s\n";
    let sub = "tests/test_store.py::test_refund SUBPASSED [ 50%]\n";
    let case = |file: &str, name: &str| {
        let module = file.trim_end_matches(".py").replace('/', ".");
        format!(
            "<testcase classname=\"{module}\" name=\"{name}\" file=\"{file}\" line=\"0\" time=\"0.001\"/>"
        )
    };
    let (a, b) = (
        case("tests/test_store.py", "test_refund"),
        case("tests/test_shop.py", "test_shop"),
    );
    let keys = |n: usize| {
        format!(
            "name=\"pytest\" errors=\"0\" failures=\"0\" skipped=\"0\" tests=\"{n}\" time=\"0.001\" timestamp=\"2026-01-01T00:00:00\" hostname=\"ci\""
        )
    };
    let suite = |n: usize, cases: &str| format!("<testsuite {}>{cases}</testsuite>", keys(n));
    let of = |suites: &str| format!("<testsuites name=\"pytest tests\">{suites}</testsuites>\n");
    let both = format!("{a}{b}");
    for (name, said, ran) in [
        ("one run", format!("{S}{ROOT}{STORE}{SHOP}{END}"), true),
        (
            "one run, with -q",
            format!("{S}{ROOT}{STORE}{SHOP}{tail}"),
            true,
        ),
        (
            "a subtest",
            format!("{S}{ROOT}{sub}{STORE}{SHOP}{END}"),
            true,
        ),
        (
            "two runs of the root",
            format!("{S}{ROOT}{STORE}{SHOP}{END}{S}{ROOT}{STORE}{SHOP}{END}"),
            true,
        ),
        (
            "then one of a package",
            format!("{S}{ROOT}{STORE}{SHOP}{END}{S}{ROOT}{STORE}{OTHER}{END}"),
            false,
        ),
        (
            "then one that can be of both",
            format!("{S}{ROOT}{STORE}{SHOP}{END}{S}{ROOT}{STORE}{one}"),
            false,
        ),
        ("no header", format!("{STORE}{SHOP}{END}"), false),
        ("no rootdir", format!("{S}{STORE}{SHOP}{END}"), false),
        (
            "another rootdir",
            format!("{S}rootdir: /srv/shop\n{STORE}{SHOP}{END}"),
            false,
        ),
        ("no end", format!("{S}{ROOT}{STORE}{SHOP}"), false),
        (
            "a result after the end",
            format!("{S}{ROOT}{SHOP}{one}{STORE}"),
            false,
        ),
        (
            "another count",
            format!("{S}{ROOT}{STORE}{SHOP}{}", END.replace('2', "3")),
            false,
        ),
        (
            "two at once",
            format!("{S}{S}{ROOT}{ROOT}{STORE}{SHOP}{one}{one}"),
            false,
        ),
        (
            "two at once, the ends apart",
            format!("{S}{ROOT}{S}{ROOT}{SHOP}{one}{STORE}{one}"),
            false,
        ),
        (
            "a file that is not there",
            format!(
                "{S}{ROOT}{STORE}{SHOP}tests/test_new.py::test_a PASSED [100%]\n{}",
                END.replace('2', "3")
            ),
            false,
        ),
        ("a report", of(&suite(2, &both)), true),
        (
            "an older report",
            of(&suite(2, &both)).replace(" name=\"pytest tests\"", ""),
            true,
        ),
        (
            "a report of another writer",
            of(&suite(2, &both)).replace(" hostname=\"ci\"", ""),
            false,
        ),
        (
            "a report that counts another number",
            of(&suite(3, &both)),
            false,
        ),
        (
            "two suites",
            of(&format!("{}{}", suite(1, &a), suite(1, &b))),
            false,
        ),
        (
            "two reports, one after the other",
            format!("{}{}", of(&suite(1, &a)), of(&suite(1, &b))),
            false,
        ),
        (
            "a suite in another",
            of(&format!(
                "<testsuite {}>{}</testsuite>",
                keys(2),
                suite(2, &both)
            )),
            false,
        ),
        (
            "one test twice",
            of(&suite(3, &format!("{a}{a}{b}"))),
            false,
        ),
    ] {
        let said = said.replace("@ROOT@", dir.to_str().unwrap());
        let report = said.starts_with('<');
        let [root, svc] = credits(dir, "make test", &said, report, ["ROOT", "SVC"]);
        let expected = if ran {
            Observation::Passed
        } else {
            Observation::Ambiguous
        };
        assert_eq!(root, expected, "{name}");
        assert_ne!(svc, Observation::Passed, "{name}");
    }
}

// A directory counted as given to the runner when its name stood anywhere in
// the command: `unit` in `--junitxml`. And a path of another machine was of
// the file at the root alone, also when a package can have been put there, or
// of a shorter path than the longest that leads to a file.
// @req(CP-76)
#[test]
fn a_name_in_a_command_and_a_path_of_another_machine_are_read_part_by_part() {
    use Observation::{Ambiguous, Passed};
    let store = |tag: &str| format!("# @req({tag})\ndef test_refund():\n    assert 1 + 1 == 2\n");
    let direct = "python3 -m pytest --junitxml=reports/junit.xml -o junit_family=xunit1";
    for (package, command, path, root, inside) in [
        ("unit", direct, "tests/test_store.py", Passed, false),
        ("test", direct, "tests/test_store.py", Passed, false),
        ("py", direct, "tests/test_store.py", Passed, false),
        ("reports", direct, "tests/test_store.py", Passed, false),
        (
            "lib",
            "pytest -k library -o junit_family=xunit1",
            "tests/test_store.py",
            Passed,
            false,
        ),
        // Controls: one that is given can have a configuration of its own.
        (
            "unit",
            "pytest unit",
            "tests/test_store.py",
            Ambiguous,
            false,
        ),
        (
            "unit",
            "pytest ./unit/tests",
            "tests/test_store.py",
            Ambiguous,
            false,
        ),
        (
            "unit",
            "pytest -c unit/pytest.ini",
            "tests/test_store.py",
            Ambiguous,
            false,
        ),
        (
            "unit",
            "pytest --rootdir=unit",
            "tests/test_store.py",
            Ambiguous,
            false,
        ),
        (
            "unit",
            "PYTEST_ADDOPTS=unit pytest",
            "tests/test_store.py",
            Ambiguous,
            false,
        ),
        ("unit", "make test", "tests/test_store.py", Ambiguous, false),
        // The package at `/app`, or the project.
        (
            "services/pay",
            "make test",
            "/app/tests/test_store.py",
            Ambiguous,
            false,
        ),
        (
            "services/pay",
            "make test",
            "C:\\app\\tests\\test_store.py",
            Ambiguous,
            false,
        ),
        (
            "services/pay",
            "make test",
            "/app/services/pay/tests/test_store.py",
            Ambiguous,
            true,
        ),
        (
            "services/pay",
            "make test",
            "/srv/pay/tests/test_store.py",
            Ambiguous,
            false,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        write(dir, "tests/test_store.py", &store("ROOT"));
        write(
            dir,
            &format!("{package}/tests/test_store.py"),
            &store("PACKAGE"),
        );
        let said = format!(
            "<testsuites><testsuite name=\"pytest\" tests=\"1\"><testcase classname=\"tests.test_store\" name=\"test_refund\" file=\"{path}\" line=\"1\" time=\"0.001\"/></testsuite></testsuites>\n"
        );
        let found = credits(dir, command, &said, true, ["ROOT", "PACKAGE"]);
        let name = format!("{package}, `{command}`, {path}: {found:?}");
        assert_eq!(found[1] == Passed, inside, "{name}");
        match inside {
            true => assert_ne!(found[0], Passed, "{name}"),
            false => assert_eq!(found[0], root, "{name}"),
        }
    }
}

// There is an end to what is held against what: a test that was not looked at
// by then can be one of the results, and is not said to have been left out.
// @req(CP-76)
#[test]
fn what_is_too_much_to_compare_is_not_told_apart() {
    let run = |n: usize| {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let mut source = "import { it } from \"node:test\";\nimport assert from \"node:assert\";\nconst mk = (s) => s.split(\"\").reverse().join(\"\");\n// @req(FIRST)\nit(\"pays\", () => { assert.equal(1 + 1, 2); });\n"
            .to_string();
        let mut said = "TAP version 13\nok 1 - pays\n".to_string();
        for i in 0..n {
            let tag = if i + 1 == n { "// @req(LAST)\n" } else { "" };
            source += &format!(
                "{tag}it(`gives ${{mk(\"t{i}\")}} back`, () => {{ assert.equal(1 + 1, 2); }});\n"
            );
            said += &format!("ok {} - a {}{i}\n", i + 2, "b ".repeat(200));
        }
        write(dir, "a.test.mjs", &source);
        credits(dir, "node --test", &said, false, ["FIRST", "LAST"])
    };
    // No result can have its title, which is seen as long as all are read.
    assert_eq!(run(3), [Observation::Passed, Observation::NotObserved]);
    assert_eq!(run(150), [Observation::Passed, Observation::Ambiguous]);
}

// A test whose name is computed was "never observed running" although the
// results had it, under a name that the source does not write out; and a name
// with an escape was compared as it is written.
// @req(CP-76)
#[test]
fn a_test_without_a_known_name_is_not_said_to_have_been_left_out() {
    check(include_str!("data/rc9_match/names.txt"), 32);
}

// node's JUnit report has a test with subtests as a suite, so it was "never
// observed running" beside another result of its title; an empty suite is a
// test there, and gave its credit to one that did not run; and the skip of a
// suite was taken for that of a test.
// @req(CP-76)
#[test]
fn a_suite_and_a_test_of_one_title_are_told_apart() {
    check(include_str!("data/rc9_match/suites.txt"), 13);
}

// `path.basename(f, ".json")` was read as a file that is not there, so that
// no flat test of the project had credit; and a command that was imported by
// another name was not seen at all.
// @req(CP-76)
#[test]
fn only_what_is_read_can_be_a_file_that_is_not_there() {
    check(include_str!("data/rc9_match/reads.txt"), 12);
}

// A row of a Go table that leaves its name out has the empty one, which Go
// numbers: a row that was skipped had the credit of its neighbour.
// @req(CP-76)
#[test]
fn rows_without_a_name_are_numbered_together() {
    check(include_str!("data/rc9_match/rows.txt"), 7);
}

// A pass made up for a skip of any test with the same bare name: of a class
// that has a mixin's method, of a module that Ruby includes, or of a subtest
// that Go or the source itself numbers.
// @req(CP-76)
#[test]
fn a_pass_makes_up_for_a_skip_only_of_the_same_test() {
    check(include_str!("data/rc9_match/skips.txt"), 22);
}

// One title that is worked out took the credit of every flat test as soon as
// any module in reach asked a server or ran a command; and a suite of the
// same title that of a test, although TAP says which of the two each is.
// @req(CP-76)
#[test]
fn a_title_takes_credit_only_when_its_own_value_can_be_that() {
    check(include_str!("data/rc9_match/titles.txt"), 20);
}

/// A made project, whose tests have the tags `T-0`, `T-1` and so on.
#[derive(Default)]
struct Made {
    name: String,
    files: Vec<(String, String)>,
    command: &'static str,
    /// What the runner prints, or a report that it writes.
    console: String,
    report: String,
    /// Of each test, whether it ran.
    ran: Vec<bool>,
    /// Those that must be credited: nothing else can have made their result.
    alone: Vec<usize>,
}

/// The wrong credits, and the credits that are missing.
fn judge(made: &Made) -> Vec<String> {
    judge_in(made).0
}

/// [`judge`], and how long it took to match the results.
fn judge_in(made: &Made) -> (Vec<String>, f64) {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (path, text) in &made.files {
        write(dir, path, text);
    }
    let (_, analyses) = codeproof::analyzer::analyze_repo(dir, &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    let observed = if made.report.is_empty() {
        parse_observed_tests_in(Some(dir), &made.console, "", true)
    } else {
        write(dir, "out.xml", &made.report);
        let all = ["out.xml".to_string()];
        let since = std::time::SystemTime::UNIX_EPOCH;
        codeproof::results_import::import(dir, &all, since).observed
    };
    let mut wrong = Vec::new();
    let Some(observed) = observed else {
        return (vec![format!("{}: no results are read", made.name)], 0.0);
    };
    let start = seconds();
    let matches = match_results_of(Some(dir), Some(made.command), &observed, &tests);
    let took = seconds() - start;
    for (i, ran) in made.ran.iter().enumerate() {
        let tag = format!("T-{i}");
        let test = tests.iter().find(|t| t.requirement_ids.contains(&tag));
        let test = test.unwrap_or_else(|| panic!("{}: no test has {tag}", made.name));
        let said = matches.of(test);
        let why = matches.why(test);
        let is = if said == Observation::Passed && !ran {
            "did not run"
        } else if said == Observation::Failed {
            "did not fail"
        } else if made.alone.contains(&i) && said != Observation::Passed {
            "ran, and nothing else can have made its result"
        } else {
            continue;
        };
        wrong.push(format!(
            "{}: {tag} is {said:?} and {is}: {why:?}",
            made.name
        ));
    }
    (wrong, took)
}

/// Judges all that the test `name` makes, in a process without git: these
/// projects are in no repository, and that is asked twice of each.
fn judge_all(name: &str, all: &[Made], least: usize) {
    assert!(all.len() >= least, "{} layouts", all.len());
    if !served::is_without_git() {
        return served::again_without_git(name);
    }
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for part in all.chunks(all.len().div_ceil(4)) {
            let wrong = &wrong;
            s.spawn(move || {
                for made in part {
                    wrong.lock().unwrap().extend(judge(made));
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// What a test did.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Did {
    Pass,
    Skip,
    /// Its file was not run.
    Nothing,
}
const DID: [Did; 3] = [Did::Pass, Did::Skip, Did::Nothing];

// Two calls of `test`, each written in one of several ways, in suites or not.
// @req(CP-76)
#[test]
fn no_layout_of_two_titles_credits_the_wrong_one() {
    // How a title is written; the titles that it has; and whether one can see
    // in the source that it is never `refunds`.
    let ways: [(&str, &str, &[&str], bool); 11] = [
        (
            "literal",
            "TAG\nit(\"refunds\", OPT() => { BODY });\n",
            &["refunds"],
            false,
        ),
        (
            "constant",
            "const REFUNDS = \"refunds\";\nTAG\nit(REFUNDS, OPT() => { BODY });\n",
            &["refunds"],
            false,
        ),
        (
            "list",
            "for (const n of [\"zero\", \"refunds\"]) {\n  TAG\n  it(n, OPT() => { BODY });\n}\n",
            &["zero", "refunds"],
            false,
        ),
        (
            "other list",
            "for (const n of [\"one\", \"two\"]) {\n  TAG\n  it(n, OPT() => { BODY });\n}\n",
            &["one", "two"],
            true,
        ),
        (
            "json",
            "for (const c of JSON.parse(fs.readFileSync(\"cases.json\"))) {\n  TAG\n  it(c.name, OPT() => { BODY });\n}\n",
            &["zero"],
            true,
        ),
        (
            "json that has it",
            "for (const c of JSON.parse(fs.readFileSync(\"found.json\"))) {\n  TAG\n  it(c.name, OPT() => { BODY });\n}\n",
            &["refunds"],
            false,
        ),
        (
            "template",
            "for (const k of Object.keys(all)) {\n  TAG\n  it(`${k}funds`, OPT() => { BODY });\n}\n",
            &["refunds"],
            false,
        ),
        (
            "other template",
            "for (const k of Object.keys(all)) {\n  TAG\n  it(`keeps ${k}`, OPT() => { BODY });\n}\n",
            &["keeps it"],
            true,
        ),
        (
            "helper",
            "function check(name) {\n  TAG\n  it(name, OPT() => { BODY });\n}\ncheck(\"refunds\");\n",
            &["refunds"],
            false,
        ),
        // Nothing reads these; Vitest says of which file a result is.
        (
            "joined",
            "TAG\nit([\"re\", \"funds\"].join(\"\"), OPT() => { BODY });\n",
            &["refunds"],
            false,
        ),
        (
            "function",
            "function refunds() {}\nTAG\nit(refunds, OPT() => { BODY });\n",
            &["refunds"],
            false,
        ),
    ];
    const NOT_READ: usize = 9;
    let head = "import { describe, it } from \"node:test\";\nimport assert from \"node:assert\";\nimport fs from \"node:fs\";\nimport { all, refund } from \"./pay.mjs\";\n";
    let write_test = |way: usize, suite: &str, tag: usize, did: Did| {
        let text = ways[way]
            .1
            .replace("TAG", &format!("// @req(T-{tag})"))
            .replace(
                "OPT",
                if did == Did::Skip {
                    "{ skip: !process.env.DB }, "
                } else {
                    ""
                },
            )
            .replace("BODY", "assert.equal(refund(2), -2);");
        match suite {
            "" => text,
            _ => format!("describe(\"{suite}\", () => {{\n{text}}});\n"),
        }
    };
    // In TAP, a suite has its tests before its own line; in JUnit around them.
    let say = |tap: bool, titles: &[&str], suite: &str, did: Did| -> String {
        let mut out = String::new();
        if did == Did::Nothing {
            return out;
        }
        let pad = if suite.is_empty() { "" } else { "    " };
        for (i, t) in titles.iter().enumerate() {
            let n = i + 1;
            out += &match (tap, did) {
                (true, Did::Skip) => format!("{pad}# Subtest: {t}\n{pad}ok {n} - {t} # SKIP\n"),
                (true, _) => format!("{pad}# Subtest: {t}\n{pad}ok {n} - {t}\n"),
                (false, Did::Skip) => format!(
                    "<testcase name=\"{t}\" time=\"0.001\" classname=\"test\">\n<skipped type=\"skipped\" message=\"true\"/>\n</testcase>\n"
                ),
                (false, _) => {
                    format!("<testcase name=\"{t}\" time=\"0.001\" classname=\"test\"/>\n")
                }
            };
        }
        let n = titles.len();
        match (tap, suite) {
            (_, "") => out,
            (true, _) => format!("# Subtest: {suite}\n{out}    1..{n}\nok 1 - {suite}\n"),
            (false, _) => {
                format!("<testsuite name=\"{suite}\" tests=\"{n}\">\n{out}</testsuite>\n")
            }
        }
    };
    // Vitest has the suites in the name, and the file as the class.
    let say_file = |file: &str, titles: &[&str], suite: &str, did: Did| -> String {
        let skip = if did == Did::Skip { "<skipped/>" } else { "" };
        let of = |t: &&str| {
            let name = match suite {
                "" => (*t).to_string(),
                _ => format!("{suite} &gt; {t}"),
            };
            format!(
                "<testcase classname=\"{file}\" name=\"{name}\" time=\"0.001\">{skip}</testcase>\n"
            )
        };
        let listed = titles.iter().filter(|_| did != Did::Nothing);
        listed.map(of).collect()
    };
    let mut all = Vec::new();
    for a in 0..ways.len() {
        for b in 0..ways.len() {
            for (sa, sb) in [("", ""), ("pay", "pay"), ("fees", "pay"), ("", "pay")] {
                for (n, did) in DID.into_iter().enumerate() {
                    let by_file = a.max(b) >= NOT_READ || (a + b + sb.len() + n) % 4 == 0;
                    // One of the two ran, the other did not, or both did.
                    for (da, db) in [(Did::Pass, did), (did, Did::Pass)] {
                        // The tables are crossed, not multiplied out.
                        let one_file = (a + b + n) % 3 == 0;
                        let head = if by_file {
                            head.replace("node:test", "vitest")
                        } else {
                            head.to_string()
                        };
                        let tap = (a * 2 + b + sa.len() + n) % 2 == 0;
                        if one_file && did == Did::Nothing {
                            continue;
                        }
                        let (one, two) = (write_test(a, sa, 0, da), write_test(b, sb, 1, db));
                        let mut files = vec![(
                            "pay.mjs".to_string(),
                            "export const refund = (n) => 0 - n;\nexport const all = { re: 1 };\n"
                                .to_string(),
                        )];
                        files.push(("cases.json".into(), "[{ \"name\": \"zero\" }]\n".into()));
                        // Or it is made by the run, and nobody knows what it has.
                        let is_there = (a + b * 2 + n) % 3 == 0;
                        if is_there {
                            files.push((
                                "found.json".into(),
                                "[{ \"name\": \"refunds\" }]\n".into(),
                            ));
                        }
                        if one_file {
                            // In blocks, as both can have a constant.
                            files.push((
                                "a.test.mjs".into(),
                                format!("{head}{{\n{one}}}\n{{\n{two}}}\n"),
                            ));
                        } else {
                            files.push(("a.test.mjs".into(), format!("{head}{one}")));
                            files.push(("b.test.mjs".into(), format!("{head}{two}")));
                        }
                        let said = say(tap, ways[a].2, sa, da) + &say(tap, ways[b].2, sb, db);
                        // What the source says of the two is enough to tell them
                        // apart: the titles that they have, or their suites.
                        let read = |w: usize| {
                            w < NOT_READ
                                && !ways[w].0.starts_with("json")
                                && !ways[w].0.contains("template")
                        };
                        // A result that is in no suite does not say so.
                        let shown = |s: &str, d: Did| !s.is_empty() && d != Did::Nothing;
                        let apart = sa != sb && (shown(sa, da) || shown(sb, db));
                        let is_alone = |one: usize, other: usize| {
                            let other_title = match (ways[one].0, ways[other].0) {
                                // It has a title that no file of the project shows.
                                (_, "json that has it") => false,
                                // Nor does one see any of this one.
                                (_, "joined") => false,
                                // Both have `zero`, or a text that is written
                                // elsewhere can be in the data.
                                ("list" | "helper" | "constant", "json") => false,
                                _ => ways[one].3 != ways[other].3,
                            };
                            if by_file && !one_file {
                                return read(one);
                            }
                            // Who calls a function with a test is not followed.
                            read(one) && (other_title || apart && ways[other].0 != "helper")
                        };
                        let mut alone = Vec::new();
                        if da == Did::Pass && is_alone(a, b) {
                            alone.push(0);
                        }
                        if db == Did::Pass && is_alone(b, a) {
                            alone.push(1);
                        }
                        all.push(Made {
                            name: format!("{} in `{sa}` {da:?}, {} in `{sb}` {db:?}, one file: {one_file}, tap: {tap}, vitest: {by_file}", ways[a].0, ways[b].0),
                            files,
                            command: if by_file { "vitest run --reporter=junit" } else { "node --test" },
                            console: if tap && !by_file { format!("TAP version 13\n{said}1..2\n") } else { String::new() },
                            report: if by_file {
                                let mut of = [("a.test.mjs", String::new()), ("b.test.mjs", String::new())];
                                of[0].1 += &say_file("a.test.mjs", ways[a].2, sa, da);
                                let two = usize::from(!one_file);
                                let file = of[two].0;
                                of[two].1 += &say_file(file, ways[b].2, sb, db);
                                let suites = of.iter().filter(|(_, cases)| !cases.is_empty());
                                let suites: String = suites
                                    .map(|(f, cases)| format!("<testsuite name=\"{f}\">\n{cases}</testsuite>\n"))
                                    .collect();
                                format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"vitest tests\">\n{suites}</testsuites>\n")
                            } else if tap { String::new() } else { format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuites>\n{said}</testsuites>\n") },
                            ran: vec![da == Did::Pass, db == Did::Pass],
                            alone,
                        });
                    }
                }
            }
        }
    }
    judge_all("no_layout_of_two_titles_credits_the_wrong_one", &all, 1000);
}

// Two Python classes that have a test of one name, their own or from a base.
// @req(CP-76)
#[test]
fn no_layout_of_two_classes_credits_the_wrong_one() {
    let method = |tag: usize, did: Did, tab: &str| {
        let skip = if did == Did::Skip {
            format!("{tab}@pytest.mark.skipif(True, reason=\"db\")\n")
        } else {
            String::new()
        };
        format!(
            "{tab}# @req(T-{tag})\n{skip}{tab}def test_refund({}):\n{tab}    assert refund(2) == -2\n",
            if tab.is_empty() { "" } else { "self" }
        )
    };
    let head = "import pytest\nfrom shop.pay import refund\n\n\n";
    // The file of each, and the class; what is `Base` is inherited there.
    let places = [
        ("tests/test_store.py", "TestStore"),
        ("svc/tests/test_store.py", "TestStore"),
        ("svc/tests/test_store.py", "TestOther"),
        ("svc/tests/test_other.py", "TestStore"),
        ("tests/test_store.py", ""),
        ("svc/tests/test_store.py", ""),
    ];
    let bases = [
        "",
        "from .base import StoreTests",
        "from {}.base import StoreTests",
        "from {} import base",
    ];
    let mut all = Vec::new();
    for (a, &(fa, ca)) in places.iter().enumerate() {
        for &(fb, cb) in &places[a + 1..] {
            for base in bases {
                for did in DID {
                    for (da, db) in [(Did::Pass, did), (did, Did::Pass)] {
                        for (form, below) in [
                            ("console", false),
                            ("xunit2", false),
                            ("xunit1", false),
                            ("console", true),
                        ] {
                            // From `svc`, only what is there runs.
                            if below
                                && (!fa.starts_with("svc/") && da != Did::Nothing
                                    || !fb.starts_with("svc/") && db != Did::Nothing)
                            {
                                continue;
                            }
                            let mut files: Vec<(String, String)> =
                                ["shop", "tests", "svc", "svc/tests"]
                                    .iter()
                                    .map(|d| (format!("{d}/__init__.py"), String::new()))
                                    .collect();
                            files.push((
                                "shop/pay.py".into(),
                                "def refund(n):\n    return 0 - n\n".into(),
                            ));
                            let mut texts: Vec<(&str, String)> = Vec::new();
                            for (i, (f, c, d)) in
                                [(fa, ca, da), (fb, cb, db)].into_iter().enumerate()
                            {
                                let dir = f.rsplit_once('/').unwrap().0;
                                let text = if c.is_empty() {
                                    method(i, d, "") + "\n\n"
                                } else if base.is_empty()
                                    || (dir == "tests") == (i == 1)
                                        && fa.rsplit_once('/').unwrap().0
                                            == fb.rsplit_once('/').unwrap().0
                                {
                                    format!("class {c}:\n{}\n\n", method(i, d, "    "))
                                } else {
                                    let path = format!("{dir}/base.py");
                                    if files.iter().any(|(p, _)| *p == path) {
                                        format!("class {c}:\n{}\n\n", method(i, d, "    "))
                                    } else {
                                        files.push((
                                            path,
                                            format!(
                                                "{head}class StoreTests:\n{}",
                                                method(i, d, "    ")
                                            ),
                                        ));
                                        let import = base.replace("{}", &dir.replace('/', "."));
                                        let name = if base.ends_with("import base") {
                                            "base.StoreTests"
                                        } else {
                                            "StoreTests"
                                        };
                                        format!("{import}\n\n\nclass {c}({name}):\n    pass\n\n\n")
                                    }
                                };
                                match texts.iter_mut().find(|(p, _)| *p == f) {
                                    Some((_, t)) => *t += &text,
                                    None => texts.push((f, format!("{head}{text}"))),
                                }
                            }
                            files.extend(texts.into_iter().map(|(p, t)| (p.to_string(), t)));
                            let mut said = String::new();
                            for (f, c, d) in [(fa, ca, da), (fb, cb, db)] {
                                if d == Did::Nothing {
                                    continue;
                                }
                                let path = if below {
                                    f.strip_prefix("svc/").unwrap()
                                } else {
                                    f
                                };
                                let module = path.trim_end_matches(".py").replace('/', ".");
                                let class = if c.is_empty() {
                                    module
                                } else {
                                    format!("{module}.{c}")
                                };
                                let sep = if c.is_empty() { "" } else { "::" };
                                said += &match (form, d) {
                                    ("console", Did::Skip) => {
                                        format!("{path}::{c}{sep}test_refund SKIPPED (db) [ 50%]\n")
                                    }
                                    ("console", _) => {
                                        format!("{path}::{c}{sep}test_refund PASSED [ 50%]\n")
                                    }
                                    (_, d) => {
                                        let place = if form == "xunit1" {
                                            format!(" file=\"{path}\" line=\"6\"")
                                        } else {
                                            String::new()
                                        };
                                        let skip = if d == Did::Skip {
                                            "<skipped type=\"pytest.skip\" message=\"db\"></skipped>"
                                        } else {
                                            ""
                                        };
                                        format!(
                                            "<testcase classname=\"{class}\" name=\"test_refund\"{place} time=\"0.001\">{skip}</testcase>"
                                        )
                                    }
                                };
                            }
                            let console = form == "console";
                            let ran = vec![da == Did::Pass, db == Did::Pass];
                            // From the root each result has its whole path.
                            let alone = if below {
                                Vec::new()
                            } else {
                                (0..2).filter(|&i| ran[i]).collect()
                            };
                            all.push(Made {
                                name: format!("{fa} {ca} {da:?}, {fb} {cb} {db:?}, `{base}`, {form}, below: {below}"),
                                files,
                                command: if below { "cd svc && python3 -m pytest -v tests" } else { "python3 -m pytest -v" },
                                console: if console { format!("============================= test session starts ==============================\ncollected 2 items\n\n{said}\n============================== 2 passed in 0.01s ===============================\n") } else { String::new() },
                                report: if console { String::new() } else { format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><testsuites name=\"pytest tests\"><testsuite name=\"pytest\" errors=\"0\" failures=\"0\" skipped=\"0\" tests=\"2\" time=\"0.01\">{said}</testsuite></testsuites>") },
                                ran,
                                alone,
                            });
                        }
                    }
                }
            }
        }
    }
    judge_all("no_layout_of_two_classes_credits_the_wrong_one", &all, 500);
}

// The file that a crate declares as a module, and one that looks like it.
// @req(CP-76)
#[test]
fn no_layout_of_a_module_credits_the_wrong_file() {
    let test = |tag: usize| {
        format!(
            "use super::*;\n// @req(T-{tag})\n#[test]\nfn refund_is_negative() {{\n    assert_eq!(refund(2), -2);\n}}\n"
        )
    };
    let pay = "pub fn refund(n: i64) -> i64 {\n    0 - n\n}\n";
    // The declaration in `pay.rs`, where its test is, and whether a file that
    // CodeProof reads says so.
    let declared: [(&str, &str); 9] = [
        ("#[cfg(test)]\nmod tests;\n", "tests.rs"),
        (
            "#[cfg(test)]\n#[path = \"pay_test.rs\"]\nmod tests;\n",
            "pay_test.rs",
        ),
        (
            "#[path = \"pay_test.rs\"]\n#[cfg(test)]\nmod tests;\n",
            "pay_test.rs",
        ),
        (
            "#[cfg(test)]\n#[cfg_attr(all(), path = \"pay_test.rs\")]\nmod tests;\n",
            "pay_test.rs",
        ),
        (
            "#[cfg(test)]\n#[cfg_attr(any(), path = \"old.rs\")]\n#[cfg_attr(test, path = \"pay_test.rs\")]\nmod tests;\n",
            "pay_test.rs",
        ),
        (
            "#[cfg(test)]\nmod tests {\n    include!(\"pay_test.rs\");\n}\n",
            "pay_test.rs",
        ),
        ("#[cfg(test)]\nmod tests {\nTEST}\n", "pay.rs"),
        (
            "// mod tests;\n#[cfg(test)]\nmod tests {\nTEST}\n",
            "pay.rs",
        ),
        (
            "#[cfg(any())]\nmod tests;\n#[cfg(all(test, not(any())))]\n#[path = \"pay_test.rs\"]\nmod tests;\n",
            "pay_test.rs",
        ),
    ];
    let mut all = Vec::new();
    for (as_dir, root) in [
        (false, "src/lib.rs"),
        (true, "src/lib.rs"),
        (false, "src/main.rs"),
    ] {
        for (text, its) in declared {
            // The files where a directory is not looked into.
            let module = if as_dir {
                "src/pay/mod.rs"
            } else {
                "src/pay.rs"
            };
            let by_path = if as_dir { "src/pay/" } else { "src/" };
            let own = match its {
                "pay.rs" => module.to_string(),
                "tests.rs" => "src/pay/tests.rs".to_string(),
                f => format!("{by_path}{f}"),
            };
            for other in [
                "src/pay/tests.rs",
                "src/pay/tests/mod.rs",
                "src/tests.rs",
                "src/pay_test.rs",
                "src/pay/pay_test.rs",
                "tests/pay/tests.rs",
            ] {
                // Two files of one module do not compile.
                if other == own || own == "src/pay/tests.rs" && other == "src/pay/tests/mod.rs" {
                    continue;
                }
                let mut files = vec![
                    (
                        "Cargo.toml".to_string(),
                        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
                            .to_string(),
                    ),
                    (
                        root.to_string(),
                        if root.ends_with("main.rs") {
                            "mod pay;\nfn main() {}\n"
                        } else {
                            "pub mod pay;\n"
                        }
                        .to_string(),
                    ),
                    (
                        module.to_string(),
                        format!("{pay}{}", text.replace("TEST", &test(0))),
                    ),
                    (other.to_string(), test(1)),
                ];
                if own != module {
                    files.push((own.clone(), test(0)));
                }
                all.push(Made {
                    name: format!("{text:?} in {module} of {root}, beside {other}"),
                    files,
                    command: "cargo test",
                    console: format!("     Running unittests {root} (target/debug/deps/shop-0123456789abcdef)\n\nrunning 1 test\ntest pay::tests::refund_is_negative ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n"),
                    ran: vec![true, false],
                    alone: vec![0],
                    ..Made::default()
                });
            }
        }
    }
    judge_all("no_layout_of_a_module_credits_the_wrong_file", &all, 100);
}

// Go packages with a test of one name, one of which is not in the list, and
// Java classes with bases of one name.
// @req(CP-76)
#[test]
fn no_layout_of_two_packages_credits_the_wrong_one() {
    let mut all = Vec::new();
    let go = |package: &str, tag: usize| {
        format!(
            "package {package}\n\nimport \"testing\"\n\n// @req(T-{tag})\nfunc TestRefund(t *testing.T) {{\n\tif Refund(2) != -2 {{\n\t\tt.Fatal(\"no\")\n\t}}\n}}\n"
        )
    };
    for (da, db) in [
        ("a/pay", "b/pay"),
        ("a/pay", "b/fees"),
        ("a", "a/b"),
        ("", "a"),
    ] {
        for did in DID {
            for (one, two) in [(Did::Pass, did), (did, Did::Pass)] {
                // Whole paths, the last part of each, or none.
                for form in ["whole", "last", "none", "text"] {
                    let mut said = String::new();
                    let mut names = Vec::new();
                    let mut files = vec![(
                        "go.mod".to_string(),
                        "module example.org/shop\n\ngo 1.24\n".to_string(),
                    )];
                    for (i, (d, did)) in [(da, one), (db, two)].into_iter().enumerate() {
                        let whole = if d.is_empty() {
                            "example.org/shop".to_string()
                        } else {
                            format!("example.org/shop/{d}")
                        };
                        let last = whole.rsplit('/').next().unwrap().to_string();
                        let at = if d.is_empty() {
                            String::new()
                        } else {
                            format!("{d}/")
                        };
                        files.push((
                            format!("{at}pay.go"),
                            format!("package {last}\n\nfunc Refund(n int) int {{ return -n }}\n"),
                        ));
                        files.push((format!("{at}pay_test.go"), go(&last, i)));
                        let class = match form {
                            "whole" => whole.clone(),
                            "last" => last.clone(),
                            _ => String::new(),
                        };
                        names.push(class.clone());
                        let skip = if did == Did::Skip {
                            "<skipped message=\"db\"></skipped>"
                        } else {
                            ""
                        };
                        let word = if did == Did::Skip { "SKIP" } else { "PASS" };
                        if did != Did::Nothing {
                            said += &if form == "text" {
                                format!(
                                    "=== RUN   TestRefund\n--- {word}: TestRefund (0.00s)\nPASS\nok  \t{whole}\t0.002s\n"
                                )
                            } else {
                                format!(
                                    "<testsuite name=\"{class}\" tests=\"1\"><testcase classname=\"{class}\" name=\"TestRefund\" time=\"0.001\">{skip}</testcase></testsuite>\n"
                                )
                            };
                        }
                    }
                    let ran = vec![one == Did::Pass, two == Did::Pass];
                    let apart = form == "text" || !names[0].is_empty() && names[0] != names[1];
                    let text = form == "text";
                    all.push(Made {
                        name: format!("go: {da} {one:?}, {db} {two:?}, {form}"),
                        files,
                        command: "go test -v ./...",
                        console: if text { said.clone() } else { String::new() },
                        report: if text { String::new() } else { format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites>\n{said}</testsuites>\n") },
                        alone: if apart { (0..2).filter(|&i| ran[i]).collect() } else { Vec::new() },
                        ran,
                    });
                }
            }
        }
    }
    // The heir's package and import, and the base that it has by that.
    let java = |package: &str, import: &str, class: &str, body: &str| {
        format!(
            "package {package};\n\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.*;\n{import}\n{class} {{\n{body}}}\n"
        )
    };
    let body = |tag: usize| {
        format!(
            "    // @req(T-{tag})\n    @Test\n    void refund() {{\n        assertEquals(-2, new Pay().refund(2));\n    }}\n"
        )
    };
    for (package, import, base, of) in [
        ("com.billing", "", "StoreContract", 0),
        ("com.orders", "", "StoreContract", 1),
        (
            "com.shop",
            "import com.billing.StoreContract;\n",
            "StoreContract",
            0,
        ),
        (
            "com.shop",
            "import com.orders.StoreContract;\n",
            "StoreContract",
            1,
        ),
        (
            "com.billing",
            "import com.orders.StoreContract;\n",
            "StoreContract",
            1,
        ),
        ("com.billing", "", "com.orders.StoreContract", 1),
        ("com.shop", "", "com.billing.StoreContract", 0),
        ("com.shop", "import com.billing.*;\n", "StoreContract", 0),
    ] {
        for deep in [false, true] {
            let mut files = Vec::new();
            for (i, p) in ["billing", "orders"].into_iter().enumerate() {
                let at = format!("src/test/java/com/{p}");
                let package = format!("com.{p}");
                if deep {
                    files.push((
                        format!("{at}/StoreContract.java"),
                        java(
                            &package,
                            "",
                            "public abstract class StoreContract extends Contract",
                            "",
                        ),
                    ));
                    files.push((
                        format!("{at}/Contract.java"),
                        java(&package, "", "public abstract class Contract", &body(i)),
                    ));
                } else {
                    files.push((
                        format!("{at}/StoreContract.java"),
                        java(
                            &package,
                            "",
                            "public abstract class StoreContract",
                            &body(i),
                        ),
                    ));
                }
            }
            let at = package.replace('.', "/");
            files.push((
                format!("src/test/java/{at}/MemStoreTest.java"),
                java(
                    package,
                    import,
                    &format!("class MemStoreTest extends {base}"),
                    "",
                ),
            ));
            all.push(Made {
                name: format!("java: {package} {import:?} {base}, deep: {deep}"),
                files,
                command: "mvn test",
                report: format!("<?xml version=\"1.0\"?>\n<testsuite name=\"{package}.MemStoreTest\" tests=\"1\" failures=\"0\" errors=\"0\" skipped=\"0\">\n<testcase name=\"refund\" classname=\"{package}.MemStoreTest\" time=\"0.01\"/>\n</testsuite>\n"),
                ran: vec![of == 0, of == 1],
                alone: vec![of],
                ..Made::default()
            });
        }
    }
    judge_all("no_layout_of_two_packages_credits_the_wrong_one", &all, 100);
}

// A Go result that has only the last part of its package was credited although
// a package without a test in the list, one that `exclude` names say, can have
// made it.
// @req(CP-76)
#[test]
fn a_package_that_is_not_in_the_list_can_have_made_a_result() {
    let test = |package: &str| {
        format!(
            "package {package}\n\nimport \"testing\"\n\nfunc TestRefund(t *testing.T) {{\n\tif 1+1 != 2 {{\n\t\tt.Fatal(\"no\")\n\t}}\n}}\n"
        )
    };
    for (other, said, expected) in [
        ("old/pay", "pay", Observation::Ambiguous),
        ("old/pay", "", Observation::Ambiguous),
        ("old/pay", "example.org/shop/pay", Observation::Passed),
        ("old/fees", "pay", Observation::Passed),
        ("old/fees", "", Observation::Ambiguous),
        // Go looks for no package there.
        ("old/testdata/pay", "pay", Observation::Passed),
        ("vendor/pay", "", Observation::Passed),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        write(dir, "go.mod", "module example.org/shop\n\ngo 1.24\n");
        write(dir, "pay/pay_test.go", &test("pay"));
        let last = other.rsplit('/').next().unwrap();
        write(dir, &format!("{other}/pay_test.go"), &test(last));
        write(
            dir,
            "out.xml",
            &format!(
                "<testsuites><testsuite name=\"{said}\" tests=\"1\"><testcase classname=\"{said}\" name=\"TestRefund\" time=\"0.001\"/></testsuite></testsuites>\n"
            ),
        );
        let (_, analyses) = codeproof::analyzer::analyze_repo(dir, &Default::default()).unwrap();
        let mut tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
        tests.retain(|t| t.file == "pay/pay_test.go");
        let since = std::time::SystemTime::UNIX_EPOCH;
        let all = ["out.xml".to_string()];
        let observed = codeproof::results_import::import(dir, &all, since).observed;
        let matches =
            match_results_of(Some(dir), Some("go test ./..."), &observed.unwrap(), &tests);
        assert_eq!(matches.of(&tests[0]), expected, "{other}, `{said}`");
        if expected == Observation::Ambiguous {
            let why = matches.why(&tests[0]).unwrap_or_default();
            assert!(why.contains("go test -json"), "{other}, `{said}`: {why}");
        }
    }
}

/// The time that this thread has worked: other tests run at the same time.
#[cfg(unix)]
fn seconds() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the clock is one that every Unix has, and `t` is written to.
    let said = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    assert_eq!(said, 0);
    t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
}

#[cfg(not(unix))]
fn seconds() -> f64 {
    static START: std::sync::LazyLock<std::time::Instant> =
        std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed().as_secs_f64()
}

/// Eight times the parts take less than 16 times as long: see
/// `stays_linear` in `tests/v100_rc7_outputs_tests.rs`.
fn stays_linear(case: impl Fn(usize) -> Made) {
    let (small, large) = (case(300), case(2400));
    let (mut few, mut many) = (f64::MAX, f64::MAX);
    for _ in 0..3 {
        for (made, best) in [(&small, &mut few), (&large, &mut many)] {
            let (wrong, took) = judge_in(made);
            assert!(wrong.is_empty(), "{}", wrong.join("\n"));
            *best = best.min(took);
        }
        eprintln!("{}: {few:.2} s for 300, {many:.2} s for 2400", small.name);
        if many < 16.0 * few.max(0.02) {
            return;
        }
    }
    panic!("{}: {few} {many}", small.name);
}

// What looks for everything that can have made a result goes over each file,
// each test and each result once.
// @req(CP-76)
#[test]
fn the_makers_of_results_are_found_in_linear_time() {
    // Titles that are alike in two files, and one list that has all of them.
    stays_linear(|n| {
        let head = "import { describe, it } from \"node:test\";\nimport assert from \"node:assert\";\nimport { refund } from \"./pay.mjs\";\n";
        let (mut one, mut two) = (head.to_string(), head.to_string());
        let mut said = "TAP version 13\n".to_string();
        for i in 0..n {
            let tag = match i {
                0 => "// @req(T-0)\n",
                1 => "// @req(T-1)\n",
                _ => "",
            };
            one += &format!("{tag}it(\"case {i}\", () => {{ assert.equal(refund(2), -2); }});\n");
            // Any of them can be `case 1`.
            two += &format!(
                "for (const c of read{i}()) it(`case ${{c.name}}`, () => {{ assert.equal(refund(2), -2); }});\n"
            );
            said += &format!("ok {} - case {i}\n", i + 1);
        }
        two += "const names = [\"case 1\"];\nfor (const n of names) it(n, () => { assert.equal(refund(2), -2); });\n";
        Made {
            name: "titles".into(),
            files: vec![
                (
                    "pay.mjs".into(),
                    "export const refund = (n) => 0 - n;\n".into(),
                ),
                ("a.test.mjs".into(), one),
                ("b.test.mjs".into(), two),
            ],
            command: "node --test",
            console: said,
            ran: vec![true, false],
            ..Made::default()
        }
    });
    // Tests that have no result, with titles that are not known, and long
    // results that nothing explains: each was held against each.
    stays_linear(|n| {
        let mut one = "import { it } from \"node:test\";\nimport assert from \"node:assert\";\nconst mk = (s) => s.split(\"\").reverse().join(\"\");\n// @req(T-0)\nit(\"pays\", () => { assert.equal(1 + 1, 2); });\n// @req(T-1)\n"
            .to_string();
        let mut said = "TAP version 13\nok 1 - pays\n".to_string();
        for i in 0..n {
            one += &format!(
                "it(`a ${{mk(\"t{i}\")}} b ${{mk(\"u\")}} c`, {{ skip: !process.env.DB }}, () => {{ assert.equal(1 + 1, 2); }});\n"
            );
            said += &format!("ok {} - a {}{i}\n", i + 2, "b ".repeat(50));
        }
        Made {
            name: "unread".into(),
            files: vec![("a.test.mjs".into(), one)],
            command: "node --test",
            console: said,
            ran: vec![true, false],
            ..Made::default()
        }
    });
    // Titles that all go through one function: what that gives was worked out
    // for each of them from all the others.
    stays_linear(|n| {
        let head = "import { it } from \"node:test\";\nimport assert from \"node:assert\";\n";
        let mut one = head.to_string()
            + "// @req(T-0)\nit(\"pays\", () => { assert.equal(1 + 1, 2); });\nconst run = (t) => t;\n";
        for i in 0..n {
            one += &format!("it(run(name({i})), () => {{ assert.equal(1 + 1, 2); }});\n");
        }
        Made {
            name: "one function".into(),
            files: vec![("a.test.mjs".into(), one)],
            command: "node --test",
            console: "TAP version 13\nok 1 - pays\n1..1\n".into(),
            ran: vec![true],
            ..Made::default()
        }
    });
    // Heirs of one class, each in a file of its own.
    stays_linear(|n| {
        let head = "from pay import refund\n\n\n";
        let mut files = vec![
            ("tests/__init__.py".to_string(), String::new()),
            (
                "pay.py".to_string(),
                "def refund(n):\n    return 0 - n\n".to_string(),
            ),
            (
                "tests/base.py".to_string(),
                format!(
                    "{head}class StoreTests:\n    # @req(T-0)\n    def test_refund(self):\n        assert refund(2) == -2\n"
                ),
            ),
        ];
        let mut said =
            "============================= test session starts ==============================\n"
                .to_string();
        for i in 0..n {
            files.push((
                format!("tests/test_s{i}.py"),
                "from tests.base import StoreTests\n\n\nclass TestStore(StoreTests):\n    pass\n"
                    .to_string(),
            ));
            said += &format!("tests/test_s{i}.py::TestStore::test_refund PASSED [ 50%]\n");
        }
        Made {
            name: "heirs".into(),
            files,
            command: "pytest -v",
            console: said
                + &format!(
                    "============================== {n} passed in 0.01s ===============================\n"
                ),
            ran: vec![true],
            alone: vec![0],
            ..Made::default()
        }
    });
    // Modules in files of their own, each beside one that looks like it.
    stays_linear(|n| {
        let test =
            |tag: &str| format!("{tag}#[test]\nfn refunds() {{\n    assert_eq!(1 + 1, 2);\n}}\n");
        let mut lib = String::new();
        let mut files = vec![(
            "Cargo.toml".to_string(),
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_string(),
        )];
        let mut said = format!(
            "     Running unittests src/lib.rs (target/debug/deps/shop-0123456789abcdef)\n\nrunning {n} tests\n"
        );
        for i in 0..n {
            lib += &format!("#[path = \"own{i}.rs\"]\nmod m{i};\n");
            files.push((
                format!("src/own{i}.rs"),
                test(if i == 0 { "// @req(T-0)\n" } else { "" }),
            ));
            files.push((
                format!("src/m{i}.rs"),
                test(if i == 0 { "// @req(T-1)\n" } else { "" }),
            ));
            said += &format!("test m{i}::refunds ... ok\n");
        }
        files.push(("src/lib.rs".to_string(), lib));
        Made {
            name: "modules".into(),
            files,
            command: "cargo test",
            console: said
                + &format!(
                    "\ntest result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
                ),
            ran: vec![true, false],
            alone: vec![0],
            ..Made::default()
        }
    });
    // Go packages, in a report that has only the last part of their names.
    stays_linear(|n| {
        let mut files = vec![(
            "go.mod".to_string(),
            "module example.org/shop\n\ngo 1.24\n".to_string(),
        )];
        let mut said = String::new();
        for i in 0..n {
            let tag = if i == 0 { "// @req(T-0)\n" } else { "" };
            files.push((
                format!("p{i}/pay_test.go"),
                format!("package p{i}\n\nimport \"testing\"\n\n{tag}func TestRefund(t *testing.T) {{\n\tif 1+1 != 2 {{\n\t\tt.Fatal(\"no\")\n\t}}\n}}\n"),
            ));
            said += &format!(
                "<testsuite name=\"p{i}\" tests=\"1\"><testcase classname=\"p{i}\" name=\"TestRefund\" time=\"0.001\"></testcase></testsuite>\n"
            );
        }
        Made {
            name: "packages".into(),
            files,
            command: "go test -v ./...",
            report: format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites>\n{said}</testsuites>\n"
            ),
            ran: vec![true],
            alone: vec![0],
            ..Made::default()
        }
    });
}

/// Some of the places where `text` can end, others for each text and letter.
/// `observed_match::letters` tries all of them on each reader.
fn cuts(text: &str) -> impl Iterator<Item = usize> {
    const EVERY: usize = 29;
    let first = text.bytes().map(usize::from).sum::<usize>() % EVERY;
    (first..=text.len()).step_by(EVERY)
}

/// Runs `match_results_of` on a project over and over, each time with one of
/// its files cut off at another byte, from the front and from the back.
fn cut_everywhere(command: &str, files: &[(&str, String)], console: &str, report: &str) -> usize {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (path, text) in files {
        write(dir, path, text);
    }
    let (_, analyses) = codeproof::analyzer::analyze_repo(dir, &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    assert!(!tests.is_empty(), "{command}");
    let since = std::time::SystemTime::UNIX_EPOCH;
    let import = |bytes: &[u8]| {
        std::fs::write(dir.join("out.xml"), bytes).unwrap();
        codeproof::results_import::import(dir, &["out.xml".to_string()], since).observed
    };
    let all = [
        parse_observed_tests_in(Some(dir), console, "", true),
        Some(report)
            .filter(|r| !r.is_empty())
            .and_then(|r| import(r.as_bytes())),
    ];
    let all: Vec<_> = all.into_iter().flatten().collect();
    assert!(!all.is_empty(), "{command}");
    let mut runs = 0;
    let mut judge = |observed: &codeproof::model::ObservedTests| {
        match_results_of(Some(dir), Some(command), observed, &tests);
        runs += 1;
    };
    for (path, text) in files {
        for at in cuts(text) {
            for part in [&text.as_bytes()[..at], &text.as_bytes()[at..]] {
                std::fs::write(dir.join(path), part).unwrap();
                all.iter().for_each(&mut judge);
            }
        }
        write(dir, path, text);
    }
    for at in cuts(console) {
        for part in [&console.as_bytes()[..at], &console.as_bytes()[at..]] {
            let part = String::from_utf8_lossy(part);
            let observed = parse_observed_tests_in(Some(dir), &part, "", true);
            observed.iter().for_each(&mut judge);
        }
    }
    for at in cuts(report) {
        import(&report.as_bytes()[..at]).iter().for_each(&mut judge);
    }
    runs
}

#[path = "../src/observed_match/letters.rs"]
mod letters;

// A Python string that began with a letter of two bytes or more ended the
// whole run: three bytes were cut off to see whether it had three quotes.
// @req(CP-76)
#[test]
fn letters_of_several_bytes_are_read_wherever_a_text_ends() {
    use letters::*;
    let runs = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for letter in ["\u{e9}", "\u{20ac}", "\u{1f600}"] {
            let runs = &runs;
            s.spawn(move || {
                let fill = |text: &str| text.replace("~T\n", "\u{0}T\n").replace('~', letter).replace('\u{0}', "~");
                let go = |command: &str, files: &[(&str, &str)], console: &str, report: &str| {
                    let files: Vec<_> = files.iter().map(|(p, t)| (*p, fill(t))).collect();
                    let n = cut_everywhere(command, &files, &fill(console), &fill(report));
                    runs.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
                };
                go(
                    "cd . && pytest -v # ~",
                    &[("tests/test_pay.py", PYTHON), ("tests/base.py", BASE), ("pay.py", "def refund(n): return -n  # ~\nfee = '~'\n")],
                    "===== test session starts =====\ntests/test_pay.py::Test~::test_pay~ PASSED [ 50%]\ntests/test_pay.py::Test2::test_b~[~-a b] SKIPPED (~) [100%]\n===== 1 passed, 1 skipped in 0.01s =====\n",
                    "<testsuites><testsuite name=\"pytest\"><testcase classname=\"tests.test_pay.Test~\" name=\"test_pay~\"/><testcase classname=\"tests.test_pay.Test~\" name=\"test_b~[~]\"><skipped message=\"~\">~</skipped></testcase></testsuite></testsuites>",
                );
                go(
                    "node --test",
                    &[("a.test.mjs", JS), ("names.mjs", NAMES)],
                    "TAP version 13\n# Subtest: pays ~\nok 1 - pays ~\n  ---\n  type: 'test'\n  ...\n# Subtest: ~ ~ ~\n    # Subtest: a~\n    ok 1 - a~ # SKIP ~\n    1..1\nok 2 - ~ ~ ~\n1..2\n",
                    "<testsuites><testsuite name=\"~ ~ ~\" file=\"a.test.mjs\"><testcase name=\"pays ~\" classname=\"~ ~\"/><testcase name=\"a~\" classname=\"~ ~ ~\"/></testsuite></testsuites>",
                );
                go(
                    "cargo test",
                    &[("src/lib.rs", RUST), ("src/pay.rs", RUST_TEST), ("Cargo.toml", "[package]\nname = \"shop\" # ~\nversion = \"0.1.0\"\nedition = \"2024\"\n")],
                    "     Running unittests src/lib.rs (target/debug/deps/shop-0123456789abcdef)\n\nrunning 2 tests\ntest pay::tests::pays ... ok\ntest pay::tests::in~ ... ignored, ~\n\ntest result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
                    "",
                );
                go(
                    "go test -v ./...",
                    &[("pay/pay_test.go", GO), ("go.mod", "module example.org/shop // ~\n\ngo 1.24\n")],
                    "=== RUN   TestPay~\n=== RUN   TestPay~/in_~\n    pay_test.go:13: ~\n--- PASS: TestPay~ (0.00s)\n    --- SKIP: TestPay~/in_~ (0.00s)\nPASS\nok  \texample.org/shop/pay\t0.001s\n",
                    "<testsuites><testsuite name=\"pay\"><testcase classname=\"pay\" name=\"TestPay~\"/><testcase classname=\"pay\" name=\"TestPay~/in_~\"><skipped/></testcase></testsuite></testsuites>",
                );
                go(
                    "mvn test",
                    &[("src/test/java/a/PayTest.java", JAVA), ("src/test/java/b/Store.java", STORE)],
                    "",
                    "<testsuite name=\"shop~.a.PayTest\"><testcase classname=\"shop~.a.PayTest\" name=\"pays\"/><testcase classname=\"shop~.a.PayTest\" name=\"~\"/></testsuite>",
                );
                go(
                    "gradle test",
                    &[("src/test/kotlin/a/PayTest.kt", KOTLIN), ("src/test/kotlin/b/Store.kt", KSTORE)],
                    "",
                    "<testsuite name=\"shop~.a.PayTest\"><testcase classname=\"shop~.a.PayTest\" name=\"pays in ~()\"/></testsuite>",
                );
                go(
                    "dotnet test",
                    &[("PayTests.cs", CSHARP), ("Store.cs", CSTORE)],
                    "",
                    "<testsuites><testsuite name=\"x\"><testcase classname=\"Shop~.A.PayTests\" name=\"Pays(x: &quot;~&quot;)\"/></testsuite></testsuites>",
                );
                go(
                    "ruby -Itest test/pay_test.rb -v",
                    &[("test/pay_test.rb", RUBY), ("test/store~.rb", MIX)],
                    "",
                    "<testsuite name=\"PayTest\"><testcase classname=\"PayTest\" name=\"test_pays\"/></testsuite>",
                );
            });
        }
    });
    let runs = runs.into_inner();
    eprintln!("{runs} runs");
    assert!(runs > 1_000, "{runs} runs");
}

// The names that a result can have were each written out, so that a title of
// 40,000 words took more memory than the machine has.
// @req(CP-76)
#[test]
fn a_name_of_any_length_is_read() {
    let words = "ab ".repeat(100_000);
    let made = Made {
        name: "a long title".into(),
        files: vec![(
            "a.test.mjs".into(),
            "import { it } from \"node:test\";\nimport assert from \"node:assert\";\n// @req(T-0)\nit(\"pays\", () => { assert.equal(1 + 1, 2); });\n// @req(T-1)\nit(\"WORDS\", () => { assert.equal(1 + 1, 2); });\nfor (const n of [1]) it(`${n}`, () => { assert.equal(n, 1); });\n".replace("WORDS", words.trim()),
        )],
        command: "node --test",
        console: format!("TAP version 13\nok 1 - pays\nok 2 - {words}\nok 3 - 1\n1..3\n"),
        ran: vec![true, true],
        alone: vec![0, 1],
        ..Made::default()
    };
    let (wrong, took) = judge_in(&made);
    assert!(wrong.is_empty(), "{:.300}", wrong.join("\n"));
    // Written out, they are 15 GB.
    assert!(took < 60.0, "{took} s");
}

// Each module in others had the names of all that are around it: 2,000 took
// 600 MB. Those that are in more than 64 are not read, and a test there is
// not credited.
// @req(CP-76)
#[test]
fn modules_are_read_to_a_depth() {
    let test =
        |tag: &str| format!("// @req({tag})\n#[test]\nfn pays() {{ assert_eq!(1 + 1, 2); }}\n");
    let nested = |depth: usize, text: &str| "mod a {\n".repeat(depth) + text + &"}\n".repeat(depth);
    for (depth, inside, is_read) in [
        (3, true, true),
        (63, true, true),
        (70, true, false),
        (20_000, false, false),
    ] {
        let deep = nested(depth, &if inside { test("T-1") } else { String::new() });
        let path = "a::".repeat(depth) + "pays";
        let made = Made {
            name: format!("{depth} modules"),
            files: vec![
                (
                    "Cargo.toml".into(),
                    "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n".into(),
                ),
                (
                    "src/lib.rs".into(),
                    format!("{deep}mod tests {{\n{}}}\n", test("T-0")),
                ),
            ],
            command: "cargo test",
            console: format!(
                "     Running unittests src/lib.rs (target/debug/deps/shop-0123456789abcdef)\n\nrunning 2 tests\ntest tests::pays ... ok\n{}\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
                if inside {
                    format!("test {path} ... ok\n")
                } else {
                    String::new()
                }
            ),
            ran: if inside {
                vec![true, is_read]
            } else {
                vec![true]
            },
            alone: if is_read { vec![0, 1] } else { vec![0] },
            ..Made::default()
        };
        let (wrong, took) = judge_in(&made);
        assert!(wrong.is_empty(), "{:.500}", wrong.join("\n"));
        assert!(took < 20.0, "{depth}: {took} s");
    }
}
