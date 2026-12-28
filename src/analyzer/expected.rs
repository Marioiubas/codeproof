//! Tests that are expected to fail: `@pytest.mark.xfail`, `test.failing`,
//! `test.fails`, `@unittest.expectedFailure` and their like.
//!
//! One rule: a test that is expected to fail, and did, shows that the
//! requirement is *not* met, however green the run is (1.0.0-rc.8 audit).
//! Whether it did fail:
//!
//! - Where a pass would have failed the run (Jest, Vitest, Playwright,
//!   unittest, Pioneer), a run that is green says so. Its results call such a
//!   test passed, so they are not asked.
//! - Node does the same, but not version 22, which ignores the mark. Its
//!   output tells which: `# EXPECTED FAILURE` behind the test.
//! - pytest lets it pass. Results that name it tell (`XFAIL`, `XPASS`), and
//!   else the sum of the run, as far as it goes.
//!
//! A test of pytest with subtests can pass (`XPASS`) while a subtest of its
//! fails as expected, and not every form of its output says so.
//!
//! A row of a table that is expected to fail leaves the others. What a mark
//! depends on (`if`, a condition) is not known here.

use super::decl::{JsFile, js_declaration, member_parts};
use super::{ScannedFile, node_text, parse_guarded};
use crate::language::Language;
use crate::model::TestCase;
use crate::walk::{Visit, preorder, preorder_with};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::LazyLock;
use tree_sitter::Node;

/// Which results a mark is about, the stronger the later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum When {
    /// Of some rows of its table.
    Row,
    /// If a condition holds.
    Sometimes,
    Always,
}

/// Who reads a mark, and so what tells that the test failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum By {
    /// The sum of the run, or its results.
    Pytest,
    /// Its output, if the version knows the mark.
    Node,
    /// A runner in which a pass fails the run.
    Strict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Mark {
    when: When,
    by: By,
    /// The test has a table: it may count more than once.
    many: bool,
}

const fn mark(when: When, by: By) -> Option<Mark> {
    let many = matches!(when, When::Row);
    Some(Mark { when, by, many })
}

/// What a green run says of tests that failed as expected.
#[derive(Debug, Clone, Default)]
pub(crate) struct Run {
    /// How many did in pytest, and how many passed although they were
    /// expected to fail; `None` if it does not count.
    failed: Option<usize>,
    passed: usize,
    /// How many did in unittest.
    in_unittest: usize,
    /// Those that unittest or Node names.
    named: BTreeSet<String>,
    /// Node names the tests that passed.
    by_node: bool,
    /// The files and names that `pytest -rx` lists, and how many lines.
    listed: BTreeSet<(String, String)>,
    lines: usize,
    /// Those that pytest says have passed although they were to fail, and those
    /// with a subtest that failed.
    xpassed: BTreeSet<Id>,
    subfailed: BTreeSet<Id>,
    /// Each run of pytest that the output holds.
    sessions: Vec<Session>,
}

/// One run of pytest, up to its sum.
#[derive(Debug, Clone, Default)]
struct Session {
    /// What it counts: how many failed as expected, subtests among them, and
    /// how many passed that were to fail.
    failed: usize,
    passed: usize,
    /// How many of them have a line of `-v`, and which passed.
    failed_lines: usize,
    passed_lines: usize,
    by_line: BTreeSet<Id>,
    /// Lines of the latter that something the test prints has cut off.
    stray: bool,
    /// All lines with the word, read or not, but for those of the summary.
    passed_words: usize,
    /// It prints points without a file and a sum without `===`: `-q`. A run by
    /// pytest-xdist has the former only.
    points: bool,
    quiet: bool,
    sum: bool,
    /// It shows a subtest. If none does, there are none, or the sum leaves out
    /// those that failed: without `-v` and `-q`, or by `verbosity_subtests`.
    subtests: bool,
    any: bool,
}

impl Session {
    /// The sum has every subtest that failed.
    fn counts_subtests(&self) -> bool {
        self.sum && (self.subtests || self.passed > self.passed_lines.max(self.passed_words))
    }

    fn counts_by_points(&self) -> bool {
        self.points && self.quiet && self.subtests
    }
}

/// How pytest names a test: the file, and the classes and the name.
type Id = (String, Vec<String>);

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}

pattern!(
    PYTEST,
    r"^(?:=+ )?\d+ [a-z]+(?:, \d+ (?:subtests )?[a-z]+)* in \d"
);
pattern!(XFAILED, r"\b(\d+) xfailed\b");
pattern!(XPASSED, r"\b(\d+) xpassed\b");
pattern!(POINTS, r"^([.sxXFERuyY,-]+) +\[ *(\d+)(?:%|/(\d+))\]$");
pattern!(UNITTEST, r"^OK \((?:.*, )?expected failures=(\d+).*\)$");
pattern!(UNITTEST_RAN, r"^Ran \d+ tests? in ");
pattern!(UNITTEST_NAME, r"^(\w+) \([\w.<>]+\)");
// `✔ adds (1.2ms) # EXPECTED FAILURE`, `ok 1 - adds # EXPECTED FAILURE why`.
pattern!(
    NODE_POINT,
    r"^(?:✔ (.+) \(\d[\d.]*ms\)|ok \d+ - (.+?))( # EXPECTED FAILURE.*)?$"
);

