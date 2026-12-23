//! Which test a requirement tag (`@req(ID)`, `req: ID`) in a comment is
//! about. One rule for every language: a tag binds to the declaration its
//! comment block touches. A blank line ends the block, and so does a test
//! that is commented out, which keeps the tags written above it. A tag in
//! the test's body has to touch the statement it is about.
//!
//! A tag that is itself commented out, that stands behind the closing line
//! of something else, or in a sentence that says the requirement is not
//! covered here (`TODO: test @req(X)`) binds to nothing; [`Tags::unbound`]
//! names those.

use super::{ScannedFile, node_text};
use crate::language::Language;
use crate::model::TestCase;
use crate::walk::{Visit, preorder};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// A tag in a comment that no test of its file is about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct UnboundTag {
    pub file: String,
    pub line: usize,
    pub id: String,
    pub why: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Blank,
    /// Nothing but a comment.
    Comment,
    /// Attributes, annotations or decorators; the row they begin on.
    Attribute(usize),
    Code,
}

#[derive(Debug)]
struct Tag {
    row: usize,
    ids: Vec<String>,
    /// Code stands before the comment on its row.
    trailing: bool,
    /// Why it can bind to nothing, wherever it stands.
    void: Option<&'static str>,
}

/// The tags of one file and the rows around them.
#[derive(Default)]
pub(super) struct Tags<'s> {
    language: Option<Language>,
    lines: Vec<&'s str>,
    rows: Vec<Row>,
    /// What the comment rows say, without their markers.
    said: BTreeMap<usize, &'s str>,
    /// In row order.
    tags: Vec<Tag>,
}

/// How many rows a test's annotations and signature are read for its `{`.
const SIGNATURE: usize = 200;

const COMMENTED_OUT: &str = "it is in commented-out code";
const NOT_HERE: &str = "its sentence says the requirement is not covered here";
const TRAILING: &str = "it follows the end of something else";
const TOUCHES_NOTHING: &str =
    "its comment touches no test: a blank line or a commented-out test comes between";

impl<'s> Tags<'s> {
    pub(super) fn new(language: Language, root: Node<'_>, source: &'s str) -> Self {
        if !mentions_a_tag(source) {
            return Self::default();
        }
        let lines: Vec<&str> = source.lines().collect();
        let mut rows: Vec<Row> = lines
            .iter()
            .map(|l| {
                if l.trim().is_empty() {
                    Row::Blank
                } else {
                    Row::Code
                }
            })
            .collect();
        let mut comments = Vec::new();
        preorder(root, |n, _| {
            let kind = n.kind();
            if kind.contains("comment") {
                comments.push(n);
                return Visit::Skip;
            }
            if matches!(kind, "attribute_item" | "attribute_list" | "decorator") {
                let from = n.start_position().row;
                let to = n.end_position();
                // A row that goes on after the attribute declares something.
                let whole = lines
                    .get(to.row)
                    .and_then(|l| l.get(to.column..))
                    .is_some_and(|rest| rest.trim().is_empty() || rest.trim().starts_with("//"));
                let to = to.row + usize::from(whole);
                for row in rows.iter_mut().take(to).skip(from) {
                    *row = Row::Attribute(from);
                }
            }
            Visit::Descend
        });
        comments.sort_unstable_by_key(|n| n.start_byte());
        // `proptest! { #[test] fn … }`: bare tokens to the grammar.
        if language == Language::Rust {
            for (i, line) in lines.iter().enumerate() {
                let t = line.trim();
                if rows[i] == Row::Code && t.starts_with("#[") && t.ends_with(']') {
                    rows[i] = Row::Attribute(i);
                }
            }
        }
        let hash = matches!(language, Language::Python | Language::Ruby);
        let mut said = BTreeMap::new();
        let mut tags = Vec::new();
        // Where the last comment that began its row ended.
        let mut last = (usize::MAX, 0);
        for c in comments {
            let (start, mut end) = (c.start_position(), c.end_position());
            if end.column == 0 && end.row > start.row {
                // Rust's doc comments take their line break along.
                end.row -= 1;
                end.column = lines.get(end.row).map_or(0, |l| l.len());
            }
            let from = if last.0 == start.row { last.1 } else { 0 };
            let trailing = lines
                .get(start.row)
                .and_then(|l| l.get(from..start.column))
                .is_some_and(|before| !before.trim().is_empty());
            let text = node_text(c, source);
            for (i, piece) in text.lines().enumerate() {
                let row = start.row + i;
                let alone = !(trailing && i == 0);
                if let Some(r) = rows.get_mut(row).filter(|_| alone)
                    && !matches!(r, Row::Attribute(_))
                {
                    let ends_here = row == end.row;
                    let after = lines[row].get(end.column..).unwrap_or("").trim();
                    *r = if ends_here && !after.is_empty() && !starts_comment(after) {
                        Row::Code
                    } else {
                        Row::Comment
                    };
                }
                let content = without_marker(piece, i == 0);
                if alone {
                    said.entry(row).or_insert(content);
                }
                for (at, len, ids) in tags_in(content) {
                    let before = continued(&said, row, &content[..at]);
                    let void = if is_commented_out(&content[..at], hash) {
                        Some(COMMENTED_OUT)
                    } else if disclaims(&before, &content[at + len..]) {
                        Some(NOT_HERE)
                    } else {
                        None
                    };
                    tags.push(Tag {
                        row,
                        ids,
                        trailing: !alone,
                        void,
                    });
                }
            }
            if !trailing {
                last = (end.row, end.column);
            }
        }
        tags.sort_by_key(|t| t.row);
        Self {
            language: Some(language),
            lines,
            rows,
            said,
            tags,
        }
    }

