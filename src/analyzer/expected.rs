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
//! - pytest lets it pass. Results that name it tell (`XFAIL`, `XPASS`), and
//!   else the sum of the run, as far as it goes.
//!
//! A row of a table that is expected to fail leaves the others. What a mark
//! depends on (`if`, a condition) is not known here.

use super::decl::{JsFile, js_declaration, member_parts};
use super::{ScannedFile, node_text, parse_guarded};
use crate::language::Language;
use crate::model::TestCase;
use crate::walk::preorder_with;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Mark {
    when: When,
    /// A pass would have failed the run.
    strict: bool,
}

const fn mark(when: When, strict: bool) -> Option<Mark> {
    Some(Mark { when, strict })
}

/// What a green run says of tests that failed as expected.
#[derive(Debug, Clone, Default)]
pub(crate) struct Run {
    /// How many did, and how many passed although they were expected to
    /// fail; `None` if the run does not count.
    failed: Option<usize>,
    passed: usize,
    /// Those that unittest names.
    named: BTreeSet<String>,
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
pattern!(
    UNITTEST,
    r"^OK(?: \((?:.*, )?expected failures=(\d+).*\))?$"
);
pattern!(UNITTEST_NAME, r"^(\w+) \([\w.<>]+\)");

impl Run {
    pub(crate) fn read(stdout: &str, stderr: &str) -> Self {
        let mut run = Self::default();
        let mut points = None;
        for text in [stdout, stderr] {
            let text = crate::term::strip_ansi(text);
            let mut last = None;
            for line in text.lines().map(str::trim) {
                let mut add = |n: usize| *run.failed.get_or_insert(0) += n;
                let of = |p: &Regex| {
                    let c = p.captures(line);
                    c.map_or(0, |c| c[1].parse().unwrap_or(0))
                };
                if PYTEST.is_match(line) {
                    add(of(&XFAILED));
                    run.passed += of(&XPASSED);
                } else if let Some(c) = UNITTEST.captures(line) {
                    add(c.get(1).map_or(0, |n| n.as_str().parse().unwrap_or(0)));
                } else if let Some(c) = POINTS.captures(line) {
                    let (failed, passed) = points.get_or_insert((0, 0));
                    *failed += c[1].matches('x').count();
                    *passed += c[1].matches('X').count();
                }
                if let Some(c) = UNITTEST_NAME.captures(line) {
                    last = Some(c[1].to_string());
                }
                if line.ends_with(" ... expected failure") {
                    run.named.extend(last.take());
                }
            }
        }
        // `pytest -qq` prints no sum.
        if run.failed.is_none()
            && let Some((failed, passed)) = points
        {
            run.failed = Some(failed);
            run.passed = passed;
        }
        run
    }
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
}

/// The marks of the tests of a project.
#[derive(Debug, Default)]
pub(crate) struct Expected {
    marks: BTreeMap<(String, usize, String), Mark>,
    /// Those of pytest's.
    of_pytest: usize,
    run: Run,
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
                        out.of_pytest += usize::from(!m.strict);
                        out.marks
                            .insert((t.file.clone(), t.line, t.name.clone()), m);
                    }
                }
            }
        });
        out
    }

    fn mark(&self, t: &TestCase) -> Option<Mark> {
        let at = (t.file.clone(), t.line, t.name.clone());
        self.marks.get(&at).copied()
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
        if let Some(Mark { when, strict: true }) = mark {
            return Some(if when == Always {
                Failure::Failed
            } else {
                Failure::Perhaps
            });
        }
        let python = t.file.ends_with(".py");
        if named || !python {
            return None;
        }
        if self.run.named.contains(&t.name) {
            return Some(Failure::Failed);
        }
        let failed = self.run.failed;
        match mark.map(|m| m.when) {
            Some(Row) => None,
            Some(Always) => match failed {
                Some(0) => None,
                Some(_) if self.run.passed == 0 => Some(Failure::Failed),
                _ => Some(Failure::Unclear),
            },
            Some(Sometimes) => match failed {
                Some(0) => None,
                Some(n) if n >= self.of_pytest => Some(Failure::Unclear),
                _ => Some(Failure::Perhaps),
            },
            // The mark can come from a hook in `conftest.py`.
            None if failed.is_none_or(|n| n == 0) || !self.run.named.is_empty() => None,
            None if self.marks.is_empty() => Some(Failure::Unclear),
            None if failed.is_some_and(|n| n > self.of_pytest) => Some(Failure::Perhaps),
            None => None,
        }
    }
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
            "expectedFailure" => mark(When::Always, true),
            "xfail" if text.contains('.') => mark(When::Always, false),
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
        mark(if all { When::Always } else { When::Row }, false)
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
                let decorators = children(node).into_iter();
                inner.own = decorators
                    .filter(|d| d.kind() == "decorator")
                    .filter_map(|d| py.mark(d.named_child(0)?))
                    .max();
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
                        "xfail" if !called.contains("mark.") => mark(When::Always, false),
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

