//! What a run says of its failures when its exit code says that there are none.
//!
//! `pytest || true`, `… | tee log`, a script without `set -e`, or Maven with
//! `testFailureIgnore` exit 0 although tests failed. The exit code alone is
//! then no evidence, so everything that takes a run for a pass asks [`judge`]
//! (`verify`, `remote`, `mutate`), and all of them get the same answer.
//!
//! The rule: **the outermost runner decides, by its last sum.** No other line
//! does, whatever it looks like: tests of tools print the output of runners,
//! and programs log `payment failed`.
//!
//! - A sum is the line in which a runner counts its whole run (`1 failed, 4
//!   passed in 0.1s`). Without one, its marks for single tests stand in
//!   ([`Sum::weak`]): the points of `pytest -qq`, a TAP stream.
//! - Where the command starts one runner that is known by name, the sums of
//!   others are printed by its tests, and so are its own but the last one.
//!   Runners that print a sum for each package or binary are taken by all of
//!   them.
//! - Where it does more than that, or something that is not known (`make
//!   test`), each sum counts, but those between the first and the last line of
//!   a run that marks both (Cargo, pytest).
//! - A test that failed and then passed is a pass, with a note: the runner ran
//!   it again, or the command did (`pytest || pytest --lf`).
//! - What a results file lists as failed did. A complete one without a failure
//!   outweighs a foreign sum on the console.
//!
//! A failure that is found here never makes a verdict FAIL by itself: that
//! takes a mapped test that is named, or an exit code. It makes it
//! INCONCLUSIVE.

use crate::listing::{Shape, name_of, shape};
use crate::model::{ObservedTests, TestCase, TestKind, TestRunSummary};
use crate::zero_tests as lines;
use regex::Regex;
use std::sync::LazyLock;

/// The runners whose sums are read, as far as they have to be told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    Pytest,
    Unittest,
    /// Node's own, and what else prints TAP.
    Tap,
    Cargo,
    Nextest,
    Go,
    Jest,
    Vitest,
    Mocha,
    Ruby,
    Rspec,
    Phpunit,
    Playwright,
    Surefire,
    Gradle,
    Deno,
    Bun,
    /// Any other, by the place of its pattern in [`OTHERS`].
    Other(usize),
}

impl By {
    /// It prints a sum for each package, binary or module.
    fn has_many_sums(self) -> bool {
        matches!(
            self,
            Self::Cargo | Self::Go | Self::Surefire | Self::Gradle | Self::Other(_)
        )
    }

    /// It prints its sum to the standard error.
    fn on_stderr(self) -> bool {
        matches!(
            self,
            Self::Unittest | Self::Jest | Self::Nextest | Self::Bun
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sum {
    by: By,
    failed: usize,
    /// How many tests it counts.
    total: usize,
    /// Not a sum, but a single result, or the sum of a class. The next sum of
    /// the same runner knows better.
    weak: bool,
    line: String,
}

/// The sums in one stream of an output, in their order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sums {
    list: Vec<Sum>,
    /// The runs that have begun: whose, how many tests they said they have,
    /// and how many sums there were before.
    begun: Vec<(By, Option<usize>, usize)>,
    /// Where a part of the output was left out, by the number of sums before.
    cut_at: Option<usize>,
    /// What the lines before say of the next one.
    playwright: bool,
    dotnet: bool,
    unittest: bool,
    /// Tests that failed, as Bun and Playwright say before their sum.
    before: Option<(By, usize, String)>,
    /// A Go test has begun and not ended, and the program did not break off.
    in_go_test: bool,
}

/// What a run says of failures: the sums of both streams, and the command of
/// the one script that a package manager said it runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Failures {
    pub sums: [Sums; 2],
    pub script: Option<String>,
}

/// How many sums are kept. Of more, those without a failure are left out.
const MAX_SUMS: usize = 10_000;

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}