// `XFAIL tests/test_a.py::TestA::test_b[1] - why`
pattern!(XFAIL, r"^XFAIL (\S+\.py)::(.+)$");
// The summary: `XPASS tests/test_a.py::test_b - why`.
pattern!(XPASS, r"^XPASS (.+?\.py)::(.+)$");
// The line of `-v`, `tests/test_a.py::test_b XPASS (why)`,
// is read with the results. This is its end where a test printed something.
pattern!(
    STRAY,
    r"^(XPASS|XFAIL)(?: \(.*\))?(?: +(?:\[ *\d+(?:%|/\d+)\]|\d+\.\d+(?:us|ms|s)))?$"
);
pattern!(PASSED_WORD, r"XPASS\b");
pattern!(SESSION, r"^=+ test session starts =+$");

impl Run {
    pub(crate) fn read(stdout: &str, stderr: &str) -> Self {
        let mut run = Self::default();
        for text in [stdout, stderr] {
            let mut last = None;
            // The points of a run that has not ended yet. Its sum counts
            // them again; `pytest -qq` prints none.
            let mut points = Points::default();
            let mut unittest = false;
            let mut session = Session::default();
            let mut lines = BTreeSet::new();
            let close = |session: &mut Session, sessions: &mut Vec<Session>| {
                let ended = std::mem::take(session);
                if ended.any {
                    sessions.push(ended);
                }
            };
            for line in text.lines().map(str::trim) {
                let of = |p: &Regex| {
                    let c = p.captures(line);
                    c.map_or(0, |c| c[1].parse().unwrap_or(0))
                };
                if PYTEST.is_match(line) {
                    points = Points::default();
                    run.add(of(&XFAILED), of(&XPASSED));
                    session.failed = of(&XFAILED);
                    session.passed = of(&XPASSED);
                    session.quiet = !line.starts_with('=');
                    session.sum = true;
                    session.any = true;
                    close(&mut session, &mut run.sessions);
                } else if SESSION.is_match(line) {
                    close(&mut session, &mut run.sessions);
                } else if let Some(c) = POINTS.captures(line) {
                    if points.ended {
                        run.add(points.failed, points.passed);
                        points = Points::default();
                        close(&mut session, &mut run.sessions);
                    }
                    points.any = true;
                    session.points = true;
                    // `pytest -qq` has no sum.
                    session.quiet = true;
                    session.any = true;
                    session.subtests |= c[1].contains(['u', 'y', 'Y']);
                    // `[100%]`, or `[3/3]`.
                    points.ended = c[2] == *c.get(3).map_or("100", |all| all.as_str());
                    points.failed += c[1].matches(['x', 'y']).count();
                    points.passed += c[1].matches('X').count();
                    (session.failed, session.passed) = (points.failed, points.passed);
                } else if UNITTEST_RAN.is_match(line) {
                    unittest = true;
                } else if unittest && !line.is_empty() {
                    run.in_unittest += of(&UNITTEST);
                    unittest = false;
                } else if let Some(c) = NODE_POINT.captures(line) {
                    run.by_node = true;
                    if c.get(3).is_some()
                        && let Some(name) = c.get(1).or(c.get(2))
                    {
                        run.named.insert(name.as_str().to_string());
                    }
                }
                let id = |file: &str, id: &str| -> Id {
                    let id = id.split('[').next().unwrap_or("");
                    let id = id.split(" - ").next().unwrap_or(id).trim();
                    (
                        file.to_string(),
                        id.split("::").map(str::to_string).collect(),
                    )
                };
                if let Some(c) = XFAIL.captures(line) {
                    let (file, id) = id(&c[1], &c[2]);
                    run.listed
                        .insert((file, id.last().cloned().unwrap_or_default()));
                    run.lines += 1;
                }
                if PASSED_WORD.is_match(line) && !XPASS.is_match(line) {
                    session.passed_words += 1;
                }
                let named = |name: &str| name.split_once("::").map(|(file, n)| id(file, n));
                if let Some((name, passed)) = crate::observed::pytest_expected(line) {
                    session.any = true;
                    if passed {
                        session.passed_lines += 1;
                        // A subtest that passes has the line of its test.
                        let run_and_name = (run.sessions.len(), name.to_string());
                        session.subtests |= !lines.insert(run_and_name);
                        session.by_line.extend(named(name));
                        run.xpassed.extend(named(name));
                    } else {
                        session.failed_lines += 1;
                    }
                } else if let Some(c) = STRAY.captures(line) {
                    session.any = true;
                    session.stray |= &c[1] == "XPASS";
                    session.failed_lines += usize::from(&c[1] == "XFAIL");
                } else if let Some(c) = XPASS.captures(line) {
                    run.xpassed.insert(id(&c[1], &c[2]));
                } else if let Some(sub) = crate::observed::subtest_line(line) {
                    session.any = true;
                    session.subtests = true;
                    if sub.as_expected {
                        session.failed_lines += usize::from(sub.by_line);
                        run.subfailed.extend(sub.id.and_then(named));
                    }
                }
                if let Some(c) = UNITTEST_NAME.captures(line) {
                    last = Some(c[1].to_string());
                }
                if line.ends_with(" ... expected failure") {
                    run.named.extend(last.take());
                }
            }
            if points.any {
                run.add(points.failed, points.passed);
            }
            close(&mut session, &mut run.sessions);
        }
        run
    }

