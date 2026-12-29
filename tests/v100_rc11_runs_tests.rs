//! 1.0.0-rc.11: what the exit code of a command says of its runner (CP-78, the
//! part on runs of the 1.0.0-rc.10 audit). A run without a sum was credited by
//! the exit code wherever no known way to hide it was seen. Now it is credited
//! only if the command has a form that is read, a small one, and that code is
//! the runner's own.
//! Each refusal is checked beside a control. The output of npm 10, Gradle 8.14,
//! CTest 3.28, rake 13 with minitest and prove 3.44 is as these printed it.
//! That of dotnet, bats, ava, mix, swift, nose2, RSpec, Turborepo, Nx and
//! go-junit-report is written as their documentation has it: they were not at
//! hand. None is needed here.
#![cfg(unix)]

use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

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
        self.0.path().join("repo").join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        if text.starts_with("#!") {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(["--color", "never"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(self.path(""));
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn text(&self, args: &[&str]) -> String {
        let o = self.run(args);
        let both = [o.stdout, o.stderr].concat();
        String::from_utf8_lossy(&both).into_owned()
    }

    fn report(&self, more: &[&str]) -> Value {
        let mut args = vec!["verify", ".", "--format", "json", "--no-cache"];
        args.extend(more);
        let o = self.run(&args);
        serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"))
    }

    fn commit(&self) {
        for args in [&["init", "-q"][..], &["add", "-A"], &["commit", "-qm", "c"]] {
            let o = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .current_dir(self.path(""))
                .output()
                .unwrap();
            assert!(o.status.success(), "git {args:?}: {o:?}");
        }
    }
}

const PY: [(&str, &str); 2] = [
    ("a.py", "def add(a, b):\n    return a + b\n"),
    (
        "test_a.py",
        "from a import add\n\ndef test_add():\n    assert add(1, 2) == 3\n",
    ),
];

fn config(command: &str, more: &str) -> String {
    format!("[project]\nname = \"x\"\ntest_command = '''{command}'''\n{more}\n")
}

fn requirement(tests: &str) -> String {
    format!(
        "[[requirements]]\nid = \"R-1\"\ntitle = \"adds\"\nfiles = [\"a.py\"]\ntests = [{tests}]\n"
    )
}

fn gates(r: &Value) -> String {
    r["inconclusive_gates"].to_string()
}

const CMESH: &str = r#"#!/bin/sh
S="$CMESH_STATE"
case $1 in
submit) rm -rf "$S"; mkdir -p "$S/0"; cp -r bundle "$S/0/"; echo "submitted job 7";;
wait) (cd "$S/0" && CMESH_JOB=7 CMESH_TASK_INDEX=0 CMESH_ATTEMPT=1 sh ./bundle/cp-task.sh 0 >/dev/null 2>&1);;
fetch) for a; do [ "$b" = "-o" ] && o=$a; b=$a; done; mkdir -p "${o:-$4}/0"; cp -r "$S/0/out" "${o:-$4}/0/";;
esac
"#;

/// A project in which each of these programs does what `did` says: a file of
/// this name decides, as the command runs without our variables.
fn with_programs(names: &[&str], command: &str) -> Dir {
    let d = Dir::new(&PY);
    for name in names {
        d.write(
            &format!("bin/{name}"),
            &format!(
                "#!/bin/sh\nd=${{0%/*}}\n[ -e \"$d/crash\" ] && exit 1\ncat \"$d/{name}.out\" 2>/dev/null\nexit 0\n"
            ),
        );
    }
    let bin = d.path("bin");
    let whole = format!("PATH=\"{}:$PATH\"; {command}", bin.to_str().unwrap());
    d.write(
        "codeproof.toml",
        &format!("{}{}", config(&whole, ""), requirement("\"test_add\"")),
    );
    d
}

const RUNNERS: &[&str] = &["pytest", "jest", "tool"];

/// What the exit code of a command is to its runner.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Code {
    /// Its own.
    Own,
    /// It says nothing of it.
    Lost,
    /// It is its own, or not: the command has a form that is not read.
    NotRead,
    /// That is for the `sh` of this machine to say: `[[` is no command to
    /// `dash`, and bash 3.2 goes on after a `(…)` that failed.
    ByShell,
}
use Code::{ByShell, Lost, NotRead, Own};