// `1 failed`, `2 failures`, `1 subtests failed`, `1 tests failed`.
pattern!(
    COUNT_FIRST,
    r"\b(\d+) (?:subtests? |tests? )?(?:failed|FAILED|failing|fail|failures?|errors?|timed out)\b"
);
// `Failures: 1`, `failures=1`, `unexpected successes=1`. An expected failure
// is none.
pattern!(
    COUNT_LAST,
    r"\b(expected )?(?:Failed|failed|Failures|failures|Errors|errors|unexpected successes)(?:: *|=| +)(\d+)\b"
);
pattern!(
    COUNT_ANY,
    r"\b(\d+) (?:subtests? )?(?:passed|failed|errors?|skipped|xfailed|xpassed|ignored|measured|deselected)\b"
);
pattern!(FIRST_NUMBER, r"\d+");
pattern!(CARGO_STARTS, r"^running (\d+) tests?$");
pattern!(PYTEST_STARTS, r"^=+ test session starts =+$");
pattern!(
    PYTEST_COLLECTS,
    r"^(?:collecting (?:\.\.\. )?)?collected (\d+) items?\b"
);
pattern!(UNITTEST_FAILED, r"^FAILED \((?:[a-z ]+=\d+(?:, )?)+\)$");
pattern!(NODE_CANCELLED, r"^(?:#|ℹ|<!--) cancelled +(\d+)(?: -->)?$");
// Of a test that is still to be done, and of a skipped one, `not ok` is none.
pattern!(TAP_FAILED, r"^not ok \d+\b");
pattern!(SPEC_FAILED, r"^✖ .+ \(\d+(?:\.\d+)?ms\)$");
pattern!(GO_FAILED, r"^FAIL\t\S+(?:\t| \[)");
pattern!(GO_ENDS, r"^--- (?:PASS|FAIL|SKIP): ");
pattern!(GO_BREAKS_OFF, r"^(?:exit status \d|panic: |signal: )");
pattern!(JEST_SUITES, r"^Test Suites:\s+.*\b\d+ total$");
pattern!(
    VITEST_REST,
    r"^(?:Test Files  +.*\(\d+\)|Errors  +\d+ errors?)$"
);
pattern!(JEST_JSON, r#""numFailedTests": ?(\d+)"#);
pattern!(
    MOCHA_JSON,
    r#"^(?:"failures": (\d+),?|\["end",\{.*"failures": ?(\d+).*)$"#
);
pattern!(GRADLE_SUM, r"^\d+ tests? completed, \d+ failed\b");
pattern!(PLAYWRIGHT_FAILED, r"^(\d+) (?:failed|interrupted)$");
pattern!(BUN_FAILED, r"^(\d+) fail$");
pattern!(PHPUNIT_OK, r"^OK(?: \(|, but )");
pattern!(DOTNET_TWO_LINES, r"^(?:Passed|Failed): +\d+$");

/// Runners that no command is known for, each with the line that sums up.
static OTHERS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // .NET, CTest, Scala, XCTest, Swift, GoogleTest.
        r"^(?:Passed|Failed)! +- Failed: ",
        r"\d+ tests failed out of \d+$",
        r"^(?:\[\w+\] )?Tests: succeeded \d+, failed \d+",
        r"^Executed \d+ tests?, with ",
        r"\bTest run with \d+ tests? (?:in \d+ suites? )?(?:passed|failed) after ",
        r"^\d+ FAILED TESTS?$",
        // Karma, Cucumber, behave, busted, ExUnit, AVA.
        r"^Executed \d+ of \d+ ",
        r"^\d+ scenarios? \(.*\)$",
        r"^\d+ scenarios? passed, \d+ failed",
        r"^\d+ success(?:es)? / \d+ failures? / \d+ errors?",
        r"^(?:\d+ (?:doctests?|properties|property), )*\d+ tests?, \d+ failures?\b",
        r"^\d+ tests? (?:passed|failed)$",
        // Prove.
        r"^Result: (?:PASS|FAIL)$",
    ]
    .iter()
    .map(|p| Regex::new(p).expect("a pattern"))
    .collect()
});

/// A word of each line that is read here and by no rule of `zero_tests`, so
/// that these are found in a part of the output that is not kept, too.
pub(crate) const WORDS_OF_SUMS: &[&str] = &[
    "running ",
    " test session starts ",
    "FAILED",
    "FAIL\t",
    "=== RUN",
    "--- SKIP",
    "exit status ",
    "panic: ",
    "signal: ",
    " cancelled ",
    "not ok ",
    "\u{2716} ",
    "Test Suites:",
    "Test Files ",
    "Errors ",
    "numFailedTests",
    "\"failures\"",
    " completed, ",
    " interrupted",
    " fail",
    "Failed: ",
    "Total tests: ",
    "OK, but ",
    " failures",
    "Result: ",
];

