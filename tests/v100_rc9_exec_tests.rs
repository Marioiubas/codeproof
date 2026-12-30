//! 1.0.0-rc.9: when no test ran, by what a command reads as well as by what
//! it is, tests that are expected to fail, and what a command, a repository
//! or a contract may do to a run (CP-76, the execution part of the
//! 1.0.0-rc.8 audit). Every refusal is checked beside a control. What runners
//! print was recorded, so that no runner is needed here.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use codeproof::git::resolve_commit;
use codeproof::runner::no_test_ran_in;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Dir {
    dir: tempfile::TempDir,
}

impl Dir {
    fn new(files: &[(&str, &str)]) -> Self {
        let d = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(d.path("")).unwrap();
        for (rel, text) in files {
            d.write(rel, text);
        }
        d
    }

    /// `rel` in the project, which is not the temporary directory itself.
    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join("repo").join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        #[cfg(unix)]
        if text.starts_with("#!") {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn git(&self, args: &[&str]) -> String {
        git_in(&self.path(""), args)
    }

    fn commit(&self) -> String {
        self.git(&["add", "-A", "-f"]);
        self.git(&["commit", "-qm", "c", "--allow-empty"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(["--color", "never"])
            .args(args)
            .current_dir(self.path(""));
        c
    }

    /// The report of `verify`.
    fn verify(&self, more: &[&str]) -> Value {
        let mut args = vec!["verify", ".", "--format", "json", "--no-cache"];
        args.extend(more);
        let o = self.command(&args).output().unwrap();
        serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"))
    }

    /// The status of the one requirement, and what is said of it.
    fn requirement(&self) -> (String, String) {
        let r = &self.verify(&[])["requirements"][0];
        (
            r["status"].as_str().unwrap().to_string(),
            format!("{} {}", r["reasons"], r["limitations"]),
        )
    }
}

fn git_in(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(["-c", "tag.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {o:?}");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// The files of a project, a command, what it prints, and whether no test ran.
type Case<'a> = (&'a [(&'a str, &'a str)], &'a str, &'a str, bool);

fn check(cases: &[Case<'_>]) {
    let mut wrong = Vec::new();
    for (files, command, output, none) in cases {
        let d = Dir::new(files);
        // Whichever of the two it is printed to.
        for (out, err) in [(*output, ""), ("", *output)] {
            if no_test_ran_in(&d.path(""), command, out, err) != *none {
                wrong.push(format!("{command} in {files:?}: not {none}\n{output}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n---\n"));
}

const COUNTED: &str = "test_a.py: 2\n\n";
const POINTS: &str =
    "..                                                                       [100%]\n";
const TEST_PY: (&str, &str) = ("test_a.py", "def test_a():\n    assert 1\n");

// E1: the options that make pytest list tests, or print something else, were
// only seen in the command. In `addopts` and `PYTEST_ADDOPTS` they are the
// same options, and with `-q` in both places the output was not known either.
// @req(CP-76)
#[test]
fn pytest_that_only_lists_by_its_configuration_ran_no_test() {
    let ini = |options: &str| format!("[pytest]\naddopts = {options}\n");
    let toml = |options: &str| format!("[tool.pytest.ini_options]\naddopts = \"{options}\"\n");
    type Files = Vec<(String, String)>;
    let mut cases: Vec<(Files, &str, &str, bool)> = Vec::new();
    // Every file that pytest reads, each with a control.
    for (list, none) in [("--co -q", true), ("-q", false)] {
        for (name, text) in [
            ("pytest.ini", ini(list)),
            (".pytest.ini", ini(list)),
            ("tox.ini", format!("[tox]\nenvlist = a\n\n{}", ini(list))),
            ("setup.cfg", format!("[tool:pytest]\naddopts = {list}\n")),
            ("pyproject.toml", toml(list)),
            (
                "pyproject.toml",
                format!(
                    "[tool.pytest]\naddopts = [\"{}\"]\n",
                    list.replace(' ', "\", \"")
                ),
            ),
            ("pytest.toml", format!("[pytest]\naddopts = \"{list}\"\n")),
            // Over several lines, with a comment between.
            (
                "pytest.ini",
                format!("[pytest]\n# x\naddopts =\n    -ra\n  # --co\n    {list}\ntestpaths = .\n"),
            ),
        ] {
            cases.push((vec![(name.into(), text)], "pytest", "", none));
        }
    }
    let one = |name: &str, text: String| vec![(name.to_string(), text)];
    for option in [
        "--markers",
        "--help",
        "-h",
        "--fixtures -qq",
        "--setup-plan -qq",
        "-p no:terminal --co",
        "--collect-only",
        "'--co'",
    ] {
        cases.push((
            one("pytest.ini", ini(option)),
            "python3 -m pytest",
            "",
            true,
        ));
    }
    for (command, none) in [
        ("pytest -q", true),
        ("cd . && poetry run pytest -q test_a.py", true),
        ("pytest -q || true", true),
        // An option with its value in the same word, and files of a directory.
        ("pytest -Werror", true),
        ("pytest -pno:cacheprovider -nauto", true),
        ("pytest test_*.py", true),
        ("pytest ./test_*.py", true),
        ("pytest -qcother.ini", false),
        ("pytest -qoaddopts=", false),
        ("pytest */test_*.py", false),
        ("pytest *", false),
        // What stands in the command is asked first.
        ("pytest -o addopts=", false),
        ("pytest --override-ini addopts=-q", false),
        ("pytest -c other.ini", false),
        ("pytest --rootdir=/x", false),
        ("pytest $ARGS", false),
        // The script may give it an option.
        ("sh ci.sh", false),
        ("pytest -q && ./more.sh", false),
        ("pytest -q && echo ok", true),
        ("bash -euo pipefail -c 'pytest -q'", true),
        ("jest", false),
    ] {
        let mut files = one("pytest.ini", ini("--co"));
        files.push(("other.ini".into(), ini("-q")));
        cases.push((files, command, "", none));
    }
    // Which of several configures it is not asked: they have to agree.
    let both = |inner: &str, outer: &str| {
        vec![
            ("sub/pytest.ini".to_string(), ini(inner)),
            ("sub/test_a.py".to_string(), String::new()),
            ("tox.ini".to_string(), ini(outer)),
            ("pyproject.toml".to_string(), "[tool.x]\n".to_string()),
        ]
    };
    cases.extend([
        (both("--co", "--co -q"), "pytest sub", "", true),
        (
            both("--co", "--co"),
            "pytest sub/test_a.py::test_a",
            "",
            true,
        ),
        (both("--co", "--co"), "cd sub && pytest", "", true),
        (both("--co", "--co"), "cd $DIR && pytest", "", false),
        (both("--co", "-q"), "pytest sub", "", false),
        (both("--co", "-q"), "(cd sub); pytest", "", false),
        (both("-q", "--co"), "pytest sub", "", false),
        (both("-q", "--co"), "pytest", "", true),
    ]);
    for (command, none) in [
        ("PYTEST_ADDOPTS='--co -qq' pytest", true),
        ("export PYTEST_ADDOPTS=--co; pytest -qq", true),
        ("env PYTEST_ADDOPTS=--markers pytest", true),
        ("PYTEST_ADDOPTS=-q pytest", false),
    ] {
        cases.push((Vec::new(), command, "", none));
    }
    // What says that tests ran, says so whatever is configured.
    cases.push((
        one("pytest.ini", ini("--co")),
        "sh ci.sh",
        "3 passed in 0.10s\n",
        false,
    ));
    let mut wrong = Vec::new();
    for (files, command, output, none) in &cases {
        let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (&a[..], &b[..])).collect();
        let d = Dir::new(&files);
        if no_test_ran_in(&d.path(""), command, output, "") != *none {
            wrong.push(format!("{command} in {files:?}: not {none}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// E1: what pytest prints with `-q` twice, which no rule knew. The points of a
// quiet run are the same ones that a run prints whose tests did run.
// @req(CP-76)
#[test]
fn what_pytest_prints_when_it_lists_is_known() {
    let node_ids = "        test_a.py::test_a\n        test_a.py::test_b\n";
    let markers =
        "@pytest.mark.skip(reason=None): skip the given test function with an optional reason.\n\n";
    let help = "usage: __main__.py [options] [file_or_dir] [file_or_dir] [...]\n";
    let help_of_it =
        "usage: pytest [options] [file_or_dir] [file_or_dir] [...]\n\npositional arguments:\n";
    check(&[
        (&[], "sh ci.sh", COUNTED, true),
        (&[], "make test", COUNTED, true),
        (&[], "tox", "tests/unit/checks_test.py: 12\n", true),
        (&[], "sh ci.sh", node_ids, true),
        (&[], "sh ci.sh", markers, true),
        (&[], "sh ci.sh", help_of_it, true),
        (&[], "sh ci.sh", "ss                       [100%]\n", true),
        (&[], "sh ci.sh", POINTS, false),
        (&[], "sh ci.sh", "ss.x                     [100%]\n", false),
        (&[], "sh ci.sh", ",,,.                     [100%]\n", false),
        (
            &[],
            "sh ci.sh",
            "test_a.py::T::test_a \ntest_a.py::T::test_a PASSED [100%]\n",
            false,
        ),
        (
            &[],
            "sh ci.sh",
            "test_a.py::T::test_a \n== 1 passed, 4 subtests passed in 0.00s ==\n",
            false,
        ),
        (&[], "pytest -k '--co'", "", false),
        (&[], "pytest -q '--co'", "", true),
        (&[], "sh ci.sh", &format!("{COUNTED}{POINTS}"), false),
        (
            &[],
            "sh ci.sh",
            &format!("{node_ids}2 passed in 0.10s\n"),
            false,
        ),
        // Of a program that only looks like it.
        (&[], "sh ci.sh", help, false),
        (&[], "sh ci.sh", "src/pay.py: 3\n", false),
        (&[], "sh ci.sh", "[100%] Built target pay\n", false),
        (&[TEST_PY], "pytest -qq", POINTS, false),
        (&[], "sh ci.sh", "", false),
    ]);
}

// E1: make says that it did nothing, in a sentence that no rule knew.
// @req(CP-76)
#[test]
fn make_that_had_nothing_to_do_ran_no_test() {
    let up = "make: 'test' is up to date.\n";
    let nothing = "make: Nothing to be done for 'test'.\n";
    let below = "make: Entering directory '/w/sub'\nmake: Nothing to be done for 'test'.\nmake: Leaving directory '/w/sub'\n";
    let started = "make[1]: Entering directory '/w/a'\nmake[1]: Nothing to be done for 'test'.\nmake[1]: Leaving directory '/w/a'\n";
    let make = &("package.json", "{\"scripts\": {\"test\": \"make test\"}}");
    let echo = &format!("\n> x@1.0.0 test\n> make test\n\n{up}");
    check(&[
        (&[], "make test", up, true),
        (&[], "make test", nothing, true),
        (&[], "make tests", "make: 'tests' is up to date.\n", true),
        (&[], "make -l 2.5 -j test", up, true),
        (&[], "make -Csub -Oline test", up, true),
        (&[], "make -kC sub -f x.mk test", up, true),
        (&[], "make -k test", up, true),
        (&[], "make -j 4 -C . V=1 test 2>&1 | tee log", up, true),
        (&[], "make", "make: 'all' is up to date.\n", true),
        (&[], "make verify", "make: 'verify' is up to date.\n", true),
        (&[], "make -C sub test", below, true),
        (&[], "make test", started, true),
        (&[], "gmake test", "gmake: 'test' is up to date.\n", true),
        (
            &[],
            "make -s build test",
            &format!("make: 'build' is up to date.\n{up}"),
            true,
        ),
        (
            &[],
            "make test && (cd b && make test)",
            &format!("{up}{nothing}"),
            true,
        ),
        (&[], "bash -euo pipefail -c 'make test'", up, true),
        // What the rest of the command prints is not of make.
        (
            &[],
            "echo start && make test",
            &format!("start\n{up}"),
            true,
        ),
        (&[], "npm test", echo, true),
        (&[*make], "npm test", echo, true),
        (&[*make], "npm test -s", up, true),
        // On the command line, make is told to run nothing.
        (&[], "make -n test", "./run\n", true),
        (&[], "make -tk test", "touch test\n", true),
        (&[], "make -q test", "", true),
        // In another language.
        (
            &[],
            "make test",
            "make: »test« ist bereits aktuell.\n",
            true,
        ),
        (
            &[],
            "make test",
            "make: rien à faire pour « test ».\n",
            true,
        ),
        (
            &[],
            "task test",
            "task: Task \"test\" is up to date\n",
            true,
        ),
        // The tests say that they ran.
        (
            &[],
            "make test",
            &format!("{nothing}3 passed in 0.10s\n"),
            false,
        ),
        (&[], "make test", &format!("{started}{POINTS}"), false),
    ]);
}

// A review of the first form of that rule: a run was refused if make had
// nothing to do for something else, and that by a reading of the Makefile
// that no reading can get right. Each of these runs its tests, and all but
// the last ones print nothing that a rule knows.
// @req(CP-76)
#[test]
fn a_run_of_make_that_did_something_is_believed() {
    let of = |goal: &str| format!("make: Nothing to be done for '{goal}'.\n");
    let up = |goal: &str| format!("make: '{goal}' is up to date.\n");
    let below = |dir: &str, what: &str| {
        format!(
            "make[1]: Entering directory '/w/{dir}'\n{what}make[1]: Leaving directory '/w/{dir}'\n"
        )
    };
    let nothing_below = "make[1]: Nothing to be done for 'test'.\n";
    let good = "all 1 checks good\n";
    // What the Makefile holds is not asked.
    let one = |text: &'static str| ("Makefile", text);
    let jobs = &one("MAKEFLAGS += -j$(shell nproc)\n.PHONY: test\ntest:\n\t@./run.sh\n");
    let long = &one("MAKEFLAGS += --jobs=$(shell nproc)\ntest:\n\t@./run.sh\n");
    let njobs = &one("njobs = 4\nMAKEFLAGS += -j$(njobs)\ntest:\n\t@./run.sh\n");
    let sync = &one("MAKEFLAGS += --output-sync target\ntest:\n\t@./run.sh\n");
    let silent = &one("MAKEFLAGS += $(if $(V),,--silent)\ntest:\n\t@./run.sh\n");
    let shell =
        &one("SHELL := bash\n.SHELLFLAGS := -eu -o pipefail -c\n.ONESHELL:\ntest:\n\t@./run.sh\n");
    let once = &one(".ONESHELL:\ntest:\n\t@exit 0\n\t./run.sh\n");
    let pattern = &one(".PHONY: test\ntest: a.log\n%.log: test_%.py\n\t@./run.sh > $@\n");
    let fixed = &one(
        "S = test-unit test-int\n.PHONY: test $(S)\ntest: $(S)\n$(S): dep\ndep:\n\t@true\n$(S): test-%:\n\t@./run.sh $*\n",
    );
    let own_name = &one("test:\n\t@./run.sh > test\n");
    let built = &one("test:\n\t@cc -o test t.c && ./test > log\n");
    let stamp = &one(".PHONY: test\ntest: .stamp\n.stamp:\n\t@./run.sh && touch .stamp\n");
    let scripts = &(
        "package.json",
        "{\"scripts\": {\"test\": \"npm run lib && npm run app\", \"lib\": \"make -C lib test\", \"app\": \"make -C app test\"}}",
    );
    let echoes = "\n> test\n> npm run lib && npm run app\n\n\n> lib\n> make -C lib test\n\nmake: Nothing to be done for 'test'.\n\n> app\n> make -C app test\n\n";
    for file in [
        jobs, long, njobs, sync, silent, shell, once, pattern, fixed, own_name, built, stamp,
    ] {
        // As it is after the run, too.
        let after = [*file, ("test", ""), (".stamp", ""), ("a.log", "")];
        check(&[(&after, "make test", "", false)]);
    }
    check(&[
        (&[], "make -s test", "", false),
        // The value of an option may stand in its word: two goals each.
        (&[], "make -Cdemo test docs", &of("docs"), false),
        (&[], "make -fci/Makefile.info test docs", &of("docs"), false),
        (&[], "make -Onone test docs", &of("docs"), false),
        (&[], "make -j 4 --output-sync=target test", "", false),
        (
            &[],
            "MAKEFLAGS='-j4 --no-print-directory' make test V=1",
            "",
            false,
        ),
        // Two calls, or two goals, and one answer.
        (
            &[],
            "make -C lib test && make -C app test",
            &of("test"),
            false,
        ),
        (
            &[],
            "(cd lib && make test) && (cd app && make test)",
            &of("test"),
            false,
        ),
        (&[*scripts], "npm test", echoes, false),
        (&[], "npm test", echoes, false),
        (&[], "make all && make test", &of("all"), false),
        (&[], "make check && make test", &of("check"), false),
        (&[], "make all test", &of("all"), false),
        (&[], "make build test", &of("build"), false),
        (&[], "make check test", &of("check"), false),
        (&[], "make deps-test test", &up("deps-test"), false),
        (&[], "make && make test", &of("all"), false),
        // Something else follows, or may.
        (&[], "make test && ./run.sh", &of("test"), false),
        (&[], "make tests && ./tests", &up("tests"), false),
        (
            &[],
            "touch tests; make tests && ./tests",
            &up("tests"),
            false,
        ),
        (
            &[],
            "make bin/unit-tests && ./run.sh",
            &up("bin/unit-tests"),
            false,
        ),
        (
            &[],
            "make build/unit-test && ./build/unit-test",
            &up("build/unit-test"),
            false,
        ),
        (&[], "make spec.json && ./run.sh", &up("spec.json"), false),
        (
            &[],
            "make check-format && ./run.sh",
            &of("check-format"),
            false,
        ),
        (
            &[],
            "for d in lib app; do make -C $d test || exit 1; done",
            &of("test"),
            false,
        ),
        (&[], "make $GOALS", &of("test"), false),
        (&[], "sh ci.sh", &up("test"), false),
        (
            &[],
            "task test && ./run.sh",
            "task: Task \"test\" is up to date\n",
            false,
        ),
        (
            &[],
            "task test",
            "task: Task \"build\" is up to date\n",
            false,
        ),
        // A make below had nothing to do, and the rest ran.
        (
            &[],
            "make test",
            &format!("make -C docs test\n{}", below("docs", nothing_below)),
            false,
        ),
        (
            &[],
            "make test",
            &format!("{}{good}", below("docs", nothing_below)),
            false,
        ),
        (&[], "make test", &format!("{nothing_below}{good}"), false),
        (
            &[],
            "make test",
            &format!("{nothing_below}./run.sh\n"),
            false,
        ),
        (
            &[],
            "make test",
            &format!("{}{}", below("a", nothing_below), below("b", good)),
            false,
        ),
        (
            &[],
            "make test",
            "make[1]: Nothing to be done for 'check-docs'.\n",
            false,
        ),
        (
            &[],
            "make -C sub test",
            "make: Entering directory '/w/test'\nmake: Leaving directory '/w/test'\n",
            false,
        ),
        (
            &[],
            "make test",
            "make: Warning: File 'test' has modification time 0.52 s in the future\n",
            false,
        ),
    ]);
}

// The limits that `docs/EVIDENCE_MODEL.md` names: runs without tests that only
// a file tells, in a language or by an order that is not interpreted. They
// are believed, as a script is that prints nothing. Who changes that changes
// the document, too.
// @req(CP-76)
#[test]
fn what_only_a_language_would_tell_is_believed() {
    let test = "\ntest:\n\t@./run\n";
    for text in [
        "test: build\nbuild:\n\t@true\n".to_string(),
        "test:\n\t@# ./run\n".to_string(),
        "test:\n\t@echo ok\n".to_string(),
        format!("MAKEFLAGS += -n{test}"),
        format!("MAKEFLAGS += -s{test}"),
        format!("SHELL = /bin/true{test}"),
        "export PYTEST_ADDOPTS = --co -qq\ntest:\n\t@pytest >/dev/null\n".to_string(),
    ] {
        check(&[(&[("Makefile", &text)], "make test", "", false)]);
    }
    let alias = &(".cargo/config.toml", "[alias]\ntt = \"test --no-run -q\"\n");
    let idle = &(".cargo/config.toml", "[target.x]\nrunner = \"true\"\n");
    let started = "     Running unittests src/lib.rs (target/debug/deps/x-0123456789abcdef)\n";
    check(&[
        (&[], "make -s test", "", false),
        (&[], "MAKEFLAGS=n make test", "", false),
        (&[], "sh ci.sh", "", false),
        (&[("Cargo.toml", ""), *alias], "cargo tt", "", false),
        (&[("Cargo.toml", ""), *idle], "cargo test", started, false),
        (&[], "GOFLAGS=-n go test ./...", "", false),
        (
            // Read since rc.14, as `.rspec` is.
            &[(".mocharc.json", "{\"dry-run\": true}")],
            "mocha",
            "",
            true,
        ),
        (&[(".rspec", "--dry-run\n")], "rspec", "", true),
        (&[(".proverc", "--dry\n")], "prove", "", false),
        (
            &[
                (".npmrc", "script-shell=/bin/true\n"),
                ("package.json", "{\"scripts\": {\"test\": \"jest\"}}"),
            ],
            "npm test",
            "",
            false,
        ),
        // And so is what these may say otherwise.
        (
            &[(".mvn/maven.config", "-DskipTests\n")],
            "mvn -q test -DskipTests=false",
            "",
            false,
        ),
        (
            &[(
                "cucumber.js",
                "module.exports = { default: {}, dry: { dryRun: true } };\n",
            )],
            "npx cucumber-js",
            "",
            false,
        ),
        (
            &[(
                ".mocharc.js",
                "module.exports = process.env.LIST ? {\n  dryRun: true } : {};\n",
            )],
            "mocha",
            "  1 passing (5ms)\n",
            false,
        ),
    ]);
}

// E1: Cargo names each test binary that it starts, and that names its result.
// Without any of it, no test ran, however well the build went.
// @req(CP-76)
#[test]
fn cargo_that_started_no_test_ran_none() {
    let built = "   Compiling x v0.1.0 (/w)\n    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.20s\n";
    let old = "    Finished test [unoptimized + debuginfo] target(s) in 0.20s\n";
    let release = "    Finished `release` profile [optimized] target(s) in 0.20s\n";
    let starts = "     Running unittests src/lib.rs (target/debug/deps/x-0123456789abcdef)\n";
    let result = "\nrunning 1 test\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
    let manifest: &(&str, &str) = &(
        "Cargo.toml",
        "[package]\nname = \"x\"\n[lib]\ntest = false\ndoctest = false\n",
    );
    let own = &("Cargo.toml", "[[test]]\nname = \"t\"\nharness = false\n");
    let runner = |program: &'static str| (".cargo/config.toml", program);
    let qemu = &runner("[target.arm]\nrunner = \"qemu-arm\"\n");
    let started = &format!("{built}{starts}");
    let ran = &format!("{started}{result}");
    let with_v = format!("{built}     Running `/w/target/debug/deps/own-0123456789abcdef --foo`\n");
    let doc = &format!("{built}   Doc-tests x\n\nrunning 0 tests\n");
    let only_doc = &format!("{built}   Doc-tests x\n{result}");
    check(&[
        (&[*manifest], "cargo test", built, true),
        (&[*manifest], "cargo test", old, true),
        (&[*manifest], "cargo +nightly test --release", release, true),
        (&[*manifest], "cargo test -q", "", true),
        (&[*manifest], "cargo test --lib 2>/dev/null", "", true),
        (
            &[*manifest],
            "cargo test -- --help",
            "Usage: [OPTIONS] [FILTERS...]\n",
            true,
        ),
        (
            &[*own],
            "cargo test -v",
            &format!("     Running `rustc --crate-name x src/lib.rs`\n{built}"),
            true,
        ),
        // What only builds or formats beside it.
        (
            &[*manifest],
            "cargo check -q && cargo fmt --check && cargo test",
            built,
            true,
        ),
        (
            &[*manifest],
            "cargo +nightly build --release; cargo clippy && cargo test",
            &format!("{release}{built}"),
            true,
        ),
        (&[*manifest], "cargo run -q && cargo test", built, false),
        (&[*own], "cargo build -q", "", false),
        (&[*own], "cargo build && cargo test", started, false),
        // A crate with integration tests alone, and one with doc tests.
        (&[*manifest], "cargo test", ran, false),
        (&[*manifest], "cargo test", only_doc, false),
        // A harness of its own says what it likes.
        (&[*own], "cargo test", started, false),
        (&[*own], "cargo test -q", "", false),
        (&[*own], "cargo test -v -- --foo", &with_v, false),
        (
            &[*own],
            "cargo test -v",
            "    Finished `test` profile [unoptimized] target(s) in 0.1s\n     Running `/w/target/debug/deps/own-ce`\n",
            false,
        ),
        (&[*manifest, *qemu], "cargo test", started, false),
        (&[*manifest, *qemu], "cargo test -q", "", false),
        // The results went elsewhere.
        (&[*manifest], "cargo test > log", "", false),
        (&[*manifest], "cargo test -q | tail -1", "", false),
        (&[*manifest], "cargo test -q && ./run", "", false),
        // A build beside tests.
        (&[], "sh ci.sh", release, false),
        (&[], "cargo build --release && ./run", release, false),
        (&[], "make test", doc, false),
        (&[*own], "cargo test --no-run && ./run.sh", built, false),
        (&[*own], "cargo test --no-run -q && ./run.sh", "", false),
        (
            &[*own],
            "cargo build --profile test && ./run.sh",
            built,
            false,
        ),
        (
            &[*own],
            "cargo test --no-run && for f in target/debug/deps/own-*; do $f; done",
            built,
            false,
        ),
        (&[*own], "make test", built, false),
        (
            &[*manifest],
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER=./qemu cargo test -q",
            "",
            false,
        ),
    ]);
}

// E1: a script of a package that starts nothing is no test, whether npm
// prints it or `package.json` has to be asked.
// @req(CP-76)
#[test]
fn a_script_that_starts_nothing_ran_no_test() {
    let echo = |script: &str| format!("\n> x@1.0.0 test\n> {script}\n\n");
    let package = |scripts: &str| format!("{{\"name\": \"x\", \"scripts\": {{{scripts}}}}}");
    let test = |script: &str| package(&format!("\"test\": \"{script}\""));
    for (script, none) in [
        ("true", true),
        (":", true),
        ("exit 0", true),
        ("echo ok", true),
        ("echo no tests yet && exit 0", true),
        ("sleep 1; echo ok", true),
        ("exit 0; jest", true),
        ("true || jest", true),
        ("jest --listTests", true),
        ("sh -n ci.sh", true),
        ("make -n test", true),
        ("node --check index.js", true),
        ("npm run unit", true),
        ("sh ci.sh", false),
        ("jest", false),
        ("jest || true", false),
        ("echo start && sh ci.sh", false),
        ("$RUN", false),
        ("npm run other", false),
    ] {
        let more = "\"unit\": \"echo ok\", \"other\": \"./run\"";
        let text = package(&format!("\"test\": \"{script}\", {more}"));
        let d = Dir::new(&[("package.json", &text)]);
        for command in [
            "npm test",
            "npm test --silent",
            "npm -s run test",
            "yarn test",
            "yarn run --silent test",
            "pnpm --silent test",
            "cd . && npm run test -s 2>&1 | cat",
        ] {
            let got = no_test_ran_in(&d.path(""), command, "", "");
            assert_eq!(got, none, "{command}: {script}");
        }
        if script.starts_with("npm") {
            continue;
        }
        // Without the package, by what npm prints.
        let none_there = Dir::new(&[]);
        let got = no_test_ran_in(&none_there.path(""), "npm test", &echo(script), "");
        assert_eq!(got, none, "{script}");
    }
    let looped = package("\"test\": \"npm run a\", \"a\": \"npm run test\"");
    check(&[
        // Those around it count as well.
        (
            &[(
                "package.json",
                &package("\"pretest\": \"./run\", \"test\": \"true\""),
            )],
            "npm test",
            "",
            false,
        ),
        (
            &[(
                "package.json",
                &package("\"test\": \"true\", \"posttest\": \"echo\""),
            )],
            "npm test",
            "",
            true,
        ),
        // npm says what there is, or how it is used.
        (&[("package.json", &test("jest"))], "npm run", "", true),
        (
            &[("package.json", &test("jest"))],
            "npm test --help",
            "",
            true,
        ),
        (
            &[("package.json", &test("jest"))],
            "yarn test --bail",
            "",
            false,
        ),
        // One that is not there.
        (
            &[("package.json", &package(""))],
            "npm test --if-present",
            "",
            true,
        ),
        (
            &[("package.json", &test("jest"))],
            "npm test --if-present",
            "",
            false,
        ),
        // The packages of a workspace have their own.
        (
            &[
                ("package.json", &test("echo ok")),
                (".npmrc", "workspaces = true\n"),
            ],
            "npm test -s",
            "",
            false,
        ),
        (
            &[
                ("package.json", &test("echo ok")),
                (".npmrc", "fund = false\n"),
            ],
            "npm test -s",
            "",
            true,
        ),
        // pnpm runs those around it, too.
        (
            &[(
                "package.json",
                &package("\"test\": \"echo unit\", \"posttest\": \"./run.sh\""),
            )],
            "pnpm test",
            "",
            false,
        ),
        (
            &[(
                "package.json",
                &package("\"pretest\": \"./run.sh\", \"test\": \"echo done\""),
            )],
            "pnpm run test",
            "",
            false,
        ),
        (
            &[("package.json", &test("echo ok"))],
            "npm test --script-shell=./run.sh",
            "",
            false,
        ),
        // Options for the script.
        (
            &[("package.json", &test("jest"))],
            "npm test -s -- --listTests",
            "",
            true,
        ),
        (
            &[("package.json", &test("jest"))],
            "yarn test --listTests",
            "",
            true,
        ),
        (
            &[("package.json", &test("jest"))],
            "npm test -s -- --runInBand",
            "",
            false,
        ),
        // Packages that are not told apart here.
        (
            &[("package.json", &test("true"))],
            "npm test --workspaces",
            "",
            false,
        ),
        (
            &[("package.json", &test("true"))],
            "pnpm -r test",
            "",
            false,
        ),
        // From the directory above, and in one of its own.
        (
            &[("package.json", &test("true")), ("src/a", "")],
            "cd src && npm test",
            "",
            true,
        ),
        (
            &[
                ("package.json", &test("true")),
                ("b/package.json", &test("./run")),
            ],
            "cd b && npm test",
            "",
            false,
        ),
        (&[("package.json", &looped)], "npm test", "", false),
        (&[("package.json", "{")], "npm test", "", false),
        // What says that tests ran counts.
        (
            &[("package.json", &test("cat log"))],
            "npm test",
            "3 passed in 0.10s\n",
            false,
        ),
        (
            &[],
            "pnpm --filter x test",
            "None of the selected packages has a \"test\" script\n",
            true,
        ),
        // Given in `codeproof.toml` itself, `true` is meant.
        (&[], "true", "", false),
        (&[], "exit 0; pytest", "", true),
        (&[], "sh ci.sh", "", false),
    ]);
}

// E1, the class: other runners, by the words of the command.
// @req(CP-76)
#[test]
fn a_command_that_only_lists_ran_no_test() {
    check(&[
        (
            &[],
            "robot --dryrun .",
            "3 tests, 3 passed, 0 failed\n",
            true,
        ),
        (&[], "rake -n test", "", true),
        (&[], "just --list", "", true),
        (&[], "python3 -m py_compile test_a.py", "", true),
        (&[], "python3 -m unittest -h", "", true),
        (&[], "python3 -m unittest", "", false),
        (&[], "mvn verify -DskipTests", "", true),
        (&[], "mvn verify -DskipTests -DskipTests=false", "", false),
        (&[], "time -p pytest --co -qq", "", true),
        (
            &[],
            "bash -c 'cd . && pytest --co -qq >/dev/null'",
            "",
            true,
        ),
        (
            &[],
            "bash -euo pipefail -c 'pytest --co -qq >/dev/null'",
            "",
            true,
        ),
        (
            &[],
            "bash -euo pipefail -c 'pytest -qq >/dev/null'",
            "",
            false,
        ),
    ]);
}

// A project cannot make the reading of its files endless.
// @req(CP-76)
#[test]
fn what_is_read_of_a_project_has_an_end() {
    // Each script calls the next one twice.
    let scripts: Vec<String> = (0..60)
        .map(|i| format!("\"s{i}\": \"npm run s{0} && npm run s{0}\"", i + 1))
        .collect();
    let text = format!("{{\"scripts\": {{{}}}}}", scripts.join(","));
    let big = format!("[pytest]\naddopts = --co\n#{}\n", "x".repeat(2 << 20));
    // What grows without end if it is followed.
    let makefile = format!(
        "B = {}\ntest:\n{}{}",
        "x ".repeat(200_000),
        "\techo $(B)\n".repeat(3000),
        (0..2000)
            .map(|i| format!("r{i}: $(B)\n"))
            .collect::<String>()
    );
    let d = Dir::new(&[
        ("package.json", &text),
        ("pytest.ini", &big),
        ("Makefile", &makefile),
    ]);
    let start = std::time::Instant::now();
    assert!(!no_test_ran_in(&d.path(""), "npm run s0", "", ""));
    // Too large to be read: only the output counts.
    assert!(!no_test_ran_in(&d.path(""), "pytest", "", ""));
    assert!(!no_test_ran_in(&d.path(""), "make test", "", ""));
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    // Nor is anything outside of it read.
    #[cfg(unix)]
    {
        let outside = d.dir.path().join("outside.ini");
        std::fs::write(&outside, "[pytest]\naddopts = --co\n").unwrap();
        std::fs::remove_file(d.path("pytest.ini")).unwrap();
        std::os::unix::fs::symlink(&outside, d.path("pytest.ini")).unwrap();
        assert!(!no_test_ran_in(&d.path(""), "pytest", "", ""));
        assert!(!no_test_ran_in(
            &d.path(""),
            "cd .. && pytest -c outside.ini",
            "",
            ""
        ));
    }
}

const TAGGED: &str = "# @req(R-1)\ndef test_add():\n    assert add(1, 2) == 3\n";

/// A project whose one requirement is tested by `test`, and whose runner
/// prints `output`.
fn project(test_file: &str, test: &str, runner: &str, output: &str) -> Dir {
    let d = Dir::new(&[
        ("calc.py", "def add(a, b):\n    return a + b\n"),
        (test_file, test),
        ("output", output),
        (&format!("bin/{runner}"), "#!/bin/sh\ncat output\n"),
    ]);
    d.write(
        "codeproof.toml",
        &format!(
            "[project]\nname = \"p\"\ntest_command = \"./bin/{runner}\"\n\n[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\n"
        ),
    );
    d
}

// E1, through the program: the run is inconclusive, and so is a requirement
// that rests on it.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn verify_says_that_no_test_ran() {
    let ran = "test_calc.py::test_add PASSED [100%]\n1 passed in 0.01s\n";
    for (ini, output, status) in [
        (
            "[pytest]\naddopts = --co -qq\n",
            "test_calc.py: 1\n",
            "inconclusive",
        ),
        (
            "[pytest]\naddopts = -p no:terminal --co\n",
            "",
            "inconclusive",
        ),
        ("[pytest]\naddopts = -v\n", ran, "verified"),
    ] {
        let d = project("test_calc.py", TAGGED, "pytest", output);
        d.write("pytest.ini", ini);
        let report = d.verify(&[]);
        assert_eq!(report["requirements"][0]["status"], status, "{ini}");
        assert_eq!(
            report["test_run"]["zero_tests_detected"],
            status != "verified",
            "{ini}"
        );
    }
}

// E1: coverage by test runs each one alone, by its name. Where none has the
// name, the file was loaded all the same, and that was taken for the test.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_test_that_did_not_run_covers_nothing() {
    let test = |id: &str, name: &str| {
        format!("// @req({id})\ntest('{name}', () => {{ assert.equal(add(1, 2), 3); }});\n")
    };
    let d = Dir::new(&[
        ("add.mjs", "export const add = (a, b) => a + b;\n"),
        (
            "add.test.mjs",
            &format!(
                "import test from 'node:test';\nimport assert from 'node:assert';\nimport {{ add }} from './add.mjs';\n{}{}",
                test("R-1", "found"),
                test("R-2", "lost")
            ),
        ),
        // Loads the file whichever test it is asked for.
        (
            "tools/node",
            "#!/bin/sh\necho \"{\\\"result\\\":[{\\\"scriptId\\\":\\\"1\\\",\\\"url\\\":\\\"file://$PWD/add.mjs\\\",\\\"functions\\\":[{\\\"functionName\\\":\\\"\\\",\\\"isBlockCoverage\\\":true,\\\"ranges\\\":[{\\\"startOffset\\\":0,\\\"endOffset\\\":36,\\\"count\\\":1}]}]}]}\" > \"$NODE_V8_COVERAGE/c.json\"\ncase \"$*\" in *lost*) n=0 ;; *) n=1 ;; esac\necho \"# tests $n\"\necho \"# pass $n\"\necho '# fail 0'\n",
        ),
        (
            "codeproof.toml",
            "[project]\nname = \"p\"\ntest_command = \"echo 2 passed\"\n\n[[requirements]]\nid = \"R-1\"\ntitle = \"x\"\n\n[[requirements]]\nid = \"R-2\"\ntitle = \"x\"\n",
        ),
    ]);
    let path = format!(
        "{}:{}",
        d.path("tools").display(),
        std::env::var("PATH").unwrap()
    );
    let o = d
        .command(&["verify", ".", "--format", "json", "--collect-coverage"])
        .env("PATH", path)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"));
    let edges = report["execution_graph"]["edges"].to_string();
    assert!(edges.contains("R-1") && !edges.contains("R-2"), "{edges}");
    let said = report["runtime_evidence"]["limitations"].to_string();
    assert!(
        said.contains("lost (add.test.mjs:7)") && !said.contains("found ("),
        "{said}"
    );
}

// The same, where none of the tests ran: that ended with an error, and a
// requirement that has to have coverage has none.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_run_in_which_nothing_was_covered_is_no_coverage() {
    let cases = [
        ("", 0, "verified"),
        ("runtime_required = true", 3, "inconclusive"),
    ];
    for (evidence, code, status) in cases {
        let toml = format!(
            "[project]\nname = \"p\"\ntest_command = \"echo 2 passed\"\n\n[[requirements]]\nid = \"R-1\"\ntitle = \"x\"\nevidence = {{ {evidence} }}\n"
        );
        let d = Dir::new(&[
            ("add.mjs", "export const add = (a, b) => a + b;\n"),
            (
                "add.test.mjs",
                "import test from 'node:test';\nimport assert from 'node:assert';\nimport { add } from './add.mjs';\n// @req(R-1)\ntest('lost', () => { assert.equal(add(1, 2), 3); });\n",
            ),
            (
                "tools/node",
                "#!/bin/sh\necho '# tests 0'\necho '# pass 0'\necho '# fail 0'\n",
            ),
            ("codeproof.toml", &toml),
        ]);
        let path = format!(
            "{}:{}",
            d.path("tools").display(),
            std::env::var("PATH").unwrap()
        );
        let o = d
            .command(&["verify", ".", "--format", "json", "--collect-coverage"])
            .env("PATH", path)
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(code), "{evidence}: {o:?}");
        let report: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"));
        assert_eq!(report["requirements"][0]["status"], status, "{evidence}");
        let said = report["limitations"].to_string();
        assert!(said.contains("lost (add.test.mjs:5)"), "{said}");
        assert!(said.contains("coverage_command"), "{said}");
    }
}

const FAKE_CMESH: &str = r#"#!/bin/sh
# One worker, job 7, task 0. FAKE_STATE holds the workspace.
set -u
st="$FAKE_STATE"
sub="$1"; shift
case "$sub" in
submit)
  input=""; cmd=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --input) input="$2"; shift 2 ;;
      --) shift; cmd="$*"; break ;;
      -n|--request-id|--require|--collect|--attempts|--timeout|-r) shift 2 ;;
      *) shift ;;
    esac
  done
  src="${input%%:*}"; dst="${input#*:}"
  rm -rf "$st/ws"; mkdir -p "$st/ws"; cp -R "$src" "$st/ws/$dst"
  cmd=$(echo "$cmd" | sed 's/{i}/0/g')
  (cd "$st/ws" && CMESH_JOB=7 CMESH_TASK_INDEX=0 CMESH_ATTEMPT=1 sh -c "$cmd")
  echo $? >"$st/task_exit"
  echo "submitted job 7 (1 tasks)"
  ;;
wait) echo 'job 7 "codeproof-tests": 1 succeeded, 0 failed, 0 running, 0 pending of 1 (finished in 1s)' ;;
fetch)
  out=""
  while [ $# -gt 0 ]; do case "$1" in --out) out="$2"; shift 2 ;; *) shift ;; esac; done
  mkdir -p "$out/0"; cp -R "$st/ws/out" "$out/0/out"
  ;;
esac
"#;

// E3: `remote` looked at the output alone, so a command that only lists or
// checks passed there although `verify` refuses it.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn remote_asks_the_command_too() {
    let d = Dir::new(&[
        ("codeproof.toml", "[project]\nname = \"p\"\n"),
        (
            "package.json",
            "{\"scripts\": {\"chk\": \"node --check a.js\", \"go\": \"./run\"}}",
        ),
        ("sub/pytest.ini", "[pytest]\naddopts = --co -qq\n"),
        (
            "up/make",
            "#!/bin/sh\necho \"make: 'test' is up to date.\"\n",
        ),
        ("run", "#!/bin/sh\n"),
        ("pytest", "#!/bin/sh\n"),
        ("npm", "#!/bin/sh\n"),
        ("node", "#!/bin/sh\n"),
        ("make", "#!/bin/sh\n"),
    ]);
    d.git(&["init", "-q"]);
    d.commit();
    // Only what is committed is run there, and read here.
    d.write("sub/pytest.ini", "[pytest]\naddopts = -q\n");
    let state = d.dir.path().join("state");
    std::fs::create_dir(&state).unwrap();
    d.write("../cmesh", FAKE_CMESH);
    let fingerprint = ["ab"; 32].join(":");
    for (command, code) in [
        ("./pytest -qq --co", 3),
        ("./pytest --markers", 3),
        ("./pytest --help", 3),
        ("./node --check a.js", 3),
        ("./make -n test", 3),
        ("./up/make test", 3),
        ("./up/make test && ./run", 0),
        ("./make test", 0),
        ("cd sub && ../pytest", 3),
        ("PATH=.:$PATH npm run chk", 3),
        ("PATH=.:$PATH npm run go", 0),
        // It prints no sum, and has to (1.0.0-rc.12). Quieter it has none.
        ("./pytest -q", 3),
        ("./pytest -qq", 0),
        ("./run", 0),
        ("echo start && sh run", 0),
    ] {
        let o = d
            .command(&["remote", ".", "--command", command, "--cmesh"])
            .arg(d.dir.path().join("cmesh"))
            .args(["-o", "../state/report.json"])
            .env("CMESH_COORDINATOR", "mesh.example.invalid:7070")
            .env("CMESH_FINGERPRINT", &fingerprint)
            .env("CMESH_ADMIN_TOKEN", "a_00000000000000000000000000000000")
            .env("FAKE_STATE", &state)
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(code), "{command}: {o:?}");
        let report = std::fs::read_to_string(state.join("report.json")).unwrap();
        let none_ran = code == 3 && command != "./pytest -q";
        assert_eq!(report.contains("ran no tests"), none_ran, "{command}");
    }
}