    fn on(&self, row: usize) -> &[Tag] {
        let from = self.tags.partition_point(|t| t.row < row);
        let to = self.tags.partition_point(|t| t.row <= row);
        &self.tags[from..to]
    }

    fn row(&self, row: usize) -> Row {
        self.rows.get(row).copied().unwrap_or(Row::Blank)
    }

    /// The requirements named in the comment block that touches the
    /// declaration beginning on `row` (from 0), and behind its first line.
    pub(super) fn above(&self, row: usize) -> Vec<String> {
        let mut out = Vec::new();
        if self.tags.is_empty() {
            return out;
        }
        let mut add = |tags: &[Tag]| {
            for t in tags.iter().filter(|t| t.void.is_none()) {
                for id in &t.ids {
                    if !out.contains(id) {
                        out.push(id.clone());
                    }
                }
            }
        };
        // Read upwards: what stands nearest is about this declaration.
        let mut block = Vec::new();
        let mut at = row;
        if let Row::Attribute(from) = self.row(at) {
            at = from;
        }
        while at > 0 {
            match self.row(at - 1) {
                Row::Attribute(from) => at = from.min(at - 1),
                Row::Comment => {
                    if self.declares_test(at - 1) {
                        // The tags inside the commented-out test are its own.
                        let end = self.commented_end(at - 1, row);
                        block.retain(|r| *r > end);
                        break;
                    }
                    at -= 1;
                    block.push(at);
                }
                // An attribute belongs to what follows, however far.
                Row::Blank => {
                    let Some(above) = (0..at - 1).rev().find(|r| self.row(*r) != Row::Blank) else {
                        break;
                    };
                    match self.row(above) {
                        Row::Attribute(from) => at = from,
                        _ => break,
                    }
                }
                Row::Code => break,
            }
        }
        for r in block.iter().rev() {
            add(self.on(*r));
        }
        add(self.on(row));
        out
    }

