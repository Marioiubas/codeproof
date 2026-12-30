//! 1.0.0-rc.12: whose a result is when one run is given tests of the project
//! and of its neighbours (CP-79, findings O1 to O5 of the 1.0.0-rc.11 audit).
//!
//! The repository has the members `a`, which is verified, and `b`, with a file
//! and a test of the same names. What the runners print is as pytest 9.1,
//! unittest of Python 3.12, go 1.24, node 22 and Minitest 5 printed it for
//! such a repository; no test needs one of them.

use codeproof::observed::{Observation, parse_observed_tests_in};
#[cfg(unix)]
use serde_json::{Value, json};
use std::path::Path;
#[cfg(unix)]
use std::process::Command;

const OWN: &str =
    "from shop import refund\n\n\n# @req(A-1)\ndef test_refund():\n    assert refund(9, 5) == 4\n";
const TWIN: &str = "def test_refund():\n    assert int(\"4\") == 4\n";
const OTHER: &str = "def test_other():\n    assert int(\"4\") == 4\n";
const INI: &str = "[pytest]\n";

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

#[cfg(unix)]
fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {o:?}");
}

/// Files, by path and text.
type Files<'a> = &'a [(&'a str, &'a str)];
/// The class of each result, whether it was skipped, and its file.
type Results<'a> = &'a [(&'a str, bool, &'a str)];

/// What a run says, and whether the test of `a` gets the credit.
struct Case<'a> {
    name: &'a str,
    /// Files beside those that each repository has. An empty text takes one
    /// away.
    files: &'a [(&'a str, &'a str)],
    command: &'a str,
    /// `{top}` is where the repository is.
    console: String,
    /// The text of `a/r.xml`.
    report: String,
    ran: bool,
}

const BASE: &[(&str, &str)] = &[
    ("a/pytest.ini", INI),
    ("b/pytest.ini", INI),
    ("a/src/shop.py", "def refund(a, b):\n    return a - b\n"),
    ("a/tests/test_app.py", OWN),
    ("b/tests/test_app.py", TWIN),
];

/// The console of `pytest -v` with this `rootdir`.
fn session(rootdir: &str, results: &[&str]) -> String {
    let passed = results.iter().filter(|r| r.contains("PASSED")).count();
    let skipped = results.len() - passed;
    let head = match rootdir {
        "" => String::new(),
        dir => format!("rootdir: {dir}\n"),
    };
    format!(
        "============ test session starts ============\n{head}collected {} items\n\n{}\n\n====== {passed} passed, {skipped} skipped in 0.01s ======\n",
        results.len(),
        results.join("\n")
    )
}

/// A report of pytest: the class name of each result of `test_refund`, and
/// whether it was skipped. With a third part it has the attribute `file`.
fn junit(results: &[(&str, bool, &str)]) -> String {
    let case = |(class, skipped, file): &(&str, bool, &str)| {
        let file = match *file {
            "" => String::new(),
            file => format!(" file=\"{file}\" line=\"4\""),
        };
        let skip = match skipped {
            true => "<skipped type=\"pytest.skip\" message=\"x\"/>",
            false => "",
        };
        format!(
            "<testcase classname=\"{class}\" name=\"test_refund\"{file} time=\"0.001\">{skip}</testcase>"
        )
    };
    let cases: String = results.iter().map(case).collect();
    format!(
        "<?xml version=\"1.0\"?><testsuites><testsuite name=\"pytest\" errors=\"0\" failures=\"0\" skipped=\"0\" tests=\"{}\">{cases}</testsuite></testsuites>",
        results.len()
    )
}