/// What O4 is about: the file, the test, the runner, what it prints, the
/// status, and a word of the reason.
type Expected<'a> = (&'a str, String, &'a str, String, &'a str, &'a str);

fn check_expected(cases: &[Expected<'_>]) {
    let mut wrong = Vec::new();
    for (file, test, runner, output, status, needle) in cases {
        let d = project(file, test, runner, output);
        // pytest prints no sum only if it is told to (1.0.0-rc.12).
        let is_sum = |line: &str| line.contains(" in 0.") && !line.starts_with("Ran ");
        if *runner == "pytest" && !output.lines().any(is_sum) {
            d.write("pytest.ini", "[pytest]\naddopts = -qq\n");
        }
        let (got, why) = d.requirement();
        if got != *status || !why.contains(needle) {
            wrong.push(format!(
                "{got}, not {status} ({needle:?}): {why}\n{test}\n{output}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n=====\n"));
}

const EXPECTED: &str = "expected to fail, and did, are no evidence";

// O4: `pytest -q` does not name its tests, and a test that is marked to fail
// left its requirement verified, though the test shows that it is not met.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_test_that_failed_as_expected_in_pytest_is_no_evidence() {
    let calc = "import pytest, sys, unittest\nfrom calc import add\n\n";
    let sum = |s: &str| format!("x.                      [100%]\n{s} in 0.01s\n");
    let one = |head: &str| format!("{calc}{head}\n{TAGGED}");
    let xfailed = || sum("1 passed, 1 xfailed");
    let mut cases: Vec<Expected<'_>> = Vec::new();
    let file = "test_calc.py";
    for head in [
        "@pytest.mark.xfail",
        "@pytest.mark.xfail(reason=\"a, b\")",
        "@pytest.mark.xfail(strict=True)",
        "@pytest.mark.xfail(True, reason=\"x\")",
        "@pytest.mark.xfail(raises=ValueError, run=False)",
        "from pytest import mark\n@mark.xfail",
        "broken = pytest.mark.xfail(reason=\"x\")\n@broken",
        "pytestmark = pytest.mark.xfail",
        "pytestmark = [pytest.mark.slow, pytest.mark.xfail(reason=\"x\")]",
        "@pytest.mark.slow\n@pytest.mark.xfail\n@pytest.mark.fast",
        "@pytest.mark.parametrize(\"x\", [pytest.param(1, marks=pytest.mark.xfail)])",
    ] {
        cases.push((file, one(head), "pytest", xfailed(), "not_tested", EXPECTED));
        // The mark was there, and the test passed: that is said, too.
        cases.push((file, one(head), "pytest", sum("2 passed"), "verified", ""));
        cases.push((
            file,
            one(head),
            "pytest",
            sum("1 passed, 1 xpassed"),
            "verified",
            "",
        ));
    }
    for body in [
        "    pytest.xfail(\"x\")\n",
        "    with add:\n        pytest.xfail(\"x\")\n",
    ] {
        cases.push((
            file,
            format!("{calc}{TAGGED}{body}"),
            "pytest",
            xfailed(),
            "not_tested",
            EXPECTED,
        ));
    }
    let class = "# @req(R-1)\n    def test_add(self):\n        assert add(1, 2) == 3\n";
    for head in [
        "@pytest.mark.xfail\nclass TestAdd:\n    ",
        "class TestAdd:\n    pytestmark = pytest.mark.xfail\n    ",
        "class TestAdd:\n    pytestmark = [pytest.mark.xfail]\n    ",
    ] {
        cases.push((
            file,
            format!("{calc}{head}{class}"),
            "pytest",
            xfailed(),
            "not_tested",
            EXPECTED,
        ));
    }
    let marked = one("@pytest.mark.xfail");
    // Quieter still, both ways, or without any count.
    cases.push((
        file,
        marked.clone(),
        "pytest",
        "x                 [100%]\n".into(),
        "not_tested",
        EXPECTED,
    ));
    cases.push((
        file,
        marked.clone(),
        "pytest",
        ".                 [100%]\n".into(),
        "verified",
        "",
    ));
    cases.push((
        file,
        marked.clone(),
        "pytest",
        String::new(),
        "inconclusive",
        "pytest -v",
    ));
    // Others passed although they were expected to fail: which is not said.
    cases.push((
        file,
        marked.clone(),
        "pytest",
        sum("1 xfailed, 1 xpassed"),
        "inconclusive",
        "pytest -v",
    ));
    // By name it is.
    let named = |how: &str| {
        format!(
            "test_calc.py::test_add {how} [100%]\n1 {} in 0.01s\n",
            if how == "XFAIL" { "xfailed" } else { "xpassed" }
        )
    };
    cases.push((
        file,
        marked.clone(),
        "pytest",
        named("XFAIL"),
        "not_tested",
        EXPECTED,
    ));
    cases.push((
        file,
        marked.clone(),
        "pytest",
        named("XPASS"),
        "verified",
        "",
    ));
    // Under a condition, it can be the one, or among others.
    let windows = one("@pytest.mark.xfail(sys.platform == \"win32\", reason=\"x\")");
    cases.push((
        file,
        windows.clone(),
        "pytest",
        xfailed(),
        "inconclusive",
        "pytest -v",
    ));
    cases.push((file, windows, "pytest", sum("2 passed"), "verified", ""));
    let below =
        format!("{calc}{TAGGED}    if sys.platform == \"win32\":\n        pytest.xfail(\"x\")\n");
    cases.push((
        file,
        below,
        "pytest",
        xfailed(),
        "inconclusive",
        "pytest -v",
    ));
    // A hook marks it, which the test does not show.
    cases.push((
        file,
        format!("{calc}{TAGGED}"),
        "pytest",
        xfailed(),
        "inconclusive",
        "pytest -v",
    ));
    // Those that say nothing of the mapped test: another one, a row of its
    // table, a mark that is off.
    let other = "\n\n@pytest.mark.xfail\ndef test_other():\n    assert add(1, 2) == 4\n";
    cases.push((
        file,
        format!("{calc}{TAGGED}{other}"),
        "pytest",
        xfailed(),
        "verified",
        "",
    ));
    for head in [
        "@pytest.mark.parametrize(\"x\", [1, pytest.param(2, marks=pytest.mark.xfail)])",
        "@pytest.mark.xfail(False, reason=\"x\")\n@pytest.mark.x",
    ] {
        let text = format!("{}{other}", one(head));
        cases.push((file, text, "pytest", xfailed(), "verified", ""));
    }
    check_expected(&cases);
}

// O4: where a pass would fail the run, a green one says that the test failed.
// The results of these runners call it passed.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_test_that_had_to_fail_is_no_evidence() {
    let python = |head: &str| {
        format!(
            "import unittest\nfrom calc import add\n\n{head}    # @req(R-1)\n    def test_add(self):\n        self.assertEqual(add(1, 2), 3)\n"
        )
    };
    let quiet = "Ran 2 tests in 0.001s\n\nOK (expected failures=1)\n";
    let ok = "Ran 2 tests in 0.001s\n\nOK\n";
    let verbose = "test_add (test_calc.T.test_add) ... expected failure\n\nRan 1 test in 0.001s\n\nOK (expected failures=1)\n";
    let class = "class T(unittest.TestCase):\n";
    let expected = "    @unittest.expectedFailure\n";
    let mut cases: Vec<Expected<'_>> = vec![
        (
            "test_calc.py",
            python(&format!("{class}{expected}")),
            "python3",
            quiet.into(),
            "not_tested",
            EXPECTED,
        ),
        (
            "test_calc.py",
            python(&format!("{class}{expected}")),
            "python3",
            verbose.into(),
            "not_tested",
            EXPECTED,
        ),
        (
            "test_calc.py",
            python(&format!("@unittest.expectedFailure\n{class}")),
            "python3",
            quiet.into(),
            "not_tested",
            EXPECTED,
        ),
        (
            "test_calc.py",
            python(&format!(
                "from unittest import expectedFailure\n{class}    @expectedFailure\n"
            )),
            "python3",
            quiet.into(),
            "not_tested",
            EXPECTED,
        ),
        // Marked in another way: the runner says it.
        (
            "test_calc.py",
            python(class),
            "python3",
            verbose.into(),
            "not_tested",
            EXPECTED,
        ),
        (
            "test_calc.py",
            python(class),
            "python3",
            ok.into(),
            "verified",
            "",
        ),
    ];
    let js = |head: &str, call: &str, tail: &str| {
        format!(
            "import {{ add }} from './add';\n{head}\n// @req(R-1)\n{call}\n  expect(add(1, 2)).toBe(3);\n}});\n{tail}"
        )
    };
    let jest = " ✓ adds (1 ms)\n\nTests:       1 passed, 1 total\n";
    for (head, call, tail, status) in [
        ("", "test.failing('adds', () => {", "", "not_tested"),
        ("", "it.failing('adds', async () => {", "", "not_tested"),
        (
            "",
            "test.concurrent.failing('adds', async () => {",
            "",
            "not_tested",
        ),
        (
            "",
            "it.failing.each([[1]])('adds', () => {",
            "",
            "not_tested",
        ),
        ("", "test.fails('adds', () => {", "", "not_tested"),
        (
            "",
            "test('adds', { fails: true }, () => {",
            "",
            "not_tested",
        ),
        (
            "",
            "test.fail('adds', async ({ page }) => {",
            "",
            "not_tested",
        ),
        (
            "",
            "test('adds', async ({ page }) => {\n  test.fail();",
            "",
            "not_tested",
        ),
        (
            "",
            "test('adds', async ({ page }, testInfo) => {\n  testInfo.fail();",
            "",
            "not_tested",
        ),
        (
            "",
            "test('adds', async ({ page }, info) => {\n  info.fail();",
            "",
            "not_tested",
        ),
        (
            "",
            "test('adds', async () => {\n  test.info().fail();",
            "",
            "not_tested",
        ),
        (
            "",
            "test('adds', async () => {\n  const about = test.info();\n  about.fail(true, 'a bug');",
            "",
            "not_tested",
        ),
        ("test.fail();", "test('adds', () => {", "", "not_tested"),
        (
            "test.describe('s', () => {\ntest.fail();",
            "test('adds', () => {",
            "});\n",
            "not_tested",
        ),
        (
            "describe('s', { fails: true }, () => {",
            "test('adds', () => {",
            "});\n",
            "not_tested",
        ),
        // It may be another's, a condition, or no mark at all.
        (
            "",
            "test('adds', () => {",
            "test.failing('other', () => { expect(add(1, 2)).toBe(4); });\n",
            "verified",
        ),
        (
            "test.describe('s', () => {\ntest.fail();\n});",
            "test('adds', () => {",
            "",
            "verified",
        ),
        ("", "test('adds', { fails: false }, () => {", "", "verified"),
        // `done.fail()` of Jasmine makes it fail, and so does any other.
        (
            "",
            "test('adds', (done) => {\n  if (!add) done.fail();",
            "",
            "verified",
        ),
        (
            "",
            "test('adds', (t, info) => {\n  if (!add) t.fail('none');",
            "",
            "verified",
        ),
        (
            "",
            "test('adds', async ({ browserName }) => {\n  test.fail(browserName === 'webkit', 'x');",
            "",
            "verified",
        ),
        (
            "",
            "test('adds', () => {\n  if (!add) expect.fail('none');",
            "",
            "verified",
        ),
    ] {
        cases.push((
            "add.test.js",
            js(head, call, tail),
            "jest",
            jest.into(),
            status,
            if status == "verified" { "" } else { EXPECTED },
        ));
    }
    let junit = |mark: &str| {
        format!(
            "import org.junit.jupiter.api.Test;\n\nclass AddTest {{\n    // @req(R-1)\n    @Test\n{mark}    void adds() {{\n        assertEquals(3, Calc.add(1, 2));\n    }}\n}}\n"
        )
    };
    let surefire = "[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 1\n";
    cases.push((
        "src/test/java/AddTest.java",
        junit("    @ExpectedToFail(\"x\")\n"),
        "mvn",
        surefire.into(),
        "not_tested",
        EXPECTED,
    ));
    cases.push((
        "src/test/java/AddTest.java",
        junit(""),
        "mvn",
        surefire.into(),
        "verified",
        "",
    ));
    // Rust's says that a panic is what is wanted.
    let rust = "use calc::add;\n\n// @req(R-1)\n#[test]\n#[should_panic]\nfn adds() {\n    assert_eq!(add(1, 2), 4);\n}\n";
    let cargo = "running 1 test\ntest adds - should panic ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
    cases.push((
        "tests/add.rs",
        rust.into(),
        "cargo",
        cargo.into(),
        "verified",
        "",
    ));
    check_expected(&cases);
}

