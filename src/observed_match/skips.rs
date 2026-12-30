//! Skips in outputs that do not name the tests that passed: the verbose
//! lines of unittest and Minitest, RSpec's list of pending examples, and the
//! count in a summary.
//!
//! One rule holds for all runners ([`of`]): no output that shows a skip leaves
//! every test that it can be about without a remark. One that is named as
//! skipped, and as nothing else, did not run. A skip that is only counted, or
//! that no known test has the name of, is noted for each test that is not
//! listed as passed, unless marks in the source that always skip are as many.
//! For Python and Ruby, whose skips are looked for in the source, those that
//! can skip did not run when the count covers all of them.
//!
//! Node's own list has every test that ran, if there are as many as its sum
//! says. A mapped test of `node:test` with a title that can be read did not run
//! if it is not there: its file may have ended itself (`process.exit(0)`), which
//! Node takes for a pass ([`Listed::lacks`]).
//!
//! What `unittest -v` and `minitest -v` name as passed is credited under the
//! rules for a result with that class and name ([`CanSkip::shown`]), when the
//! line has nothing but the name, a docstring and `ok` or `.`, and the runner
//! writes no other result behind it. unittest writes to stderr. If a run did, a
//! list on stdout is what a test printed, perhaps that of a run of its own, and
//! no evidence of a pass; nor is one of a command that starts only pytest.

use super::places::{self, has_subtests};
use super::{Matches, is_module, squeeze};
use crate::analyzer::ScannedFile;
use crate::analyzer::subtests::Focus;
use crate::config::RequirementSpec;
use crate::exit_path::Run as Started;
use crate::language::Language;
use crate::matcher;
use crate::model::{
    LocatedResult, ObservedTests, ReportedSkips, ResultHints, RunSkips, SkipNote, TestCase,
    TestKind,
};
use crate::observed::Observation;
use crate::run_outcome::{By, LeftOut};
use regex::Regex;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// Reads what a runner printed.
pub(crate) fn read(stdout: &str, stderr: &str) -> RunSkips {
    let mut out = RunSkips::default();
    let (stdout, stderr) = (&*without_groups(stdout), &*without_groups(stderr));
    let has_sum = |line: &str| line.starts_with("Ran ") && RAN.is_match(line);
    let by_stderr = stderr.lines().any(has_sum);
    for (text, believed) in [(stdout, !by_stderr), (stderr, true)] {
        read_into(text, believed, &mut out);
        super::finished::read_into(text, &mut out.finished);
        out.by_bun |= text.lines().any(|l| l.starts_with("bun test v"));
        let [by_node, printed] = crate::results_import::on_console(text);
        let by_spec = super::node_spec::read(text);
        if out.listed.is_none() {
            let mark = if by_spec.is_some() { "ℹ" } else { "<!--" };
            let ends = |m: &str| text.matches(&format!("{m} duration_ms ")).count();
            out.lists = ends(mark) + ends("#");
            out.listed = by_spec.or(by_node);
        }
        out.printed = out.printed.or(printed);
    }
    // Jest writes to stderr what others write to stdout.
    out.reported = super::reporters::read(&format!("{stdout}\n{stderr}"));
    out
}

/// The lines without the mark that makes one the head of a group in the log of
/// GitHub Actions or Azure Pipelines: `::group::test/a.test.ts:` of Bun,
/// `::group::PASS a.test.js` of Jest.
fn without_groups(text: &str) -> Cow<'_, str> {
    static GROUP: LazyLock<Regex> = LazyLock::new(|| regex(r"(?m)^(?:::group::|##\[group\])"));
    GROUP.replace_all(text, "")
}

/// `pkg.mod.TestA.test_a`, or before Python 3.11 `pkg.mod.TestA`, as the
/// class and the test.
fn of_class((at, name): (String, String)) -> (String, String) {
    let class = at.strip_suffix(&name).and_then(|c| c.strip_suffix('.'));
    (class.unwrap_or(&at).to_string(), name)
}

/// A class and a test in it, as the runner names them.
type At = (String, String);

/// The line of a test, and of a subtest with what it is called.
static UNITTEST: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^\s*([\w.]+) \(([\w.<>]+)\)(?: \[(.*)\])?(?: \((.*)\))?(?: \.\.\.(?: (.*))?)?$")
});
static RESULT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(?:ok|skipped .*|expected failure|unexpected success|FAIL|ERROR)$"));
/// The same behind something that the test printed.
static ENDED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:ok|skipped \S.*|expected failure|unexpected success|FAIL|ERROR)$"));
/// What comes behind the list of tests.
static LIST_END: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(?:-{20,}|={20,}|Slowest test durations)$"));
/// A line of `--durations`, below the list: `0.012s     test_a (m.T.test_a)`.
static DURATION: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\d+\.\d+s\s+[\w.]+ \([\w.<>]+\)(?: [\[(].*[\])])?$"));

/// A doctest among the tests: its first line is `add (app.util)`.
static DOCTEST: LazyLock<Regex> = LazyLock::new(|| regex(r"^Doctest: \S+ \.\.\. \S.*$"));

/// The lines of one run of unittest or Minitest.
///
/// Both write the name of a test, run it, and write its result, so names and
/// results come in turn and a result is of the one test that is open. Tests
/// that run at once, in threads, share these lines: `A = B = 0.1 s = S` is
/// not about B. Where every name of a run is followed by a result before the
/// next name comes, no two tests were open at once, as one that is open stays
/// so until its result is written: then each result is of the name before it,
/// however many threads there were.
///
/// What a test prints can look like a result. Then the run has one more than
/// it should, and when nothing was skipped before that one, all passed. In
/// any other run, and in one that has another run in it, no line says which
/// test passed.
#[derive(Default)]
struct Run {
    /// Minitest marks where it starts.
    minitest: bool,
    /// The last test that began, whether its result is still to come, and
    /// whether a subtest of it was skipped: then none comes.
    last: Option<At>,
    open: bool,
    parted: bool,
    /// Two were open at once, or a result came for none.
    mixed: bool,
    /// A result was no pass.
    refused: bool,
    /// Those with a result, and whether one has two.
    seen: BTreeSet<At>,
    twice: bool,
    /// The results, and those of them that are no skips.
    results: usize,
    ran: usize,
    /// `x ... ok` alone on the last line. The next one has to begin another
    /// test or end the list: a test that printed that `ok` goes on.
    held: Option<At>,
    /// Those whose line says in full that they passed, and all that can have.
    whole: Vec<At>,
    passed: BTreeSet<At>,
    /// What the lines say was skipped, and what the list at the end of a run
    /// of Minitest does, which has the right names in any run.
    skipped: BTreeSet<At>,
    listed: BTreeSet<At>,
}

impl Run {
    /// Something of a run was read.
    fn began(&self) -> bool {
        self.minitest || self.last.is_some() || self.results > 0
    }

    /// The line behind `x ... ok` was read.
    fn settle(&mut self, is_next: bool) {
        let held = self.held.take().filter(|_| is_next);
        self.whole.extend(held);
    }

    /// The line of `test` begins.
    fn begin(&mut self, test: At) {
        let again = self.last.as_ref() == Some(&test);
        if again && self.parted {
            // It has a result of its own behind the skip of a subtest.
            self.results -= 1;
            self.ran -= 1;
            self.seen.remove(&test);
            self.passed.remove(&test);
            self.open = true;
        }
        self.parted = false;
        self.mixed |= self.open && !again;
        (self.last, self.open) = (Some(test), true);
    }

    fn count(&mut self, test: &At, ran: bool) {
        self.results += 1;
        self.ran += usize::from(ran);
        self.twice |= !self.seen.insert(test.clone());
    }

    /// The skip of a subtest of `test`. It can have passed.
    fn part(&mut self, test: At) {
        self.mixed |= self.last.as_ref() != Some(&test);
        if std::mem::take(&mut self.open) {
            self.parted = true;
            self.count(&test, true);
            self.passed.insert(test);
        } else {
            self.mixed |= !self.parted && self.refused;
        }
    }

    /// A result: that of the open test. It is not `whole` when something
    /// stands before it on its line, and then it credits nobody.
    fn end(&mut self, said: &str, whole: bool) {
        let skipped = said.starts_with("skipped") || said == "S";
        let passed = matches!(said, "ok" | ".");
        let open = std::mem::take(&mut self.open);
        let Some(test) = self.last.clone().filter(|_| open) else {
            // A test printed the one before. In threads this can be of any.
            self.mixed |= !passed || self.refused || self.minitest;
            if skipped && let Some(test) = &self.last {
                self.passed.remove(test);
            }
            return;
        };
        // unittest does not count each test that its class skips.
        self.count(&test, !skipped || !whole);
        self.refused |= !passed;
        if skipped {
            self.skipped.insert(test);
        } else if passed {
            self.passed.insert(test.clone());
            self.held = whole.then_some(test);
            if self.minitest {
                self.settle(true);
            }
        }
    }

    /// A line of unittest's list that does not begin with a test: whether it
    /// is a result, or stands in the way of one.
    fn text(&mut self, line: &str, after_name: bool) -> bool {
        if DURATION.is_match(line) && !self.open && self.held.is_none() {
            return true;
        }
        if let Some((test, said)) = beside(line) {
            self.settle(false);
            if !self.open && RESULT.is_match(said) {
                // The one before it printed something without a line end.
                self.begin(test);
                self.end(said, false);
                return true;
            }
            self.mixed = true;
        }
        if DOCTEST.is_match(line) {
            self.mixed |= self.open;
            self.settle(true);
            self.results += 1;
            self.ran += 1;
            return true;
        }
        if self.last.is_none() || UNITTEST.is_match(line) {
            return false;
        }
        self.settle(LIST_END.is_match(line));
        let Some(said) = ENDED.find(line) else {
            return false;
        };
        // A docstring can have ` ... ` itself.
        let behind = line.rsplit_once(" ... ").map(|(_, said)| said);
        self.end(said.as_str(), after_name && behind == Some(said.as_str()));
        true
    }