static ANY_WORD: LazyLock<Regex> = LazyLock::new(|| {
    let more = [
        " passed",
        "Passed",
        "Tests",
        "Ran ",
        "# pass",
        "\u{2139} ",
        "<!-- ",
        "ok\t",
        "ok \t",
        "ok  \t",
        " passing",
        " assertions",
        " example",
        "OK (",
        " tests failed",
        "Executed ",
        "Test run with",
        "scenario",
        " / ",
        "%]",
        "> Task :",
        "Running ",
        "--- PASS",
        "--- FAIL",
        "collected ",
        "test result:",
        " run:",
        "<testsuite",
    ];
    let all = WORDS_OF_SUMS.iter().chain(&more).map(|w| regex::escape(w));
    Regex::new(&all.collect::<Vec<_>>().join("|")).expect("a pattern")
});

fn number(text: &str) -> usize {
    // One that is too long to be read is not zero.
    text.parse().unwrap_or(1)
}

/// How many tests failed by the words of a sum.
fn failures_in(line: &str) -> usize {
    let first = COUNT_FIRST.captures_iter(line).map(|c| number(&c[1]));
    let last = COUNT_LAST
        .captures_iter(line)
        .filter(|c| c.get(1).is_none())
        .map(|c| number(&c[2]));
    first.chain(last).fold(0, usize::saturating_add)
}

fn total_of(line: &str) -> usize {
    let all: Vec<usize> = COUNT_ANY
        .captures_iter(line)
        .map(|c| number(&c[1]))
        .collect();
    if all.is_empty() {
        FIRST_NUMBER.find(line).map_or(0, |m| number(m.as_str()))
    } else {
        all.into_iter().fold(0, usize::saturating_add)
    }
}

impl Sums {
    /// Reads one line, without its colours and the space around it.
    pub(crate) fn read(&mut self, line: &str) {
        if !ANY_WORD.is_match(line) {
            return;
        }
        // With several packages, their name may stand before it.
        let without_name = lines::without_name(line);
        for line in std::iter::once(line).chain(without_name) {
            if self.read_plain(line) {
                return;
            }
        }
    }

    /// Whether the line says something of the run.
    fn read_plain(&mut self, line: &str) -> bool {
        let count = |c: regex::Captures<'_>| number(&c[1]);
        if let Some(n) = CARGO_STARTS.captures(line).map(count) {
            self.begin(By::Cargo, Some(n));
        } else if PYTEST_STARTS.is_match(line) {
            self.begin(By::Pytest, None);
        } else if let Some(n) = PYTEST_COLLECTS.captures(line).map(count) {
            if let Some((By::Pytest, has, _)) = self.begun.last_mut() {
                *has = Some(n);
            }
        } else if lines::CARGO.is_match(line) {
            self.sum(By::Cargo, line, failures_in(line));
        } else if lines::PYTEST.is_match(line) {
            self.sum(By::Pytest, line, failures_in(line));
        } else if let Some(c) = lines::PYTEST_POINTS.captures(line) {
            let failed = c[1].bytes().filter(|b| matches!(b, b'F' | b'E')).count();
            self.weak(By::Pytest, line, failed);
        } else if lines::UNITTEST.is_match(line) {
            self.sum(By::Unittest, line, 0);
            self.unittest = true;
        } else if self.unittest && UNITTEST_FAILED.is_match(line) {
            self.also(By::Unittest, line, failures_in(line).max(1));
        } else {
            return self.read_script(line) || self.read_build(line);
        }
        true
    }

