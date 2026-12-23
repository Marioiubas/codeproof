//! Which subtests a tag in the body of a test is about.
//!
//! One test function can run several subtests (`t.Run`, `t.test`, `subTest`,
//! `dynamicTest`), and a tag on one of them is not about the others: that the
//! test passed does not say that this one ran. The names are read here, as
//! far as the source writes them; [`crate::observed_match`] looks for them in
//! the results.

use super::inert::{callee, named};
use super::tags::Tags;
use super::{ScannedFile, node_text};
use crate::language::Language;
use crate::model::TestCase;
use crate::walk::{Visit, preorder};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use tree_sitter::Node;

/// A requirement that a tag in the body of a test gives to its subtests.
#[derive(Debug, Clone)]
pub(crate) struct Focus {
    /// The test, by its place in the list.
    pub test: usize,
    pub id: String,
    /// The subtests that the tag can be about: one of them has to have run.
    pub of: Vec<Subtest>,
    /// Strings of the table row that the tag stands on: one may be the name.
    pub row: Vec<String>,
    /// The names of all the subtests of the test that the source writes.
    pub written: Vec<Vec<Option<String>>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Subtest {
    pub line: usize,
    /// Its name below those of the subtests around it, `None` where that is
    /// computed.
    pub path: Vec<Option<String>>,
    /// Its place among the subtests that the test returns, when each is
    /// written once: JUnit reports `payments()[2]`.
    pub nth: Option<usize>,
    /// Whether it checks something, `None` when its body is elsewhere.
    pub checks: Option<bool>,
    /// Whether it checks something outside the subtests in it.
    pub checks_itself: bool,
    /// The source can skip it when it runs.
    pub may_skip: bool,
}

/// A subtest as the syntax gives it.
struct Found {
    row: usize,
    /// The rows and bytes of the whole call or block.
    end_row: usize,
    span: (usize, usize),
    name: Option<String>,
    has_body: bool,
    /// The one around it, by its place in the list.
    parent: Option<usize>,
}

/// The tags of `files` that are about subtests of `tests`. `credited` gives
/// the places in a file whose assertions count for its tests.
pub(crate) fn read(
    files: &[ScannedFile],
    tests: &[TestCase],
    credited: &dyn Fn(&[&ScannedFile]) -> Places,
) -> Vec<Focus> {
    let mut by_file: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, t) in tests.iter().enumerate() {
        if !t.requirement_ids.is_empty() && !t.skipped {
            by_file.entry(t.file.as_str()).or_default().push(i);
        }
    }
    let open: Vec<(&ScannedFile, &Vec<usize>)> = files
        .iter()
        .filter(|f| has_subtests(f.language, &f.source))
        .filter_map(|f| Some((f, by_file.get(f.rel_path.as_str())?)))
        .collect();
    let jobs = super::default_analysis_options().jobs;
    let found = super::par_map(&open, jobs, |(f, of)| of_file(f, tests, of));
    let with: Vec<&ScannedFile> = open
        .iter()
        .zip(&found)
        .filter(|(_, found)| !found.is_empty())
        .map(|((f, _), _)| *f)
        .collect();
    if with.is_empty() {
        return Vec::new();
    }
    let credited = credited(&with);
    let mut out = Vec::new();
    for ((f, _), found) in open.iter().zip(found) {
        let Some(places) = credited.get(&f.rel_path) else {
            // Not known: nothing is held against them.
            out.extend(found.into_iter().map(|(focus, _)| focus));
            continue;
        };
        let mut starts: Vec<usize> = places.iter().map(|p| p.0).collect();
        starts.sort_unstable();
        let count = |(from, to): (usize, usize)| {
            starts.partition_point(|s| *s < to) - starts.partition_point(|s| *s < from)
        };
        for (mut focus, spans) in found {
            for (s, (span, inner)) in focus.of.iter_mut().zip(spans) {
                let all = count(span);
                s.checks = s.checks.map(|_| all > 0);
                s.checks_itself = all > inner.into_iter().map(count).sum();
            }
            out.push(focus);
        }
    }
    out
}