    /// The sum of the run, which counts `n` tests, and of Minitest its skips.
    fn sum(&mut self, n: usize, skips: Option<usize>, out: &mut RunSkips) {
        self.settle(true);
        let fits = match skips {
            Some(skips) => self.results == n && self.listed.len() == skips,
            None => (self.ran..=self.results).contains(&n),
        };
        // One that has two results has that of another. A class that is
        // imported elsewhere runs twice, and is counted twice.
        let both = !self.passed.is_disjoint(&self.skipped) || self.twice && self.results != n;
        self.mixed |= self.open || !fits || both || self.minitest != skips.is_some();
        let mut run = std::mem::take(self);
        let whole = std::mem::take(&mut run.whole).into_iter();
        let is_sure = |t: &At| !run.mixed && !run.listed.contains(t);
        out.shown.extend(whole.filter(is_sure));
        run.tell(out);
    }

    /// What the run says, also when it is cut off.
    fn tell(mut self, out: &mut RunSkips) {
        out.verbose |= self.last.is_some();
        self.passed.extend(self.last.take().filter(|_| self.open));
        if self.minitest && self.mixed {
            (self.skipped, self.passed) = (self.listed, BTreeSet::new());
        }
        // A test in threads can have the result of another before its own.
        let ran = |t: &At| !self.mixed || !self.skipped.contains(t);
        out.passed.extend(self.passed.into_iter().filter(ran));
        let note = |(class, name): &At| {
            // Ruby's `Pay::RefundTest`.
            let class = class.rsplit("::").next().unwrap_or(class);
            SkipNote::unittest(class, name, None)
        };
        out.named.extend(self.skipped.iter().map(note));
    }
}

/// Whether unittest calls a test `name (at)`: from Python 3.11 on, `at` ends
/// with the name.
fn is_test(name: &str, at: &str) -> bool {
    at.rsplit('.').next() == Some(name) || name.to_ascii_lowercase().contains("test")
}

/// The name of a test within a line, and what follows it: a second one, or
/// one behind something that was printed without the end of a line. A time of Go,
/// `TestAdd (0.00s)`, is no module.
fn beside(line: &str) -> Option<(At, &str)> {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| regex(r"([\w.]+) \(([^\W\d][\w<>]*\.[\w.<>]+)\)( \.\.\.(?: |$)|$)?"));
    NAME.captures_iter(line).find_map(|c| {
        let last = c[2].rsplit('.').next().unwrap_or_default();
        let ends = c.get(3).is_some_and(|m| m.as_str().is_empty());
        let is_name = match c.get(3) {
            Some(_) => !ends || is_test(&c[1], &c[2]),
            None => c[1].ends_with(last),
        };
        let rest = &line[c.get_match().end()..];
        is_name.then(|| (of_class((c[2].to_string(), c[1].to_string())), rest))
    })
}

/// The sum of a run of unittest.
static RAN: LazyLock<Regex> = LazyLock::new(|| regex(r"^Ran (\d+) tests? in "));

/// `believed`: a list of unittest shows what passed.
fn read_into(text: &str, believed: bool, out: &mut RunSkips) {
    static MINITEST: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(\S.*)#(test_.*) = [\d.]+ s = ([SEF.])$"));
    // The parts of such a line, when something was printed between them.
    static BEGINS: LazyLock<Regex> = LazyLock::new(|| regex(r"^(\S.*?)#(test_.*?) =(?: |$)"));
    static ENDS: LazyLock<Regex> = LazyLock::new(|| regex(r"\d\.\d+ s = ([SEF.])$"));
    static MINITEST_AT: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(\S.*)#(test_.*) \[.*:\d+\]:$"));
    static MINITEST_FAILED: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(\S.*)#(test_\S*)(?: \[.*:\d+\])?:$"));
    static UNITTEST_FAILED: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(?:FAIL|ERROR): (test\w*) \((\w[\w<>]*\.[\w.<>]+)\)$"));
    static MINITEST_SUM: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(\d+) (?:runs|tests), .*\b(\d+) skips$"));
    // A run of pytest in which nothing was skipped.
    static NO_SKIP: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^=*\s?\d+ (?:passed|x?failed|xpassed|deselected)\b.* in \d[\d.]*s")
    });
    static UNITTEST_SUM: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(?:OK|FAILED|NO TESTS RAN) \((?:.*, )?skipped=(\d+)[,)]"));
    static PYTEST_SUM: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^=*\s?(?:\d+ \w+, )*(\d+) skipped(?:, .*)? in \d[\d.]*s"));
    static RSPEC_AT: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s+# (?:\./)?(\S+\.rb):(\d+)$"));
    static PYTEST_AT: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^SKIPPED \[(\d+)\] (\S.*?\.py)(?::(\d+))?: "));
    // They are added up.
    let number = |s: &str| s.parse::<u32>().map_or(0, |n| n as usize);
    let mut run = Run::default();
    // Its line has the name alone, so a docstring comes next: that of a test,
    // or that of a subtest.
    let (mut bare, mut bare_part) = (false, false);
    // `1) Skipped:`: its name comes next.
    let mut names_skip = false;
    let mut names_failure = false;
    let mut pending = false;
    // unittest has written how many tests ran, and not yet how.
    let mut ran = false;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        let after_name = std::mem::take(&mut bare);
        let after_skip = std::mem::take(&mut names_skip);
        let after_failure = std::mem::take(&mut names_failure);
        let failed = match after_failure {
            true => MINITEST_FAILED.captures(line).map(|c| (1, 2, c)),
            false => UNITTEST_FAILED.captures(line).map(|c| (2, 1, c)),
        };
        if let Some((class, name, c)) = failed {
            let at = (c[class].to_string(), c[name].to_string());
            out.failed.insert(of_class(at));
        }
        names_failure = line.ends_with(") Failure:") || line.ends_with(") Error:");
        if std::mem::take(&mut bare_part) && line.contains(" ... ") && beside(line).is_none() {
            continue;
        }
        let test = UNITTEST.captures(line).filter(|_| !run.minitest);
        // A text that only looks like one: `refund (pay.py)`.
        let test = test.filter(|c| line.contains(" ...") || is_test(&c[1], &c[2]));
        if let Some(c) = test {
            let at = of_class((c[2].to_string(), c[1].to_string()));
            let title = c.get(3).or(c.get(4)).map(|m| m.as_str().to_string());
            let said = c.get(5).map_or("", |m| m.as_str());
            run.mixed |= beside(said).is_some();
            // A subtest, or a set-up that skips: no test of its own.
            if title.is_some() || at.1.starts_with("setUp") {
                run.settle(title.is_none());
                if title.is_some() {
                    run.part(at.clone());
                    bare_part = !line.contains(" ...");
                }
                if said.starts_with("skipped") {
                    out.named.push(SkipNote::unittest(&at.0, &at.1, title));
                }
                continue;
            }
            run.settle(run.held.as_ref() != Some(&at));
            // `oktest_a (m.T.test_a)`: something was printed before it. A module
            // that skips is `p.test_m (….ModuleSkipped.p.test_m)`.
            let last = c[2].rsplit('.').next().unwrap_or_default();
            run.mixed |= last.starts_with("test") && c[1].ends_with(last) && !c[2].ends_with(&c[1]);
            run.begin(at);
            if let Some(m) = ENDED.find(said) {
                run.end(m.as_str(), RESULT.is_match(said));
            } else {
                // Its docstring comes next, or what it prints.
                bare = !line.contains(" ...");
            }
        } else if let Some(c) = MINITEST.captures(line).filter(|c| !c[1].contains("#test_")) {
            run.begin((c[1].to_string(), c[2].to_string()));
            run.end(&c[3], true);
        } else if let Some(c) = BEGINS.captures(line).filter(|_| run.minitest) {
            run.begin((c[1].to_string(), c[2].to_string()));
            run.mixed |= line.matches("#test_").count() > 1;
            if let Some(c) = ENDS.captures(line) {
                run.end(&c[1], false);
            }
        } else if let Some(c) = ENDS.captures(line).filter(|_| run.minitest) {
            run.end(&c[1], false);
        } else if line == "# Running:" {
            run.mixed |= run.began();
            run.minitest = true;
        } else if let Some(c) = MINITEST_AT.captures(line).filter(|_| after_skip) {
            run.listed.insert((c[1].to_string(), c[2].to_string()));
        } else if let Some(c) = RAN.captures(line) {
            let before = (!believed).then(|| std::mem::take(&mut out.shown));
            run.sum(number(&c[1]), None, out);
            out.shown = before.unwrap_or_else(|| std::mem::take(&mut out.shown));
            out.ran.insert(Language::Python);
            ran = true;
        } else if !run.minitest && run.text(line, after_name) {
            // It is of a list that unittest writes.
        } else if let Some(c) = [&MINITEST_SUM, &UNITTEST_SUM, &PYTEST_SUM]
            .iter()
            .find_map(|r| r.captures(line))
        {
            if let Some(n) = c.get(2) {
                out.ran.insert(Language::Ruby);
                let skips = number(n.as_str());
                run.sum(number(&c[1]), Some(skips), out);
                out.counted += skips;
            } else {
                out.counted += number(&c[1]);
            }
            out.summaries += 1;
            out.by_unittest |= UNITTEST_SUM.is_match(line);
        } else if NO_SKIP.is_match(line) || line == "OK" && ran {
            out.summaries += 1;
            ran = false;
        } else if let Some(c) = PYTEST_AT.captures(line) {
            let number = |i: usize| c.get(i).map_or(0, |n| number(n.as_str()));
            out.at.push((c[2].to_string(), number(3), number(1)));
        } else if line.starts_with("Pending: ") {
            pending = true;
        } else if line == "Failures:" || line.starts_with("Finished in ") {
            pending = false;
        } else if pending && let Some(c) = RSPEC_AT.captures(line) {
            out.named.push(SkipNote {
                file: c[1].to_string(),
                line: c[2].parse().ok(),
                ..SkipNote::default()
            });
        } else {
            names_skip = line.ends_with("Skipped:");
        }
    }
    run.tell(out);
}