    /// The runners of JavaScript, Ruby and PHP.
    fn read_script(&mut self, line: &str) -> bool {
        let count = |c: regex::Captures<'_>| number(&c[1]);
        if let Some(c) = lines::NODE.captures(line) {
            match &c[1] {
                "pass" => self.sum(By::Tap, line, 0),
                _ => self.also(By::Tap, line, number(&c[2])),
            }
        } else if let Some(n) = NODE_CANCELLED.captures(line).map(count) {
            self.also(By::Tap, line, n);
        } else if TAP_FAILED.is_match(line) {
            self.weak(
                By::Tap,
                line,
                usize::from(!lines::TAP_NO_RUN.is_match(line)),
            );
        } else if SPEC_FAILED.is_match(line) {
            // Node's `dot` has no sum, and lists these. One that is still to
            // be done has a mark behind it.
            self.weak(By::Tap, line, 1);
        } else if JEST_SUITES.is_match(line) {
            self.sum(By::Jest, line, failures_in(line));
        } else if lines::JEST.is_match(line) {
            // A file that cannot be loaded has no test that fails.
            let suites = matches!(self.list.last(), Some(s) if s.line.starts_with("Test Suites:"));
            match suites {
                true => self.also(By::Jest, line, failures_in(line)),
                false => self.sum(By::Jest, line, failures_in(line)),
            }
        } else if VITEST_REST.is_match(line) {
            match line.starts_with("Test Files") {
                true => self.sum(By::Vitest, line, failures_in(line)),
                false => self.also(By::Vitest, line, failures_in(line)),
            }
        } else if lines::VITEST.is_match(line) {
            let files = matches!(self.list.last(), Some(s) if s.line.starts_with("Test Files"));
            match files {
                true => self.also(By::Vitest, line, failures_in(line)),
                false => self.sum(By::Vitest, line, failures_in(line)),
            }
        } else if let Some(n) = JEST_JSON.captures(line).map(count) {
            self.sum(By::Jest, &format!("\"numFailedTests\": {n}"), n);
        } else if let Some(c) = MOCHA_JSON.captures(line) {
            let n = c.get(1).or(c.get(2)).map_or(0, |m| number(m.as_str()));
            self.sum(By::Mocha, &format!("\"failures\": {n}"), n);
        } else if let Some(c) = lines::MOCHA.captures(line) {
            match &c[2] {
                "passing" => self.sum(By::Mocha, line, 0),
                _ => self.also(By::Mocha, line, number(&c[1])),
            }
        } else if lines::RUBY.is_match(line) {
            self.sum(By::Ruby, line, failures_in(line));
        } else if lines::RSPEC.is_match(line) {
            self.sum(By::Rspec, line, failures_in(line));
        } else if lines::PHPUNIT.is_match(line) || PHPUNIT_OK.is_match(line) {
            self.sum(By::Phpunit, line, failures_in(line));
        } else if lines::PLAYWRIGHT_STARTS.is_match(line) {
            self.playwright = true;
        } else if let Some(n) = PLAYWRIGHT_FAILED.captures(line).map(count) {
            if self.playwright {
                self.sum(By::Playwright, line, n);
            }
            self.before = Some((By::Playwright, n, line.to_string()));
        } else if lines::PLAYWRIGHT.is_match(line) {
            // What failed stands above.
            match self.before.take() {
                Some((By::Playwright, ..)) if self.playwright => {}
                Some((By::Playwright, n, line)) => self.sum(By::Playwright, &line, n),
                _ => self.sum(By::Playwright, line, 0),
            }
            self.playwright = false;
        } else if lines::DENO.is_match(line) {
            self.sum(By::Deno, line, failures_in(line));
        } else if let Some(n) = BUN_FAILED.captures(line).map(count) {
            self.before = Some((By::Bun, n, line.to_string()));
        } else if lines::BUN.is_match(line) {
            match self.before.take() {
                Some((By::Bun, n, line)) => self.sum(By::Bun, &line, n),
                _ => self.sum(By::Bun, line, 0),
            }
        } else {
            return false;
        }
        true
    }

