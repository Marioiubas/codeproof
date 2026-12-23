//! A run that ended well although no test ran.
//!
//! Runners say so in many ways, and exit 0 when a pattern matches nothing.
//! Only what a runner states counts: many set-ups print no numbers at all
//! (`mvn -q`, a silent reporter, a wrapper), and that says nothing. And the
//! whole output counts, as one module without tests is no news beside
//! another that ran some.

use regex::Regex;
use std::sync::LazyLock;

/// What a line says of the tests that ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    Ran,
    NoneRan,
}

fn some(ran: bool) -> Option<Says> {
    Some(if ran { Says::Ran } else { Says::NoneRan })
}

/// Whether the output says that no test ran, and nothing in it that some did.
pub(crate) fn no_test_ran(stdout: &str, stderr: &str) -> bool {
    let mut none = false;
    let (mut surefire, mut surefire_counts) = (false, false);
    for text in [stdout, stderr] {
        let text = crate::term::strip_ansi(text);
        for line in text.lines() {
            let line = line.trim();
            let from_go = go_json(line);
            let line = from_go.as_deref().unwrap_or(line).trim();
            // The logs of a task that ran before are not shown again.
            if line.contains("cache hit, suppressing logs") {
                return false;
            }
            surefire |= SUREFIRE_GOAL.is_match(line);
            surefire_counts |= line.contains("Tests run:");
            // With several packages, the name of one may stand before it.
            let without_name = [&*PACKAGE, &*PACKAGE_TASK]
                .into_iter()
                .filter_map(|p| p.find(line).map(|m| &line[m.end()..]));
            for line in std::iter::once(line).chain(without_name) {
                match says(line) {
                    Some(Says::Ran) => return false,
                    Some(Says::NoneRan) => none = true,
                    None => {}
                }
            }
        }
    }
    // Maven names the goal, and Surefire that finds no test says no more.
    none || (surefire && !surefire_counts)
}

/// Whether `go test -v` names no test, though packages passed: a `TestMain`
/// that never calls `m.Run`, say. Without `-v` Go names none in any case, and
/// what goes through a pipe or into a file is not all here.
pub(crate) fn go_named_no_test(command: &str, stdout: &str, stderr: &str) -> bool {
    let verbose = command.split(['\n', ';', '&']).any(|c| {
        let mut words = c.split_whitespace().skip_while(|w| *w != "go").skip(1);
        words.next() == Some("test")
            && words
                .take_while(|w| *w != "-args")
                .any(|w| matches!(w, "-v" | "-v=true" | "-test.v" | "--v" | "-json"))
    });
    if !verbose || command.contains(['|', '>', '`']) || command.contains("$(") {
        return false;
    }
    let mut passed = false;
    for text in [stdout, stderr] {
        let text = crate::term::strip_ansi(text);
        for line in text.lines() {
            let line = line.trim();
            let from_go = go_json(line);
            let line = from_go.as_deref().unwrap_or(line).trim();
            if GO_PACKAGE.is_match(line) {
                passed = true;
            } else if line.starts_with("=== RUN") || says(line) == Some(Says::Ran) {
                // By Go, or by another runner after it.
                return false;
            }
        }
    }
    passed
}

/// What Go would have printed without `-json`.
fn go_json(line: &str) -> Option<String> {
    if !(line.starts_with('{') && line.contains("\"Output\"")) {
        return None;
    }
    let event: serde_json::Value = serde_json::from_str(line).ok()?;
    Some(event.get("Output")?.as_str()?.to_string())
}

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}

