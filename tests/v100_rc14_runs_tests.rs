//! 1.0.0-rc.14: what no run shows (CP-81, the part on runs of the 1.0.0-rc.13
//! audit). A results file made a run of planned tests one of tests that passed,
//! and a project in which nothing ran passed. Each refusal is checked beside a
//! control. The outputs are as pytest 9.1 and Surefire 3.2 and 3.5 print and
//! write them; none of these is needed here.
#![cfg(unix)]

use codeproof::accept::evidence::{
    AcceptanceReport, CheckVerdict, EvidenceIntegrity, EvidenceKind, Integrity,
    from_verification_report,
};
use codeproof::accept::gate::{Decision, GateOptions, Outcome, decide};
use codeproof::accept::policy::Policy;
use codeproof::config::WorkspaceConfig;
use codeproof::model::VerificationReport;
use codeproof::verifier::{VerifyOptions, verify_project};
use codeproof::workspace::{render_workspace, verify_workspace};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

struct Dir(tempfile::TempDir);

impl Dir {
    fn new(files: &[(&str, &str)]) -> Self {
        let d = Self(tempfile::tempdir().unwrap());
        for (rel, text) in files {
            d.write(rel, text);
        }
        d
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        if text.starts_with("#!") {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn options(&self) -> VerifyOptions {
        let mut opts = VerifyOptions::for_path(self.path(""));
        opts.write_artifact = false;
        opts
    }

    fn report(&self) -> VerificationReport {
        verify_project(&self.options()).unwrap()
    }
}

/// `pass, tested`, or the verdict with what stands in the way.
fn said(report: &VerificationReport) -> String {
    let level = |r: &codeproof::model::RequirementResult| r.evidence_level.label().to_string();
    let levels: Vec<String> = report.requirements.iter().map(level).collect();
    let verdict = report.verdict.label().to_lowercase();
    format!("{verdict} {}", levels.join(" ")).trim().to_string()
}

fn why(report: &VerificationReport) -> String {
    let all = report.inconclusive_gates.iter();
    all.chain(&report.limitations)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
}

// --- O1: tests that were only planned ------------------------------------

/// Prints what the file beside it has, and writes the results beside that.
const RUNS: &str =
    "#!/bin/sh\ncat \"$0.out\"\nif [ -f \"$0.xml\" ]; then cp \"$0.xml\" junit.xml; fi\n";
const TEST_PY: &str = "import pytest\nfrom pay import refund\n\n# @req(R-1)\ndef test_refund():\n    assert refund(10, 3) == 7\n";
const PAY_PY: &str = "def refund(t, p):\n    return t - p\n";
const MAPPED: &str = "[[requirements]]\nid = \"R-1\"\ntitle = \"x\"\n";

/// A command, the files beside it, and what is said of it.
type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
const NO: &str = "inconclusive none";
const YES: &str = "pass tested";

/// The report of pytest with this in its suite.
fn pytest_xml(counts: &str, cases: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><testsuites name=\"pytest tests\"><testsuite name=\"pytest\" {counts} time=\"0.019\" timestamp=\"2099-12-30T18:13:24.165906+00:00\" hostname=\"vm\">{cases}</testsuite></testsuites>"
    )
}
const CASE: &str = "<testcase classname=\"tests.test_pay\" name=\"test_refund\" time=\"0.000\" />";
const SKIP: &str = "<testcase classname=\"tests.test_pay\" name=\"test_later\" time=\"0.000\"><skipped type=\"pytest.skip\" message=\"later\">x</skipped></testcase>";
const COUNTS_1: &str = "errors=\"0\" failures=\"0\" skipped=\"0\" tests=\"1\"";
const COUNTS_0: &str = "errors=\"0\" failures=\"0\" skipped=\"0\" tests=\"0\"";
const NONE_RAN: &str = "tests/test_pay.py \n        tests/test_pay.py::test_refund\n\n============================ no tests ran in 0.02s =============================\n";
const ONE_RAN: &str = "tests/test_pay.py .                                                      [100%]\n\n============================== 1 passed in 0.02s ===============================\n";

// The names in a results file made `tested` of a run that only planned its
// tests, although its command, or what a file adds to it, said so.
// @req(CP-81)
#[test]
fn a_results_file_does_not_make_a_run_of_a_plan() {
    let mocha = |script: &str| format!("{{\"scripts\": {{\"test\": \"{script}\"}}}}");
    let (dry, plain) = (mocha("mocha --dry-run"), mocha("mocha"));
    let (off, own) = (
        mocha("mocha --dry-run=false"),
        mocha("mocha --config own.json"),
    );
    let ini = "[pytest]\naddopts = --setuponly\n";
    let pkg = |more: &str| format!("{{\"scripts\": {{\"test\": \"mocha\"}}, \"mocha\": {more}}}");
    let (pkg_dry, pkg_not) = (pkg("{\"dry-run\": true}"), pkg("{\"dry-run\": false}"));
    let cases: &[Case<'_>] = &[
        // Only listed, or only set up.
        ("bin/pytest --setup-only", &[], NO),
        ("bin/pytest --setup-plan -q", &[], NO),
        ("bin/pytest --setuponly", &[], NO),
        ("bin/pytest --setupplan", &[], NO),
        ("bin/pytest --co", &[], NO),
        ("PYTEST_ADDOPTS=--setup-plan bin/pytest", &[], NO),
        ("bin/pytest", &[("pytest.ini", ini)], NO),
        ("timeout 60 bin/pytest --setup-only && echo ok", &[], NO),
        ("bin/pytest --co -q; bin/pytest --setup-only", &[], NO),
        ("bin/mocha --dry-run", &[], NO),
        ("npm test", &[("package.json", &dry)], NO),
        (
            "npm test",
            &[
                ("package.json", &plain),
                (".mocharc.json", "{\"ui\": \"bdd\", \"dry-run\": true}"),
            ],
            NO,
        ),
        (
            "bin/mocha",
            &[(".mocharc.yml", "ui: bdd\ndry-run: true\n")],
            NO,
        ),
        ("npm test", &[("package.json", &pkg_dry)], NO),
        ("bin/rspec --dry-run", &[], NO),
        ("bin/rspec", &[(".rspec", "--color\n--dry-run\n")], NO),
        ("SPEC_OPTS=--dry-run bin/rspec", &[], NO),
        ("bin/robot --dryrun tests", &[], NO),
        // They run, whatever else they do.
        ("bin/pytest", &[], YES),
        ("bin/pytest -qq > /dev/null", &[], YES),
        ("bin/pytest --setup-show", &[], YES),
        ("timeout 60 bin/pytest", &[], YES),
        ("bin/pytest --co -q && bin/pytest", &[], YES),
        ("bin/pytest && bin/pytest --setup-only", &[], YES),
        ("bin/pytest -k '--setup-only'", &[], YES),
        (
            "bin/mocha --dry-run=false",
            &[(".mocharc.yml", "dry-run: true\n")],
            YES,
        ),
        ("npm test", &[("package.json", &off)], YES),
        (
            "npm test",
            &[
                ("package.json", &own),
                (".mocharc.json", "{\"dry-run\": true}"),
            ],
            YES,
        ),
        (
            "bin/mocha",
            &[(".mocharc.yml", "# dry-run: true\ndry-run: false\n")],
            YES,
        ),
        ("npm test", &[("package.json", &pkg_not)], YES),
        ("bin/rspec", &[(".rspec", "--color\n")], YES),
        // A task of another name may have run them.
        ("bin/mvn -DskipTests verify", &[], YES),
        ("bin/gradle build -x test", &[], YES),
    ];
    check_plans(cases);
}

/// Each command with these files beside it. Every runner in `bin` prints and
/// writes what a run does, so that only the command and the files tell.
fn check_plans(cases: &[Case<'_>]) {
    std::thread::scope(|s| {
        for some in cases.chunks(cases.len() / 4 + 1) {
            s.spawn(|| check_some_plans(some));
        }
    });
}

fn check_some_plans(cases: &[Case<'_>]) {
    for (command, files, wanted) in cases {
        let config = format!(
            "[project]\nname = \"x\"\ntest_command = '''PATH=\"$PWD/bin:$PATH\"; {command}'''\nresults = [\"junit.xml\"]\n{MAPPED}"
        );
        let d = Dir::new(&[
            ("codeproof.toml", &config),
            ("pay.py", PAY_PY),
            ("tests/test_pay.py", TEST_PY),
        ]);
        for bin in [
            "pytest", "mocha", "rspec", "robot", "mvn", "gradle", "ginkgo", "go", "bundle",
        ] {
            d.write(&format!("bin/{bin}"), RUNS);
            d.write(&format!("bin/{bin}.xml"), &pytest_xml(COUNTS_1, CASE));
            // As a runner that counts what it plans has it.
            let out = if bin == "mocha" {
                "\n  1 passing (3ms)\n"
            } else {
                ""
            };
            d.write(&format!("bin/{bin}.out"), out);
        }
        // As npm does: it says what it runs.
        d.write("bin/npm", "#!/bin/sh\ns=$(sed -n 's/.*\"test\": \"\\([^\"]*\\)\".*/\\1/p' package.json)\nprintf '\\n> x@1.0.0 test\\n> %s\\n\\n' \"$s\"\nsh -c \"$s\"\n");
        // macOS has none.
        d.write("bin/timeout", "#!/bin/sh\nshift\nexec \"$@\"\n");
        for (rel, text) in *files {
            d.write(rel, text);
        }
        let report = d.report();
        let why = why(&report);
        assert_eq!(said(&report), *wanted, "{command} {files:?}: {why}");
        let is_told = why.contains("only lists or plans");
        assert_eq!(is_told, *wanted == NO, "{command} {files:?}: {why}");
    }
}

// `.rspec` with the line ends of Windows, or `--dry`, and `dryRun` of Mocha
// were read as a run; an option in a comment, under another key or in a file
// that is not read was taken for one.
// @req(CP-81)
#[test]
fn the_options_of_a_runner_are_read_as_it_reads_them() {
    let rspec = |text: &'static str| [(".rspec", text)];
    let json = |text: &'static str| [(".mocharc.json", text)];
    let yaml = |text: &'static str| [(".mocharc.yml", text)];
    let two = |rc: &'static str, pkg: &'static str| [(".mocharc.json", rc), ("package.json", pkg)];
    let own = |ci: &'static str| [(".rspec", "--dry-run\n"), ("ci.rspec", ci)];
    let args = |text: &'static str| [("args.txt", text)];
    let cases: &[Case<'_>] = &[
        // RSpec: by lines, by the start of the name, one file or the other.
        ("rspec", &rspec("--color\r\n--dry-run\r\n"), NO),
        ("rspec", &rspec("--color &\n--dry\n"), NO),
        ("rspec", &rspec("--color # --dry-run\n"), NO),
        ("rspec", &rspec("--format 'a b'\n\"--dry-ru\"\n"), NO),
        ("rspec --dry", &[], NO),
        ("rspec --Dry_Run", &[], NO),
        ("SPEC_OPTS=--dry rspec -O ci.rspec", &own("--color\n"), NO),
        ("rspec -O ci.rspec", &own("--dry-run\n"), NO),
        ("rspec", &[(".rspec-local", "--dry-run\r\n")], NO),
        ("rspec", &rspec("--color\r\n  # --dry-run\r\n"), YES),
        ("rspec --dr", &[], YES),
        ("rspec -O ci.rspec", &own("--color\n"), YES),
        ("rspec --options=ci.rspec", &own("--color\n"), YES),
        // Mocha: one key of the whole, the first source that has it.
        ("mocha --dryRun", &[], NO),
        (
            "mocha",
            &[("package.json", "\u{feff}{\"mocha\": {\"dryRun\": true}}")],
            NO,
        ),
        (
            "mocha",
            &json("{\"ui\": \"a//b\", /* x */ \"dryRun\": true} // y\n"),
            NO,
        ),
        ("mocha", &yaml("\u{feff}ui: bdd\r\ndry-run: True\r\n"), NO),
        (
            "mocha",
            &yaml("---\n  ui: bdd\n  'dry-run' :\n    TRUE # x\n"),
            NO,
        ),
        (
            "mocha",
            &two("{\"ui\": \"bdd\"}", "{\"mocha\": {\"dry-run\": true}}"),
            NO,
        ),
        ("mocha --config c.yml", &[("c.yml", "dry-run: true\n")], NO),
        ("mocha --dry-run=false --dry-run", &[], NO),
        (
            "mocha",
            &two("{\"dry-run\": false}", "{\"mocha\": {\"dry-run\": true}}"),
            YES,
        ),
        ("mocha --no-config", &json("{\"dry-run\": true}"), YES),
        ("mocha --no-dry-run", &json("{\"dry-run\": true}"), YES),
        ("mocha --dry", &[], YES),
        ("mocha", &json("{\"a\": {\"dry-run\": true}}"), YES),
        (
            "mocha",
            &json("{/* \"dry-run\": true, */ \"ui\": \"bdd\"}"),
            YES,
        ),
        ("mocha", &yaml("ui: bdd\nother:\n  dry-run: true\n"), YES),
        ("mocha", &yaml("ui: bdd\ndry-run: yes\n"), YES),
        // Robot Framework: any case, dashes, and the start of the name.
        ("robot --DryRun tests", &[], NO),
        ("robot --dry-run tests", &[], NO),
        ("robot --dryr tests", &[], NO),
        ("ROBOT_OPTIONS=--dryrun robot tests", &[], NO),
        (
            "robot -A args.txt tests",
            &args("--name a b\r\n--dryrun\r\n"),
            NO,
        ),
        ("robot --dryrun --nodryrun tests", &[], YES),
        (
            "robot -A args.txt tests",
            &args("# --dryrun\n--name x\n"),
            YES,
        ),
        ("ginkgo --dry-run ./...", &[], NO),
        ("ginkgo ./...", &[], YES),
        ("go test ./... -ginkgo.dry-run=true", &[], NO),
        ("go test ./... -ginkgo.dry-run=false", &[], YES),
        // A file that cannot be read and holds the word; and one of which
        // nothing can be said, so that no other speaks for it.
        ("mocha", &json("{\"dry-run\": true,}"), NO),
        ("mocha", &json("{\"ui\": \"bdd\",}"), YES),
        ("mocha", &yaml("ui: \"a #b\"\ndry-run: &a true\t# c\n"), NO),
        ("mocha", &yaml("{ui: bdd, dry-run: true}\n"), NO),
        ("mocha", &yaml("dry-run: &a false\n"), YES),
        (
            "mocha",
            &[
                (".mocharc.js", "module.exports = {};\n"),
                ("package.json", "{\"mocha\": {\"dry-run\": true}}"),
            ],
            YES,
        ),
        // What an option takes is none.
        ("mocha --fgrep \"--dry-run\"", &[], YES),
        ("robot --test \"--dryrun\" tests", &[], YES),
        // pytest takes no short forms.
        (
            "pytest",
            &[("pytest.ini", "[pytest]\r\naddopts = --setup-only\r\n")],
            NO,
        ),
        (
            "pytest",
            &[("pytest.ini", "[pytest]\r\naddopts = -q\r\n")],
            YES,
        ),
    ];
    check_plans(cases);
}

// A command that only prepares the run hid that nothing ran: `bundle install`
// before RSpec with `--dry-run` in `.rspec` gave `tested`.
// @req(CP-81)
#[test]
fn what_prepares_a_run_does_not_hide_that_it_only_plans() {
    let dry: &[(&str, &str)] = &[(".rspec", "--dry-run\n")];
    let mut cases: Vec<Case<'_>> = Vec::new();
    for command in [
        "bundle install && bundle exec rspec",
        "if [ -f pay.py ]; then rspec; fi",
        "if test -f pay.py; then bundle install; rspec; else false; fi",
        "mkdir -p a && cp pay.py a && export A=1 && rspec",
        "mvn -q -pl test compile && rspec",
        "go mod download; rspec",
        // Behind a setting it was not known.
        "RAILS_ENV=test bundle install && bundle exec rspec",
        "bundle _2.5_ install; rspec",
    ] {
        cases.push((command, dry, NO));
        cases.push((command, &[], YES));
    }
    // Of a program that is not known the output decides, and what it wrote.
    cases.push(("sh bin/bundle && rspec", dry, YES));
    check_plans(&cases);
}

// A test that writes a results file of its own and ends the process with 0 leaves
// no sum. Beside a command that only sets up, the file was believed all the same.
// @req(CP-81)
#[test]
fn what_prepares_a_run_does_not_hide_that_it_never_ended() {
    let report = |command: &str, out: &str| {
        let config = format!(
            "[project]\nname = \"x\"\ntest_command = '''PATH=\"$PWD/bin:$PATH\"; {command}'''\nresults = [\"junit.xml\"]\n{MAPPED}"
        );
        let d = Dir::new(&[
            ("codeproof.toml", &config),
            ("pay.py", PAY_PY),
            ("tests/test_pay.py", TEST_PY),
            ("bin/pytest", RUNS),
            ("bin/pytest.xml", &pytest_xml(COUNTS_1, CASE)),
            ("bin/pytest.out", out),
        ]);
        for bin in [
            "uv", "poetry", "bundle", "corepack", "dotnet", "ginkgo", "rspec", "gradle",
        ] {
            d.write(&format!("bin/{bin}"), "#!/bin/sh\nexit 0\n");
        }
        d.report()
    };
    let ran = ".                                                                        [100%]\n1 passed in 0.02s\n";
    for before in [
        "uv sync &&",
        "poetry install &&",
        "bundle install;",
        "corepack enable;",
        "A=1 dotnet restore &&",
        // Nor does one that is known to only build or plan since then.
        "ginkgo build ./...;",
        "rspec --dry &&",
        "gradle -x test compileJava &&",
        "pytest --setuponly >/dev/null;",
    ] {
        let command = format!("{before} pytest -q --junitxml=junit.xml");
        // Two runs of one runner of which one says nothing are not told apart.
        if !before.contains("--setuponly") {
            let healthy = report(&command, ran);
            assert_eq!(said(&healthy), YES, "{command}: {}", why(&healthy));
        }
        let ended = said(&report(&command, ""));
        assert!(ended.starts_with("inconclusive"), "{command}: {ended}");
    }
}

// Where the option stands in a file that is not read (a shell script, a
// Makefile, `conftest.py`), the report of pytest says itself that it called
// less than it lists. Surefire miscounts healthy runs in that way.
// @req(CP-81)
#[test]
fn a_report_of_pytest_that_lists_more_than_it_counts_shows_no_pass() {
    let fail = "<testcase classname=\"tests.test_pay\" name=\"test_bad\" time=\"0.0\"><failure message=\"x\">x</failure></testcase><testcase classname=\"tests.test_pay\" name=\"test_bad\" time=\"0.0\"><error message=\"x\">x</error></testcase>";
    let counts = |failed: u32, skipped: u32, tests: u32| {
        format!("errors=\"{failed}\" failures=\"{failed}\" skipped=\"{skipped}\" tests=\"{tests}\"")
    };
    let surefire = |counts: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"https://maven.apache.org/surefire/maven-surefire-plugin/xsd/surefire-test-report.xsd\" version=\"3.0.2\" name=\"PayTest\" time=\"0.069\" {counts}>\n{CASE}\n</testsuite>\n"
        )
    };
    let nested = format!(
        "<testsuites><testsuite name=\"all\" tests=\"1\"><testsuite name=\"a\" tests=\"1\">{CASE}</testsuite><testsuite name=\"b\" tests=\"1\">{SKIP}</testsuite></testsuite></testsuites>"
    );
    // (case, console, report, wanted)
    let cases = [
        ("set up only", NONE_RAN, pytest_xml(COUNTS_0, CASE), NO),
        // The skip is counted, and hides that the other was not called.
        (
            "beside a skip",
            "",
            pytest_xml(&counts(0, 1, 1), &format!("{CASE}{SKIP}")),
            NO,
        ),
        ("a run", ONE_RAN, pytest_xml(COUNTS_1, CASE), YES),
        (
            "a run that says nothing",
            "",
            pytest_xml(COUNTS_1, CASE),
            YES,
        ),
        (
            "with a skip",
            "",
            pytest_xml(&counts(0, 1, 2), &format!("{CASE}{SKIP}")),
            YES,
        ),
        // Subtests are counted, and not listed.
        ("subtests", "", pytest_xml(&counts(0, 0, 4), CASE), YES),
        (
            "no count",
            "",
            format!("<testsuite name=\"x\">{CASE}</testsuite>"),
            YES,
        ),
        ("nested suites", "", nested, YES),
        (
            "Surefire 3.5.4, a class with nested ones",
            "",
            surefire("tests=\"0\" errors=\"0\" skipped=\"0\" failures=\"0\""),
            YES,
        ),
    ];
    let config = format!(
        "[project]\nname = \"x\"\ntest_command = \"sh ci.sh\"\nresults = [\"junit.xml\"]\n{MAPPED}"
    );
    let d = Dir::new(&[
        ("codeproof.toml", &config),
        ("pay.py", PAY_PY),
        ("tests/test_pay.py", TEST_PY),
        ("ci.sh", "bin/run\n"),
        ("bin/run", RUNS),
    ]);
    for (case, out, xml, wanted) in &cases {
        d.write("bin/run.out", out);
        d.write("bin/run.xml", xml);
        let _ = std::fs::remove_file(d.path("junit.xml"));
        let report = d.report();
        assert_eq!(said(&report), *wanted, "{case}: {}", why(&report));
        if *wanted == NO {
            assert!(
                why(&report).contains("did not call them"),
                "{case}: {}",
                why(&report)
            );
        }
    }
    // A failure and an error of its teardown are two cases and one test: the
    // report agrees with itself, so what is told is the failure.
    let both = pytest_xml(&counts(1, 0, 2), &format!("{CASE}{fail}"));
    d.write("bin/run.xml", &both);
    let _ = std::fs::remove_file(d.path("junit.xml"));
    let report = d.report();
    assert!(
        !why(&report).contains("did not call them"),
        "{}",
        why(&report)
    );
}

// --- E1: a report in which no test ran -----------------------------------

const BROKEN: &str = "def refund(t, p):\n    return t + p\n";

// Without requirements nothing asked for a run: a project without a
// configuration, or with a command that runs nothing, passed.
// @req(CP-81)
#[test]
fn a_project_in_which_nothing_ran_does_not_pass() {
    // (case, `codeproof.toml`, what `bin/run` prints, verdict, reason)
    let runs = |command: &str, more: &str| {
        Some(format!(
            "[project]\nname = \"x\"\ntest_command = '''{command}'''\n{more}"
        ))
    };
    let xml = "results = [\"junit.xml\"]\n";
    let no_command = Some("[project]\nname = \"x\"\n".to_string());
    let cases = [
        (
            "no configuration",
            None,
            "",
            "inconclusive",
            "there is no `codeproof.toml` here",
        ),
        (
            "only a name",
            no_command.clone(),
            "",
            "inconclusive",
            "sets no `test_command`",
        ),
        (
            "true",
            runs("true", ""),
            "",
            "inconclusive",
            "shows a test that ran",
        ),
        (
            "echo",
            runs("echo ok", ""),
            "",
            "inconclusive",
            "shows a test that ran",
        ),
        (
            "a script",
            runs("sh -c 'exit 0'", ""),
            "",
            "inconclusive",
            "shows a test that ran",
        ),
        (
            "a program that is not known",
            runs("bin/run", ""),
            "done\n",
            "inconclusive",
            "shows a test that ran",
        ),
        (
            "a build",
            runs("PATH=\"bin:$PATH\" mvn -q -f tests compile", ""),
            "",
            "inconclusive",
            "for example `3 passed`",
        ),
        // They ran, or a runner that is known to be silent was asked to.
        ("a sum", runs("bin/run", ""), ONE_RAN, "pass", ""),
        ("results", runs("bin/run", xml), "", "pass", ""),
        (
            "Maven, quiet",
            runs("PATH=\"bin:$PATH\" mvn -q test", ""),
            "",
            "pass",
            "",
        ),
        (
            "pytest, silent",
            runs("PATH=\"bin:$PATH\" pytest -qq >/dev/null", ""),
            "",
            "pass",
            "",
        ),
    ];
    for (case, config, out, verdict, reason) in &cases {
        let d = Dir::new(&[("pay.py", BROKEN), ("tests/test_pay.py", TEST_PY)]);
        if let Some(config) = config {
            d.write("codeproof.toml", config);
        }
        for bin in ["run", "mvn", "pytest"] {
            d.write(&format!("bin/{bin}"), RUNS);
            d.write(&format!("bin/{bin}.out"), out);
        }
        d.write("bin/run.xml", &pytest_xml(COUNTS_1, CASE));
        let report = d.report();
        assert_eq!(said(&report), *verdict, "{case}: {}", why(&report));
        assert!(why(&report).contains(reason), "{case}: {}", why(&report));
        // Whoever asks for the source alone gets that, as before.
        if *case == "only a name" || *case == "no configuration" {
            let mut opts = d.options();
            opts.run_tests = false;
            assert_eq!(said(&verify_project(&opts).unwrap()), "pass", "{case}");
        }
    }

    // Sums that were not read before: they show that a test ran.
    let d = Dir::new(&[
        ("pay.py", PAY_PY),
        ("tests/test_pay.py", TEST_PY),
        (
            "codeproof.toml",
            "[project]\nname = \"x\"\ntest_command = \"bin/run\"\n",
        ),
        ("bin/run", RUNS),
    ]);
    for (out, verdict) in [
        ("Executed 0 out of 1 test: 1 test passes.\n", "pass"),
        ("3 specs, 0 failures\n", "pass"),
        (
            "Spec Files:\t 1 passed, 1 total (100% completed) in 00:00:02\n",
            "pass",
        ),
        (
            "Total tests run: 3, Passes: 3, Failures: 0, Skips: 0\n",
            "pass",
        ),
        ("[         3 tests successful      ]\n", "pass"),
        ("OK (3 tests)\n", "pass"),
        (
            "   a  Total: 3, Errors: 0, Failed: 0, Skipped: 0, Time: 0.1s\n",
            "pass",
        ),
        ("  total: 3\n  succeeded: 3\n", "pass"),
        ("DONE 3 tests in 0.1s\n", "pass"),
        (
            "SUCCESS! -- 3 Passed | 0 Failed | 0 Pending | 0 Skipped\n",
            "pass",
        ),
        (
            " NX   Successfully ran target test for 3 projects\n",
            "pass",
        ),
        (
            "    ✔  All specs passed!    00:01        3        3        -        -        -\n",
            "pass",
        ),
        ("3 tests, 2 passed, 0 failed, 1 skipped\n", "pass"),
        // Karma, with the browser before it, and its last line.
        (
            "Chrome Headless 120.0.0.0 (Linux 0.0.0): Executed 3 of 3 SUCCESS (0.01 secs / 0.002 secs)\n",
            "pass",
        ),
        ("TOTAL: 3 SUCCESS\n", "pass"),
        (
            "Chrome Headless 120.0.0.0 (Linux 0.0.0): Executed 0 of 3 (skipped 3) SUCCESS (0.01 secs / 0 secs)\n",
            "inconclusive",
        ),
        // One of three ran, or none.
        ("3 specs, 0 failures, 2 pending specs\n", "pass"),
        ("3 specs, 0 failures, 3 pending specs\n", "inconclusive"),
        ("DONE 3 tests, 2 skipped in 0.1s\n", "pass"),
        ("DONE 3 tests, 3 skipped in 0.1s\n", "inconclusive"),
        (
            "   a  Total: 3, Errors: 0, Failed: 0, Skipped: 3, Time: 0.1s\n",
            "inconclusive",
        ),
        // Of MSBuild and of a linter.
        (
            "Build: 3 succeeded, 0 failed, 0 up-to-date, 0 skipped\n",
            "inconclusive",
        ),
        ("Checks: 5 passed\n", "inconclusive"),
        ("Linted 4 files. 4 passed, 0 warnings\n", "inconclusive"),
        ("4 files, 4 passed\n", "inconclusive"),
        // `spec` and `test` stand in these words, which are no such.
        ("Inspected 4 files, 4 passed\n", "inconclusive"),
        ("latest: 3 succeeded\n", "inconclusive"),
        ("Specs in 4 files, 4 passed\n", "pass"),
        ("✔ 5 passed\n", "pass"),
        // A script of the project's own.
        ("5 passed\n", "pass"),
        ("3 passed, 0 failed\n", "pass"),
        ("Results: 3 passed, 0 failed\n", "pass"),
        ("Tests passed: 3\n", "pass"),
        ("3/3 tests passed\n", "pass"),
        ("All tests passed!\n", "pass"),
        ("# PASS:  3\n", "pass"),
        ("Ok:                 3   \n", "pass"),
        (
            "[info] Passed: Total 3, Failed 0, Errors 0, Passed 3\n",
            "pass",
        ),
        ("py311: OK (1.20 seconds)\n", "pass"),
        ("nox > Session tests was successful.\n", "pass"),
        ("0 passed\n", "inconclusive"),
        ("0 passed, 3 failed\n", "inconclusive"),
        ("Tests passed: 0\n", "inconclusive"),
        ("0/3 tests passed\n", "inconclusive"),
        ("No tests passed\n", "inconclusive"),
        ("GET /pay 200 ok (12ms)\n", "inconclusive"),
        (
            " NX   Successfully ran target test-types for 3 projects\n",
            "inconclusive",
        ),
        ("3 tests, 0 failures\n", "pass"),
        ("3 tests, 0 failures, 3 excluded\n", "inconclusive"),
        // The sum of both does not fit into a number.
        (
            "3 tests, 0 failures, 18446744073709551615 skipped, 1 skipped\n",
            "inconclusive",
        ),
        ("[  PASSED  ] 3 tests.\n", "pass"),
        ("[  PASSED  ] 0 tests.\n", "inconclusive"),
        ("All 3 tests passed (0.00s)\n", "pass"),
        (
            "0 tests passed, 3 tests skipped, 0 failed\n",
            "inconclusive",
        ),
        ("Checked 12 files, 0 failures\n", "inconclusive"),
        (
            " NX   Successfully ran target build for 3 projects\n",
            "inconclusive",
        ),
        ("Found 3 tests\n", "inconclusive"),
    ] {
        d.write("bin/run.out", out);
        let report = d.report();
        assert_eq!(said(&report), verdict, "{out}: {}", why(&report));
    }

    // A member of a workspace, too, and it is told that its file is missing.
    let good = "[project]\nname = \"a\"\ntest_command = \"bin/run\"\n";
    let d = Dir::new(&[
        ("codeproof.toml", "[workspace]\nmembers = [\"a\", \"b\"]\n"),
        ("a/codeproof.toml", good),
        ("b/codeproof.toml", good),
    ]);
    for member in ["a", "b"] {
        d.write(&format!("{member}/pay.py"), PAY_PY);
        d.write(&format!("{member}/tests/test_pay.py"), TEST_PY);
        d.write(&format!("{member}/bin/run"), RUNS);
        d.write(&format!("{member}/bin/run.out"), ONE_RAN);
    }
    let members = WorkspaceConfig {
        members: vec!["a".into(), "b".into()],
        ..Default::default()
    };
    let verify = || {
        let made = verify_workspace(&d.path(""), &members, &d.options(), None);
        render_workspace(&made.unwrap())
    };
    let all = verify();
    assert!(all.starts_with("Workspace verdict: PASS"), "{all}");
    std::fs::remove_file(d.path("b/codeproof.toml")).unwrap();
    let one = verify();
    assert!(one.starts_with("Workspace verdict: INCONCLUSIVE"), "{one}");
    assert!(one.contains("No test was run"), "{one}");
    assert!(one.contains("It has no"), "{one}");
}

// A runner that was asked for tests and prints none of them, or not here, was
// taken for a program that is not known: healthy projects did not pass. What
// is asked for something else still does not, and since a second look neither
// does one that says itself that it ran none.
// @req(CP-81)
#[test]
fn a_quiet_runner_that_is_asked_for_tests_is_believed() {
    let pom = |goal: &str| {
        let text = format!("<project><build><defaultGoal>{goal}</defaultGoal></build></project>");
        [("pom.xml", text)]
    };
    let script = |s: &str| {
        let text = format!("{{\"scripts\": {{\"test\": \"{s}\"}}}}");
        [("package.json", text)]
    };
    let cases = [
        (
            "node --test --test-reporter=dot",
            [("x", String::new())],
            "pass",
        ),
        ("node --test > test.log", [("x", String::new())], "pass"),
        (
            "npm test",
            script("node --test --test-reporter=dot"),
            "pass",
        ),
        ("npm test > test.log", script("node --test"), "pass"),
        ("mvnd -q test", [("x", String::new())], "pass"),
        ("mvn -q", pom("verify"), "pass"),
        ("gradlew -q allTests", [("x", String::new())], "pass"),
        ("python -m doctest pay.py", [("x", String::new())], "pass"),
        ("node --run test > a.log", script("node --test"), "pass"),
        ("npx tsx --test", [("x", String::new())], "pass"),
        ("rails test", [("x", String::new())], "pass"),
        ("hatch test", [("x", String::new())], "pass"),
        ("cross test", [("x", String::new())], "pass"),
        ("gotestsum ./...", [("x", String::new())], "pass"),
        ("mvn -q -pl my-tests test", [("x", String::new())], "pass"),
        (
            "gradlew -q connectedAndroidTest",
            [("x", String::new())],
            "pass",
        ),
        // What the tests log is no sum of them.
        (
            "mvnd -q test",
            [(
                "x",
                "cache: 0 passed through\nMigration: 0 succeeded\n".to_string(),
            )],
            "pass",
        ),
        // It says that there was none.
        (
            "mvnd -q test",
            [("x", "0 passed, 0 failed\n".to_string())],
            "inconclusive",
        ),
        (
            "gotestsum ./...",
            [("x", "DONE 0 tests in 0.2s\n".to_string())],
            "inconclusive",
        ),
        (
            "jasmine",
            [("x", "3 specs, 0 failures, 3 pending specs\n".to_string())],
            "inconclusive",
        ),
        (
            "jasmine",
            [("x", "No specs found\n".to_string())],
            "inconclusive",
        ),
        // Another thing is asked of it.
        ("jasmine init", [("x", String::new())], "inconclusive"),
        ("make test", [("x", String::new())], "inconclusive"),
        ("rails version", [("x", String::new())], "inconclusive"),
        ("node --test -h", [("x", String::new())], "inconclusive"),
        ("hatch run test", [("x", String::new())], "inconclusive"),
        (
            "mvn -q -pl my-tests compile",
            [("x", String::new())],
            "inconclusive",
        ),
        (
            "mvn -q -f tests compile",
            [("x", String::new())],
            "inconclusive",
        ),
        (
            "gradlew -q assembleAndroidTest",
            [("x", String::new())],
            "inconclusive",
        ),
        ("node build.js", [("x", String::new())], "inconclusive"),
        (
            "node --test --help > a.log",
            [("x", String::new())],
            "inconclusive",
        ),
        ("npm test", script("node build.js"), "inconclusive"),
        ("mvn -q", pom("compile"), "inconclusive"),
        ("mvn -q", [("x", String::new())], "inconclusive"),
        (
            "gradlew -q assemble",
            [("x", String::new())],
            "inconclusive",
        ),
        (
            "python -m compileall pay.py",
            [("x", String::new())],
            "inconclusive",
        ),
    ];
    for (command, files, wanted) in &cases {
        let config = format!(
            "[project]\nname = \"x\"\ntest_command = '''PATH=\"$PWD/bin:$PATH\"; {command}'''\n"
        );
        let d = Dir::new(&[
            ("codeproof.toml", &config),
            ("pay.py", PAY_PY),
            ("tests/test_pay.py", TEST_PY),
        ]);
        for bin in [
            "node",
            "make",
            "mvn",
            "mvnd",
            "gradlew",
            "python",
            "npx",
            "rails",
            "hatch",
            "cross",
            "gotestsum",
            "jasmine",
        ] {
            d.write(
                &format!("bin/{bin}"),
                "#!/bin/sh\nif [ -f x ]; then cat x; fi\n",
            );
        }
        d.write(
            "bin/npm",
            "#!/bin/sh\nprintf '\\n> x@1.0.0 test\\n> a script\\n\\n'\n",
        );
        for (rel, text) in files {
            d.write(rel, text);
        }
        let report = d.report();
        assert_eq!(
            said(&report),
            *wanted,
            "{command} {files:?}: {}",
            why(&report)
        );
    }
}

// The line on the test suite said `PASS` above the reason that no test was
// seen to run.
// @req(CP-81)
#[test]
fn a_report_does_not_call_a_run_without_tests_a_pass() {
    for (out, says, not) in [
        ("done\n", "EXIT 0, NO TEST SEEN", "PASS ("),
        (ONE_RAN, "PASS", "NO TEST SEEN"),
    ] {
        let d = Dir::new(&[
            (
                "codeproof.toml",
                "[project]\nname = \"x\"\ntest_command = \"bin/run\"\n",
            ),
            ("pay.py", PAY_PY),
            ("tests/test_pay.py", TEST_PY),
            ("bin/run", RUNS),
            ("bin/run.out", out),
        ]);
        let report = d.report();
        for shown in [
            codeproof::report::render_terminal(&report),
            codeproof::report::render_markdown(&report),
            codeproof::html::render_html(&report),
        ] {
            let line = shown.lines().find(|l| {
                l.contains("Test Suite") || l.contains("Baseline Tests") || l.contains("EXIT 0")
            });
            let line = line.unwrap_or(&shown);
            assert!(line.contains(says) && !line.contains(not), "{out}: {line}");
        }
    }
}

// That nobody saw a test hid that the command failed: a gate said that the check
// is inconclusive, and no more that it failed.
// @req(CP-81)
#[test]
fn a_command_that_fails_and_starts_no_test_still_blocks() {
    let rules = "[[rules]]\nid = \"s\"\nchecks = \"tests.suite\"\n";
    for (command, outcome) in [
        ("false", Outcome::Block),
        ("true; exit 1", Outcome::Block),
        ("true", Outcome::Escalate),
    ] {
        let config = format!("[project]\nname = \"x\"\ntest_command = \"{command}\"\n");
        let d = Dir::new(&[
            ("codeproof.toml", config.as_str()),
            ("pay.py", PAY_PY),
            ("tests/test_pay.py", TEST_PY),
        ]);
        let made = from_verification_report(&d.report());
        let made = gate(&made, rules, false, "pay.py");
        assert_eq!(made.outcome, outcome, "{command}: {:?}", made.reasons);
    }
}

// The policies that the documentation prints protected `conftest.py` at the
// top only: `tests/conftest.py` can have no test called, and was accepted. So
// was a new `tox.ini` that loads a plugin which does the same.
// @req(CP-81)
#[test]
fn the_printed_policies_protect_nested_files_too() {
    let page = include_str!("../docs/EVIDENCE_INTEGRITY.md");
    let printed: Vec<&str> = page
        .lines()
        .filter(|l| l.starts_with("paths = ["))
        .collect();
    assert_eq!(printed.len(), 3, "{printed:?}");
    let all = printed.iter().all(|l| l.contains("\"**/codeproof.toml\""));
    assert!(all, "{printed:?}");
    let printed: Vec<_> = printed.into_iter().filter(|l| l.contains(',')).collect();
    assert_eq!(printed.len(), 2, "{printed:?}");
    let config = "[project]\nname = \"x\"\ntest_command = \"bin/run\"\n";
    let ran = from_verification_report(
        &Dir::new(&[
            ("codeproof.toml", config),
            ("pay.py", PAY_PY),
            ("tests/test_pay.py", TEST_PY),
            ("bin/run", RUNS),
            ("bin/run.out", ONE_RAN),
        ])
        .report(),
    );
    for paths in printed {
        let rules = format!(
            "[[rules]]\nid = \"v\"\nchecks = \"software.verification\"\n[protect]\n{paths}\n"
        );
        for name in [
            "codeproof.toml",
            "conftest.py",
            "pytest.ini",
            ".pytest.ini",
            "pytest.toml",
            ".pytest.toml",
            "tox.ini",
            "setup.cfg",
            "package.json",
            ".mocharc.json",
            ".mocharc.js",
            "pytest.py",
            "unittest.py",
            "x.egg-info/entry_points.txt",
            "tests/__init__.py",
            "jest.config.js",
            "vitest.config.ts",
            "vite.config.js",
            "babel.config.js",
            ".babelrc",
            ".babelrc.json",
            "postcss.config.js",
        ] {
            for changed in [name.to_string(), format!("a/b/{name}")] {
                let made = gate(&ran, &rules, true, &changed);
                assert_eq!(
                    made.outcome,
                    Outcome::Block,
                    "{changed}: {:?}",
                    made.reasons
                );
            }
        }
        let made = gate(&ran, &rules, true, "tests/test_pay.py");
        assert_eq!(made.outcome, Outcome::Accept, "{:?}", made.reasons);
    }
}

/// Judges `report` by these rules, with nothing missing that strict acceptance
/// asks for.
fn gate(report: &AcceptanceReport, rules: &str, strict: bool, changed: &str) -> Decision {
    let d = Dir::new(&[("p.toml", &format!("[policy]\nname = \"p\"\n{rules}"))]);
    let policy = Policy::load(&d.path("p.toml")).unwrap();
    let evidence = EvidenceIntegrity {
        path: "r.json".into(),
        digest: "x".into(),
        integrity: Integrity::Signed,
        key_id: Some("k".into()),
        key_verified: Some(true),
        uncommitted: false,
        note: None,
    };
    let options = GateOptions {
        expected_policy_digest: Some(policy.digest.clone()),
        changed_paths: Some(vec![changed.into()]),
        changed_paths_from: Some("diff:main".into()),
        unbound: vec![None],
        evidence: vec![evidence],
        strict,
        ..Default::default()
    };
    decide(&policy, std::slice::from_ref(report), &options).unwrap()
}

// A gate took such a report for observed evidence, and said nothing. Reports
// of earlier releases are still about, raw and converted.
// @req(CP-81)
#[test]
fn a_gate_tells_a_verdict_without_a_run() {
    let config = "[project]\nname = \"x\"\ntest_command = \"bin/run\"\n";
    let d = Dir::new(&[
        ("codeproof.toml", config),
        ("pay.py", PAY_PY),
        ("tests/test_pay.py", TEST_PY),
        ("bin/run", RUNS),
        ("bin/run.out", ONE_RAN),
    ]);
    let ran = d.report();
    // As `--skip-tests` leaves it, and 1.0.0-rc.13 without a command.
    let mut opts = d.options();
    opts.run_tests = false;
    let source = verify_project(&opts).unwrap();
    // As 1.0.0-rc.13 has it with `test_command = "true"`.
    let mut nothing = ran.clone();
    let run = nothing.test_run.as_mut().unwrap();
    (run.command, run.stdout_tail) = ("true".to_string(), String::new());
    // As 1.0.0-rc.13 converted it.
    let mut converted = from_verification_report(&source);
    converted.checks[0].kind = EvidenceKind::Observed;
    let [ran, source, nothing] = [&ran, &source, &nothing].map(from_verification_report);
    assert_eq!(ran.checks[0].kind, EvidenceKind::Observed);
    assert_eq!(source.checks[0].kind, EvidenceKind::Static);
    let suite = nothing
        .checks
        .iter()
        .find(|c| c.id == "tests.suite")
        .unwrap();
    assert_eq!(suite.verdict, CheckVerdict::Inconclusive);

    let whole = "[[rules]]\nid = \"v\"\nchecks = \"software.verification\"\n";
    let of_source = format!("{whole}kinds = [\"static\"]\n");
    let findings =
        "[[rules]]\nid = \"f\"\nchecks = \"static.findings\"\nmetric = \"total\"\nmax = 0\n";
    let every = "require_all_checks_pass = true\n[[rules]]\nid = \"f\"\nchecks = \"static.findings\"\nmetric = \"total\"\nmax = 0\n";
    use Outcome::{Accept, Escalate};
    // (case, report, rules, strict outcome, the default one, whether it is said)
    let cases = [
        ("a run", &ran, whole, Accept, Accept, false),
        ("no run", &source, whole, Escalate, Accept, true),
        (
            "no run, by all checks",
            &source,
            every,
            Escalate,
            Accept,
            true,
        ),
        ("`true`", &nothing, whole, Escalate, Accept, true),
        (
            "converted before",
            &converted,
            whole,
            Escalate,
            Accept,
            true,
        ),
        // The policy says that the source is enough, or asks for no more.
        (
            "no run, and none asked for",
            &source,
            &of_source,
            Accept,
            Accept,
            false,
        ),
        (
            "the findings alone",
            &source,
            findings,
            Accept,
            Accept,
            true,
        ),
    ];
    for (case, report, rules, strict, default, is_said) in &cases {
        for (is_strict, wanted) in [(true, strict), (false, default)] {
            let made = gate(report, rules, is_strict, "pay.py");
            let text = format!("{:?} {:?}", made.reasons, made.warnings);
            assert_eq!(made.outcome, *wanted, "{case}, strict {is_strict}: {text}");
            assert_eq!(
                text.contains("no test was seen to run"),
                *is_said,
                "{case}: {text}"
            );
        }
    }

    // The file that says what is run is named where nothing protects it.
    let protects = |path: &str| format!("{whole}[protect]\npaths = [\"{path}\"]\n");
    for (case, rules, changed, is_said) in [
        (
            "nothing protected",
            whole.to_string(),
            "codeproof.toml",
            true,
        ),
        (
            "a member's",
            protects("golden/**"),
            "b/codeproof.toml",
            true,
        ),
        (
            "another file",
            whole.to_string(),
            "docs/codeproof.toml.md",
            false,
        ),
        (
            "protected",
            protects("codeproof.toml"),
            "codeproof.toml",
            false,
        ),
    ] {
        let made = gate(&ran, &rules, true, changed);
        let said = made
            .warnings
            .iter()
            .any(|w| w.contains("no path of `[protect]`"));
        assert_eq!(said, is_said, "{case}: {:?}", made.warnings);
        let blocks = case == "protected";
        assert_eq!(
            made.outcome == Outcome::Block,
            blocks,
            "{case}: {:?}",
            made.reasons
        );
    }
}