    /// Go, nextest, the builds of the JVM, and all others.
    fn read_build(&mut self, line: &str) -> bool {
        if lines::NEXTEST.is_match(line) {
            self.sum(By::Nextest, line, failures_in(line));
        } else if line.starts_with("=== RUN") {
            self.in_go_test = true;
        } else if GO_ENDS.is_match(line) {
            self.in_go_test = false;
            if line.starts_with("--- FAIL") {
                self.weak(By::Go, line, 1);
            }
        } else if GO_BREAKS_OFF.is_match(line) {
            // Such a program does not say how its test ended.
            self.in_go_test = false;
        } else if GO_FAILED.is_match(line) || lines::GO_PACKAGE.is_match(line) {
            // Within a test it is what the test prints.
            if !self.in_go_test {
                self.sum(By::Go, line, usize::from(line.starts_with("FAIL")));
            }
        } else if lines::SUREFIRE.is_match(line) {
            // With its time it is the sum of a class, which is run again if
            // Surefire is told to.
            match line.contains("Time elapsed") {
                true => self.weak(By::Surefire, line, failures_in(line)),
                false => self.sum(By::Surefire, line, failures_in(line)),
            }
        } else if GRADLE_SUM.is_match(line) {
            self.sum(By::Gradle, line, failures_in(line));
        } else if let Some(c) = lines::GRADLE.captures(line) {
            self.sum(By::Gradle, line, usize::from(&c[1] == "FAILED"));
        } else if line.starts_with("Total tests: ") {
            self.dotnet = true;
        } else if self.dotnet && DOTNET_TWO_LINES.is_match(line) {
            self.sum(By::Other(0), line, failures_in(line));
        } else if let Some(i) = OTHERS.iter().position(|p| p.is_match(line)) {
            let bare = [" failed after ", " ERROR", "Result: FAIL"];
            let bare = bare.iter().any(|w| line.contains(w));
            let failed = failures_in(line).max(usize::from(bare));
            self.sum(By::Other(i), line, failed);
        } else {
            return false;
        }
        true
    }

    fn begin(&mut self, by: By, tests: Option<usize>) {
        // What is nested deeper than that is no run of tests.
        if self.begun.len() < 1000 {
            self.begun.push((by, tests, self.list.len()));
        }
    }

    fn push(&mut self, sum: Sum) {
        if self.list.len() >= MAX_SUMS && self.list.last().is_some_and(|s| s.failed == 0) {
            self.list.pop();
        }
        if self.list.len() < 2 * MAX_SUMS {
            self.list.push(sum);
        }
    }

    fn sum(&mut self, by: By, line: &str, failed: usize) {
        let total = total_of(line);
        self.end(by, line, total);
        self.unittest = false;
        self.push(Sum {
            by,
            failed,
            total,
            weak: false,
            line: line.chars().take(200).collect(),
        });
    }

    /// Leaves out what the run printed that ends with this sum. Its first
    /// line says how many tests it has: so it is told from that of a run
    /// within it, or beside it.
    fn end(&mut self, by: By, line: &str, total: usize) {
        if by == By::Pytest && !line.starts_with('=') {
            return;
        }
        let same = |b: &(By, Option<usize>, usize)| b.0 == by;
        let exact = self
            .begun
            .iter()
            .rposition(|b| same(b) && b.1 == Some(total));
        // pytest counts an error on top, and stops early if told to.
        let any = || {
            self.begun
                .iter()
                .rposition(same)
                .filter(|_| by == By::Pytest)
        };
        if let Some(i) = exact.or_else(any) {
            let from = self.begun[i].2;
            self.begun.truncate(i);
            self.list.truncate(from);
            if self.cut_at.is_some_and(|at| at >= from) {
                self.cut_at = None;
            }
        }
    }

    /// Adds to the last sum what the same runner says in a line of its own.
    fn also(&mut self, by: By, line: &str, failed: usize) {
        let last = self.list.last_mut().filter(|s| s.by == by && !s.weak);
        match last {
            Some(last) if failed > last.failed => {
                last.failed = failed;
                last.line = line.chars().take(200).collect();
            }
            Some(_) => {}
            None => self.sum(by, line, failed),
        }
        self.unittest = false;
    }

    fn weak(&mut self, by: By, line: &str, failed: usize) {
        if failed == 0 {
            return;
        }
        match self.list.last_mut().filter(|s| s.by == by && s.weak) {
            Some(last) => last.failed = last.failed.saturating_add(failed),
            None => self.push(Sum {
                by,
                failed,
                total: 0,
                weak: true,
                line: line.chars().take(200).collect(),
            }),
        }
    }

    /// A part of the output was left out here.
    pub(crate) fn cut_here(&mut self) {
        self.cut_at = Some(self.list.len());
    }

    /// Puts in what the part says that was left out.
    pub(crate) fn fill(&mut self, part: &Self) {
        // Else it is within a run whose sum is there.
        if let Some(at) = self.cut_at.take() {
            self.list.splice(at..at, part.list.iter().cloned());
        }
    }

    /// The sums, and of the single results those without one.
    fn told(&self) -> Vec<&Sum> {
        let mut out: Vec<&Sum> = Vec::new();
        for s in &self.list {
            if !s.weak {
                out.retain(|o| !(o.weak && o.by == s.by));
            }
            out.push(s);
        }
        out
    }
}