    /// The last row of the commented-out test that begins on `row`: its
    /// closing line, or for want of one the first.
    fn commented_end(&self, row: usize, below: usize) -> usize {
        let base = indent(self.said.get(&row).copied().unwrap_or(""));
        for r in row + 1..below {
            let Some(text) = self.said.get(&r) else {
                return r - 1;
            };
            let t = text.trim();
            if self.language == Some(Language::Python) {
                if !t.is_empty() && indent(text) <= base {
                    return r - 1;
                }
            } else if indent(text) <= base && is_closer(t) {
                return r;
            }
        }
        if self.language == Some(Language::Python) {
            below
        } else {
            row
        }
    }

    fn declares_test(&self, row: usize) -> bool {
        self.said
            .get(&row)
            .is_some_and(|text| declares_test(text.trim()))
    }

    /// Whether the tag stands for something in the test on rows
    /// `start..=end` (from 0).
    fn binds_inside(&self, tag: &Tag, start: usize, end: usize) -> bool {
        if tag.void.is_some() {
            return false;
        }
        if tag.row == start {
            return true;
        }
        if tag.trailing {
            // `} // @req(X)`. A Python test ends with a statement.
            return tag.row < end || self.language == Some(Language::Python);
        }
        if self.row(tag.row) == Row::Code {
            return true;
        }
        let mut first = tag.row;
        while first > start && self.row(first - 1) == Row::Comment {
            first -= 1;
            if self.declares_test(first) && self.commented_end(first, tag.row + 1) >= tag.row {
                return false;
            }
        }
        let mut next = tag.row + 1;
        while next <= end && self.row(next) == Row::Comment {
            // The tag was about the code that is now a comment.
            if self.said.get(&next).is_some_and(|t| is_code(t.trim())) {
                return false;
            }
            next += 1;
        }
        // The first lines of the body are the test's own, like those above it.
        let opener = (start..=end).take(SIGNATURE).find(|r| self.opens(*r));
        if opener.is_some_and(|o| first == o + 1) || first == start + 1 {
            return true;
        }
        next <= end
            && matches!(self.row(next), Row::Code | Row::Attribute(_))
            && !is_closer(self.lines[next].trim())
    }

    /// Whether a body begins at the end of this row.
    fn opens(&self, row: usize) -> bool {
        self.row(row) == Row::Code && {
            let line = self.lines[row];
            let code = line.split("//").next().unwrap_or(line);
            let code = if matches!(self.language, Some(Language::Python | Language::Ruby)) {
                line.split(" #").next().unwrap_or(line)
            } else {
                code
            };
            let code = code.trim_end();
            code.ends_with(['{', ':', '|']) || code.ends_with(" do") || code.ends_with("=>")
        }
    }

    /// Adds to each test the requirements its comments name.
    pub(super) fn bind(&self, tests: &mut [TestCase]) {
        if self.tags.is_empty() {
            return;
        }
        let mut order: Vec<usize> = (0..tests.len()).collect();
        order.sort_by_key(|&i| tests[i].line);
        for t in tests.iter_mut() {
            let ids = self.above(t.line.saturating_sub(1));
            super::scope::tag(t, ids);
        }
        let mut open: Vec<usize> = Vec::new();
        let mut next = 0;
        for tag in &self.tags {
            let line = tag.row + 1;
            while let Some(&i) = order.get(next).filter(|&&i| tests[i].line <= line) {
                open.push(i);
                next += 1;
            }
            open.retain(|&i| tests[i].end_line >= line);
            for &i in &open {
                let (start, end) = (tests[i].line - 1, tests[i].end_line - 1);
                if self.binds_inside(tag, start, end) {
                    super::scope::tag(&mut tests[i], tag.ids.iter().cloned());
                }
            }
        }
    }

