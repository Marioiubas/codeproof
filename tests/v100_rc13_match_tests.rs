//! 1.0.0-rc.13: a name with a skip and a pass in what is printed, scripts and
//! Makefiles that start the tests of a neighbour, and files that an ignore
//! file hides (CP-80, findings O1, O2, O3 and O6 of the 1.0.0-rc.12 audit).
//!
//! The repository has the members `a`, which is verified, and `b`, with a file
//! and a test of the same names. What the runners print is as pytest 9.1, go
//! 1.24 and node 22 printed it for such a repository; no test needs one of
//! them.

use codeproof::observed::{Observation, parse_observed_tests_in};
#[cfg(unix)]
use serde_json::json;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const PY: &str =
    "from shop import refund\n\n\n# @req(A-1)\ndef test_refund():\n    assert refund(9, 5) == 4\n";
const PY_ROWS: &str = "import pytest\nfrom shop import refund\n\n\n# @req(A-1)\n@pytest.mark.parametrize(\"n\", [1, 2])\ndef test_refund(n):\n    assert refund(9, n) == 9 - n\n";
#[cfg(unix)]
const PY_TWIN: &str = "def test_refund():\n    assert int(\"4\") == 4\n";
const JS: &str = "const test = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('../src/shop.js');\n\n// @req(A-1)\ntest('refund', () => {\n  assert.strictEqual(refund(9, 5), 4);\n});\n";
const JS_INSIDE: &str = "const { describe, it } = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('../src/shop.js');\n\ndescribe('shop', () => {\n  // @req(A-1)\n  it('refund', () => {\n    assert.strictEqual(refund(9, 5), 4);\n  });\n});\n";
const VITEST: &str = "import { test, expect } from 'vitest';\nimport { refund } from '../src/shop.js';\n\n// @req(A-1)\ntest('refund', () => {\n  expect(refund(9, 5)).toBe(4);\n});\n";
const GO: &str = "package shop\n\nimport \"testing\"\n\n// @req(A-1)\nfunc TestRefund(t *testing.T) {\n\tif Refund(9, 5) != 4 {\n\t\tt.Fatal(\"bad\")\n\t}\n}\n";

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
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

/// Files, by path and text.
type Files<'a> = &'a [(&'a str, &'a str)];

/// What CodeProof says of the test `A-1` of `root`, and why, when `command`
/// printed this. `{root}` in it is where `root` is, and `reports` are results
/// files.
fn judge(root: &Path, command: &str, console: &str, reports: Files<'_>) -> (Observation, String) {
    let real = codeproof::paths::canonicalize(root).unwrap();
    let real = real.to_string_lossy().replace('\\', "/");
    let (_, analyses) = codeproof::analyzer::analyze_repo(root, &Default::default()).unwrap();
    let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
    let console = console.replace("{root}", &real);
    let console = parse_observed_tests_in(Some(root), &console, "", true);
    let names: Vec<String> = reports.iter().map(|(n, _)| (*n).to_string()).collect();
    for (name, text) in reports {
        write(root, name, text);
    }
    let since = std::time::SystemTime::UNIX_EPOCH;
    let in_files = codeproof::results_import::import(root, &names, since).observed;
    let observed = codeproof::results_import::merge(console, in_files);
    let observed = observed.expect("some results");
    let command = Some(command);
    let matches =
        codeproof::observed_match::match_results_of(Some(root), command, &observed, &tests);
    let own = |t: &&codeproof::model::TestCase| t.requirement_ids[..] == ["A-1"];
    let test = tests.iter().find(own).expect("the test of the project");
    let why = matches.why(test).unwrap_or_default().to_string();
    (matches.of(test), why)
}

/// Judges each case, a name with what was printed and whether the test gets
/// the credit, in one project with these files.
fn check(files: Files<'_>, command: &str, cases: &[(&str, String, bool)]) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let root = dir.path().join("a");
    for (path, text) in files {
        write(&root, path, text);
    }
    let mut wrong = Vec::new();
    for (name, console, ran) in cases {
        let (said, why) = judge(&root, command, console, &[]);
        // Where a pass is not believed, the reason says what to do.
        let is_told = why.contains("a skip and a pass under its name")
            && why.contains("names of their own")
            && why.contains("a command of its own")
            || why.contains("was skipped as a whole") && why.contains("a title of its own");
        let is = match said {
            Observation::Passed => *ran,
            Observation::Ambiguous => !ran && is_told,
            // The skip is its own, and says so.
            Observation::Ignored => !ran,
            _ => false,
        };
        if !is {
            wrong.push(format!("{name}: {said:?} {why}"));
        }
    }
    assert!(wrong.is_empty(), "{command}:\n{}", wrong.join("\n"));
}

/// What `node --test --test-reporter=tap` prints for these lines, each with
/// its indentation and its type behind a `|`.
fn tap(lines: &[&str]) -> String {
    let mut out = String::from("TAP version 13\n");
    for line in lines {
        let (said, kind) = line.split_once('|').unwrap_or((line, "test"));
        let pad = &said[..said.len() - said.trim_start().len()];
        out += &match said.trim_start().starts_with("ok") {
            true => format!(
                "{said}\n{pad}  ---\n{pad}  duration_ms: 0.7\n{pad}  type: '{kind}'\n{pad}  ...\n"
            ),
            false => format!("{pad}# Subtest: {}\n", said.trim()),
        };
    }
    out + "1..1\n# tests 1\n# pass 1\n# fail 0\n"
}

