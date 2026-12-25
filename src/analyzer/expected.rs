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
    /// Those that pytest says have passed although they were to fail: the
    /// file, and the classes and the name.
    xpassed: BTreeSet<(String, Vec<String>)>,
}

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
pattern!(POINTS, r"^([.sxXFERu,-]+) +\[ *\d+%\]$");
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
// `XPASS tests/test_a.py::test_b - why`, `tests/test_a.py::test_b XPASS (why)`,
// and of a worker of pytest-xdist `[gw0] [ 50%] XPASS tests/test_a.py::test_b`.
pattern!(
    XPASS,
    r"^(?:\[gw\d+\] )?(?:\[[^\]]*\] )?XPASS (.+?\.py)::(.+)$"
);
pattern!(XPASS_AFTER, r"^(.+?\.py)::(.+?) XPASS\b");

impl Run {
    pub(crate) fn read(stdout: &str, stderr: &str) -> Self {
        let mut run = Self::default();
        for text in [stdout, stderr] {
            let text = crate::term::strip_ansi(text);
            let mut last = None;
            // The points of a run that has not ended yet. Its sum counts
            // them again; `pytest -qq` prints none.
            let mut points = Points::default();
            let mut unittest = false;
            for line in text.lines().map(str::trim) {
                let of = |p: &Regex| {
                    let c = p.captures(line);
                    c.map_or(0, |c| c[1].parse().unwrap_or(0))
                };
                if PYTEST.is_match(line) {
                    points = Points::default();
                    run.add(of(&XFAILED), of(&XPASSED));
                } else if let Some(c) = POINTS.captures(line) {
                    if points.ended {
                        run.add(points.failed, points.passed);
                        points = Points::default();
                    }
                    points.any = true;
                    points.ended = line.ends_with("[100%]");
                    points.failed += c[1].matches('x').count();
                    points.passed += c[1].matches('X').count();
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
                let id = |c: &regex::Captures<'_>| {
                    let id = c[2].split('[').next().unwrap_or("");
                    let id = id.split(" - ").next().unwrap_or(id).trim();
                    let id: Vec<String> = id.split("::").map(str::to_string).collect();
                    (c[1].to_string(), id)
                };
                if let Some(c) = XFAIL.captures(line) {
                    let (file, id) = id(&c);
                    run.listed
                        .insert((file, id.last().cloned().unwrap_or_default()));
                    run.lines += 1;
                }
                let xpass = XPASS.captures(line).or_else(|| XPASS_AFTER.captures(line));
                run.xpassed.extend(xpass.as_ref().map(id));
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
        }
        run
    }

    /// Whether pytest lists `t`, or one of its rows. The class is not compared.
    fn lists(&self, t: &TestCase) -> bool {
        let mut listed = self.listed.iter();
        listed.any(|(file, name)| *name == t.name && is_path_of(file, t))
    }

    /// Which of `tests` pytest calls `XPASS`. An id that fits none, as that of
    /// a test that a class inherits, is of each that has the name.
    fn xpassed_of<'t>(&self, tests: &'t [TestCase]) -> Vec<&'t TestCase> {
        let mut by_name: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
        for t in tests.iter().filter(|t| t.file.ends_with(".py")) {
            by_name.entry(&t.name).or_default().push(t);
        }
        let mut out = Vec::new();
        for (file, id) in &self.xpassed {
            let Some((name, classes)) = id.split_last() else {
                continue;
            };
            let all = by_name.get(name.as_str()).map_or(&[][..], |v| v);
            let exact = |t: &&&TestCase| is_path_of(file, t) && t.scope.last() == classes.last();
            let its: Vec<&TestCase> = all.iter().filter(exact).copied().collect();
            out.extend(if its.is_empty() { all.to_vec() } else { its });
        }
        out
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
    /// Where the tests of pytest are that can have subtests, if any passed
    /// that was to fail, and those that it says did.
    with_subtests: BTreeSet<At>,
    xpassed: BTreeSet<At>,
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
                        out.marks.insert(at(t), m);
                    }
                }
            }
            if out.run.passed > 0 || !out.run.xpassed.is_empty() {
                out.xpassed = out.run.xpassed_of(tests).into_iter().map(at).collect();
                out.with_subtests = with_subtests(files);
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
    /// name the tests.
    pub(crate) fn of(&self, t: &TestCase, named: bool) -> Option<Failure> {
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
        // Without names, `1 xpassed` can be this one.
        let mut otherwise = None;
        if self.with_subtests.contains(&at(t)) {
            let xpassed = self.xpassed.contains(&at(t));
            let counted = !named && self.run.passed > 0;
            if xpassed && when != Some(Row) || counted && when == Some(Always) {
                return Some(Failure::InSubtest);
            }
            // By a hook, if more were to fail than have a mark.
            let all = self.run.failed.unwrap_or(0) + self.run.passed;
            if xpassed || counted && (when.is_some() || all > self.of_pytest) {
                otherwise = Some(Failure::Perhaps);
            }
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
                n if n > self.of_pytest => Some(Failure::Perhaps),
                _ => None,
            },
        };
        whole.or(otherwise)
    }

    fn has_tables(&self) -> bool {
        self.marks.values().any(|m| m.many)
    }
}

