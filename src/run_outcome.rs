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
//!   passed in 0.10s`). Every line that is read is a row of [`ROWS`]. Without
//!   a sum, the marks of single tests stand in ([`Act::Weak`]).
//! - Where the command starts one runner that is known by name, the sums of
//!   others are printed by its tests, and so are its own but the last one.
//!   Runners that print a sum for each package or binary are taken by all of
//!   them.
//! - Where it does more than that, or something that is not known (`make
//!   test`), each sum counts, but those between the first and the last line of
//!   a run that marks both (Cargo, pytest).
//! - A run that marks its begin and prints no sum did not end: it crashed. So
//!   may one whose exit code the command hides, if it printed no sum.
//! - The mark of a crash, or of a single test, is made good only by the sum of
//!   the run it is in, not by that of a later one.
//! - A failure is only taken back by what shows that this very test was run
//!   again: the runner's own mark (`RERUN`, `flaky`, `flakyFailure`: it counts
//!   no failure then), or a command that does nothing but repeat a runner
//!   (`pytest || pytest --lf`). Two results of one name are two tests.
//! - What a results file lists as failed did. A complete one without a failure
//!   stands in for the sum of a runner that is known and prints none.
//!
//! A failure that is found here never makes a verdict FAIL by itself: that
//! takes a mapped test that is named, or an exit code. It makes it
//! INCONCLUSIVE.

use crate::exit_path::{Fate, Run, Started};
use crate::listing::{Shape, name_of, shape, unwrapped};
use crate::model::{ObservedTests, TestRunSummary};
use crate::zero_tests as lines;
use regex::{Captures, Regex, RegexSet};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// The runners whose sums are read, as far as they have to be told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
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
    /// Maven and Gradle, of the build as a whole.
    Build,
    Deno,
    Bun,
    Dotnet,
    /// One whose sum may be that of any runner, or the plan of TAP: `rake
    /// test`, Bats. Whose the sums are, is not told by it.
    Named,
    /// Any that no command is known for.
    Other,
}

impl By {
    /// It prints a sum for each package, binary or module.
    fn has_many_sums(self) -> bool {
        matches!(
            self,
            Self::Cargo | Self::Go | Self::Dotnet | Self::Surefire | Self::Gradle | Self::Other
        )
    }

    /// It can be told to exit 0 although tests failed.
    pub(crate) fn ignores_failures(self) -> bool {
        matches!(self, Self::Surefire | Self::Gradle)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sum {
    by: By,
    /// How many tests failed, or [`LOST`].
    failed: usize,
    kind: Kind,
    line: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Whole,
    /// A single result, or the sum of a class. The sum of its run, which is
    /// the next one of that runner, knows better.
    Weak,
    /// The run ended here. No sum behind it is its own.
    Crash,
}

/// Of a run that began and did not end.
const LOST: usize = usize::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Begun {
    by: By,
    /// How many tests it said that it has.
    tests: Option<usize>,
    /// How many sums there were before.
    from: usize,
    line: String,
}

/// The sums in one stream of an output, in their order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sums {
    list: Vec<Sum>,
    begun: Vec<Begun>,
    /// Where a part of the output was left out: how many sums there were, and
    /// how many runs had begun that may have ended in it.
    cut_at: Option<usize>,
    unknown: usize,
    /// Tests that failed, as Bun and Playwright say before their sum.
    before: Option<Sum>,
    /// What only counts if no line follows.
    last: Option<Sum>,
    /// How many sums there were when Maven began a class.
    class: Option<usize>,
    go: Go,
    tap: Plan,
}

/// The plans of TAP (`1..3`) and its points. Bats and others print no sum.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Plan {
    planned: usize,
    points: usize,
}

impl Plan {
    fn read(&mut self, line: &str) {
        let digit = |t: &str| t.starts_with(|c: char| c.is_ascii_digit());
        if let Some(n) = line.strip_prefix("1..") {
            let n = n.split_whitespace().next().unwrap_or("");
            self.planned = self.planned.saturating_add(n.parse().unwrap_or(0));
        } else if let Some(rest) = line.strip_prefix("not ok ").or(line.strip_prefix("ok ")) {
            self.points += usize::from(digit(rest));
        }
    }

    /// Each point that was planned is there.
    fn is_whole(&self) -> bool {
        self.planned > 0 && self.points >= self.planned
    }
}

/// The tests of Go that have begun and not ended, by their order, with how
/// many sums and runs there were before. What is printed until one ends is of
/// that test, also a package that failed (`held`), unless none ends any more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Go {
    open: BTreeMap<String, (usize, usize, usize)>,
    begun: usize,
    held: Option<(usize, Sum)>,
}

/// What a run says of failures: the sums of both streams, and what the command
/// starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Failures {
    pub sums: [Sums; 2],
    pub started: Started,
    /// What was not run again, and what to say of it.
    pub cached: crate::not_again::Tasks,
    pub not_again: Vec<String>,
}

/// How many sums are kept. Of more, those without a failure are left out.
const MAX_SUMS: usize = 10_000;
/// How deep runs are nested, and how many tests of Go are open, at most.
const MAX_OPEN: usize = 1000;

/// What a line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    /// A run begins.
    Begin,
    /// It says how many tests it has.
    Collected,
    /// It ends, and has no sum.
    End,
    Sum,
    /// Belongs to the sum before, or is one.
    Also,
    /// Belongs to the sum before, and says nothing without one.
    Rest,
    /// Belongs to the sum that follows.
    Before,
    Weak,
    Crash,
    /// Another run begins, that may well have no sum.
    New,
    /// Maven begins a class of tests.
    Class,
    GoTest,
    GoEnd,
    GoPackage,
}