// O1, O2, O3: a title of TAP has no file, so a test that was skipped had the
// pass of another project's, or of another file's, under its title. Each hole
// before this was one way to hide where the second title came from.
// @req(CP-80)
#[test]
fn a_title_of_tap_with_a_skip_and_a_pass_credits_nobody() {
    let both = |one: &[&str], other: &[&str]| tap(one) + &tap(other);
    let run = "node --test --test-reporter=tap";
    let skip = "ok 1 - refund # SKIP needs a database";
    let base = ("src/shop.js", "exports.refund = (a, b) => a - b;\n");
    check(
        &[base, ("test/shop.test.js", JS)],
        run,
        &[
            ("two runs", both(&[skip], &["ok 1 - refund"]), false),
            ("the skip last", both(&["ok 1 - refund"], &[skip]), false),
            ("one run", tap(&[skip, "ok 2 - refund"]), false),
            (
                "still to do",
                both(&["ok 1 - refund # TODO"], &["ok 1 - refund"]),
                false,
            ),
            // Controls: no skip, or none under this title.
            ("one pass", tap(&["ok 1 - refund"]), true),
            (
                "another title",
                both(&["ok 1 - refund", "ok 2 - pays # SKIP"], &["ok 1 - sells"]),
                true,
            ),
            (
                "in a suite",
                tap(&[
                    "ok 1 - refund",
                    "shop",
                    "    ok 1 - refund # SKIP",
                    "ok 2 - shop|suite",
                ]),
                true,
            ),
        ],
    );
    let inside = |said: &str| ["shop", said, "ok 1 - shop|suite"].map(String::from);
    let of = |lines: &[String]| tap(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    let ran = of(&inside("    ok 1 - refund"));
    let skipped = of(&inside("    ok 1 - refund # SKIP"));
    check(
        &[base, ("test/shop.test.js", JS_INSIDE)],
        run,
        &[
            ("suites of one title", format!("{skipped}{ran}"), false),
            (
                "the whole suite",
                tap(&["ok 1 - shop # SKIP|suite"]) + &ran,
                false,
            ),
            // Controls: the path or the type tells them apart, and one that is
            // to be done has its own tests listed.
            (
                "a test, not a suite",
                ran.clone() + &tap(&["shop", "ok 1 - shop # SKIP"]),
                true,
            ),
            (
                "another suite",
                tap(&["ok 1 - cart # SKIP|suite"]) + &ran,
                true,
            ),
            (
                "outside of a suite",
                tap(&["ok 1 - refund # SKIP"]) + &ran,
                true,
            ),
            (
                "a suite to do",
                tap(&["shop", "    ok 1 - refund", "ok 1 - shop # TODO|suite"]),
                true,
            ),
        ],
    );
    // The suite that was skipped is another file's, which says what is in it.
    let whole = tap(&["ok 1 - shop # SKIP|suite"]) + &ran;
    let suite = |head: &str, title: &str| {
        format!(
            "const {{ describe, it }} = require('node:test');\n{head} () => {{\n  it({title}, () => {{}});\n}});\n"
        )
    };
    let option = "describe('shop', { skip: process.platform !== 'win32' },";
    for (head, title, ran) in [
        (option, "'refund'", false),
        ("describe.skip('shop',", "'refund'", false),
        ("describe('shop', options,", "'refund'", false),
        (option, "`${name}`", false),
        // Controls.
        (option, "'opens a path'", true),
        ("describe.skip('shop',", "'opens a path'", true),
    ] {
        let other = suite(head, title);
        let files = [
            base,
            ("test/shop.test.js", JS_INSIDE),
            ("test/win.test.js", &other),
        ];
        check(&files, run, &[(head, whole.clone(), ran)]);
    }
    // Vitest writes the file before the title.
    let line = |file: &str, said: &str| {
        format!("TAP version 13\n1..1\nok 1 - test/{file}.test.js > refund{said}\n")
    };
    check(
        &[
            base,
            ("test/shop.test.js", VITEST),
            ("test/cart.test.js", &VITEST.replace("// @req(A-1)\n", "")),
        ],
        "vitest run --reporter=tap-flat",
        &[
            (
                "one file twice",
                line("shop", " # SKIP") + &line("shop", ""),
                false,
            ),
            (
                "control, two files",
                line("cart", " # SKIP") + &line("shop", ""),
                true,
            ),
        ],
    );
}

const ID: &str = "tests/test_app.py::test_refund";

/// `pytest -q -rA`: no header, and a skip has a line and no name.
fn quiet(lines: &[&str]) -> String {
    let passed = lines.iter().filter(|l| l.starts_with("PASSED")).count();
    let skipped = lines.len() - passed;
    format!(
        "{}\n==== short test summary info ====\n{}\n{passed} passed, {skipped} skipped in 0.01s\n",
        ".".repeat(lines.len()),
        lines.join("\n")
    )
}

/// `pytest -v`, with this `rootdir` in its header if there is one.
fn verbose(rootdir: &str, lines: &[&str]) -> String {
    let passed = lines.iter().filter(|l| l.contains(" PASSED")).count();
    let skipped = lines.len() - passed;
    let head = match rootdir {
        "" => String::new(),
        dir => format!("rootdir: {dir}\n"),
    };
    format!(
        "======= test session starts =======\n{head}collected {} items\n\n{}\n\n====== {passed} passed, {skipped} skipped in 0.01s ======\n",
        lines.len(),
        lines.join("\n")
    )
}

// O2 and O3: with `-q -rA` pytest prints no `rootdir`, and a skip as a line of
// a file, so the skip of the project's test and the pass of its namesake were
// told apart by nobody.
// @req(CP-80)
#[test]
fn a_pass_of_pytest_that_has_no_place_needs_every_run_without_a_skip() {
    let pass = "PASSED tests/test_app.py::test_refund";
    let (skip, other) = (
        "SKIPPED [1] tests/test_app.py:6: needs a database",
        "SKIPPED [1] tests/test_cart.py:3: needs a database",
    );
    let (ran, skipped) = (format!("{ID} PASSED"), format!("{ID} SKIPPED (x)"));
    let (ran, skipped) = (ran.as_str(), skipped.as_str());
    let two = |a: String, b: String| a + &b;
    let files = [
        ("pytest.ini", "[pytest]\n"),
        ("src/shop.py", "def refund(a, b):\n    return a - b\n"),
    ];
    let with = |test| [&files[..], &[("tests/test_app.py", test)]].concat();
    let command = "sh all.sh";
    check(
        &with(PY),
        command,
        &[
            ("quiet", two(quiet(&[skip]), quiet(&[pass])), false),
            (
                "quiet, the pass first",
                two(quiet(&[pass]), quiet(&[skip])),
                false,
            ),
            (
                "a line of a conftest",
                two(
                    quiet(&["SKIPPED [1] tests/conftest.py:9: no"]),
                    quiet(&[pass]),
                ),
                false,
            ),
            (
                "no last line (-qq)",
                two(quiet(&[skip]), quiet(&[pass]))
                    .lines()
                    .filter(|l| !l.contains(" in 0.01s"))
                    .map(|l| format!("{l}\n"))
                    .collect(),
                false,
            ),
            (
                "no header",
                two(verbose("", &[skipped]), verbose("", &[ran])),
                false,
            ),
            (
                "a header, and then none",
                two(verbose("{root}", &[skipped]), quiet(&[pass])),
                false,
            ),
            (
                "two directories of a container",
                two(verbose("/w/a", &[skipped]), verbose("/w/b", &[ran])),
                false,
            ),
            (
                "a row of the other",
                two(
                    verbose("", &[skipped]),
                    verbose("", &[&format!("{ID}[1] PASSED")]),
                ),
                false,
            ),
            // Controls.
            (
                "a conftest of other tests",
                two(
                    quiet(&["SKIPPED [1] tests/slow/conftest.py:9: no"]),
                    quiet(&[pass]),
                ),
                true,
            ),
            (
                "a skip of another file",
                two(quiet(&[other]), quiet(&[pass])),
                true,
            ),
            (
                "another test of the file, in one run",
                quiet(&[pass, "SKIPPED [1] tests/test_app.py:12: no"]),
                true,
            ),
            (
                "the same twice",
                {
                    let line = "SKIPPED [1] tests/test_app.py:12: no";
                    two(quiet(&[pass, line]), quiet(&[pass, line]))
                },
                true,
            ),
            (
                "one project, twice",
                two(verbose("{root}", &[skipped]), verbose("{root}", &[ran])),
                true,
            ),
            (
                "a container, twice",
                two(verbose("/w", &[skipped]), verbose("/w", &[ran])),
                true,
            ),
            (
                "the pass is of the project",
                two(verbose("", &[skipped]), verbose("{root}", &[ran])),
                true,
            ),
        ],
    );
    // One `pytest.ini` above two projects, which print one `rootdir` then.
    let above = two(
        verbose("{root}/..", &[skipped]),
        verbose("{root}/..", &[ran]),
    );
    check(
        &with(PY),
        command,
        &[("control, above", above.clone(), true)],
    );
    let beside = [&with(PY)[..], &[("../b/tests/test_app.py", PY)]].concat();
    let own = two(verbose("{root}", &[skipped]), verbose("{root}", &[ran]));
    check(
        &beside,
        command,
        &[
            ("above two", above, false),
            ("control, two of its own", own, true),
            (
                "a container, twice, and one beside",
                two(verbose("/w", &[skipped]), verbose("/w", &[ran])),
                false,
            ),
        ],
    );
    let (one, two_) = (format!("{ID}[1] PASSED"), format!("{ID}[2] SKIPPED (x)"));
    check(
        &with(PY_ROWS),
        command,
        &[("control, rows", verbose("", &[&one, &two_]), true)],
    );
}

// A script that copied the test to a directory of its own, ran it there and
// removed it had the pass for the project.
// @req(CP-80)
#[test]
fn a_run_of_pytest_in_a_directory_that_is_gone_is_not_of_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo/a");
    write(&root, "pytest.ini", "[pytest]\n");
    write(&root, "tests/test_app.py", PY);
    let real = codeproof::paths::canonicalize(dir.path()).unwrap();
    let beside = real.join("repo/b").to_string_lossy().replace('\\', "/");
    let gone = tempfile::tempdir().unwrap();
    let there = gone.path().to_string_lossy().replace('\\', "/");
    drop(gone);
    for (rootdir, is_own) in [
        (there.as_str(), false),
        (&*beside, false),
        // Controls: here, a container, another machine.
        ("{root}", true),
        ("/app", true),
        ("/ci/work/a", true),
        ("C:\\ci\\work", true),
    ] {
        let ran = verbose(rootdir, &[&format!("{ID} PASSED")]);
        let (said, why) = judge(&root, "sh ci.sh", &ran, &[]);
        assert_eq!(said == Observation::Passed, is_own, "{rootdir}: {why}");
    }
}