/// The runner that a command starts, if it is one that is known here.
fn runner_of(words: &[String]) -> Option<By> {
    let mut words = words.iter().map(String::as_str).peekable();
    while let Some(word) = words.next() {
        return Some(match name_of(word) {
            "pytest" | "py.test" => By::Pytest,
            "unittest" => By::Unittest,
            "jest" => By::Jest,
            "vitest" => By::Vitest,
            "mocha" => By::Mocha,
            "rspec" => By::Rspec,
            "phpunit" => By::Phpunit,
            "playwright" => By::Playwright,
            "mvn" | "mvnw" => By::Surefire,
            "gradle" | "gradlew" => By::Gradle,
            "node" if words.any(|w| w == "--test") => By::Tap,
            "node" => return None,
            "cargo" => match words.find(|w| !w.starts_with(['-', '+'])) {
                Some("test" | "t") => By::Cargo,
                Some("nextest") => By::Nextest,
                _ => return None,
            },
            "go" if words.peek() == Some(&"test") => By::Go,
            "deno" if words.peek() == Some(&"test") => By::Deno,
            "bun" if words.peek() == Some(&"test") => By::Bun,
            "npx" | "bunx" | "env" | "time" | "exec" | "poetry" | "pipenv" | "uv" | "pdm"
            | "hatch" | "run" | "bundle" | "coverage" | "-m" => continue,
            python if python.starts_with("python") => continue,
            _ if word.contains('=') => continue,
            _ => return None,
        });
    }
    None
}

/// What is found of a run that exited 0.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// What failed, if anything did, in words for a report.
    pub failed: Option<String>,
    /// Tests that failed and then passed.
    pub again: Vec<String>,
}

/// How the text of a gate begins that is about such a run: whoever reads a
/// saved report knows it by this.
pub(crate) const GATE: &str = "The test command exited 0, but ";

/// Said where it is not known which runner the command starts.
const IN_OUTPUT: &str = "a runner in its output reports failures";

/// The gate of a saved report that is about such a run.
pub(crate) fn gate_in(gates: &[String]) -> Option<&String> {
    gates.iter().find(|g| g.starts_with(GATE))
}

impl Outcome {
    /// The gate, and what to do.
    pub(crate) fn gate(&self) -> Option<String> {
        self.failed.as_ref().map(|failed| {
            let printed = match failed.starts_with(IN_OUTPUT) {
                true => ". If a test only printed that line, name the runner itself in `test_command`",
                false => "",
            };
            format!(
                "{GATE}{failed}. Fix the test or take it out of the test command, and let that end with the exit code of its runner (no `|| true`, `;` or pipe behind it, no setting that ignores failures){printed}"
            )
        })
    }

    pub(crate) fn note(&self) -> Option<String> {
        (!self.again.is_empty()).then(|| {
            format!(
                "Test(s) that failed at first passed when they were run again, and count as passed: {}.",
                some_of(&self.again)
            )
        })
    }
}

fn some_of(names: &[String]) -> String {
    let shown = names.iter().take(5).map(String::as_str);
    let mut text = shown.collect::<Vec<_>>().join(", ");
    if names.len() > 5 {
        text.push_str(&format!(" and {} more", names.len() - 5));
    }
    text
}

/// Judges a run elsewhere, of which only the output is here.
pub(crate) fn judge_text(
    command: &str,
    root: Option<&std::path::Path>,
    stdout: &str,
    stderr: &str,
) -> Outcome {
    let said = lines::said(root, stdout, stderr).into_failures();
    let mut observed = crate::observed::parse_observed_tests_in(root, stdout, stderr, true);
    judge(command, &said, observed.as_mut(), &[])
}

/// Judges the run of the suite, which exited 0.
pub(crate) fn judge_summary(run: &mut TestRunSummary, tests: &[TestCase]) -> Outcome {
    judge(
        &run.command,
        &run.failures,
        run.observed_tests.as_mut(),
        tests,
    )
}