// The review of O4: a hook of Playwright marks the tests that it runs before,
// and Node ignored `expectFailure` up to version 22: what it prints tells.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn who_reads_a_mark_tells_what_it_did() {
    let js = |head: &str, given: &str| {
        format!(
            "import {{ add }} from './add';\n{head}\n// @req(R-1)\ntest('adds', {given}() => {{\n  expect(add(1, 2)).toBe(3);\n}});\n"
        )
    };
    let spec = |mark: &str| {
        format!("✔ adds (1.2ms){mark}\n✔ other (0.1ms)\nℹ tests 2\nℹ pass 2\nℹ fail 0\n")
    };
    let tap = |mark: &str| format!("TAP version 13\nok 1 - adds{mark}\n1..1\n# pass 1\n# fail 0\n");
    let mark = "{ expectFailure: 'a bug' }, ";
    let maybe = "{ expectFailure: process.platform === 'win32' }, ";
    let hook = "test.beforeEach(({}, info) => { if (info.title === 'adds') info.fail(); });";
    let other = "test.beforeEach(({}, info) => { console.log(info.title); });";
    let condition = "by a mark under a condition";
    let mut cases: Vec<Expected<'_>> = Vec::new();
    for (test, output, status, needle) in [
        (
            js("", mark),
            spec(" # EXPECTED FAILURE"),
            "not_tested",
            EXPECTED,
        ),
        (
            js("", mark),
            tap(" # EXPECTED FAILURE a bug"),
            "not_tested",
            EXPECTED,
        ),
        (
            js("", maybe),
            spec(" # EXPECTED FAILURE"),
            "not_tested",
            EXPECTED,
        ),
        // Node 22: the test passed.
        (js("", mark), spec(""), "verified", ""),
        (js("", mark), tap(""), "verified", ""),
        (js("", maybe), spec(""), "verified", ""),
        // No name, and no version.
        (
            js("", mark),
            "..\n# pass 2\n".into(),
            "inconclusive",
            "does not tell",
        ),
        (
            js(hook, ""),
            "Running 1 test using 1 worker\n\n  1 passed (1.2s)\n".into(),
            "verified",
            condition,
        ),
        // The name of one test is not that of another.
        (
            js(
                "test('z', async ({}, info) => { info.setTimeout(9); });",
                "",
            )
            .replace(
                "  expect",
                "  const info = { fail() {} };\n  info.fail();\n  expect",
            ),
            "Running 2 tests using 1 worker\n\n  2 passed (1.2s)\n".into(),
            "verified",
            "",
        ),
        (
            js("test('z', async ({}, info) => { info.fail(); });", "").replace(
                "() => {\n  expect",
                "({}, info) => {\n  info.fail();\n  expect",
            ),
            "Running 2 tests using 1 worker\n\n  2 passed (1.2s)\n".into(),
            "not_tested",
            EXPECTED,
        ),
        (
            js("", "").replace(
                "  expect",
                "  const i = test.info();\n  i.fail();\n  expect",
            ),
            "Running 1 test using 1 worker\n\n  1 passed (1.2s)\n".into(),
            "not_tested",
            EXPECTED,
        ),
        (
            js(other, ""),
            "Running 1 test using 1 worker\n\n  1 passed (1.2s)\n".into(),
            "verified",
            "",
        ),
    ] {
        cases.push(("add.test.js", test, "node", output, status, needle));
    }
    check_expected(&cases);
}