// O6: the block of a package twice, the second printed by a test, or two
// modules of one path: the name had a skip and a pass, and the pass counted.
// @req(CP-80)
#[test]
fn a_go_package_with_two_blocks_credits_no_name_with_a_skip() {
    let block = |package: &str, said: &str| {
        format!(
            "=== RUN   TestRefund\n--- {said}: TestRefund (0.00s)\nPASS\nok  \t{package}\t0.002s\n"
        )
    };
    let a = "example.com/a";
    // The same with a subtest, of which `said` is what each did.
    let with_sub = |said: &str, sub: &str| {
        let line = format!("--- {said}: TestRefund (0.00s)\n");
        let sub = format!("{line}    --- {sub}: TestRefund/small (0.00s)\n");
        block(a, said).replace(&line, &sub)
    };
    let rows = |rows: &[(&str, &str)]| {
        let sub =
            |(name, said): &(&str, &str)| format!("    --- {said}: TestRefund/{name} (0.00s)\n");
        let line = "--- PASS: TestRefund (0.00s)\n";
        let subs: String = rows.iter().map(sub).collect();
        block(a, "PASS").replace(line, &format!("{line}{subs}"))
    };
    let helper = "=== RUN   TestHelper\n--- PASS: TestHelper (0.00s)\nPASS\n".repeat(2);
    let own = format!("=== RUN   TestExec\n{helper}--- PASS: TestExec (0.01s)\n");
    let program = |block: String| block.replace(&format!("ok  \t{a}\t0.002s\n"), "");
    let event = |package: &str, action: &str| {
        let begun =
            format!("{{\"Action\":\"run\",\"Package\":\"{package}\",\"Test\":\"TestRefund\"}}\n");
        let line = |a: &str, t: &str| {
            format!("{{\"Action\":\"{a}\",\"Package\":\"{package}\"{t},\"Elapsed\":0}}\n")
        };
        begun + &line(action, ",\"Test\":\"TestRefund\"") + &line("pass", "")
    };
    check(
        &[
            ("go.mod", "module example.com/a\n\ngo 1.24\n"),
            (
                "shop.go",
                "package shop\n\nfunc Refund(a, b int) int { return a - b }\n",
            ),
            ("shop_test.go", GO),
        ],
        "sh all.sh",
        &[
            ("two blocks", block(a, "SKIP") + &block(a, "PASS"), false),
            (
                "the pass first",
                block(a, "PASS") + &block(a, "SKIP"),
                false,
            ),
            (
                "a skip, and a subtest",
                block(a, "SKIP") + &with_sub("PASS", "PASS"),
                false,
            ),
            (
                "a subtest, and a skip",
                with_sub("PASS", "PASS") + &block(a, "SKIP"),
                false,
            ),
            // Every row was skipped in one of two, whatever the rows are called.
            (
                "other rows",
                rows(&[("win", "SKIP")]) + &rows(&[("lin", "PASS")]),
                false,
            ),
            (
                "other rows first",
                rows(&[("lin", "PASS")]) + &rows(&[("win", "SKIP")]),
                false,
            ),
            (
                "rows, and none",
                rows(&[("win", "SKIP")]) + &block(a, "PASS"),
                false,
            ),
            // Two programs that `go test -c` made name no package.
            (
                "two programs",
                program(rows(&[("win", "SKIP")])) + &program(rows(&[("lin", "PASS")])),
                false,
            ),
            (
                "two programs, the pass first",
                program(rows(&[("lin", "PASS")])) + &program(rows(&[("win", "SKIP")])),
                false,
            ),
            // A test that starts its own binary twice, which is no other
            // program: it has not ended.
            (
                "a test that starts itself",
                block(a, "PASS").replace("PASS\nok", &format!("{own}PASS\nok")),
                true,
            ),
            (
                "a test that starts itself, and another program",
                program(block(a, "PASS").replace("PASS\nok", &format!("{own}PASS\nok")))
                    + &program(rows(&[("win", "SKIP")])),
                false,
            ),
            // Controls.
            (
                "a program, twice",
                program(rows(&[("win", "SKIP"), ("lin", "PASS")])).repeat(2),
                true,
            ),
            (
                "a test that prints the end",
                format!(
                    "=== RUN   TestLog\nPASS\n--- PASS: TestLog (0.00s)\n{}",
                    rows(&[("lin", "PASS")])
                ),
                true,
            ),
            (
                "some rows skipped, twice",
                rows(&[("win", "SKIP"), ("lin", "PASS")]).repeat(2),
                true,
            ),
            (
                "with subtests, twice",
                with_sub("PASS", "PASS") + &with_sub("PASS", "PASS"),
                true,
            ),
            (
                "a subtest of another package",
                block("example.com/b", "SKIP") + &with_sub("PASS", "PASS"),
                true,
            ),
            // `go test -json ./... && DB=1 go test -json ./...`
            ("events", event(a, "skip") + &event(a, "pass"), true),
            ("one block", block(a, "PASS"), true),
            ("run again", block(a, "PASS") + &block(a, "PASS"), true),
            (
                "another package",
                block("example.com/b", "SKIP") + &block(a, "PASS"),
                true,
            ),
        ],
    );
}