/// Judges a run that exited 0, by what it printed and by its results. Takes
/// out of the results what they say of an earlier try of a test, and the
/// failures of runners that a test started.
pub(crate) fn judge(
    command: &str,
    said: &Failures,
    mut observed: Option<&mut ObservedTests>,
    tests: &[TestCase],
) -> Outcome {
    let mut kind = shape(command);
    // `npm test` is what it says that it runs.
    if let (Shape::One(words), Some(script)) = (&kind, &said.script)
        && runner_of(words).is_none()
    {
        kind = shape(script);
    }
    let own = match &kind {
        Shape::One(words) | Shape::Again(words) => runner_of(words),
        Shape::Several => None,
    };
    let ran_again = matches!(kind, Shape::Again(_));
    let again = observed.as_deref_mut().map_or_else(Vec::new, |o| {
        take_out_reruns(o, |name| ran_again || is_one_test(name, tests))
    });

    let told = said.sums.each_ref().map(Sums::told);
    let mut failing: Vec<&Sum> = Vec::new();
    // The runner's own sums are there, and count no failure.
    let mut clean = false;
    let mut first_try = false;
    let of_own: Vec<&Sum> = own.map_or_else(Vec::new, |by| {
        let from = |i: usize| told[i].iter().copied().filter(move |s| s.by == by);
        let mut sums: Vec<&Sum> = from(usize::from(!by.on_stderr())).collect();
        sums.extend(from(usize::from(by.on_stderr())));
        sums
    });
    if let (Some(by), Some(last)) = (own, of_own.last()) {
        let ignores_failures = matches!(by, By::Surefire | By::Gradle);
        if by.has_many_sums() && !(ran_again && !ignores_failures) {
            failing.extend(of_own.iter().filter(|s| s.failed > 0));
        } else if last.failed > 0 {
            failing.push(last);
        }
        clean = failing.is_empty();
        first_try = ran_again && of_own.iter().any(|s| s.failed > 0) && clean;
    } else {
        failing.extend(told.iter().flatten().filter(|s| s.failed > 0));
    }
    // `make test || make test`: the same sum again, without the failure.
    if ran_again && !clean {
        let all: Vec<&Sum> = told.iter().flatten().copied().collect();
        failing.retain(|f| {
            let at = all.iter().position(|s| std::ptr::eq(*s, *f)).unwrap_or(0);
            let passed = |s: &&&Sum| s.by == f.by && s.failed == 0 && s.total == f.total;
            f.weak || !all[at..].iter().any(|s| passed(&s))
        });
        first_try = failing.is_empty();
    }
    // A sum counts the failures of tests that then passed, unless it is the
    // last one of a runner that counts each test once.
    failing.retain(|f| {
        let counts_tries = f.by == By::Gradle;
        let is_last = told.iter().any(|t| {
            t.iter()
                .rfind(|s| s.by == f.by)
                .is_some_and(|s| std::ptr::eq(*s, *f))
        });
        let explained = !again.is_empty() && f.failed <= again.len();
        !(explained && (counts_tries || !is_last))
    });

    let mut in_files: Vec<String> = Vec::new();
    let mut named: Vec<String> = Vec::new();
    if let Some(o) = observed {
        in_files.clone_from(&o.hints.failed_in_files);
        let from_files = |f: &String| crate::results_import::is_file_format(f);
        let complete = o.complete && o.formats.iter().any(from_files);
        // What is on the console is then not of the runner that wrote them.
        if complete && in_files.is_empty() && own.is_some() {
            failing.retain(|f| Some(f.by) == own);
            clean |= failing.is_empty();
        }
        if clean {
            keep_failures_of_files(o);
        }
        named.extend(o.failed.iter().cloned());
        let placed = o.located.iter().filter(|r| r.outcome == "failed");
        named.extend(placed.map(|r| r.name.clone()));
        named.sort();
        named.dedup();
    }
    let failed = if !in_files.is_empty() {
        Some(format!(
            "its results files list tests that failed: {}",
            some_of(&in_files)
        ))
    } else if let Some(f) = failing.last() {
        let line = crate::term::sanitize(f.line.trim_matches(['=', ' ']));
        let names = match named.is_empty() {
            true => String::new(),
            false => format!(" ({})", some_of(&named)),
        };
        let whose = match own {
            Some(_) => "its runner reports failures",
            // Of a script it is not known what is printed by a test.
            None => IN_OUTPUT,
        };
        Some(format!("{whose}: `{line}`{names}"))
    } else if !clean && !named.is_empty() && told.iter().all(|t| t.is_empty()) {
        Some(format!("it reports tests that failed: {}", some_of(&named)))
    } else {
        None
    };
    let mut again = again;
    if again.is_empty() && first_try {
        again.push("the whole run, by the command itself".to_string());
    }
    Outcome { failed, again }
}