/// What the skips of a run say of a mapped test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Skipped {
    /// The runner names it, or the subtest that the tag is about.
    Named(String),
    /// A test of its name was skipped, and another one was not.
    Shared,
    /// Each test that can skip was skipped, and it is one. How many were.
    Counted(usize),
    /// It can be one of those that were skipped.
    Perhaps(usize),
    /// Its title is not known, and nothing in the source has that of one that
    /// was skipped.
    Unread,
    /// Node's list does not have it for sure: its title is not known or not its
    /// own, or the list is not whole.
    Unlisted,
}

/// What a run's skips say of `test` for `spec`.
pub(crate) fn of(
    skips: &RunSkips,
    can: &CanSkip,
    tests: &[TestCase],
    focuses: &[Focus],
    test: &TestCase,
    spec: &RequirementSpec,
) -> Option<Skipped> {
    let (mut note, mut lacks) = (None, None);
    for listed in can.listed.iter().filter(|l| l.covers(test)) {
        let (said, why) = listed.matches.for_requirement(test, spec);
        lacks = lacks.or(can.lacks(listed, test, said));
        if listed.doubtful {
            let is = matches!(said, Observation::Ignored | Observation::Ambiguous);
            note = note.or(is.then_some(Skipped::Perhaps(listed.skipped.len())));
            continue;
        }
        if said == Observation::Passed {
            match listed.settles {
                true => return note.or(lacks),
                false => continue,
            }
        }
        // Another runner of the same command can still tell of it below.
        if let Some(skipped) = listed.of(test, said, why) {
            return Some(skipped);
        }
    }
    if let Some(said) = can.reported.get(&(test.file.clone(), test.line)) {
        return Some(said.clone());
    }
    if lacks.is_some() {
        return lacks;
    }
    let named: Vec<&SkipNote> = can.notes(test).map(|i| &skips.named[i]).collect();
    if named.iter().any(|n| n.subtest.is_none()) && !can.passed_elsewhere(test) {
        return Some(Skipped::Named("the runner says that it was skipped".into()));
    }
    // A subtest: it matters to the tag that is about it.
    // The source's names of Python's subtests have no brackets.
    let plain = |s: &str| squeeze(&s.replace(['[', ']'], " "));
    let subtests: BTreeSet<String> = named
        .iter()
        .filter_map(|n| n.subtest.as_deref().map(plain))
        .collect();
    if !subtests.is_empty()
        && let Some(ids) = matcher::only_tags(test, spec)
    {
        let about = focuses.iter().filter(|f| {
            let t = &tests[f.test];
            (t.line, &t.file) == (test.line, &test.file)
                && ids.iter().any(|id| id.eq_ignore_ascii_case(&f.id))
        });
        for f in about {
            let is_skipped = |s: &crate::analyzer::subtests::Subtest| match s.path.last() {
                Some(Some(name)) => subtests.contains(&plain(name)),
                _ => false,
            };
            if !f.of.is_empty() && f.of.iter().all(is_skipped) {
                return Some(Skipped::Named(
                    "the runner says that the subtest the tag is about was skipped".into(),
                ));
            }
        }
    }
    if note.is_some() {
        return note;
    }
    let language = super::language(test)?;
    let left = can.left.get(&language).copied().unwrap_or(0);
    let noted = (left > 0 && !can.passed_elsewhere(test)).then_some(Skipped::Perhaps(left));
    let key = (test.file.clone(), test.line);
    if !skips.named.is_empty() || skips.counted == 0 || !can.tests.contains(&key) {
        return noted;
    }
    let fewest = can.fewest.get(&(language, skips.by_unittest));
    let all = fewest.is_some_and(|n| skips.counted >= *n) && skips.summaries == 1;
    Some(if all {
        Skipped::Counted(skips.counted)
    } else {
        Skipped::Perhaps(skips.counted)
    })
}

/// Whether the runner says of `test` what the note says.
fn is_of(note: &SkipNote, test: &TestCase) -> bool {
    if let Some(line) = note.line {
        return line == test.line
            && (test.file == note.file || test.file.ends_with(&format!("/{}", note.file)));
    }
    let class = test.scope.last().map_or("", String::as_str);
    let last = class.rsplit("::").next().unwrap_or(class);
    let same_module =
        || note.module.is_empty() || is_module(&test.file, &note.module) && !is_apart(test, note);
    // `setUpClass (m.TestA)`, `setUpModule (m)`.
    match note.name.as_str() {
        "setUpClass" => return note.class == last && same_module(),
        "setUpModule" => {
            let module = match note.module.as_str() {
                "" => note.class.clone(),
                package => format!("{package}.{}", note.class),
            };
            return !module.is_empty() && is_file_of(&test.file, &module);
        }
        _ => {}
    }
    let name = numbered(&note.name);
    note.class == last && (note.name == test.name || name == Some(&test.name)) && same_module()
}

/// Whether the note is on a module of the test file's name in another
/// package: `p2.test_same` for `p1/test_same.py`.
fn is_apart(test: &TestCase, note: &SkipNote) -> bool {
    let path = test.file.strip_suffix(".py").unwrap_or(&test.file);
    let mut both = path.rsplit('/').zip(note.module.rsplit('.'));
    both.next().is_some_and(|(a, b)| a == b) && both.any(|(a, b)| a != b)
}

/// Whether `file` is the module `module`, by its whole name.
fn is_file_of(file: &str, module: &str) -> bool {
    let path = file.strip_suffix(".py").unwrap_or(file);
    let path = path.strip_suffix("/__init__").unwrap_or(path);
    let module = module.replace('.', "/");
    path.strip_suffix(module.as_str())
        .is_some_and(|before| before.is_empty() || before.ends_with('/'))
}

/// Which tests have something in the source that can skip them when they
/// run: in the body, a hook, a fixture, or a class they inherit.
#[derive(Default)]
pub(crate) struct CanSkip {
    tests: BTreeSet<Test>,
    /// The fewest skips that can be all of them, by the language and whether
    /// unittest counts. None where one test can be counted several times.
    fewest: HashMap<(Language, bool), usize>,
    /// The tests that a pass is of, by the class that it names: another class
    /// with a test of that name says nothing.
    passed: BTreeSet<Test>,
    /// Those that a line says passed, and that nothing says were skipped.
    shown: BTreeSet<Test>,
    /// The notes of a run that can be about each.
    notes: BTreeMap<Test, Vec<usize>>,
    /// What node lists, and then what others printed.
    listed: Vec<Listed>,
    /// What the lines of pytest and the sums of classes say.
    reported: BTreeMap<Test, Skipped>,
    /// The skips of a language that can be of any test which is not among
    /// `passed`.
    left: HashMap<Language, usize>,
    /// How many tests the source marks as skipped.
    marked: usize,
    /// The files with tests of `node:test`, if there is a list of node, and the
    /// suites that each title stands in there.
    of_node: HashSet<String>,
    scopes: HashMap<String, Vec<Vec<String>>>,
    /// How many runs that list is of, whether these are all, and the option that
    /// leaves out tests.
    lists: usize,
    has_all_runs: bool,
    option: Option<&'static str>,
}

/// What results that only tell of skips say of each test.
struct Listed {
    /// The languages of the runner. Those that are read here are node's, or
    /// say so: a JUnit document that a program in another language prints can
    /// be what it was asked to write.
    of: Vec<Language>,
    /// It names those that passed, and each skip: that is all there is.
    settles: bool,
    /// It names those that can have run as well.
    doubtful: bool,
    matches: Matches,
    complete: bool,
    /// The names that were skipped, and with what is around them.
    skipped: HashSet<String>,
    gone: HashSet<Vec<String>>,
    /// What had something in it that ran.
    live: HashSet<Vec<String>>,
    /// Node wrote it: how many results each name has, and the names of what has
    /// something in it there.
    by_node: bool,
    times: HashMap<String, usize>,
    around: HashSet<String>,
}

impl Listed {
    fn new(
        (of, settles, doubtful): (&[Language], bool, bool),
        obs: &ObservedTests,
        root: &Path,
        command: Option<&str>,
        tests: &[TestCase],
        focuses: &[Focus],
    ) -> Self {
        let mut skipped: HashSet<String> = obs.ignored.iter().map(|n| squeeze(n)).collect();
        // Those without a place are in nothing.
        let placed: HashSet<&str> = obs.located.iter().map(|r| r.name.as_str()).collect();
        let alone = obs.ignored.iter().filter(|n| !placed.contains(n.as_str()));
        let mut gone: HashSet<Vec<String>> = alone.map(|n| vec![squeeze(n)]).collect();
        let mut live = HashSet::new();
        for r in &obs.located {
            let mut path: Vec<String> = r.suites.iter().map(|s| squeeze(s)).collect();
            if r.outcome == "ignored" {
                skipped.insert(squeeze(&r.name));
                path.push(squeeze(&r.name));
                gone.insert(path);
            } else {
                while !path.is_empty() && live.insert(path.clone()) {
                    path.pop();
                }
            }
        }
        let around = obs.located.iter().flat_map(|r| &r.suites);
        let mut times: HashMap<String, usize> = HashMap::new();
        for name in obs.passed.iter().chain(&obs.failed).chain(&obs.ignored) {
            *times.entry(squeeze(name)).or_default() += 1;
        }
        let whole = obs.complete;
        let read_for = super::ReadFor::Skips { whole };
        Self {
            of: of.to_vec(),
            settles,
            doubtful,
            matches: super::match_listed(Some(root), command, obs, tests, focuses, read_for),
            complete: obs.complete,
            skipped,
            gone,
            live,
            by_node: false,
            times,
            around: around.map(|s| squeeze(s)).collect(),
        }
    }

    /// How many of those that it names as skipped no known test can be. Their
    /// tests have other titles, or are in the source in no way that is read.
    fn unknown(&self, tests: &[TestCase]) -> usize {
        let mut names: HashSet<String> = HashSet::new();
        let mut patterns: Vec<Vec<String>> = Vec::new();
        for t in tests.iter().filter(|t| self.covers(t)) {
            let own = [&t.name].into_iter().chain(&t.titles).chain(&t.scope);
            names.extend(own.map(|n| squeeze(n)));
            patterns.extend(super::title_pattern(t));
        }
        let known = |n: &str| {
            let end = n.find(['(', '[', '/']).unwrap_or(n.len());
            names.contains(n) || names.contains(n[..end].trim())
        };
        let left = self.skipped.iter().filter(|n| !known(n));
        let fits = |n: &String| patterns.iter().any(|p| super::fits_pattern(n, p));
        // Many of them are not looked at one by one.
        let few = left.clone().take(64).filter(|n| !fits(n)).count();
        few + left.skip(64).count()
    }