/// The functions of Python that can run a subtest: they name `subtests` or
/// `subTest`, or a function, a fixture or an attribute that does, in any file.
fn with_subtests(files: &[ScannedFile]) -> BTreeSet<At> {
    let speaks = |text: &str| text.to_ascii_lowercase().contains("subtest");
    let python = |f: &&ScannedFile| f.language == Language::Python;
    if !files.iter().filter(python).any(|f| speaks(&f.source)) {
        return BTreeSet::new();
    }
    // What is named in what, and the names still to be followed.
    let mut users: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut parts: Vec<(Option<At>, Vec<String>)> = Vec::new();
    let mut open: BTreeSet<String> = BTreeSet::new();
    for file in files.iter().filter(python) {
        let Ok(tree) = parse_guarded(file.language, &file.source) else {
            continue;
        };
        let text = |n: Node<'_>| node_text(n, &file.source).trim().to_string();
        preorder(tree.root_node(), |node, _| {
            let (own, names, within) = match node.kind() {
                "function_definition" => {
                    let Some(name) = node.child_by_field_name("name").map(text) else {
                        return Visit::Descend;
                    };
                    let line = node.start_position().row + 1;
                    let around = node.parent().filter(|p| p.kind() == "decorated_definition");
                    let mut names = vec![name.clone()];
                    // `@pytest.fixture(name="steps")`
                    if let Some(all) = around {
                        let decorators = children(all).into_iter();
                        let mut given = Vec::new();
                        for d in decorators.filter(|d| d.kind() == "decorator") {
                            if node_text(d, &file.source).contains("fixture(") {
                                strings(d, &file.source, &mut given);
                            }
                        }
                        names.extend(given);
                    }
                    let own = (file.rel_path.clone(), line, name);
                    (Some(own), names, around.unwrap_or(node))
                }
                // `self.steps = subtests`, and `each = run_all` outside of a
                // function: a name in one is only its own. `a = b = subtests`
                // is read as one.
                "assignment" if node.parent().is_none_or(|p| p.kind() != "assignment") => {
                    let mut above = std::iter::successors(node.parent(), |n| n.parent());
                    let local = above.any(|n| n.kind() == "function_definition");
                    let (mut names, mut value) = (Vec::new(), Some(node));
                    while let Some(n) = value.filter(|n| n.kind() == "assignment") {
                        let left = n.child_by_field_name("left").map(text);
                        let left = left.unwrap_or_default();
                        match left.rsplit_once('.') {
                            Some((_, attribute)) => names.push(attribute.to_string()),
                            None if !local => names.push(left),
                            None => {}
                        }
                        value = n.child_by_field_name("right");
                    }
                    let Some(value) = value else {
                        return Visit::Descend;
                    };
                    (None, names, value)
                }
                _ => return Visit::Descend,
            };
            let part = parts.len();
            let mut said = BTreeSet::new();
            preorder(within, |n, _| {
                match n.kind() {
                    "identifier" => {
                        said.insert(text(n));
                    }
                    // `@pytest.mark.usefixtures("steps")`
                    "decorator" if node_text(n, &file.source).contains("usefixtures") => {
                        let mut given = Vec::new();
                        strings(n, &file.source, &mut given);
                        said.extend(given);
                    }
                    _ => {}
                }
                Visit::Descend
            });
            for name in said {
                if speaks(&name) {
                    open.insert(name.clone());
                }
                users.entry(name).or_default().push(part);
            }
            parts.push((own, names));
            Visit::Descend
        });
    }
    let mut out = BTreeSet::new();
    while let Some(name) = open.pop_first() {
        for part in users.remove(&name).unwrap_or_default() {
            let (own, names) = &mut parts[part];
            out.extend(own.take());
            open.extend(std::mem::take(names));
        }
    }
    out
}

/// What the strings in `node` say.
fn strings(node: Node<'_>, source: &str, out: &mut Vec<String>) {
    preorder(node, |n, _| {
        if n.kind() == "string_content" {
            out.push(node_text(n, source).to_string());
        }
        Visit::Descend
    });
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