    /// Whether pytest lists `t`, or one of its rows. The class is not compared.
    fn lists(&self, t: &TestCase) -> bool {
        let mut listed = self.listed.iter();
        listed.any(|(file, name)| *name == t.name && is_path_of(file, t))
    }

    /// The counts of one run of pytest.
    fn add(&mut self, failed: usize, passed: usize) {
        *self.failed.get_or_insert(0) += failed;
        self.passed += passed;
    }
}

/// Whether `file`, a path from pytest's own root, can be that of `t`.
fn is_path_of(file: &str, t: &TestCase) -> bool {
    let below = |a: &str, b: &str| a.strip_suffix(b).is_some_and(|r| r.ends_with('/'));
    file == t.file || below(file, &t.file) || below(&t.file, file)
}

/// The tests of Python by their names.
struct Names<'t>(BTreeMap<&'t str, Vec<&'t TestCase>>);

impl<'t> Names<'t> {
    fn of(tests: &'t [TestCase]) -> Self {
        let mut names: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
        for t in tests.iter().filter(|t| t.file.ends_with(".py")) {
            names.entry(&t.name).or_default().push(t);
        }
        Self(names)
    }

    /// The tests that `ids` name, and whether by their file and class. An id
    /// that fits none, as of a test that a class inherits, can be of each that
    /// has the name.
    fn named(&self, ids: &BTreeSet<Id>) -> BTreeMap<At, bool> {
        let mut out = BTreeMap::new();
        let mut unfit = BTreeSet::new();
        for (file, id) in ids {
            let Some((name, classes)) = id.split_last() else {
                continue;
            };
            let all = self.0.get(name.as_str()).map_or(&[][..], |v| v);
            let fits = |t: &&&TestCase| is_path_of(file, t) && t.scope.last() == classes.last();
            let mut any = false;
            for t in all.iter().filter(fits) {
                out.insert(at(t), true);
                any = true;
            }
            if !any {
                unfit.insert(name.as_str());
            }
        }
        for t in unfit.iter().filter_map(|n| self.0.get(n)).flatten() {
            out.entry(at(t)).or_insert(false);
        }
        out
    }
}

#[derive(Default)]
struct Points {
    any: bool,
    ended: bool,
    failed: usize,
    passed: usize,
}

/// What the marks and the run say of a mapped test, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// It failed, as expected.
    Failed,
    /// It may have, and the run does not tell.
    Unclear,
    /// It may have, among others.
    Perhaps,
    /// It passed, and a subtest of its may have failed.
    InSubtest,
}

/// The marks of the tests of a project.
#[derive(Debug, Default)]
pub(crate) struct Expected {
    marks: BTreeMap<(String, usize, String), Mark>,
    /// Those of pytest's.
    of_pytest: usize,
    /// Those and `unittest.expectedFailure`: pytest counts both.
    of_python: usize,
    /// The tests of [`Run::xpassed`] and [`Run::subfailed`], and whether each
    /// is named by its file and class. And those that each run has a line for.
    xpassed: BTreeMap<At, bool>,
    by_line: Vec<BTreeMap<At, bool>>,
    subfailed: BTreeMap<At, bool>,
    /// The functions that speak of subtests, and whether any code does.
    with_subtests: BTreeSet<At>,
    subtests: bool,
    run: Run,
}

/// The file, the line and the name of a test.
type At = (String, usize, String);

fn at(t: &TestCase) -> At {
    (t.file.clone(), t.line, t.name.clone())
}

type Found = BTreeMap<(usize, String), Mark>;

impl Expected {
    pub(crate) fn read(files: &[ScannedFile], tests: &[TestCase], run: Run) -> Self {
        let mut out = Self {
            run,
            ..Self::default()
        };
        let mut by_file: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
        for t in tests {
            by_file.entry(&t.file).or_default().push(t);
        }
        super::with_large_stack(|| {
            for file in files {
                let Some(tests) = by_file.get(file.rel_path.as_str()) else {
                    continue;
                };
                let mut found = marks_in(file, tests);
                for t in tests {
                    if let Some(m) = found.remove(&(t.line, t.name.clone())) {
                        out.of_pytest += usize::from(m.by == By::Pytest);
                        out.of_python += usize::from(t.file.ends_with(".py"));
                        out.marks.insert(at(t), m);
                    }
                }
            }
            if out.run.passed > 0 || !out.run.xpassed.is_empty() {
                let names = Names::of(tests);
                out.xpassed = names.named(&out.run.xpassed);
                let runs = out.run.sessions.iter();
                out.by_line = runs.map(|s| names.named(&s.by_line)).collect();
                out.subfailed = names.named(&out.run.subfailed);
                let python = files.iter().filter(|f| f.language == Language::Python);
                for file in python.filter(|f| SUBTESTS.iter().any(|w| f.source.contains(w))) {
                    out.subtests = true;
                    out.with_subtests.extend(with_subtests(file));
                }
            }
        });
        out
    }