/// Whether a file can have subtests: a look at its text, before it is parsed.
fn has_subtests(language: Language, source: &str) -> bool {
    let any = |words: &[&str]| words.iter().any(|w| source.contains(w));
    match language {
        Language::Go => any(&[".Run("]),
        Language::JavaScript | Language::TypeScript | Language::Tsx => any(&[".test("]),
        Language::Python => any(&[".subTest(", "subtests.test("]),
        Language::Java | Language::Kotlin => any(&["dynamicTest"]),
        _ => false,
    }
}

type Span = (usize, usize);
/// Spans of each file.
type Places = BTreeMap<String, Vec<Span>>;
/// The bytes of a subtest, and of those in it.
type Nested = (Span, Vec<Span>);

/// The tags of one file, with the bytes of each subtest and of those in it.
fn of_file(file: &ScannedFile, tests: &[TestCase], of: &[usize]) -> Vec<(Focus, Vec<Nested>)> {
    let source = file.source.as_str();
    let Ok(tree) = super::parse_guarded(file.language, source) else {
        return Vec::new();
    };
    let root = tree.root_node();
    let tags = Tags::new(file.language, root, source);
    let own: Vec<TestCase> = of.iter().map(|&i| tests[i].clone()).collect();
    let marks = tags.statements_inside(&own);
    if marks.is_empty() {
        return Vec::new();
    }
    let rows: BTreeSet<usize> = marks.iter().map(|(_, row, _)| *row).collect();
    let (subtests, nodes) = scan(file.language, root, source, &rows);
    let mut inner: Vec<Vec<Span>> = vec![Vec::new(); subtests.len()];
    for s in &subtests {
        if let Some(p) = s.parent {
            inner[p].push(s.span);
        }
    }
    let mut out = Vec::new();
    for (t, row, ids) in marks {
        let test = &own[t];
        let (first, last) = (test.line - 1, test.end_line.max(test.line) - 1);
        let from = subtests.partition_point(|s| s.row < first);
        let all: Vec<usize> = (from..subtests.len())
            .take_while(|&i| subtests[i].row <= last)
            .collect();
        if all.is_empty() {
            continue;
        }
        let node = nodes.get(&row).copied();
        let Some((chosen, strings)) = about(&subtests, &all, row, node, source) else {
            continue;
        };
        let path = |i: usize| {
            let mut path = vec![subtests[i].name.clone()];
            let mut at = subtests[i].parent;
            while let Some(p) = at.filter(|p| all.contains(p)) {
                path.push(subtests[p].name.clone());
                at = subtests[p].parent;
            }
            path.reverse();
            path
        };
        let given: Vec<Vec<Option<String>>> = all.iter().map(|&i| path(i)).collect();
        // In a loop or in a stream that is mapped, one is several.
        let once = given.iter().all(|p| p.len() == 1 && p[0].is_some());
        let of_all = |i: usize| {
            let s = &subtests[i];
            Subtest {
                line: s.row + 1,
                path: path(i),
                nth: all.iter().position(|&a| a == i).filter(|_| once),
                checks: s.has_body.then_some(true),
                checks_itself: true,
                may_skip: can_skip(&source[s.span.0..s.span.1]),
            }
        };
        let written = given
            .iter()
            .filter(|p| p.iter().all(Option::is_some))
            .cloned()
            .collect::<Vec<_>>();
        for id in ids {
            let focus = Focus {
                test: of[t],
                id,
                of: chosen.iter().map(|&i| of_all(i)).collect(),
                row: strings.clone(),
                written: written.clone(),
            };
            let spans = chosen.iter().map(|&i| (subtests[i].span, inner[i].clone()));
            out.push((focus, spans.collect()));
        }
    }
    out
}