/// Whether a result of this name is of no more than one test. With two, one
/// may have failed and the other passed.
fn is_one_test(name: &str, tests: &[TestCase]) -> bool {
    // pytest names each case of a test: `test_a[1]`.
    let (name, has_case) = match name.split_once('[') {
        Some((name, _)) if name.contains("::") => (name, true),
        _ => (name.trim_end_matches("()"), false),
    };
    let mut of_name = tests.iter().filter(|t| {
        name.strip_suffix(t.name.as_str())
            .is_some_and(|before| !before.ends_with(|c: char| c.is_alphanumeric() || c == '_'))
    });
    let first = of_name.next();
    first.is_none_or(|t| has_case || t.kind != TestKind::Parameterised) && of_name.next().is_none()
}

/// Takes the failures out of the results that a later try made good, and
/// returns the names.
fn take_out_reruns(o: &mut ObservedTests, is_rerun: impl Fn(&str) -> bool) -> Vec<String> {
    let mut names = Vec::new();
    for (name, file, within) in std::mem::take(&mut o.hints.passed_again) {
        if !is_rerun(&name) {
            continue;
        }
        o.located.retain(|r| {
            r.outcome != "failed" || (&r.name, &r.file, &r.within) != (&name, &file, &within)
        });
        // Those of another file or class that have the same name.
        let others = o.located.iter().filter(|r| r.outcome == "failed");
        let mut others: u32 = others.filter(|r| r.name == name).map(|r| r.times).sum();
        o.failed.retain(|n| {
            *n != name || {
                let keep = others > 0;
                others = others.saturating_sub(1);
                keep
            }
        });
        o.hints.failed_in_files.retain(|n| *n != name);
        names.push(crate::exec::redact_secrets(&name));
    }
    names.sort();
    names.dedup();
    names
}

/// The runner counts no failure, so those on the console are not its own.
fn keep_failures_of_files(o: &mut ObservedTests) {
    let of_files = std::mem::take(&mut o.hints.failed_in_files);
    o.failed.retain(|n| of_files.contains(n));
    o.located
        .retain(|r| r.outcome != "failed" || of_files.contains(&r.name));
    o.hints.failed_in_files = of_files;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(command: &str, out: &str) -> bool {
        judge_text(command, None, out, "").failed.is_some()
    }

    #[test]
    fn each_of_several_sums_counts_only_where_they_are_of_the_command() {
        let (red, green) = ("1 failed, 1 passed in 0.02s\n", "2 passed in 0.02s\n");
        let cargo = |f: usize| {
            format!(
                "running 1 test\ntest result: x. {} passed; {f} failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
                1 - f
            )
        };
        for (command, out, want) in [
            // pytest prints one sum: what comes before is of its tests.
            ("pytest", format!("{red}{green}"), false),
            ("pytest", format!("{green}{red}"), true),
            // Cargo prints one for each binary.
            ("cargo test", cargo(1) + &cargo(0), true),
            ("cargo test", cargo(0) + &cargo(0), false),
            // Several commands: each has its own.
            ("pytest a || true; pytest b", format!("{red}{green}"), true),
            (
                "pytest a && cargo test",
                format!("{green}{}", cargo(1)),
                true,
            ),
            // The same command once more, after it failed.
            ("pytest || pytest", format!("{red}{green}"), false),
            ("pytest || pytest", format!("{red}{red}"), true),
            // It is not known whose sum it is.
            ("make test", red.to_string(), true),
            ("make test", green.to_string(), false),
        ] {
            assert_eq!(failed(command, &out), want, "{command}\n{out}");
        }
    }

    #[test]
    fn a_long_output_is_read_once() {
        let time = |n: usize| {
            let out = "1 failed, 1 passed in 0.02s\nrunning 3 tests\n".repeat(n);
            let start = std::time::Instant::now();
            assert!(failed("make test", &out));
            start.elapsed().as_secs_f64()
        };
        time(100);
        let (short, long) = (time(2_000), time(16_000));
        assert!(long < short * 32.0 + 0.5, "{short} {long}");
    }
}