    fn mark(&self, t: &TestCase) -> Option<Mark> {
        self.marks.get(&at(t)).copied()
    }

    /// Whether results that call `t` ignored mean that it failed as expected.
    pub(crate) fn is_marked(&self, t: &TestCase) -> bool {
        self.mark(t).is_some_and(|m| m.when != When::Row)
    }

    /// What is known of `t` in a run that is green. `named` if its results
    /// name the tests, `by_junit` if only a file does: it calls a test skipped
    /// if a subtest failed.
    pub(crate) fn of(&self, t: &TestCase, named: bool, by_junit: bool) -> Option<Failure> {
        use When::{Always, Row, Sometimes};
        let mark = self.mark(t);
        match mark.map(|m| (m.by, m.when)) {
            Some((By::Strict, Always)) => return Some(Failure::Failed),
            Some((By::Strict, _)) => return Some(Failure::Perhaps),
            Some((By::Node, when)) => {
                let run = &self.run;
                return if run.named.contains(&t.name) {
                    Some(Failure::Failed)
                } else if run.by_node && (run.named.is_empty() || when != Always) {
                    None
                } else if when == Always {
                    Some(Failure::Unclear)
                } else {
                    Some(Failure::Perhaps)
                };
            }
            _ => {}
        }
        if !t.file.ends_with(".py") {
            return None;
        }
        let when = mark.map(|m| m.when);
        let otherwise = (!by_junit).then(|| self.in_subtest(t, mark, named));
        let otherwise = otherwise.flatten();
        if matches!(otherwise, Some(Failure::Failed | Failure::InSubtest)) {
            return otherwise;
        }
        if named {
            return otherwise;
        }
        if self.run.named.contains(&t.name) {
            return Some(Failure::Failed);
        }
        if self.run.lists(t) {
            return match when {
                Some(Row) => otherwise,
                Some(_) => Some(Failure::Failed),
                // By a hook, or another one of this name.
                None => Some(Failure::Unclear),
            };
        }
        // Those that are listed are others.
        let failed = self.run.failed;
        let failed = failed.map(|n| n.saturating_sub(self.run.lines));
        let whole = match when {
            Some(Row) => None,
            Some(Always) => match failed {
                Some(0) => None,
                Some(_) if self.run.passed == 0 => Some(Failure::Failed),
                _ => Some(Failure::Unclear),
            },
            Some(Sometimes) => match failed {
                Some(0) => None,
                // All that are marked, or this one alone, unless a table
                // counts for several.
                Some(n) if n >= self.of_pytest && (self.of_pytest == 1 || !self.has_tables()) => {
                    Some(Failure::Unclear)
                }
                _ => Some(Failure::Perhaps),
            },
            // The mark can come from a hook in `conftest.py`.
            None => match failed.unwrap_or(0) + self.run.in_unittest {
                0 => None,
                _ if !self.run.named.is_empty() => None,
                _ if self.marks.is_empty() => Some(Failure::Unclear),
                n if n > self.of_python => Some(Failure::Perhaps),
                _ => None,
            },
        };
        whole.or(otherwise)
    }