/// Every line that is read, with whose it is and what it does. The first row
/// that fits is taken. What failed is counted by the group `n`, by the points
/// in `points`, or by the words of the line; it is one at least if `red` is
/// there. That a line may be one of these is told by the same patterns, so a
/// row needs no word in any other list.
static ROWS: LazyLock<Vec<(By, Act, Regex)>> = LazyLock::new(|| {
    use Act::*;
    use By::*;
    let shared = |p: &'static Regex| p.as_str();
    [
        (Cargo, Begin, r"^(?:test .+ \.\.\. )?running (?P<tests>\d+) tests?$"),
        (Cargo, Sum, shared(&lines::CARGO)),
        // Also of a target that prints no sum.
        (Cargo, Sum, r"^(?P<red>error): (?:(?:doc)?test failed, to rerun pass|\d+ targets? failed:)"),
        (Cargo, Crash, r"^(?P<red>error): could not compile "),
        (Pytest, Begin, r"^=+ test session starts =+$"),
        (Pytest, Collected, r"^(?:collecting (?:\.\.\. )?)?collected (?P<tests>\d+) items?\b"),
        (Pytest, Sum, shared(&lines::PYTEST)),
        (Pytest, End, r"^=+ .* in \d+\.\d\ds.* =+$"),
        (Pytest, Weak, r"^(?P<points>[.sxXFERu,-]+) +\[ *\d+%\]$"),
        (Pytest, Crash, r"^(?P<red>Fatal Python error): "),
        (Unittest, Sum, shared(&lines::UNITTEST)),
        (Unittest, Rest, r"^(?P<red>FAILED) \((?:[a-z ]+=\d+(?:, )?)+\)$"),
        (Tap, Sum, r"^(?:#|ℹ|<!--) pass +\d+(?: -->)?$"),
        (Tap, Also, r"^(?:#|ℹ|<!--) (?:fail|cancelled) +(?P<n>\d+)(?: -->)?$"),
        (Tap, New, r"^TAP version \d+$"),
        (Tap, Weak, r"^(?P<red>not ok) \d+\b"),
        // Node's `dot` has no sum, and lists these. One that is still to be
        // done has a mark behind it.
        (Tap, Weak, r"^(?P<red>✖) .+ \(\d+(?:\.\d+)?ms\)$"),
        // A file that cannot be loaded has no test that fails.
        (Jest, Sum, r"^Test Suites:\s+.*\b\d+ total$"),
        (Jest, Also, shared(&lines::JEST)),
        (Jest, Sum, r#""numFailedTests": ?(?P<n>\d+)"#),
        (Vitest, Sum, r"^Test Files  +.*\(\d+\)$"),
        (Vitest, Also, shared(&lines::VITEST)),
        (Vitest, Also, r"^Errors  +\d+ errors?$"),
        (Mocha, Sum, r"^\d+ passing\b"),
        (Mocha, Also, r"^\d+ failing\b"),
        (Mocha, Sum, r#"^"failures": (?P<n>\d+),?$"#),
        (Mocha, Sum, r#"^\["end",\{.*"failures": ?(?P<n>\d+)"#),
        (Ruby, Sum, shared(&lines::RUBY)),
        (Rspec, Sum, shared(&lines::RSPEC)),
        (Phpunit, Sum, shared(&lines::PHPUNIT)),
        (Phpunit, Sum, r"^OK, but "),
        (Playwright, Begin, shared(&lines::PLAYWRIGHT_STARTS)),
        (Playwright, Before, r"^(?P<n>\d+) (?:failed|interrupted)$"),
        // The first of these that is not 0 comes first.
        (Playwright, Also, r"^\d+ (?:flaky|skipped|did not run)$"),
        (Playwright, Also, shared(&lines::PLAYWRIGHT)),
        (Deno, Sum, shared(&lines::DENO)),
        (Bun, Before, r"^(?P<n>\d+) fail$"),
        (Bun, Sum, shared(&lines::BUN)),
        (Nextest, Sum, shared(&lines::NEXTEST)),
        (Go, GoTest, r"^=== RUN +(?P<name>\S+)$"),
        (Go, GoEnd, r"^--- (?:PASS|(?P<red>FAIL)|SKIP): (?P<name>\S+)"),
        (Go, GoPackage, r"^(?P<red>FAIL)\t\S+(?:\t| \[)"),
        (Go, GoPackage, shared(&lines::GO_PACKAGE)),
        (Surefire, Class, r"^\[INFO\] Running \S+$"),
        // With its time it is the sum of a class, which is run again if
        // Surefire is told to.
        (Surefire, Weak, r"Tests run: \d+, Failures: \d+, Errors: \d+, .*Time elapsed"),
        (Surefire, Sum, shared(&lines::SUREFIRE)),
        (Gradle, Sum, r"^\d+ tests? completed, \d+ failed\b"),
        (Build, Sum, r"^> Task :(?:\S+:)?(?:test|\w+Tests?) +(?P<red>FAILED)$"),
        (Build, Sum, r"^(?:\[\w+\] +)?BUILD (?:SUCCESS|(?P<red>FAIL))"),
        // .NET in English and German: a sum of one line, one of three lines,
        // and that of the new platform (English). Of other languages the
        // words are not known here.
        (Dotnet, Sum, r"^(?:Passed|Failed|Skipped)!\s+[-–:]\s+Failed:\s+(?P<n>\d+),\s+Passed:\s+\d+,\s+Skipped:\s+\d+,\s+Total:\s+\d+,"),
        (Dotnet, Sum, r"^(?:Bestanden|Fehler|Nicht bestanden)!\s+[-–:]\s+(?:Fehler|Nicht bestanden):\s+(?P<n>\d+),\s+(?:[Ee]rfolgreich|[Bb]estanden):\s+\d+,\s+[Üü]bersprungen:\s+\d+,\s+[Gg]esamt:\s+\d+,"),
        (Dotnet, Sum, r"^(?P<red>The active test run was aborted)"),
        (Dotnet, Sum, r"^(?:Total tests|Gesamtzahl Tests): \d+$"),
        (Dotnet, Rest, r"^(?:Failed|Fehler|Nicht bestanden): +(?P<n>\d+)$"),
        (Dotnet, Sum, r"^Test run summary: (?:Passed!|(?P<red>\S))"),
        // CTest, Scala, XCTest, Swift, GoogleTest.
        (Other, Sum, r"\b\d+ tests failed out of \d+$"),
        (Other, Sum, r"^(?:\[\w+\] )?Tests: succeeded \d+, failed \d+"),
        (Other, Sum, r"^Executed \d+ tests?, with "),
        (Other, Sum, r"\bTest run with \d+ tests? (?:in \d+ suites? )?(?:passed|(?P<red>failed)) after "),
        (Other, Sum, r"^\d+ FAILED TESTS?$"),
        // Karma, Cucumber, behave, busted, ExUnit, Jasmine, AVA, Prove.
        (Other, Sum, r"^Executed \d+ of \d+ .*?(?P<red>ERROR)?$"),
        (Other, Sum, r"^\d+ scenarios? \(.*\)$"),
        (Other, Sum, r"^\d+ scenarios? passed, \d+ failed"),
        (Other, Sum, r"^\d+ success(?:es)? / \d+ failures? / \d+ errors?"),
        (Other, Sum, r"^(?:\d+ (?:doctests?|properties|property), )*\d+ (?:tests?|specs?), \d+ failures?\b"),
        (Other, Sum, r"^\d+ tests? (?:passed|failed)$"),
        (Other, Sum, r"^\d+ (?P<red>uncaught exceptions?|unhandled rejections?)$"),
        (Other, Sum, r"^Result: (?:PASS|(?P<red>FAIL))$"),
    ]
    .into_iter()
    .map(|(by, act, p)| (by, act, Regex::new(p).expect("a pattern")))
    .collect()
});

static SET: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new(ROWS.iter().map(|r| r.2.as_str())).expect("the patterns of the rows")
});

/// A name is given to one group only.
static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\?P<\w+>").expect("a pattern"));

/// A pattern for what is in each line that is read here, wherever it stands:
/// those of the rows, without the ends of the line.
pub(crate) fn in_any_sum() -> String {
    let bare = ROWS.iter().map(|(_, _, p)| {
        let p = p.as_str();
        let p = p.strip_prefix('^').unwrap_or(p);
        let p = p.strip_suffix('$').unwrap_or(p);
        format!("(?:{})", NAME.replace_all(p, "(?:"))
    });
    bare.collect::<Vec<_>>().join("|")
}

// `1 failed`, `2 failures`, `1 subtests failed`, `1 tests failed`.
static COUNT_FIRST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(\d+) (?:subtests? |tests? )?(?:failed|FAILED|failing|fail|failures?|errors?|timed out)\b")
        .expect("a pattern")
});
// `Failures: 1`, `failures=1`, `unexpected successes=1`. An expected failure
// is none.
static COUNT_LAST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(expected )?(?:Failed|failed|Failures|failures|Errors|errors|unexpected successes)(?:: *|=| +)(\d+)\b")
        .expect("a pattern")
});
static COUNT_ANY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(\d+) (?:subtests? )?(?:passed|failed|errors?|skipped|xfailed|xpassed|ignored|measured|deselected)\b")
        .expect("a pattern")
});