    /// The tags whose requirement no test of the file is about. In a
    /// production file only what stands in `test_rows` can be meant for one.
    fn unbound(
        &self,
        file: &str,
        tests: &[&TestCase],
        meant: impl Fn(usize) -> bool,
    ) -> Vec<UnboundTag> {
        let bound: BTreeSet<&str> = tests
            .iter()
            .flat_map(|t| t.requirement_ids.iter().map(String::as_str))
            .collect();
        let mut out = Vec::new();
        for t in self.tags.iter().filter(|t| meant(t.row)) {
            for id in t.ids.iter().filter(|id| !bound.contains(id.as_str())) {
                out.push(UnboundTag {
                    file: file.to_string(),
                    line: t.row + 1,
                    id: id.clone(),
                    why: match t.void {
                        Some(why) => why,
                        None if t.trailing => TRAILING,
                        None => TOUCHES_NOTHING,
                    },
                });
            }
        }
        out
    }
}

/// The tags of `files` that name a requirement no test of their file is
/// about, so that a requirement does not lose its test unnoticed. Only files
/// that write such an id are read again.
pub fn unbound_tags(files: &[ScannedFile], tests: &[TestCase]) -> Vec<UnboundTag> {
    let mut by_file: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
    for t in tests {
        by_file.entry(t.file.as_str()).or_default().push(t);
    }
    let none = Vec::new();
    let of = |f: &ScannedFile| by_file.get(f.rel_path.as_str()).unwrap_or(&none);
    let open: Vec<&ScannedFile> = files
        .iter()
        .filter(|f| {
            let bound: BTreeSet<&String> = of(f).iter().flat_map(|t| &t.requirement_ids).collect();
            super::extract_requirement_ids(&f.source)
                .iter()
                .any(|id| !bound.contains(id))
        })
        .collect();
    let jobs = super::default_analysis_options().jobs;
    let mut out: Vec<UnboundTag> = super::par_map(&open, jobs, |f| {
        let Ok(tree) = super::parse_guarded(f.language, &f.source) else {
            return Vec::new();
        };
        let root = tree.root_node();
        let of_file = of(f);
        let is_test = Language::is_test_file(std::path::Path::new(&f.rel_path));
        let around = if is_test {
            Vec::new()
        } else {
            super::scope::rows_around_tests(f.language, root, &f.source, of_file)
        };
        Tags::new(f.language, root, &f.source).unbound(&f.rel_path, of_file, |row| {
            is_test || around.iter().any(|(from, to)| (*from..=*to).contains(&row))
        })
    })
    .into_iter()
    .flatten()
    .collect();
    out.sort();
    out
}

/// What to tell people about `tags`, line by line.
pub fn unbound_tags_notes(tags: &[UnboundTag]) -> Vec<String> {
    const SHOWN: usize = 5;
    let mut out: Vec<String> = tags
        .iter()
        .take(SHOWN)
        .map(|t| {
            format!(
                "{}:{}: the tag {} binds to no test: {}",
                t.file, t.line, t.id, t.why
            )
        })
        .collect();
    if tags.len() > SHOWN {
        out.push(format!(
            "{} more tag(s) bind to no test",
            tags.len() - SHOWN
        ));
    }
    out
}

/// The requirements the comments under `node` name, for a body that stands
/// outside its test.
pub(super) fn ids_under(node: Node<'_>, source: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !mentions_a_tag(node_text(node, source)) {
        return out;
    }
    preorder(node, |n, _| {
        if n.kind().contains("comment") {
            out.extend(ids_in_prose(node_text(n, source), false));
            return Visit::Skip;
        }
        Visit::Descend
    });
    out
}

/// The requirements a comment or a docstring names, line by line.
pub(super) fn ids_in_prose(text: &str, hash: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, piece) in text.lines().enumerate() {
        let content = without_marker(piece, i == 0);
        for (at, len, ids) in tags_in(content) {
            if !is_commented_out(&content[..at], hash)
                && !disclaims(&content[..at], &content[at + len..])
            {
                out.extend(ids);
            }
        }
    }
    out
}

fn mentions_a_tag(source: &str) -> bool {
    let b = source.as_bytes();
    b.windows(4)
        .any(|w| w[..3].eq_ignore_ascii_case(b"req") && matches!(w[3], b'(' | b':'))
}