    fn covers(&self, test: &TestCase) -> bool {
        super::language(test).is_some_and(|l| self.of.contains(&l))
    }

    /// Refuses only what was skipped: that a test is not among the results
    /// can be for want of its title.
    fn of(&self, test: &TestCase, said: Observation, why: Option<String>) -> Option<Skipped> {
        let named = |why: &str| Some(Skipped::Named(why.to_string()));
        if said == Observation::Ignored {
            let why = why.as_deref();
            return named(why.unwrap_or("the runner says that it was skipped"));
        }
        let name = squeeze(&test.name);
        let pattern = super::title_pattern(test);
        let scope: Vec<String> = test.scope.iter().map(|s| squeeze(s)).collect();
        let whole = |path: &[String]| {
            self.gone.contains(path) && (pattern.is_none() || !self.live.contains(path))
        };
        if (1..=scope.len()).any(|n| whole(&scope[..n])) {
            return named("the runner says that the suite around it was skipped");
        }
        if said == Observation::Ambiguous {
            let fits = |p: &Vec<String>| self.skipped.iter().any(|n| super::fits_pattern(n, p));
            return (self.skipped.contains(&name) || pattern.as_ref().is_some_and(fits))
                .then_some(Skipped::Shared);
        }
        // A title that the source does not tell, and a skip of a title that
        // nothing in the source has.
        if said == Observation::NotObserved && self.matches.is_unread(test) {
            return Some(Skipped::Unread);
        }
        // A subtest that is not there, where its siblings are.
        why.filter(|_| self.complete).map(Skipped::Named)
    }
}

/// Vitest writes why a test was skipped after its title, `↓ adds [no db]`,
/// and a title can end so as well: it is a note where the source has the
/// title without it, and not the whole.
fn without_notes(obs: &ObservedTests, tests: &[TestCase]) -> ObservedTests {
    let mut obs = obs.clone();
    let is_script =
        |t: &&TestCase| super::language(t).is_some_and(|l| super::reporters::SCRIPTS.contains(&l));
    let mut names: HashSet<String> = HashSet::new();
    let mut patterns: Vec<Vec<String>> = Vec::new();
    for t in tests.iter().filter(is_script) {
        names.extend([&t.name].into_iter().chain(&t.titles).map(|n| squeeze(n)));
        patterns.extend(super::title_pattern(t));
    }
    let is_title = |n: &str| {
        let n = squeeze(n);
        names.contains(&n) || patterns.iter().any(|p| super::fits_pattern(&n, p))
    };
    let cut = |name: &mut String| {
        let Some((title, _)) = name.split_once(" [").filter(|_| name.ends_with(']')) else {
            return;
        };
        let title = title.trim_end().to_string();
        // `pay > adds` of a reporter that writes the suites before it.
        let last = |n: &str| n.rsplit(" > ").next().unwrap_or(n).to_string();
        if !is_title(&last(name)) && is_title(&last(&title)) {
            *name = title;
        }
    };
    obs.ignored.iter_mut().for_each(cut);
    let ignored = obs.located.iter_mut().filter(|r| r.outcome == "ignored");
    ignored.for_each(|r| cut(&mut r.name));
    obs
}

/// A result of the test `name` in `class`, as pytest's reports have it.
pub(super) fn result(class: String, name: &str, outcome: &str) -> LocatedResult {
    LocatedResult {
        name: name.to_string(),
        file: String::new(),
        outcome: outcome.to_string(),
        within: vec![class],
        suites: Vec::new(),
        line: None,
        times: 1,
    }
}

/// A test by its file and line.
type Test = (String, usize);

/// A class of a file: its rows from 1, its name and what it inherits.
struct Class<'a> {
    name: &'a str,
    of: Vec<&'a str>,
    rows: (usize, usize),
    file: &'a str,
}

/// What a skip that stands in no test is counted for once.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Once {
    /// A module that is loaded: every runner.
    Module,
    /// `setUpModule` and `setUpClass`: unittest alone.
    SetUpModule,
    SetUpClass,
}

impl CanSkip {
    /// Reads what the notes of a run can be about, and for a run that only
    /// counts its skips the Python and Ruby files of the project.
    pub fn read(
        skips: &RunSkips,
        root: &Path,
        command: Option<&str>,
        files: &[ScannedFile],
        tests: &[TestCase],
        focuses: &[Focus],
    ) -> Self {
        let node = [&skips.listed, &skips.printed].into_iter().flatten();
        let node = node.map(|obs| {
            let of = (super::reporters::SCRIPTS, obs.complete, false);
            (of, Cow::Borrowed(obs))
        });
        let others = skips.reported.iter().flat_map(|r| {
            let of = r.of.as_slice();
            let once = r.lists && (r.runs == 1 || r.counted == 0);
            let of_scripts = of == super::reporters::SCRIPTS;
            let results = r.results.as_ref();
            let results = results.map(|obs| match of_scripts {
                true => Cow::Owned(without_notes(obs, tests)),
                false => Cow::Borrowed(obs),
            });
            let sure = results.map(|obs| ((of, once, false), obs));
            let doubtful = r.doubtful.as_ref();
            // First, as a pass in the others ends the search.
            let doubtful = doubtful.map(|obs| ((of, false, true), Cow::Borrowed(obs)));
            doubtful.into_iter().chain(sure)
        });
        let mut out = Self {
            listed: node
                .chain(others)
                .map(|(of, obs)| Listed::new(of, &obs, root, command, tests, focuses))
                .collect(),
            marked: tests.iter().filter(|t| t.skipped).count(),
            ..Self::default()
        };
        if skips.listed.is_some() {
            out.listed[0].by_node = true;
            let takes = |f: &&ScannedFile| {
                crate::zero_tests::takes_node_tests(&root.join(&f.rel_path), &f.source, 0)
            };
            let of_node = files.iter().filter(takes);
            out.of_node = of_node.map(|f| f.rel_path.clone()).collect();
            out.lists = skips.lists;
            for t in tests.iter().filter(|t| out.of_node.contains(&t.file)) {
                let of = out.scopes.entry(squeeze(&t.name)).or_default();
                of.push(t.scope.clone());
            }
        }
        for i in 0..out.listed.len() {
            let l = &out.listed[i];
            let (of, n) = (l.of.clone(), l.unknown(tests));
            out.leave(&of, n);
        }
        for r in &skips.reported {
            out.read_counts(r, files, tests);
        }
        let of = |said: Vec<LocatedResult>, is: Observation| -> BTreeSet<Test> {
            if said.is_empty() {
                return BTreeSet::new();
            }
            let obs = ObservedTests {
                formats: Vec::new(),
                complete: true,
                passed: Vec::new(),
                failed: Vec::new(),
                ignored: Vec::new(),
                located: said,
                hints: ResultHints::default(),
            };
            let matches = super::match_results_of(Some(root), command, &obs, tests);
            let of = tests.iter().filter(|t| matches.of(t) == is);
            of.map(|t| (t.file.clone(), t.line)).collect()
        };
        if !skips.named.is_empty() {
            let passed = skips.passed.iter();
            let passed = passed.map(|(class, name)| result(class.clone(), name, "passed"));
            out.passed = of(passed.collect(), Observation::Passed);
            out.read_notes(skips, tests);
            out.read_heirs(skips, files, tests);
            // Those that only the imports lead to, from the class that was
            // skipped.
            let skipped = skips.named.iter().filter(|n| {
                n.subtest.is_none()
                    && n.line.is_none()
                    && !matches!(n.name.as_str(), "setUpClass" | "setUpModule")
            });
            let skipped = skipped.map(|n| {
                let class = match n.module.as_str() {
                    "" => n.class.clone(),
                    module => format!("{module}.{}", n.class),
                };
                result(class, &n.name, "ignored")
            });
            let whole = skips.named.iter().position(|n| n.subtest.is_none());
            for test in of(skipped.collect(), Observation::Ignored) {
                if !out.passed.contains(&test) {
                    out.notes
                        .entry(test)
                        .or_insert_with(|| whole.into_iter().collect());
                }
            }
            let known: HashSet<usize> = out.notes.values().flatten().copied().collect();
            // One that passed as well is in no doubt.
            let unknown = (0..skips.named.len()).filter(|i| !known.contains(i));
            out.leave(&[Language::Python, Language::Ruby], unknown.count());
        } else if skips.counted > 0 {
            out.read_source(files, tests);
            // Pytest counts one that is skipped like any other test.
            if tests
                .iter()
                .any(|t| super::language(t) == Some(Language::Python))
                && skips_a_doctest(root, files)
            {
                out.fewest.retain(|(l, _), _| *l != Language::Python);
            }
            let of = [Language::Python, Language::Ruby];
            let is_mine = |t: &&TestCase| super::language(t).is_some_and(|l| of.contains(&l));
            let marked = tests.iter().filter(is_mine).filter(|t| t.skipped).count();
            let explained = skips.summaries == 1 && marked == skips.counted;
            if !out.read_lines(skips, files, tests) && !explained {
                out.leave(&of, skips.counted);
            }
        }
        // A run of unittest that nothing in the command starts is one in a test.
        let (by, all) = super::outside::Outside::of_command(Some(root), command).runners();
        let can = |by: &By| *by == By::Unittest || super::outside::languages(*by).is_empty();
        let by_unittest = !all || by.iter().any(can);
        let shown = skips.shown.iter();
        let shown = shown.map(|(class, name)| result(class.clone(), name, "passed"));
        out.shown = of(shown.collect(), Observation::Passed);
        let can = |t: &Test| by_unittest || !t.0.ends_with(".py");
        out.shown.retain(|t| !out.notes.contains_key(t) && can(t));
        out
    }