fn number(text: &str) -> usize {
    // One that is too long to be read is not zero.
    text.parse().unwrap_or(1)
}

/// How many tests failed by this line.
fn failed_in(c: &Captures<'_>, line: &str) -> usize {
    if let Some(n) = c.name("n") {
        return number(n.as_str());
    }
    if let Some(points) = c.name("points") {
        let failed = points.as_str().bytes().filter(|b| matches!(b, b'F' | b'E'));
        return failed.count();
    }
    let first = COUNT_FIRST.captures_iter(line).map(|c| number(&c[1]));
    let last = COUNT_LAST
        .captures_iter(line)
        .filter(|c| c.get(1).is_none())
        .map(|c| number(&c[2]));
    let failed = first.chain(last).fold(0, usize::saturating_add);
    failed.max(usize::from(c.name("red").is_some()))
}

impl Sums {
    /// Reads one line, without its colours and the space around it.
    pub(crate) fn read(&mut self, line: &str) {
        if line.is_empty() {
            return;
        }
        self.last = None;
        self.tap.read(line);
        // With several packages, their name may stand before it.
        for line in std::iter::once(line).chain(lines::without_name(line)) {
            if !SET.is_match(line) {
                continue;
            }
            if let Some(i) = SET.matches(line).iter().next()
                && let Some(c) = ROWS[i].2.captures(line)
            {
                return self.take(ROWS[i].0, ROWS[i].1, &c, line);
            }
        }
    }