// The rule must leave what the results tell apart: two results files are two
// runs, and so are two projects of a browser matrix.
// @req(CP-80)
#[test]
fn two_results_files_stay_two_runs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let root = dir.path().join("a");
    write(
        &root,
        "src/shop.py",
        "def refund(a, b):\n    return a - b\n",
    );
    write(&root, "tests/test_app.py", PY);
    let report = |skip: &str| {
        format!(
            "<testsuites><testsuite name=\"pytest\" tests=\"1\"><testcase classname=\"tests.test_app\" name=\"test_refund\" time=\"0.1\">{skip}</testcase></testsuite></testsuites>"
        )
    };
    let (ran, skipped) = (report(""), report("<skipped message=\"no\"/>"));
    let two = [("one.xml", skipped.as_str()), ("two.xml", ran.as_str())];
    let (said, why) = judge(&root, "tox", "", &two);
    assert_eq!(said, Observation::Passed, "{why}");
    let one = [skipped.trim_end_matches("</testsuite></testsuites>"), &ran]
        .concat()
        .replacen("<testsuites><testsuite name=\"pytest\" tests=\"1\"><testcase classname=\"tests.test_app\" name=\"test_refund\" time=\"0.1\"></testcase>", "<testcase classname=\"tests.test_app\" name=\"test_refund\" time=\"0.1\"></testcase>", 1);
    let (said, why) = judge(
        &root,
        "tox",
        "",
        &[("one.xml", &one), ("two.xml", &skipped)],
    );
    assert_eq!(said, Observation::Ambiguous, "{why}");
}

/// The files of the two members, for pytest.
#[cfg(unix)]
const MEMBERS: Files<'_> = &[
    ("a/pytest.ini", "[pytest]\n"),
    ("b/pytest.ini", "[pytest]\n"),
    ("a/src/shop.py", "def refund(a, b):\n    return a - b\n"),
    ("a/tests/test_app.py", PY),
    ("b/tests/test_app.py", PY_TWIN),
];

#[cfg(unix)]
const GONE: &str = "/tmp/codeproof-is-not-there/app";