// The review of O4: a bare `OK` counted as a sum of unittest without any
// expected failure, and hid the points of a quiet pytest. And the rows of a
// table were taken for tests, so that a test that passed was doubted.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn the_counts_of_several_runs_are_kept_apart() {
    let calc = "import pytest, sys, unittest\nfrom calc import add\n\n";
    let marked = format!("{calc}@pytest.mark.xfail\n{TAGGED}");
    let points = "x.                      [100%]\n";
    let beside = "----------\nRan 1 test in 0.000s\n\nOK\n";
    let sum = |s: &str| format!("..                      [100%]\n{s} in 0.01s\n");
    let windows =
        format!("{calc}@pytest.mark.xfail(sys.platform == \"win32\", reason=\"x\")\n{TAGGED}");
    let table = "\n\n@pytest.mark.parametrize(\"a\", [pytest.param(1, marks=pytest.mark.xfail), pytest.param(2, marks=pytest.mark.xfail), 3])\ndef test_t(a):\n    assert add(a, 0) == 3\n";
    let whole = "\n\n@pytest.mark.xfail\n@pytest.mark.parametrize(\"a\", [1, 2])\ndef test_t(a):\n    assert add(a, 0) == 3\n";
    let other = "\n\n@pytest.mark.xfail(sys.platform == \"win32\")\ndef test_t():\n    assert add(1, 0) == 1\n";
    let condition = "by a mark under a condition";
    let file = "test_calc.py";
    let cases: Vec<Expected<'_>> = [
        (
            marked.clone(),
            format!("{points}OK\n"),
            "not_tested",
            EXPECTED,
        ),
        (
            marked.clone(),
            format!("{points}{beside}"),
            "not_tested",
            EXPECTED,
        ),
        (
            marked.clone(),
            format!("{beside}{points}"),
            "not_tested",
            EXPECTED,
        ),
        // Two runs, of which one prints a sum.
        (
            marked.clone(),
            format!("{points}{}", sum("2 passed")),
            "not_tested",
            EXPECTED,
        ),
        (
            marked.clone(),
            format!("{}{points}", sum("2 passed")),
            "not_tested",
            EXPECTED,
        ),
        (
            marked.clone(),
            format!("..   [100%]\n{}", sum("2 passed")),
            "verified",
            "",
        ),
        (
            marked.clone(),
            format!("..   [100%]\n{beside}"),
            "verified",
            "",
        ),
        (marked, "OK\n".into(), "inconclusive", "pytest -v"),
        (
            format!("{windows}{table}"),
            sum("2 passed, 2 xfailed"),
            "verified",
            condition,
        ),
        (
            format!("{windows}{whole}"),
            sum("1 passed, 2 xfailed"),
            "verified",
            condition,
        ),
        // Both of two.
        (
            format!("{windows}{other}"),
            sum("2 xfailed"),
            "inconclusive",
            "pytest -v",
        ),
        (
            format!("{windows}{other}"),
            sum("1 passed, 1 xfailed"),
            "verified",
            condition,
        ),
    ]
    .into_iter()
    .map(|(test, output, status, needle)| (file, test, "pytest", output, status, needle))
    .collect();
    check_expected(&cases);
}