    fn take(&mut self, by: By, act: Act, c: &Captures<'_>, line: &str) {
        let tests = c.name("tests").map(|n| number(n.as_str()));
        let name = c.name("name").map_or("", |n| n.as_str());
        let sum = Sum {
            by,
            failed: failed_in(c, line),
            kind: match act {
                Act::Weak => Kind::Weak,
                Act::Crash => Kind::Crash,
                _ => Kind::Whole,
            },
            line: line.chars().take(200).collect(),
        };
        // Maven puts the level before each line of its own. Any other sum in
        // a class that ended is of a test.
        if by == By::Surefire
            && act == Act::Weak
            && line.starts_with('[')
            && let Some(from) = self.class.take()
        {
            let within = self.list.split_off(from.min(self.list.len()));
            let own = |s: &Sum| s.by == by && s.line.starts_with('[');
            self.list.extend(within.into_iter().filter(own));
        }
        match act {
            // What is nested deeper than that is no run of tests.
            Act::Begin if self.begun.len() >= MAX_OPEN => {}
            Act::Begin => {
                self.another(by);
                self.begun.push(Begun {
                    by,
                    tests,
                    from: self.list.len(),
                    line: sum.line,
                });
            }
            Act::New => self.another(by),
            Act::Class => self.class = Some(self.list.len()),
            Act::Collected => {
                if let Some(b) = self.begun.last_mut().filter(|b| b.by == by) {
                    b.tests = tests;
                }
            }
            Act::End => self.end(by, line),
            Act::Before => self.before = Some(sum),
            Act::Sum | Act::Also | Act::Rest => {
                let is_new = act == Act::Sum || self.begun.iter().any(|b| b.by == by);
                let last = self
                    .list
                    .last_mut()
                    .filter(|s| s.by == by && s.kind == Kind::Whole);
                match last.filter(|_| !is_new) {
                    Some(last) if sum.failed > last.failed => *last = sum,
                    Some(_) => {}
                    // `python -m unittest 2>&1 | tail -1`.
                    None if act == Act::Rest => {
                        self.last = (by == By::Unittest).then_some(sum);
                    }
                    None => {
                        self.end(by, line);
                        let before = self.before.take_if(|b| b.by == by);
                        self.push(before.unwrap_or(sum));
                    }
                }
            }
            // Of a test that is still to be done, and of a skipped one, `not
            // ok` is none.
            Act::Weak if sum.failed == 0 || lines::TAP_NO_RUN.is_match(line) => {}
            Act::Weak => self.weak(sum),
            Act::Crash => self.push(sum),
            Act::GoTest => {
                // One of that name is open: its package did not end it.
                if self.go.open.contains_key(name) {
                    self.go.open.clear();
                    self.let_go();
                }
                if self.go.open.len() < MAX_OPEN {
                    self.go.begun += 1;
                    let before = (self.go.begun, self.list.len(), self.begun.len());
                    self.go.open.insert(name.to_string(), before);
                }
            }
            Act::GoEnd => {
                let ended = self.go.open.remove(name);
                if let Some((at, sums, begun)) = ended {
                    self.go.held.take_if(|held| at <= held.0);
                    let within = self.list.split_off(sums.min(self.list.len()));
                    self.list.extend(within.into_iter().filter(|s| s.by == by));
                    self.begun.truncate(begun);
                    self.unknown = self.unknown.min(begun);
                }
                if sum.failed > 0 && (ended.is_some() || self.go.open.is_empty()) {
                    self.weak(sum);
                }
            }
            Act::GoPackage if self.go.open.is_empty() => self.push(sum),
            Act::GoPackage if sum.failed > 0 && self.go.held.is_none() => {
                self.go.held = Some((self.go.begun, sum));
            }
            Act::GoPackage => {}
        }
    }