fn starts_comment(text: &str) -> bool {
    text.starts_with("//") || text.starts_with("/*") || text.starts_with('#')
}

/// A comment's row without `//`, `#`, `/*` or the `*` a block comment's
/// lines begin with; what it said keeps its indentation.
fn without_marker(piece: &str, first: bool) -> &str {
    let t = piece.trim_start();
    if first {
        if t.starts_with('#') {
            return t.trim_start_matches('#');
        }
        for m in ["/**", "/*!", "/*", "///", "//!", "//", "\"\"\"", "'''"] {
            if let Some(rest) = t.strip_prefix(m) {
                return rest;
            }
        }
        return piece;
    }
    match t.strip_prefix('*') {
        Some(rest) if !rest.starts_with('/') => rest,
        _ => piece,
    }
}

/// The text before a tag shows that the comment's own line was commented
/// out: `// // @req(X)`, `// }) // @req(X)`. `hash`: `#` begins a comment
/// (elsewhere `// #12` is an issue).
fn is_commented_out(before: &str, hash: bool) -> bool {
    if hash {
        let spaced = before.starts_with([' ', '\t']);
        let t = before.trim_start();
        return spaced && (t.starts_with("# ") || t.trim_end() == "#")
            || t.contains(" # ")
            || t.ends_with(" #");
    }
    before.replace("://", "").contains("//") || before.contains("/*")
}

fn indent(text: &str) -> usize {
    text.len() - text.trim_start().len()
}

/// `}`, `})`, `});`, `]`, `end`: a line that only ends something.
fn is_closer(line: &str) -> bool {
    let code = line.split("//").next().unwrap_or(line).trim();
    let code = code.split(" #").next().unwrap_or(code).trim();
    !code.is_empty()
        && (code == "end" || code == "end)" || code.chars().all(|c| "})];,".contains(c)))
}