    /// Whether a subtest of `t` failed as expected: pytest calls `t` passed
    /// then. What it counts and shows of subtests differs, see [`Session`].
    fn in_subtest(&self, t: &TestCase, mark: Option<Mark>, named: bool) -> Option<Failure> {
        if !self.subtests {
            return None;
        }
        let at = at(t);
        let when = mark.map(|m| m.when);
        let speaks = self.with_subtests.contains(&at);
        // It passed in this run, or another did, and the run does not tell of
        // subtests.
        let unnamed = |s: &&Session| s.passed > 0 && (s.by_line.is_empty() || s.stray);
        if let Some(own) = self.xpassed.get(&at) {
            // Not one row of several, or a test that only has the name.
            let certain = when != Some(When::Row) && (*own || mark.is_some());
            let sure = |f: Failure| Some(if certain { f } else { Failure::Perhaps });
            if self.subfailed.contains_key(&at) {
                return sure(Failure::Failed);
            }
            let runs = self.run.sessions.iter().zip(&self.by_line);
            let (its, others): (Vec<_>, Vec<_>) = runs.partition(|(_, l)| l.contains_key(&at));
            let its: Vec<&Session> = its.into_iter().map(|(s, _)| s).collect();
            // Another run can have had it too, and must have if as many were to
            // fail there as have a mark, and no table counts for several. With
            // `-q`, a subtest that fails shows.
            let others: Vec<&Session> = others.iter().map(|(s, _)| *s).filter(unnamed).collect();
            let shows = |s: &Session| s.points && s.quiet && s.failed == 0;
            let had_all = |s: &Session| !self.has_tables() && s.failed + s.passed >= self.of_python;
            let hidden = others.iter().any(|s| !shows(s) && had_all(s));
            let perhaps = others.iter().any(|s| !shows(s) || !s.subtests);
            // One that failed and has no line is a subtest, of this test or of
            // another.
            let unseen = its.iter().any(|s| s.failed > s.failed_lines);
            if !its.is_empty() && !unseen && !hidden && its.iter().all(|s| s.counts_subtests()) {
                return perhaps.then_some(Failure::Perhaps);
            }
            let of_others = || self.xpassed.keys().any(|t| self.with_subtests.contains(t));
            return if speaks || unseen && !of_others() {
                sure(Failure::InSubtest)
            } else {
                Some(Failure::Perhaps)
            };
        }
        if named && mark.is_none() {
            return None;
        }
        // `1 xpassed`, and not which.
        let runs = self.run.sessions.iter();
        let unnamed: Vec<&Session> = runs.filter(unnamed).collect();
        let open = unnamed.iter().filter(|s| !s.counts_by_points());
        let most = open.clone().map(|s| s.passed).max();
        if speaks && when == Some(When::Always) && most.is_some() {
            // With `-q`, more than have a mark can be subtests that passed.
            let more = |s: &&&Session| s.points && s.quiet && s.passed > self.of_pytest;
            return Some(if open.clone().all(|s| more(&s)) && !self.has_tables() {
                Failure::Perhaps
            } else {
                Failure::InSubtest
            });
        }
        // By a hook, if more were to fail than have a mark.
        let suspect = |s: &&Session| {
            (s.failed > 0 || !s.counts_by_points())
                && (when.is_some() || s.failed + s.passed > self.of_python)
        };
        unnamed.iter().any(suspect).then_some(Failure::Perhaps)
    }

    fn has_tables(&self) -> bool {
        self.marks.values().any(|m| m.many)
    }
}

/// The words for a subtest: pytest's fixture, and unittest's method.
const SUBTESTS: [&str; 2] = ["subtests", "subTest"];

/// The functions of `file` that name a subtest, also in a string
/// (`getfixturevalue("subtests")`). What only calls one that does is not
/// followed: names lead astray, and `-v` and `-q` count.
fn with_subtests(file: &ScannedFile) -> BTreeSet<At> {
    let mut out = BTreeSet::new();
    let Ok(tree) = parse_guarded(file.language, &file.source) else {
        return out;
    };
    let within: Option<At> = None;
    preorder_with(tree.root_node(), within, |node, within| {
        match node.kind() {
            // One in another is a part of it.
            "function_definition" if within.is_none() => {
                let name = node.child_by_field_name("name")?;
                let name = node_text(name, &file.source).trim().to_string();
                let line = node.start_position().row + 1;
                return Some(Some((file.rel_path.clone(), line, name)));
            }
            "identifier" | "string_content" => {
                if let Some(at) = within
                    && SUBTESTS.contains(&node_text(node, &file.source))
                {
                    out.insert(at.clone());
                }
            }
            _ => {}
        }
        Some(within.clone())
    });
    out
}

fn marks_in(file: &ScannedFile, tests: &[&TestCase]) -> Found {
    let has = |words: &[&str]| words.iter().any(|w| file.source.contains(w));
    match file.language {
        Language::Python if has(&["xfail", "expectedFailure"]) => {
            parse_guarded(file.language, &file.source)
                .map(|tree| in_python(tree.root_node(), &file.source))
                .unwrap_or_default()
        }
        Language::TypeScript | Language::Tsx | Language::JavaScript
            if has(&["failing", "fails", "fail(", "expectFailure"]) =>
        {
            parse_guarded(file.language, &file.source)
                .map(|tree| in_js(tree.root_node(), &file.source))
                .unwrap_or_default()
        }
        Language::Java | Language::Kotlin if has(&["@ExpectedToFail"]) => {
            in_jvm(&file.source, tests)
        }
        _ => Found::new(),
    }
}

/// What a node of a test file stands in.
#[derive(Clone, Copy, Default)]
struct Around<'t> {
    /// Of the class, the suite or the file.
    all: Option<Mark>,
    /// Of the decorators just before.
    own: Option<Mark>,
    /// The test, by its place among those found.
    test: Option<usize>,
    /// The function that is the test.
    body: Option<Node<'t>>,
    /// Not reached by every run of the test.
    maybe: bool,
}

/// The tests in the order they are found, with what marks them.
#[derive(Default)]
struct Tests(Vec<((usize, String), Option<Mark>)>);

impl Tests {
    fn add(&mut self, line: usize, name: &str, mark: Option<Mark>) -> usize {
        self.0.push(((line, name.to_string()), mark));
        self.0.len() - 1
    }

    fn mark(&mut self, test: usize, mark: Option<Mark>) {
        let own = &mut self.0[test].1;
        *own = (*own).max(mark);
    }

    fn found(self) -> Found {
        let marked = self.0.into_iter();
        marked.filter_map(|(at, m)| Some((at, m?))).collect()
    }
}

/// `mark`, on a test that may have a table.
fn repeated(mark: Option<Mark>, many: bool) -> Option<Mark> {
    mark.map(|m| Mark {
        many: m.many || many,
        ..m
    })
}