    /// The package failed that did not end its tests.
    fn let_go(&mut self) {
        if let Some((_, sum)) = self.go.held.take() {
            self.push(sum);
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

    /// The results so far are of a run that no later sum is about.
    fn another(&mut self, by: By) {
        let last = self.list.last_mut();
        if let Some(s) = last.filter(|s| s.by == by && s.kind == Kind::Weak) {
            s.kind = Kind::Crash;
        }
    }

    fn weak(&mut self, sum: Sum) {
        let last = self.list.last_mut();
        match last.filter(|s| s.by == sum.by && s.kind == Kind::Weak) {
            Some(last) => last.failed = last.failed.saturating_add(sum.failed),
            None => self.push(sum),
        }
    }

    /// Leaves out what the run printed that ends with this line. Its first
    /// line says how many tests it has: so it is told from that of a run
    /// within it, or beside it.
    fn end(&mut self, by: By, line: &str) {
        if by == By::Pytest && !line.starts_with('=') {
            return;
        }
        let all = COUNT_ANY.captures_iter(line).map(|c| number(&c[1]));
        let total = Some(all.fold(0, usize::saturating_add));
        let same = |b: &Begun| b.by == by;
        let exact = self.begun.iter().rposition(|b| same(b) && b.tests == total);
        // pytest counts an error on top, and stops early if told to.
        let any = || self.begun.iter().rposition(same);
        if let Some(i) = exact.or_else(|| any().filter(|_| by != By::Cargo)) {
            let from = self.begun[i].from;
            self.begun.truncate(i);
            self.unknown = self.unknown.min(i);
            self.list.truncate(from);
            self.cut_at.take_if(|at| *at >= from);
        }
    }

    /// A part of the output was left out here.
    pub(crate) fn cut_here(&mut self) {
        self.cut_at = Some(self.list.len());
        self.unknown = self.begun.len();
    }

    /// Puts in what the part says that was left out.
    pub(crate) fn fill(&mut self, part: &Self) {
        self.tap.planned = self.tap.planned.saturating_add(part.tap.planned);
        self.tap.points = self.tap.points.saturating_add(part.tap.points);
        // Else it is within a run whose sum is there.
        if let Some(at) = self.cut_at.take() {
            self.list.splice(at..at, part.list.iter().cloned());
            let begun = self.begun[self.unknown..].iter_mut();
            begun.for_each(|b| b.from += part.list.len());
        }
    }

    /// The sums, with the runs that did not end, and of the single results
    /// those without one.
    fn told(mut self, own: Option<By>) -> Vec<Sum> {
        self.let_go();
        for b in self.begun.drain(self.unknown..).rev() {
            // `running 3 tests` is what a script may well print.
            if b.by == By::Cargo && own != Some(By::Cargo) {
                continue;
            }
            let lost = Sum {
                by: b.by,
                failed: LOST,
                kind: Kind::Whole,
                line: b.line,
            };
            let known = self.before.take_if(|s| s.by == b.by && s.failed > 0);
            let at = b.from.min(self.list.len());
            self.list.insert(at, known.unwrap_or(lost));
        }
        self.list.extend(self.last);
        let mut out: Vec<Sum> = Vec::new();
        for s in self.list {
            if s.kind == Kind::Whole {
                out.retain(|o| o.kind != Kind::Weak || o.by != s.by);
            }
            out.push(s);
        }
        out
    }
}

/// The runner that a command starts, if it is one that is known here.
pub(crate) fn runner_of<T: AsRef<str>>(words: &[T]) -> Option<By> {
    let (first, rest) = unwrapped(words).split_first()?;
    let next = rest.first().map_or("", |w| w.as_ref());
    let mut given = rest.iter().map(AsRef::as_ref);
    Some(match name_of(first.as_ref()) {
        "pytest" | "py.test" => By::Pytest,
        "unittest" => By::Unittest,
        "jest" => By::Jest,
        "vitest" => By::Vitest,
        "mocha" => By::Mocha,
        "nose2" | "nosetests" | "trial" => By::Unittest,
        "rspec" => By::Rspec,
        "phpunit" => By::Phpunit,
        // `playwright install`
        "playwright" if given.any(|w| w == "test") => By::Playwright,
        "mvn" | "mvnw" => By::Surefire,
        "gradle" | "gradlew" => By::Gradle,
        "cargo" => match given.find(|w| !w.starts_with(['-', '+'])) {
            Some("test" | "t") => By::Cargo,
            Some("nextest") => By::Nextest,
            _ => return None,
        },
        "go" if next == "test" => By::Go,
        "dotnet" if matches!(next, "test" | "vstest") => By::Dotnet,
        "rails" if matches!(next, "test" | "t") || next.starts_with("test:") => By::Ruby,
        "rake" if given.any(is_rake_test) => By::Named,
        "mix" | "swift" if next == "test" => By::Named,
        "ctest" | "ava" | "prove" | "bats" | "jasmine" | "busted" => By::Named,
        "cucumber" | "cucumber-js" | "behave" => By::Named,
        "deno" if next == "test" => By::Deno,
        "bun" if next == "test" => By::Bun,
        "manage.py" if next == "test" => By::Unittest,
        "node" if given.any(|w| w == "--test" || is_test_file(w, "")) => By::Tap,
        // `node node_modules/jest/bin/jest.js`, `yarn jest`
        "node" | "ruby" | "yarn" | "pnpm" => {
            let at = rest.iter().position(|w| !w.as_ref().starts_with('-'))?;
            return runner_of(&rest[at..]);
        }
        // A file of tests that is started as a program runs those in it. What
        // it starts else, such as `ci.py`, may run several.
        file if is_test_file(file, ".py") => By::Unittest,
        file if is_test_file(file, ".rb") => By::Ruby,
        _ => return None,
    })
}

/// The first runner that a text names, with some words behind it.
pub(crate) fn names_runner(text: &str) -> Option<(By, String)> {
    let words =
        text.split(|c: char| c.is_whitespace() || !c.is_ascii() || ";|&()\"'`{}#\\".contains(c));
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    (0..words.len()).find_map(|i| {
        let mut some = words[i..words.len().min(i + 8)].to_vec();
        // `P=pytest`
        some[0] = some[0].rsplit('=').next().unwrap_or_default();
        let some = unwrapped(&some);
        let by = tests_of(some)?;
        // As it stands there: not with words of the next command.
        let mut shown = (1..=some.len().min(3)).rev().map(|n| some[..n].join(" "));
        let shown = shown.find(|s| text.contains(s.as_str()));
        Some((by, shown.unwrap_or_else(|| some[0].to_string())))
    })
}

/// The runner that these words start, if they ask it for tests: `mvn clean`
/// and `gradle assemble` do not.
pub(crate) fn tests_of<T: AsRef<str>>(words: &[T]) -> Option<By> {
    let by = runner_of(words)?;
    let mut asked = words[1..].iter().map(AsRef::as_ref);
    let is_asked = match by {
        By::Surefire => asked.any(|w| {
            const PHASES: &[&str] = &["verify", "install", "deploy", "package"];
            w.contains("test") || PHASES.contains(&w)
        }),
        By::Gradle => asked.any(|w| !crate::not_again::is_other_task(w)),
        _ => true,
    };
    is_asked.then_some(by)
}

/// The one runner that a command starts, if it is known, and whether the
/// command repeats it when it fails. `npm test` is what its script runs.
fn started_by(command: &str, started: &Started) -> (Option<By>, bool) {
    let (words, repeats) = match shape(command) {
        Shape::Several => return (None, false),
        Shape::One(words) => (words, false),
        Shape::Again(words) => (words, true),
    };
    let by = runner_of(&words).or(started.alone);
    (by.filter(|by| *by != By::Named), repeats)
}

/// Whether the results name every test that ran: one runner did, that is
/// known, and it names those that pass.
pub(crate) fn names_all(run: &TestRunSummary) -> bool {
    let named = run.observed_tests.as_ref();
    named.is_some_and(|o| o.complete && !o.passed.is_empty())
        && started_by(&run.command, &run.failures.started).0.is_some()
}

/// `test`, `spec:models`; not `db:test:prepare` or `RAILS_ENV=test`.
fn is_rake_test(task: &str) -> bool {
    let name = task.split([':', '[']).next();
    matches!(name, Some("test" | "spec"))
}

fn is_test_file(path: &str, end: &str) -> bool {
    // `a.test.js` is what programs of Node are called that hold tests.
    if end.is_empty() {
        let name = name_of(path)
            .trim_end_matches(".ts")
            .trim_end_matches(".mts");
        return name.ends_with(".test") || name.ends_with(".spec");
    }
    let name = name_of(path).strip_suffix(end);
    name.is_some_and(|n| n.starts_with("test_") || n.ends_with("_test") || n == "tests")
}

/// A run that the exit code says nothing of, and of which no sum is there; and
/// what to say of those that are let pass.
///
/// - One that must have run needs a sum of its own. A file of tests that is
///   started as a program may use any runner, but for what the command starts
///   itself: of that, only what is one too many.
/// - One on a branch needs none if there is any: another was taken.
/// - Of those in a part that could not be read, one must have a sum, or a
///   results file (`has_file`). Then the command matters less, but nobody
///   would notice a run that printed none.
fn silent<'a>(
    runs: &'a [Run],
    told: &[Vec<Sum>; 2],
    plans: usize,
    has_file: bool,
) -> (Option<&'a Run>, Vec<String>) {
    let is_file = |by: By| matches!(by, By::Unittest | By::Ruby | By::Tap | By::Named);
    let sums = |of: &dyn Fn(By) -> bool| {
        let ends = |s: &&Sum| s.kind == Kind::Whole && s.failed != LOST;
        let all = told.iter().flatten().filter(ends);
        all.filter(|s| of(s.by)).count()
    };
    let is_unread = |r: &&Run| matches!(r.fate, Fate::Unread(_));
    let must = |r: &&Run| !r.may_wait && !is_unread(r);
    let started = |by: By| runs.iter().filter(must).filter(|r| r.by == by).count();
    let of = |by: By| move |b: By| b == by || by.ignores_failures() && b == By::Build;
    let missing = |by: By| {
        if !is_file(by) {
            return sums(&of(by)) < started(by);
        }
        let mut there = sums(&|b| is_file(b) || b != By::Build && started(b) == 0);
        for (i, Run { by: b, .. }) in runs.iter().enumerate() {
            let is_first = runs[..i].iter().all(|r| r.by != *b);
            if is_first && !is_file(*b) && !b.has_many_sums() && started(*b) > 0 {
                there += sums(&|of| of == *b).saturating_sub(started(*b));
            }
        }
        if by == By::Named {
            there += plans;
        }
        there < runs.iter().filter(must).filter(|r| is_file(r.by)).count()
    };
    let is_there = |by: By| match is_file(by) {
        true => sums(&|b| b != By::Build) + plans > 0,
        false => sums(&of(by)) > 0,
    };
    let mut notes = Vec::new();
    let lost = runs
        .iter()
        .filter(must)
        .find(|r| r.fate != Fate::Own && missing(r.by));
    if lost.is_some() {
        return (lost, notes);
    }
    let unread: Vec<&Run> = runs.iter().filter(is_unread).collect();
    if let Some(first) = unread.first() {
        if !has_file && !unread.iter().any(|r| is_there(r.by)) {
            return (Some(first), notes);
        }
        notes.push(format!(
            "The test command could not be read to its end ({}). The pass is by the sum or the results file of a run; another run in it that printed no sum would not be noticed.",
            why_unread(&first.fate)
        ));
    }
    let waits = |r: &&Run| r.may_wait && !is_unread(r) && r.fate != Fate::Own && !is_there(r.by);
    for run in runs.iter().filter(waits) {
        if !has_file && sums(&|b| b != By::Build) + plans == 0 {
            return (Some(run), notes);
        }
        notes.push(format!(
            "`{}` printed no sum: the test command took another way, or that run ended early and nobody noticed.",
            shown(run)
        ));
    }
    (None, notes)
}

/// What is found of a run that exited 0.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// What failed, if anything did, in words for a report.
    pub failed: Option<String>,
    /// It is not known that anything failed, only that nobody would know: what
    /// to do then.
    advice: Option<String>,
    /// Tests that failed and then passed.
    pub again: Vec<String>,
    /// What limits the pass.
    limits: Vec<String>,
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
            if let Some(advice) = &self.advice {
                return format!("{GATE}{failed}. {advice}");
            }
            let printed = match failed.starts_with(IN_OUTPUT) {
                true => ". If a test only printed that line, name the runner itself in `test_command`",
                false => "",
            };
            format!(
                "{GATE}{failed}. Fix the test or take it out of the test command, and let that end with the exit code of its runner (no `|| true`, `;` or pipe behind it, no setting that ignores failures){printed}"
            )
        })
    }

    pub(crate) fn is_silent(&self) -> bool {
        self.advice.is_some()
    }

    pub(crate) fn notes(&self) -> impl Iterator<Item = String> {
        let again = (!self.again.is_empty()).then(|| {
            format!(
                "Test(s) that failed at first passed when they were run again, and count as passed: {}.",
                some_of(&self.again)
            )
        });
        again.into_iter().chain(self.limits.iter().cloned())
    }
}