/// A commented-out line that declares a test, a suite or a function that
/// may be one.
fn declares_test(line: &str) -> bool {
    // `#[test]`, `@Test`, `[Fact]`.
    if let Some(attr) = line
        .strip_prefix("#[")
        .or_else(|| line.strip_prefix('['))
        .or_else(|| line.strip_prefix('@'))
    {
        let name = attr.split(['(', ']', ' ', ',']).next().unwrap_or("");
        let last = name.rsplit(['.', ':']).next().unwrap_or(name);
        return matches!(
            last,
            "test"
                | "Test"
                | "ParameterizedTest"
                | "RepeatedTest"
                | "TestFactory"
                | "TestTemplate"
                | "Property"
                | "Fact"
                | "Theory"
                | "TestMethod"
                | "TestCase"
                | "DataTestMethod"
                | "rstest"
                | "test_case"
                | "quickcheck"
        );
    }
    let mut code = line;
    loop {
        let word = code.split_whitespace().next().unwrap_or("");
        let modifier = matches!(
            word,
            "public"
                | "private"
                | "protected"
                | "internal"
                | "static"
                | "final"
                | "abstract"
                | "sealed"
                | "open"
                | "override"
                | "virtual"
                | "suspend"
                | "async"
                | "await"
                | "export"
                | "default"
                | "pub"
                | "void"
                | "partial"
                | "inner"
                | "data"
                | "unsafe"
        );
        // `void name(` is a declaration of its own.
        if !modifier || word == "void" {
            break;
        }
        code = code[word.len()..].trim_start();
    }
    let opens = line.contains('{')
        || line.ends_with(['(', ',', ')', ':', '='])
        || line.ends_with(" do")
        || line.ends_with('|');
    let called = |rest: &str| {
        let rest = rest.trim_start();
        let name = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '`' | '?' | '!'))
            .count();
        name > 0
    };
    // `func TestX(`, `func (s *Suite) TestX(`.
    if let Some(rest) = code.strip_prefix("func ") {
        let rest = rest.trim_start();
        let rest = match rest.strip_prefix('(') {
            Some(r) => r.split_once(')').map_or("", |(_, r)| r).trim_start(),
            None => rest,
        };
        return ["Test", "Benchmark", "Fuzz", "Example"]
            .iter()
            .any(|p| rest.starts_with(p))
            && rest.contains('(');
    }
    if let Some(rest) = code.strip_prefix("def ") {
        return rest.trim_start().starts_with("test") || (opens && called(rest));
    }
    if let Some(rest) = code.strip_prefix("fn ").or(code.strip_prefix("fun ")) {
        return called(rest) && rest.contains('(') && (opens || rest.contains(") ="));
    }
    if let Some(rest) = code
        .strip_prefix("void ")
        .or(code.strip_prefix("Task "))
        .or(code.strip_prefix("ValueTask "))
    {
        return called(rest) && rest.contains('(') && opens;
    }
    if let Some(rest) = code.strip_prefix("class ").or(code.strip_prefix("mod ")) {
        return called(rest)
            && (opens || rest.contains(" < ") || !rest.trim().contains(char::is_whitespace));
    }
    // `test('…'`, `it.each([`, `t.Run("…"`, `describe Refund do`.
    let name: String = code
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        .collect();
    let after = &code[name.len()..];
    let rest = after.trim_start();
    let mut parts = name.split('.');
    let first = parts.next().unwrap_or("");
    let last = name.rsplit('.').next().unwrap_or("");
    const CALLS: &[&str] = &[
        "test",
        "it",
        "describe",
        "context",
        "suite",
        "specify",
        "scenario",
        "feature",
        "example",
        "xit",
        "xtest",
        "xdescribe",
        "fit",
        "fdescribe",
        "bench",
        "proptest",
        "quickcheck",
        "should",
        "given",
        "expect_test",
        "each",
        "it_behaves_like",
    ];
    let is_call = CALLS.contains(&first)
        || (last == "Run" && parts.next().is_some())
        || CALLS.contains(&last) && name.contains('.');
    if !is_call {
        return false;
    }
    let quoted = |s: &str| s.starts_with(['"', '\'', '`']);
    match rest.strip_prefix(['(', '!']) {
        Some(args) => {
            let args = args.trim_start();
            quoted(args) || args.starts_with(['[', '{']) || args.is_empty() || line.ends_with('{')
        }
        // Ruby: `it "refunds" do`, `describe Refund do`. `it's` is a word.
        None => {
            after.starts_with(' ')
                && (quoted(rest) && (opens || line.ends_with(['"', '\'']))
                    || rest.starts_with(char::is_uppercase) && rest.ends_with(" do"))
        }
    }
}

/// A line that reads as code rather than as a sentence.
fn is_code(line: &str) -> bool {
    if line.is_empty() {
        return false;
    }
    if declares_test(line) || is_closer(line) || line.ends_with([';', '{']) {
        return true;
    }
    let call = line.split_once('(').is_some_and(|(callee, _)| {
        !callee.is_empty()
            && callee
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '!' | '?'))
            && !callee.ends_with('.')
    }) && line.ends_with(')');
    let operator = [" == ", " != ", " := ", " = ", " => ", " === "]
        .iter()
        .any(|o| line.contains(o));
    call || operator
        || line
            .strip_prefix("assert")
            .is_some_and(|r| r.starts_with(['_', '!', '.', '(']))
        || line.starts_with("expect(")
        || (line.starts_with("assert ") && !line.starts_with("assert that "))
}

/// A tag's sentence may begin on the row above: `// TODO: write a test for`.
fn continued(said: &BTreeMap<usize, &str>, row: usize, before: &str) -> String {
    const JOINS: &[&str] = &[
        "for",
        "of",
        "to",
        "cover",
        "covers",
        "covering",
        "see",
        "also",
        "and",
        "with",
        "by",
        "test",
        "tests",
        "testing",
        "verify",
        "verifies",
        "verifying",
        "the",
        "requirement",
        "not",
        "without",
        "check",
        "checks",
        "is",
        "in",
        "a",
        "than",
        "unlike",
    ];
    if let Some(above) = row.checked_sub(1).and_then(|r| said.get(&r)) {
        let last = above
            .split_whitespace()
            .next_back()
            .unwrap_or("")
            .to_ascii_lowercase();
        if JOINS.contains(&last.as_str()) {
            return format!("{} {}", above.trim(), before.trim_start());
        }
    }
    before.to_string()
}