/// Runs each command in `a`, where `pytest` only says that `test_refund`
/// passed, beside these files. The test must have no credit ("none") where the
/// command is read and runs both members, the remark that the results may be
/// those of `b` ("beside") where it can lead there, and else neither. With `V`
/// set, pytest has a header with that `rootdir`: "gone" is no credit for one
/// that is not there, with a reason that names it.
#[cfg(unix)]
fn check_remarks(cases: &[(&str, Files<'_>, &str)]) {
    use std::os::unix::fs::PermissionsExt;
    let wrong = std::sync::Mutex::new(Vec::new());
    let make_executable = |p: &Path| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let judge = |(command, files, said): &(&str, Files<'_>, &str)| {
        let dir = tempfile::tempdir().unwrap();
        let (top, bin) = (dir.path().join("repo"), dir.path().join("bin"));
        for (path, text) in MEMBERS.iter().chain(*files) {
            write(&top, path, text);
            if text.starts_with("#!") {
                make_executable(&top.join(path));
            }
        }
        let tap = "TAP version 13\\n# Subtest: refund\\nok 1 - refund\\n  ---\\n  duration_ms: 1\\n  type: \\047test\\047\\n  ...\\n1..1\\n# tests 1\\n# pass 1\\n";
        let tool = format!(
            "#!/bin/sh\n[ -z \"$LIST\" ] || exec cat \"$LIST\"\n[ -z \"$TAP\" ] || {{ printf '{tap}'; exit; }}\n[ -z \"$V\" ] || printf '==== test session starts ====\\nrootdir: %s\\n' \"$V\"\nprintf 'PASSED {ID}\\n1 passed in 0.01s\\n'\n"
        );
        for name in [
            "pytest", "make", "npm", "uv", "pip", "python3", "docker", "sudo", "node",
        ] {
            write(&bin, name, &tool);
            make_executable(&bin.join(name));
        }
        let root = top.join("a");
        let toml = format!(
            "[project]\nname = \"p\"\ntest_command = {}\n[[requirements]]\nid = \"A-1\"\ntitle = \"t\"\nfiles = []\ntests = []\n",
            json!(command)
        );
        write(&root, "codeproof.toml", &toml);
        git(&top, &["init", "-q", "-b", "main"]);
        git(&top, &["add", "-A"]);
        let path = std::env::var("PATH").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never", "verify", ".", "--format", "json"])
            .env("PATH", format!("{}:{path}", bin.display()))
            .current_dir(&root)
            .output()
            .unwrap();
        let r: serde_json::Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"));
        let r = &r["requirements"][0];
        let notes = format!("{} {}", r["limitations"], r["reasons"]);
        let is = match r["evidence_level"].as_str() {
            Some("none") if notes.contains(&format!("`rootdir: {GONE}`")) => "gone",
            Some("tested") if notes.contains("Start the runner in") => "beside",
            Some(level) => level,
            None => "?",
        };
        if is != *said {
            let files: Vec<&str> = files.iter().map(|f| f.1).collect();
            let line = format!(
                "`{command}`: {is}, not {said}: {notes}\n{}",
                files.join("\n")
            );
            wrong.lock().unwrap().push(line);
        }
    };
    std::thread::scope(|s| {
        for part in cases.chunks(cases.len().div_ceil(4)) {
            s.spawn(|| part.iter().for_each(&judge));
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// O2: a script that is given `ci`, `build` or `install` was taken for a program
// that installs something, and nothing in it was read.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn a_script_of_the_project_is_read_whatever_it_is_given() {
    let both = "#!/bin/sh\nset -e\ncd \"$(dirname \"$0\")/..\"\n(cd a && pytest -q -rA)\n(cd b && pytest -q -rA)\n";
    let own = "#!/bin/sh\nset -e\ncd \"$(dirname \"$0\")/../a\"\npytest -q -rA\n";
    let python =
        "#!/usr/bin/env python3\nimport subprocess\nsubprocess.run('pytest -q -rA', cwd='../b')\n";
    let scripts: Files<'_> = &[
        ("scripts/both.sh", both),
        ("scripts/own.sh", own),
        (
            "bin/both",
            &both.replace("/bin/sh", "/usr/bin/env -S bash -e"),
        ),
        ("bin/own.sh", own),
        ("scripts/run.sh", python),
        ("a/setup.sh", "#!/bin/sh\nnpm ci\n"),
        (
            "a/node_modules/.bin/tsc",
            "#!/bin/sh\nexec node \"$0\" \"$@\"\n",
        ),
        (
            "a/package.json",
            "{\"scripts\":{\"both\":\"../scripts/both.sh ci\",\"own\":\"../scripts/own.sh ci\"}}\n",
        ),
        ("a/Makefile", "both:\n\t../scripts/both.sh ci\n"),
    ];
    let mut cases = Vec::new();
    for word in ["install", "ci", "build", "unit", ""] {
        cases.push((format!("../scripts/both.sh {word}"), "none"));
    }
    for word in ["ci", "build"] {
        cases.push((format!("../scripts/own.sh {word}"), "tested"));
        cases.push((format!("../scripts/run.sh {word}"), "beside"));
    }
    for (command, said) in [
        ("env CI=1 ../scripts/both.sh ci", "none"),
        ("../bin/both ci", "none"),
        ("../bin/own.sh ci", "tested"),
        ("npm run both", "none"),
        ("npm run own", "tested"),
        ("make both", "none"),
        // What only installs or builds.
        ("./setup.sh install && pytest -q -rA", "tested"),
        ("npm ci && pytest -q -rA", "tested"),
        ("uv sync && pytest -q -rA", "tested"),
        ("pip install -e . && pytest -q -rA", "tested"),
        (".venv/bin/pip install -e .; pytest -q -rA", "tested"),
        ("node_modules/.bin/tsc build; pytest -q -rA", "tested"),
    ] {
        cases.push((command.to_string(), said));
    }
    let cases: Vec<_> = cases
        .iter()
        .map(|(c, s)| (c.as_str(), scripts, *s))
        .collect();
    check_remarks(&cases);
}

// O3: what a target needs was dropped where a pattern or a function makes it,
// and `make` can do more than is read. Its plain forms are followed. For the
// rest, the remark is there if anything that `make` reads has the name of the
// directory beside or makes names.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn make_has_a_remark_when_what_it_reads_can_lead_to_a_directory_beside() {
    let rule = "test-%:\n\tcd $* && pytest -q -rA\n";
    let own = "test:\n\tcd a && pytest -q -rA\n";
    let made = |head: &str| format!(".PHONY: test\n{head}\n{rule}");
    // Both members, by what is followed.
    let followed = [
        "PKGS = a b\ntest: $(PKGS:%=test-%)",
        "PKGS = a b\ntest: | $(PKGS:%=test-%)",
        "PKGS = a b\nT = $(PKGS:%=test-%)\ntest: $(T)",
        "PKGS = a b\ntest: $(PKGS:=.test)\n%.test:\n\tcd $* && pytest -q -rA",
        "test: run-a run-b\nrun-a run-b: run-%: test-%",
        "T = run-a run-b\ntest: $(T)\n$(T): run-%: test-%\n\t@echo done",
        "test: run-a run-b\nrun-a run-b: run-%:\n\tcd $* && pytest -q -rA",
        ".DEFAULT_GOAL := test\ntest: test-a test-b",
        // Either side can be the one.
        "ifeq ($(ALL),1)\nT = a\nelse\nT = b\nendif\ntest: test-$(T)",
    ];
    // By a name or a word that is somewhere.
    let can_lead = [
        "PKGS = a b\ntest: $(addprefix test-,$(PKGS))",
        "PKGS = $(shell cat t.txt)\ntest: $(PKGS:%=test-%)",
        "test: $(patsubst %/pytest.ini,test-%,$(wildcard */pytest.ini))",
        "test: all\n$(foreach p,a b,$(eval all: test-$(p)))",
        "test: test-a\nother: test-b",
        "test-a test-b: README.md\ntest: test-a test-b",
        "include\tmk/all.mk",
        "include mk/top.mk",
        "include mk/no.mk\ntest: test-a",
        "-include mk/no.mk\ntest: test-a",
        "T != cat t.txt\ntest: test-a",
        ".RECIPEPREFIX = >\ntest: test-a\n> @true",
        "define both\ntest-a\nendef\ntest: $(both)",
        "SHELL := ./mysh\ntest: test-a",
        "MAKEFLAGS += --eval=x\ntest: test-a",
        "test: test-a\nother:\n\t./all.sh",
        "test: test-a\nother:\n\tcd .. && pytest",
        "test: test-a\nother:\n\tfor d in *; do (cd $$d && pytest); done",
        "test: test-a\nother:\n\tcat t.txt | xargs pytest",
        "test: test-a\nother: go-c\ngo-%:\n\tcd svc-$* && pytest",
        "PKGS = a b\ntest: $(patsubst %,test-%,$(PKGS))",
        "PKGS = a b\ntest: $(foreach p,$(PKGS),test-$(p))",
        "PKGS = $(shell echo a b)\ntest: $(PKGS:%=test-%)",
        "  include mk/*.mk",
        "T != echo a b\ntest: test-a",
        "test: more\n.DEFAULT:\n\tcd b && pytest -q -rA",
        "define both\ntest-a test-b\nendef\ntest: $(both)",
        // Also where it leads to this member alone.
        "PKGS = a\ntest: $(PKGS:%=test-%)",
        "test: run-a\nrun-a run-b: run-%: test-%",
        "test: test-a README.md a/src/shop.py $(wildcard a/src/*.py)",
        "SRC = $(wildcard a/src/*.py a/tests/*.py)\ntest: $(SRC) test-a",
        "SRC = a/src/shop.py\ntest: $(SRC:.py=.pyc) test-a",
        "V := 1\ntest: test-a\nother: $(addprefix test-,b)",
        // Immediate, and another later.
        "D := b\nX := $(D)\nD := a\ntest: test-$(X)",
    ];
    let cannot = [
        "test: test-a",
        "test: test-a README.md a/src/shop.py",
        "SRC = a/src/shop.py a/pytest.ini\ntest: $(SRC) test-a",
        "test: test-a $(EXTRA)",
        "test: export CI = 1\ntest: test-a",
        "ifdef CI\nV = 1\nendif\ntest: test-a",
        ".DEFAULT_GOAL := test\n.SILENT:\ntest:: test-a",
        "SHELL := /usr/bin/env bash\n.SHELLFLAGS := -eu -o pipefail -c\ntest: test-a",
        "MAKEFLAGS += --no-print-directory\ntest: test-a",
        "V := $(shell git describe --tags)\ntest: test-a",
        "# Not for `b`, *.\ntest: test-a\nclean:\n\tfind a -name '*.pyc' -delete",
        "include mk/own.mk\ntest: test-a",
    ];
    let said = |all: &[&str], said| -> Vec<_> { all.iter().map(|h| (made(h), said)).collect() };
    let files = [
        said(&followed, "none"),
        said(&can_lead, "beside"),
        said(&cannot, "tested"),
    ];
    let files: Vec<_> = { files.iter().flatten() }
        .map(|(text, said)| {
            let files = [
                ("Makefile", text.as_str()),
                ("mk/all.mk", "test: test-a test-b\n"),
                ("mk/top.mk", "include mk/all.mk\n"),
                ("mk/own.mk", "V = 1\n"),
                ("mysh", "#!/bin/sh\ncd b && pytest -q -rA\n"),
                ("all.sh", "#!/bin/sh\ncd b && pytest -q -rA\n"),
                ("svc-c/tests/test_app.py", PY_TWIN),
            ];
            (files, *said)
        })
        .collect();
    let mut cases: Vec<_> = { files.iter() }
        .map(|(f, s)| ("make -s -C .. test", &f[..], *s))
        .collect();
    let more = made("test: test-a $(EXTRA)");
    let more = [("Makefile", &*more), ("other.mk", &*more)];
    let found = "S := $(shell find a -name '*.py')\ntest: $(S)\n\tcd a && pytest -q -rA\nclean:\n\trm -f x\n";
    let found = [("Makefile", found)];
    let maybe = "ifdef CI\nT = lint\nelse\nT =\nendif\ntest: $(T)\n\tcd a && pytest -q -rA\nlint:\n\t@true\n";
    let maybe = [("Makefile", maybe)];
    let numbers = format!("{own}1:\n\tcd b && pytest -q -rA\n");
    let numbers = [("Makefile", &*numbers)];
    let below = [("Makefile", "x:\n"), ("a/Makefile", "test: ; pytest -q\n")];
    // The same in the Makefile of the member.
    let needs = "\nhere:\n\tpytest -q -rA\ntest-b:\n\tcd ../b && pytest -q -rA\n";
    let inner = [
        "own: here\n.DEFAULT_GOAL := test-b",
        "own: here test-b",
        "T =\nifndef CI\nT = test-b\nendif\nown: here $(T)",
        "T = test-b\nown: here $T",
        "D = ../b\nexport D\nown: here\n\t./in.sh",
        "MAKEFLAGS += --environment-overrides\nD = .\nown: here",
    ]
    .map(|head| format!("{head}{needs}"));
    let inner = inner.each_ref().map(|text| [("a/Makefile", &**text)]);
    let [goal, both, chance, short, export, flags] = &inner;
    let nested = [
        ("a/Makefile", "include x.mk\nown: here test-b\n"),
        ("a/x.mk", "include y.mk\n"),
        ("a/y.mk", needs),
    ];
    let two = [
        ("a/x.mk", "own: here test-b\n"),
        ("a/y.mk", needs),
        ("a/z.mk", "own:\n\tpytest -q -rA\n"),
        ("a/v.mk", "V = 1\n"),
    ];
    // Nothing here has the name, but for what a file has that is not known.
    let script = [
        (
            "Makefile",
            "S = run\ntest:\n\tcd a && pytest -q -rA\n\tbash ci/$(S)\n",
        ),
        ("ci/run", "cd b && pytest -q -rA\n"),
    ];
    let known = [
        (
            "Makefile",
            "S = 1\ntest:\n\tcd a && pytest -q -rA\n\tbash ci/run $(S)\n",
        ),
        ("ci/run", "true\n"),
    ];
    // Two of them are a character, and the next line is one of its own.
    let slashes = "D = a\n# C:\\\\\nD = b\ntest:\n\tcd $(D) && pytest -q -rA\n";
    let slashes = [("Makefile", slashes)];
    let long = |n: usize| format!("X = {}\n{own}", "x y ".repeat(n));
    let (long, less) = (long(5000), long(3000));
    let (long, less) = ([("Makefile", &*long)], [("Makefile", &*less)]);
    cases.extend([
        ("EXTRA=test-b make -s -C .. test", &more[..], "beside"),
        ("make -s -C .. -f other.mk EXTRA=test-b test", &more, "none"),
        (
            "make -s -C .. --makefile=other.mk EXTRA=test-b test",
            &more,
            "none",
        ),
        ("make -s -C .. test", &found, "beside"),
        ("make -s -C .. test", &maybe, "tested"),
        ("make -s -j 4 -C .. test", &more, "tested"),
        ("make -s -C .. --eval=x test", &more, "beside"),
        ("make -s -C .. SHELL=/bin/bash test", &more, "tested"),
        // A number is a goal, unless an option takes it.
        ("make -s -C .. 1", &numbers[..], "none"),
        ("make -s -j 1 -C .. test", &more, "tested"),
        ("make -s -j$(nproc) -C .. test", &more, "tested"),
        // The Makefile of the member.
        ("make -s test", &below, "tested"),
        ("make -s", goal, "beside"),
        ("make -s own", both, "none"),
        ("make -s own", chance, "beside"),
        ("make -s own", short, "beside"),
        ("make -s own", export, "beside"),
        ("make -s own", flags, "beside"),
        ("D=../b make -s -e here", flags, "beside"),
        ("make -s own", &nested, "beside"),
        // Each file that it is given is read.
        ("make -s -f y.mk -f x.mk own", &two, "none"),
        ("make -s -f x.mk -f y.mk own", &two, "none"),
        ("make -s -f z.mk -f v.mk own", &two, "tested"),
        ("make -s -C .. test", &script, "beside"),
        ("make -s -C .. test", &known, "tested"),
        ("make -s -C .. test", &slashes, "none"),
        // A line that is too long is not looked at.
        ("make -s -C .. test", &long, "beside"),
        ("make -s -C .. test", &less, "tested"),
        // A `rootdir` says where the results are from.
        ("V=$PWD make -s -C .. test", &numbers, "tested"),
        ("make -s -C .. test", &numbers, "beside"),
    ]);
    check_remarks(&cases);
}

// The remark was there also where the file beside has no such test.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn make_has_no_remark_when_the_file_beside_has_no_such_test() {
    let py = "test:\n\tcd a && pytest -q -rA\nother:\n\tcd b && pytest -q -rA\n";
    let js = py.replace("pytest -q -rA", "node --test --test-reporter=tap");
    let own = "const test = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('../src/shop.js');\n\n// @req(A-1)\ntest('refund', () => {\n  assert.strictEqual(refund(9, 5), 4);\n});\n";
    let twin = |said: &str| format!("const test = require('node:test');\n{said}\n");
    let make = "make -s -C .. test";
    let py = [
        ("def test_other():\n    assert abs(-4) == 4\n", "tested"),
        // Controls: it has one, or can have it.
        (PY_TWIN, "beside"),
        ("from shared import *\n", "beside"),
        ("from cases import TestShared\n", "beside"),
        (
            "def test_other():\n    pass\n\nclass TestWeb(Shared):\n    pass\n",
            "beside",
        ),
        ("import cases\n", "beside"),
    ]
    .map(|(beside, said)| ([("Makefile", py), ("b/tests/test_app.py", beside)], said));
    let js_twins = [
        ("test('login', () => {});", "tested"),
        ("test('refund', () => {});", "beside"),
        ("for (const n of all) test(n, () => {});", "beside"),
        ("test(`re${'fund'}`, () => {});", "beside"),
        ("require('../../shared/tests.js')(test);", "beside"),
        (
            "test('login', () => {});\nrequire('../cases.js').run();",
            "beside",
        ),
        (
            "const { run } = require('../cases.js');\ntest('login', () => {});\nrun();",
            "beside",
        ),
        (
            "const { pay } = require('../src/pay.js');\ntest('login', () => {\n  pay(4);\n});",
            "tested",
        ),
    ]
    .map(|(beside, said)| (twin(beside), said));
    let js = js_twins.each_ref().map(|(beside, said)| {
        let files = [
            ("Makefile", &*js),
            ("a/tests/test_app.py", ""),
            ("a/src/shop.js", "exports.refund = (a, b) => a - b;\n"),
            ("a/test/index.test.js", own),
            ("b/test/index.test.js", beside),
        ];
        (files, *said)
    });
    let py = py.iter().map(|(files, said)| (make, &files[..], *said));
    let js = js
        .iter()
        .map(|(files, said)| ("TAP=1 make -s -C .. test", &files[..], *said));
    check_remarks(&py.chain(js).collect::<Vec<_>>());
}

// M-1: a test that is in Node's list, and is not credited since it can be that
// of the other member, was refused as one that the list does not have.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn a_test_in_nodes_list_that_can_be_of_two_members_is_not_missing_from_it() {
    let own = "const test = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('../src/shop.js');\n\n// @req(A-1)\ntest('refund', () => {\n  assert.strictEqual(refund(9, 5), 4);\n});\n";
    let twin =
        "const test = require('node:test');\ntest('refund', () => {});\ntest('login', () => {});\n";
    let sums = |n: usize| {
        [
            ("tests", n),
            ("suites", 0),
            ("pass", n),
            ("fail", 0),
            ("cancelled", 0),
            ("skipped", 0),
            ("todo", 0),
            ("duration_ms", 50),
        ]
    };
    let spec = |names: &[&str]| {
        let rows: String = names.iter().map(|n| format!("✔ {n} (0.61ms)\n")).collect();
        rows + &sums(names.len())
            .map(|(k, n)| format!("ℹ {k} {n}\n"))
            .concat()
    };
    let junit = |names: &[&str]| {
        let row =
            |n: &&str| format!("\t<testcase name=\"{n}\" time=\"0.000612\" classname=\"test\"/>\n");
        let rows: String = names.iter().map(row).collect();
        let sums = sums(names.len())
            .map(|(k, n)| format!("\t<!-- {k} {n} -->\n"))
            .concat();
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<testsuites>\n{rows}{sums}</testsuites>\n"
        )
    };
    let mut cases = Vec::new();
    for (reporter, list) in [
        ("spec", &spec as &dyn Fn(&[&str]) -> String),
        ("junit", &junit),
    ] {
        let run = format!("LIST=list.txt node --test --test-reporter={reporter}");
        let both = format!("{run} && cd ../b && {run}");
        let files = format!("{run} test/index.test.js ../b/test/index.test.js");
        for (command, here, there, said) in [
            (&both, &["refund"][..], &["refund", "login"][..], "traced"),
            (&both, &["refund"], &["login"], "traced"),
            (&files, &["refund", "refund", "login"], &[], "traced"),
            // Controls: no list has it, or the file ended before its test.
            (&both, &["pay"], &["login"], "none"),
            (&both, &["test/index.test.js"], &["refund", "login"], "none"),
            (&files, &["pay", "login"], &[], "none"),
        ] {
            cases.push((command.clone(), list(here), list(there), said));
        }
    }
    let files = |(_, here, there, _): &(String, String, String, &str)| {
        [
            ("a/tests/test_app.py", String::new()),
            (
                "a/src/shop.js",
                "exports.refund = (a, b) => a - b;\n".into(),
            ),
            ("a/test/index.test.js", own.into()),
            ("b/test/index.test.js", twin.into()),
            ("a/list.txt", here.clone()),
            ("b/list.txt", there.clone()),
        ]
    };
    let files: Vec<_> = cases.iter().map(files).collect();
    let files: Vec<_> = { files.iter() }
        .map(|f| f.each_ref().map(|(path, text)| (*path, text.as_str())))
        .collect();
    let cases = cases.iter().zip(&files);
    let cases = cases.map(|((command, _, _, said), files)| (&**command, &files[..], *said));
    check_remarks(&cases.collect::<Vec<_>>());
}