/// `{ fails: true }` of Vitest, `{ expectFailure: "why" }` of Node.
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
            if !matches!(key.trim_matches(['"', '\'']), "fails" | "expectFailure") {
                return None;
            }
            let value = p.child_by_field_name("value")?;
            match value.kind() {
                "false" | "undefined" | "null" => None,
                "true" | "string" | "regex" | "object" => mark(When::Always, true),
                _ => mark(When::Sometimes, true),
            }
        })
        .max()
}

/// Playwright's `test.fail()` and `test.fail(condition, "why")`, which mark
/// what is around them. With a title and a function it declares a test.
fn js_annotation(call: Node<'_>, source: &str, file: &JsFile) -> Option<Mark> {
    if call.kind() != "call_expression" {
        return None;
    }
    let parts = member_parts(call.child_by_field_name("function")?, source)?;
    let [root, what] = parts.as_slice() else {
        return None;
    };
    if what != "fail" || !(root == "testInfo" || file.is_test_root(root)) {
        return None;
    }
    let given = children(call.child_by_field_name("arguments")?);
    match given.first().map(|a| a.kind()) {
        None | Some("true") => mark(When::Always, true),
        Some("false" | "string" | "template_string") => None,
        Some(_) => mark(When::Sometimes, true),
    }
}

fn in_js(root: Node<'_>, source: &str) -> Found {
    let file = JsFile::new(root, source);
    // Those that stand directly in a file or a suite are for all in it.
    let all_in = |block: Node<'_>| {
        let statements = children(block).into_iter();
        let calls = statements
            .filter(|s| s.kind() == "expression_statement")
            .filter_map(|s| s.named_child(0));
        calls.filter_map(|c| js_annotation(c, source, &file)).max()
    };
    let around = Around {
        all: all_in(root),
        ..Around::default()
    };
    let mut tests = Tests::default();
    preorder_with(root, around, |node, around| {
        let mut inner = *around;
        match node.kind() {
            "call_expression" => {
                if let Some(m) = js_annotation(node, source, &file) {
                    if let Some(test) = around.test {
                        tests.mark(test, weaker(Some(m), around.maybe));
                    }
                } else if around.test.is_none()
                    && let Some(d) = js_declaration(node, source, &file)
                {
                    let own = if js_callee_fails(&d.callee) {
                        mark(When::Always, true)
                    } else {
                        js_option_fails(node, source)
                    };
                    let mark = around.all.max(own);
                    if d.suite {
                        let body = d.body.and_then(|b| b.child_by_field_name("body"));
                        inner.all = mark.max(body.and_then(all_in));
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
            out.insert(
                (t.line, t.name.clone()),
                Mark {
                    when: When::Always,
                    strict: true,
                },
            );
        }
    }
    out
}