/// Which of the subtests `all` a tag is about whose statement is on `row`,
/// and the strings of the table row that it is. `None` for the whole test.
fn about(
    subtests: &[Found],
    all: &[usize],
    row: usize,
    node: Option<Node<'_>>,
    source: &str,
) -> Option<(Vec<usize>, Vec<String>)> {
    // The one it stands on, or in.
    let around = all
        .iter()
        .copied()
        .rfind(|&i| subtests[i].row <= row && row <= subtests[i].end_row);
    let within = |i: &usize| around.is_none() || subtests[*i].parent == around;
    let on: Vec<usize> = all
        .iter()
        .copied()
        .filter(|&i| subtests[i].row == row)
        .collect();
    if !on.is_empty() {
        // The outermost: `t.Run("a", …)` with others on its line.
        let first = subtests[on[0]].parent;
        let on = on.into_iter().filter(|&i| subtests[i].parent == first);
        return Some((on.collect(), Vec::new()));
    }
    // A statement that runs some: a loop, a block.
    if let Some(n) = node {
        let holds = |i: &usize| {
            let (from, to) = subtests[*i].span;
            n.start_byte() <= from && to <= n.end_byte()
        };
        let held: Vec<usize> = all.iter().copied().filter(within).filter(holds).collect();
        if !held.is_empty() {
            return Some((held, Vec::new()));
        }
        // A row of the table that they are made from.
        if let Some(table) = table_around(n) {
            let named_by = table_name(table, source);
            let from_table = |i: &usize| {
                let s = &subtests[*i];
                s.name.is_none()
                    && statement_around(n, s.span, source).is_some_and(|before| {
                        before.0 <= table.start_byte() && table.end_byte() <= s.span.0
                            || named_by.is_some_and(|v| has_word(&source[before.0..before.1], v))
                    })
            };
            let made: Vec<usize> = all
                .iter()
                .copied()
                .filter(within)
                .filter(from_table)
                .collect();
            if !made.is_empty() {
                return Some((made, strings_in(n, source)));
            }
        }
    }
    around.map(|i| (vec![i], Vec::new()))
}

/// The subtests of a file in document order, and what begins on each of
/// `rows`: the outermost node that is no block.
fn scan<'t>(
    language: Language,
    root: Node<'t>,
    source: &str,
    rows: &BTreeSet<usize>,
) -> (Vec<Found>, BTreeMap<usize, Node<'t>>) {
    let mut subtests: Vec<Found> = Vec::new();
    let mut nodes: BTreeMap<usize, Node<'t>> = BTreeMap::new();
    let mut open: Vec<usize> = Vec::new();
    preorder(root, |n, _| {
        let kind = n.kind();
        if kind.contains("comment") {
            return Visit::Skip;
        }
        let row = n.start_position().row;
        let block = kind.contains("block")
            || matches!(
                kind,
                "statement_list" | "program" | "source_file" | "module" | "statements"
            );
        if !block && n.is_named() && rows.contains(&row) {
            nodes.entry(row).or_insert(n);
        }
        if let Some((name, has_body)) = subtest(language, n, source) {
            while open
                .last()
                .is_some_and(|&i| subtests[i].span.1 <= n.start_byte())
            {
                open.pop();
            }
            subtests.push(Found {
                row,
                end_row: n.end_position().row,
                span: (n.start_byte(), n.end_byte()),
                name,
                has_body,
                parent: open.last().copied(),
            });
            open.push(subtests.len() - 1);
        }
        Visit::Descend
    });
    (subtests, nodes)
}