    /// `command` starts these `runs`. What node's list does not have did not run
    /// only if the list is of each of them.
    pub fn of_runs(&mut self, command: &str, runs: &[Started]) {
        let of_node = runs.iter().filter(|r| crate::node_run::is_run(&r.text));
        let n = of_node.clone().filter(|r| !r.again).count();
        self.has_all_runs = (1..=self.lists).contains(&n) && !runs.iter().any(Started::is_several);
        let has = |o: &&str| command.contains(o) || of_node.clone().any(|r| r.text.contains(o));
        self.option = crate::node_run::LEAVES.into_iter().find(has);
    }

    /// What it means that node's list does not have `test`, or that what it has
    /// can be of another one: a suite, or one of the same title.
    fn lacks(&self, listed: &Listed, test: &TestCase, said: Observation) -> Option<Skipped> {
        if !listed.by_node || !self.of_node.contains(&test.file) {
            return None;
        }
        let name = squeeze(&test.name);
        let is_around = listed.around.contains(&name);
        if said != Observation::NotObserved {
            let unclear = said == Observation::Ambiguous;
            let same = self.scopes.get(&name).into_iter().flatten();
            let same = same.filter(|s| unclear || **s == test.scope).count();
            let n = listed.times.get(&name).copied().unwrap_or(0);
            return (n > 0 && n < same && !is_around).then_some(Skipped::Unlisted);
        }
        // One that is called like a file is taken for that.
        let untitled = listed.matches.is_untitled(test) || super::is_js_file(&name);
        // One that is in the list, and was left out since it can be of another
        // project, is not missing.
        let is_there = listed.times.contains_key(&name);
        if is_there || is_around || untitled || !listed.complete || !self.has_all_runs {
            return Some(Skipped::Unlisted);
        }
        let why = "Node's list of the tests that ran does not have it";
        Some(Skipped::Named(match &self.option {
            Some(o) => format!("{why}, and the command leaves tests out by `{o}`"),
            None => why.into(),
        }))
    }

    /// pytest's `-rs` gives the line of each `skip()`, and of a test that is
    /// marked: those in a test say that it was skipped, and when each is in
    /// one, no other test was: returns whether that is so.
    fn read_lines(&mut self, skips: &RunSkips, files: &[ScannedFile], tests: &[TestCase]) -> bool {
        let mut by_line: HashMap<usize, Vec<(&str, usize)>> = HashMap::new();
        for (file, line, n) in &skips.at {
            by_line.entry(*line).or_default().push((file, *n));
        }
        if by_line.is_empty() {
            return false;
        }
        // Not where another run, or another row, can have passed.
        let mut placed = 0;
        let mut cases: BTreeSet<Test> = BTreeSet::new();
        let python = || files.iter().filter(|f| f.language == Language::Python);
        let several = skips.summaries != 1
            || python().any(|f| f.source.contains("def pytest_generate_tests"));
        let with_params = fixtures_with_params(python());
        let mut by_file: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
        for t in tests {
            by_file.entry(&t.file).or_default().push(t);
        }
        for f in python() {
            let Some(of) = by_file.get(f.rel_path.as_str()) else {
                continue;
            };
            let lines: Vec<&str> = f.source.lines().collect();
            // From its first decorator on.
            let from = |t: &TestCase| {
                let above = lines[..t.line.saturating_sub(1).min(lines.len())].iter();
                let is = |l: &&&str| !l.is_empty() && !l.trim_start().starts_with(['#', 'd', 'c']);
                t.line - above.rev().take(20).take_while(is).count()
            };
            let inside = innermost(lines.len(), of.iter().map(|t| (from(t), t.end_line)));
            // One above a class, or in `pytestmark`, is about each test here.
            let mut has_rows: HashSet<Option<usize>> = HashSet::new();
            let rows = lines.iter().zip(&inside[1..]);
            let is_row = |l: &str, inside: bool| {
                let mut words = l.split(|c: char| !c.is_alphanumeric() && c != '_');
                !l.trim_start().starts_with('#')
                    && (l.contains(".parametrize(")
                        || (inside || l.contains("usefixtures"))
                            && words.any(|w| with_params.contains(w)))
            };
            has_rows.extend(rows.filter(|(l, i)| is_row(l, i.is_some())).map(|r| r.1));
            for (line, i) in inside.iter().enumerate() {
                let (Some(t), Some(notes)) = (i.map(|t| of[t]), by_line.get(&line)) else {
                    continue;
                };
                let is_here = |(file, _): &&(&str, usize)| {
                    f.rel_path
                        .strip_suffix(file)
                        .is_some_and(|l| l.is_empty() || l.ends_with('/'))
                };
                let Some((file, n)) = notes.iter().find(is_here) else {
                    continue;
                };
                placed += n;
                let key = (t.file.clone(), t.line);
                if several || has_rows.contains(&None) || has_rows.contains(i) {
                    cases.insert(key);
                } else {
                    let why = format!("pytest says that it was skipped, at {file}:{line}");
                    self.reported.insert(key, Skipped::Named(why));
                }
            }
        }
        let all = placed >= skips.counted;
        if all {
            self.tests = cases;
        }
        all
    }

    fn read_notes(&mut self, skips: &RunSkips, tests: &[TestCase]) {
        // By the line or the name; a note on a class or module by neither.
        let mut lines: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut names: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut around: BTreeMap<(&str, &str, &str), usize> = BTreeMap::new();
        for (i, n) in skips.named.iter().enumerate() {
            match (n.line, n.name.as_str()) {
                (Some(line), _) => lines.entry(line).or_default().push(i),
                (None, "setUpClass" | "setUpModule") => {
                    around.entry((&n.name, &n.module, &n.class)).or_insert(i);
                }
                (None, name) => {
                    names.entry(name).or_default().push(i);
                    // minitest/spec: `test_0001_adds two`.
                    if let Some(title) = numbered(name) {
                        names.entry(title).or_default().push(i);
                    }
                }
            }
        }
        // By the class, or by the last name of the module: each of many
        // classes can have a note.
        let mut near_by: HashMap<&str, Vec<usize>> = HashMap::new();
        for ((_, _, class), &i) in &around {
            let last = class.rsplit('.').next().unwrap_or(class);
            near_by.entry(last).or_default().push(i);
        }
        // Many tests are in one class of one file.
        let mut places: BTreeMap<(&str, Option<&String>), Vec<usize>> = BTreeMap::new();
        for t in tests {
            let place = (t.file.as_str(), t.scope.last());
            let of_place = places.entry(place).or_insert_with(|| {
                let class = t.scope.last().map_or("", String::as_str);
                let class = class.rsplit("::").next().unwrap_or(class);
                let file = t.file.strip_suffix(".py").unwrap_or(&t.file);
                let file = file.strip_suffix("/__init__").unwrap_or(file);
                let module = file.rsplit('/').next().unwrap_or(file);
                let keys = BTreeSet::from([class, module]);
                let of = keys.into_iter().filter_map(|k| near_by.get(k)).flatten();
                of.copied().filter(|&i| is_of(&skips.named[i], t)).collect()
            });
            let near = lines
                .get(&t.line)
                .into_iter()
                .chain(names.get(t.name.as_str()));
            let mut of: Vec<usize> = near
                .flatten()
                .copied()
                .filter(|&i| is_of(&skips.named[i], t))
                .collect();
            of.extend(of_place.iter());
            if !of.is_empty() {
                self.notes.insert((t.file.clone(), t.line), of);
            }
        }
    }