// The second review: `-ra` lists the tests that did not just pass. That was
// taken for the list of all, so that a test that passed had "never run".
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_summary_names_its_own_tests_and_no_others() {
    let calc = "import pytest, sys\nfrom calc import add\n\n";
    let after = "\n\n@pytest.mark.xfail\ndef test_x():\n    assert add(1, 2) == 4\n";
    let table = "\n\n@pytest.mark.xfail\n@pytest.mark.parametrize(\"a\", [\"b - c\", 2])\ndef test_t(a):\n    assert add(1, 2) == 4\n";
    let plain = format!("{calc}{TAGGED}{after}");
    let marked = format!("{calc}@pytest.mark.xfail\n{TAGGED}{after}");
    let maybe =
        format!("{calc}@pytest.mark.xfail(sys.version_info > (3,), reason=\"x\")\n{TAGGED}{after}");
    let hooked = format!("{calc}{TAGGED}{table}");
    let ra = |lines: &str, sum: &str| {
        format!("..                      [100%]\n==== short test summary info ====\n{lines}{sum}")
    };
    let (x, own) = (
        "XFAIL test_calc.py::test_x - a - b\n",
        "XFAIL test_calc.py::test_add\n",
    );
    let rows = "XFAIL test_calc.py::test_t[b - c]\nXFAIL test_calc.py::test_t[2] - why\n";
    let silent = "exit code is the only runtime evidence";
    let hook = "by a hook";
    let cases: Vec<Expected<'_>> = [
        // Without a list of all, as with `-q` alone.
        (
            &plain,
            ra(x, "1 passed, 1 xfailed in 0.02s\n"),
            "verified",
            silent,
        ),
        (
            &plain,
            ra(x, "== 1 passed, 1 xfailed in 0.02s ==\n"),
            "verified",
            silent,
        ),
        (&plain, ra(x, ""), "verified", silent),
        (
            &hooked,
            ra(rows, "1 passed, 2 xfailed in 0.02s\n"),
            "verified",
            silent,
        ),
        (
            &plain,
            ra(
                "XPASS test_calc.py::test_x\n",
                "1 passed, 1 xpassed in 0.02s\n",
            ),
            "verified",
            silent,
        ),
        // All that ran are named, and this one is not among them.
        (
            &plain,
            ra(x, "1 xfailed in 0.02s\n"),
            "not_tested",
            "never observed",
        ),
        (
            &plain,
            format!(
                "test_calc.py::test_x XFAIL [100%]\n{}",
                ra(x, "1 passed, 1 xfailed in 0.02s\n")
            ),
            "not_tested",
            "never observed",
        ),
        (
            &plain,
            ra(
                &format!("PASSED test_calc.py::test_o\n{x}"),
                "2 passed, 1 xfailed in 0.02s\n",
            ),
            "not_tested",
            "never observed",
        ),
        // It is among those that failed as expected.
        (
            &marked,
            ra(&format!("{own}{x}"), "1 passed, 2 xfailed in 0.02s\n"),
            "not_tested",
            EXPECTED,
        ),
        (
            &maybe,
            ra(&format!("{own}{x}"), "1 passed, 2 xfailed in 0.02s\n"),
            "not_tested",
            EXPECTED,
        ),
        (
            &plain,
            ra(&format!("{own}{x}"), "1 passed, 2 xfailed in 0.02s\n"),
            "inconclusive",
            "pytest -v",
        ),
        // It is not, and others are not named.
        (
            &marked,
            ra(x, "1 passed, 1 xfailed, 1 xpassed in 0.02s\n"),
            "verified",
            silent,
        ),
        (
            &maybe,
            ra(x, "2 passed, 2 xfailed in 0.02s\n"),
            "verified",
            hook,
        ),
        // A hook can have marked it, beside a table too.
        (
            &hooked,
            "x.x   [100%]\n1 passed, 3 xfailed in 0.02s\n".into(),
            "verified",
            hook,
        ),
    ]
    .into_iter()
    .map(|(test, output, status, needle)| {
        (
            "test_calc.py",
            test.clone(),
            "pytest",
            output,
            status,
            needle,
        )
    })
    .collect();
    check_expected(&cases);
}