pub(crate) fn some_of(names: &[impl AsRef<str>]) -> String {
    let shown = names.iter().take(5).map(AsRef::as_ref);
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
    let said = lines::said(root, stdout, stderr).into_failures(command, root);
    let mut observed = crate::observed::parse_observed_tests_in(root, stdout, stderr, true);
    judge(command, &said, observed.as_mut())
}

/// Judges the run of the suite, which exited 0.
pub(crate) fn judge_summary(run: &mut TestRunSummary) -> Outcome {
    judge(&run.command, &run.failures, run.observed_tests.as_mut())
}

/// Judges a run that exited 0, by what it printed and by its results. Takes
/// out of the results the failures that the command itself tried again.
pub(crate) fn judge(
    command: &str,
    said: &Failures,
    mut observed: Option<&mut ObservedTests>,
) -> Outcome {
    let (own, repeats) = started_by(command, &said.started);
    let mut told = said.sums.clone().map(|s| s.told(own));
    let ignores_failures = own.is_some_and(By::ignores_failures);
    let red = |s: &&Sum| s.failed > 0;
    let green_build = |s: &Sum| s.by == By::Build && s.failed == 0;
    let mut failed_first = false;
    // A build that failed was run again, and the exit code is that of the
    // last try. What stands before its end is of the one that failed.
    if repeats && ignores_failures && told.iter().flatten().any(green_build) {
        for t in &mut told {
            if let Some(at) = t.iter().rposition(|s| s.by == By::Build && s.failed > 0) {
                t.drain(..=at);
                failed_first = true;
            }
        }
    }
    let mut mine = [0, 1].map(|i| -> Vec<&Sum> {
        let own = told[i].iter().filter(|s| Some(s.by) == own);
        own.collect()
    });
    // pytest has a frame around its sum if it has one around its header.
    let framed = |s: &&Sum| s.by == By::Pytest && s.line.starts_with('=');
    if mine.iter().flatten().any(framed) {
        mine.iter_mut().for_each(|m| m.retain(framed));
    }
    // The run ended with a sum. A crash, or a single result in the stream
    // without one, is of a run that a test started.
    let whole = |s: &&Sum| s.kind == Kind::Whole;
    if mine.iter().flatten().any(whole) {
        for m in &mut mine {
            let has_sum = m.iter().any(whole);
            m.retain(|s| whole(s) || has_sum && s.kind == Kind::Weak);
        }
    }
    let by_last = own.is_some_and(|by| !by.has_many_sums() || repeats && !ignores_failures);
    let mut failing: Vec<&Sum> = if mine.iter().all(Vec::is_empty) {
        told.iter().flatten().filter(red).collect()
    } else if by_last {
        // One that exits 0 passed in its last try.
        failed_first |= repeats && mine.iter().flatten().any(red);
        let last = mine.iter().filter_map(|m| m.last().copied());
        last.filter(red).collect()
    } else {
        mine.iter().flatten().copied().filter(red).collect()
    };
    if ignores_failures {
        failing.retain(|s| s.by != By::Build);
        let builds = told.iter().map(|t| t.iter().rfind(|s| s.by == By::Build));
        failing.extend(builds.flatten().filter(red));
    }
    let plans = said.sums.iter().filter(|s| s.tap.is_whole()).count();
    let from_files = |f: &String| crate::results_import::is_file_format(f);
    let has_file = observed
        .as_ref()
        .is_some_and(|o| o.complete && o.formats.iter().any(from_files));
    let (mut silent, mut limits) = silent(&said.started.runs, &told, plans, has_file);
    // Which of several programs wrote the file is not told by it.
    silent = silent.filter(|_| !has_file || said.started.programs > 1);
    limits.extend(said.not_again.iter().cloned());
    let mut twice = false;

    let mut again: Vec<String> = Vec::new();
    let mut in_files: &[String] = &[];
    let mut named: Vec<&String> = Vec::new();
    if let Some(o) = &mut observed {
        if failed_first && failing.is_empty() {
            again = take_out_reruns(o);
        }
        in_files = &o.hints.failed_in_files;
        twice = in_files.iter().any(|f| o.passed.contains(f));
        if has_file && in_files.is_empty() {
            // The runner that is known wrote them, and what it says on the
            // console is all there is of it: the rest is not its own.
            failing.retain(|f| {
                own.is_none_or(|by| f.by == by || ignores_failures && f.by == By::Build)
            });
            // Gradle counts each try of a test.
            failing.retain(|f| f.by != By::Gradle || f.failed > o.hints.flaky_in_files);
        }
        let placed = o.located.iter().filter(|r| r.outcome == "failed");
        named.extend(o.failed.iter().chain(placed.map(|r| &r.name)));
        named.sort();
        named.dedup();
    }
    let mut advice = None;
    let failed = if !in_files.is_empty() {
        let gradle = |s: &Sum| matches!(s.by, By::Gradle | By::Build);
        let hint = match twice && told.iter().flatten().any(gradle) {
            true => {
                " (a pass of the same name is no proof of another try: where Gradle's test-retry makes them, set `mergeReruns = true`)"
            }
            false => "",
        };
        Some(format!(
            "its results files list tests that failed: {}{hint}",
            some_of(in_files)
        ))
    } else if let Some(f) = failing.last() {
        let line = crate::term::sanitize(f.line.trim_matches(['=', ' ']));
        let names = match named.is_empty() {
            true => String::new(),
            false => format!(" ({})", some_of(&named)),
        };
        Some(match own {
            _ if f.failed == LOST => {
                format!(
                    "a run of tests began and did not end, or a filter (`| head`, `| grep`) cut its last lines off: `{line}`{names}"
                )
            }
            Some(_) => format!("its runner reports failures: `{line}`{names}"),
            // Of a script it is not known what is printed by a test.
            None => format!("{IN_OUTPUT}: `{line}`{names}"),
        })
    } else if let Some(run) = silent {
        advice = Some(advice_for(run, said.started.programs));
        Some(said_of(run))
    } else if !named.is_empty() && told.iter().all(Vec::is_empty) {
        Some(format!("it reports tests that failed: {}", some_of(&named)))
    } else {
        None
    };
    if again.is_empty() && failed_first && failed.is_none() {
        again.push("the whole run, by the command itself".to_string());
    }
    Outcome {
        failed,
        advice,
        again,
        limits,
    }
}