// L-3: a file called `activate` was taken for that of a virtual environment,
// whatever it does.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn a_script_called_activate_that_goes_elsewhere_is_followed() {
    let direct = ". .venv/bin/activate && pytest -q -rA";
    let make = "make -s -C .. test";
    let recipe = "test:\n\tcd a && . ../ci/activate && pytest -q -rA\n";
    let venv = "deactivate () {\n    cd /\n}\nVIRTUAL_ENV=/x\nexport VIRTUAL_ENV\n";
    let at = |path: &'static str, text: &'static str| [("Makefile", recipe), (path, text)];
    let (away, pushed) = (
        at("a/.venv/bin/activate", "cd ../b\n"),
        at("a/.venv/bin/activate", "pushd ../b\n"),
    );
    let (stays, none) = (at("a/.venv/bin/activate", venv), at("a/x", ""));
    let (make_away, make_stays) = (at("ci/activate", "cd ../b\n"), at("ci/activate", venv));
    check_remarks(&[
        (direct, &away, "none"),
        (direct, &pushed, "none"),
        (make, &make_away, "none"),
        // Controls: one that stays, and one that is not there yet.
        (direct, &stays, "tested"),
        (make, &none, "tested"),
        (make, &make_stays, "tested"),
    ]);
}

// A `rootdir` below `/tmp` that is gone was taken for a directory of this
// machine also where the command runs pytest in a container.
// @req(CP-80)
#[cfg(unix)]
#[test]
fn a_rootdir_of_a_container_is_not_one_that_is_gone() {
    let v = |rest: &str| format!("V={GONE} {rest}");
    let commands = [
        "docker run img pytest -v",
        "sh d.sh",
        "sh e.sh",
        "sh sudo.sh",
        "sh word.sh",
    ]
    .map(v);
    let files = [
        ("a/d.sh", "docker run img pytest -v\n"),
        ("a/e.sh", "pytest -v\n"),
        (
            "a/sudo.sh",
            "set -e; sudo -E A=1 docker run img pytest -v\n",
        ),
        // No command: what `echo` prints.
        (
            "a/word.sh",
            "echo \"act on a copy, no docker\"\npytest -v\n",
        ),
    ];
    let [direct, script, here, sudo, word] = &commands;
    check_remarks(&[
        (direct, &files, "beside"),
        (script, &files, "beside"),
        (here, &files, "gone"),
        (sudo, &files, "beside"),
        (word, &files, "gone"),
    ]);
}