fn weaker(mark: Option<Mark>, maybe: bool) -> Option<Mark> {
    mark.map(|m| Mark {
        when: if maybe {
            m.when.min(When::Sometimes)
        } else {
            m.when
        },
        ..m
    })
}

fn children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut w = node.walk();
    let all = node.named_children(&mut w);
    all.filter(|c| !c.is_extra()).collect()
}

/// The assignments that stand directly in a module or a class.
fn assignments<'t>(block: Node<'t>, source: &'t str) -> Vec<(&'t str, Node<'t>)> {
    let statements = children(block).into_iter();
    let assigned = statements
        .filter(|s| s.kind() == "expression_statement")
        .filter_map(|s| s.named_child(0).filter(|a| a.kind() == "assignment"));
    assigned
        .filter_map(|a| {
            let name = a.child_by_field_name("left")?;
            Some((
                node_text(name, source).trim(),
                a.child_by_field_name("right")?,
            ))
        })
        .collect()
}

struct Python<'s> {
    source: &'s str,
    /// `broken = pytest.mark.xfail(reason="…")`
    aliases: BTreeMap<&'s str, Mark>,
}

impl Python<'_> {
    /// The mark that an expression is, or that one in a list is.
    fn mark(&self, e: Node<'_>) -> Option<Mark> {
        let mut found = None;
        let mut open = vec![e];
        while let Some(e) = open.pop() {
            found = found.max(match e.kind() {
                "list" | "tuple" | "list_splat" | "parenthesized_expression" => {
                    open.extend(children(e));
                    None
                }
                "identifier" | "attribute" => self.named(e),
                "call" => {
                    let called = e.child_by_field_name("function");
                    let given = e.child_by_field_name("arguments");
                    let named = called.and_then(|f| self.named(f));
                    let text = called.map_or("", |f| node_text(f, self.source));
                    if text.ends_with("mark.parametrize") {
                        given.and_then(|a| self.rows(a))
                    } else {
                        named.and_then(|m| self.under_condition(m, given))
                    }
                }
                _ => None,
            });
        }
        found
    }

    fn named(&self, e: Node<'_>) -> Option<Mark> {
        let text = node_text(e, self.source).trim();
        match text.rsplit('.').next()? {
            "expectedFailure" => mark(When::Always, By::Strict),
            "xfail" if text.contains('.') => mark(When::Always, By::Pytest),
            _ => self.aliases.get(text).copied(),
        }
    }

    /// `xfail(sys.platform == "win32", reason="…")`
    fn under_condition(&self, mark: Mark, given: Option<Node<'_>>) -> Option<Mark> {
        let given = given.map_or(Vec::new(), children);
        let is_keyword = |a: &&Node<'_>| a.kind() == "keyword_argument";
        let named = given.iter().filter(is_keyword).find_map(|a| {
            let name = a.child_by_field_name("name")?;
            (node_text(name, self.source) == "condition").then(|| a.child_by_field_name("value"))?
        });
        let first = given.iter().find(|a| !is_keyword(a)).copied();
        match named.or(first).map(|c| node_text(c, self.source).trim()) {
            None | Some("True" | "1") => Some(mark),
            Some("False" | "0") => None,
            Some(_) => weaker(Some(mark), true),
        }
    }

    /// Of a table, whether some rows are expected to fail, or all.
    fn rows(&self, given: Node<'_>) -> Option<Mark> {
        if !node_text(given, self.source).contains("xfail") {
            return None;
        }
        let list = children(given)
            .into_iter()
            .map(|a| a.child_by_field_name("value").unwrap_or(a))
            .find(|a| matches!(a.kind(), "list" | "tuple"));
        let rows = list.map_or(Vec::new(), children);
        let marked = |row: &&Node<'_>| {
            let given = row.child_by_field_name("arguments");
            let given = given.map_or(Vec::new(), children);
            given.iter().any(|a| {
                a.kind() == "keyword_argument"
                    && a.child_by_field_name("value")
                        .and_then(|v| self.mark(v))
                        .is_some_and(|m| m.when == When::Always)
            })
        };
        let all = !rows.is_empty() && rows.iter().all(|r| marked(&r));
        repeated(
            mark(if all { When::Always } else { When::Row }, By::Pytest),
            true,
        )
    }
}