/// Whether the words around a tag say that the requirement is not tested
/// here: a note of work to do, a pointer elsewhere, or a denial.
fn disclaims(before: &str, after: &str) -> bool {
    let ends = |c: char| matches!(c, '.' | '!' | '?' | ';');
    let sentence_start = before
        .char_indices()
        .rfind(|(i, c)| {
            ends(*c)
                && before[i + c.len_utf8()..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace)
        })
        .map(|(i, _)| i + 1)
        .unwrap_or(0);
    let before = before[sentence_start..].trim();
    let sentence_end = after
        .char_indices()
        .find(|(i, c)| {
            ends(*c)
                && after[i + c.len_utf8()..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace)
        })
        .map_or(after.len(), |(i, _)| i);
    let after = after[..sentence_end].trim();
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '’' | '-' | '_')))
            .filter(|w| !w.is_empty())
            .map(|w| w.replace('’', "'"))
            .collect()
    };
    let to_do = |s: &str| {
        words(s).iter().any(|w| {
            matches!(
                w.as_str(),
                "TODO" | "FIXME" | "XXX" | "TBD" | "WIP" | "HACK"
            )
        }) || {
            let lower = s.trim_start_matches(['@', '-', ' ']).to_ascii_lowercase();
            ["todo", "fixme", "wip", "tbd"].iter().any(|m| {
                lower
                    .strip_prefix(m)
                    .is_some_and(|r| r.is_empty() || r.starts_with([':', '(']))
            })
        }
    };
    if to_do(before) || to_do(after.trim_start_matches([':', '-', '–', '—', ',', '(', ' '])) {
        return true;
    }
    let lower =
        |s: &str| -> Vec<String> { words(s).iter().map(|w| w.to_ascii_lowercase()).collect() };
    let (b, a) = (lower(before), lower(after));
    // `See also @req(X)`, `(cf. @req(X))`: what the sentence or the clause
    // begins with, or the word right before the tag.
    const POINTS: &[&str] = &[
        "see",
        "cf",
        "compare",
        "unlike",
        "related",
        "formerly",
        "previously",
    ];
    const DENIES: &[&str] = &[
        "also",
        "was",
        "moved",
        "removed",
        "deleted",
        "missing",
        "blocked",
        "except",
        "excluding",
        "without",
        "lacks",
        "not",
        "no",
        "never",
        "pending",
        "untested",
        "uncovered",
        "skips",
        "skipped",
        "ignores",
        "than",
    ];
    let clause = before
        .rsplit(['(', ',', ':', ';', '–', '—'])
        .next()
        .unwrap_or(before);
    let first = |s: &str| lower(s).into_iter().next().unwrap_or_default();
    if POINTS.contains(&first(before).as_str())
        || POINTS.contains(&first(clause).as_str())
        || b.last()
            .is_some_and(|w| POINTS.contains(&w.as_str()) || DENIES.contains(&w.as_str()))
        || b.windows(2).any(|w| w[0] == "see" && w[1] == "also")
    {
        return true;
    }
    let tests = |w: &str| {
        [
            "cover",
            "test",
            "verif",
            "check",
            "exercis",
            "assert",
            "validat",
            "implement",
            "about",
        ]
        .iter()
        .any(|s| w.starts_with(s))
    };
    // `does not cover @req(X)`, `@req(X) is not tested yet`. What a denial
    // further from the tag says is what the code does (`does not check
    // expired tokens twice @req(X)`), unless it speaks of coverage.
    let denied = |ws: &[String], near: &dyn Fn(usize) -> bool| {
        ws.iter().enumerate().any(|(i, w)| {
            let no = w.ends_with("n't")
                || matches!(
                    w.as_str(),
                    "not" | "no" | "never" | "cannot" | "without" | "nothing" | "nor"
                );
            matches!(w.as_str(), "untested" | "uncovered" | "elsewhere")
                || no
                    && (i + 1..ws.len())
                        .take(3)
                        .any(|k| ws[k].starts_with("cover") || tests(&ws[k]) && near(k))
        })
    };
    // `needs a test for @req(X)`.
    let wanted = |ws: &[String]| {
        ws.iter().enumerate().any(|(i, w)| {
            let within = match w.as_str() {
                "add" | "write" | "need" | "needs" | "missing" | "restore" => 5,
                "should" | "must" => 2,
                _ => return false,
            };
            ws[i + 1..]
                .iter()
                .take(within)
                .any(|w| w.starts_with("test") || w.starts_with("cover"))
        })
    };
    // `@req(X) is covered in refund_test.go`.
    let elsewhere = matches!(
        a.first().map(String::as_str),
        Some("is" | "are" | "was" | "were" | "lives" | "moved")
    ) && a
        .iter()
        .take(4)
        .any(|w| tests(w) || w == "lives" || w == "moved")
        && a.iter().take(5).any(|w| matches!(w.as_str(), "in" | "to"));
    denied(&b, &|k| k + 3 >= b.len())
        || denied(&a, &|k| k < 4)
        || wanted(&b)
        || wanted(&a)
        || elsewhere
        || a.len() <= 2
            && a.first()
                .is_some_and(|w| matches!(w.as_str(), "pending" | "missing" | "later" | "removed"))
}