    /// The notes on a class that has its tests from another: when no test of
    /// that name passed anywhere, none of them ran.
    fn read_heirs(&mut self, skips: &RunSkips, files: &[ScannedFile], tests: &[TestCase]) {
        // The tests by their class, and by their class and name.
        let mut of_class: HashMap<&str, Vec<&TestCase>> = HashMap::new();
        let mut of_name: HashMap<(&str, &str), Vec<&TestCase>> = HashMap::new();
        for t in tests {
            let Some(class) = t.scope.last() else {
                continue;
            };
            of_class.entry(class).or_default().push(t);
            of_name.entry((class, &t.name)).or_default().push(t);
        }
        // One with a name that several classes have is not known.
        let mut bases: HashMap<&str, Option<Vec<&str>>> = HashMap::new();
        for f in files {
            if !matches!(f.language, Language::Python | Language::Ruby) {
                continue;
            }
            let lines: Vec<&str> = f.source.lines().collect();
            for c in classes_of(&f.rel_path, &lines) {
                let of = bases.entry(c.name);
                of.and_modify(|b| *b = None).or_insert(Some(c.of));
            }
        }
        let above = |class: &'_ str| {
            let mut all: Vec<&str> = Vec::new();
            let mut open = vec![bases.get_key_value(class)];
            while let Some(next) = open.pop().filter(|_| all.len() < 64) {
                let Some((name, Some(of))) = next else {
                    continue;
                };
                if !all.contains(name) {
                    all.push(name);
                    open.extend(of.iter().map(|b| bases.get_key_value(b)));
                }
            }
            all.into_iter().skip(1).collect::<Vec<&str>>()
        };
        let mut known: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut done: HashSet<&str> = HashSet::new();
        for (i, note) in skips.named.iter().enumerate() {
            let class = note.class.as_str();
            if class.is_empty() || note.subtest.is_some() || note.name == "setUpModule" {
                continue;
            }
            let above = known.entry(class).or_insert_with(|| above(class));
            let whole = note.name == "setUpClass";
            // The class has a test of its own by that name.
            if !whole && of_name.contains_key(&(class, &note.name)) {
                continue;
            }
            for base in above.iter() {
                let of = if whole {
                    let new = done.insert(base);
                    of_class.get(base).filter(|_| new)
                } else {
                    of_name.get(&(*base, &note.name))
                };
                for t in of.into_iter().flatten() {
                    let test = (t.file.clone(), t.line);
                    if !self.passed.contains(&test) {
                        let of = self.notes.entry(test);
                        of.or_insert_with(|| vec![i]);
                    }
                }
            }
        }
    }

    fn notes(&self, test: &TestCase) -> impl Iterator<Item = usize> + '_ {
        let of = self.notes.get(&(test.file.clone(), test.line));
        of.into_iter().flatten().copied()
    }

    /// Whether the test itself passed all the same: in a second run, or in a
    /// class that has it from this one.
    fn passed_elsewhere(&self, test: &TestCase) -> bool {
        self.passed.contains(&(test.file.clone(), test.line))
    }

    /// Whether a line of the output says that the test passed.
    pub fn shown(&self, test: &TestCase) -> bool {
        self.shown.contains(&(test.file.clone(), test.line))
    }

    /// Whether a reporter whose lines are no evidence lists it as passed.
    pub fn is_listed(&self, test: &TestCase) -> bool {
        let mut lists = self.listed.iter().filter(|l| !l.doubtful && l.covers(test));
        lists.any(|l| l.matches.of(test) == Observation::Passed)
    }

    /// How many tests a run left out of which `test` can be one: those of its
    /// language, unless the output names it as passed.
    /// Skips of an unknown runner that are as many as the source marks are
    /// those.
    pub fn left_out(&self, by: &[LeftOut], test: &TestCase) -> usize {
        let ran = self.passed_elsewhere(test) || self.shown(test) || self.is_listed(test);
        let language = super::language(test).filter(|_| !ran);
        let of = |l: &&LeftOut| {
            language.is_some_and(|t| l.of.contains(&t)) && !(l.skips && l.count == self.marked)
        };
        by.iter().filter(of).map(|l| l.count).sum()
    }

    fn leave(&mut self, of: &[Language], n: usize) {
        for l in of.iter().filter(|_| n > 0) {
            *self.left.entry(*l).or_default() += n;
        }
    }

    /// The skips that a reporter only counts, for a class or for all.
    fn read_counts(&mut self, by: &ReportedSkips, files: &[ScannedFile], tests: &[TestCase]) {
        // xUnit's `SkipUnless` and NUnit's `Until` let one run all the same.
        let conditional = |f: &&ScannedFile| {
            let words = ["SkipUnless", "SkipWhen", "Until"];
            f.language == Language::CSharp && words.iter().any(|w| f.source.contains(w))
        };
        let conditional = files.iter().filter(conditional);
        let conditional: HashSet<&str> = conditional.map(|f| f.rel_path.as_str()).collect();
        // Whether those that are marked, and never run, are all that a count
        // is about.
        let explained = |of: &[&TestCase], n: usize, runs: usize| {
            let marked: Vec<_> = of.iter().filter(|t| t.skipped).collect();
            let once = |t: &&&TestCase| {
                t.kind != TestKind::Parameterised && !conditional.contains(t.file.as_str())
            };
            marked.iter().all(once) && (n == marked.len() || n == marked.len() * runs)
        };
        let mine = |t: &&TestCase| super::language(t).is_some_and(|l| by.of.contains(&l));
        let mine: Vec<&TestCase> = tests.iter().filter(mine).collect();
        if by.counted > 0 && !explained(&mine, by.counted, by.runs) {
            self.leave(&by.of, by.counted);
        }
        let mut of_name: HashMap<&str, Vec<&TestCase>> = HashMap::new();
        for t in mine.iter().filter(|_| !by.classes.is_empty()) {
            of_name
                .entry(t.scope.last().map_or("", String::as_str))
                .or_default()
                .push(t);
        }
        for (class, sums) in &by.classes {
            let skipped: usize = sums.iter().map(|s| s.1).sum();
            if skipped == 0 {
                continue;
            }
            let within = [class.clone()];
            let class = super::class_parts(&within);
            let of = class.last().and_then(|name| of_name.get(name));
            let fits =
                |t: &&&TestCase| super::class_fit(&class, &t.scope, &t.file) > super::INHERITED;
            let of: Vec<&TestCase> = of.into_iter().flatten().filter(fits).copied().collect();
            let all = sums.iter().all(|(total, skipped)| total == skipped);
            // It has tests from another class, or that the source does not show.
            let has_rows = of.iter().any(|t| t.kind == TestKind::Parameterised);
            let more = sums.iter().any(|s| s.0 > of.len()) && !has_rows;
            if of.is_empty() || more {
                self.leave(&by.of, skipped);
            }
            if !all && explained(&of, skipped, sums.len()) {
                continue;
            }
            for t in of {
                let said = match all {
                    true => Skipped::Named(
                        "the runner says that each test of its class was skipped".into(),
                    ),
                    false => Skipped::Perhaps(skipped),
                };
                self.reported.insert((t.file.clone(), t.line), said);
            }
        }
    }

    fn read_source(&mut self, files: &[ScannedFile], tests: &[TestCase]) {
        static PYTHON: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\bskipTest\(|\bSkipTest\b|\bimportorskip\b|\bskipif\b|\bskipIf\b|\bskipUnless\b|\bpytest\.skip\b|\.mark\.skip\b|\bunittest\.skip\b|^\s*skip\(|^\s*@skip",
            )
        });
        static RUBY: LazyLock<Regex> = LazyLock::new(|| {
            regex(r"(?:^|[\s;{(&|])(?:skip|pending|omit)\b(?:\s*$|\s*[\x22'(:}]|\s+\S)")
        });
        // What skips where it stands, and is no condition for a test.
        static AT_ONCE: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\braise\b.*\bSkipTest\b|\bskipTest\(|\bimportorskip\(|\bpytest\.skip\(|^\s*skip\(",
            )
        });
        static CALLS: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(\w+)\("));
        let mut by_file: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
        for t in tests {
            by_file.entry(&t.file).or_default().push(t);
        }
        let none = Vec::new();
        let read = |f: &ScannedFile| matches!(f.language, Language::Python | Language::Ruby);
        // Functions that skip who calls them: `need_db()`.
        let mut helpers: BTreeSet<&str> = BTreeSet::new();
        let mut defs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for f in files.iter().filter(|f| f.language == Language::Python) {
            let def = innermost_defs(&f.source);
            for (line, def) in f.source.lines().zip(&def) {
                let is_test = def.starts_with("test") || def.starts_with("setUp");
                if !def.is_empty() && !is_test && AT_ONCE.is_match(line) {
                    helpers.insert(def);
                }
            }
            defs.insert(&f.rel_path, def);
        }
        let mut classes: Vec<Class<'_>> = Vec::new();
        let mut open: Vec<&str> = Vec::new();
        // The tests that one count covers.
        let mut modules: BTreeMap<(&str, bool), Vec<Test>> = BTreeMap::new();
        let mut set_ups: BTreeSet<usize> = BTreeSet::new();
        // The languages that a skip outside their tests is about.
        let mut whole: HashSet<Language> = HashSet::new();
        for f in files.iter().filter(|f| read(f)) {
            let python = f.language == Language::Python;
            let skips = if python { &*PYTHON } else { &*RUBY };
            let of = by_file.get(f.rel_path.as_str()).unwrap_or(&none);
            let lines: Vec<&str> = f.source.lines().collect();
            let from = classes.len();
            classes.extend(classes_of(&f.rel_path, &lines));
            let support = !of.is_empty()
                || python
                || f.rel_path
                    .split('/')
                    .any(|p| matches!(p, "test" | "spec" | "tests"));
            if !support {
                continue;
            }
            let around = innermost(lines.len(), classes[from..].iter().map(|c| c.rows));
            let inside = innermost(lines.len(), of.iter().map(|t| (t.line, t.end_line)));
            let def = defs.get(f.rel_path.as_str());
            // Rows whose tests can all be skipped.
            let mut places: BTreeSet<(usize, usize)> = BTreeSet::new();
            for (i, line) in lines.iter().enumerate() {
                let text = line.trim_start();
                if text.starts_with('#') {
                    continue;
                }
                let mut row = i + 1;
                // One skip for a class or a module.
                let once = def.and_then(|def| {
                    let once = match def.get(i).copied()? {
                        "setUpClass" => Once::SetUpClass,
                        "setUpModule" => Once::SetUpModule,
                        "" if around[row].is_none() => Once::Module,
                        _ => return None,
                    };
                    let mut called = CALLS.captures_iter(line).map(|c| c.extract::<1>().1[0]);
                    let is = !text.starts_with("def ")
                        && (AT_ONCE.is_match(line) || called.any(|n| helpers.contains(n)));
                    is.then_some(once)
                });
                if let Some(once) = once.filter(|_| !of.is_empty()) {
                    let place = match (once, around[row]) {
                        (Once::SetUpClass, Some(c)) => {
                            set_ups.insert(from + c);
                            open.push(classes[from + c].name);
                            classes[from + c].rows
                        }
                        (once, _) => {
                            let all = || tests_in(of, (1, lines.len()));
                            modules
                                .entry((&f.rel_path, once == Once::Module))
                                .or_insert_with(all);
                            (1, lines.len())
                        }
                    };
                    places.insert(place);
                    continue;
                }
                // `from unittest import SkipTest` skips nothing.
                let import = text.starts_with("from ") || text.starts_with("import ");
                if (python && import) || !skips.is_match(line) {
                    continue;
                }
                if let Some(t) = inside[row] {
                    self.tests.insert((of[t].file.clone(), of[t].line));
                    continue;
                }
                // A decorator is about what comes after it.
                if text.starts_with('@') {
                    let next = lines[i..].iter().take(50).position(|l| {
                        ["def ", "async ", "class "]
                            .iter()
                            .any(|w| l.trim_start().starts_with(w))
                    });
                    row += next.unwrap_or(0);
                    if let Some(t) = (i + 1..=row).find_map(|r| inside[r]) {
                        self.tests.insert((of[t].file.clone(), of[t].line));
                        continue;
                    }
                }
                match around[row] {
                    Some(c) => {
                        let c = &classes[from + c];
                        places.insert(c.rows);
                        if !c.name.is_empty() {
                            open.push(c.name);
                        }
                    }
                    // For every test of the file, or of the language.
                    None if of.is_empty() => drop(whole.insert(f.language)),
                    None => drop(places.insert((1, lines.len()))),
                }
            }
            for place in places {
                self.tests.extend(tests_in(of, place));
            }
        }
        let of_whole = tests
            .iter()
            .filter(|t| super::language(t).is_some_and(|l| whole.contains(&l)));
        self.tests
            .extend(of_whole.map(|t| (t.file.clone(), t.line)));
        // Those that inherit a class which can skip.
        let mut heirs: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, c) in classes.iter().enumerate() {
            for base in &c.of {
                heirs.entry(base).or_default().push(i);
            }
        }
        let of_class = |c: &Class<'_>| tests_in(by_file.get(c.file).unwrap_or(&none), c.rows);
        let set_up: BTreeSet<&str> = set_ups.iter().map(|&c| classes[c].name).collect();
        let mut done: BTreeSet<&str> = BTreeSet::new();
        while let Some(name) = open.pop() {
            if !done.insert(name) {
                continue;
            }
            for &i in heirs.get(name).into_iter().flatten() {
                self.tests.extend(of_class(&classes[i]));
                open.push(classes[i].name);
                if set_up.contains(name) {
                    set_ups.insert(i);
                }
            }
        }
        // How few skips can be all of them.
        for language in [Language::Python, Language::Ruby] {
            let mut left: BTreeSet<Test> = BTreeSet::new();
            let mut several = false;
            for t in tests
                .iter()
                .filter(|t| super::language(t) == Some(language))
            {
                let key = (t.file.clone(), t.line);
                if !t.skipped && !self.tests.contains(&key) {
                    continue;
                }
                // One that can be counted more than once says nothing.
                several |= t.kind == TestKind::Parameterised
                    || t.scope.iter().any(|c| heirs.contains_key(c.as_str()));
                left.insert(key);
            }
            // `with self.subTest()` counts each.
            several |= files.iter().filter(|f| f.language == language).any(|f| {
                let of = by_file.get(f.rel_path.as_str()).unwrap_or(&none);
                language == Language::Python
                    && has_subtests(&f.source)
                    && opens_subtests(f, of, &left)
            });
            if several {
                continue;
            }
            for by_unittest in [false, true] {
                let mut left = left.clone();
                let mut n = 0;
                let mut take = |of: &[Test]| {
                    let before = left.len();
                    for t in of {
                        left.remove(t);
                    }
                    n += usize::from(left.len() < before);
                };
                let groups = modules.iter().filter(|((_, any), _)| *any || by_unittest);
                groups.for_each(|(_, of)| take(of));
                for &c in set_ups.iter().filter(|_| by_unittest) {
                    take(&of_class(&classes[c]));
                }
                self.fewest.insert((language, by_unittest), n + left.len());
            }
        }
    }
}