fn in_python(root: Node<'_>, source: &str) -> Found {
    let mut py = Python {
        source,
        aliases: BTreeMap::new(),
    };
    let at_the_top = assignments(root, source);
    for (name, value) in &at_the_top {
        if let Some(m) = py.mark(*value) {
            py.aliases.insert(name, m);
        }
    }
    // `pytestmark = pytest.mark.xfail`, alone or in a list.
    let all_in = |assigned: &[(&str, Node<'_>)]| {
        let of = assigned.iter().filter(|(name, _)| *name == "pytestmark");
        of.filter_map(|(_, value)| py.mark(*value)).max()
    };
    let around = Around {
        all: all_in(&at_the_top),
        ..Around::default()
    };
    let mut tests = Tests::default();
    preorder_with(root, around, |node, around| {
        let mut inner = *around;
        inner.own = None;
        match node.kind() {
            "decorated_definition" => {
                let mut decorators = children(node);
                decorators.retain(|d| d.kind() == "decorator");
                let own = decorators.iter().filter_map(|d| py.mark(d.named_child(0)?));
                let is_table = |d: &Node<'_>| node_text(*d, source).contains("parametrize");
                inner.own = repeated(own.max(), decorators.iter().any(is_table));
            }
            "class_definition" if around.test.is_none() => {
                let body = node.child_by_field_name("body");
                let within = body.and_then(|b| all_in(&assignments(b, source)));
                inner.all = around.all.max(around.own).max(within);
            }
            "function_definition" if around.test.is_none() => {
                let name = node.child_by_field_name("name")?;
                let line = node.start_position().row + 1;
                let mark = around.all.max(around.own);
                inner.test = Some(tests.add(line, node_text(name, source).trim(), mark));
            }
            "function_definition"
            | "lambda"
            | "if_statement"
            | "for_statement"
            | "while_statement"
            | "try_statement"
            | "match_statement"
            | "conditional_expression"
            | "boolean_operator" => inner.maybe = true,
            "call" => {
                if let Some(test) = around.test {
                    let called = node.child_by_field_name("function")?;
                    let called = node_text(called, source).trim();
                    let mark = match called.rsplit('.').next()? {
                        "xfail" if !called.contains("mark.") => mark(When::Always, By::Pytest),
                        // `request.node.add_marker(pytest.mark.xfail)`
                        "add_marker" => {
                            let given = node.child_by_field_name("arguments");
                            given.and_then(|a| py.mark(a.named_child(0)?))
                        }
                        _ => None,
                    };
                    tests.mark(test, weaker(mark, around.maybe));
                }
            }
            _ => {}
        }
        Some(inner)
    });
    tests.found()
}

/// `test.failing`, `it.fails.each`, `test.concurrent.failing`.
fn js_callee_fails(callee: &str) -> bool {
    callee
        .split(['.', '('])
        .skip(1)
        .any(|p| matches!(p, "failing" | "fails" | "fail"))
}

/// `{ fails: true }` of Vitest, `{ expectFailure: "why" }` of Node, which
/// ignores the word where it does not know it.
fn js_option_fails(call: Node<'_>, source: &str) -> Option<Mark> {
    let given = call.child_by_field_name("arguments")?;
    let objects = children(given)
        .into_iter()
        .skip(1)
        .filter(|a| a.kind() == "object");
    let pairs = objects.flat_map(children).filter(|p| p.kind() == "pair");
    pairs
        .filter_map(|p| {
            let key = node_text(p.child_by_field_name("key")?, source);
            let by = match key.trim_matches(['"', '\'']) {
                "fails" => By::Strict,
                "expectFailure" => By::Node,
                _ => return None,
            };
            let value = p.child_by_field_name("value")?;
            match value.kind() {
                "false" | "undefined" | "null" => None,
                "true" | "string" | "regex" | "object" => mark(When::Always, by),
                _ => mark(When::Sometimes, by),
            }
        })
        .max()
}

/// What a file of Playwright calls the test and what is known of it.
struct Playwright<'s> {
    source: &'s str,
    file: JsFile,
    /// `info` in `test("…", async ({ page }, info) => …)` and in
    /// `const info = test.info()`, with the functions in which it is that.
    infos: BTreeMap<&'s str, Vec<Range<usize>>>,
}

impl<'s> Playwright<'s> {
    fn new(root: Node<'_>, source: &'s str) -> Self {
        let mut this = Self {
            source,
            file: JsFile::new(root, source),
            infos: BTreeMap::from([("testInfo", Vec::from([root.byte_range()]))]),
        };
        preorder_with(root, root.byte_range(), |n, function| {
            let inner = match n.kind() {
                "arrow_function" | "function_expression" | "function" => n.byte_range(),
                _ => function.clone(),
            };
            let info = match n.kind() {
                "call_expression" if this.of_test(n).is_some() => {
                    second_parameter(n).map(|(f, info)| (info, f.byte_range()))
                }
                "variable_declarator" => n
                    .child_by_field_name("value")
                    .filter(|v| this.of_test(*v).as_deref() == Some("info"))
                    .and_then(|_| n.child_by_field_name("name"))
                    .map(|info| (info, inner.clone())),
                _ => None,
            };
            if let Some((info, within)) = info {
                let known = this.infos.entry(node_text(info, source).trim());
                let known = known.or_default();
                // In the order of the file, and none in another.
                if known.last().is_none_or(|k| k.end <= within.start) {
                    known.push(within);
                }
            }
            Some(inner)
        });
        this
    }

    fn is_info(&self, name: &str, at: usize) -> bool {
        self.infos.get(name).is_some_and(|known| {
            let before = known.partition_point(|k| k.start <= at);
            before > 0 && at < known[before - 1].end
        })
    }