// The marks are read in one walk over a file, however deep it is.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_file_full_of_marks_is_read_in_time() {
    let time = |n: usize| {
        let mut text = String::from("import pytest\nfrom calc import add\n\n");
        for i in 0..n {
            text.push_str(&format!(
                "@pytest.mark.xfail\nclass TestA{i}:\n    pytestmark = [pytest.mark.xfail]\n    def test_a(self):\n        if add:\n            pytest.xfail('x')\n        assert add(1, 2) == 3\n"
            ));
        }
        let d = project("test_calc.py", &text, "pytest", "1 xfailed in 0.1s\n");
        let start = std::time::Instant::now();
        d.verify(&[]);
        start.elapsed().as_secs_f64()
    };
    let (small, large) = (time(300), time(3000));
    // Ten times as much. The machine may be busy.
    assert!(large < 40.0 * small.max(0.25), "{small} {large}");
}

// E2: a test command read the standard input of CodeProof, so in `codeproof
// api` and `mcp` it took the next requests, and it waited for a terminal.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_command_has_nothing_to_read() {
    use std::io::Write;
    // An end at once, not a descriptor that is closed: `read` fails, and a
    // file that is opened does not take its number.
    let sh = "if read -r x; then echo \"got $x\" > got; exit 1; fi\ntest -e /dev/fd/0 || exit 1\necho '1 passed in 0.01s'\n";
    let d = Dir::new(&[("t.sh", sh)]);
    d.write(
        "codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"sh t.sh\"\n\n[[requirements]]\nid = \"R-1\"\ntitle = \"x\"\n\n[[contracts]]\nname = \"c\"\nrequirement_id = \"R-1\"\nkind = \"cli\"\ncommand = \"sh t.sh\"\n",
    );
    let mut child = d
        .command(&["verify", ".", "--format", "json", "--run-contracts"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Kept open: what waited for it would wait for ever.
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(b"secret\nsecret\nsecret\n");
    let o = child.wait_with_output().unwrap();
    let report: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(report["test_run"]["passed"], true, "{report}");
    assert_eq!(
        report["contract_results"][0]["outcome"], "passed",
        "{report}"
    );
    assert!(!d.path("got").exists());
    drop(stdin);
}

// E4: a report that was put aside is put back where it was. A repository that
// has such a file, and a link in the place of the directory, chose where.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn what_was_put_aside_goes_back_into_the_project_alone() {
    use codeproof::paths::SavedFile;
    use std::os::unix::fs::symlink;
    let fresh = |files: &[(&str, &str)]| {
        let d = Dir::new(files);
        std::fs::create_dir_all(d.dir.path().join("outside")).unwrap();
        d
    };
    let rel = Path::new("cov/lcov.info");
    let aside = ".codeproof/aside/cov/lcov.info";
    let outside_is_empty = |d: &Dir| {
        let mut left = std::fs::read_dir(d.dir.path().join("outside")).unwrap();
        assert!(left.next().is_none());
    };
    // The control: what a run that was killed left goes back.
    let d = fresh(&[(aside, "old")]);
    for s in SavedFile::left(&d.path(""), rel) {
        s.restore();
    }
    assert_eq!(
        std::fs::read_to_string(d.path("cov/lcov.info")).unwrap(),
        "old"
    );
    // Below a root that is reached through a link, too.
    let d = fresh(&[(aside, "old")]);
    let link = d.dir.path().join("link");
    symlink(d.path(""), &link).unwrap();
    for s in SavedFile::left(&link, rel) {
        s.restore();
    }
    assert!(d.path("cov/lcov.info").is_file());
    // The report can be a link itself.
    let d = fresh(&[("real.info", "new"), ("cov/x", "")]);
    symlink("../real.info", d.path("cov/lcov.info")).unwrap();
    let s = SavedFile::take(&d.path(""), &d.path("cov/lcov.info"))
        .unwrap()
        .unwrap();
    assert!(d.path("cov/lcov.info").symlink_metadata().is_err());
    s.restore();
    assert_eq!(
        std::fs::read_link(d.path("cov/lcov.info")).unwrap(),
        Path::new("../real.info")
    );

    // A directory on the way that is a link, whichever of them.
    for (at, file) in [("cov", "cov/lcov.info"), ("a", "a/b/lcov.info")] {
        let d = fresh(&[(&format!(".codeproof/aside/{file}"), "planted")]);
        symlink("../outside", d.path(at)).unwrap();
        for s in SavedFile::left(&d.path(""), Path::new(file)) {
            s.restore();
        }
        outside_is_empty(&d);
    }
    let d = fresh(&[]);
    std::fs::write(d.dir.path().join("outside/lcov.info"), "x").unwrap();
    symlink("../outside", d.path("cov")).unwrap();
    assert!(SavedFile::take(&d.path(""), &d.path("cov/lcov.info")).is_err());
    assert!(d.dir.path().join("outside/lcov.info").is_file());
    // One that the command puts there while the report is aside.
    let d = fresh(&[("cov/lcov.info", "old")]);
    let s = SavedFile::take(&d.path(""), &d.path("cov/lcov.info"))
        .unwrap()
        .unwrap();
    std::fs::remove_dir(d.path("cov")).unwrap();
    symlink("../outside", d.path("cov")).unwrap();
    s.restore();
    outside_is_empty(&d);
    assert!(d.path(aside).is_file());
    // And what git tracks there was never put aside.
    let d = fresh(&[(aside, "planted")]);
    d.git(&["init", "-q"]);
    assert_eq!(SavedFile::left(&d.path(""), rel).len(), 1);
    d.commit();
    assert!(SavedFile::left(&d.path(""), rel).is_empty());
}

/// What the Buildkite hook compares with, in a clone of `d`.
#[cfg(unix)]
fn hook(d: &Dir, co: &Path, base: &str) -> (i32, String) {
    let hooks = "integrations/buildkite/hooks/command";
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(hooks)).unwrap();
    d.write(&format!("../plugin/{hooks}"), &text);
    d.write(
        "../plugin/scripts/install.sh",
        "#!/bin/sh\nprintf '#!/bin/sh\\necho \"ran $*\"\\n' > \"$CODEPROOF_INSTALL_DIR/codeproof\"\nchmod 755 \"$CODEPROOF_INSTALL_DIR/codeproof\"\n",
    );
    let mut c = Command::new("bash");
    c.arg(d.dir.path().join("plugin").join(hooks))
        .current_dir(co);
    for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("BUILDKITE")) {
        c.env_remove(k);
    }
    let o = c
        .env("BUILDKITE_PLUGIN_CODEPROOF_BASE", base)
        .output()
        .unwrap();
    let text = [o.stdout, o.stderr].concat();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

// E5: `base: origin/main` was the tag `origin/main` of the server, if there
// was one: whoever could push a tag chose what a change is compared with.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_remote_branch_as_the_base_of_a_buildkite_step_is_no_tag() {
    let d = Dir::new(&[("a", "1")]);
    d.git(&["init", "-q", "-b", "main"]);
    let base = d.commit();
    d.git(&["checkout", "-qb", "pr"]);
    let head = d.commit();
    let url = format!("file://{}", d.path("").display());
    let url = url.trim_end_matches('/').to_string();
    git_in(
        d.dir.path(),
        &["clone", "-q", "--no-tags", "-b", "pr", &url, "co"],
    );
    let co = d.dir.path().join("co");
    let compares = |name: &str, with: &str| {
        let (code, out) = hook(&d, &co, name);
        assert!(
            code == 0 && out.contains(&format!("--diff {with} ")),
            "{name}: {code} {out}"
        );
    };
    let refuses = |name: &str, why: &str| {
        let (code, out) = hook(&d, &co, name);
        assert!(
            code == 2 && out.contains(why) && !out.contains("ran "),
            "{name}: {code} {out}"
        );
    };
    compares("origin/main", &base);
    for tag in [
        "origin/main",
        "origin/gone",
        "heads/main",
        "remotes/origin/main",
        "v1.2",
        "team/v1",
    ] {
        d.git(&["tag", tag, &head]);
    }
    compares("origin/main", &base);
    refuses("origin/gone", "commit id");
    refuses("heads/main", "commit id");
    refuses("remotes/origin/main", "commit id");
    // Of another remote, the hook knows no more than its name.
    d.git(&["tag", "upstream/main", &head]);
    compares("upstream/main", &head);
    git_in(&co, &["remote", "add", "upstream", &url]);
    refuses("upstream/main", "commit id");
    // Tags that say so, and branches that are called like this.
    compares("v1.2", &head);
    compares("team/v1", &head);
    compares("refs/tags/origin/main", &head);
    d.git(&["branch", "origin/x", &base]);
    compares("origin/x", &base);
    d.git(&["branch", "x", &base]);
    compares("origin/x", &base);
    d.git(&["branch", "-f", "x", &head]);
    refuses("origin/x", "two branches");
    // The remote's own name, which git takes for `origin/HEAD`.
    for tag in ["origin/main", "origin/gone"] {
        d.git(&["tag", "-d", tag]);
    }
    d.git(&["tag", "origin", &head]);
    refuses("origin", "commit id");
    // Offline, what the clone has of it.
    git_in(&co, &["remote", "set-url", "origin", "file:///nowhere"]);
    compares("origin/main", &base);
}

// E6: a tag such as `2026` was refused once a commit began with it, which in
// a repository of some size one always does.
// @req(CP-76)
#[test]
fn a_short_name_is_the_tag_and_no_commit_id() {
    let d = Dir::new(&[("a", "1")]);
    d.git(&["init", "-q", "-b", "main"]);
    let base = d.commit();
    std::fs::write(d.path("a"), "2").unwrap();
    let head = d.commit();
    let means = |name: &str| resolve_commit(&d.path(""), name).map_err(|e| format!("{e:#}"));
    for n in [4, 5, 6] {
        let tag = &base[..n];
        d.git(&["tag", tag, &head]);
        assert_eq!(means(tag).as_deref(), Ok(&head[..]), "{tag}");
        d.git(&["tag", "-d", tag]);
        // Without the tag it is the id.
        assert_eq!(means(tag).as_deref(), Ok(&base[..]), "{tag}");
    }
    // From here on git writes ids like this. A commit begins with it, so which
    // is meant is not known, also where it has no letter or no digit.
    for n in [7, 8, 12, 39] {
        let tag = &base[..n];
        d.git(&["tag", tag, &head]);
        let refused = means(tag).unwrap_err();
        assert!(refused.contains("abbreviated"), "{tag}: {refused}");
        d.git(&["tag", "-d", tag]);
    }
    for tag in ["2026", "20261224", "v1.2"] {
        d.git(&["tag", tag, &head]);
        assert_eq!(means(tag).as_deref(), Ok(&head[..]), "{tag}");
    }
}

// E8: findings in the code of a requirement count by its `files`. Once these
// matched nothing, because a file had been renamed, a failure was a pass.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_requirement_whose_files_are_gone_is_not_verified() {
    let ran = "test_calc.py::test_add PASSED [100%]\n1 passed in 0.01s\n";
    for (files, status, needle) in [
        ("", "verified", ""),
        ("files = [\"calc.py\"]\n", "verified", ""),
        ("files = [\"*.py\"]\n", "verified", ""),
        ("files = [\"./sql/\"]\n", "verified", ""),
        ("files = [\"sql/schema.sql\"]\n", "verified", ""),
        // What a build made, and git ignores.
        ("files = [\"gen/out.py\"]\n", "verified", ""),
        ("files = [\"gen\"]\n", "verified", ""),
        ("files = [\"gen/*.py\"]\n", "verified", ""),
        ("files = [\"./gen/**\"]\n", "verified", ""),
        ("files = [\"**/out.py\"]\n", "verified", ""),
        ("files = [\"{calc,old}.py\"]\n", "verified", ""),
        ("files = [\"[c]alc.py\"]\n", "verified", ""),
        ("files = [\"gen/{out,in}.py\"]\n", "verified", ""),
        ("files = [\"{sql,src}\"]\n", "verified", ""),
        // All of the project.
        ("files = [\".\"]\n", "verified", ""),
        ("files = [\"./\"]\n", "verified", ""),
        ("files = [\"\"]\n", "inconclusive", "``"),
        (
            "files = [\"{old,new}.py\"]\n",
            "inconclusive",
            "`{old,new}.py`",
        ),
        ("files = [\"gen/*.sql\"]\n", "inconclusive", "`gen/*.sql`"),
        ("files = [\".git/**\"]\n", "inconclusive", "`.git/**`"),
        (
            "files = [\"calc.py\", \"old.py\"]\n",
            "verified",
            "matches `old.py`",
        ),
        ("files = [\"old.py\"]\n", "inconclusive", "`old.py`"),
        (
            "files = [\"src/**/*.py\", \"old.py\"]\n",
            "inconclusive",
            "`src/**/*.py`, `old.py`",
        ),
        ("files = [\"../plugin\"]\n", "inconclusive", "`../plugin`"),
    ] {
        let d = project("test_calc.py", TAGGED, "pytest", ran);
        d.write("sql/schema.sql", "create table a (b int);\n");
        d.git(&["init", "-q"]);
        d.write(".gitignore", "gen/\n");
        d.write("gen/out.py", "x = 1\n");
        d.write("../plugin/a", "");
        let config = std::fs::read_to_string(d.path("codeproof.toml")).unwrap();
        d.write("codeproof.toml", &format!("{config}{files}"));
        let (got, why) = d.requirement();
        assert!(
            got == status && why.contains(needle),
            "{files}: {got} {why}"
        );
        assert_eq!(
            why.contains("matches"),
            !needle.is_empty(),
            "{files}: {why}"
        );
    }
    // The rename itself: found under the one name, not lost under the other.
    let d = project("test_calc.py", TAGGED, "pytest", ran);
    let config = std::fs::read_to_string(d.path("codeproof.toml")).unwrap();
    d.write(
        "codeproof.toml",
        &format!("{config}files = [\"calc.py\"]\n"),
    );
    d.write("calc.py", "def add(a, b):\n    raise NotImplementedError\n");
    assert_eq!(d.requirement().0, "failed");
    std::fs::rename(d.path("calc.py"), d.path("sums.py")).unwrap();
    assert_eq!(d.requirement().0, "inconclusive");
}