/// The fixtures that run a test once for each of their `params`, and those
/// that ask for one of them. Of one that no test has to name (`autouse`), the
/// word `def` stands for every test.
fn fixtures_with_params<'a>(files: impl Iterator<Item = &'a ScannedFile>) -> HashSet<&'a str> {
    static FIXTURE: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"(?m)^[ \t]*@(?:\w+\.)?fixture\b((?s:.*?))^[ \t]*(?:async\s+)?def\s+(\w+)\s*\(((?s:.*?))\)\s*(?:->[^\n]*)?:",
        )
    });
    static PARAMS: LazyLock<Regex> = LazyLock::new(|| regex(r"\bparams\s*="));
    static NAME: LazyLock<Regex> = LazyLock::new(|| regex(r#"\bname\s*=\s*["'](\w+)["']"#));
    static AUTO: LazyLock<Regex> = LazyLock::new(|| regex(r"\bautouse\s*=\s*True\b"));
    let mut found: HashSet<&str> = HashSet::new();
    // By what each asks for: its name, and whether every test has it.
    let mut asked: HashMap<&str, Vec<(&str, bool)>> = HashMap::new();
    let mut open: Vec<(&str, bool)> = Vec::new();
    for c in files.flat_map(|f| FIXTURE.captures_iter(&f.source)) {
        let (_, [marks, name, wants]) = c.extract();
        let name = NAME.captures(marks).map_or(name, |c| c.extract::<1>().1[0]);
        let this = (name, AUTO.is_match(marks));
        if PARAMS.is_match(marks) {
            open.push(this);
        }
        for want in wants.split(',').filter_map(|w| w.split([':', '=']).next()) {
            asked.entry(want.trim()).or_default().push(this);
        }
    }
    while let Some((name, every)) = open.pop() {
        if every {
            found.insert("def");
        }
        if found.insert(name) {
            open.extend(asked.get(name).into_iter().flatten());
        }
    }
    found
}

/// Whether a doctest of the project says that it is to be skipped.
fn skips_a_doctest(root: &Path, files: &[ScannedFile]) -> bool {
    static SKIPS: LazyLock<Regex> = LazyLock::new(|| regex(r"#\s*doctest:.*\+SKIP\b"));
    let is_text = |p: &Path| {
        let ext = p.extension().and_then(|e| e.to_str());
        matches!(ext, Some("txt" | "rst" | "md"))
    };
    let mut sources = files.iter().filter(|f| f.language == Language::Python);
    sources.any(|f| SKIPS.is_match(&f.source))
        || places::files(root, is_text)
            .iter()
            .filter_map(|f| places::read(root, f))
            .any(|text| SKIPS.is_match(&text))
}

/// Whether one of the tests `of` a file that are in `wanted` has subtests.
fn opens_subtests(f: &ScannedFile, of: &[&TestCase], wanted: &BTreeSet<Test>) -> bool {
    let lines: Vec<&str> = f.source.lines().collect();
    let inside = innermost(lines.len(), of.iter().map(|t| (t.line, t.end_line)));
    lines.iter().zip(&inside[1..]).any(|(line, t)| {
        t.is_some_and(|t| wanted.contains(&(of[t].file.clone(), of[t].line))) && has_subtests(line)
    })
}

/// The place of the innermost of `spans` around each row, which are counted
/// from 1.
pub(super) fn innermost(
    rows: usize,
    spans: impl Iterator<Item = (usize, usize)>,
) -> Vec<Option<usize>> {
    let mut all: Vec<(usize, usize, usize)> = spans
        .zip(0..)
        .map(|((from, to), i)| (from, to, i))
        .collect();
    // One that begins with another and is longer is around it.
    all.sort_by_key(|&(from, to, _)| (from, std::cmp::Reverse(to)));
    let mut all = all.into_iter().peekable();
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut out = vec![None; rows + 1];
    for (row, out) in out.iter_mut().enumerate().skip(1) {
        while let Some((_, to, i)) = all.next_if(|s| s.0 <= row) {
            open.push((to, i));
        }
        while open.last().is_some_and(|(to, _)| *to < row) {
            open.pop();
        }
        *out = open.last().map(|(_, i)| *i);
    }
    out
}

/// The function that each line of a Python file is in, `""` for none.
fn innermost_defs(source: &str) -> Vec<&str> {
    static DEF: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(?:async\s+)?def\s+(\w+)"));
    let mut open: Vec<(usize, &str)> = Vec::new();
    let mut out = Vec::new();
    for line in source.lines() {
        let text = line.trim_start();
        if !text.is_empty() && !text.starts_with(['#', ')']) {
            let indent = line.len() - text.len();
            while open.last().is_some_and(|(at, _)| indent <= *at) {
                open.pop();
            }
            if let Some(c) = DEF.captures(line) {
                open.push((indent, c.get(1).map_or("", |m| &line[m.range()])));
            }
        }
        out.push(open.last().map_or("", |(_, name)| name));
    }
    out
}

/// `adds two` of `test_0001_adds two`, as minitest/spec names a method.
fn numbered(name: &str) -> Option<&str> {
    let (number, rest) = name.strip_prefix("test_")?.split_once('_')?;
    (number.len() == 4 && number.chars().all(|c| c.is_ascii_digit())).then_some(rest)
}

fn tests_in(of: &[&TestCase], (from, to): (usize, usize)) -> Vec<(String, usize)> {
    of.iter()
        .filter(|t| (from..=to).contains(&t.line))
        .map(|t| (t.file.clone(), t.line))
        .collect()
}

/// The classes, modules and groups of a file, by their indentation.
fn classes_of<'a>(file: &'a str, lines: &[&'a str]) -> Vec<Class<'a>> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^(\s*)(?:(?:class|module)\s+([\w:]+)\s*(?:\(([^)]*)\)|<\s*([\w:]+))?|(?:RSpec\.)?(?:describe|context)\b)",
        )
    });
    static INCLUDE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^\s*(?:include|prepend|extend)\s+([\w:]+)"));
    let mut out: Vec<Class<'a>> = Vec::new();
    // Those that are not closed yet, with their indentation.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (i, line) in lines.iter().copied().enumerate() {
        let text = line.trim_start();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let indent = line.len() - text.len();
        while open.last().is_some_and(|(at, _)| indent <= *at) {
            let (_, c) = open.pop().expect("just seen");
            out[c].rows.1 = i;
        }
        if let Some(c) = HEAD.captures(line) {
            // `class TestA:` ends in a colon, `Pay::TestA` has some inside.
            let last = |s: &'a str| {
                let s = s.trim_end_matches(':');
                s.rsplit([':', '.']).next().unwrap_or(s).trim()
            };
            let get = |n: usize| c.get(n).map(|m| &line[m.range()]);
            open.push((indent, out.len()));
            out.push(Class {
                name: get(2).map_or("", last),
                of: get(3)
                    .or(get(4))
                    .into_iter()
                    .flat_map(|b| b.split(','))
                    .map(last)
                    .filter(|b| !b.is_empty())
                    .collect(),
                rows: (i + 1, lines.len()),
                file,
            });
        } else if let (Some(c), Some((_, at))) = (INCLUDE.captures(line), open.last()) {
            let name = c.get(1).map_or("", |m| &line[m.range()]);
            out[*at].of.push(name.rsplit("::").next().unwrap_or(name));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Outputs that name only the skipped, and the files that are read with
    /// them, cut off at every byte: no letter of several is ever parted.
    #[test]
    fn letters_of_several_bytes_are_read_wherever_an_output_ends() {
        const PYTHON: &str = "# ~\nimport unittest\nfrom base import Base~\nclass Test~(Base~, unittest.TestCase):\n    '~'\n    @unittest.skipIf(X, '~')\n    def test_a~(self):\n        self.skipTest(\"~\")\n        self.assertEqual(1, 1, '~')\n";
        const RUBY: &str = "# ~\nclass PayTest < Minitest::Test\n  include Mix~\n  def test_a\n    skip '~'\n    assert \"~\"\n  end\nend\n";
        const JS: &str = "// ~\nimport { it } from 'node:test';\nimport assert from 'node:assert';\nconst x~ = '~\\~';\nit.skip(`~${x~}`, () => { assert.ok(1); });\nit('pays ~', { skip: '~' }, () => { assert.ok(1); });\n";
        const OUTPUTS: [&str; 3] = [
            "test_a~ (test_pay.Test~.test_a~)\n~ told ~ ... skipped '~'\ntest_a~ (test_pay.Test2) [~] (~='~') ... skipped \"~\"\ntest_a~ (test_pay.T~.test_a~) ... ok\n\nRan 3 tests in 0.001s\n\nOK (skipped=2)\n",
            "PayTest#test_a = 0.00 s = S\nPay~::T~#test_~ = 0.00 s = .\n\n  1) Skipped:\nPayTest#test_a [test/pay_test.rb:5]:\n~\n\n2 runs, 1 assertions, 0 failures, 0 errors, 1 skips\n",
            "\u{2714} pays ~ (0.5ms)\n\u{25b6} ~ ~\n  \u{fe63} ~~ (0.1ms) # ~\n\u{25b6} ~ ~ (1ms)\n\u{2139} tests 3\n\u{2139} skipped 1\n",
        ];
        for letter in ["\u{e9}", "\u{20ac}", "\u{1f600}"] {
            let dir = tempfile::tempdir().unwrap();
            let files = [
                ("test_pay.py", PYTHON),
                ("base.py", PYTHON),
                ("test/pay_test.rb", RUBY),
                ("a.test.mjs", JS),
            ];
            std::fs::create_dir(dir.path().join("test")).unwrap();
            for (path, text) in files {
                std::fs::write(dir.path().join(path), text.replace('~', letter)).unwrap();
            }
            let (files, analyses) =
                crate::analyzer::analyze_repo(dir.path(), &Default::default()).unwrap();
            let tests: Vec<TestCase> = analyses.into_iter().flat_map(|a| a.tests).collect();
            assert!(tests.len() >= 4, "{}", tests.len());
            let spec = RequirementSpec {
                id: "P-1".into(),
                title: String::new(),
                criticality: Default::default(),
                files: Vec::new(),
                tests: Vec::new(),
                min_assertions: 1,
                evidence: Default::default(),
            };
            let judge = |skips: &RunSkips, files: &[ScannedFile]| {
                let can = CanSkip::read(skips, dir.path(), None, files, &tests, &[]);
                for test in &tests {
                    of(skips, &can, &tests, &[], test, &spec);
                }
            };
            for output in OUTPUTS {
                let output = output.replace('~', letter);
                for at in 0..=output.len() {
                    for part in [&output.as_bytes()[..at], &output.as_bytes()[at..]] {
                        judge(&read(&String::from_utf8_lossy(part), ""), &files);
                    }
                }
                let skips = read(&output, "");
                for i in 0..files.len() {
                    let whole = files[i].source.clone();
                    let mut files = files.clone();
                    for at in (0..=whole.len()).filter(|&at| whole.is_char_boundary(at)) {
                        for part in [&whole[..at], &whole[at..]] {
                            files[i].source = part.into();
                            judge(&skips, &files);
                        }
                    }
                }
            }
        }
    }

    /// How a runner writes the start and the result of a test.
    #[derive(Clone, Copy, PartialEq)]
    enum Writes {
        Minitest,
        Unittest,
        /// Before Python 3.11 only the result.
        UnittestOld,
    }

    /// What a run prints whose tests start and end in the order of `events`:
    /// at its first a test starts, at its second it ends.
    fn printed(
        by: Writes,
        events: &[usize],
        skips: &[bool],
        says: Option<(usize, &str)>,
    ) -> String {
        let (mut out, mut open) = (String::new(), HashSet::new());
        let mut new_line = true;
        let ruby = by == Writes::Minitest;
        if ruby {
            out += "Run options: -v --seed 1\n\n# Running:\n\n";
        }
        let name = |t: usize| match ruby {
            true => format!("PayTest#test_{t} = "),
            false => format!("test_{t} (m.PayTest.test_{t}) ... "),
        };
        for &t in events {
            if open.insert(t) {
                out += &name(t);
                new_line = false;
                if let Some((_, text)) = says.filter(|s| s.0 == t) {
                    out += text;
                }
                continue;
            }
            if by == Writes::Unittest && new_line {
                out += &name(t);
            }
            out += match (ruby, skips[t]) {
                (true, true) => "0.10 s = S\n",
                (true, false) => "0.10 s = .\n",
                (false, true) => "skipped 'no db'\n",
                (false, false) => "ok\n",
            };
            new_line = true;
        }
        let n = skips.len();
        let skipped = (0..n).filter(|t| skips[*t]);
        let count = skipped.clone().count();
        if ruby {
            for (i, t) in skipped.enumerate() {
                out += &format!(
                    "\n  {}) Skipped:\nPayTest#test_{t} [pay.rb:5]:\nno db\n",
                    i + 1
                );
            }
            out += &format!("\n{n} runs, 1 assertions, 0 failures, 0 errors, {count} skips\n");
        } else {
            let rule = "-".repeat(70);
            out += &format!("\n{rule}\nRan {n} tests in 0.1s\n\nOK (skipped={count})\n");
        }
        out
    }

    /// Every order in which four tests can start and end, in up to four
    /// threads, with every set of them skipped: nothing that was skipped is
    /// taken for a pass, and Minitest's skips have the right names. One after
    /// the other, each that passed is credited.
    #[test]
    fn tests_that_run_at_once_are_never_taken_for_each_other() {
        const N: usize = 4;
        fn orders(done: &mut Vec<usize>, seen: [usize; N], out: &mut Vec<Vec<usize>>) {
            if done.len() == 2 * N {
                out.push(done.clone());
                return;
            }
            for t in 0..N {
                // They are alike: one starts after those before it.
                if seen[t] == 2 || t > 0 && seen[t - 1] == 0 {
                    continue;
                }
                let mut seen = seen;
                seen[t] += 1;
                done.push(t);
                orders(done, seen, out);
                done.pop();
            }
        }
        let mut all = Vec::new();
        orders(&mut Vec::new(), [0; N], &mut all);
        assert_eq!(all.len(), 105);
        for by in [Writes::Minitest, Writes::Unittest, Writes::UnittestOld] {
            for (events, set) in all.iter().flat_map(|e| (0..1 << N).map(move |s| (e, s))) {
                let skips: Vec<bool> = (0..N).map(|t| set >> t & 1 == 1).collect();
                let serial = events.chunks(2).all(|e| e[0] == e[1]);
                let told = [
                    "told, and all is ok\n",
                    "ok\n",
                    "ok\nconnecting: ",
                    "ok\n\nskipped 'x'\n",
                    "connecting: ",
                ];
                let told = told.iter().flat_map(|w| [Some((0, *w)), Some((2, *w))]);
                for says in told.chain([None]) {
                    let text = printed(by, events, &skips, says);
                    let read = read(&text, "");
                    let is = |t: usize| ("PayTest".to_string(), format!("test_{t}"));
                    let shown: BTreeSet<_> = read.shown.iter().cloned().collect();
                    let shown: BTreeSet<_> = shown
                        .into_iter()
                        .map(|(c, n)| (c.replace("m.", ""), n))
                        .collect();
                    let ran: BTreeSet<_> = (0..N).filter(|t| !skips[*t]).map(is).collect();
                    assert!(shown.is_subset(&ran), "{text}");
                    if serial && says.is_none() {
                        assert_eq!(shown, ran, "{text}");
                    }
                    if by == Writes::Minitest {
                        let named: BTreeSet<_> =
                            read.named.iter().map(|n| n.name.clone()).collect();
                        let skipped: BTreeSet<_> =
                            (0..N).filter(|t| skips[*t]).map(|t| is(t).1).collect();
                        assert_eq!(named, skipped, "{text}");
                        assert!(read.passed.is_subset(&ran), "{text}");
                    }
                }
            }
        }
    }

    #[test]
    fn skips_are_read_from_plain_and_verbose_outputs() {
        let named = |text: &str| -> Vec<String> {
            let all = read(text, "").named;
            all.iter()
                .map(|n| {
                    let sub = n.subtest.as_deref().unwrap_or("-");
                    format!("{}|{}|{}|{}|{sub}", n.module, n.class, n.name, n.file)
                })
                .collect()
        };
        for (text, said) in [
            ("test_a (m.T.test_a) ... skipped 'x'", "m|T|test_a||-"),
            ("test_a (p.m.T) ... skipped 'x'", "p.m|T|test_a||-"),
            (
                "test_a (m.T.test_a)\nIt works. ... skipped 'x'",
                "m|T|test_a||-",
            ),
            ("  test_a (m.T.test_a) [b] ... skipped 'x'", "m|T|test_a||b"),
            ("setUpClass (m.T) ... skipped 'x'", "m|T|setUpClass||-"),
            ("setUpModule (m) ... skipped 'x'", "|m|setUpModule||-"),
            (
                "p.test_m (unittest.loader.ModuleSkipped.p.test_m) ... skipped 'x'",
                "|p.test_m|setUpModule||-",
            ),
            ("A::PayTest#test_a = 0.00 s = S", "|PayTest|test_a||-"),
            (
                "Pending: (x)\n\n  1) Pay a\n     # no db\n     # ./spec/a_spec.rb:9\n",
                "|||spec/a_spec.rb|-",
            ),
        ] {
            assert_eq!(named(text), [said], "{text}");
        }
        for text in [
            "test_a (m.T.test_a) ... ok",
            "PayTest#test_a = 0.00 s = .",
            "     # ./spec/a_spec.rb:9",
        ] {
            assert!(named(text).is_empty(), "{text}");
        }
        for (text, n) in [
            ("OK (skipped=2)", 2),
            ("FAILED (failures=1, skipped=3)", 3),
            ("3 runs, 2 assertions, 0 failures, 0 errors, 1 skips", 1),
            ("====== 1 passed, 4 skipped in 0.01s ======", 4),
            ("1 passed, 1 skipped in 0.01s", 1),
            ("OK", 0),
        ] {
            assert_eq!(read(text, "").counted, n, "{text}");
        }
    }
}