/// Whether `n` runs a subtest: its name, and whether its body is here.
fn subtest(language: Language, n: Node<'_>, source: &str) -> Option<(Option<String>, bool)> {
    if language == Language::Python {
        return python_subtest(n, source);
    }
    if !matches!(n.kind(), "call_expression" | "method_invocation") {
        return None;
    }
    let f = callee(n)?;
    let called = if n.kind() == "method_invocation" {
        node_text(n.child_by_field_name("name")?, source)
    } else {
        super::inert::tail(f, source)
    };
    let (object, method) = called.rsplit_once('.').unwrap_or(("", called));
    let args = n.child_by_field_name("arguments").or_else(|| {
        // Kotlin: `dynamicTest("a") { … }`.
        named(n).into_iter().find(|c| {
            matches!(
                c.kind(),
                "value_arguments" | "call_suffix" | "annotated_lambda"
            ) || c.kind() == "call_expression"
        })
    })?;
    let given = named(args);
    let is_function = |a: &Node<'_>| {
        matches!(
            a.kind(),
            "func_literal"
                | "arrow_function"
                | "function_expression"
                | "function"
                | "lambda_expression"
                | "lambda_literal"
        )
    };
    match language {
        Language::Go if method == "Run" && !object.is_empty() && given.len() == 2 => Some((
            literal(given[0], source).map(|s| go_name(&s)),
            is_function(&given[1]),
        )),
        Language::JavaScript | Language::TypeScript | Language::Tsx
            if method == "test" && !object.is_empty() =>
        {
            // `/a/.test(text)` takes no function.
            let body = given.iter().any(is_function);
            let first = given.first().filter(|_| given.len() > 1 || body)?;
            let named = !is_function(first);
            (body || matches!(given.last()?.kind(), "identifier" | "member_expression") && named)
                .then(|| (literal(*first, source).filter(|_| named), body))
        }
        Language::Java if method == "dynamicTest" => Some((
            literal(*given.first()?, source),
            given.iter().any(is_function),
        )),
        Language::Kotlin if method == "dynamicTest" => {
            let mut first = args;
            while !matches!(first.kind(), "string_literal" | "line_string_literal") {
                first = named(first).into_iter().next()?;
            }
            Some((literal(first, source), true))
        }
        _ => None,
    }
}

/// `with self.subTest("a"):`, `with subtests.test(msg="a", i=1):`.
fn python_subtest(n: Node<'_>, source: &str) -> Option<(Option<String>, bool)> {
    if n.kind() != "with_statement" {
        return None;
    }
    let clause = named(n).into_iter().find(|c| c.kind() == "with_clause")?;
    let call = named(clause).into_iter().find_map(|item| {
        let value = item.child_by_field_name("value").unwrap_or(item);
        let call = match value.kind() {
            "as_pattern" => value.named_child(0)?,
            _ => value,
        };
        let f = call.child_by_field_name("function")?;
        let called = super::inert::tail(f, source);
        (called.ends_with(".subTest") || called.ends_with("subtests.test")).then_some(call)
    })?;
    let args = named(call.child_by_field_name("arguments")?);
    let message = args.iter().find_map(|a| match keyword(a, source) {
        None => Some(*a),
        Some(("msg", value)) => Some(value),
        Some(_) => None,
    });
    let name = match message {
        Some(m) => literal(m, source),
        // `(i=1, db='x')`.
        None => args
            .iter()
            .map(|a| {
                let (key, value) = keyword(a, source)?;
                let value = match value.kind() {
                    "string" => format!("'{}'", literal(value, source)?),
                    "integer" | "true" | "false" | "none" => node_text(value, source).to_string(),
                    _ => return None,
                };
                Some(format!("{key}={value}"))
            })
            .collect::<Option<Vec<_>>>()
            .map(|all| all.join(", ")),
    };
    Some((
        name.map(|n| n.replace(['[', ']'], " ").trim().to_string()),
        true,
    ))
}

/// `name=value` among the arguments of a call.
fn keyword<'t, 's>(a: &Node<'t>, source: &'s str) -> Option<(&'s str, Node<'t>)> {
    let key = a.child_by_field_name("name")?;
    Some((node_text(key, source), a.child_by_field_name("value")?))
}