/// Runs each command twice, with runners that print nothing: they crash, and
/// they pass. A crash must never be a pass, whatever is expected here.
fn check(cases: &[(&str, Code)], more: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (command, code) in cases {
        let d = with_programs(RUNNERS, command);
        for (rel, text) in more {
            d.write(rel, text);
        }
        let green = d.report(&[]);
        d.write("bin/crash", "");
        let red = d.report(&[]);
        let credited = green["verdict"] == "pass";
        let known = *code == ByShell || credited == (*code == Own);
        let open = green["verdict"] == "inconclusive";
        let told = !open || gates(&green).contains("; or let the runner print its sum");
        if red["verdict"] == "pass" || !known || !told {
            wrong.push(format!(
                "{command:?} {code:?}: green {} {}, red {}",
                green["verdict"],
                gates(&green),
                red["verdict"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// E1 and E3: the reader gave up at `$(…)`, a quote in a here-document or
// `eval`, and credited; and of `set +e`, `if`, `[ … ]` or `trap` it knew some
// forms that hide an exit code, and credited every other one.
// @req(CP-78)
#[test]
fn a_silent_run_counts_only_by_an_exit_code_that_is_its_own() {
    check(
        &[
            // With a substitution, which is a word like any other.
            ("pytest -qq $(echo a) || true", Lost),
            ("pytest -qq `echo a`; echo done", Lost),
            ("cd \"$(pwd)\" && pytest -qq | tee log", Lost),
            ("N=$((1 + 1)); pytest -qq; echo $N", Lost),
            ("echo $(pytest -qq)", Lost),
            ("out=$(pytest -qq); echo \"$out\"", Lost),
            ("pytest -qq $(echo a)", Own),
            ("pytest -qq `echo a`", Own),
            ("cd \"$(pwd)\" && pytest -qq", Own),
            ("pytest -qq; rc=$?; echo \"$(date)\"; exit $rc", Own),
            ("pytest -qq; exit $(( $? ))", Own),
            ("N=$(echo 2); pytest -qq", Own),
            ("test -n \"$(pwd)\" || exit 1; pytest -qq", Own),
            ("out=$(pytest -qq); rc=$?; echo \"$out\"; exit $rc", NotRead),
            ("out=$(pytest -qq) || exit 1; echo \"$out\"", NotRead),
            // What is on is turned off again.
            ("set -e; set +e; pytest -qq; echo done", Lost),
            ("set -e; pytest -qq || echo failed; echo done", Lost),
            ("set -eu; tool; pytest -qq; tool", Own),
            ("set -e; pytest -qq && echo ok; echo done", Lost),
            // The exit code is looked at, and lost.
            (
                "pytest -qq; if [ $? -eq 0 ]; then S=ok; else S=failed; fi; echo done",
                Lost,
            ),
            (
                "pytest -qq; [ $? -eq 0 ] && echo ok; test -f x || exit 1; echo",
                Lost,
            ),
            ("pytest -qq || false || true", Lost),
            ("pytest -qq || exit ${X:-0}", Lost),
            ("pytest -qq; rc=$?; [ $rc -eq 9 ] && exit 1; exit 0", Lost),
            ("pytest -qq; e=$?; if [ $e -gt 1 ]; then exit $e; fi", Lost),
            ("! pytest -qq", Lost),
            ("if pytest -qq; then echo ok; fi", Lost),
            ("pytest -qq & wait", Lost),
            ("pytest -qq &", Lost),
            ("for d in a b; do pytest -qq; done", Lost),
            (
                "n=0; until pytest -qq; do n=$((n+1)); [ $n -gt 2 ] && break; done",
                Lost,
            ),
            ("case $(pytest -qq) in *) echo ok;; esac", Lost),
            ("for f in $(pytest -qq); do echo $f; done", Lost),
            ("echo ${X:-$(pytest -qq)}", Lost),
            ("t() { pytest -qq; echo done; }; t", Lost),
            (
                "pytest -qq; if [ $? -eq 0 ]; then echo ok; else exit 1; fi",
                NotRead,
            ),
            ("if ! pytest -qq; then echo failed; exit 1; fi", NotRead),
            (
                "if pytest -qq; then echo ok; else echo no; false; fi",
                NotRead,
            ),
            ("pytest -qq && echo ok || exit 1", Own),
            ("pytest -qq || exit $?", Own),
            ("pytest -qq || { echo failed; false; }", Own),
            (
                "pytest -qq; case $? in 0) echo ok;; *) exit 1;; esac",
                NotRead,
            ),
            ("pytest -qq > log 2>&1; s=$?; cat log; test $s -eq 0", Own),
            (
                "for d in a b; do (cd . && pytest -qq $d) || exit 1; done",
                NotRead,
            ),
            (
                "bad=0; for d in a b; do pytest -qq $d || bad=1; done; exit $bad",
                NotRead,
            ),
            (
                "rc=0; pytest -qq a || rc=$((rc+1)); tool; [ $rc -eq 0 ]",
                NotRead,
            ),
            (
                "rc=0; pytest -qq a || rc=$?; pytest -qq b || rc=$?; exit $rc",
                Own,
            ),
            ("pytest -qq & p=$!; tool; wait $p", NotRead),
            ("tool & pytest -qq; rc=$?; wait; exit $rc", Own),
            (
                "run() { \"$@\" || exit 1; }; run pytest -qq; echo done",
                NotRead,
            ),
            ("! ! pytest -qq || exit 1", NotRead),
            (
                "n=0; until pytest -qq; do n=$((n+1)); [ $n -gt 2 ] && exit 1; done",
                NotRead,
            ),
            // It is exchanged at the end.
            ("trap 'exit 00' EXIT; pytest -qq", Lost),
            ("bye() { exit 0; }; trap bye EXIT; pytest -qq", Lost),
            ("trap 'rm -f x; exit 0' EXIT; pytest -qq", Lost),
            ("trap 'rc=$?; rm -f x; exit $rc' EXIT; pytest -qq", Own),
            ("trap 'rm -f x' EXIT INT; pytest -qq", Own),
            // In a text that is run.
            ("eval \"pytest -qq; true\"", Lost),
            ("eval \"pytest -qq\"", NotRead),
            ("sh -c 'pytest -qq; exit $?'", Own),
            ("sh -c 'pytest -qq; echo done'", Lost),
            // The outer shell puts its own `$rc` in, before pytest ran.
            ("rc=0; sh -c \"pytest -qq; rc=$?; exit $rc\"", Lost),
            ("sh <<'END'\npytest -qq\necho done\nEND", Lost),
            ("sh <<'END'\npytest -qq\nEND", NotRead),
            // Quotes, escapes and comments.
            ("cat <<END\nit's\nEND\npytest -qq; true", Lost),
            ("cat <<END\nit's\nEND\npytest -qq", Own),
            ("echo it\\'s; pytest -qq; echo done", Lost),
            ("echo it\\'s; pytest -qq", Own),
            ("echo 'a; b' \"c || true\"; pytest -qq", Own),
            ("pytest -qq # || true", Own),
            ("pytest -qq -k 'a or b' -m \"not slow; || true\"", Own),
            ("pytest \\\n  -qq", Own),
            ("pytest -qq \\\n  || true", Lost),
            // Nothing shows that it ran.
            ("test -f nothing.txt || exit 0; pytest -qq", Lost),
            ("test -f nothing.txt || tool; pytest -qq", Own),
            ("[ ! -f .env ] || . ./.env; pytest -qq", NotRead),
            ("tool; pytest -qq; rc=$?; tool; exit $rc", Own),
            // A wrapper has a number or none: `sh` is no `30s`.
            ("nice sh -c 'pytest -qq || true'", Lost),
            ("nice -n 5 sh -c 'pytest -qq'", Own),
            // A runner that is named, and of which no run is seen.
            ("echo 'pytest -qq; true' | sh", NotRead),
            ("printf 'pytest\\n' > x.sh; sh x.sh; true", NotRead),
            ("P=pytest; $P -qq; true", NotRead),
            ("echo test_a.py | xargs pytest -qq || true", NotRead),
            // What looks like a space is none, and `$'…'` is not of `sh`.
            ("pytest -qq \u{a0}# || true", NotRead),
            ("pytest -qq \u{3000}# || true", NotRead),
            ("pytest -qq $'\\' || true #'", NotRead),
            // A file that names others may start more than one.
            ("for d in */; do pytest -qq $d; done", NotRead),
            ("{ pytest -qq; } > log; echo done", Lost),
            ("{ pytest -qq; } && echo done", Own),
            ("command exit 0; pytest -qq", Lost),
            ("pytest -qq || rc=$?; rc=0 :; echo; exit $rc", ByShell),
            ("pytest -qq || rc=$?; : $((rc=0)); exit $rc", Lost),
            // Not every `sh` takes these.
            ("set -o pipefail; pytest -qq | cat", ByShell),
            (
                "set -o pipefail; set +o pipefail; pytest -qq | cat",
                ByShell,
            ),
            (
                "pytest -qq; rc=$?; [[ $rc -ne 0 ]] && exit 1; exit 0",
                NotRead,
            ),
            (
                "pytest -qq; rc=$?; if [[ $rc != 0 ]]; then exit 1; fi",
                NotRead,
            ),
            ("rc=0; pytest -qq || (( rc += 1 )); exit $rc", NotRead),
            ("pytest -qq &> log", NotRead),
            ("set -e; (pytest -qq); echo done", ByShell),
            ("pytest -qq | cat; exit ${PIPESTATUS[0]}", NotRead),
            // The words before a command change nothing of it.
            ("trap -- 'rm -f x; exit 0' EXIT; pytest -qq", Lost),
            ("command trap 'exit 0' EXIT; pytest -qq", Lost),
            ("\\trap 'exit 0' EXIT; pytest -qq", Lost),
            ("set -- -e; pytest -qq; echo done", Lost),
            ("set - -e; pytest -qq; echo done", Lost),
            ("set -e; command set +e; pytest -qq; echo done", Lost),
            ("set -e; \\set +e; pytest -qq; echo done", Lost),
            ("command -p exit 0; pytest -qq", Lost),
            // In a block before `||`, `set -e` ends nothing.
            ("{ set -e; pytest -qq; echo ok; } || exit 1", Lost),
            ("(set -e; pytest -qq; echo ok) && echo", Lost),
            ("{ set -e; pytest -qq; echo ok; }", Own),
            // `dash` has no `builtin`, and goes on behind the `||`.
            ("pytest -qq; builtin exit $? || :", NotRead),
            ("bash -c 'builtin set -e; pytest -qq; echo'", Own),
            ("bash -c 'set -e; builtin set +e; pytest -qq; echo'", Lost),
            ("\\alias pytest=true\npytest -qq", NotRead),
            ("command alias pytest=true\npytest -qq", NotRead),
            ("trap -- 'rm -f x' EXIT; pytest -qq", Own),
            ("command set -e; command pytest -qq; echo done", Own),
            ("set -e -- a; pytest -qq; echo done", Own),
            ("command -v pytest || exit 1; pytest -qq", Own),
            (
                "bash -c 'set -e; shopt -uo errexit; pytest -qq; echo'",
                NotRead,
            ),
            ("bash -c 'set -e; shopt -s nullglob; pytest -qq; echo'", Own),
            // What it does is in another file.
            ("set -e; . ./lib.sh; pytest -qq; echo done", NotRead),
            (". venv/bin/activate && pytest -qq", Own),
            // An operator over two lines, and arithmetic as a command.
            ("pytest -qq |\\\n| true", NotRead),
            ("pytest -qq || \\\n exit 1", Own),
            ("bash -c 'pytest -qq; rc=$?; ((rc=0)); exit $rc'", NotRead),
            // A file of tests that another program reads is none that runs.
            ("tool $(echo test_a.py) && pytest -qq > log", Own),
            ("pip install pytest; pytest -qq", Own),
            ("tool run install pytest; true", NotRead),
        ],
        &[
            ("lib.sh", "set +e\n"),
            ("venv/bin/activate", ""),
            ("bin/pip", "#!/bin/sh\n"),
        ],
    );
}

// What cannot be read is named, with the way out; and a sum still decides.
// @req(CP-78)
#[test]
fn a_command_that_cannot_be_read_says_so() {
    for (command, why) in [
        (
            "if tool; then pytest -qq; fi",
            "could not be read to its end (`if`",
        ),
        (
            "for d in a b; do pytest -qq $d; done",
            "could not be read to its end (`for`",
        ),
        (
            "test -f x || exit 0; pytest -qq",
            "without having started `pytest -qq`",
        ),
    ] {
        let d = with_programs(RUNNERS, command);
        let r = d.report(&[]);
        assert_eq!(r["verdict"], "inconclusive", "{command}");
        let text = gates(&r);
        assert!(text.contains(why), "{command}: {text}");
        assert!(
            text.contains("print its sum or write a results file"),
            "{text}"
        );
        assert!(!text.contains("may have crashed"), "{text}");
        d.write("bin/pytest.out", "1 passed in 0.01s\n");
        d.write("x", "");
        let r = d.report(&[]);
        assert_eq!(r["verdict"], "pass", "{command}: {}", gates(&r));
        // Nobody would notice a second run in it.
        let limits = r["limitations"].to_string();
        let told = limits.contains("could not be read to its end");
        assert_eq!(told, why.contains("read"), "{limits}");
    }
    // What a tool prints for the shell to set is no reason, before the runner.
    let d = with_programs(RUNNERS, "eval \"$(tool)\"; pytest -qq");
    assert_eq!(d.report(&[])["verdict"], "pass");
    d.write("bin/crash", "");
    assert_ne!(d.report(&[])["verdict"], "pass");
}

// Each refusal says what to do. Done to the letter, a healthy silent run
// passes, and a crash does not.
// @req(CP-78)
#[test]
fn what_a_refusal_advises_helps() {
    for (before, advice, after) in [
        ("pytest -qq; echo ok", "`&& …`", "pytest -qq && echo ok"),
        ("pytest -qq || true", "`|| exit 1`", "pytest -qq || exit 1"),
        (
            "pytest -qq; echo ok",
            "`rc=$?` with `exit $rc` as the last command",
            "pytest -qq; rc=$?; echo ok; exit $rc",
        ),
        (
            "trap 'exit 0' EXIT; pytest -qq",
            "set no `trap` that ends with 0",
            "trap 'echo bye' EXIT; pytest -qq",
        ),
        (
            "pytest -qq | tee log",
            "`> log 2>&1`",
            "pytest -qq > log 2>&1",
        ),
        (
            "pytest -qq | tee log",
            "`bash -o pipefail -c '…'`",
            "bash -o pipefail -c 'pytest -qq | tee log'",
        ),
        (
            "test -f x || exit 0; pytest -qq",
            "Remove what lets the command end before the runner",
            "pytest -qq",
        ),
        (
            "[ -n \"$NONE\" ] || exit 0; pytest -qq",
            "Remove what lets the command end before the runner",
            "pytest -qq",
        ),
        (
            "test ! -f x || pytest -qq",
            "Remove what lets the command end before the runner or go past it",
            "pytest -qq",
        ),
        (
            "test -f a.py && { pytest -qq || exit 1; }; echo ok",
            "`|| exit 1`",
            "test -f a.py && { pytest -qq || exit 1; } || exit 1; echo ok",
        ),
        (
            "tool || pytest -qq",
            "what must be there first is joined by `&&`",
            "tool && pytest -qq",
        ),
        (
            "pytest -qq a; pytest -qq b",
            "Put nothing behind the runner but `&& …`",
            "pytest -qq a && pytest -qq b",
        ),
        (
            "pytest -qq &> log",
            "Write `> log 2>&1` in place of `&> log`",
            "pytest -qq > log 2>&1",
        ),
        (
            "if tool; then pytest -qq; fi",
            "simple commands that are joined by `&&`",
            "tool && pytest -qq",
        ),
        (
            "for d in */; do pytest -qq $d; done",
            "be the runner alone",
            "pytest -qq",
        ),
    ] {
        let d = with_programs(RUNNERS, before);
        let r = d.report(&[]);
        assert_eq!(r["verdict"], "inconclusive", "{before}");
        assert!(gates(&r).contains(advice), "{before}: {}", gates(&r));
        let d = with_programs(RUNNERS, after);
        let r = d.report(&[]);
        assert_eq!(r["verdict"], "pass", "{after}: {}", gates(&r));
        d.write("bin/crash", "");
        assert_ne!(d.report(&[])["verdict"], "pass", "{after}");
        // Or let it print its sum.
        let d = with_programs(RUNNERS, before);
        d.write("bin/pytest.out", "1 passed in 0.01s\n");
        let r = d.report(&[]);
        let is_due = !before.contains("|| pytest") && !before.contains("exit 0; pytest");
        // That goes to the file, or stays unread.
        let is_due = is_due && !before.contains("&>");
        assert_eq!(r["verdict"] == "pass", is_due, "{before}: {}", gates(&r));
    }
}

// Where a sum was printed, a run on a way that was not taken was missed all
// the same: `if [ -n "$CI" ]; then pytest | tee log; else pytest; fi`.
// @req(CP-78)
#[test]
fn a_run_that_was_not_due_is_not_missed() {
    let sum = "1 passed in 0.01s\n";
    let unread = "could not be read to its end";
    for (command, out, verdict, limit) in [
        (
            "if [ -n \"$NONE\" ]; then pytest -q | tee log; else pytest -q; fi",
            sum,
            "pass",
            unread,
        ),
        ("pytest -n auto || pytest", sum, "pass", ""),
        (
            "[ -n \"$NONE\" ] && jest; pytest -q; true",
            sum,
            "inconclusive",
            "",
        ),
        (
            "case a in b) pytest -q b;; *) pytest -q a;; esac",
            sum,
            "pass",
            unread,
        ),
        ("for d in a b; do pytest -q $d; done", sum, "pass", unread),
        // One that must have run is.
        ("jest; pytest -q", sum, "inconclusive", ""),
        ("pytest -q a; pytest -q b | tail -1", "", "inconclusive", ""),
        (
            "jest; for d in a; do pytest -q $d; done",
            sum,
            "inconclusive",
            "",
        ),
        (
            "[ -n \"$NONE\" ] && jest; echo done",
            "",
            "inconclusive",
            "",
        ),
    ] {
        let d = with_programs(RUNNERS, command);
        d.write("bin/pytest.out", out);
        let r = d.report(&[]);
        assert_eq!(r["verdict"], verdict, "{command}: {}", gates(&r));
        let limits = r["limitations"].to_string();
        assert!(limits.contains(limit), "{command}: {limits}");
    }
}

/// A command, its runners, the exit code and output of the run of `a`, the
/// output of every other one, and the verdict.
type Two<'a> = (&'a str, &'a str, (i32, &'a str), &'a str, &'a str);

/// Runs each command with a runner of which the run of `a` ends with an exit
/// code and an output of its own, and every other one passes.
fn check_two(cases: &[Two<'_>]) {
    let mut wrong = Vec::new();
    for (command, name, (code, a), b, verdict) in cases {
        let names: Vec<&str> = name.split(' ').collect();
        let d = with_programs(&names, command);
        for name in names {
            d.write(
                &format!("bin/{name}"),
                "#!/bin/sh\nd=${0%/*}\ncase \" $* \" in *' a '*|*' ./a '*) cat \"$d/a.out\"; exit $(cat \"$d/a.code\");; esac\ncat \"$d/b.out\"\n",
            );
        }
        d.write("bin/a.out", a);
        d.write("bin/a.code", &code.to_string());
        d.write("bin/b.out", b);
        std::fs::create_dir_all(d.path("a")).unwrap();
        let r = d.report(&[]);
        if r["verdict"] != *verdict {
            let text = gates(&r);
            wrong.push(format!("{command:?} {a:?}: {} {text}", r["verdict"]));
        }
        // Where the sum of the other is there, it is not said to be missing.
        let is_open = gates(&r).contains("no sum");
        // To print one helps only where that can be told.
        let told = gates(&r);
        let is_away = command.contains("a.log") || command.contains("$(");
        let helps = !is_away && !matches!(*name, "cargo" | "go" | "make");
        let is_told = told.contains("; or let each run print its sum");
        if is_open && (told.contains("of which there is no sum") || is_told != helps) {
            wrong.push(format!("{command:?}: {}", gates(&r)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// The green sum of the second run stood for the first, which had failed into
// a file, or crashed: `[ -d a ] && pytest a > a.log; pytest b`. Sums were
// counted, and not matched to the runs.
// @req(CP-78)
#[test]
fn a_sum_of_one_run_is_not_that_of_another() {
    const PY: &str = "1 passed in 0.01s\n";
    const PY_RED: &str = "1 failed in 0.01s\n";
    const CARGO: &str = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
    const GO: &str = "ok  \tx/b\t0.01s\n";
    const UNIT: &str = "OK (2 tests, 2 assertions)\n";
    const NOTED: &str = "OK, but there were issues!\nTests: 2, Assertions: 2, Deprecations: 1.\n";
    const JEST: &str = "{\"numFailedTests\":0,\"numPassedTests\":2,\"success\":true}\n";
    let open = "inconclusive";
    let two = &format!("{CARGO}{CARGO}");
    let go = &format!("{GO}ok  \tx/b/c\t0.01s\n");
    check_two(&[
        // The first run fails, and nobody sees it.
        (
            "[ -d a ] && pytest -q a > a.log; pytest -q b",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "command -v pytest && pytest a; pytest b",
            "pytest",
            (139, ""),
            PY,
            open,
        ),
        (
            "[ -f a.py ] && pytest a; pytest b",
            "pytest",
            (139, ""),
            PY,
            open,
        ),
        (
            "if [ -d a ]; then pytest a > a.log; fi; pytest b",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "pytest a > a.log || pytest b",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "pytest a > a.log || pytest",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        ("pytest a || pytest b", "pytest", (139, ""), PY, open),
        (
            "pytest a > a.log; pytest b",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "{ pytest a; } > a.log; pytest b",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "sh -c 'pytest a' > a.log; pytest b",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "pytest a | tail -1 > a.log; pytest b",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        ("x=$(pytest a); pytest b", "pytest", (1, PY_RED), PY, open),
        (
            "cargo test -q -p a > a.log 2>&1; cargo test -q -p b",
            "cargo",
            (101, ""),
            two,
            open,
        ),
        (
            "go test ./a > a.log; go test ./b/...",
            "go",
            (1, "FAIL\tx/a\t0.01s\n"),
            go,
            open,
        ),
        ("phpunit a; phpunit b", "phpunit", (255, ""), UNIT, open),
        ("phpunit a; phpunit b", "phpunit", (255, ""), NOTED, open),
        ("jest a; jest b --json", "jest", (1, ""), JEST, open),
        ("jest a > a.log; pytest b", "jest pytest", (1, ""), PY, open),
        // The way of one `if` is not that of another.
        (
            "if :; then pytest a; fi; if :; then pytest b; fi",
            "pytest",
            (139, ""),
            PY,
            open,
        ),
        (
            "if ! :; then pytest a; else pytest b; fi",
            "pytest",
            (139, ""),
            PY,
            "pass",
        ),
        // Another program printed it, or it is of a run before this one.
        (
            "pytest a > a.log; make b",
            "pytest make",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "pytest a >> a.log; make b",
            "pytest make",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "echo 1 passed in 0.01s > a.log; pytest a >> a.log; cat a.log",
            "pytest",
            (139, ""),
            PY,
            open,
        ),
        (
            "rm -f a.log; pytest a > a.log; make b",
            "pytest make",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "(pytest a) > a.log; make b",
            "pytest make",
            (1, PY_RED),
            PY,
            open,
        ),
        ("pytest a > a.log; cat a.log", "pytest", (0, PY), PY, "pass"),
        (
            "pytest a > a.log; cat a.log",
            "pytest",
            (1, PY_RED),
            PY,
            open,
        ),
        (
            "sh -c 'pytest a > a.log'; cat a.log",
            "pytest",
            (0, PY),
            PY,
            "pass",
        ),
        (
            "pytest a > a.log || true; grep passed a.log",
            "pytest",
            (0, PY),
            PY,
            "pass",
        ),
        // Printed, it is read.
        ("pytest a; pytest b", "pytest", (1, PY_RED), PY, open),
        ("pytest a; pytest b", "pytest", (0, PY), PY, "pass"),
        ("phpunit a; phpunit b", "phpunit", (0, UNIT), NOTED, "pass"),
        // How many sums these print is not known.
        (
            "cargo test -q -p a; cargo test -q -p b",
            "cargo",
            (0, CARGO),
            CARGO,
            open,
        ),
        // The exit code of each is that of the command.
        (
            "pytest a > a.log && pytest b",
            "pytest",
            (0, PY),
            PY,
            "pass",
        ),
        (
            "pytest a > a.log && pytest b",
            "pytest",
            (1, PY_RED),
            PY,
            "fail",
        ),
        (
            "cargo test -q -p a > a.log 2>&1 && cargo test -q -p b",
            "cargo",
            (0, ""),
            two,
            "pass",
        ),
        (
            "go test ./a > a.log || exit 1; go test ./b/...",
            "go",
            (0, ""),
            go,
            "pass",
        ),
        (
            "go test ./a > a.log || exit 1; go test ./b/...",
            "go",
            (1, ""),
            go,
            "fail",
        ),
        (
            "set -e; phpunit a > a.log; phpunit b",
            "phpunit",
            (0, ""),
            UNIT,
            "pass",
        ),
        // A second try of the same tests, with what the first said.
        (
            "pytest a -n auto || pytest a",
            "pytest",
            (0, PY),
            PY,
            "pass",
        ),
        ("pytest || pytest --lf", "pytest", (0, PY), PY, "pass"),
        // One run is judged by its own sum.
        (
            "cargo test -q -p b | tee log",
            "cargo",
            (0, ""),
            two,
            "pass",
        ),
        ("go test ./b/... | tee log", "go", (0, ""), go, "pass"),
    ]);
    // make goes on after one that failed, and says so.
    const MAKE: &str = "pytest a > a.log\nmake: [Makefile:2: test] Error 1 (ignored)\npytest b\n";
    check_two(&[
        ("make test", "make", (0, ""), &format!("{MAKE}{PY}"), open),
        (
            "make test",
            "make",
            (0, ""),
            &format!("pytest b\n{PY}"),
            "pass",
        ),
    ]);
}

// A second run under a condition was refused although its exit code is that of
// the command: only whether it ran is open. The report names it.
// @req(CP-78)
#[test]
fn a_run_under_a_condition_is_named_and_not_refused() {
    const ASKS: &str = "[ -n \"$E2E\" ]";
    let project = |command: &str, unit: (i32, &str), integration: (i32, &str)| {
        let d = with_programs(&["pytest"], command);
        d.write(
            "bin/pytest",
            "#!/bin/sh\nd=${0%/*}\nf=integration; case $2 in unit) f=unit;; esac\ncat \"$d/$f.out\"; exit $(cat \"$d/$f.code\")\n",
        );
        for (name, (code, out)) in [("unit", unit), ("integration", integration)] {
            d.write(&format!("bin/{name}.code"), &code.to_string());
            d.write(&format!("bin/{name}.out"), out);
        }
        d.report(&[])
    };
    let green = (0, "1 passed in 0.01s\n");
    let red = (1, "1 failed in 0.01s\n");
    let (silent, crash) = ((0, ""), (139, ""));
    let mut wrong = Vec::new();
    let mut expect = |r: Value, verdicts: &[&str], named: bool, text: String| {
        let limits = r["limitations"].to_string();
        let is_named = limits.contains("Whether `pytest -q integration` ran depends on ");
        if !verdicts.iter().any(|v| r["verdict"] == *v) || is_named != named {
            wrong.push(format!("{text}: {} {} {limits}", r["verdict"], gates(&r)));
        }
    };
    for (form, unset) in [
        ("set -e; UNIT; if ASKS; then MORE; fi", "pass"),
        ("UNIT && if ASKS; then MORE; fi", "pass"),
        (
            "UNIT || exit 1; if ASKS; then MORE; else echo no; fi",
            "pass",
        ),
        (
            "set -e; UNIT; if ASKS; then MORE; echo ok; fi; echo ok",
            "pass",
        ),
        ("set -e; if ASKS; then MORE; fi; UNIT", "pass"),
        (
            "UNIT; rc=$?; if ASKS; then MORE || rc=$?; fi; exit $rc",
            "pass",
        ),
        ("set -e; UNIT; case \"$E2E\" in 1) MORE;; esac", "pass"),
        (
            "UNIT && case \"$E2E\" in\n1 | 2) MORE ;;\n*) echo no ;;\nesac",
            "pass",
        ),
        ("set -e; UNIT; [ -z \"$E2E\" ] || MORE", "pass"),
        // Without it, the command itself fails.
        ("set -e; UNIT; ASKS && MORE", "fail"),
        ("UNIT && ASKS && MORE", "fail"),
    ] {
        let text = form.replace("ASKS", ASKS);
        let text = text.replace("UNIT", "pytest -q unit");
        let text = text.replace("MORE", "pytest -q integration");
        for in_bash in [false, true] {
            let command = |e2e: &str| match in_bash {
                true => format!("bash -c 'E2E={e2e}; {text}'"),
                false => format!("E2E={e2e}; {text}"),
            };
            let (off, on) = (command(""), command("1"));
            let is_open = unset == "pass";
            let told = |case: &str, command: &str| format!("{case}: {command}");
            expect(
                project(&off, green, crash),
                &[unset],
                is_open,
                told("off", &off),
            );
            expect(
                project(&on, green, green),
                &["pass"],
                false,
                told("both", &on),
            );
            expect(
                project(&on, green, silent),
                // Else the exit code shows that it ran, and it has a sum then.
                &[if is_open { "pass" } else { "inconclusive" }],
                is_open,
                told("silent", &on),
            );
            expect(
                project(&on, green, red),
                &["fail"],
                false,
                told("second red", &on),
            );
            expect(
                project(&on, green, crash),
                &["fail"],
                false,
                told("second crash", &on),
            );
            for e2e in [&off, &on] {
                expect(
                    project(e2e, red, green),
                    &["fail"],
                    false,
                    told("first red", e2e),
                );
                expect(
                    project(e2e, crash, green),
                    &["fail"],
                    false,
                    told("first crash", e2e),
                );
            }
        }
    }
    // Here an exit code is lost, and one sum is that of either.
    for form in [
        "ASKS && MORE; UNIT",
        "if ASKS; then MORE; fi; UNIT",
        "UNIT; if ASKS; then MORE; fi",
        "UNIT && if ASKS; then MORE; echo ok; fi",
        "UNIT && if ASKS; then MORE; fi || true",
        "set -e; UNIT; if ASKS; then MORE; fi | cat",
        "UNIT; if [ $? -ne 0 ]; then exit $?; fi; MORE",
        "set -e; UNIT; if ASKS; then MORE || true; fi",
        "set -e; UNIT; case $E2E in 1) MORE; echo ok | cat; exit 0;; esac || true",
    ] {
        let text = form.replace("ASKS", ASKS);
        let text = text.replace("UNIT", "pytest -q unit");
        let command = format!("E2E=1; {}", text.replace("MORE", "pytest -q integration"));
        for (unit, more) in [(green, crash), (crash, green)] {
            let seen = ["inconclusive", "fail"];
            expect(project(&command, unit, more), &seen, false, command.clone());
        }
        let r = project(&command, green, silent);
        expect(r, &["inconclusive"], false, format!("silent: {command}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A test that ends the process with 0 (`os._exit(0)`, `exit!(0)`) made a pass:
// the lines of single tests were not taken for a run that began, and one that
// names a failure not for a failure. Any program may print `✓ done`, and a
// runner that is quiet has no sum: that stays as it was.
// @req(CP-78)
#[test]
fn a_run_that_began_and_has_no_sum_did_not_end() {
    let unittest = "test_a (test_a.TestA.test_a) ... ok\n";
    let ran = "\n----------------------------------------------------------------------\nRan 2 tests in 0.001s\n\nOK\n";
    let minitest = "Run options: -v --seed 7\n\n# Running:\n\nTestA#test_a = 0.00 s = .\n";
    let runs = "\nFinished in 0.001s, 900.0 runs/s.\n\n2 runs, 2 assertions, 0 failures, 0 errors, 0 skips\n";
    let mvn = "[INFO]  T E S T S\n[INFO] Running shop.PayTest\n";
    let built = "[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n";
    let jest = "PASS src/pay.test.js\n  ✓ adds (2 ms)\n";
    let total = "\nTest Suites: 1 passed, 1 total\nTests:       1 passed, 1 total\n";
    let vitest = "\n RUN  v3.0.1 /x\n\n ✓ pay.test.ts (2 tests) 4ms\n";
    let files = "\n Test Files  1 passed (1)\n      Tests  2 passed (2)\n";
    let mocha = "\n\n  pay\n    ✔ adds\n";
    let passing = "\n\n  2 passing (5ms)\n\n";
    let rspec = "\nPay\n  adds\n";
    let examples = "\nFinished in 0.002 seconds\n2 examples, 0 failures\n";
    let mut wrong = Vec::new();
    let mut expect = |command: &str, out: &str, verdict: &str, says: &str| {
        let words = command.split_whitespace();
        let names: Vec<&str> = words.filter(|w| PROGRAMS.contains(w)).collect();
        let d = with_programs(&names, command);
        for name in &names {
            d.write(&format!("bin/{name}.out"), out);
        }
        let r = d.report(&[]);
        if r["verdict"] != verdict || !gates(&r).contains(says) {
            wrong.push(format!("{command} {out:?}: {} {}", r["verdict"], gates(&r)));
        }
    };
    const PROGRAMS: &[&str] = &[
        "python3", "ruby", "mvn", "jest", "vitest", "mocha", "rspec", "phpunit", "bun", "go",
        "node", "nextest", "dotnet", "tool", "eslint", "pytest", "make",
    ];
    // What it prints before it is ended, what a whole run prints behind that,
    // and a line that names a failure.
    let red_unittest = "test_b (test_a.TestA.test_b) ... FAIL\n";
    for (command, began, rest, red) in [
        ("python3 -m unittest -v", unittest, ran, red_unittest),
        (
            "python3 -m unittest -v",
            "test_a (test_a.TestA) ... hello\nok\n",
            ran,
            "test_b (test_a.TestA) ... ERROR\n",
        ),
        (
            "python3 -m unittest -v",
            "test_a (test_a.TestA.test_a)\nIt adds. ... ok\n",
            ran,
            "",
        ),
        ("python3 -m unittest", "..", ran, ""),
        ("python3 test_a.py -v", unittest, ran, red_unittest),
        ("./run.sh", unittest, ran, red_unittest),
        (
            "ruby test_a.rb -v",
            minitest,
            runs,
            "TestA#test_b = 0.00 s = F\n",
        ),
        (
            "ruby test_a.rb",
            "Run options: --seed 7\n\n# Running:\n\n.",
            runs,
            "",
        ),
        ("mvn test", mvn, built, ""),
        ("jest", jest, total, "FAIL src/refund.test.js\n"),
        (
            "vitest run",
            vitest,
            files,
            " × pay.test.ts > refunds 3ms\n",
        ),
        (
            "vitest run",
            "\n RUN  v3.0.1 /x\n\n",
            files,
            " ❯ b.test.ts (2 tests | 1 failed) 4ms\n",
        ),
        ("mocha", mocha, passing, "    1) refunds\n"),
        ("mocha --reporter spec", mocha, passing, ""),
        (
            "rspec --format documentation",
            rspec,
            examples,
            "  refunds (FAILED - 1)\n",
        ),
        ("rspec -fd", rspec, examples, ""),
        ("rspec", "..", examples, "  refunds (FAILED - 1)\n"),
        (
            "phpunit",
            "PHPUnit 11.5.2 by Sebastian Bergmann and contributors.\n\n..",
            "\n\nOK (2 tests, 2 assertions)\n",
            "",
        ),
        (
            "bun test",
            "bun test v1.2.0 (b0ba)\n\npay.test.ts:\n(pass) adds [0.1ms]\n",
            "\n 1 pass\n 0 fail\nRan 1 test across 1 file. [9.00ms]\n",
            "(fail) refunds [0.1ms]\n",
        ),
        (
            "node --test",
            "✔ adds (0.5ms)\n",
            "ℹ tests 1\nℹ pass 1\nℹ fail 0\n",
            "",
        ),
        (
            "dotnet test",
            "  Passed Shop.Tests.Adds [5 ms]\n",
            "Passed!  - Failed:     0, Passed:     1, Skipped:     0, Total:     1, Duration: 5 ms - Shop.dll (net8.0)\n",
            "  Failed Shop.Tests.Refunds [5 ms]\n",
        ),
    ] {
        let command = match command {
            "./run.sh" => "tool",
            c => c,
        };
        expect(command, &format!("{began}{rest}"), "pass", "");
        expect(command, began, "inconclusive", "began and did not end");
        if !red.is_empty() {
            expect(
                command,
                &format!("{began}{red}"),
                "inconclusive",
                red.trim(),
            );
        }
    }
    // Nothing of a runner that has a sum, or it is told to have none.
    for (command, out) in [
        (
            "tool",
            "✓ done\nPASS src/pay.test.js\n  ✔ adds\nlint (a.b) ... ok\n..\n1) read this\n",
        ),
        (
            "eslint .",
            "PASS src/pay.test.js\n    ✔ adds\n    1) fix this later\n",
        ),
        (
            "make lint",
            "    ✔ adds\n=== RUN   x\nx ... ok\n(FAILED - 1)\n",
        ),
        ("pytest -qq", ".. [100%]\n    ✔ adds\nPASS a.test.js\n"),
        (
            "pytest -qq -s",
            "x ... ok\ntest_a (test_a.TestA.test_a) ... FAIL\n.. [100%]\n",
        ),
        ("ruby lint.rb", "..F\n    ✔ adds\n"),
        ("python3 test_a.py", "..F\nx ... ok\n✓ done\n"),
        ("mvn -q test", ""),
        ("mvn -q test", "[INFO] Running shop.PayTest\n    ✔ adds\n"),
        ("mvn test", "[INFO] Running migrations\n"),
        ("mocha -R xunit", "    ✔ adds\n    1) first\n"),
        (
            "mocha --reporter=json",
            "    ✔ adds\n{\n  \"stats\": {\n    \"passes\": 1,\n    \"failures\": 0\n  }\n}\n",
        ),
        ("mocha --reporter dot", "\n\n  ․․\n\n  2 passing (5ms)\n"),
        ("mocha --reporter min", "\n\n  2 passing (5ms)\n"),
        // It is the test that prints here.
        ("mocha", "✔ done\n1) first\n"),
        (
            "jest --silent",
            "\nTest Suites: 1 passed, 1 total\nTests:       1 passed, 1 total\n",
        ),
        ("jest", "✓ done\nPASS\n"),
        ("jest --reporters=jest-junit", "PASS src/pay.test.js\n"),
        (
            "jest --json",
            "PASS src/pay.test.js\n{\"numFailedTests\":0,\"numPassedTests\":1}\n",
        ),
        (
            "vitest run --reporter=json",
            " ✓ pay.test.ts (2 tests) 4ms\n",
        ),
        (
            "vitest run --reporter=dot",
            "\n RUN  v3.0.1 /x\n\n··\n\n Test Files  1 passed (1)\n      Tests  2 passed (2)\n",
        ),
        ("rspec -f json", "adds (FAILED - 1)\n"),
        ("rspec --format documentation --out r.txt", "hello\n"),
        (
            "phpunit --no-results",
            "PHPUnit 11.5.2 by Sebastian Bergmann and contributors.\n\n",
        ),
        (
            "python3 -m unittest -v 2>&1 | tail -n 4",
            &format!("{unittest}{ran}"),
        ),
        (
            "python3 -m unittest -v 2>&1 | tail -n 9",
            &format!("{unittest}{ran}"),
        ),
        // Of `2>&1`, its first line comes last.
        (
            "bun test",
            "(pass) adds [0.1ms]\n\n 1 pass\n 0 fail\nRan 1 test across 1 file. [9.00ms]\nbun test v1.2.0 (b0ba)\n",
        ),
        // Others behind the sum.
        ("mocha", &format!("{mocha}{passing}✔ done\n")),
        (
            "jest",
            &format!("{jest}{total}{jest}{total}Ran all test suites.\n"),
        ),
    ] {
        expect(command, out, "pass", "");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// Of two runs, the sum of one stood for both; and what a long output leaves out
// has to be read for the sum, too.
// @req(CP-78)
#[test]
fn each_run_that_began_has_its_own_end() {
    let line = "test_a (test_a.TestA.test_a) ... ok\n";
    let unit = format!("{line}Ran 1 test in 0.001s\n\nOK\n");
    let jest = "PASS a.test.js\n\nTest Suites: 1 passed, 1 total\nTests:       1 passed, 1 total\n";
    let begun = "PASS a.test.js\n";
    // The outputs of unittest and of Jest, that by its last word.
    type Case<'a> = (&'a str, &'a str, &'a str, &'a str, bool);
    let cases: [Case<'_>; 11] = [
        ("python3 -m unittest -v && jest a", &unit, jest, "", true),
        ("python3 -m unittest -v && jest a", line, jest, "", false),
        ("python3 -m unittest -v && jest a", &unit, begun, "", false),
        ("jest a && python3 -m unittest -v", line, jest, "", false),
        ("jest a && jest b", "", jest, jest, true),
        ("jest a && jest b", "", jest, begun, false),
        ("jest a && jest b", "", begun, jest, false),
        // It says that it had no test.
        (
            "jest a && jest --passWithNoTests b",
            "",
            jest,
            "No tests found, exiting with code 0\n",
            true,
        ),
        // It prints no sum, and has none.
        ("jest --clearCache && jest a", "", jest, "Cleared\n", true),
        ("jest a && jest --reporters=x b", "", jest, "", true),
        // What a test of Jest started and did not wait for.
        ("jest a", "", &format!("{line}{jest}"), "", true),
    ];
    for (command, python, a, other, passes) in cases {
        let d = with_programs(&["python3"], command);
        d.write("bin/python3.out", python);
        d.write("bin/a.out", a);
        d.write("bin/other.out", other);
        d.write(
            "bin/jest",
            "#!/bin/sh\nfor w; do :; done\nf=other; [ \"$w\" = a ] && f=a\ncat \"${0%/*}/$f.out\"\n",
        );
        let r = d.report(&[]);
        let expected = if passes { "pass" } else { "inconclusive" };
        assert_eq!(
            r["verdict"],
            expected,
            "{command} {a:?} {other:?}: {}",
            gates(&r)
        );
    }
    // Go names the test, which is none of the project here.
    let begun = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\n";
    for (out, ended) in [
        (begun.to_string(), false),
        (
            format!("{begun}PASS\nok  \texample.com/pay\t0.002s\n"),
            true,
        ),
    ] {
        let d = with_programs(&["go"], "go test -v ./...");
        d.write("bin/go.out", &out);
        let r = d.report(&[]);
        let is_told = gates(&r).contains("began and did not end");
        assert_ne!(is_told, ended, "{out}: {}", gates(&r));
    }
    // 1 MiB of an output is kept: its start and its end.
    let much = "a line of the log of a test\n".repeat(40_000);
    for (out, passes) in [
        (format!("{line}{much}{much}{unit}"), true),
        (format!("{line}{much}{unit}{much}"), true),
        (format!("{much}{unit}{much}"), true),
        (format!("{line}{much}{much}"), false),
        (format!("{much}{line}{much}"), false),
        (format!("{much}{line}{much}{unit}"), true),
        // It has the sum of its run: this comes from a test, or is shown again.
        (format!("{unit}{much}{line}{much}"), true),
        (format!("{much}{unit}{line}{much}"), true),
        (format!("{much}{unit}{much}{line}"), true),
    ] {
        let d = with_programs(&["python3"], "python3 -m unittest -v");
        d.write("bin/python3.out", &out);
        let r = d.report(&[]);
        let expected = if passes { "pass" } else { "inconclusive" };
        let of: String = out.replace(&much, "[much]");
        assert_eq!(r["verdict"], expected, "{of:?}: {}", gates(&r));
    }
    // Of two runs, it is the second that did not end.
    for out in [
        format!("{unit}{much}{line}{much}"),
        format!("{much}{unit}{line}{much}"),
        format!("{much}{unit}{much}{line}"),
    ] {
        let twice = "python3 -m unittest -v a && python3 -m unittest -v";
        let d = with_programs(&["python3"], twice);
        d.write("bin/all.out", &out);
        d.write(
            "bin/python3",
            "#!/bin/sh\n[ \"$4\" = a ] || cat \"${0%/*}/all.out\"\n",
        );
        let r = d.report(&[]);
        let of: String = out.replace(&much, "[much]");
        assert_eq!(r["verdict"], "inconclusive", "{of:?}: {}", gates(&r));
    }
}

// Behind the sum of `rspec`, the `...` of RuboCop was a run of RSpec that did
// not end; and `phpunit --version` was a run of tests. As many sums as runs are
// enough, and fewer are not.
// @req(CP-78)
#[test]
fn what_comes_behind_the_last_sum_is_no_run_without_an_end() {
    let points = "..\n\nFinished in 0.002 seconds\n2 examples, 0 failures\n";
    let titles = "\nPay\n  adds\n\nFinished in 0.002 seconds\n2 examples, 0 failures\n";
    let cops = "Inspecting 3 files\n...\n\n3 files inspected, no offenses detected\n";
    let mocha = "\n\n  pay\n    ✔ adds\n\n\n  2 passing (5ms)\n\n";
    let size = "\n  ✔ dist/index.js\n    1) see this\n  Size: 3 kB\n";
    let node = "✔ adds (0.5ms)\nℹ tests 1\nℹ pass 1\nℹ fail 0\n";
    let bundle = "✔ bundle checked (12ms)\n";
    let dots = "..\n---\nRan 2 tests in 0.001s\n\nOK\n";
    let line = "test_a (t.A.test_a) ... ok\n";
    let unit = "test_a (t.A.test_a) ... ok\n---\nRan 1 test in 0.001s\n\nOK\n";
    let jest = "PASS a.test.js\n\nTest Suites: 1 passed, 1 total\nTests:       1 passed, 1 total\n";
    let pass = "PASS a.test.js\n";
    let vitest = " RUN  v3.0.1 /x\n\n ✓ pay.test.ts (2 tests) 4ms\n   ✓ adds 3ms\n\n Test Files  1 passed (1)\n      Tests  2 passed (2)\n";
    let banner = "PHPUnit 11.5.2 by Sebastian Bergmann and contributors.\n\n";
    let php = "PHPUnit 11.5.2 by Sebastian Bergmann and contributors.\n\n..\n\nOK (2 tests, 2 assertions)\n";
    let rails = "Run options: --seed 7\n\n# Running:\n\n..\n\n2 runs, 2 assertions, 0 failures, 0 errors, 0 skips\n";
    let mvn = "[INFO] Running shop.PayTest\n[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n";
    let running = "[INFO] Running shop.PayTest\n";
    let bun = "(pass) adds [0.1ms]\n\n 1 pass\n 0 fail\nRan 1 test across 1 file. [9.00ms]\n";
    let deno = "running 1 test from ./a.ts\nadds ... ok (1ms)\n\nok | 1 passed | 0 failed (5ms)\n";
    let nextest =
        "        PASS [   0.005s] x a\n     Summary [   0.005s] 1 test run: 1 passed, 0 skipped\n";
    let list = "a.test.js\n";
    let tail = |s: &str| format!("{dots}{s}");
    let (late, late_red) = (tail("...\n"), tail("..F\n"));
    // What `one` prints for `a` and for `b`, or another program for `b`.
    let cases: &[(&str, &str, &str, bool)] = &[
        ("rspec a && rubocop b", points, cops, true),
        ("rspec -fd a && rubocop b", titles, cops, true),
        (
            "rspec a && ruby b",
            points,
            "Run options: --seed 7\n\n..\n\n2 runs, 2 assertions, 0 failures, 0 errors, 0 skips\n",
            true,
        ),
        ("rspec a && rspec b", points, points, true),
        ("rspec a && rspec b", points, "..", false),
        ("rspec a && rubocop b", "..", cops, false),
        ("rspec a && rspec b && rubocop b", points, cops, false),
        ("mocha a && size-limit b", mocha, size, true),
        ("mocha a && vitest run b", mocha, vitest, true),
        (
            "mocha a && mocha b",
            mocha,
            "\n\n  pay\n    ✔ adds\n",
            false,
        ),
        (
            "mocha a && size-limit b",
            "\n\n  pay\n    ✔ adds\n",
            size,
            false,
        ),
        (
            "mocha a && mocha -R xunit c && size-limit b",
            mocha,
            size,
            true,
        ),
        ("npm test", mocha, size, true),
        ("npm test", "\n\n  pay\n    ✔ adds\n", size, false),
        ("node --test a && node b", node, bundle, true),
        ("node --test a && node b", "✔ adds (0.5ms)\n", bundle, false),
        (
            "node --test a && node --test --test-reporter=dot b",
            node,
            "..\n",
            true,
        ),
        ("node --test a && node --test b", node, bundle, false),
        ("python3 -m unittest a 2>&1", &late, "", true),
        ("python3 -m unittest a 2>&1", &late_red, "", true),
        ("python3 -m unittest a 2>&1", "...\n..", "", false),
        ("python3 -m unittest a && cat b", unit, line, true),
        // Not unittest says this.
        (
            "cat b && python3 -m unittest a",
            line,
            "No tests found\n",
            false,
        ),
        (
            "python3 -m unittest a && python3 -m unittest b",
            unit,
            line,
            false,
        ),
        ("jest a && cat b", jest, pass, true),
        ("jest a && jest b", jest, pass, false),
        (
            "if [ -e no ]; then jest c; else jest a; fi && cat b",
            jest,
            pass,
            true,
        ),
        ("rails test a && rubocop b", rails, cops, true),
        (
            "rails test a && rails test b",
            rails,
            "Run options: --seed 7\n\n# Running:\n\n..",
            false,
        ),
        ("mvn test a && cat b", mvn, running, true),
        ("mvn test a && mvn test b", mvn, running, false),
        (
            "mvn test a",
            "[INFO] Running a.ATest\n[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0\n[INFO] Running b.BTest\n",
            "",
            false,
        ),
        ("bun test a && cat b", bun, "(pass) adds [0.1ms]\n", true),
        (
            "bun test a && bun test b",
            bun,
            "(pass) adds [0.1ms]\n",
            false,
        ),
        (
            "deno test a && cat b",
            deno,
            "running 1 test from ./a.ts\n",
            true,
        ),
        (
            "deno test a && deno test b",
            deno,
            "running 1 test from ./a.ts\n",
            false,
        ),
        (
            "cargo nextest run a && cat b",
            nextest,
            "PASS [   0.005s] x a\n",
            true,
        ),
        // Of a runner that the command does not start.
        (
            "python3 -m unittest a && cat b",
            unit,
            "Run options: --seed 7\n",
            true,
        ),
        (
            "cat b && python3 -m unittest a",
            unit,
            "Run options: --seed 7\n",
            true,
        ),
        // A call that runs no test.
        (
            "phpunit --atleast-version 9 b && phpunit a",
            php,
            banner,
            true,
        ),
        ("phpunit a && phpunit --version b", php, banner, true),
        ("phpunit a && phpunit b", php, banner, false),
        (
            "phpunit --atleast-version 9 b && phpunit a && phpunit b",
            php,
            banner,
            false,
        ),
        ("jest --listTests b && jest a", jest, list, true),
        ("jest --listTests b; jest a | cat", jest, list, true),
        ("jest --listTests b; jest c | cat", jest, list, false),
        ("vitest list b && vitest run a", vitest, list, true),
        (
            "pytest --collect-only b > log; pytest a | cat",
            "2 passed in 0.01s\n",
            "",
            true,
        ),
        (
            "pytest --collect-only b > log; pytest c | cat",
            "",
            "",
            false,
        ),
    ];
    let mut wrong = Vec::new();
    for (command, a, b, passes) in cases {
        let programs = [
            "rspec",
            "rubocop",
            "ruby",
            "mocha",
            "size-limit",
            "vitest",
            "node",
            "python3",
            "jest",
            "rails",
            "mvn",
            "bun",
            "deno",
            "cargo",
            "phpunit",
            "pytest",
            "npm",
        ];
        let d = with_programs(&[], &command.replace("cat b", "cat bin/b.out"));
        for program in programs {
            d.write(
                &format!("bin/{program}"),
                "#!/bin/sh\ncd \"${0%/*}\"\nfor w; do case $w in a | b) cat $w.out ;; esac; done\nexit 0\n",
            );
        }
        d.write("bin/a.out", a);
        d.write("bin/b.out", b);
        d.write("bin/npm", "#!/bin/sh\ncd \"${0%/*}\"\ncat a.out b.out\n");
        d.write(
            "package.json",
            "{\"scripts\": {\"test\": \"mocha\", \"posttest\": \"size-limit\"}}\n",
        );
        let r = d.report(&[]);
        let expected = if *passes { "pass" } else { "inconclusive" };
        if r["verdict"] != expected {
            wrong.push(format!(
                "{command} {a:?} {b:?}: {} {}",
                r["verdict"],
                gates(&r)
            ));
        }
    }
    // What `go test -c` made says `PASS` at its end, and names no package.
    let begun = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\n";
    for (command, out, ended) in [
        (
            "go test -c -o t && tool -test.v",
            format!("{begun}PASS\n"),
            true,
        ),
        ("go test -c -o t && tool -test.v", begun.to_string(), false),
        (
            "go test -c -o t && tool -test.v",
            format!("PASS\n{begun}"),
            false,
        ),
        (
            "go test -c -o t && tool -test.v",
            "=== RUN   TestAdd\nPASS\n".into(),
            false,
        ),
        (
            "go test -c -o t && tool -test.v",
            format!("{begun}--- FAIL: TestB (0.00s)\nFAIL\n"),
            false,
        ),
        ("tool", "PASS\n".into(), true),
        (
            "go test -c -o t; tool -test.v; echo PASS",
            format!("{begun}--- FAIL: TestB (0.00s)\nFAIL\n"),
            false,
        ),
        // The line of the package is cut off, and with it whether it passed.
        (
            "tool | cat; go test -v . | cat",
            format!("{begun}PASS\n"),
            false,
        ),
        (
            "go test -v .",
            format!("{begun}PASS\nok  \tx/y\t0.002s\n"),
            true,
        ),
        // Any program prints `PASS`.
        ("python3 test_a.py; tool", "PASS\n".into(), false),
    ] {
        let d = with_programs(&["go", "python3", "tool"], command);
        let by = if command.contains("go test -v") {
            "go"
        } else {
            "tool"
        };
        d.write(&format!("bin/{by}.out"), &out);
        let r = d.report(&[]);
        let is_told = gates(&r).contains("The test command exited 0, but");
        if is_told == ended {
            wrong.push(format!("{command} {out:?}: {}", gates(&r)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// L4 to L6: the report said that Gradle wrote no results where it had read
// them, named an empty format, and told what limits a pass where there was none.
// @req(CP-78)
#[test]
fn a_report_says_of_a_pass_only_what_is_so() {
    let green = gradle_xml("").replace("addWorks()", "test_add");
    let green = green.replace("shop.ShopTest", "test_a");
    for (command, results, noted) in [
        ("gradle -q test", "results = [\"out/t/*.xml\"]", false),
        ("gradle -q test", "", true),
        // Which of the two wrote it is not known.
        (
            "gradle -q test && tool",
            "results = [\"out/t/*.xml\"]",
            true,
        ),
    ] {
        let d = with_programs(&["tool"], command);
        let toml = std::fs::read_to_string(d.path("codeproof.toml")).unwrap();
        let toml = toml.replace("[[req", &format!("{results}\n[[req"));
        d.write("codeproof.toml", &toml);
        d.write("green.xml", &green);
        d.write(
            "bin/gradle",
            "#!/bin/sh\nmkdir -p out/t && cat green.xml > out/t/TEST-a.xml\n",
        );
        let r = d.report(&[]);
        let limits = r["limitations"].to_string();
        assert_eq!(r["verdict"], "pass", "{command} {results}: {}", gates(&r));
        assert_eq!(
            limits.contains("Gradle wrote no results"),
            noted,
            "{limits}"
        );
        assert_eq!(
            limits.contains("a pass can be that of an earlier"),
            noted,
            "{limits}"
        );
    }
    let d = with_programs(&["gradle"], "gradle test");
    d.write(
        "bin/gradle.out",
        "> Task :test UP-TO-DATE\n\nBUILD SUCCESSFUL in 1s\n",
    );
    d.write("build/test-results/test/TEST-a.xml", &gradle_xml(FAILED));
    let shown = d.text(&["verify", ".", "--format", "markdown", "--no-cache"]);
    assert!(!shown.contains("(, "), "{shown}");
    assert!(
        shown.contains("in the results of an earlier run"),
        "{shown}"
    );
    for (command, out, verdict) in [
        ("if pytest; then echo ok; fi", "1 passed in 0.01s\n", "pass"),
        (
            "if pytest; then echo ok; fi",
            "1 failed in 0.01s\n",
            "inconclusive",
        ),
        ("! pytest", "1 failed in 0.01s\n", "fail"),
        ("pytest & wait", "1 failed in 0.01s\n", "inconclusive"),
        ("pytest & wait", "1 passed in 0.01s\n", "pass"),
    ] {
        let d = with_programs(&["pytest"], command);
        d.write("bin/pytest.out", out);
        let r = d.report(&[]);
        let limits = r["limitations"].to_string();
        assert_eq!(r["verdict"], verdict, "{command} {out}: {}", gates(&r));
        let is_told = limits.contains("The pass is by the sum");
        assert_eq!(is_told, verdict == "pass", "{command} {out}: {limits}");
    }
}

// Of `pnpm -r`, the red sum of one package was printed, and the green one of
// the last package counted.
// @req(CP-78)
#[test]
fn of_several_packages_every_sum_counts() {
    let (good, bad) = (
        "Tests:       1 passed, 1 total\n",
        "Tests:       1 failed, 1 passed, 2 total\n",
    );
    for command in [
        "pnpm -r --no-bail exec jest | tee log",
        "pnpm -r exec jest || true",
        "pnpm -r test || true",
        "pnpm --filter=./web test | cat",
        "npm test --workspaces | tee log",
        "npm exec --workspaces -- jest | tee log",
        "npx turbo run test --continue | tee log",
        "nx run-many -t test | tee log",
        "npx lerna run test || true",
        "yarn workspaces foreach -A run test | cat",
    ] {
        for (out, verdict) in [
            (format!("{bad}{good}"), "inconclusive"),
            (format!("{good}{good}"), "pass"),
            // What pnpm and npm print above it is no other run.
            (format!("\n> web@1.0.0 test\n> jest\n\n{good}"), "pass"),
        ] {
            let names = ["pnpm", "npm", "npx", "nx", "yarn"];
            let d = with_programs(&names, command);
            for name in names {
                d.write(&format!("bin/{name}.out"), &out);
            }
            let r = d.report(&[]);
            assert_eq!(r["verdict"], verdict, "{command} {out}: {}", gates(&r));
        }
    }
}

/// The lines that npm prints before a script.
fn npm(name: &str, script: &str) -> String {
    format!("\n> x@1.0.0 {name}\n> {script}\n\n")
}

// E2: only one echoed script was looked at, so a `pretest`, a second script or
// `--silent` was enough to lose an `|| true`. Now every script that the call
// starts is read, from the output or from package.json, and only the one with
// the runner counts. Of several packages or scripts at once (`-r`, Turborepo,
// `run-s`) none is opened: those need a sum.
// @req(CP-78)
#[test]
fn each_script_that_npm_starts_is_read() {
    type Scripts = &'static [(&'static str, &'static str)];
    let one = |dir: &str, scripts: Scripts| {
        let scripts: serde_json::Map<String, Value> = scripts
            .iter()
            .map(|(name, s)| (name.to_string(), Value::from(*s)))
            .collect();
        let package = serde_json::json!({ "name": "x", "scripts": scripts });
        (format!("{dir}package.json"), package.to_string())
    };
    let cases: &[(&str, Scripts, Scripts, bool)] = &[
        // The command, the scripts of the root and of `a/`, whether it counts.
        ("npm test", &[("test", "jest")], &[], true),
        ("npm test", &[("test", "jest || true")], &[], false),
        (
            "npm test",
            &[("test", "jest --maxWorkers=$(nproc)")],
            &[],
            true,
        ),
        (
            "npm test",
            &[("test", "jest --maxWorkers=$(nproc) || true")],
            &[],
            false,
        ),
        (
            "npm test",
            &[("pretest", "rm -f x || true"), ("test", "jest")],
            &[],
            true,
        ),
        (
            "npm test",
            &[("pretest", "echo pre"), ("test", "jest || true")],
            &[],
            false,
        ),
        (
            "npm test",
            &[("test", "jest || true"), ("posttest", "echo post")],
            &[],
            false,
        ),
        (
            "npm run lint && npm test",
            &[("lint", "eslint . || true"), ("test", "jest")],
            &[],
            true,
        ),
        (
            "npm run lint && npm test",
            &[("lint", "eslint ."), ("test", "jest; echo done")],
            &[],
            false,
        ),
        (
            "npm test",
            &[("test", "npm run unit"), ("unit", "jest")],
            &[],
            true,
        ),
        (
            "npm test",
            &[("test", "npm run unit"), ("unit", "jest || true")],
            &[],
            false,
        ),
        (
            "npm test",
            &[("test", "npm run unit || true"), ("unit", "jest")],
            &[],
            false,
        ),
        ("npm test --silent", &[("test", "jest || true")], &[], false),
        ("npm test --silent", &[("test", "jest")], &[], true),
        ("npm test -s | tee log", &[("test", "jest")], &[], false),
        ("npm test -- --ci", &[("test", "jest")], &[], true),
        (
            "npm_config_loglevel=silent npm test",
            &[("test", "jest || true")],
            &[],
            false,
        ),
        ("yarn test", &[("test", "jest || true")], &[], false),
        ("node --run test", &[("test", "jest || true")], &[], false),
        ("node --run test", &[("test", "jest")], &[], true),
        ("yarn -s test", &[("test", "jest")], &[], true),
        ("yarn jest || true", &[], &[], false),
        ("pnpm run test", &[("test", "jest || true")], &[], false),
        (
            "npm test --workspaces",
            &[],
            &[("test", "jest || true")],
            false,
        ),
        ("npm test --workspaces", &[], &[("test", "jest")], false),
        (
            "yarn workspaces run test",
            &[],
            &[("test", "jest || true")],
            false,
        ),
        ("pnpm -r test", &[], &[("test", "jest || true")], false),
        (
            "npm --prefix a test",
            &[],
            &[("test", "jest || true")],
            false,
        ),
        // Of which directory it is the script.
        (
            "npm test -s --prefix a",
            &[("test", "jest")],
            &[("test", "jest || true")],
            false,
        ),
        (
            "npm run -s test --prefix=a -- -q",
            &[("test", "jest || true")],
            &[("test", "jest")],
            true,
        ),
        (
            "env -C a npm test",
            &[("test", "jest")],
            &[("test", "jest || true")],
            false,
        ),
        (
            "cd -- a && npm test",
            &[("test", "jest")],
            &[("test", "jest || true")],
            false,
        ),
        (
            "cd -- a && npm test",
            &[("test", "jest || true")],
            &[("test", "jest")],
            true,
        ),
        (
            "cd \"$NONE\" && npm test",
            &[("test", "jest")],
            &[("test", "jest")],
            false,
        ),
        (
            "cd a && npm test",
            &[("test", "jest")],
            &[("test", "jest || true")],
            false,
        ),
        (
            "cd a && npm test",
            &[("test", "jest || true")],
            &[("test", "jest")],
            true,
        ),
        (
            "npm test",
            &[
                ("test", "run-s lint unit"),
                ("lint", "x || true"),
                ("unit", "jest"),
            ],
            &[],
            false,
        ),
        (
            "npm test",
            &[("test", "npm-run-all test:*"), ("test:a", "jest || true")],
            &[],
            false,
        ),
        (
            "npx turbo run test",
            &[("test", "turbo run test")],
            &[("test", "jest || true")],
            false,
        ),
        ("npx nx run-many -t test", &[], &[("test", "jest")], false),
        // A package that is not started: with a sum, it is not missed.
        ("pnpm -r test", &[], &[("test", "jest")], false),
        // Whether npm runs these is a setting, and with which shell.
        (
            "npm test",
            &[("pretest", "jest"), ("test", "echo")],
            &[],
            false,
        ),
        (
            "npm test --script-shell=/bin/true",
            &[("test", "jest")],
            &[],
            false,
        ),
    ];
    let mut wrong = Vec::new();
    for (command, root, below, credited) in cases {
        let d = with_programs(&["npm", "npx", "yarn", "pnpm", "node", "jest"], command);
        for (rel, text) in [one("", root), one("a/", below)] {
            d.write(&rel, &text);
        }
        let r = d.report(&[]);
        if (r["verdict"] == "pass") != *credited {
            wrong.push(format!("{command} {root:?} {below:?}: {}", gates(&r)));
        }
        // With a sum, all of them pass.
        for name in ["npm", "npx", "yarn", "pnpm", "node", "jest"] {
            d.write(
                &format!("bin/{name}.out"),
                "Tests:       1 passed, 1 total\n",
            );
        }
        let r = d.report(&[]);
        if r["verdict"] != "pass" {
            wrong.push(format!("with a sum: {command} {root:?}: {}", gates(&r)));
        }
    }
    // Where there is no package.json to read, what npm printed is.
    let printed: &[(&str, Scripts, bool)] = &[
        (
            "npm test",
            &[("pretest", "echo pre"), ("test", "jest || true")],
            false,
        ),
        (
            "npm test",
            &[("pretest", "x || true"), ("test", "jest")],
            true,
        ),
        (
            "make test",
            &[("lint", "x || true"), ("test", "jest")],
            true,
        ),
        (
            "make test",
            &[("lint", "eslint ."), ("test", "jest || true")],
            false,
        ),
        ("make test | tee log", &[("test", "jest")], false),
    ];
    for (command, scripts, credited) in printed {
        let d = with_programs(&["npm", "make"], command);
        let out: String = scripts.iter().map(|(n, s)| npm(n, s)).collect();
        d.write("bin/npm.out", &out);
        d.write("bin/make.out", &out);
        let r = d.report(&[]);
        if (r["verdict"] == "pass") != *credited {
            wrong.push(format!("printed: {command} {scripts:?}: {}", gates(&r)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A remote run is judged by the same rule.
// @req(CP-78)
#[test]
fn a_remote_run_without_a_sum_is_judged_by_the_same_rule() {
    for (command, verdict) in [
        ("./pytest -qq $(echo a) || true", "inconclusive"),
        ("./npm test", "inconclusive"),
        ("./pytest -qq $(echo a)", "pass"),
    ] {
        let d = Dir::new(&PY);
        d.write("tools/cmesh", CMESH);
        d.write("pytest", "#!/bin/sh\n");
        d.write("npm", "#!/bin/sh\n");
        d.write(
            "package.json",
            r#"{"scripts":{"pretest":"echo","test":"jest || true"}}"#,
        );
        d.write("codeproof.toml", &config(command, ""));
        d.commit();
        let o = d
            .command(&[
                "remote",
                ".",
                "-o",
                "remote.json",
                "--cmesh",
                "./tools/cmesh",
            ])
            .env("CMESH_STATE", d.0.path().join("state"))
            .env("CMESH_COORDINATOR", "127.0.0.1:1")
            .env("CMESH_FINGERPRINT", "aa".repeat(32))
            .env("CMESH_ADMIN_TOKEN", "none")
            .output()
            .unwrap();
        let text = std::fs::read_to_string(d.path("remote.json"))
            .unwrap_or_else(|_| panic!("{command}: {o:?}"));
        let r: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(r["checks"][0]["verdict"], verdict, "{command}: {r}");
    }
}

fn gradle_xml(refund: &str) -> String {
    let count = |t: &str| usize::from(refund.contains(t));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite name=\"shop.ShopTest\" tests=\"2\" skipped=\"{}\" failures=\"{}\" errors=\"0\" timestamp=\"{}\" hostname=\"vm\" time=\"0.136\">\n  <properties/>\n  <testcase name=\"refundWorks()\" classname=\"shop.ShopTest\" time=\"0.102\">{refund}</testcase>\n  <testcase name=\"addWorks()\" classname=\"shop.ShopTest\" time=\"0.032\"/>\n  <system-out><![CDATA[]]></system-out>\n  <system-err><![CDATA[]]></system-err>\n</testsuite>\n",
        count("<skipped"),
        count("<failure"),
        // A report of an earlier day is stale.
        jiff::Timestamp::now()
    )
}

const FAILED: &str = "\n    <failure message=\"org.opentest4j.AssertionFailedError: expected: &lt;4&gt; but was: &lt;5&gt;\" type=\"org.opentest4j.AssertionFailedError\">org.opentest4j.AssertionFailedError: expected: &lt;4&gt; but was: &lt;5&gt;\n</failure>\n  ";
const SKIPPED: &str = "\n    <skipped message=\"Assumption failed: assumption is not true\" type=\"org.opentest4j.TestAbortedException\">org.opentest4j.TestAbortedException: Assumption failed\n</skipped>\n  ";

// O2: with `ignoreFailures` the first run of Gradle was refused, and a second
// one, for which it only says UP-TO-DATE, passed. The results that Gradle
// keeps of a task are read against a test, and never for one.
// @req(CP-78)
#[test]
fn what_a_build_tool_did_not_run_again_is_no_new_proof() {
    let task = |path: &str, how: &str| {
        format!(
            "> Task :compileJava UP-TO-DATE\n> Task :testClasses UP-TO-DATE\n> Task {path}{how}\n\nBUILD SUCCESSFUL in 24s\n3 actionable tasks: 3 up-to-date\n"
        )
    };
    let here = "build/test-results/test/TEST-shop.ShopTest.xml";
    let smoke = "build/test-results/smoke/TEST-shop.ShopTest.xml";
    let core = "app/core/build/test-results/test/TEST-shop.ShopTest.xml";
    let (green, red, grey) = (gradle_xml(""), gradle_xml(FAILED), gradle_xml(SKIPPED));
    let up = || task(":test", " UP-TO-DATE");
    // The command, its output, a file, its text; the verdict, whether it is
    // told that nothing ran now, and what else is.
    type Case<'a> = (&'a str, String, &'a str, &'a str, &'a str, bool, &'a str);
    let cases: Vec<Case<'_>> = vec![
        ("gradle test", up(), here, &green, "pass", true, "--rerun-tasks"),
        ("gradle test", up(), here, &red, "fail", true, "refundWorks()"),
        ("gradle test", up(), here, &grey, "inconclusive", true, "--rerun-tasks"),
        ("gradle test", up(), "x.xml", &red, "pass", true, "no results were found"),
        (
            "gradle test",
            task(":test", " FROM-CACHE"),
            here,
            &red,
            "fail",
            true,
            "FROM-CACHE",
        ),
        (
            "gradle test",
            task(":app:core:test", " UP-TO-DATE"),
            core,
            &red,
            "fail",
            true,
            ":app:core:test",
        ),
        // The build is below the root.
        (
            "cd app && gradle test",
            task(":core:test", " UP-TO-DATE"),
            core,
            &red,
            "fail",
            true,
            ":core:test",
        ),
        // Of another task, or of one that ran: as before.
        (
            "gradle test",
            task(":core:test", " UP-TO-DATE"),
            here,
            &green,
            "pass",
            true,
            "no results were found",
        ),
        ("gradle test", task(":test", ""), here, &red, "pass", false, ""),
        ("gradle build", up().replace(":test ", ":jar "), here, &red, "pass", false, ""),
        // With `-q`, it names no task.
        ("gradle -q test", String::new(), here, &red, "fail", true, "--quiet"),
        ("gradle -q test", String::new(), here, &green, "pass", true, "--quiet"),
        ("gradle -q :test", String::new(), here, &green, "pass", true, "--quiet"),
        ("gradle -q check", String::new(), here, &red, "fail", true, "--quiet"),
        ("gradle build --quiet", String::new(), here, &green, "pass", true, "--quiet"),
        ("gradle -q smoke", String::new(), smoke, &red, "fail", true, "smoke"),
        (
            "gradle smoke",
            task(":smoke", " UP-TO-DATE"),
            smoke,
            &red,
            "fail",
            true,
            ":smoke",
        ),
        (
            "gradle assemble",
            task(":smoke", " UP-TO-DATE"),
            here,
            &red,
            "pass",
            false,
            "",
        ),
        // The results of another task are none of this one.
        ("gradle -q test", String::new(), smoke, &red, "pass", true, "test"),
        // As Turborepo and Nx document it.
        (
            "turbo run test",
            "web:test: cache hit, replaying logs 1a2b3c4d5e6f7a8b\nweb:test: Tests:       1 passed, 1 total\n".into(),
            here,
            "",
            "pass",
            true,
            "`--force`",
        ),
        (
            "turbo run test",
            "web:test: cache hit, suppressing logs 1a2b3c4d5e6f7a8b\n".into(),
            here,
            "",
            "inconclusive",
            true,
            "`turbo run test --force`",
        ),
        // The sum of one does not stand for the other.
        (
            "turbo run test",
            "web:test: cache hit, suppressing logs 1a2b3c4d5e6f7a8b\napi:test: cache miss, executing 1a2b3c4d5e6f7a8b\napi:test: Tests:       1 passed, 1 total\n".into(),
            here,
            "",
            "inconclusive",
            true,
            "`turbo run test --force`",
        ),
        (
            "turbo run test",
            "web:build: cache hit, suppressing logs 1a2b3c4d5e6f7a8b\nweb:test: cache miss, executing 1a2b3c4d5e6f7a8b\nweb:test: Tests:       1 passed, 1 total\n".into(),
            here,
            "",
            "pass",
            false,
            "",
        ),
        (
            "nx test web",
            "\n> nx run web:test  [local cache]\n\nTests:       1 passed, 1 total\n".into(),
            here,
            "",
            "pass",
            true,
            "`--skip-nx-cache`",
        ),
        (
            "nx test web",
            "\n> nx run web:test\n\nTests:       1 passed, 1 total\n".into(),
            here,
            "",
            "pass",
            false,
            "",
        ),
    ];
    let mut wrong = Vec::new();
    for (command, out, file, xml, verdict, noted, text) in cases {
        let d = with_programs(&["gradle", "turbo", "nx"], command);
        std::fs::create_dir_all(d.path("app")).unwrap();
        d.write("src/main/java/shop/Shop.java", "package shop;\npublic class Shop { public static int refund(int n) { return n - 1; } public static int add(int a, int b) { return a + b; } }\n");
        d.write("src/test/java/shop/ShopTest.java", "package shop;\nimport static org.junit.jupiter.api.Assertions.*;\nimport org.junit.jupiter.api.Test;\nclass ShopTest {\n  @Test void refundWorks() { assertEquals(4, Shop.refund(5)); }\n  @Test void addWorks() { assertEquals(3, Shop.add(1, 2)); }\n}\n");
        let toml = std::fs::read_to_string(d.path("codeproof.toml")).unwrap();
        let toml = toml
            .replace("a.py", "src/main/java/shop/Shop.java")
            .replace("test_add", "refundWorks");
        let of = toml.find("[[requirements]]").unwrap();
        let other = toml[of..]
            .replace("R-1", "R-2")
            .replace("refundWorks", "addWorks");
        d.write("codeproof.toml", &format!("{toml}{other}"));
        for name in ["gradle", "turbo", "nx"] {
            d.write(&format!("bin/{name}.out"), &out);
        }
        d.write(file, xml);
        // A run of before.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let f = std::fs::File::options().append(true).open(d.path(file));
        f.unwrap().set_modified(old).unwrap();
        let r = d.report(&[]);
        let notes = r["limitations"].to_string();
        let all = format!("{notes} {} {}", gates(&r), r["threshold_failures"]);
        // With `-q`, it does not say whether it ran.
        let is = if command.contains("-q") {
            "can be"
        } else {
            "is"
        };
        let is_noted = notes.contains(&format!("a pass {is} that of an earlier run"));
        if r["verdict"] != verdict || is_noted != noted || !all.contains(text) {
            wrong.push(format!("{command} {file} {out:?}: {} {all}", r["verdict"]));
        }
        // Of a test that passed before, it says nothing.
        let is_silent = gates(&r).contains("does not show what they printed");
        if verdict != "fail" && !is_silent && r["requirements"][1]["status"] != "verified" {
            wrong.push(format!(
                "{command} {file} {out:?}: {}",
                r["requirements"][1]
            ));
        }
        assert!(
            !r["test_run"]["observed_tests"]
                .to_string()
                .contains("addWorks"),
            "a pass of before was taken for one of now"
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// E5: `go test | go-junit-report -set-exit-code` was refused, as two programs
// could have written the results. The converter is none of them. Without the
// results a build error is still not known.
// @req(CP-78)
#[test]
fn a_converter_of_the_output_is_no_second_runner() {
    const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites tests=\"1\">\n\t<testsuite name=\"x/a\" tests=\"1\" failures=\"0\" errors=\"0\" id=\"0\" hostname=\"vm\" time=\"0.002\">\n\t\t<testcase name=\"test_add\" classname=\"test_a\" time=\"0.000\"></testcase>\n\t</testsuite>\n</testsuites>\n";
    let set = "go test -v ./... 2>&1 | go-junit-report -set-exit-code";
    let plain = "go test -v ./... 2>&1 | go-junit-report";
    for (command, results, xml, verdict) in [
        (format!("{set} > r.xml"), true, XML, "pass"),
        (format!("{set} > r.xml || exit 1"), true, XML, "pass"),
        // The converter failed to say anything, or nobody asked it.
        (format!("{set} > r.xml"), false, XML, "inconclusive"),
        (format!("{set} > r.xml; true"), true, "", "inconclusive"),
        (
            format!("{set} > r.xml || true; pytest"),
            true,
            XML,
            "inconclusive",
        ),
        // Without the option its results still name every failure.
        (format!("{plain} > r.xml"), false, XML, "inconclusive"),
    ] {
        let d = with_programs(&["go", "go-junit-report", "pytest"], &command);
        d.write("bin/go-junit-report.out", xml);
        if results {
            let toml = std::fs::read_to_string(d.path("codeproof.toml")).unwrap();
            let toml = toml.replace(
                "[[requirements]]",
                "results = [\"r.xml\"]\n[[requirements]]",
            );
            d.write("codeproof.toml", &toml);
        }
        let r = d.report(&[]);
        assert_eq!(r["verdict"], verdict, "{command} {results}: {}", gates(&r));
    }
}

// E4: `ctest | tee log` and others were not known as runners at all.
// @req(CP-78)
#[test]
fn more_runners_are_known_by_name() {
    const CTEST: &str = "1/1 Test #1: t ................................   Passed    0.00 sec\n\n100% tests passed, 0 tests failed out of 1\n\nTotal Test time (real) =   0.01 sec\n";
    const PROVE: &str = "t/a.t .. ok\nAll tests successful.\nFiles=1, Tests=2,  0 wallclock secs ( 0.02 usr +  0.00 sys =  0.02 CPU)\nResult: PASS\n";
    const MINITEST: &str = "1 runs, 1 assertions, 0 failures, 0 errors, 0 skips\n";
    const DOTNET: &str = "Passed!  - Failed:     0, Passed:     1, Skipped:     0, Total:     1, Duration: 4 ms - t.dll (net8.0)\n";
    let mut wrong = Vec::new();
    for (run, sum) in [
        ("ctest", CTEST),
        ("ctest --test-dir build -j4", CTEST),
        ("prove -l t", PROVE),
        ("rake test", MINITEST),
        ("rake test:models", MINITEST),
        ("bundle exec rake spec", "1 example, 0 failures\n"),
        ("rails test", MINITEST),
        ("dotnet test", DOTNET),
        ("nose2", "Ran 1 test in 0.000s\n\nOK\n"),
        ("bats tests", "1..1\nok 1 adds\n"),
        (
            "ava --tap",
            "TAP version 13\nok 1 - test_add\n1..1\n# tests 1\n# pass 1\n# fail 0\n",
        ),
        (
            "mix test",
            "Finished in 0.02 seconds (0.00s async, 0.02s sync)\n1 test, 0 failures\n",
        ),
        (
            "swift test",
            "Test run with 1 test passed after 0.001 seconds.\n",
        ),
    ] {
        let name = run.split(' ').next().unwrap();
        for (command, out, credited) in [
            (run.to_string(), "", true),
            (format!("{run} | tee log"), "", false),
            (format!("{run} || true"), "", false),
            (format!("{run} | tee log"), sum, true),
        ] {
            let d = with_programs(&[name], &command);
            d.write(&format!("bin/{name}.out"), out);
            let r = d.report(&[]);
            if (r["verdict"] == "pass") != credited {
                wrong.push(format!("{command} {out:?}: {} {}", r["verdict"], gates(&r)));
            }
        }
    }
    // They do something else, too.
    for command in [
        "rake db:migrate | cat",
        "rake db:test:prepare | cat",
        "rake RAILS_ENV=test db:seed | cat",
        "rails routes | cat",
        "dotnet build | cat",
    ] {
        let name = command.split(' ').next().unwrap();
        let r = with_programs(&[name], command).report(&[]);
        if r["verdict"] != "pass" {
            wrong.push(format!("{command}: {}", gates(&r)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// The sum of the last assembly, or of the tests alone, stood for the whole run
// although an earlier one failed, or the host of the tests crashed.
// @req(CP-78)
#[test]
fn a_good_sum_does_not_hide_what_failed_beside_it() {
    let dotnet = |word: &str, failed: usize| {
        format!(
            "{word}!  - Failed:     {failed}, Passed:     1, Skipped:     0, Total:     {}, Duration: 4 ms - t.dll (net8.0)\n",
            failed + 1
        )
    };
    let (good, bad) = (dotnet("Passed", 0), dotnet("Failed", 1));
    let aborted = "The active test run was aborted. Reason: Test host process crashed\n";
    let ctest = "1/2 Test #1: t ................................   Passed    0.00 sec\n2/2 Test #2: slow .............................***Not Run (Disabled)   0.00 sec\n\n100% tests passed, 0 tests failed out of 1\n";
    for (command, out, verdict, limit) in [
        ("dotnet test || true", good.repeat(2), "pass", ""),
        (
            "dotnet test || true",
            format!("{bad}{good}"),
            "inconclusive",
            "",
        ),
        (
            "dotnet test || true",
            format!("{aborted}{good}"),
            "inconclusive",
            "",
        ),
        // .NET's terminal logger, and gotestsum.
        (
            "dotnet test || true",
            "Test summary: total: 2, failed: 0, succeeded: 2, skipped: 0, duration: 0.6s\n".into(),
            "pass",
            "",
        ),
        (
            "dotnet test || true",
            "Test summary: total: 2, failed: 1, succeeded: 1, skipped: 0, duration: 0.6s\n".into(),
            "inconclusive",
            "",
        ),
        (
            "go test ./... || true",
            "DONE 3 tests, 1 skipped in 0.210s\n".into(),
            "pass",
            "",
        ),
        (
            "go test ./... || true",
            "DONE 3 tests, 1 failure in 0.210s\n".into(),
            "inconclusive",
            "",
        ),
        ("ava || true", "1 test passed\n".into(), "pass", ""),
        (
            "ava || true",
            "1 test passed\n1 uncaught exception\n".into(),
            "inconclusive",
            "",
        ),
        ("ctest", ctest.into(), "pass", "slow: CTest skipped it"),
    ] {
        let name = command.split(' ').next().unwrap();
        let d = with_programs(&[name], command);
        d.write(&format!("bin/{name}.out"), &out);
        let r = d.report(&[]);
        assert_eq!(r["verdict"], verdict, "{command} {out}: {}", gates(&r));
        let limits = r["limitations"].to_string();
        assert!(limits.contains(limit), "{command}: {limits}");
    }
}

// O5: the report of a workspace said INCONCLUSIVE of a member, and not why.
// @req(CP-78)
#[test]
fn a_workspace_says_why_a_member_did_not_pass() {
    let member = |command: &str| {
        format!(
            "{}[thresholds]\nrequire_all_requirements = true\n{}",
            config(command, ""),
            requirement("\"test_add\"")
        )
    };
    let d = Dir::new(&[(
        "codeproof.toml",
        "[project]\nname = \"all\"\n[workspace]\nmembers = [\"good\", \"bad\"]\n",
    )]);
    for name in ["good", "bad"] {
        for (rel, text) in PY {
            d.write(&format!("{name}/{rel}"), text);
        }
    }
    d.write("bad/pytest", "#!/bin/sh\n");
    d.write("good/codeproof.toml", &member("echo '1 passed in 0.01s'"));
    d.write("bad/codeproof.toml", &member("./pytest -qq || true"));
    let r = d.report(&[]);
    assert_eq!(r["verdict"], "inconclusive", "{r}");
    let (good, bad) = (&r["members"][0], &r["members"][1]);
    assert_eq!(good["verified"], 1, "{good}");
    assert_eq!(good["requirements"], 1, "{good}");
    assert_eq!(good["not_passed"], serde_json::json!([]), "{good}");
    assert!(
        !good["limitations"].as_array().unwrap().is_empty(),
        "{good}"
    );
    assert_eq!(bad["verified"], 0, "{bad}");
    let why = bad["not_passed"].to_string();
    assert!(
        why.contains("hides the exit code of `./pytest -qq`"),
        "{why}"
    );
    assert!(why.contains("R-1 is "), "{why}");
    for format in ["terminal", "markdown"] {
        let text = d.text(&["verify", ".", "--no-cache", "--format", format]);
        for part in [
            "| 1 of 1 |",
            "| 0 of 1 |",
            "bad, why it did not pass:",
            "hides the exit code of",
            "good, limitations:",
        ] {
            assert!(text.contains(part), "{format}: no {part:?} in {text}");
        }
        assert!(!text.contains("good, why it did not pass"), "{text}");
    }
}

// Each runner in a command is followed once: a long one must not take the
// square of its length, and one with too many ways is given up, and says so.
// @req(CP-78)
#[test]
fn a_long_command_is_read_in_bounded_time() {
    let many = "pytest -qq || true; ".repeat(1500);
    let ways: String = (0..40).map(|i| format!("tool && v{i}=1; ")).collect();
    let deep = format!("pytest {}", "$(".repeat(3000));
    let long = format!("pytest{}", " && true".repeat(5000));
    let runs = format!("{}true", "pytest x && ".repeat(2000));
    let ticks = format!("pytest {}", "`".repeat(3001));
    let ways = format!("pytest -qq; {ways} exit 0");
    // The runner stands behind what is looked at.
    let late = format!("{}pytest || true", "true;".repeat(24_000));
    for command in [many, ways, deep, long, runs, ticks, late] {
        let d = with_programs(RUNNERS, "true");
        d.write("run.sh", "#!/bin/sh\n");
        // It is read, and not run: `sh` is ours.
        d.write("bin/sh", "#!/bin/sh\nexit 0\n");
        let toml = format!("{}{}", config(&command, ""), requirement("\"test_add\""));
        d.write("codeproof.toml", &toml);
        let path = std::env::var("PATH").unwrap();
        let from = std::time::Instant::now();
        let o = d
            .command(&["verify", ".", "--format", "json", "--no-cache"])
            .env("PATH", format!("{}:{path}", d.path("bin").display()))
            .output()
            .unwrap();
        let took = from.elapsed();
        assert!(took.as_secs() < 60, "{took:?} for {}", &command[..40]);
        let r: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(r["verdict"], "inconclusive", "{}", gates(&r));
    }
    // Scripts that call others many times each, or one after another.
    let far: String = (0..40)
        .map(|i| format!("\"s{i}\": \"sh -c 'npm -s run s{}'\", ", i + 1))
        .collect();
    let packages = [
        format!(
            "\"test\": \"{}\", \"x\": \"{}\", \"y\": \"jest || true\"",
            "npm -s run x; ".repeat(900),
            "npm -s run y; ".repeat(900)
        ),
        format!(
            "\"test\": \"{}\", \"x\": \"{}\"",
            "npm -s run x; ".repeat(900),
            "[ a ] && jest; ".repeat(700)
        ),
        format!("\"test\": \"npm -s run s0\", {far} \"s40\": \"jest || true\""),
    ];
    for scripts in packages {
        let d = with_programs(&["npm"], "npm -s test");
        d.write("package.json", &format!("{{\"scripts\": {{{scripts}}}}}"));
        let from = std::time::Instant::now();
        let r = d.report(&[]);
        let took = from.elapsed();
        assert!(took.as_secs() < 30, "{took:?} for {}", &scripts[..40]);
        assert_eq!(r["verdict"], "inconclusive", "{}", gates(&r));
    }
}