// `api:test: ` of Turborepo, `[api]: ` of Yarn, `api-1  | ` of Docker Compose,
// and `packages/api test: ` of pnpm.
pattern!(PACKAGE, r"^(?:\[[^\]]+\]:?|\S+:|\S+ +\|) +");
pattern!(PACKAGE_TASK, r"^\S+ \S+: +");
// unittest. How many it skipped, which it says below, does not tell whether
// others ran: a class or a subtest that is skipped is not counted here.
pattern!(UNITTEST, r"^Ran (\d+) tests? in ");
pattern!(
    SUREFIRE_GOAL,
    r"^(\[INFO\] )?--- (maven-)?(surefire|failsafe)(-plugin)?:\S+:(test|integration-test)\b"
);
// Cargo.
pattern!(CARGO, r"^test result: \w+\. (\d+) passed; (\d+) failed\b");
pattern!(NEXTEST, r"^Summary \[.*\] +(\d+)(?:/\d+)? tests? run:");
// Go: `ok  	pkg	0.1s`, and `--- PASS: TestA`.
pattern!(GO_PACKAGE, r"^ok\s*\t\S+\t");
pattern!(GO_TEST, r"^--- (PASS|FAIL): \S");
// Node's own runner: in TAP `# pass 1`, in its spec reporter `ℹ pass 1`.
pattern!(NODE, r"^(?:#|ℹ) (pass|fail) +(\d+)$");
// Mocha: `1 passing (5ms)`.
pattern!(MOCHA, r"^(\d+) (passing|failing)\b");
// Jest: `Tests: 1 skipped, 2 passed, 3 total`; Vitest: `Tests  1 passed (1)`.
pattern!(JEST, r"^Tests:\s+(.*)\b\d+ total$");
pattern!(VITEST, r"^Tests  +(.*)\(\d+\)$");
pattern!(
    PASSED_OR_FAILED,
    r"\b(\d+) (?:passed|failed|errors?|xfailed|xpassed)\b"
);
// Pytest: `=== 1 passed, 2 deselected in 0.01s ===`.
pattern!(
    PYTEST,
    r"^(?:=+ )?(\d+ [a-z]+(?:, \d+ [a-z]+)*) in \d[\d.:]*s?\b"
);
pattern!(PLAYWRIGHT, r"^(\d+) passed \(");
// Minitest and test-unit.
pattern!(
    RUBY,
    r"^(\d+) (?:runs|tests), \d+ assertions, \d+ failures, \d+ errors(?:, (\d+) pendings, (\d+) omissions|, (\d+) skips)?"
);
pattern!(
    RSPEC,
    r"^(\d+) examples?, \d+ failures?(?:, (\d+) pending)?"
);
pattern!(
    PHPUNIT,
    r"^(?:OK \((\d+) tests?, |Tests: (\d+), Assertions: \d+)"
);
// Maven, without the counts of a single class being told from the sum.
pattern!(
    SUREFIRE,
    r"Tests run: (\d+), Failures: \d+, Errors: \d+, Skipped: (\d+)"
);
pattern!(GRADLE, r"^> Task :(?:\S+:)?(?:test|\w+Tests?)\b *(\S*)$");
pattern!(DOTNET, r"\bPassed: +(\d+)\b");
pattern!(DENO, r"^(?:ok|FAILED) \| (\d+) passed.* \| (\d+) failed\b");
pattern!(BUN, r"^Ran (\d+) tests? across ");
pattern!(XCTEST, r"^Executed (\d+) tests?, with ");
pattern!(SWIFT_TESTING, r"Test run with (\d+) tests? ");
pattern!(GTEST, r"^\[==========\] Running (\d+) tests? from ");
pattern!(CTEST, r"\d+ tests failed out of (\d+)$");
pattern!(
    SCALA,
    r"^(?:\[info\] )?Tests: succeeded (\d+), failed (\d+)"
);

/// Said of a run, or a part of it, in so many words.
const NONE: &[&str] = &[
    "collected 0 items",
    "no tests ran",
    "NO TESTS RAN",
    "[no test files]",
    "[no tests to run]",
    "No tests found, exiting with code 0",
    "No test files found, exiting with code 0",
    "No tests executed!",
    "No tests to run.",
    "Tests are skipped.",
    "No tests were executed",
    "No tests were found!!!",
    "No examples found.",
    "No test is available in ",
    "No test matches the given testcase filter",
];

/// Whether one of the numbers of `passed` and `failed` in `counts` is not 0.
fn any(counts: &str) -> bool {
    PASSED_OR_FAILED
        .captures_iter(counts)
        .any(|c| c[1].bytes().any(|b| b != b'0'))
}

fn says(line: &str) -> Option<Says> {
    if NONE.iter().any(|s| line.contains(s)) {
        return Some(Says::NoneRan);
    }
    let number = |c: &regex::Captures<'_>, i: usize| -> usize {
        c.get(i).map_or(0, |m| m.as_str().parse().unwrap_or(1))
    };
    // The first number is of the tests that ran.
    for p in [
        &*UNITTEST,
        &*NEXTEST,
        &*MOCHA,
        &*PLAYWRIGHT,
        &*DOTNET,
        &*BUN,
        &*XCTEST,
        &*SWIFT_TESTING,
        &*GTEST,
        &*CTEST,
    ] {
        if let Some(c) = p.captures(line) {
            return some(number(&c, 1) > 0);
        }
    }
    // Any of them is.
    for p in [&*CARGO, &*PHPUNIT, &*DENO, &*SCALA] {
        if let Some(c) = p.captures(line) {
            return some((1..c.len()).any(|i| number(&c, i) > 0));
        }
    }
    // The others are of tests that did not run after all.
    for p in [&*RUBY, &*RSPEC, &*SUREFIRE] {
        if let Some(c) = p.captures(line) {
            return some(number(&c, 1) > (2..c.len()).map(|i| number(&c, i)).sum());
        }
    }
    for p in [&*JEST, &*VITEST, &*PYTEST] {
        if let Some(c) = p.captures(line) {
            return some(any(&c[1]));
        }
    }
    if let Some(c) = NODE.captures(line) {
        // `fail 0` is said of any good run.
        return (&c[1] == "pass" || number(&c, 2) > 0).then(|| {
            if number(&c, 2) > 0 {
                Says::Ran
            } else {
                Says::NoneRan
            }
        });
    }
    if let Some(c) = GRADLE.captures(line) {
        // `UP-TO-DATE` and `FROM-CACHE` ran before.
        return some(!matches!(&c[1], "NO-SOURCE" | "SKIPPED"));
    }
    if GO_PACKAGE.is_match(line) || GO_TEST.is_match(line) {
        return Some(Says::Ran);
    }
    None
}