/// The string that `n` is, when it is nothing else.
fn literal(n: Node<'_>, source: &str) -> Option<String> {
    if !matches!(
        n.kind(),
        "interpreted_string_literal"
            | "raw_string_literal"
            | "string"
            | "string_literal"
            | "line_string_literal"
            | "template_string"
    ) || named(n)
        .iter()
        .any(|c| c.kind().contains("substitution") || c.kind().contains("interpolat"))
    {
        return None;
    }
    let text = node_text(n, source);
    // Python's `f"…"` and `r"…"`.
    let text = text.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let quote = text.chars().next()?;
    let raw = quote == '`' && n.kind() == "raw_string_literal";
    let text = text.trim_matches(quote);
    if raw || !text.contains('\\') {
        return Some(text.to_string());
    }
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                c @ ('\\' | '"' | '\'' | '`' | '/' | '$') => out.push(c),
                // Written another way than it is reported.
                _ => return None,
            },
            _ => out.push(c),
        }
    }
    Some(out)
}

/// The name that Go gives a subtest: white space becomes `_`.
pub(crate) fn go_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_whitespace() {
            out.push('_');
        } else if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let name = |c: char| c.is_alphanumeric() || c == '_';
        !text[..at].chars().next_back().is_some_and(name)
            && !text[at + word.len()..].chars().next().is_some_and(name)
    })
}

/// The table that a row is one of: the outermost list or map around it.
fn table_around(n: Node<'_>) -> Option<Node<'_>> {
    let mut table = None;
    let mut at = n.parent();
    while let Some(p) = at {
        match p.kind() {
            "composite_literal" | "array" | "object" | "list" | "tuple" | "dictionary" | "set"
            | "array_initializer" | "collection_literal" => table = Some(p),
            k if k.contains("statement") || k.contains("block") => {
                break;
            }
            _ => {}
        }
        at = p.parent();
    }
    table
}

/// The variable that holds a table.
fn table_name<'s>(table: Node<'_>, source: &'s str) -> Option<&'s str> {
    let mut at = table.parent();
    while let Some(p) = at {
        let left = ["left", "name", "pattern"]
            .iter()
            .find_map(|f| p.child_by_field_name(f))
            .filter(|l| l.end_byte() <= table.start_byte());
        if let Some(left) = left {
            let name = node_text(left, source).trim();
            return name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_')
                .then_some(name);
        }
        if p.kind().contains("block") || p.kind() == "statement_list" {
            return None;
        }
        at = p.parent();
    }
    None
}

/// From where the statement of a function's body starts that runs the
/// subtest at `span`, to the subtest; `near` is in the same function.
fn statement_around(near: Node<'_>, span: Span, source: &str) -> Option<Span> {
    // Up to the block that holds both, and down to its statement.
    let mut at = Some(near);
    while let Some(p) = at {
        if p.start_byte() <= span.0 && span.1 <= p.end_byte() {
            let block = p.kind().contains("block") || p.kind() == "statement_list";
            let inner = if block { child_around(p, span)? } else { p };
            let start = inner.start_byte();
            return source.get(start..span.0).map(|_| (start, span.0));
        }
        at = p.parent();
    }
    None
}

fn child_around(n: Node<'_>, span: Span) -> Option<Node<'_>> {
    let mut w = n.walk();
    n.named_children(&mut w)
        .find(|c| c.start_byte() <= span.0 && span.1 <= c.end_byte())
}

fn strings_in(n: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    preorder(n, |c, _| match literal(c, source) {
        Some(s) => {
            out.push(s);
            Visit::Skip
        }
        None => Visit::Descend,
    });
    out
}

/// Whether the source of a subtest has something that can skip it.
fn can_skip(text: &str) -> bool {
    static SKIPS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bskip|\.skip|\bassum(e|ing)\w*\(|\bimportorskip\b|\btodo\b")
            .expect("a valid pattern")
    });
    SKIPS.is_match(text)
}