// The same rules hold for each member of a workspace, whose patterns start in
// its own directory.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn the_members_of_a_workspace_are_judged_alike() {
    let ran = "test_calc.py::test_add PASSED [100%]\n1 passed in 0.01s\n";
    let d = Dir::new(&[(
        "codeproof.toml",
        "[project]\nname = \"w\"\n\n[workspace]\nmembers = [\"good\", \"gone\", \"lists\", \"fails\"]\n",
    )]);
    for (member, files, ini, output) in [
        ("good", "calc.py", "", ran),
        ("gone", "good/calc.py", "", ran),
        ("lists", "calc.py", "[pytest]\naddopts = --co\n", ""),
        (
            "fails",
            "calc.py",
            "",
            "test_calc.py::test_add XFAIL [100%]\n1 xfailed in 0.01s\n",
        ),
    ] {
        let one = project("test_calc.py", TAGGED, "pytest", output);
        one.write("pytest.ini", ini);
        for file in [
            "calc.py",
            "test_calc.py",
            "output",
            "bin/pytest",
            "pytest.ini",
        ] {
            let text = std::fs::read_to_string(one.path(file)).unwrap();
            d.write(&format!("{member}/{file}"), &text);
        }
        let config = std::fs::read_to_string(one.path("codeproof.toml")).unwrap();
        d.write(
            &format!("{member}/codeproof.toml"),
            &format!("{config}files = [\"{files}\"]\n"),
        );
    }
    let report = d.verify(&[]);
    let got: Vec<(&str, &str)> = report["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["member"].as_str().unwrap(),
                m["verdict"].as_str().unwrap(),
            )
        })
        .collect();
    let inconclusive = |m| (m, "inconclusive");
    assert_eq!(got[0], ("good", "pass"), "{report}");
    assert_eq!(got[1..3], ["gone", "lists"].map(inconclusive), "{report}");
    assert_ne!(got[3].1, "pass", "{report}");
}

// T8: a contract that expects nothing, or something that its kind does not
// look at, passed whatever came back, and confirmed the requirement.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_contract_that_checks_nothing_does_not_pass() {
    let sqlite = "kind = \"sqlite\"\ndb_path = \"a.db\"\nquery = \"select 1;\"\n";
    let cli = "kind = \"cli\"\ncommand = \"echo ok\"\n";
    let http = "kind = \"http\"\npath = \"/\"\n";
    let table = "[contracts.expect_json_fields]\na = 1\n";
    let empty = "kind = \"sqlite\"\ndb_path = \"a.db\"\nquery = \"select 1 where 0;\"\n";
    for (kind, expects, says) in [
        (sqlite, "", "add `expect_row_count`"),
        (
            sqlite,
            "expect_stdout_contains = \"x\"\n",
            "`expect_stdout_contains` is for contracts of kind `cli`",
        ),
        (
            sqlite,
            "expect_row_count = 1\nexpected_exit_code = 0\n",
            "`expected_exit_code`",
        ),
        (
            sqlite,
            "expect_row_count = 1\nexpected_status = 404\n",
            "`expected_status`",
        ),
        (
            cli,
            "expect_row_count = 1\n",
            "`expect_row_count` is for contracts of kind `sqlite`",
        ),
        (
            cli,
            "expect_body_contains = \"x\"\n",
            "`expect_body_contains`",
        ),
        (cli, "expected_status = 500\n", "`expected_status`"),
        // The one that stands for none.
        (cli, "expected_status = 200\n", "`expected_status`"),
        (
            sqlite,
            "expect_row_count = 1\nexpected_status = 200\n",
            "`expected_status`",
        ),
        (http, "expected_status = 200\n", "127.0.0.1"),
        (
            http,
            "expect_stdout_contains = \"x\"\n",
            "`expect_stdout_contains`",
        ),
        (http, "expected_exit_code = 0\n", "`expected_exit_code`"),
        (http, "expect_row_count = 0\n", "`expect_row_count`"),
        (sqlite, "expect_row_count = 0\n", "Expected 0 row(s), got 1"),
        (sqlite, "expect_row_count = 1\n", "passed"),
        (sqlite, table, "passed"),
        // That there is none is an expectation.
        (empty, "expect_row_count = 0\n", "passed"),
        (empty, table, "at least 1 row"),
        // The status is one, but there is no server.
        (http, "", "127.0.0.1"),
        (cli, "", "passed"),
        (cli, "expected_exit_code = 0\n", "passed"),
        (cli, "expect_stdout_contains = \"ok\"\n", "passed"),
    ] {
        let d = project(
            "test_calc.py",
            TAGGED,
            "pytest",
            "test_calc.py::test_add PASSED [100%]\n1 passed in 0.01s\n",
        );
        let config = std::fs::read_to_string(d.path("codeproof.toml")).unwrap();
        d.write(
            "codeproof.toml",
            &format!("{config}\n[contract_config]\nbase_url = \"http://127.0.0.1:9\"\n\n[[contracts]]\nname = \"c\"\nrequirement_id = \"R-1\"\n{kind}{expects}"),
        );
        // None is needed here.
        d.write("a.db", "");
        d.write(
            "tools/sqlite3",
            "#!/bin/sh\ncase \"$*\" in *where*) ;; *) echo '[{\"a\":1}]' ;; esac\n",
        );
        let path = format!(
            "{}:{}",
            d.path("tools").display(),
            std::env::var("PATH").unwrap()
        );
        let o = d
            .command(&["verify", ".", "--format", "json", "--run-contracts"])
            .env("PATH", path)
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&o.stdout).unwrap();
        let c = &report["contract_results"][0];
        let passes = says == "passed";
        assert_eq!(c["outcome"] == "passed", passes, "{kind}{expects}: {c}");
        let refused = c["message"].as_str().unwrap().contains("contracts of kind")
            || c["message"].as_str().unwrap().contains("says nothing");
        assert_eq!(refused, says.contains('`'), "{kind}{expects}: {c}");
        if !passes {
            assert!(c.to_string().contains(says), "{kind}{expects}: {c}");
        }
        let status = if passes { "verified" } else { "failed" };
        assert_eq!(report["requirements"][0]["status"], status, "{c}");
        if passes {
            assert_eq!(report["requirements"][0]["evidence_level"], "confirmed");
        }
    }
}

// The review of the joined release: a subtest failed as expected, and pytest
// calls its test `XPASS`. `-v`, `-q` and JUnit XML tell.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_subtest_that_failed_as_expected_is_no_evidence() {
    let head = "import pytest, unittest\nfrom calc import add\n\n";
    let mark = "@pytest.mark.xfail(reason=\"x\")\n";
    let body = "# @req(R-1)\ndef test_add(subtests):\n    with subtests.test(\"two\"):\n        assert add(1, 2) == 4\n";
    let marked = format!("{head}{mark}{body}");
    let class = "class T(unittest.TestCase):\n    # @req(R-1)\n    @pytest.mark.xfail\n    def test_add(self):\n        with self.subTest(\"two\"):\n            self.assertEqual(add(1, 2), 4)\n";
    let plain = format!("{head}{mark}{TAGGED}");
    let named = "test_calc.py::test_add SUBXFAIL[two] (x)   [100%]\ntest_calc.py::test_add XPASS (x)   [100%]\n==== 1 xfailed, 1 xpassed in 0.03s ====\n";
    // `self.subTest`: without the word.
    let of_class = "test_calc.py::T::test_add \ntest_calc.py::T::test_add XPASS   [100%]\n==== 1 xfailed, 1 xpassed in 0.03s ====\n";
    let summary = "X      [100%]\n==== short test summary info ====\nXPASS test_calc.py::test_add - x\n==== 1 xpassed in 0.03s ====\n";
    let points = "yX      [100%]\n1 xfailed, 1 xpassed in 0.02s\n";
    let needle = "a subtest in them can have failed as expected";
    let file = "test_calc.py";
    let cases: Vec<Expected<'_>> = [
        (marked.clone(), named, "not_tested", EXPECTED),
        (format!("{head}{class}"), of_class, "inconclusive", needle),
        (marked.clone(), summary, "inconclusive", needle),
        (
            marked.clone(),
            "1 xpassed in 0.03s\n",
            "inconclusive",
            needle,
        ),
        (marked.clone(), points, "inconclusive", "does not tell whether"),
        // `-v -o verbosity_subtests=0`: nothing shows that there is one.
        (
            marked.clone(),
            "test_calc.py::test_add XPASS (x)   [100%]\n1 xpassed in 0.03s\n",
            "inconclusive",
            needle,
        ),
        // The subtest passed, and has the line of its test.
        (
            marked.replace("== 4", "== 3"),
            "test_calc.py::test_add XPASS (x)   [100%]\ntest_calc.py::test_add XPASS (x)   [100%]\n2 xpassed in 0.03s\n",
            "verified",
            "",
        ),
        // No subtests, and a test with subtests that is not to fail.
        (plain, summary, "verified", ""),
        (
            format!("{head}{body}"),
            "test_calc.py::test_add PASSED [100%]\n1 passed in 0.01s\n",
            "verified",
            "",
        ),
    ]
    .into_iter()
    .map(|(test, output, status, needle)| {
        (file, test, "pytest", output.to_string(), status, needle)
    })
    .collect();
    check_expected(&cases);

    for (inside, status) in [
        (
            "<skipped type=\"pytest.xfail\" message=\"x\"/>",
            "not_tested",
        ),
        ("", "verified"),
    ] {
        let xml = format!(
            "<testsuites><testsuite name=\"pytest\" tests=\"1\"><testcase classname=\"test_calc\" name=\"test_add\" time=\"0.01\">{inside}</testcase></testsuite></testsuites>\n"
        );
        let d = project(file, &marked, "pytest", points);
        d.write("saved.xml", &xml);
        d.write("bin/pytest", "#!/bin/sh\ncat output\ncp saved.xml o.xml\n");
        let toml = std::fs::read_to_string(d.path("codeproof.toml")).unwrap();
        let toml = toml.replace("\n\n[[", "\nresults = [\"o.xml\"]\n\n[[");
        d.write("codeproof.toml", &toml);
        let (got, why) = d.requirement();
        assert_eq!(got, status, "{why}");
    }
}