    /// Of `test.info()`, `info`, and nothing of `test()`.
    fn of_test(&self, call: Node<'_>) -> Option<String> {
        let called = call.child_by_field_name("function")?;
        let mut parts = member_parts(called, self.source)?;
        self.file
            .is_test_root(&parts[0])
            .then(|| parts.split_off(1).join("."))
    }

    /// `test.fail()` and `test.fail(condition, "why")`, which mark what is
    /// around them, and the same of `testInfo`. With a title and a function it
    /// declares a test.
    fn annotation(&self, call: Node<'_>) -> Option<Mark> {
        if call.kind() != "call_expression" {
            return None;
        }
        let called = call.child_by_field_name("function")?;
        let of = called.child_by_field_name("object")?;
        let what = called.child_by_field_name("property")?;
        if node_text(what, self.source) != "fail" {
            return None;
        }
        let known = if of.kind() == "call_expression" {
            self.of_test(of).as_deref() == Some("info")
        } else {
            let of = node_text(of, self.source).trim();
            self.is_info(of, call.start_byte()) || self.file.is_test_root(of)
        };
        if !known {
            return None;
        }
        let given = children(call.child_by_field_name("arguments")?);
        match given.first().map(|a| a.kind()) {
            None | Some("true") => mark(When::Always, By::Strict),
            Some("false" | "string" | "template_string") => None,
            Some(_) => mark(When::Sometimes, By::Strict),
        }
    }

    /// The annotations that stand directly in a file or a suite, which are
    /// for all in it. One in a hook may ask for which test it runs.
    fn all_in(&self, block: Node<'_>) -> Option<Mark> {
        let statements = children(block).into_iter();
        let calls = statements
            .filter(|s| s.kind() == "expression_statement")
            .filter_map(|s| s.named_child(0));
        calls
            .filter_map(|c| {
                let is_hook = c.kind() == "call_expression"
                    && self.of_test(c).is_some_and(|m| {
                        matches!(m.as_str(), "beforeEach" | "beforeAll" | "afterEach")
                    });
                if !is_hook {
                    return self.annotation(c);
                }
                let mut found = None;
                preorder(c, |n, _| {
                    found = found.max(self.annotation(n));
                    Visit::Descend
                });
                weaker(found, true)
            })
            .max()
    }
}

/// The function that `call` is given, and its second parameter.
fn second_parameter<'t>(call: Node<'t>) -> Option<(Node<'t>, Node<'t>)> {
    let given = children(call.child_by_field_name("arguments")?);
    let function = given.into_iter().rfind(|a| {
        matches!(
            a.kind(),
            "arrow_function" | "function_expression" | "function"
        )
    })?;
    let second = *children(function.child_by_field_name("parameters")?).get(1)?;
    // TypeScript puts the name and its type into one.
    let name = second.child_by_field_name("pattern").unwrap_or(second);
    (name.kind() == "identifier").then_some((function, name))
}

fn in_js(root: Node<'_>, source: &str) -> Found {
    let of = Playwright::new(root, source);
    let around = Around {
        all: of.all_in(root),
        ..Around::default()
    };
    let mut tests = Tests::default();
    preorder_with(root, around, |node, around| {
        let mut inner = *around;
        match node.kind() {
            "call_expression" => {
                if let Some(m) = of.annotation(node) {
                    if let Some(test) = around.test {
                        tests.mark(test, weaker(Some(m), around.maybe));
                    }
                } else if around.test.is_none()
                    && let Some(d) = js_declaration(node, source, &of.file)
                {
                    let own = if js_callee_fails(&d.callee) {
                        mark(When::Always, By::Strict)
                    } else {
                        js_option_fails(node, source)
                    };
                    let mark = around.all.max(own);
                    if d.suite {
                        let body = d.body.and_then(|b| b.child_by_field_name("body"));
                        inner.all = mark.max(body.and_then(|b| of.all_in(b)));
                    } else {
                        let line = node.start_position().row + 1;
                        inner.test = Some(tests.add(line, &d.name, mark));
                        inner.body = d.body;
                    }
                }
            }
            "arrow_function"
            | "function_expression"
            | "function"
            | "function_declaration"
            | "if_statement"
            | "ternary_expression"
            | "switch_statement"
            | "for_statement"
            | "for_in_statement"
            | "while_statement"
            | "try_statement"
            | "binary_expression" => inner.maybe |= around.body != Some(node),
            _ => {}
        }
        Some(inner)
    });
    tests.found()
}

/// JUnit Pioneer's `@ExpectedToFail`, on the test that comes next.
fn in_jvm(source: &str, tests: &[&TestCase]) -> Found {
    let mut tests: Vec<&TestCase> = tests.to_vec();
    tests.sort_by_key(|t| t.line);
    let mut out = Found::new();
    let marked = source
        .lines()
        .enumerate()
        .filter(|(_, l)| l.trim_start().starts_with('@') && l.contains("@ExpectedToFail"));
    for (i, _) in marked {
        let next = tests.partition_point(|t| t.end_line.max(t.line) < i + 1);
        if let Some(t) = tests.get(next) {
            let mark = mark(When::Always, By::Strict);
            out.extend(mark.map(|m| ((t.line, t.name.clone()), m)));
        }
    }
    out
}