/// Each tag of `text`: where it begins, its length, and the ids it names.
/// An id is read whole or not at all: `req: REQ-1.2` is not about `REQ-1`.
pub(super) fn tags_in(text: &str) -> Vec<(usize, usize, Vec<String>)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 <= b.len() {
        // Bytes, as `i` may stand inside a character.
        if b[i] == b'@'
            && b.get(i + 1..i + 5)
                .is_some_and(|w| w.eq_ignore_ascii_case(b"req("))
        {
            let from = i + 5;
            let Some(len) = text[from..].find(')') else {
                i = from;
                continue;
            };
            let ids: Vec<String> = text[from..from + len]
                .split(|c: char| c == ',' || c.is_whitespace())
                .map(|t| t.trim_matches(['"', '\'']))
                .filter(|t| is_req_id(t))
                .map(str::to_string)
                .collect();
            if !ids.is_empty() {
                out.push((i, from + len + 1 - i, ids));
            }
            i = from + len + 1;
        } else if b[i..i + 4].eq_ignore_ascii_case(b"req:")
            && !text[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            let from = i + 4 + indent(&text[i + 4..]);
            let run = &text[from..];
            let run = &run[..run
                .find(|c: char| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            ',' | ';' | '"' | '\'' | '`' | ')' | ']' | '}' | '>' | '*'
                        )
                        || (!c.is_ascii() && !c.is_alphanumeric())
                })
                .unwrap_or(run.len())];
            let id = run.trim_end_matches(|c: char| c.is_ascii_punctuation());
            if is_req_id(id) {
                out.push((i, from + id.len() - i, vec![id.to_string()]));
            }
            i = from + run.len();
        } else {
            i += 1;
        }
    }
    out
}

/// The longest id a tag can name.
const MAX_REQ_ID: usize = 200;

/// Whether a tag can name the requirement `id`.
pub fn is_req_id(id: &str) -> bool {
    let ends = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    id.len() <= MAX_REQ_ID
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '#' | ':' | '+'))
        && ends(id.chars().next())
        && ends(id.chars().next_back())
        && id.chars().any(char::is_alphanumeric)
}