// The second review: the subtests stand in another file, or a worker of
// pytest-xdist writes the lines. And a test that cannot reach a subtest is
// judged as before, though its file or its namesake has some.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_subtest_that_failed_as_expected_is_found_through_helpers() {
    let head = "import pytest, unittest\nfrom calc import add\n";
    let mark = "@pytest.mark.xfail(reason=\"x\")\n";
    let helper = "import unittest\n\nclass Base(unittest.TestCase):\n    def each(self, rows):\n        self.rows(rows)\n\n    def rows(self, rows):\n        for n in rows:\n            with self.subTest(n=n):\n                self.assertEqual(n, 1)\n";
    let fixture = "import pytest\n\n@pytest.fixture(name=\"part\")\ndef _part(subtests):\n    a = b = subtests\n    return b.test\n";
    let base = format!(
        "{head}from base import Base\n\nclass TestPay(Base):\n    # @req(R-1)\n    {mark}    def test_add(self):\n        self.assertEqual(add(1, 2), 3)\n        self.each([1, 2])\n"
    );
    let part = format!(
        "{head}\n# @req(R-1)\n{mark}def test_add(part):\n    assert add(1, 2) == 3\n    with part(\"two\"):\n        assert add(1, 2) == 4\n"
    );
    let own = format!(
        "{head}\n# @req(R-1)\n{mark}def test_add(subtests):\n    assert add(1, 2) == 3\n    with subtests.test(\"two\"):\n        assert add(1, 2) == 4\n"
    );
    let rows = format!(
        "{head}\n# @req(R-1)\n@pytest.mark.parametrize(\"n\", [1, pytest.param(2, marks=pytest.mark.xfail)])\ndef test_add(subtests, n):\n    with subtests.test(\"two\"):\n        assert add(n, 2) == 3\n"
    );
    let other = "\ndef test_sub(subtests):\n    with subtests.test(\"a\"):\n        assert add(1, 1) == 2\n";
    let alone = format!("{head}\n{mark}{TAGGED}{other}");
    let twin = format!(
        "{head}\nclass TestA:\n    {mark}    def test_add(self):\n        assert add(1, 2) == 3\n\nclass TestB:\n    # @req(R-1)\n    def test_add(self, subtests):\n        with subtests.test(\"a\"):\n            assert add(1, 2) == 3\n"
    );
    let end = "==== 1 xfailed, 1 xpassed in 0.03s ====\n";
    let unclear = "a subtest in them can have failed as expected";
    let maybe = "may have failed as expected";
    let cases = [
        (
            &base,
            format!("test_calc.py::TestPay::test_add XPASS (x) [100%]\n{end}"),
            "inconclusive",
            unclear,
        ),
        (
            &part,
            format!("test_calc.py::test_add XPASS (x) [100%]\n{end}"),
            "inconclusive",
            unclear,
        ),
        // What a test calls is not followed, but there are subtests.
        (&part, "1 xpassed in 0.03s\n".into(), "verified", maybe),
        (
            &part,
            "XPASS test_calc.py::test_add - x\n1 xpassed in 0.03s\n".into(),
            "verified",
            maybe,
        ),
        // The line for it decides, wherever it stands.
        (
            &part,
            format!("test_calc.py::test_add SUBXFAIL[two] (x) [100%]\ntest_calc.py::test_add XPASS (x) [100%]\n{end}"),
            "not_tested",
            EXPECTED,
        ),
        // pytest-xdist, with `console_output_style = classic` too.
        (
            &own,
            format!("[gw0] [100%] XPASS test_calc.py::test_add \n{end}"),
            "inconclusive",
            unclear,
        ),
        (
            &own,
            format!("[gw1] XPASS test_calc.py::test_add \n{end}"),
            "inconclusive",
            unclear,
        ),
        // One row of several.
        (
            &rows,
            "test_calc.py::test_add[1] PASSED [ 50%]\ntest_calc.py::test_add[2] XPASS [100%]\n1 passed, 1 xfailed, 1 xpassed in 0.03s\n".into(),
            "verified",
            maybe,
        ),
        (&rows, "1 passed, 1 xpassed in 0.03s\n".into(), "verified", maybe),
        (
            &alone,
            "test_calc.py::test_add XPASS (x) [ 33%]\ntest_calc.py::test_sub SUBPASSED[a] [ 66%]\ntest_calc.py::test_sub PASSED [100%]\n1 passed, 1 xpassed, 1 subtests passed in 0.03s\n".into(),
            "verified",
            "",
        ),
        (
            &twin,
            "test_calc.py::TestA::test_add XPASS (x) [ 50%]\ntest_calc.py::TestB::test_add PASSED [100%]\n1 passed, 1 xpassed in 0.03s\n".into(),
            "verified",
            "",
        ),
    ];
    let mut wrong = Vec::new();
    for (test, output, status, needle) in cases {
        let d = project("test_calc.py", test, "pytest", &output);
        d.write("base.py", helper);
        d.write("conftest.py", fixture);
        let (got, why) = d.requirement();
        // What is certain of a test has no such note.
        let noted = why.contains(unclear) || why.contains(maybe);
        if got != status || !why.contains(needle) || needle.is_empty() && noted {
            wrong.push(format!(
                "{got}, not {status} ({needle:?}): {why}\n{test}\n{output}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n=====\n"));
}

// `pytest.xfail()` in a subtest: the test passes, and that subtest is none.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_subtest_that_calls_xfail_is_not_credited() {
    let test = "import pytest\nfrom calc import add\n\ndef test_add(subtests):\n    # @req(R-2)\n    with subtests.test(\"one\"):\n        assert add(1, 2) == 3\n    # @req(R-1)\n    with subtests.test(\"two\"):\n        if add(1, 2) != 4:\n            pytest.xfail(\"x\")\n        assert add(1, 2) == 4\n";
    let end = "test_calc.py::test_add PASSED [100%]\n==== 1 passed, 1 xfailed, 1 subtests passed in 0.03s ====\n";
    for output in [
        format!(
            "test_calc.py::test_add SUBPASSED[one] [100%]\ntest_calc.py::test_add SUBXFAIL[two] (x) [100%]\n{end}"
        ),
        format!(
            "[gw0] [100%] SUBPASSED[one] test_calc.py::test_add \n[gw0] [100%] SUBXFAIL[two] test_calc.py::test_add \n{end}"
        ),
    ] {
        let d = project("test_calc.py", test, "pytest", &output);
        let toml = std::fs::read_to_string(d.path("codeproof.toml")).unwrap();
        d.write(
            "codeproof.toml",
            &format!("{toml}\n[[requirements]]\nid = \"R-2\"\ntitle = \"adds one\"\n"),
        );
        let report = d.verify(&[]);
        let status = |i: usize| report["requirements"][i]["status"].clone();
        assert_eq!(
            (status(0), status(1)),
            ("not_tested".into(), "verified".into()),
            "{output}"
        );
    }
}

// The third review: a worker of pytest-xdist names a test with a space in its
// parameters, and another test is the last that began.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn a_subtest_of_another_worker_is_not_taken_for_this_one() {
    let test = "import pytest\nfrom calc import add\n\n@pytest.mark.parametrize(\"size\", [\"big shop\"])\ndef test_fee(subtests, size):\n    with subtests.test(\"empty\"):\n        assert add(1, 2) == 3\n\ndef test_add(subtests):\n    # @req(R-1)\n    with subtests.test(\"empty\"):\n        pytest.skip(\"no database\")\n        assert add(1, 2) == 4\n";
    for word in ["SUBSKIPPED", "SUBXFAIL"] {
        let output = format!(
            "test_calc.py::test_fee[big shop] \ntest_calc.py::test_add \n[gw0] [ 25%] SUBPASSED[empty] test_calc.py::test_fee[big shop] \n[gw0] [ 50%] PASSED test_calc.py::test_fee[big shop] \n[gw1] [ 75%] {word}[empty] test_calc.py::test_add \n[gw1] [100%] PASSED test_calc.py::test_add \n==== 2 passed, 1 subtests passed in 0.03s ====\n"
        );
        let d = project("test_calc.py", test, "pytest", &output);
        let (got, why) = d.requirement();
        assert_eq!(got, "failed", "{word}: {why}");
        assert!(
            why.contains("All mapped tests are skipped"),
            "{word}: {why}"
        );
    }
}

// The fourth review: each run of pytest is judged by its own lines and its own
// sum, and points without a file are `-q` only if the sum is bare.
// @req(CP-76)
#[cfg(unix)]
#[test]
fn each_run_of_pytest_is_judged_by_its_own_sum() {
    let head = "import pytest, unittest\nfrom calc import add\n\n";
    let own = format!(
        "{head}@pytest.mark.xfail(reason=\"x\")\n# @req(R-1)\ndef test_add(subtests):\n    assert add(1, 2) == 3\n    with subtests.test(\"two\"):\n        assert add(1, 2) == 4\n"
    );
    let plain = format!("{head}@pytest.mark.xfail(reason=\"x\")\n{TAGGED}");
    let class = format!(
        "{head}class TestAdd(unittest.TestCase):\n    # @req(R-1)\n    @pytest.mark.xfail\n    def test_add(self):\n        for n in [1, 2]:\n            with self.subTest(n=n):\n                self.assertEqual(add(n, 0), n)\n"
    );
    let two = format!(
        "{own}\n@pytest.mark.xfail(reason=\"k\")\ndef test_known():\n    assert add(1, 2) == 3\n"
    );
    let with_strict = format!(
        "{own}\nclass TestAdd(unittest.TestCase):\n    @unittest.expectedFailure\n    def test_bad(self):\n        self.assertEqual(add(1, 2), 4)\n"
    );
    let helped = format!(
        "{head}@pytest.fixture\ndef steps(subtests):\n    return subtests\n\ndef each(steps):\n    with steps.test(\"two\"):\n        assert add(1, 2) == 4\n\n@pytest.mark.xfail(reason=\"x\")\n# @req(R-1)\ndef test_add(steps):\n    assert add(1, 2) == 3\n    each(steps)\n"
    );
    let maybe = "may have failed as expected";
    let strict = format!(
        "{head}{TAGGED}\nclass TestAdd(unittest.TestCase):\n    @unittest.expectedFailure\n    def test_bad(self):\n        self.assertEqual(add(1, 2), 4)\n"
    );
    let other = "test_o.py::test_o SUBPASSED[q] [ 50%]\ntest_o.py::test_o PASSED [100%]\n";
    let unclear = "a subtest in them can have failed as expected";
    let workers = "X      [100%]\n==== 1 xpassed in 0.30s ====\n";
    let hidden = "test_calc.py::test_add XPASS (x) [100%]\n==== 1 xpassed in 0.03s ====\n";
    let known = "test_k.py::test_known XFAIL (k) [ 50%]\n";
    let cases = [
        // pytest-xdist twice, and after a run that shows a subtest.
        (&own, format!("{workers}{workers}"), "inconclusive", unclear),
        (
            &own,
            format!("u.      [100%]\n1 passed, 1 subtests passed in 0.01s\n{workers}"),
            "inconclusive",
            unclear,
        ),
        // `-o verbosity_subtests=0 -v`, twice, and after another run.
        (&own, format!("{hidden}{hidden}"), "inconclusive", unclear),
        (
            &own,
            format!("{other}==== 1 passed, 1 subtests passed in 0.01s ====\n{hidden}"),
            "inconclusive",
            unclear,
        ),
        // The word in the reason of another test is no failure of that test.
        (
            &class,
            format!("{other}test_s.py::test_s SKIPPED (waiting for XFAIL fix) [ 90%]\ntest_calc.py::TestAdd::test_add XPASS [100%]\n==== 1 passed, 1 skipped, 1 xfailed, 1 xpassed, 1 subtests passed in 0.03s ====\n"),
            "inconclusive",
            unclear,
        ),
        // Subtests of unittest that passed are only counted.
        (
            &class,
            "test_calc.py::TestAdd::test_add XPASS [100%]\n==== 3 xpassed in 0.03s ====\n".into(),
            "verified",
            "",
        ),
        // Another test failed as expected, in another run, or where it prints.
        (
            &plain,
            format!("x      [100%]\n1 xfailed in 0.01s\n{hidden}"),
            "verified",
            "",
        ),
        (
            &plain,
            "test_k.py::test_known hello\nXFAIL (k)\ntest_calc.py::test_add XPASS (x)\n==== 1 xfailed, 1 xpassed in 0.03s ====\n".into(),
            "verified",
            "",
        ),
        (
            &plain,
            format!("{known}test_calc.py::test_add XPASS (x) [100%]\n==== 1 xfailed, 1 xpassed in 0.03s ====\n"),
            "verified",
            "",
        ),
        // A line that something printed has cut off, is no subtest.
        (
            &own,
            "test_calc.py::test_add XPASS (x)\ntest_k.py::test_known hello\nXPASS (k)\n==== 2 xpassed in 0.03s ====\n".into(),
            "inconclusive",
            unclear,
        ),
        (
            &own,
            "my tests/test_k.py::test_known XPASS (k)\ntest_calc.py::test_add XPASS (x)\n==== 2 xpassed in 0.03s ====\n".into(),
            "inconclusive",
            unclear,
        ),
        // `pytest -v && DB=1 pytest`: named in the first run only.
        (
            &own,
            format!("test_calc.py::test_add SUBPASSED[two] [100%]\n{hidden}{workers}"),
            "inconclusive",
            unclear,
        ),
        (
            &own,
            format!("{workers}test_calc.py::test_add SUBPASSED[two] [100%]\n{hidden}"),
            "inconclusive",
            unclear,
        ),
        (
            &own,
            format!("test_calc.py::test_add SUBPASSED[two] [100%]\n{hidden}"),
            "verified",
            "",
        ),
        // `-q` in the second run: the subtest failed there, or passed.
        (
            &own,
            format!("test_calc.py::test_add SUBPASSED[two] [100%]\n{hidden}yX      [100%]\n1 xfailed, 1 xpassed in 0.02s\n"),
            "inconclusive",
            unclear,
        ),
        (
            &own,
            format!("test_calc.py::test_add SUBPASSED[two] [100%]\n{hidden}XX      [100%]\n2 xpassed in 0.02s\n"),
            "verified",
            maybe,
        ),
        // The second run had one of two tests with a mark, maybe not this one.
        (
            &two,
            format!("test_calc.py::test_add SUBPASSED[two] [100%]\n{hidden}{workers}"),
            "verified",
            maybe,
        ),
        // One of the two is to fail in unittest's way.
        (
            &with_strict,
            format!("test_calc.py::test_add SUBPASSED[two] [100%]\n{hidden}{workers}"),
            "verified",
            maybe,
        ),
        // By a helper, and `-q -o verbosity_subtests=0` in the second run.
        (
            &helped,
            format!("test_calc.py::test_add SUBPASSED[two] [100%]\n{hidden}XX      [100%]\n2 xpassed in 0.02s\n"),
            "verified",
            maybe,
        ),
        // Printed without the end of a line.
        (
            &own,
            "test_calc.py::test_add XPASS (x)\ntest_k.py::test_known doneXPASS (k)\n==== 2 xpassed in 0.03s ====\n".into(),
            "inconclusive",
            unclear,
        ),
        // `-vv` breaks a long reason.
        (
            &own,
            "test_calc.py::test_add SUBPASSED[two] [ 50%]\ntest_calc.py::test_add XPASS (the gateway (the second) rounds\nhalf a cent up) [100%]\n==== 1 xpassed, 1 subtests passed in 0.03s ====\n".into(),
            "verified",
            "",
        ),
        // One that is to fail in unittest's way is no work of a hook.
        (
            &strict,
            "test_calc.py x.      [100%]\n==== 1 passed, 1 xfailed in 0.03s ====\n".into(),
            "verified",
            "",
        ),
    ];
    let mut wrong = Vec::new();
    for (test, output, status, needle) in cases {
        let d = project("test_calc.py", test, "pytest", &output);
        let (got, why) = d.requirement();
        let noted = why.contains(unclear) || why.contains("may have failed as expected");
        if got != status || !why.contains(needle) || needle.is_empty() && noted {
            wrong.push(format!("{got}, not {status}: {why}\n{test}\n{output}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n=====\n"));
}