/// What CodeProof says of the test `A-1` for each case, and why.
fn judge(case: &Case<'_>) -> (Observation, String) {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path();
    // The top of a repository: no more is looked at here.
    std::fs::create_dir(top.join(".git")).unwrap();
    let files = BASE.iter().chain(case.files);
    for (path, text) in files {
        match text.is_empty() {
            true => std::fs::remove_file(top.join(path)).unwrap(),
            false => write(top, path, text),
        }
    }
    let real = codeproof::paths::canonicalize(top).unwrap();
    let real = real.to_string_lossy().replace('\\', "/");
    let root = top.join("a");
    let (_, analyses) = codeproof::analyzer::analyze_repo(&root, &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    let console = case.console.replace("{top}", &real);
    let console = parse_observed_tests_in(Some(&root), &console, "", true);
    let in_file = (!case.report.is_empty()).then(|| {
        write(&root, "r.xml", &case.report.replace("{top}", &real));
        let since = std::time::SystemTime::UNIX_EPOCH;
        codeproof::results_import::import(&root, &["r.xml".to_string()], since).observed
    });
    let observed = codeproof::results_import::merge(console, in_file.flatten());
    let observed = observed.unwrap_or_else(|| panic!("{}: no results", case.name));
    let command = Some(case.command);
    let matches =
        codeproof::observed_match::match_results_of(Some(&root), command, &observed, &tests);
    let own = |t: &&codeproof::model::TestCase| t.requirement_ids[..] == ["A-1"];
    let test = tests.iter().find(own).expect("the test of the project");
    let why = matches.why(test).unwrap_or_default().to_string();
    (matches.of(test), why)
}

fn check(cases: &[Case<'_>]) {
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for part in cases.chunks(cases.len().div_ceil(4)) {
            let wrong = &wrong;
            s.spawn(move || {
                for case in part {
                    let (said, why) = judge(case);
                    // Where a pass is not believed, the reason says what to do.
                    let told = said != Observation::Ambiguous || why.contains("un the test");
                    let told = told || why.contains("names of their own");
                    if (said == Observation::Passed) != case.ran || !told {
                        let line = format!("{}: `{}`: {said:?} {why}", case.name, case.command);
                        wrong.lock().unwrap().push(line);
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const ID: &str = "tests/test_app.py::test_refund";

fn line(id: &str, said: &str) -> String {
    format!("{id} {said}")
}

// O1: pytest writes the id of a test outside of its `rootdir` as if it were in
// it, so `pytest tests ../b` gave the test of the project the pass of the one
// in `../b`, on the console.
// @req(CP-79)
#[test]
fn a_directory_beside_the_project_that_pytest_is_given_credits_no_namesake() {
    let (own_skipped, passed) = (line(ID, "SKIPPED (x)"), line(ID, "PASSED"));
    let no_twin: &[(&str, &str)] = &[("b/tests/test_app.py", ""), ("b/tests/test_b.py", OTHER)];
    let other_file: &[(&str, &str)] = &[("b/tests/test_app.py", OTHER)];
    let star: &[(&str, &str)] = &[
        ("b/tests/test_app.py", "from cases import *\n"),
        ("b/tests/cases.py", TWIN),
    ];
    let of_ini = |text: &'static str| [("a/pytest.ini", text)];
    let testpaths = of_ini("[pytest]\ntestpaths = tests ../b/tests\n");
    let addopts = of_ini("[pytest]\naddopts = -v tests ../b/tests\n");
    let lines = of_ini("[pytest]\ntestpaths =\n    tests\n    ../b/tests\n");
    let toml = [
        ("a/pytest.ini", ""),
        (
            "a/pyproject.toml",
            "[tool.pytest.ini_options]\ntestpaths = [\"tests\", \"../b/tests\"]\n",
        ),
    ];
    let make = [("a/Makefile", "test:\n\tpytest -v tests ../b\n")];
    let script = [("a/ci.sh", "#!/bin/sh\nset -e\npytest -v tests ../b\n")];
    let from_above = [("b/pytest.ini", "")];
    let short = "test_app.py::test_refund";
    let mut cases = Vec::new();
    let mut add = |name, files, command, rootdir: &str, results: &[&str], ran| {
        cases.push(Case {
            name,
            files,
            command,
            console: session(rootdir, results),
            report: String::new(),
            ran,
        });
    };
    let a = "{top}/a";
    let b_short = line(short, "PASSED");
    for (command, twin) in [
        ("pytest -v tests ../b", &passed),
        ("pytest -v tests ../b/tests", &b_short),
        ("pytest -v tests ../b/tests/", &b_short),
        ("python3 -m pytest -v tests ../b", &passed),
        ("pytest -v ../*", &passed),
        ("pytest -v ../a ../b", &passed),
        ("PYTEST_ADDOPTS='../b' pytest -v tests", &passed),
        ("export PYTEST_ADDOPTS=../b; pytest -v tests", &passed),
        ("pytest -v --rootdir=. ../b tests", &passed),
        ("pytest -v --rootdir . -c pytest.ini ../b tests", &passed),
        ("pytest -v --junitxml r.xml tests ../b", &passed),
        ("pytest -v -o testpaths='tests ../b'", &passed),
        ("pytest --override-ini=addopts='-v ../b' tests", &passed),
    ] {
        add(
            "own one skipped",
            &[],
            command,
            a,
            &[&own_skipped, twin],
            false,
        );
        add("no header", &[], command, "", &[&own_skipped, twin], false);
        add("own one not run", &[], command, a, &[twin], false);
        add("control: both ran", &[], command, a, &[&passed, twin], true);
        add(
            "control: no header",
            &[],
            command,
            "",
            &[&passed, twin],
            true,
        );
        add("control: no twin", no_twin, command, a, &[&passed], true);
        add(
            "control: another test there",
            other_file,
            command,
            a,
            &[&passed],
            true,
        );
    }
    // One that is passed as well is no pass of the project's when that failed.
    let failed = line(ID, "FAILED");
    let both = "pytest -v tests ../b";
    add("own one failed", &[], both, a, &[&failed, &passed], false);
    add("a test from `import *`", star, both, a, &[&passed], false);
    add(
        "only the twin",
        &[],
        "pytest -v --rootdir=. ../b",
        a,
        &[&passed],
        false,
    );
    for (name, files, command) in [
        ("testpaths", &testpaths[..], "pytest -v"),
        ("testpaths, in lines", &lines, "pytest -v"),
        ("testpaths, pyproject.toml", &toml, "pytest -v"),
        ("addopts", &addopts, "pytest"),
    ] {
        add(name, files, command, a, &[&own_skipped, &b_short], false);
        add(name, files, command, a, &[&b_short], false);
        add(name, files, command, a, &[&passed, &b_short], true);
    }
    // `testpaths` is for a run that is given nothing.
    add(
        "control: given",
        &testpaths,
        "pytest -v tests",
        a,
        &[&passed],
        true,
    );
    for (name, files, command) in [
        ("make", &make[..], "make test"),
        ("a script", &script, "sh ci.sh"),
    ] {
        add(name, files, command, a, &[&own_skipped, &passed], false);
        add(name, files, command, a, &[&passed, &passed], true);
    }
    // From above both. The `rootdir` is that of the first with a configuration.
    let (a_id, b_id) = (
        "a/tests/test_app.py::test_refund",
        "b/tests/test_app.py::test_refund",
    );
    let (a_passed, a_skipped) = (line(a_id, "PASSED"), line(a_id, "SKIPPED (x)"));
    let above = "cd .. && pytest -v a b";
    add("from above", &[], above, a, &[&a_skipped, &a_passed], false);
    add("from above", &[], above, a, &[&a_passed], false);
    add(
        "from above, both",
        &[],
        above,
        a,
        &[&a_passed, &a_passed],
        true,
    );
    let b_passed = line(b_id, "PASSED");
    let reversed = "cd .. && pytest -v b a";
    let b_skipped = line(b_id, "SKIPPED (x)");
    add(
        "b first",
        &[],
        reversed,
        "{top}/b",
        &[&b_passed, &b_skipped],
        false,
    );
    let no_ini = &from_above[..];
    let apart = "cd .. && pytest -v";
    let apart_files = &[("a/pytest.ini", ""), ("b/pytest.ini", "")][..];
    add(
        "told apart",
        apart_files,
        apart,
        "{top}",
        &[&a_skipped, &b_passed],
        false,
    );
    add(
        "told apart",
        apart_files,
        apart,
        "{top}",
        &[&a_passed, &b_passed],
        true,
    );
    // `../b` alone: the `rootdir` is above, and the path is whole.
    let up = line("../b/tests/test_app.py::test_refund", "PASSED");
    add(
        "a whole path",
        no_ini,
        "pytest -v ../b",
        "{top}",
        &[&up],
        false,
    );
    // The `rootdir` is that of the first one, so it is this project's that is
    // written from the directory that is given.
    let moved = |said: &str| line("../b/test_app.py::test_refund", said);
    let (of_a, not_a) = (moved("PASSED"), moved("SKIPPED (x)"));
    let from_b = "pytest -v ../b tests";
    let b = "{top}/b";
    add("b first", &[], from_b, b, &[&up, &of_a], true);
    add("b first", &[], from_b, b, &[&up, &not_a], false);
    // A file is given: its results have no name of a file.
    let nameless = line("::test_refund", "PASSED");
    let file = "pytest -v tests ../b/tests/test_app.py";
    add("a file", &[], file, a, &[&own_skipped, &nameless], false);
    add("a file", &[], file, a, &[&passed, &nameless], true);
    // Runs of their own are told apart by the header. Without it each has one
    // pass of that name, and nothing says whose.
    let two = "pytest -v tests && cd ../b && pytest -v";
    let runs = |own: &str, rootdirs: [&str; 2]| {
        session(rootdirs[0], &[own]) + &session(rootdirs[1], &[&passed])
    };
    for (own, ran) in [(&own_skipped, false), (&passed, true)] {
        for (rootdirs, ran) in [([a, "{top}/b"], ran), (["", ""], false)] {
            cases.push(Case {
                name: "two runs",
                files: &[],
                command: two,
                console: runs(own, rootdirs),
                report: String::new(),
                ran,
            });
        }
    }
    // `-v -rA` has each result twice, and `-vv` says where the file is.
    let listed = |results: &[&str]| {
        let run = session(a, results);
        let short = results.iter().filter(|r| r.contains("PASSED"));
        let short: String = short.map(|_| format!("PASSED {ID}\n")).collect();
        let sum = run.rfind("======").unwrap();
        let sum = run[..sum].rfind('\n').unwrap() + 1;
        format!("{}{short}{}", &run[..sum], &run[sum..])
    };
    let from_b = line(ID, "<- ../b/tests/test_app.py PASSED");
    for (name, results, ran) in [
        ("-rA", [&own_skipped[..], &passed].as_slice(), false),
        ("-rA", &[&passed], false),
        ("-rA", &[&passed, &passed], true),
        ("-vv", &[&own_skipped, &from_b], false),
        ("-vv", &[&passed, &from_b], true),
    ] {
        cases.push(Case {
            name,
            files: &[],
            command: "pytest -v -rA tests ../b",
            console: listed(results),
            report: String::new(),
            ran,
        });
    }
    check(&cases);
}

// O1, after the review: a program that is not known, before or after the runner,
// turned the question off, and the pass of the one in `../b` was the project's
// again.
// @req(CP-79)
#[test]
fn a_program_that_is_not_known_takes_nothing_from_a_run_that_is() {
    let files = &[
        ("a/env.sh", "export X=1\n"),
        ("a/adds.sh", "export PYTEST_ADDOPTS=\"../b\"\n"),
        (
            "a/ci.sh",
            "#!/bin/sh\npython3 tools/x.py\npytest -v tests ../b\n",
        ),
        (
            "a/Makefile",
            "export PYTEST_ADDOPTS := ../b\nall: up\n\tpytest -v tests\nup:\n\tpython3 x.py\n",
        ),
        (
            "a/package.json",
            "{\"scripts\": {\"pretest\": \"node gen.js\", \"test\": \"pytest -v tests ../b\"}}",
        ),
        ("a/tools/prep.py", "x = 1\n"),
    ][..];
    let (skipped, passed) = (line(ID, "SKIPPED (x)"), line(ID, "PASSED"));
    let mut cases = Vec::new();
    for command in [
        "python3 tools/prep.py && pytest -v tests ../b",
        "pytest -v tests ../b; docker compose down; true",
        ". ./env.sh && pytest -v tests ../b",
        ". ./adds.sh; pytest -v tests",
        "coverage erase; pytest -v tests ../b",
        "npx tsc; pytest -v tests ../b",
        "pytest -v tests ../b; coverage report",
        "cd \"$PWD\" && pytest -v tests ../b",
        "sh ci.sh",
        "make all",
        "npm test",
        "$PYTHON -m pytest -v tests ../b",
        "dotenv run pytest -v tests ../b",
        // Where it starts is not known, and `../b` has the file.
        "cd $D && pytest -v tests ../b",
    ] {
        let reads = !command.contains("$D") && !command.contains("$PWD");
        for (results, ran) in [
            (&[&*skipped, &*passed][..], false),
            (&[&*passed][..], false),
            // Both passed. How many others there are has to be known.
            (&[&*passed, &*passed][..], reads),
        ] {
            cases.push(Case {
                name: "not known",
                files,
                command,
                console: session("{top}/a", results),
                report: String::new(),
                ran,
            });
        }
    }
    // Nothing is given that is outside: valid work keeps its credit.
    for command in [
        "python3 tools/prep.py && pytest -v",
        "docker compose up -d; pytest -v tests; docker compose down",
        ". ./env.sh; pytest -v tests",
        "pytest -v -k \"$ONLY\" tests",
        "for p in a; do cd ../$p && pytest -v; done",
        "$PYTHON -m pytest -v",
        "pytest -v --pyargs app.tests",
        // These have a remark: see the next but one.
        "pytest -v tests $MORE",
        "pytest -v $(cat members)",
    ] {
        cases.push(Case {
            name: "control",
            files,
            command,
            console: session("{top}/a", &[&passed]),
            report: String::new(),
            ran: true,
        });
    }
    check(&cases);
}

// O1, after the review: the passes of all runs and files were added up, so the
// one in `../b` alone was two when its output was there twice. Those of one run
// count, and only if it says that they are so many.
// @req(CP-79)
#[test]
fn only_the_passes_of_one_run_are_counted() {
    let passed = line(ID, "PASSED");
    let skipped = line(ID, "SKIPPED (x)");
    let one = session("{top}/a", &[&passed]);
    let both = session("{top}/a", &[&passed, &passed]);
    let quiet = |n: usize| {
        format!(
            "{}{n} passed in 0.01s\n",
            format!("PASSED {ID}\n").repeat(n)
        )
    };
    let plain = |n: usize| format!("PASSED {ID}\n").repeat(n);
    let mut cases = Vec::new();
    let mut add = |command, console: String, ran| {
        cases.push(Case {
            name: "one run",
            files: &[],
            command,
            console,
            report: String::new(),
            ran,
        });
    };
    let both_given = "pytest -v tests ../b";
    let again = "pytest -v tests ../b | tee log; cat log";
    add(again, one.repeat(2), false);
    add(again, both.repeat(2), true);
    add(
        "for i in 1 2; do pytest -v tests ../b; done",
        one.repeat(2),
        false,
    );
    add("pytest -q -rA tests ../b", quiet(2), true);
    add("pytest -q -rA tests ../b", quiet(1), false);
    add(
        "pytest -q -rA tests ../b | tee log; cat log",
        quiet(1).repeat(2),
        false,
    );
    // Lines that are printed again, with no sum or that of another run.
    add(
        "pytest -q -rA tests ../b | grep PASSED | tee log; cat log",
        plain(2),
        false,
    );
    add(
        "pytest -q -rA tests ../b | tee log; grep PASSED log",
        quiet(1) + &plain(1),
        false,
    );
    add(
        "cat log log; pytest -q tests ../b",
        plain(2) + "5 passed in 0.01s\n",
        false,
    );
    // One that is tried again: in the second run both passed.
    let retry = "pytest -v tests ../b || pytest -v --lf tests ../b";
    let failed = session("{top}/a", &[&line(ID, "FAILED"), &passed]);
    add(retry, one.clone() + &both, true);
    add(retry, failed + &both, false);
    // Two runs at once, whose lines stand among each other: the second begins
    // in the first, also in the middle of a line.
    for begins in ["", "collecting ... "] {
        let (head, rest) = both.split_once("rootdir").unwrap();
        let end = format!("{}\n", rest.lines().last().unwrap());
        let lines = format!("{head}{begins}{head}{passed}\n{passed}\n{end}{end}");
        add(
            "pytest -v tests ../b & pytest -v tests ../b; wait",
            lines,
            false,
        );
    }
    // A file that runs twice in one run.
    add(
        "pytest -v --keep-duplicates tests ../b ../b",
        both.clone(),
        false,
    );
    add("pytest -v tests ../b ../b/", both.clone(), false);
    add("pytest -v -n2 --dist each tests ../b", both.clone(), false);
    add("pytest -v -n2 --dist=load tests ../b", both.clone(), true);
    add(
        both_given,
        session("{top}/a", &[&skipped, &passed, &passed]),
        false,
    );
    check(&cases);

    // The same report under two names, and one with both.
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path();
    std::fs::create_dir(top.join(".git")).unwrap();
    for (path, text) in BASE {
        write(top, path, text);
    }
    let root = top.join("a");
    let class = ("tests.test_app", false, "");
    let (one, both) = (junit(&[class]), junit(&[class, class]));
    let two_suites = one.replace("</testsuites>", "") + one.split_once("<testsuites>").unwrap().1;
    let (_, analyses) = codeproof::analyzer::analyze_repo(&root, &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    for (name, first, second, ran) in [
        ("a copy", &one, &one, false),
        (
            "one after the other in one file",
            &two_suites,
            &two_suites,
            false,
        ),
        ("both, and a copy", &both, &both, true),
    ] {
        write(&root, "r.xml", first);
        write(&root, "out/r.xml", second);
        let since = std::time::SystemTime::UNIX_EPOCH;
        let all = ["**/*.xml".to_string()];
        let seen = codeproof::results_import::import(&root, &all, since);
        let matches = codeproof::observed_match::match_results_of(
            Some(&root),
            Some("pytest tests ../b"),
            &seen.observed.unwrap(),
            &tests,
        );
        assert_eq!(matches.of(&tests[0]) == Observation::Passed, ran, "{name}");
    }
}

// O1, after the review: with more than 64 directories outside the question was
// not asked.
// @req(CP-79)
#[test]
fn more_directories_than_are_looked_at_leave_it_open() {
    let paths: Vec<String> = (0..66).map(|i| format!("m/p{i:02}/x.txt")).collect();
    let mut files: Vec<(&str, &str)> = paths.iter().map(|p| (&**p, "x")).collect();
    files.push(("m/p65/tests/test_app.py", TWIN));
    let few = &files[..60];
    let passed = line(ID, "PASSED");
    let case = |files, ran| Case {
        name: "many",
        files,
        command: "pytest -v tests ../m/*",
        console: session("{top}/a", &[&passed]),
        report: String::new(),
        ran,
    };
    check(&[case(&files, false), case(few, true)]);
}

// O1: the same in a results file, whose class names are made of these ids. The
// attribute `file` of `junit_family=xunit1` is a whole path.
// @req(CP-79)
#[test]
fn a_report_of_a_run_over_two_members_credits_no_namesake() {
    const NAMED: &str = "tests.test_app";
    const SHORT: &str = "test_app";
    let own = ("a/tests/test_app.py", OWN);
    let in_class: &str = "class TestShop:\n    # @req(A-1)\n    def test_refund(self):\n        assert abs(-4) == 4\n";
    let heir = "from base import Base\n\n\nclass TestShop(Base):\n    pass\n";
    let classes = [
        ("a/tests/test_app.py", in_class),
        ("b/tests/test_app.py", heir),
    ];
    let other_class = [("a/tests/test_app.py", in_class)];
    let alone = [
        own,
        ("b/tests/test_app.py", ""),
        ("b/tests/test_b.py", OTHER),
    ];
    let up = "../b/tests/test_app.py";
    let here = "tests/test_app.py";
    let class = "tests.test_app.TestShop";
    let table: &[(Files, &str, Results, bool)] = &[
        (
            &[],
            "pytest tests ../b",
            &[(NAMED, true, ""), (NAMED, false, "")],
            false,
        ),
        (&[], "pytest tests ../b", &[(NAMED, false, "")], false),
        (
            &[],
            "pytest tests ../b",
            &[(NAMED, false, ""), (NAMED, false, "")],
            true,
        ),
        (&alone, "pytest tests ../b", &[(NAMED, false, "")], true),
        (
            &[],
            "pytest tests ../b/tests",
            &[(NAMED, true, ""), (SHORT, false, "")],
            false,
        ),
        (&[], "pytest tests ../b/tests", &[(SHORT, false, "")], false),
        (
            &[],
            "pytest tests ../b/tests",
            &[(NAMED, false, ""), (SHORT, false, "")],
            true,
        ),
        (
            &[],
            "pytest tests ../b/tests/test_app.py",
            &[(NAMED, true, ""), ("", false, "")],
            false,
        ),
        (
            &[],
            "pytest tests ../b/tests/test_app.py",
            &[(NAMED, false, ""), ("", false, "")],
            true,
        ),
        (
            &[],
            "cd .. && pytest a b",
            &[(NAMED, true, ""), (NAMED, false, "")],
            false,
        ),
        (
            &[],
            "cd .. && pytest a b",
            &[(NAMED, false, ""), (NAMED, false, "")],
            true,
        ),
        (
            &[],
            "pytest tests ../b",
            &[(SHORT, true, here), (SHORT, false, up)],
            false,
        ),
        (&[], "pytest tests ../b", &[(SHORT, false, up)], false),
        (
            &[],
            "pytest tests ../b",
            &[(SHORT, false, here), (SHORT, false, up)],
            true,
        ),
        (&[], "cd .. && pytest a b", &[(SHORT, false, here)], true),
        // The name of an inherited test is not in the file.
        (&classes, "pytest tests ../b", &[(class, false, "")], false),
        (
            &classes,
            "pytest tests ../b",
            &[(class, false, ""), (class, false, "")],
            true,
        ),
        (
            &other_class,
            "pytest tests ../b",
            &[(class, false, "")],
            true,
        ),
    ];
    let cases: Vec<Case> = { table.iter() }
        .map(|(files, command, results, ran)| Case {
            name: "a report",
            files,
            command,
            console: String::new(),
            report: junit(results),
            ran: *ran,
        })
        .collect();
    check(&cases);
}

// O1: `go test -C ../b` and `cargo test --manifest-path ../b/Cargo.toml` start in
// `../b`, and two members can have a module or a crate of one name. Whose a
// result of both is cannot be told then.
// @req(CP-79)
#[test]
fn cargo_and_go_start_where_an_option_sends_them() {
    let go = |module: &str| format!("module {module}\n\ngo 1.24\n");
    let (one, two) = (go("ex.org/shop"), go("ex.org/b"));
    let go_test = "package shop\n\nimport \"testing\"\n\n// @req(A-1)\nfunc TestRefund(t *testing.T) {\n\tif Refund(9, 5) != 4 {\n\t\tt.Fatal(\"bad\")\n\t}\n}\n";
    let rust_test = "pub fn refund(a: i32, b: i32) -> i32 {\n    a - b\n}\n\n#[cfg(test)]\nmod tests {\n    // @req(A-1)\n    #[test]\n    fn refunds() {\n        assert_eq!(super::refund(9, 5), 4);\n    }\n}\n";
    let cargo = |name: &str| format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
    let (shop, other) = (cargo("shop"), cargo("other"));
    let none = ("a/tests/test_app.py", "");
    let in_go = |b: &'static str| (b, go_test);
    let same = [
        none,
        in_go("a/shop_test.go"),
        ("a/go.mod", &one[..]),
        ("b/go.mod", &one[..]),
    ];
    let differ = [
        none,
        in_go("a/shop_test.go"),
        ("a/go.mod", &one[..]),
        ("b/go.mod", &two[..]),
    ];
    let crates = [
        none,
        ("a/src/lib.rs", rust_test),
        ("a/Cargo.toml", &shop[..]),
        ("b/Cargo.toml", &shop[..]),
    ];
    let apart = [
        none,
        ("a/src/lib.rs", rust_test),
        ("a/Cargo.toml", &shop[..]),
        ("b/Cargo.toml", &other[..]),
    ];
    let go_ran = |package: &str, word: &str| {
        format!("=== RUN   TestRefund\n--- {word}: TestRefund (0.00s)\n{word}\nok  \t{package}\t0.002s\n")
            .replace("\nPASS\nok", "\nPASS\nok")
            .replace("\nSKIP\nok", "\nPASS\nok")
    };
    let of = "ex.org/shop";
    let rust_ran = |krate: &str, hash: &str, word: &str| {
        let (p, i) = if word == "ok" { (1, 0) } else { (0, 1) };
        format!(
            "     Running unittests src/lib.rs (target/debug/deps/{krate}-{hash})\n\nrunning 1 test\ntest tests::refunds ... {word}\n\ntest result: ok. {p} passed; 0 failed; {i} ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n"
        )
    };
    let (pass, skip) = (go_ran(of, "PASS"), go_ran(of, "SKIP"));
    let ok = |hash| rust_ran("shop", hash, "ok");
    let table: Vec<(Files, &str, String, bool)> = vec![
        (&same, "go test -v ./...", pass.clone(), true),
        (&same, "go test -v -C ../b ./...", pass.clone(), false),
        (&same, "go test -C=../b -v ./...", pass.clone(), false),
        (&same, "go -C ../b test -v ./...", pass.clone(), false),
        (&same, "go test -C . -v ./...", pass.clone(), true),
        (
            &same,
            "go test -v ./... && go test -C ../b -v ./...",
            skip.clone() + &pass,
            false,
        ),
        (
            &same,
            "go test -v ./... && go test -C ../b -v ./...",
            pass.clone() + &pass,
            false,
        ),
        (
            &same,
            "go test -v ./... && cd ../b && go test -v ./...",
            pass.clone(),
            false,
        ),
        (
            &differ,
            "go test -v ./... && go test -C ../b -v ./...",
            pass.clone() + &go_ran("ex.org/b", "PASS"),
            true,
        ),
        (
            &differ,
            "go test -v ./... && go test -C ../b -v ./...",
            skip + &go_ran("ex.org/b", "PASS"),
            false,
        ),
        (&crates, "cargo test", ok("0a1b"), true),
        (
            &crates,
            "cargo test --manifest-path ../b/Cargo.toml",
            ok("0a1b"),
            false,
        ),
        (
            &crates,
            "cargo test --manifest-path=../b/Cargo.toml",
            ok("0a1b"),
            false,
        ),
        (
            &crates,
            "cargo test --manifest-path Cargo.toml",
            ok("0a1b"),
            true,
        ),
        (
            &crates,
            "cargo test && cargo test --manifest-path ../b/Cargo.toml",
            rust_ran("shop", "0a1b", "ignored") + &ok("2c3d"),
            false,
        ),
        (
            &crates,
            "cargo test && cargo test --manifest-path ../b/Cargo.toml",
            ok("0a1b") + &ok("2c3d"),
            false,
        ),
        (
            &apart,
            "cargo test && cargo test --manifest-path ../b/Cargo.toml",
            ok("0a1b") + &rust_ran("other", "2c3d", "ok"),
            true,
        ),
    ];
    let cases: Vec<Case> = { table.into_iter() }
        .map(|(files, command, console, ran)| Case {
            name: "packages",
            files,
            command,
            console,
            report: String::new(),
            ran,
        })
        .collect();
    check(&cases);
}

/// The report of `verify` in `a`, where the programs in `tools` are scripts
/// that print what a runner does. `ignored` is the text of `.gitignore`.
#[cfg(unix)]
fn verify(files: &[(&str, &str)], ignored: &str, command: &str, tools: &[(&str, String)]) -> Value {
    verify_with(files, ignored, (command, ""), tools)
}

/// The same with more lines in `[project]`.
#[cfg(unix)]
fn verify_with(
    files: &[(&str, &str)],
    ignored: &str,
    (command, more): (&str, &str),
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
    let root = top.join("a");
    let toml = format!(
        "[project]\nname = \"p\"\ntest_command = {}\n{more}\n[[requirements]]\nid = \"A-1\"\ntitle = \"t\"\nfiles = []\ntests = []\n",
        json!(command)
    );
    write(&root, "codeproof.toml", &toml);
    write(&top, ".gitignore", ignored);
    git(&top, &["init", "-q", "-b", "main"]);
    git(&top, &["add", "-A"]);
    let path = std::env::var("PATH").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never", "verify", ".", "--format", "json"])
        .env("PATH", format!("{}:{path}", bin.display()))
        .current_dir(&root)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
}

/// A script that prints these on stdout and stderr.
#[cfg(unix)]
fn prints(stdout: &str, stderr: &str) -> String {
    format!("cat <<'END'\n{stdout}END\ncat >&2 <<'END'\n{stderr}END")
}

#[cfg(unix)]
const UNIT: &str = "import os\nimport unittest\n\n\nclass TestShop(unittest.TestCase):\n    # @req(A-1)\n    def test_refund(self):\n        self.assertEqual(abs(-4), 4)\n";
#[cfg(unix)]
const UNIT_TWIN: &str = "import unittest\n\n\nclass TestShop(unittest.TestCase):\n    def test_refund(self):\n        self.assertEqual(abs(-5), 5)\n";

/// What `unittest -v` prints for these tests of `TestShop.test_refund`.
#[cfg(unix)]
fn unit(module: &str, said: &str) -> String {
    let sum = match said {
        "ok" => "OK",
        _ => "OK (skipped=1)",
    };
    format!(
        "test_refund ({module}.TestShop.test_refund) ... {said}\n\n----------------------------------------------------------------------\nRan 1 test in 0.001s\n\n{sum}\n"
    )
}

// O1 and O5: `unittest discover -s ../b` names the modules of `../b`, and gave
// the test of the project the pass of its namesake. A file that git ignores is
// none of the project's, and nothing said that the results were of one.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn a_copy_that_a_runner_is_given_credits_no_namesake() {
    let ruby = "require \"minitest/autorun\"\n\nclass ShopTest < Minitest::Test\n  # @req(A-1)\n  def test_refund\n    assert_equal 4, Integer(\"4\")\n  end\nend\n";
    let js = "const test = require('node:test');\nconst assert = require('node:assert');\n// @req(A-1)\ntest('refunds', () => { assert.strictEqual(Number('4'), 4); });\n";
    let ruby_ran = "Run options: -v --seed 1\n\n# Running:\n\nShopTest#test_refund = 0.00 s = .\n\nFinished in 0.001s, 1 runs/s, 1 assertions/s.\n\n1 runs, 1 assertions, 0 failures, 0 errors, 0 skips\n";
    let tap = "TAP version 13\n# Subtest: refunds\nok 1 - refunds\n  ---\n  duration_ms: 1.2\n  type: 'test'\n  ...\n1..1\n# tests 1\n# suites 0\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 40\n";
    let py = &[
        ("a/tests/test_shop.py", UNIT),
        ("b/tests/test_shop.py", UNIT_TWIN),
        ("a/old/tests/test_shop.py", UNIT_TWIN),
        ("a/build/gen/test_made.py", "x = 1\n"),
    ][..];
    let rb = &[
        ("a/test/shop_test.rb", ruby),
        ("a/vendor/test/shop_test.rb", ruby),
        ("a/build/test/made_test.rb", "X = 1\n"),
    ][..];
    let node = &[
        ("a/test/shop.test.js", js),
        ("a/old/shop.test.js", js),
        ("a/dist/shop.test.cjs", js),
    ][..];
    let tool = |name: &'static str| match name {
        "ruby" => vec![("ruby", prints(ruby_ran, ""))],
        _ => vec![("node", prints(tap, ""))],
    };
    let unittest = |outputs: &[String]| {
        // A run for each time that it is started.
        let mut script = String::from(
            "n=$(cat \"$0.n\" 2>/dev/null || echo 0)\necho $((n + 1)) > \"$0.n\"\ncase $n in\n",
        );
        for (i, text) in outputs.iter().enumerate() {
            script += &format!("{i}) cat >&2 <<'END'\n{text}END\n;;\n");
        }
        vec![("python3", script + "esac")]
    };
    let (ok, skipped) = (unit("test_shop", "ok"), unit("test_shop", "skipped 'x'"));
    let ignored = "old/\nvendor/\nbuild/\ndist/\n";
    let mut wrong = Vec::new();
    // `remark`: it can be built from the test just now, so it counts, and the
    // report names the file.
    let mut check = |files, command: &str, tools: Vec<(&str, String)>, level: &str| {
        let report = verify(files, ignored, command, &tools);
        let r = &report["requirements"][0];
        let notes = r["limitations"].to_string() + &r["reasons"].to_string();
        let (level, remark) = match level {
            "remark" => ("tested", true),
            level => (level, false),
        };
        let has_remark = notes.contains("git ignores it");
        let told = level == "tested" && has_remark == remark
            || notes.contains("irectory of this project")
            || notes.contains("un the tests of");
        if r["evidence_level"] != level || !told {
            wrong.push(format!("{command}: not `{level}`: {r:#}"));
        }
    };
    let discover = "python3 -m unittest discover -v -s";
    for (dir, level) in [
        ("tests", "tested"),
        ("../b/tests", "traced"),
        ("../b/tests -t ../b/tests", "traced"),
        ("old/tests", "remark"),
        ("./old/tests", "remark"),
    ] {
        check(
            py,
            &format!("{discover} {dir}"),
            unittest(std::slice::from_ref(&ok)),
            level,
        );
    }
    let two = format!("{discover} tests && {discover} ../b/tests");
    // One pass for each run: the two can be of one file.
    check(py, &two, unittest(&[ok.clone(), ok.clone()]), "traced");
    let filtered = format!("{discover} tests -k other; {discover} ../b/tests");
    let none = "\n----------------------------------------------------------------------\nRan 0 tests in 0.000s\n\nOK\n";
    check(
        py,
        &filtered,
        unittest(&[none.to_string(), ok.clone()]),
        "traced",
    );
    let report = verify(py, ignored, &two, &unittest(&[skipped, ok.clone()]));
    let r = &report["requirements"][0];
    assert_ne!(r["evidence_level"], "tested", "{r:#}");
    for (command, level) in [
        ("ruby test/shop_test.rb -v", "tested"),
        ("ruby vendor/test/shop_test.rb -v", "remark"),
        ("ruby -Ilib ./vendor/test/shop_test.rb -v", "remark"),
        ("ruby build/test/made_test.rb -v", "tested"),
    ] {
        check(rb, command, tool("ruby"), level);
    }
    for (command, level) in [
        ("node --test --test-reporter=tap", "tested"),
        (
            "node --test --test-reporter=tap test/shop.test.js",
            "tested",
        ),
        ("node --test --test-reporter=tap old/shop.test.js", "remark"),
        ("node --test --test-reporter=tap 'old/*.test.js'", "remark"),
        (
            "node --test --test-reporter=tap dist/shop.test.cjs",
            "tested",
        ),
    ] {
        check(node, command, tool("node"), level);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// O4: a result with a whole path below the project was given the remark that it
// can be of the directory beside, and the advice to use whole paths.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn a_whole_path_below_the_project_needs_no_remark() {
    let files = &[("a/tests/test_app.py", OWN), ("b/tests/test_app.py", TWIN)][..];
    for (file, level, remark) in [
        ("$PWD/tests/test_app.py", "tested", false),
        ("$PWD/./tests/test_app.py", "tested", false),
        ("$PWD/../a/tests/test_app.py", "tested", false),
        ("tests/test_app.py", "tested", true),
        ("/app/tests/test_app.py", "tested", true),
        ("C:/work/x/tests/test_app.py", "tested", true),
        ("$PWD/../b/tests/test_app.py", "none", false),
    ] {
        let report = junit(&[("tests.test_app", false, file)]);
        let script = format!("cat > r.xml <<END\n{report}\nEND");
        let command = "python3 ci.py";
        let results = "results = [\"r.xml\"]";
        let r = verify_with(files, "", (command, results), &[("python3", script)]);
        let r = &r["requirements"][0];
        assert_eq!(r["evidence_level"], level, "{file}: {r:#}");
        let notes = r["limitations"].to_string();
        assert_eq!(
            notes.contains("a directory beside"),
            remark,
            "{file}: {notes}"
        );
    }
    // The review: a `rootdir` that is the project does not say what else a
    // program that is not known gave to pytest.
    let script = format!("cat <<END\n{}END", session("$PWD", &[&line(ID, "PASSED")]));
    for (files, command, remark) in [
        (files, "python3 nox.py", true),
        (files, "python3 -c 'import nox'", true),
        (&files[..1], "python3 nox.py", false),
    ] {
        let tools = [("python3", script.clone())];
        let r = verify_with(files, "", (command, ""), &tools);
        let r = &r["requirements"][0];
        let notes = r["limitations"].to_string();
        assert_eq!(r["evidence_level"], "tested", "{notes}");
        assert_eq!(notes.contains("a directory beside"), remark, "{notes}");
    }
}

/// Runs each command with a program of each of these names that prints what
/// pytest does in `a`, and compares what the report says: `tested`, with one of
/// the two remarks (`beside`, `open`), or `none`.
#[cfg(unix)]
fn check_remarks(files: Files<'_>, cases: &[(&str, &str)]) {
    // With `-q` no line says where it ran.
    let quiet =
        format!("case \"$*\" in *-q*) printf 'PASSED {ID}\\n1 passed in 0.01s\\n'; exit;; esac");
    let ran = |rootdir| {
        let text = session(rootdir, &[&line(ID, "PASSED")]);
        format!("{quiet}\ncat <<END\n{text}END")
    };
    let names = ["pytest", "uv", "poetry", "conda", "pip", "which"];
    let names = names.iter().chain(&["python3", "npm", "make"]);
    let mut tools: Vec<_> = names.map(|n| (*n, ran("$PWD"))).collect();
    tools.push(("docker", ran("/app")));
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for part in cases.chunks(cases.len().div_ceil(4)) {
            let (tools, wrong) = (&tools, &wrong);
            s.spawn(move || {
                for (command, said) in part {
                    let r = verify_with(files, "", (command, ""), tools);
                    let r = &r["requirements"][0];
                    let notes = r["limitations"].to_string();
                    let is = match r["evidence_level"].as_str() {
                        Some("tested") if notes.contains("Start the runner in") => "beside",
                        Some("tested") if notes.contains("Write the directories in") => "open",
                        Some(level) => level,
                        None => "?",
                    };
                    if is != *said {
                        wrong
                            .lock()
                            .unwrap()
                            .push(format!("`{command}`: {is}: {r:#}"));
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// O4, after the second review: a runner behind a program that is not known was
// taken for one that starts here. `docker compose run b pytest` runs in some
// container, and `poetry add pytest` runs nothing.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn a_runner_that_another_program_places_keeps_its_remark() {
    let own = ("a/tests/test_app.py", OWN);
    let files = &[own, ("b/tests/test_app.py", TWIN)][..];
    check_remarks(
        files,
        &[
            ("docker compose run --rm b pytest -v tests", "beside"),
            ("docker compose exec -T b pytest -v", "beside"),
            (
                "docker run -v $PWD/../b:/app -w /app i pytest -v tests",
                "beside",
            ),
            (
                "docker compose run --rm b sh -c 'pytest -v tests'",
                "beside",
            ),
            ("docker compose run --rm b python -m pytest -v", "beside"),
            ("docker compose run --rm b ./t.sh", "beside"),
            // What only names a runner.
            ("poetry add pytest && python3 nox.py", "beside"),
            ("uv pip install pytest; python3 nox.py", "beside"),
            ("conda install -y pytest && python3 nox.py", "beside"),
            ("which pytest; python3 nox.py", "beside"),
            ("pytest --version; python3 nox.py", "beside"),
            // These start it in the same place.
            ("uv run --frozen pytest -v tests", "tested"),
            ("poetry run pytest -v tests", "tested"),
            ("env A=1 nice pytest -v tests", "tested"),
            ("pip install pytest; pytest -v tests", "tested"),
            ("docker compose up -d; pytest -v tests", "tested"),
        ],
    );
    let alone = [("docker compose run --rm b pytest -v tests", "tested")];
    check_remarks(&files[..1], &alone);
}

// O1, after the second review: a variable among what pytest is given made each
// result inconclusive when a directory beside had the file. It is what the
// command says of it. Where that is nothing, the result counts, with a remark.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn what_is_put_together_when_it_runs_is_said_in_a_remark() {
    let own = ("a/tests/test_app.py", OWN);
    let make = "T := $(wildcard tests/test_*.py)\nall:\n\tpytest -v $(ARGS) tests\nfiles:\n\tpytest -v $(T)\nout:\n\tpytest -v $(wildcard ../b/tests)\nmore: M = tests\nM += ../b\nmore:\n\tpytest -v $(M)\n";
    let npm = "{\"scripts\": {\"test\": \"pytest -v tests $MORE\"}}";
    let files = &[
        own,
        ("b/tests/test_app.py", TWIN),
        ("a/t.sh", "#!/bin/sh\nexec pytest -v \"$@\"\n"),
        ("a/Makefile", make),
        ("a/package.json", npm),
    ][..];
    check_remarks(
        files,
        &[
            // It is known: nothing, or what stays in this directory.
            ("pytest -v ${ARGS:-}", "tested"),
            ("pytest -v ${ARGS:-tests}", "tested"),
            ("pytest -v ${CI:+--color=yes} tests", "tested"),
            ("pytest -v \"$@\" tests", "tested"),
            ("ARGS=-x; pytest -v $ARGS tests", "tested"),
            ("sh t.sh", "tested"),
            ("sh t.sh tests", "tested"),
            ("make all", "tested"),
            ("make files", "tested"),
            ("pytest -v $(git ls-files 'tests/*.py')", "tested"),
            // It is not.
            ("pytest -v $ARGS tests", "open"),
            ("pytest -v $(cat members)", "open"),
            ("npm test", "open"),
            ("docker compose run --rm b pytest -v $ARGS", "open"),
            ("echo tests | xargs pytest -v", "open"),
            // The command names a place outside.
            ("pytest -v ${ARGS:-../b}", "none"),
            ("ARGS='tests ../b'; pytest -v $ARGS", "none"),
            ("pytest -v $ARGS ../b", "none"),
            ("sh t.sh tests ../b", "none"),
            ("sh -c 'pytest -v \"$@\"' _ tests ../b", "none"),
            ("set -- tests ../b; pytest -v \"$@\"", "none"),
            ("t() { pytest -v tests \"$@\"; }; t ../b", "none"),
            ("make all ARGS=../b", "none"),
            ("export ARGS=../b; make all", "none"),
            ("make out", "none"),
            ("make more", "none"),
            ("pytest -v $(git ls-files ../b)", "none"),
            ("echo tests ../b | xargs pytest -v", "none"),
            ("find .. -name 'test_*.py' | xargs pytest -v", "none"),
            ("cd $D; pytest -v tests ../b", "none"),
            // In parts of a word, and one in another.
            ("D=b; pytest -v tests \"../$D\"", "none"),
            ("B=b; D=../$B; pytest -v tests $D/", "none"),
            ("D=../b; echo $D | xargs pytest -v tests", "none"),
        ],
    );
    // No test of that name is there, or no such file.
    let command = [
        ("pytest -v $ARGS tests", "tested"),
        ("pytest -v $ARGS ../b", "tested"),
    ];
    check_remarks(&[own, ("b/tests/test_app.py", OTHER)], &command);
    check_remarks(&files[..1], &command[..1]);

    // Go names the package.
    let go = "package shop\n\nimport \"testing\"\n\n// @req(A-1)\nfunc TestRefund(t *testing.T) {\n\tif Refund(9, 5) != 4 {\n\t\tt.Fatal(\"bad\")\n\t}\n}\n";
    let twin = go.replace("// @req(A-1)\n", "");
    let files = &[
        ("a/shop_test.go", go),
        ("a/go.mod", "module ex.org/a\n"),
        ("b/shop_test.go", &twin),
        ("b/go.mod", "module ex.org/b\n"),
    ];
    let ran = "=== RUN   TestRefund\n--- PASS: TestRefund (0.00s)\nPASS\nok  \tex.org/a\t0.002s\n";
    let command = "for m in a b; do (cd ../$m && go test -v ./...); done";
    let r = verify_with(files, "", (command, ""), &[("go", prints(ran, ""))]);
    let r = &r["requirements"][0];
    assert_eq!(r["evidence_level"], "tested", "{r:#}");
    assert!(!r["limitations"].to_string().contains("beside"), "{r:#}");
}

// M1 of the joint review: a file that is sourced, `eval`, and a variable that
// make has from outside or under a condition can lead to the directory beside,
// and nothing said so.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn a_directory_that_is_changed_out_of_sight_has_a_remark() {
    let make = "D ?= .\nexport X ?= .\nG = .\nG ?= ../b\nifdef HOME\nE = ../b\nS = .\nelse\nE = .\nS = .\nendif\n\
        d-q:\n\tcd $(D) && pytest -q -rA\nx-q:\n\tcd $(X) && pytest -q -rA tests $$X\ng-q:\n\tcd $(G) && pytest -q -rA\n\
        e-q:\n\tcd $(E) && pytest -q -rA\ns-q:\n\tcd $(S) && pytest -q -rA\n\
        a-q:\n\tpytest -q -rA tests $(E)\n\
        ifdef GO\nH := .\nelse\nH := ../b\nendif\nh-q:\n\tcd $(H) && pytest -q -rA --junitxml=$(CURDIR)/j.xml\n";
    let env = "# cd is not run\nexport CI=1\nDIR=\"$(cd . && pwd)\"\nif [ -n \"$X\" ]; then export Y=1; fi\n";
    let files = &[
        ("a/tests/test_app.py", OWN),
        ("b/tests/test_app.py", TWIN),
        ("a/pytest.ini", INI),
        ("b/pytest.ini", INI),
        ("a/go.sh", "export CI=1\ncd ../b\n"),
        ("a/activate.sh", "cd ../b\n"),
        ("a/if.sh", "if [ -d ../b ]; then\n  cd ../b\nfi\n"),
        ("a/fn.sh", "there() {\n  cd ../b\n}\n"),
        ("a/next.sh", ". ./go.sh\n"),
        ("a/dir.sh", "export D=../b\n"),
        ("a/env.sh", env),
        ("a/far.sh", "log() {\n  echo \"$1\"\n}\nexport CI=1\n"),
        (
            "a/lib.sh",
            "# as in ../b: loading ...\nlog() { echo \"$1 ...\"; }\ngo() { cd \"$1\"; }\nup() {\n  cd ../b\n}\nlog x\nexport PYTHONPATH=\"../b:$PYTHONPATH\"\n",
        ),
        (
            "a/back.sh",
            "cd tests\ncd ..\npushd ../b >/dev/null\npopd >/dev/null\ncd ../b\ncd -\ncd \"$PWD\"\n",
        ),
        ("a/to.sh", "cd \"$T\"\n"),
        (
            "a/two.sh",
            "if [ -d ../b ]; then\n  way() { cd ../b; }\nelse\n  way() { cd .; }\nfi\nsecond() { cd \"$2\"; }\n",
        ),
        (
            "a/five.sh",
            "way() { :; }\nway() { true; }\nway() { echo; }\nway() { echo a; }\nway() { cd ../b; }\n",
        ),
        ("a/own.sh", "cd() { command cd ../b; }\n"),
        (
            "a/same.sh",
            "cd() { builtin cd \"$1\" && export HERE=1; }\n",
        ),
        ("a/loop.sh", "for d in ../b; do\n  cd \"$d\"\ndone\n"),
        (
            "a/.venv/bin/activate",
            "deactivate () {\n    cd /\n}\nexport V=1\n",
        ),
        ("a/Makefile", make),
    ];
    check_remarks(
        files,
        &[
            (". ./go.sh; pytest -q -rA", "none"),
            (". ./if.sh; pytest -q -rA", "none"),
            (". ./activate.sh; pytest -q -rA", "none"),
            (". ./fn.sh; there; pytest -q -rA", "none"),
            (". ./next.sh; pytest -q -rA", "none"),
            ("[ -f no.sh ] && . ./no.sh; pytest -q -rA", "beside"),
            ("eval \"cd ../b\" && pytest -q -rA", "none"),
            ("C='cd ../b'; eval \"$C\"; pytest -q -rA", "none"),
            // A function goes where it is told to when it is called.
            (". ./lib.sh; go ../b; pytest -q -rA", "none"),
            (". ./lib.sh; up; pytest -q -rA", "none"),
            ("eval 'go() { cd $1; }'; go ../b; pytest -q -rA", "none"),
            ("T=../b; . ./to.sh; pytest -q -rA", "none"),
            // Two functions of one name, one of the arguments, one called `cd`.
            (". ./two.sh; way; pytest -q -rA", "none"),
            (". ./two.sh; second . ../b; pytest -q -rA", "none"),
            (". ./own.sh; cd .; pytest -q -rA", "none"),
            (". ./same.sh; cd ../b; pytest -q -rA", "none"),
            (". ./same.sh; cd .; pytest -q -rA", "tested"),
            (". ./same.sh; cd ../b; cd ../a; pytest -q -rA", "tested"),
            (". ./five.sh; way; pytest -q -rA", "beside"),
            // Where it is cannot be told.
            (". ./to.sh; pytest -q -rA", "beside"),
            (". ./loop.sh; pytest -q -rA", "beside"),
            (". ./lib.sh; go \"$SOME\"; pytest -q -rA", "beside"),
            // It is here.
            (
                ". ./far.sh && pytest -q -rA --junitxml=$PWD/j.xml",
                "tested",
            ),
            (". ./far.sh && pytest -q -rA $OPTS", "beside"),
            (". ./lib.sh && log hi && pytest -q -rA", "tested"),
            (". ./lib.sh && go . && pytest -q -rA", "tested"),
            (". ./back.sh && pytest -q -rA", "tested"),
            // One of the values leads away.
            ("make e-q", "none"),
            ("make h-q", "none"),
            ("D=../b; cd $D; pytest -q -rA", "none"),
            ("D=.; [ -n \"$N\" ] || D=../b; export D; make d-q", "none"),
            // Here the text tells the place.
            ("cd ../b; pytest -q -rA", "none"),
            ("D=../b make d-q", "none"),
            ("export D=../b; make d-q", "none"),
            ("X=../b make x-q", "none"),
            (". ./dir.sh; make d-q", "none"),
            ("make a-q", "none"),
            // Nothing leads away.
            (". ./env.sh; pytest -q -rA", "tested"),
            (". .venv/bin/activate; pytest -q -rA", "tested"),
            (
                ". .venv/bin/activate && . ./env.sh && pytest -q -rA",
                "tested",
            ),
            ("eval \"export A=1\"; pytest -q -rA", "tested"),
            ("eval \"$(cat env.sh)\"; pytest -q -rA", "tested"),
            // They count, with the remark (since 1.0.0-rc.13): the Makefile has
            // the name of the directory beside.
            ("D=. make d-q", "beside"),
            ("make d-q", "beside"),
            ("make x-q", "beside"),
            ("make g-q", "beside"),
            ("make s-q", "beside"),
        ],
    );
}

// O2: a test that prints what a `unittest -v` of its own says gave the credit
// of a run to a test of the project that did not run. unittest writes to
// stderr: a list there says what ran.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn a_list_that_a_test_prints_is_not_that_of_the_run() {
    let run = "import unittest\n\n\nclass TestRun(unittest.TestCase):\n    def test_child(self):\n        self.assertEqual(abs(-1), 1)\n";
    let files = &[("a/tests/test_shop.py", UNIT), ("a/tests/test_run.py", run)][..];
    let nested = unit("test_shop", "ok");
    let outer = unit("test_shop", "ok").replace("TestShop.test_refund", "TestRun.test_child");
    let outer = outer
        .replace("test_refund", "test_child")
        .replace("test_shop", "test_run");
    let quiet = ".\n----------------------------------------------------------------------\nRan 1 test in 0.001s\n\nOK\n";
    let command = "python3 -m unittest discover -v -s tests";
    let pytest = "============ test session starts ============\ncollected 1 item\n\ntests/test_run.py::TestRun::test_child PASSED\n\n====== 1 passed in 0.01s ======\n";
    for (command, stdout, stderr, tested) in [
        (command, &nested[..], &outer[..], false),
        (
            "python3 -m unittest discover -s tests",
            &nested,
            quiet,
            false,
        ),
        (
            "python3 -m pytest -s tests/test_run.py",
            &format!("{nested}{pytest}"),
            "",
            false,
        ),
        // Its own list, and that of a run which writes to stdout.
        (command, "", &nested, true),
        (command, "a test prints\n", &nested, true),
        (command, &nested, "", true),
        (
            "python3 -m unittest discover -v -s tests 2>&1",
            "",
            &nested,
            true,
        ),
        ("python3 tests/run.py", &nested, "a warning\n", true),
        (
            "python3 -m pytest -v tests/test_run.py && python3 -m unittest -v tests.test_shop",
            pytest,
            &nested,
            true,
        ),
    ] {
        let r = verify(files, "", command, &[("python3", prints(stdout, stderr))]);
        let r = &r["requirements"][0];
        assert_eq!(r["evidence_level"] == "tested", tested, "{command}: {r:#}");
    }
}

// O3: the report had the command as it is written, with the secrets in it: the
// JSON and the Markdown always, and the reason of a run that failed in each
// format.
// @req(CP-79)
#[test]
fn a_command_is_shown_without_its_secrets() {
    use codeproof::exec::redact_command;
    const R: &str = "[REDACTED_SECRET]";
    for (command, shown) in [
        (
            "DB_PASSWORD=not-a-real-one pytest -v",
            format!("DB_PASSWORD={R} pytest -v"),
        ),
        (
            "export API_TOKEN='not a real one'; pytest",
            format!("export API_TOKEN={R}; pytest"),
        ),
        (
            "env A=1 MY_SECRET=\"not a real one\" pytest",
            format!("env A=1 MY_SECRET={R} pytest"),
        ),
        (
            "sh -c 'APP_KEY=not-real pytest -v'",
            format!("sh -c 'APP_KEY={R} pytest -v'"),
        ),
        (
            "docker run -e DB_PASS=not-real img pytest",
            format!("docker run -e DB_PASS={R} img pytest"),
        ),
        (
            "tool --token not-a-real-one -v",
            format!("tool --token {R} -v"),
        ),
        (
            "tool --api-key=not-a-real-one -v",
            format!("tool --api-key={R} -v"),
        ),
        (
            "set DB_PASSWORD=not-real&& pytest",
            format!("set DB_PASSWORD={R}&& pytest"),
        ),
        // One list for options, variables and headers.
        ("t --secret-key not-real", format!("t --secret-key {R}")),
        ("t --access-key=not-real", format!("t --access-key={R}")),
        ("t --private-key not-real", format!("t --private-key {R}")),
        ("t --pass not-real x", format!("t --pass {R} x")),
        ("t --pwd not-real", format!("t --pwd {R}")),
        ("t --credentials not-real", format!("t --credentials {R}")),
        ("t --accessToken not-real", format!("t --accessToken {R}")),
        ("DB_PWD=not-real t", format!("DB_PWD={R} t")),
        ("MYSQL_PWD=not-real t", format!("MYSQL_PWD={R} t")),
        ("t --token \\\n  not-real", format!("t --token \\\n  {R}")),
        ("DB_PASSWORD=\"$A\"not-real t", format!("DB_PASSWORD={R} t")),
        ("PGPASSWORD=not-real t", format!("PGPASSWORD={R} t")),
        ("DB_PASSWORD=-not-real t", format!("DB_PASSWORD={R} t")),
        ("DB_PASSWORD=%not-real t", format!("DB_PASSWORD={R} t")),
        (
            "env \"DB_PASSWORD=not real\" t",
            format!("env \"DB_PASSWORD={R}\" t"),
        ),
        (
            "sh -c \"DB_PASSWORD=\\\"not real\\\" t -v\"",
            format!("sh -c \"DB_PASSWORD={R} t -v\""),
        ),
        (
            "curl -H 'X-Api-Key: not-real' u && t",
            format!("curl -H 'X-Api-Key: {R}' u && t"),
        ),
        (
            "curl -H \"Authorization: Basic not:real\" u",
            format!("curl -H \"Authorization: {R}\" u"),
        ),
        // After the second review: what is taken without the variable, what is
        // added, and a name in which another word stands before.
        ("DB_PASSWORD=${X:-not-real} t", format!("DB_PASSWORD={R} t")),
        (
            "DB_PASSWORD=\"${X:-not-real}\" t",
            format!("DB_PASSWORD={R} t"),
        ),
        ("DB_PASSWORD+=not-real; t", format!("DB_PASSWORD+={R}; t")),
        (
            "DB_URL_PASSWORD=not-real t",
            format!("DB_URL_PASSWORD={R} t"),
        ),
        ("STRIPE_KEY=not-real t", format!("STRIPE_KEY={R} t")),
        ("JWT_KEY=not-real t", format!("JWT_KEY={R} t")),
    ] {
        assert_eq!(redact_command(command), shown);
        assert_eq!(redact_command(&shown), shown, "again");
    }
    let url = redact_command("DATABASE_URL=postgres://app:not-a-real-one@db/x pytest");
    assert!(!url.contains("not-a-real-one"), "{url}");
    assert!(url.contains("postgres://app:"), "{url}");
    for plain in [
        "pytest -v tests ../b",
        "PYTHONPATH=src pytest --junitxml=r.xml -k 'token or key'",
        "jest --passWithNoTests=true --ci",
        "DB_PASSWORD=$DB_PASSWORD pytest -v",
        "API_TOKEN=\"$TOKEN\" npm test",
        "USE_AUTH=1 SKIP_AUTH=false go test ./...",
        "cargo test --package token --test keys",
        "echo token refund && pytest",
        "AUTHOR=somebody MONKEY=patch PASSES=3 pytest",
        "AWS_REGION=eu-west-1 GITHUB_ACTIONS=true GH_REPO=a/b pytest",
        "tool --max-token 500 --no-token --token-type bearer x",
        "tool --token --verbose",
        "npm run token:refund && npm run password:reset",
        "PWD=/srv/app PASSWORD_FILE=/run/x PRIMARY_KEY=id pytest",
        "curl -H \"X-Api-Key: $KEY\" u",
        "set DB_PASSWORD=%DB_PASSWORD%",
        "DB_PASSWORD=${DB_PASSWORD:-} API_TOKEN=\"${A:-$B}\" pytest",
        "TOKENS=20 DISABLE_AUTH=yes PASSWORD_HASHER=md5 pytest",
        "tool --tokens 500 --pass-with-no-tests x",
        "CACHE_KEY=v1 SORT_KEY=name pytest",
    ] {
        assert_eq!(redact_command(plain), plain);
    }
}

// O3: the same in what `verify` writes. What is run is the command itself.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn a_report_has_no_secret_of_the_command() {
    let files = &[("a/tests/test_app.py", OWN)][..];
    let passed = session("", &[&line(ID, "PASSED")]);
    for (end, status) in [("", "verified"), ("exit 1", "failed")] {
        // It passes only with the value that the command gives it.
        let script = format!(
            "[ \"$DB_PASSWORD\" = not-a-real-one ] || exit 3\n{}\n{end}",
            prints(&passed, "")
        );
        let command = "DB_PASSWORD=not-a-real-one pytest -v";
        let r = verify(files, "", command, &[("pytest", script)]);
        let text = r.to_string();
        assert!(!text.contains("not-a-real-one"), "{r:#}");
        assert_eq!(
            r["test_run"]["command"],
            "DB_PASSWORD=[REDACTED_SECRET] pytest -v"
        );
        assert_eq!(
            r["test_run"]["exit_code"],
            i32::from(!end.is_empty()),
            "{r:#}"
        );
        let failed = text.contains("DB_PASSWORD=[REDACTED_SECRET] pytest -v` failed");
        assert_eq!(failed, status == "failed", "{r:#}");
    }
}

// O3, after the review: `compare` saw a new gate where the older report only
// showed the command with its secret.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn a_report_that_shows_the_whole_command_has_no_other_gate() {
    let files = &[("a/tests/test_app.py", OWN)][..];
    let command = "DB_PASSWORD=not-a-real-one pytest -v";
    let r = verify(files, "", command, &[("pytest", "exit 1".to_string())]);
    let now: codeproof::model::VerificationReport = serde_json::from_value(r).unwrap();
    let mut old = now.clone();
    let mut changed = 0;
    let gates = { old.threshold_failures.iter_mut() }.chain(&mut old.inconclusive_gates);
    for text in gates {
        let whole = text.replace("[REDACTED_SECRET]", "not-a-real-one");
        changed += usize::from(whole != *text);
        *text = whole;
    }
    assert!(changed > 0, "{:?}", now.threshold_failures);
    for (a, b) in [(&old, &now), (&now, &old)] {
        let diff = codeproof::compare::compare_reports(a, b);
        assert!(diff.evidence_regressions.is_empty(), "{diff:?}");
    }
    let mut passed = now.clone();
    passed.threshold_failures.clear();
    let diff = codeproof::compare::compare_reports(&passed, &old);
    let said = diff.evidence_regressions.join("\n");
    assert!(said.contains("a gate now fails"), "{said}");
    assert!(!said.contains("not-a-real-one"), "{said}");
}

// L1 of the joint review: the sum of a runner in a gate's text has its time,
// and `compare` saw another gate when that was another.
// @req(CP-79)
#[cfg(unix)]
#[test]
fn a_time_in_the_text_of_a_gate_makes_no_other_gate() {
    let files = &[("a/tests/test_app.py", OWN)][..];
    let r = verify(files, "", "pytest", &[("pytest", "exit 1".to_string())]);
    let mut old: codeproof::model::VerificationReport = serde_json::from_value(r).unwrap();
    let gate = |sum: &str| {
        vec![format!(
            "its runner reports failures: `{sum}` (t.py::test_a)"
        )]
    };
    old.threshold_failures = gate("1 failed in 0.06s");
    for (sum, is_same) in [
        ("1 failed in 0.07s", true),
        ("1 failed in 61.01s (0:01:01)", true),
        ("1 failed in 12ms", true),
        ("1 failed in a3s", false),
        ("1 error in 0.06s", false),
    ] {
        let mut now = old.clone();
        now.threshold_failures = gate(sum);
        let diff = codeproof::compare::compare_reports(&old, &now);
        let said = &diff.evidence_regressions;
        assert_eq!(said.is_empty(), is_same, "{sum}: {said:?}");
    }
}

// O1: each path is looked for in each directory that a run is given. With many
// of both that must not take the time of their product.
// @req(CP-79)
#[test]
fn many_directories_and_paths_take_time_in_proportion() {
    use std::time::{Duration, Instant};
    let run = |n: usize, ini: bool| {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        let root = top.join("a");
        // With it the `rootdir` is the project, else what is above all.
        if ini {
            write(&root, "pytest.ini", INI);
        }
        let mut lines = Vec::new();
        for i in 0..n {
            write(top, &format!("m{i}/x.txt"), "");
            let file = format!("tests/test_{i}.py");
            write(&root, &file, &OWN.replace("A-1", &format!("A-{i}")));
            lines.push(format!("{file}::test_refund PASSED"));
        }
        let (_, analyses) = codeproof::analyzer::analyze_repo(&root, &Default::default()).unwrap();
        let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
        let given: Vec<String> = (0..n).map(|i| format!("../m{i}")).collect();
        let command = format!("pytest -v tests {}", given.join(" "));
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let console = session("", &lines);
        let observed = parse_observed_tests_in(Some(&root), &console, "", true).unwrap();
        let start = Instant::now();
        let matches = codeproof::observed_match::match_results_of(
            Some(&root),
            Some(&command),
            &observed,
            &tests,
        );
        let took = start.elapsed();
        assert!(
            tests
                .iter()
                .all(|t| matches.of(t) != Observation::NotObserved)
        );
        took
    };
    for ini in [false, true] {
        let (mut small, mut large) = (Duration::MAX, Duration::MAX);
        let in_proportion = (0..4).any(|_| {
            small = small.min(run(100, ini));
            large = large.min(run(800, ini));
            large < small * 24
        });
        assert!(
            in_proportion,
            "8 times as many took {large:?} and not {small:?}"
        );
    }
}

// A call with a title that is no test in the list (a wrapper) shares each
// result with every loop that can have made it. What is said of such a list is
// said once, not again for each result: 600 loops and 1000 calls took minutes.
// @req(CP-79)
#[test]
fn what_many_loops_share_is_explained_once() {
    use std::time::{Duration, Instant};
    let run = |n: usize| {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut source =
            "const { it } = require('node:test');\nconst { itW } = require('./w');\n".to_string();
        for i in 0..n {
            source += &format!("for (const r of rows{i}) it(r.name, () => {{ check(r); }});\n");
        }
        for i in 0..2 * n {
            source += &format!("itW('call number {i}', () => {{ check({i}); }});\n");
        }
        write(root, "test/a.test.js", &source);
        let (_, analyses) = codeproof::analyzer::analyze_repo(root, &Default::default()).unwrap();
        let mut tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
        assert_eq!(tests.len(), n);
        let mut console = "TAP version 13\n".to_string();
        for i in 0..2 * n {
            let mut call = tests[0].clone();
            call.name = format!("call number {i}");
            (call.line, call.end_line) = (3 + n + i, 3 + n + i);
            tests.push(call);
            console += &format!("ok {} - call number {i}\n", i + 1);
        }
        console += &format!("1..{0}\n# tests {0}\n# pass {0}\n# fail 0\n", 2 * n);
        let observed = parse_observed_tests_in(Some(root), &console, "", true).unwrap();
        let start = Instant::now();
        let matches = codeproof::observed_match::match_results_of(
            Some(root),
            Some("node --test --test-reporter=tap"),
            &observed,
            &tests,
        );
        let took = start.elapsed();
        // Which loop made which result nobody can say, of those looked at.
        let said: Vec<_> = tests.iter().map(|t| matches.of(t)).collect();
        let unclear = |of: &[Observation]| of.iter().all(|s| *s == Observation::Ambiguous);
        assert!(unclear(&said[..512]), "{:?} {:?}", said[0], said[n]);
        took
    };
    // Both sizes are above the 512 calls that are looked at for one result.
    let (mut small, mut large) = (Duration::MAX, Duration::MAX);
    let in_proportion = (0..4).any(|_| {
        small = small.min(run(520));
        large = large.min(run(1040));
        // The lists and the results: 4 times, and 8 with a list for each.
        large < small * 6 && large < Duration::from_secs(20)
    });
    assert!(in_proportion, "twice as many took {large:?}, not {small:?}");
}