/// The command of a run, for a report.
fn shown(run: &Run) -> String {
    crate::term::sanitize(&crate::exec::redact_secrets(&run.text))
}

fn why_unread(fate: &Fate) -> String {
    match fate {
        Fate::Unread(why) => crate::term::sanitize(why),
        _ => String::new(),
    }
}

/// What the exit code does not say of a run without a sum.
fn said_of(run: &Run) -> String {
    let text = shown(run);
    let no_sum = "of which there is no sum in the output";
    let ended = match run.may_wait {
        true => "it may not have run, or have crashed before it ran a test",
        false => "it may have crashed before it ran a test",
    };
    match &run.fate {
        Fate::Unread(_) => format!(
            "it could not be read to its end ({}), so nothing shows that its exit code is that of `{text}`, {no_sum}",
            why_unread(&run.fate)
        ),
        Fate::Skipped => {
            format!("it can also end so without having started `{text}`, {no_sum}")
        }
        Fate::Converted => format!(
            "its exit code is that of a program that reads the output of `{text}`, {no_sum}, and no complete results file of this run is there"
        ),
        Fate::Hidden | Fate::Piped | Fate::Own => {
            format!("it hides the exit code of `{text}`, {no_sum}: {ended}")
        }
    }
}

/// What to do of it. Each of these, done as it says, makes the exit code that
/// of the runner.
fn advice_for(run: &Run, programs: usize) -> String {
    let what = match &run.fate {
        Fate::Unread(why) if why.contains("`&>`") => {
            "Write `> log 2>&1` in place of `&> log`: `sh` can be `dash`, which does not wait for the command then"
        }
        Fate::Unread(_) => {
            "Let `test_command` be the runner alone, or simple commands that are joined by `&&`"
        }
        Fate::Piped => {
            "Let the runner write to a file (`> log 2>&1`) and not to a pipe, or start the command by `bash -o pipefail -c '…'`"
        }
        Fate::Skipped => {
            "Let nothing before the runner end the command with 0 (`exit 1` in place of `exit 0`), and put no `||` before the runner"
        }
        Fate::Converted => {
            "Let that program write its file (`> report.xml`) and name the file in `[project] results`"
        }
        Fate::Hidden | Fate::Own => {
            "Put nothing behind the runner but `&& …`, `|| exit 1`, or `rc=$?` with `exit $rc` as the last command (and set no `trap` that ends with 0)"
        }
    };
    // Which of several programs wrote it would not be known.
    let has_file = programs <= 1 || matches!(run.fate, Fate::Unread(_));
    let file = match has_file && run.fate != Fate::Converted {
        true => " or write a results file (`[project] results`)",
        false => "",
    };
    format!("{what}; or let the runner print its sum{file}")
}

/// Takes the failures out of the results that a later result of the same name
/// made good, and returns the names. Only for a command that repeats a run.
fn take_out_reruns(o: &mut ObservedTests) -> Vec<String> {
    let mut names = Vec::new();
    for (name, file, within) in std::mem::take(&mut o.hints.passed_again) {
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
        names.push(crate::exec::redact_secrets(&name));
    }
    names.sort();
    names.dedup();
    names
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

    /// The part of a long output that is not kept is searched by one pattern.
    #[test]
    fn what_is_a_sum_is_found_in_a_part_that_is_not_kept() {
        let words = Regex::new(&in_any_sum()).expect("a pattern");
        for line in [
            "1 error in 0.05s",
            "=== 2 errors in 75.50s (0:01:15) ===",
            "FAILED (failures=1)",
            "error: 1 target failed:",
            "[INFO] BUILD FAILURE",
            "# cancelled 1",
            "2 specs, 1 failure",
            "FAIL\tx/b\t0.003s",
        ] {
            assert!(SET.is_match(line), "{line}");
            assert!(words.is_match(&format!("  web: {line}\r")), "{line}");
        }
        assert!(!words.is_match("payment failed"));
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