// O1: a file that git tracks and an ignore file names was not read, so the
// title that it makes when it runs was that of nobody.
// @req(CP-80)
#[test]
fn a_tracked_file_is_read_whatever_an_ignore_file_says() {
    let rival = "const test = require('node:test');\nfor (const n of ['refund', 'fee']) test(n, () => {});\n";
    let hidden = [
        ("no ignore file", "test/fees.test.js", "", "", true),
        (".ignore", "test/fees.test.js", ".ignore", "fees*\n", true),
        (
            ".rgignore",
            "test/fees.test.js",
            ".rgignore",
            "fees*\n",
            true,
        ),
        (
            "nested",
            "test/fees.test.js",
            "test/.ignore",
            "fees*\n",
            true,
        ),
        (
            ".gitignore",
            "test/fees.test.js",
            ".gitignore",
            "fees*\n",
            true,
        ),
        ("a dot", ".t/fees.test.js", "", "", true),
        // Controls: a copy that is not tracked, and what is installed.
        ("a copy", "out/fees.test.js", ".gitignore", "out/\n", false),
        ("a package", "node_modules/x/fees.test.js", "", "", true),
    ];
    let mut wrong = Vec::new();
    for (name, path, ignore, text, is_tracked) in hidden {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/shop.js", "exports.refund = (a, b) => a - b;\n");
        write(root, "test/shop.test.js", JS);
        write(root, path, rival);
        if !ignore.is_empty() {
            write(root, ignore, text);
        }
        git(root, &["init", "-q", "-b", "main"]);
        git(root, &["add", "src", "test/shop.test.js"]);
        if is_tracked {
            git(root, &["add", "-f", path]);
        }
        let (said, why) = judge(root, "node --test", &tap(&["ok 1 - refund"]), &[]);
        let is_read = is_tracked && !path.starts_with("node_modules");
        if (said == Observation::Passed) == is_read
            || is_read && !why.contains("put together when it runs")
        {
            wrong.push(format!("{name}: {said:?} {why}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// The same walk looks for the `go.mod` that says where a package is.
// @req(CP-80)
#[test]
fn a_tracked_go_module_is_found_whatever_an_ignore_file_says() {
    let modules = codeproof::observed::parse_observed_tests_in;
    for (dir, ignore) in [("svc", ""), ("svc", "svc/\n"), (".svc", "")] {
        let top = tempfile::tempdir().unwrap();
        write(
            top.path(),
            &format!("{dir}/go.mod"),
            "module example.com/svc\n",
        );
        write(top.path(), ".ignore", ignore);
        git(top.path(), &["init", "-q", "-b", "main"]);
        git(top.path(), &["add", "-A", "-f"]);
        let console = "=== RUN   TestRefund\n--- PASS: TestRefund (0.00s)\nPASS\nok  \texample.com/svc\t0.002s\n";
        let observed = modules(Some(top.path()), console, "", true).unwrap();
        assert_eq!(observed.located[0].file, dir, "{ignore:?}: {observed:?}");
    }
}

/// The time that this thread has worked: other tests run at the same time, and
/// what they take from the machine is not the time that the names take.
#[cfg(unix)]
fn worked() -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the clock is one that every Unix has, and `t` is written to.
    let said = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    assert_eq!(said, 0);
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

#[cfg(not(unix))]
fn worked() -> Duration {
    static START: std::sync::LazyLock<std::time::Instant> =
        std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed()
}

// What is new is read once for each result: four times the results take four
// times as long, and sixteen times when each is compared with all others.
// @req(CP-80)
#[test]
fn names_with_a_skip_are_found_in_linear_time() {
    let in_tap = |n: usize| {
        let titles = (0..n).map(|i| format!("ok {i} - t{i} # SKIP\nok {i} - t{i}\n"));
        "TAP version 13\n".to_string() + &titles.collect::<String>()
    };
    let in_pytest = |n: usize| {
        let run = |i: usize| {
            quiet(&[
                &format!("PASSED tests/test_a.py::test_{i}"),
                "SKIPPED [1] tests/test_a.py:3: no",
            ])
        };
        (0..n).map(run).collect::<String>()
    };
    let shapes: [(&str, &dyn Fn(usize) -> String); 2] = [("TAP", &in_tap), ("pytest", &in_pytest)];
    for (name, make) in shapes {
        let took = |n: usize| {
            let text = make(n);
            let start = worked();
            let observed = parse_observed_tests_in(None, &text, "", true).unwrap();
            assert_eq!(observed.passed.len(), n, "{name}");
            worked() - start
        };
        // Both are timed at once, again and again: what else the machine does
        // makes one round slow, what is quadratic makes each.
        let floor = Duration::from_millis(20);
        let mut seen = Vec::new();
        let in_proportion = (0..8).any(|_| {
            let (small, large) = (took(5_000), took(20_000));
            seen.push((small, large));
            large < small.max(floor) * 8
        });
        assert!(in_proportion, "{name}, 5,000 and 20,000: {seen:?}");
    }
}
