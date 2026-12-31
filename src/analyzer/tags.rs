//! Which test a requirement tag (`@req(ID)`, `req: ID`) in a comment is
//! about. One rule for every language: a tag binds to the declaration its
//! comment block touches. A blank line ends the block, and so does a test
//! that is commented out, which keeps the tags written above it. A tag in
//! the test's body has to touch the statement it is about. One between the
//! attributes of a test, or behind one, is about that row of its data.
//!
//! A tag that is itself commented out, that stands behind the closing line
//! of something else, or in a sentence that says the requirement is not
//! covered here (`TODO: test @req(X)`), or at a row that the source skips
//! binds to nothing; [`Tags::unbound`] names those.

use super::{ScannedFile, node_text};
use crate::language::Language;
use crate::model::TestCase;
use crate::walk::{Visit, preorder};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use tree_sitter::Node;

/// The tags on a row of a test's table.
pub(super) struct OnRow {
    pub row: usize,
    pub ids: Vec<String>,
    /// They stand above all attributes of the test, and can be about it.
    pub or_test: bool,
}

/// A tag in a comment that no test of its file is about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct UnboundTag {
    pub file: String,
    pub line: usize,
    pub id: String,
    pub why: &'static str,
}

/// A tag that binds to no test, though another test of its file can have the
/// same requirement.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LooseTag {
    pub line: usize,
    pub id: String,
    pub over: Over,
}

/// What a [`LooseTag`] stands over.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Over {
    /// A test that is commented out.
    CommentedOut,
    /// A call with a title and a function, `itIf(ci)("pays", () => …)`: a
    /// test, but whether it runs is not known.
    Call(TitledCall),
    /// Such a call with tests in it, from this line to that one: a suite
    /// that is not read as one, `describeIf(ci)("pay", …)`.
    Suite(TitledCall, usize, usize),
    /// A test comes next, or ends there, but it is not about that one.
    Apart,
    /// Nothing that looks like a test.
    Nothing,
}

/// The title of a call, and those of the calls around it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TitledCall {
    pub line: usize,
    pub title: String,
    pub suites: Vec<String>,
    /// It can declare a test, going by what is called: `describe`, `app.get`
    /// and a method of an object that the file makes itself do not.
    pub is_test: bool,
}

/// A call with a title, its rows, and which one is around it.
struct Called {
    from: usize,
    end: usize,
    title: String,
    up: Option<usize>,
    is_test: bool,
    /// It is called by a word for a suite: `describeIf`, `suite.skip`.
    is_suite: bool,
    /// The bytes of what is called, if it is no word that a runner has: the
    /// `describeIf(ci)` of `describeIf(ci)("x", …)`.
    wrapper: Option<(usize, usize)>,
}

impl Called {
    fn of(&self, all: &[Called]) -> TitledCall {
        let around = std::iter::successors(self.up, |i| all[*i].up);
        let around = around.take(super::scope::MAX_AROUND);
        let mut suites: Vec<String> = around.map(|i| all[i].title.clone()).collect();
        suites.reverse();
        TitledCall {
            line: self.from + 1,
            title: self.title.clone(),
            suites,
            is_test: self.is_test,
        }
    }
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
    /// The rows of doc comments: a test in one is an example.
    doc: BTreeSet<usize>,
    /// In row order.
    tags: Vec<Tag>,
    /// What each row of a comment stands in; one read of the file, as every
    /// tag asks for it.
    blocks: Vec<Block>,
    /// What [`Tags::above`] last read, and of which row: all the tests and
    /// suites of a file on one line ask about the same.
    last: RefCell<(usize, Rc<[String]>)>,
}

/// How many requirements all the tests that begin on one row are given by
/// the comments about that row, and how many each of them may have however
/// many they are. Each test has a list of its own, so without a bound `n`
/// requirements above `n` tests on one line took memory and time by the
/// square (1.0.0-rc.6: 330 KB took 2.3 GB). What is left out is reported as
/// a tag without a test.
const SHARED_ON_ROW: usize = 20_000;
const AT_LEAST: usize = 200;

/// How many requirements each of `tests` tests on one row is given.
fn share(tests: usize) -> usize {
    (SHARED_ON_ROW / tests.max(1)).max(AT_LEAST)
}

#[derive(Debug, Clone, Copy, Default)]
struct Block {
    /// The first row of the comment.
    from: usize,
    /// The row declares a commented-out test, which ends on this row.
    test: Option<usize>,
    /// The row is within a commented-out test.
    dead: bool,
    /// A later row of the comment is commented-out code.
    code_below: bool,
    /// The first row after the comment.
    next: usize,
    /// The first row from this one on that opens a body.
    opener: usize,
}

/// How many rows a test's annotations and signature are read for its `{`.
const SIGNATURE: usize = 200;

const COMMENTED_OUT: &str = "it is in commented-out code";
const NOT_HERE: &str = "its sentence says the requirement is not covered here";
const NOT_CLOSED: &str = "its `@req(` is not closed";
const TRAILING: &str = "it follows the end of something else";
const CROWDED: &str =
    "more requirements are named there than the tests on one line, or in one suite, are given";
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
        let hash = matches!(language, Language::Python | Language::Ruby);
        let mut said = BTreeMap::new();
        let mut doc = BTreeSet::new();
        let mut tags = Vec::new();
        // Where the last comment that began its row ended.
        let mut last = (usize::MAX, 0);
        // `@req(AA-1,`, to be closed on a row below.
        let mut open: Option<(usize, Tag)> = None;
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
            let is_doc = |d: &&str| {
                text.strip_prefix(*d)
                    .is_some_and(|t| !t.starts_with(['*', '/']))
            };
            if ["/**", "///", "//!"].iter().any(is_doc) {
                doc.extend(start.row..=end.row);
            }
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
                let out = commented_out_from(content, hash);
                if let Some((next, tag)) = open.take() {
                    let tag = if next == row && alone {
                        match go_on(tag, content) {
                            Ok(whole) => whole,
                            Err(tag) => {
                                open = Some((row + 1, tag));
                                None
                            }
                        }
                    } else {
                        given_up(tag)
                    };
                    tags.extend(tag);
                }
                if let Some(at) = never_closed(content) {
                    let (before, _) = around(content, at, 0);
                    let before = continued(&said, row, before);
                    let void = if at >= out {
                        Some(COMMENTED_OUT)
                    } else {
                        disclaims(&before, "").then_some(NOT_HERE)
                    };
                    let tag = Tag {
                        row,
                        ids: ids_of(&content[at + "@req(".len()..]),
                        trailing: !alone,
                        void,
                    };
                    open = Some((row + 1, tag));
                }
                for (at, len, ids) in tags_in(content) {
                    let (before, after) = around(content, at, len);
                    let before = continued(&said, row, before);
                    let void = if at >= out {
                        Some(COMMENTED_OUT)
                    } else if disclaims(&before, after) {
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
        tags.extend(open.and_then(|(_, tag)| given_up(tag)));
        // `proptest! { #[test] fn … }`: bare tokens to the grammar.
        if language == Language::Rust {
            for (i, line) in lines.iter().enumerate() {
                let t = line.trim();
                if rows[i] == Row::Code && t.starts_with("#[") && t.ends_with(']') {
                    rows[i] = Row::Attribute(i);
                }
            }
        }
        tags.sort_by_key(|t| t.row);
        let mut all = Self {
            language: Some(language),
            lines,
            rows,
            said,
            doc,
            tags,
            blocks: Vec::new(),
            last: RefCell::default(),
        };
        if !all.tags.is_empty() {
            all.blocks = all.read_blocks();
        }
        all
    }

    /// Reads the comments upwards, then downwards.
    fn read_blocks(&self) -> Vec<Block> {
        let n = self.rows.len();
        let mut out = vec![Block::default(); n];
        let python = self.language == Some(Language::Python);
        // The rows below that can end a test, each further one with a
        // smaller indentation than the one before.
        let mut ends: Vec<(usize, usize)> = Vec::new();
        let (mut next, mut code, mut opener) = (n, false, usize::MAX);
        for row in (0..n).rev() {
            if self.opens(row) {
                opener = row;
            }
            out[row].opener = opener;
            if self.rows[row] != Row::Comment {
                (next, code) = (row, false);
                ends.clear();
                continue;
            }
            (out[row].next, out[row].code_below) = (next, code);
            let text = self.said.get(&row).copied().unwrap_or("");
            let (line, base) = (text.trim(), indent(text));
            let end = ends.partition_point(|(_, i)| *i <= base);
            let end = end.checked_sub(1).map(|i| ends[i].0);
            if declares_test(line) || end.is_some() && names_a_block(line) {
                out[row].test = Some(match end {
                    _ if is_whole(line) => row,
                    // Python's ends before the next row that is as far out.
                    Some(r) if python => r - 1,
                    Some(r) => r,
                    None if python => next - 1,
                    None => row,
                });
            }
            code |= is_code(line);
            if if python {
                !line.is_empty()
            } else {
                is_closer(line)
            } {
                while ends.last().is_some_and(|(_, i)| *i >= base) {
                    ends.pop();
                }
                ends.push((row, base));
            }
        }
        let mut dead = 0;
        for row in 0..n {
            if self.rows[row] == Row::Comment {
                let above = row.checked_sub(1).filter(|r| self.rows[*r] == Row::Comment);
                out[row].from = above.map_or(row, |r| out[r].from);
                if let Some(end) = out[row].test {
                    dead = dead.max(end + 1);
                }
                out[row].dead = row < dead;
            }
        }
        out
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
    pub(super) fn above(&self, row: usize) -> Rc<[String]> {
        if self.tags.is_empty() {
            return Rc::default();
        }
        let mut last = self.last.borrow_mut();
        // An empty list may be the one it starts with.
        if last.0 != row || last.1.is_empty() {
            *last = (row, self.read_above(row).into());
        }
        last.1.clone()
    }

    fn read_above(&self, row: usize) -> Vec<String> {
        let mut out = Vec::new();
        // Read upwards: what stands nearest is about this declaration.
        let mut block = Vec::new();
        let mut at = row;
        if let Row::Attribute(from) = self.row(at) {
            at = from;
        }
        // The next one above, once it was looked for.
        let mut attribute = usize::MAX;
        while at > 0 {
            match self.row(at - 1) {
                Row::Attribute(from) => at = from.min(at - 1),
                Row::Comment => {
                    let from = self.blocks[at - 1].from;
                    // What is written above a commented-out test, or in it,
                    // is about that one.
                    let test = (from..at).rev().find(|r| self.blocks[*r].test.is_some());
                    let live = test.map_or(from, |t| self.blocks[t].test.map_or(t, |e| e + 1));
                    block.extend((live..at).rev());
                    at = from;
                }
                // An attribute belongs to what follows, however far, and so
                // does a comment below one.
                Row::Blank => {
                    if at <= attribute {
                        attribute = match self.attribute_above(at) {
                            Some(row) => row,
                            None => break,
                        };
                    }
                    at -= 1;
                }
                Row::Code => break,
            }
        }
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for t in block.iter().rev().chain([&row]).flat_map(|r| self.on(*r)) {
            for id in t.ids.iter().filter(|_| t.void.is_none()) {
                if seen.insert(id) {
                    out.push(id.clone());
                }
            }
        }
        out
    }

    /// The last row of the attribute above `row`, if nothing but comments and
    /// blank lines comes between.
    fn attribute_above(&self, row: usize) -> Option<usize> {
        let mut above = (0..row).rev();
        let row = above.find(|r| !matches!(self.row(*r), Row::Blank | Row::Comment))?;
        matches!(self.row(row), Row::Attribute(_)).then_some(row)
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
        let block = &self.blocks[tag.row];
        // The tag was about the code that is now a comment.
        if block.dead || block.code_below {
            return false;
        }
        // The first lines of the body are the test's own, like those above it.
        let (first, next) = (block.from, block.next);
        let opener = self.blocks[start].opener;
        if first == start + 1 || opener < start + SIGNATURE && first == opener + 1 {
            return true;
        }
        // The rows of a table stand before the body.
        let next = match tag.row < opener {
            true => (next..end)
                .find(|r| !matches!(self.row(*r), Row::Blank | Row::Comment))
                .unwrap_or(next),
            false => next,
        };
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
        let mut on_row: BTreeMap<usize, usize> = BTreeMap::new();
        for t in tests.iter() {
            *on_row.entry(t.line).or_default() += 1;
        }
        for t in tests.iter_mut() {
            let ids = self.above(t.line.saturating_sub(1));
            let given = share(on_row[&t.line]);
            super::scope::tag(t, ids.iter().take(given).cloned());
        }
        let mut inside: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        let mut open: Vec<usize> = Vec::new();
        let mut next = 0;
        for tag in &self.tags {
            let line = tag.row + 1;
            while let Some(&i) = order.get(next).filter(|&&i| tests[i].line <= line) {
                open.push(i);
                next += 1;
            }
            open.retain(|&i| tests[i].end_line >= line);
            // One that has its share of the row is asked no more.
            open.retain(|&i| {
                let (start, end) = (tests[i].line - 1, tests[i].end_line - 1);
                if self.binds_inside(tag, start, end) {
                    let ids = inside.entry(i).or_default();
                    let given = share(on_row[&tests[i].line]).saturating_sub(ids.len());
                    ids.extend(tag.ids.iter().take(given).cloned());
                    return given > tag.ids.len();
                }
                true
            });
        }
        for (i, ids) in inside {
            super::scope::tag(&mut tests[i], ids);
        }
    }

    /// The tags in the bodies of `tests`: the test, the row of the statement
    /// each is about, and the requirements that the test has from no tag
    /// above it.
    pub(super) fn statements_inside(&self, tests: &[TestCase]) -> Vec<(usize, usize, Vec<String>)> {
        let mut order: Vec<usize> = (0..tests.len()).collect();
        order.sort_by_key(|&i| tests[i].line);
        let mut above: BTreeMap<usize, Rc<[String]>> = BTreeMap::new();
        let mut out = Vec::new();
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
                if tag.row == start || !self.binds_inside(tag, start, end) {
                    continue;
                }
                let whole = above.entry(i).or_insert_with(|| self.above(start));
                let ids = tag.ids.iter().filter(|id| !whole.contains(id));
                let ids: Vec<String> = ids.cloned().collect();
                let row = match self.row(tag.row) {
                    Row::Comment if !tag.trailing => self.blocks[tag.row].next,
                    _ => tag.row,
                };
                if !ids.is_empty() {
                    out.push((i, row, ids));
                }
            }
        }
        out
    }

    /// The tags between the first attribute of a test, or its first line, and
    /// its body: the row each is about, and the requirements that the test
    /// has from no tag above them all. With the rows that were looked at.
    ///
    /// Where the first attribute gives a row (`is_case`), a tag above it can
    /// be about the test or about that row: it is among them, and so are those
    /// below it that name the same. See [`OnRow::or_test`].
    pub(super) fn on_rows(
        &self,
        test: &TestCase,
        is_case: impl Fn(usize) -> bool,
    ) -> (std::ops::RangeInclusive<usize>, Vec<OnRow>) {
        let start = test.line - 1;
        let mut first = start;
        if self.tags.is_empty() {
            return (first..=first, Vec::new());
        }
        let on = |row, ids, or_test| OnRow { row, ids, or_test };
        // All attributes above it are its own, however far.
        while let Some(above) = self.attribute_above(first) {
            first = match self.row(above) {
                Row::Attribute(from) => from.min(above),
                _ => above,
            };
        }
        // `@CsvSource({` opens no body.
        let opens = |row: usize| self.blocks.get(row).map_or(row, |b| b.opener);
        let mut end = opens(start);
        while end < test.end_line
            && self
                .lines
                .get(end)
                .is_some_and(|l| l.trim().starts_with('@'))
        {
            end = opens(end + 1);
        }
        let end = end.min(test.end_line);
        let from = self.tags.partition_point(|t| t.row < first);
        let here = self.tags[from..].iter().take_while(|t| t.row <= end);
        let above = self.above(first);
        let either = !above.is_empty() && is_case(first);
        let whole: &[String] = if either { &[] } else { &above };
        let mut tags: Vec<OnRow> = here
            .filter(|t| t.void.is_none())
            .map(|t| {
                let row = match self.row(t.row) {
                    Row::Comment if !t.trailing => self.blocks[t.row].next,
                    _ => t.row,
                };
                let is_new = |id: &&String| !whole.contains(id) || row == first && t.trailing;
                on(row, t.ids.iter().filter(is_new).cloned().collect(), false)
            })
            .filter(|t| !t.ids.is_empty())
            .collect();
        if either {
            // Behind the first row, a tag is about that row alone.
            let behind = |id: &&String| tags.iter().any(|t| t.row == first && t.ids.contains(id));
            let ids: Vec<String> = above.iter().filter(|id| !behind(id)).cloned().collect();
            if !ids.is_empty() {
                tags.push(on(first, ids, true));
            }
        }
        (first..=end, tags)
    }

    /// The tags that bind to no test, each judged on its own: a test that is
    /// left out is not made up for by another one of its requirement. A tag
    /// at the head of the file or directly over a suite, where a test of the
    /// file has the requirement, is none of them, and neither is one over an
    /// old copy of such a test.
    pub(super) fn loose(
        &self,
        root: Node<'_>,
        source: &str,
        tests: &[TestCase],
        meant: impl Fn(usize) -> bool,
    ) -> Vec<LooseTag> {
        if self.tags.is_empty() {
            return Vec::new();
        }
        let mut order: Vec<&TestCase> = tests.iter().collect();
        order.sort_by_key(|t| t.line);
        // Where the tests of a requirement begin, and the last row of all up
        // to that one.
        let mut by_id: BTreeMap<&str, Vec<(usize, usize)>> = BTreeMap::new();
        for t in &order {
            for id in &t.requirement_ids {
                let of = by_id.entry(id).or_default();
                let end = of.last().map_or(0, |l| l.1).max(t.end_line.max(t.line) - 1);
                of.push((t.line - 1, end));
            }
        }
        let begins = |id: &str, from: usize, to: usize| {
            by_id.get(id).is_some_and(|of| {
                let i = of.partition_point(|(start, _)| *start < from);
                of.get(i).is_some_and(|(start, _)| *start <= to)
            })
        };
        let within = |id: &str, row: usize| {
            by_id.get(id).is_some_and(|of| {
                let i = of.partition_point(|(start, _)| *start <= row);
                i > 0 && of[i - 1].1 >= row
            })
        };
        let test_in = |from: usize, to: usize| {
            let i = order.partition_point(|t| t.line - 1 < from);
            order.get(i).is_some_and(|t| t.line - 1 <= to)
        };
        // The next row that is code, and whether a test that is commented out
        // is on this row of a comment or below it.
        let mut below = vec![(usize::MAX, false); self.rows.len() + 1];
        for row in (0..self.rows.len()).rev() {
            let (code, dead) = below[row + 1];
            below[row] = match self.rows[row] {
                Row::Blank => (code, false),
                Row::Comment if self.doc.contains(&row) => (code, dead),
                Row::Comment => {
                    let b = &self.blocks[row];
                    (code, dead || b.dead || b.test.is_some())
                }
                Row::Attribute(_) => (code, false),
                Row::Code => (row, false),
            };
        }
        let ends: BTreeSet<usize> = tests.iter().map(|t| t.end_line.max(t.line) - 1).collect();
        let head = self.rows.iter().position(|r| *r == Row::Code);
        let (all, reach) = titled_calls(self.language, root, source, &self.lines);
        // The first one on each row.
        let mut calls: BTreeMap<usize, &Called> = BTreeMap::new();
        for c in &all {
            calls.entry(c.from).or_insert(c);
        }
        // The tests of each requirement, with the suite around each.
        let rows = order.iter().map(|t| t.line - 1);
        let mut names: BTreeSet<(&str, &str, Option<&str>)> = BTreeSet::new();
        let mut named: BTreeSet<(&str, &str)> = BTreeSet::new();
        for (t, suite) in order.iter().zip(suites_of(&calls, rows)) {
            for id in &t.requirement_ids {
                names.insert((id, &t.name, suite));
                named.insert((id, &t.name));
            }
        }
        let is_live = |id: &str, name: &str, suite: Option<&str>| match suite {
            None => named.contains(&(id, name)),
            Some(_) => names.contains(&(id, name, suite)) || names.contains(&(id, name, None)),
        };
        // Those around a tag, the innermost last.
        let (mut next_call, mut open) = (calls.values().peekable(), Vec::<&Called>::new());
        let mut out = Vec::new();
        let tags = self.tags.iter().filter(|t| t.void != Some(NOT_HERE));
        for t in tags.filter(|t| meant(t.row)) {
            while let Some(c) = next_call.next_if(|c| c.from <= t.row) {
                while open.pop_if(|o| o.end < c.from).is_some() {}
                open.push(*c);
            }
            while open.pop_if(|o| o.end < t.row).is_some() {}
            // Around the tag, and no test in it: `itIf(ci)("pays", () => {`.
            let around = open.last().filter(|c| !test_in(c.from, c.end));
            let alone = self.row(t.row) == Row::Comment && !t.trailing;
            let touched = if alone {
                self.blocks[t.row].next
            } else {
                t.row
            };
            // Among the rows that a decorator gives to the test below it.
            let inside = matches!(self.row(t.row), Row::Attribute(from) if from < t.row);
            let (code, dead) = below[t.row];
            // What is declared below begins with its attributes.
            let end = [touched, code].iter().filter_map(|r| reach.get(r)).max();
            let end = end.map_or(code, |end| code.max(*end));
            let suite = open.iter().rfind(|c| c.from < t.row);
            let suite = suite.map(|c| c.title.as_str());
            for id in t.ids.iter().filter(|id| !within(id, t.row)) {
                // Over something with tests in it, or above all of the file.
                let described = by_id.contains_key(id.as_str())
                    && (head.is_none_or(|head| t.row < head) || !inside && test_in(t.row, end));
                let over = match calls.get(&touched).or(around).copied() {
                    _ if dead && self.dead_name(t.row).is_some_and(|n| is_live(id, n, suite)) => {
                        continue;
                    }
                    _ if dead => Over::CommentedOut,
                    Some(c) if begins(id, touched, c.end) => continue,
                    Some(c) if !test_in(c.from, c.end) && !c.is_suite => Over::Call(c.of(&all)),
                    // What it calls or is given can declare tests.
                    Some(c) if c.is_suite || !begins(id, t.row, code) => {
                        Over::Suite(c.of(&all), c.from + 1, c.end + 1)
                    }
                    // Its attributes may stand on lines of their own, and be
                    // where it begins.
                    _ if begins(id, t.row, code) => continue,
                    _ if (alone || inside) && test_in(t.row, code) => Over::Apart,
                    // `}); // @req(X)`
                    _ if t.trailing && ends.contains(&t.row) => Over::Apart,
                    _ if described => continue,
                    _ => Over::Nothing,
                };
                out.push(LooseTag {
                    line: t.row + 1,
                    id: id.clone(),
                    over,
                });
            }
        }
        out.dedup();
        out
    }

    /// The name of the test that is commented out at the tag in `row`: `// it(
    /// "pays", …)`, `// def test_pays():`.
    fn dead_name(&self, row: usize) -> Option<&'s str> {
        let is_test = |r: &usize| self.blocks[*r].test.is_some();
        let b = &self.blocks[row];
        let near = (row..b.next).take(SIGNATURE).find(is_test);
        let at = near.or_else(|| {
            let above = (b.from..row).rev();
            above.take(SIGNATURE).find(is_test)
        })?;
        // Below its attributes.
        let rows = (at..b.next).take(4);
        let text = rows.filter_map(|r| self.said.get(&r).map(|l| l.trim()));
        let mut text = text.filter(|l| !l.starts_with(['@', '#', '[']));
        text.find_map(|line| {
            let quoted = line.find(['"', '\'', '`']).and_then(|i| {
                let rest = &line[i + 1..];
                rest.find(&line[i..=i]).map(|to| &rest[..to])
            });
            quoted.or_else(|| line.split_once('(')?.0.rsplit(' ').next())
        })
    }

    /// Whether the comment on `row` names more than any test must be given.
    fn crowded(&self, row: usize) -> bool {
        let (from, to) = match self.row(row) {
            Row::Comment => (self.blocks[row].from, self.blocks[row].next.max(row + 1)),
            _ => (row, row + 1),
        };
        let first = self.tags.partition_point(|t| t.row < from);
        self.tags[first..]
            .iter()
            .take_while(|t| t.row < to)
            .map(|t| t.ids.len())
            .scan(0, |sum, n| {
                *sum += n;
                Some(*sum)
            })
            .any(|named| named > AT_LEAST)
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
                        None if self.crowded(t.row) => CROWDED,
                        None if t.trailing => TRAILING,
                        None => TOUCHES_NOTHING,
                    },
                });
            }
        }
        out
    }
}

/// What prepares a test or stands in for something, is shared by tests, or
/// answers an event: a call of these is no test, whatever it is given.
fn is_no_test(name: &str) -> bool {
    matches!(
        name,
        "before"
            | "beforeall"
            | "beforeeach"
            | "after"
            | "afterall"
            | "aftereach"
            | "around"
            | "setup"
            | "suitesetup"
            | "teardown"
            | "suiteteardown"
            | "mock"
            | "domock"
            | "unstable_mockmodule"
            | "on"
            | "once"
            | "addeventlistener"
            | "shared_context"
            | "shared_examples"
            | "shared_examples_for"
            | "subject"
            | "subject!"
            | "let"
            | "let!"
    )
}

/// The title of the innermost call around each of these rows, which are in
/// order.
fn suites_of<'c>(
    calls: &BTreeMap<usize, &'c Called>,
    rows: impl Iterator<Item = usize>,
) -> Vec<Option<&'c str>> {
    let (mut next, mut open) = (calls.values().peekable(), Vec::<&Called>::new());
    let around = rows.map(|row| {
        while let Some(c) = next.next_if(|c| c.from < row) {
            while open.pop_if(|o| o.end < c.from).is_some() {}
            open.push(*c);
        }
        while open.pop_if(|o| o.end < row).is_some() {}
        open.last().map(|c| c.title.as_str())
    });
    around.collect()
}

/// Whether what is called can declare a test: not a suite, a route, or a step
/// of a framework. All else can, as only what is behind the call would tell: a
/// test that has its title is then not taken for one that nobody saw run.
fn can_declare(name: &str, last: &str, title: &str, taken: &BTreeSet<&str>) -> bool {
    let object = name.split_once('.').map(|(object, _)| object);
    let other = match last {
        "step" | "group" | "context" => match object {
            Some(of) => matches!(of, "test" | "it" | "t" | "allure" | "describe" | "suite"),
            None => !taken.contains(last),
        },
        "get" | "post" | "put" | "patch" | "delete" | "head" | "options" | "all" | "use"
        | "route" => title.starts_with('/') || title == "*" || title.contains("://"),
        "bench" | "benchmark" => true,
        _ => false,
    };
    const GLOBAL: &[&str] = &[
        "process", "console", "window", "document", "Cypress", "gulp", "grunt",
    ];
    let global = object.is_some_and(|o| GLOBAL.contains(&o));
    !(is_suite(last) || other || global)
}

/// Whether a word in small letters is one for a suite: `describeif`, and not
/// `suitetest`.
fn is_suite(last: &str) -> bool {
    let rest = |s: &&str| last.strip_prefix(*s);
    let rest = ["describe", "suite"].iter().find_map(rest);
    rest.is_some_and(|r| !r.contains("test"))
}

/// The `step`, `group` and `context` that a script takes from another file or
/// a package, unless that is a test framework, whose own they are.
fn taken_steps<'s>(root: Node<'_>, source: &'s str) -> BTreeSet<&'s str> {
    const KNOWN: &[&str] = &[
        "@playwright/test",
        "playwright/test",
        "allure-js-commons",
        "k6",
        "mocha",
        "node:test",
        "vitest",
    ];
    let mut out = BTreeSet::new();
    let mut w = root.walk();
    for n in root.named_children(&mut w) {
        let text = node_text(n, source);
        let is_import = n.kind() == "import_statement";
        let is_require = n.kind().ends_with("_declaration") && text.contains("require(");
        if !(is_import || is_require)
            || KNOWN
                .iter()
                .any(|k| text.contains(&format!("{k}'")) || text.contains(&format!("{k}\"")))
        {
            continue;
        }
        let words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
        out.extend(words.filter(|w| matches!(*w, "step" | "group" | "context")));
    }
    out
}

/// The calls that look like a test, `itIf(ci)("pays", () => …)`, `it_slow
/// "pays" do`, in the order of the source, and the last row of what begins on
/// each row.
fn titled_calls(
    language: Option<Language>,
    root: Node<'_>,
    source: &str,
    lines: &[&str],
) -> (Vec<Called>, BTreeMap<usize, usize>) {
    let script = matches!(
        language,
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx)
    );
    let mut out: Vec<Called> = Vec::new();
    let mut reach = BTreeMap::new();
    // Those around, and where each of them ends.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut statement = (0, 0);
    let indents: Vec<usize> = lines.iter().map(|l| indent(l)).collect();
    let taken = if script {
        taken_steps(root, source)
    } else {
        BTreeSet::new()
    };
    let text = |n: Node<'_>| node_text(n, source);
    preorder(root, |n, _| {
        let (at, end) = (n.start_position(), n.end_position().row);
        let first = indents.get(at.row) == Some(&at.column);
        // The list of what is in a class begins with its first member.
        let list = ["block", "body", "program", "module", "source", "list"];
        if first && n.id() != root.id() && !list.iter().any(|k| n.kind().contains(k)) {
            let to = reach.entry(at.row).or_insert(end);
            *to = end.max(*to);
        }
        if n.kind() == "expression_statement" {
            statement = (n.start_byte(), n.end_byte());
        }
        // `const p = later(…)`, `ci && later(…)`: a script starts them so.
        if !matches!(n.kind(), "call_expression" | "call") || !(first || script) {
            return Visit::Descend;
        }
        let of = n
            .child_by_field_name("function")
            .or(n.child_by_field_name("method"));
        let Some(called) = of.or_else(|| n.named_child(0)) else {
            return Visit::Descend;
        };
        let whose = n.child_by_field_name("receiver");
        let mut parts: Vec<Node<'_>> = Vec::new();
        let mut inner = vec![n];
        while let Some(p) = inner.pop() {
            let mut w = p.walk();
            for c in p
                .named_children(&mut w)
                .filter(|c| *c != called && Some(*c) != whose)
            {
                let kind = c.kind();
                match kind.contains("argument") || kind == "call_suffix" {
                    true => inner.push(c),
                    false => parts.push(c),
                }
            }
        }
        parts.sort_by_key(|p| p.start_byte());
        let runs = |p: &Node<'_>| {
            let kind = p.kind();
            let whole = ["function", "lambda", "block"];
            whole.iter().any(|k| kind.contains(k))
        };
        // `later("pays", check);`
        let by_name = script
            && matches!(parts[..], [_, f] if f.kind() == "identifier")
            && statement.0 <= n.start_byte()
            && (n.end_byte()..n.end_byte() + 2).contains(&statement.1);
        let name = text(called).trim();
        let name = name.split(['(', '[']).next().unwrap_or(name);
        let last = name.rsplit('.').next().unwrap_or(name).to_lowercase();
        let known = script
            || called.kind().contains("identifier")
            || !name.contains('.')
            || is_test_call(name);
        let title = parts.first().filter(|p| p.kind().contains("string"));
        if let Some(title) = title.filter(|_| known && (by_name || parts.iter().any(runs)))
            && !is_no_test(&last)
        {
            let raw = || text(*title).trim_matches(['"', '\'', '`']).to_string();
            let title = super::subtests::literal(*title, source).unwrap_or_else(raw);
            while open.pop_if(|(end, _)| *end <= n.start_byte()).is_some() {}
            let up = open.last().map(|(_, i)| *i);
            open.push((n.end_byte(), out.len()));
            out.push(Called {
                from: at.row,
                end,
                up,
                is_test: can_declare(name, &last, &title, &taken),
                is_suite: script && is_suite(&last),
                // The rows of an `.each` stay: they are in the titles.
                wrapper: (!is_known(name)).then(|| {
                    let all = text(called);
                    let own = all.find(".each(").or(all.find(".each`"));
                    let len = own.unwrap_or(all.len());
                    (called.start_byte(), called.start_byte() + len)
                }),
                title,
            });
        }
        Visit::Descend
    });
    (out, reach)
}

/// The files that write one of these titles.
fn that_write<'f>(files: &'f [ScannedFile], titles: &BTreeSet<&str>) -> Vec<&'f ScannedFile> {
    // To look for each of many titles takes longer than to read the file.
    let many = titles.len() > 50;
    let quotes = |t: &str| t.contains(['\'', '"', '`', '\\', '\n', '\t']);
    let is_in = |f: &ScannedFile, t: &str| f.source.contains(t) || quotes(t);
    let written = |f: &&ScannedFile| many || titles.iter().any(|t| is_in(f, t));
    files.iter().filter(written).collect()
}

/// Whether a runner of tests has this word itself: `test.describe`.
fn is_known(name: &str) -> bool {
    let first = name.split('.').next().unwrap_or(name);
    let words = [
        "describe",
        "xdescribe",
        "fdescribe",
        "suite",
        "context",
        "feature",
        "it",
        "test",
        "specify",
        "t",
        "RSpec",
    ];
    words.contains(&first)
}

/// The tests, those in the files that write one of these titles with all calls
/// around them as suites, whatever is called there: `describeIf(ci)("x", …)`.
/// And those files as if it were `describe`, by their paths.
pub(crate) fn with_all_suites(
    files: &[ScannedFile],
    tests: &[TestCase],
    titles: &BTreeSet<&str>,
) -> (Vec<TestCase>, BTreeMap<String, String>) {
    let mut out = tests.to_vec();
    let mut texts = BTreeMap::new();
    let mut by_file: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, t) in tests.iter().enumerate() {
        by_file.entry(&t.file).or_default().push(i);
    }
    let open = that_write(files, titles);
    let jobs = super::default_analysis_options().jobs;
    let of = super::par_map(&open, jobs, |f| {
        let of_file = by_file.get(&*f.rel_path).cloned().unwrap_or_default();
        let tree = super::parse_guarded(f.language, &f.source).ok()?;
        let lines: Vec<&str> = f.source.lines().collect();
        let (calls, _) = titled_calls(Some(f.language), tree.root_node(), &f.source, &lines);
        // A suite can be filled by a function: no test is seen in it.
        let suites = calls.iter().filter(|c| c.is_suite);
        let mut wrappers: BTreeSet<_> = suites.filter_map(|c| c.wrapper).collect();
        let calls: BTreeMap<usize, &Called> = calls.iter().map(|c| (c.from, c)).collect();
        let mut in_order = of_file;
        in_order.sort_by_key(|i| tests[*i].line);
        let (mut next, mut around) = (calls.values().peekable(), Vec::<&Called>::new());
        let placed = in_order.into_iter().map(|i| {
            let row = tests[i].line.saturating_sub(1);
            while let Some(c) = next.next_if(|c| c.from < row) {
                while around.pop_if(|o| o.end < c.from).is_some() {}
                around.push(*c);
            }
            while around.pop_if(|o| o.end < row).is_some() {}
            // The suites that are known stay in their places.
            let mut known = tests[i].scope.iter().peekable();
            let mut all: Vec<String> = Vec::new();
            for c in around.iter().take(super::scope::MAX_AROUND) {
                if known.clone().any(|k| *k == c.title) {
                    while let Some(k) = known.next_if(|k| **k != c.title) {
                        all.push(k.clone());
                    }
                    known.next();
                }
                all.push(c.title.clone());
                wrappers.extend(c.wrapper);
            }
            all.extend(known.cloned());
            (i, all)
        });
        let placed: Vec<(usize, Vec<String>)> = placed.collect();
        let (mut text, mut at) = (String::new(), 0);
        for (from, to) in wrappers.into_iter().filter(|(from, to)| from < to) {
            // One that stands in another's: `outer(…)("a", …)`.
            if from >= at {
                text += &f.source[at..from];
                text += "describe";
                text.extend(f.source[from..to].matches('\n'));
                at = to;
            }
        }
        text += &f.source[at..];
        Some((f.rel_path.clone(), text, placed))
    });
    for (path, text, placed) in of.into_iter().flatten() {
        texts.insert(path, text);
        for (i, scope) in placed {
            out[i].scope = scope;
        }
    }
    (out, texts)
}

/// The calls of `files` that can declare a test of one of these titles and are
/// in no test and around none. Only files that write such a title are read again.
pub fn calls_titled(
    files: &[ScannedFile],
    tests: &[TestCase],
    titles: &BTreeSet<&str>,
) -> Vec<TitledCall> {
    let mut by_file: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
    for t in tests {
        by_file.entry(&t.file).or_default().push(t);
    }
    let open = that_write(files, titles);
    let jobs = super::default_analysis_options().jobs;
    let of = super::par_map(&open, jobs, |f| {
        let Ok(tree) = super::parse_guarded(f.language, &f.source) else {
            return Vec::new();
        };
        let lines: Vec<&str> = f.source.lines().collect();
        let (calls, _) = titled_calls(Some(f.language), tree.root_node(), &f.source, &lines);
        let meant = calls.iter();
        let meant = meant.filter(|c| c.is_test && titles.contains(&*c.title));
        let mut meant: Vec<&Called> = meant.collect();
        for t in by_file.get(&*f.rel_path).into_iter().flatten() {
            let (line, end) = (t.line - 1, t.end_line.max(t.line) - 1);
            meant.retain(|c| {
                let apart = !(line..=end).contains(&c.from) && !(c.from..=c.end).contains(&line);
                c.from == line || apart
            });
        }
        meant.into_iter().map(|c| c.of(&calls)).collect()
    });
    of.into_iter().flatten().collect()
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

/// What to say of the requirements that the change since `base` leaves with
/// fewer tagged tests: one is deleted, or lost its tag. The others may still
/// pass. `tests` are those there are now.
pub fn lost_tests_notes(
    root: &std::path::Path,
    config: &crate::config::CodeProofConfig,
    tests: &[TestCase],
    base: &str,
) -> anyhow::Result<Vec<String>> {
    let commit = crate::git::resolve_base(root, base)?;
    let excludes = super::build_exclude_globset(&config.project.exclude)?;
    let changed: BTreeSet<String> = crate::git_diff::changed_files(root, base)?
        .into_iter()
        .filter(|p| !excludes.is_match(p))
        .collect();
    let language = |p: &str| Language::from_path(std::path::Path::new(p));
    let paths = changed.iter().map(String::as_str);
    let asked: Vec<&str> = paths.filter(|p| language(p).is_some()).collect();
    let earlier = crate::earlier::Earlier::read(root, &commit, &asked)?;
    let read = |p: &&str| {
        let text = crate::earlier::read_text(&root.join(p), 4 << 20)?;
        super::analyze_source(p, language(p)?, &text).ok()
    };
    let before: Vec<TestCase> = crate::earlier::scope(Some(std::sync::Arc::new(earlier)), || {
        asked
            .iter()
            .filter_map(read)
            .flat_map(|a| a.tests)
            .collect()
    });
    // By the requirement: its tests in these files, before and now.
    let mut of: BTreeMap<&String, [BTreeSet<String>; 2]> = BTreeMap::new();
    let now = tests.iter().filter(|t| changed.contains(&t.file));
    for (at, t) in before.iter().map(|t| (0, t)).chain(now.map(|t| (1, t))) {
        for id in &t.requirement_ids {
            of.entry(id).or_default()[at].insert(format!("{} ({})", t.name, t.file));
        }
    }
    // One that the change retires as well needs none.
    let is_kept = |id: &String| {
        config.requirements.iter().any(|r| r.id == *id)
            || tests.iter().any(|t| t.requirement_ids.contains(id))
    };
    of.retain(|id, [was, now]| now.len() < was.len() && is_kept(id));
    let note = |(id, [was, now]): (&String, [BTreeSet<String>; 2])| {
        let gone: Vec<&str> = was.difference(&now).map(String::as_str).collect();
        format!(
            "this change leaves {id} with fewer tests: {} no longer {}. If {id} still needs what was checked there, restore it",
            gone.join(", "),
            if gone.len() == 1 { "counts" } else { "count" }
        )
    };
    Ok(of.into_iter().map(note).collect())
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
    let mut open: Option<Tag> = None;
    for (i, piece) in text.lines().enumerate() {
        let content = without_marker(piece, i == 0);
        let end = commented_out_from(content, hash);
        if let Some(tag) = open.take() {
            match go_on(tag, content) {
                Ok(whole) => out.extend(
                    whole
                        .filter(|t| t.void.is_none())
                        .into_iter()
                        .flat_map(|t| t.ids),
                ),
                Err(tag) => open = Some(tag),
            }
        }
        if let Some(at) = never_closed(content).filter(|at| *at < end)
            && !disclaims(around(content, at, 0).0, "")
        {
            open = Some(Tag {
                row: i,
                ids: ids_of(&content[at + "@req(".len()..]),
                trailing: false,
                void: None,
            });
        }
        for (at, len, ids) in tags_in(content) {
            let (before, after) = around(content, at, len);
            if at < end && !disclaims(before, after) {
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

/// Where the comment's own line shows that it was commented out: a tag from
/// there on is too. `// // @req(X)`, `// }) // @req(X)`. `hash`: `#` begins
/// a comment (elsewhere `// #12` is an issue).
fn commented_out_from(content: &str, hash: bool) -> usize {
    let b = content.as_bytes();
    let found = if hash {
        (1..b.len()).find(|&i| {
            b[i] == b'#'
                && b[i - 1].is_ascii_whitespace()
                && (b.get(i + 1).is_none_or(u8::is_ascii_whitespace)
                    || tag_begins(&content[i + 1..]))
        })
    } else {
        (0..b.len().saturating_sub(1)).find(|&i| {
            b[i] == b'/' && (b[i + 1] == b'*' || b[i + 1] == b'/' && (i == 0 || b[i - 1] != b':'))
        })
    };
    found.unwrap_or(usize::MAX)
}

fn tag_begins(text: &str) -> bool {
    let is = |w: &str| {
        text.get(..w.len())
            .is_some_and(|t| t.eq_ignore_ascii_case(w))
    };
    is("@req(") || is("req:")
}

/// The requirements between the parentheses of a tag.
fn ids_of(list: &str) -> Vec<String> {
    list.split(|c: char| c == ',' || c.is_whitespace())
        .map(|t| t.trim_matches(['"', '\'']))
        .filter(|t| is_req_id(t))
        .map(str::to_string)
        .collect()
}

/// Where a tag begins that its row does not close: `@req(AA-1,`.
fn never_closed(content: &str) -> Option<usize> {
    let from = content.rfind(')').map_or(0, |i| i + 1);
    let rest = content.as_bytes().get(from..)?;
    rest.windows(5)
        .position(|w| w.eq_ignore_ascii_case(b"@req("))
        .map(|i| from + i)
}

/// Whether a word is written as requirements are, and not as in a sentence.
fn reads_as_id(word: &str) -> bool {
    is_req_id(word)
        && (word.contains(|c: char| c.is_ascii_digit() || "-_./#:+".contains(c))
            || !word.contains(char::is_lowercase))
}

/// A tag that goes on in `content`, the row below: whole when it is closed
/// there, `Err` when it goes on again. What is no list of requirements ends
/// it.
fn go_on(mut tag: Tag, content: &str) -> Result<Option<Tag>, Tag> {
    let (list, after) = match content.split_once(')') {
        Some((list, after)) => (list, Some(after)),
        None => (content, None),
    };
    let more = ids_of(list);
    let words = list
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .count();
    if words != more.len() || !more.iter().all(|id| reads_as_id(id)) {
        return Ok(given_up(tag));
    }
    tag.ids.extend(more);
    match after {
        Some(after) => {
            if tag.void.is_none() && disclaims("", around(after, 0, 0).1) {
                tag.void = Some(NOT_HERE);
            }
            Ok((!tag.ids.is_empty()).then_some(tag))
        }
        None => Err(tag),
    }
}

/// A tag that is never closed names nothing, and says so: unless all it is
/// is a sentence about tags.
fn given_up(mut tag: Tag) -> Option<Tag> {
    tag.ids.retain(|id| reads_as_id(id));
    tag.void = Some(tag.void.unwrap_or(NOT_CLOSED));
    (!tag.ids.is_empty()).then_some(tag)
}

/// The words around the tag at `at`. A sentence is shorter than this.
fn around(content: &str, at: usize, len: usize) -> (&str, &str) {
    const NEAR: usize = 400;
    let mut from = at.saturating_sub(NEAR);
    while !content.is_char_boundary(from) {
        from += 1;
    }
    let mut to = (at + len + NEAR).min(content.len());
    while !content.is_char_boundary(to) {
        to -= 1;
    }
    (&content[from..at], &content[at + len..to])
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
    if let Some(names) = attributes(line) {
        return names;
    }
    // Kotest: `"refunds" {`, `"refunds".config(…) {`.
    if let Some((_, rest)) = quoted(line)
        && [" {", " - {", ".config("]
            .iter()
            .any(|p| rest.starts_with(p))
    {
        return true;
    }
    if calls_test(line) {
        return true;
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
        // `void Refunds() => Assert.Equal(…);`
        return called(rest) && rest.contains('(') && (opens || rest.contains(") =>"));
    }
    if let Some(rest) = code.strip_prefix("class ").or(code.strip_prefix("mod ")) {
        return called(rest)
            && (opens || rest.contains(" < ") || !rest.trim().contains(char::is_whitespace));
    }
    false
}

/// Whether an attribute's row names a test or a case of one: `#[test]`,
/// `@Test`, `[Trait("a", "b"), Fact]`, `#[case(5, -5)]`. `None`: no attribute.
fn attributes(line: &str) -> Option<bool> {
    let list = line
        .strip_prefix("#[")
        .or_else(|| line.strip_prefix('['))
        .or_else(|| line.strip_prefix('@'))?;
    let is_name = |name: &str| {
        let last = name.rsplit(['.', ':']).next().unwrap_or(name);
        matches!(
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
                | "TestCaseSource"
                | "DataTestMethod"
                | "DataRow"
                | "InlineData"
                | "MemberData"
                | "ClassData"
                | "CsvSource"
                | "ValueSource"
                | "MethodSource"
                | "EnumSource"
                | "case"
                | "rstest"
                | "test_case"
                | "quickcheck"
        )
    };
    let word = |s: &str| -> usize {
        s.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | ':')))
            .unwrap_or(s.len())
    };
    if is_name(&list[..word(list)]) {
        return Some(true);
    }
    if line.starts_with('@') {
        // `@Slow @Test void refund() {`
        return Some(
            line.split_whitespace()
                .any(|w| w.strip_prefix('@').is_some_and(|w| is_name(&w[..word(w)]))),
        );
    }
    let mut found = false;
    for (depth, _, item) in items(list) {
        let item = item.trim();
        found |= depth == 0 && is_name(&item[..word(item)]);
    }
    // `[5, -5],` is no attribute.
    (found || line.ends_with(']')).then_some(found)
}

/// The parts of `text` between commas, up to the bracket that closes it, or
/// inside its brackets: the depth, where a part begins, and what it says.
/// What stands in quotes is not read.
fn items(text: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut from = vec![0];
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (Some(_), '\\') => escaped = true,
            (Some(q), c) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(' | '[' | '{') => from.push(i + 1),
            (None, ')' | ']' | '}' | ',') => {
                let depth = from.len() - 1;
                out.push((depth, from[depth], &text[from[depth]..i]));
                if c == ',' {
                    from[depth] = i + 1;
                } else {
                    from.pop();
                    if from.is_empty() {
                        return out;
                    }
                }
            }
            _ => {}
        }
    }
    let depth = from.len() - 1;
    out.push((depth, from[depth], &text[from[depth]..]));
    out
}

/// `"refunds"` at the beginning of `text`, and what follows.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let q = text
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let end = 1 + text[1..].find(q)?;
    Some((&text[..=end], &text[end + 1..]))
}

/// A row of a table of cases: `{-5, -5},`, `("a", 5),`, `"5,-5",`,
/// `"refund": {5, -5},`. A sentence has words next to each other.
pub(super) fn is_row(line: &str) -> bool {
    let line = line.split(" //").next().unwrap_or(line);
    let Some(row) = line.trim_end().strip_suffix(',') else {
        return false;
    };
    let bracketed = row.starts_with(['{', '(', '[']) && row.ends_with(['}', ')', ']']);
    if row.starts_with('{') && bracketed {
        return true;
    }
    if !bracketed && !row.starts_with(['"', '\'', '`']) {
        return false;
    }
    let mut bare = String::new();
    let mut rest = row;
    while let Some(at) = rest.find(['"', '\'', '`']) {
        bare.push_str(&rest[..at]);
        // What is quoted is a value.
        bare.push('0');
        match quoted(&rest[at..]) {
            Some((_, after)) => rest = after,
            None => return false,
        }
    }
    bare.push_str(rest);
    let mut words = bare.split(' ').filter(|w| !w.is_empty()).peekable();
    while let Some(w) = words.next() {
        let next = words.peek().and_then(|n| n.chars().next());
        if w.ends_with(char::is_alphanumeric) && next.is_some_and(char::is_alphabetic) {
            return false;
        }
    }
    true
}

/// The names a test, or a group of tests, is declared with by a call.
const TEST_CALLS: &[&str] = &[
    "test",
    "it",
    "its",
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

fn is_test_call(name: &str) -> bool {
    let first = name.split('.').next().unwrap_or("");
    let last = name.rsplit('.').next().unwrap_or("");
    TEST_CALLS.contains(&first)
        || name.contains('.') && (last == "Run" || TEST_CALLS.contains(&last))
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.')
}

/// `test('…'`, `it.each([`, `t.Run("…"`, `describe Refund do`, `it { … }`,
/// also behind the head of a loop: `for (const n of […]) test(…`.
fn calls_test(line: &str) -> bool {
    let opens = line.contains('{')
        || line.ends_with(['(', ',', ')', ':', '='])
        || line.ends_with(" do")
        || line.ends_with('|');
    let at = |code: &str, first: bool| {
        let end = code.find(|c| !is_name_char(c)).unwrap_or(code.len());
        let (name, after) = code.split_at(end);
        if !is_test_call(name) {
            return false;
        }
        if let Some(args) = after.trim_start().strip_prefix(['(', '!'])
            && (first || after.starts_with('('))
        {
            let list = after.starts_with('(');
            let args = args.trim_start();
            return args.starts_with(['"', '\'', '`', '[', '{'])
                || args.is_empty()
                || line.ends_with('{')
                || list && args.contains(") {") && line.ends_with('}')
                // `test(name, body);`, not `test(s) of the refund`.
                || list && items(args).iter().any(|(d, from, _)| *d == 0 && *from > 0);
        }
        let rest = after.trim_start();
        let is_quoted = rest.starts_with(['"', '\'', '`']);
        // `test.each` with a table in a template.
        if name.contains('.') && after.starts_with('`') {
            return true;
        }
        // Ruby: `it "refunds" do`, `describe Refund do`, `it { … }`. `it's`
        // is a word.
        after.starts_with(' ')
            && (is_quoted && (opens || line.ends_with(['"', '\'']))
                || rest.starts_with(char::is_uppercase) && rest.ends_with(" do")
                || rest.starts_with('{') && line.ends_with('}'))
    };
    if at(line, true) {
        return true;
    }
    line.char_indices().any(|(i, c)| {
        matches!(c, ')' | '{' | '>' | '|' | ';' | '=') && {
            let rest = line[i + 1..].trim_start();
            rest.starts_with(char::is_alphabetic) && at(rest, false)
        }
    })
}

/// A test on one row, with nothing left open: `it { … }`, `test('a', b);`.
fn is_whole(line: &str) -> bool {
    line.ends_with(['}', ';', ','])
        || line.ends_with(')') && !line.ends_with("()") && calls_test(line)
}

/// `it name do`, which is a test if an `end` follows: `it will do` is a
/// sentence.
fn names_a_block(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let call = words.next().is_some_and(is_test_call);
    let rest: Vec<&str> = words.collect();
    call && rest.len() >= 2
        && (rest.ends_with(&["do"]) || line.ends_with('|') && rest.contains(&"do"))
}

/// A line that reads as code rather than as a sentence.
fn is_code(line: &str) -> bool {
    if line.is_empty() {
        return false;
    }
    if declares_test(line) || is_row(line) || is_closer(line) || line.ends_with([';', '{']) {
        return true;
    }
    // `pytest.param(5, -5),`
    let line = line.strip_suffix(',').unwrap_or(line);
    let call = line.split_once('(').is_some_and(|(callee, _)| {
        !callee.is_empty()
            && callee
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '!' | '?'))
            && !callee.ends_with('.')
    }) && line.ends_with(')');
    let operator = [" == ", " != ", " := ", " = ", " => ", " === ", " shouldBe "]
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
/// here. A test's comment says what the code does, in any words (`Returns 401
/// when the header is missing @req(X)`), so only three things count: a remark
/// that says nothing else (`Disabled: @req(X)`, `@req(X) not yet`), one whose
/// subject is a test or the requirement (`This does not cover @req(X)`,
/// `@req(X) is tested in refund_test.go`), and a word that needs the tag as
/// its object (`see @req(X)`, `except @req(X)`).
fn disclaims(before: &str, after: &str) -> bool {
    let ends = |text: &str, i: usize, c: char| {
        matches!(c, '.' | '!' | '?' | ';')
            && text[i + c.len_utf8()..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
    };
    let start = before
        .char_indices()
        .rfind(|(i, c)| ends(before, *i, *c))
        .map_or(0, |(i, _)| i + 1);
    let before = before[start..].trim();
    let end = after
        .char_indices()
        .find(|(i, c)| ends(after, *i, *c))
        .map_or(after.len(), |(i, _)| i);
    let mut after = after[..end].trim();
    // `Covers @req(X), but not @req(Y)`: the `not` is the other tag's.
    if let Some((next, _, _)) = tags_in(after).first()
        && let Some(cut) = after[..*next].rfind([',', '(', '–', '—'])
        && needs_object(&words(&after[cut..*next]))
    {
        after = &after[..cut];
    }
    if to_do(before) || to_do(after.trim_start_matches([':', '-', '–', '—', ',', '(', ' '])) {
        return true;
    }
    let (b, a) = (words(before), words(after));
    if says_only_that(&b, &a) || points_at(before) || needs_object(&b) {
        return true;
    }
    // `This test does not cover @req(X)`, `Not covered here: @req(X)`.
    let denied_before = denial(&b).is_some_and(|(no, covers)| {
        b[..no].iter().all(|w| is_filler(w) || is_test_word(w))
            || b[covers + 1..].iter().all(|w| is_filler(w))
    });
    // `@req(X) is not covered yet`, `@req(X) has no test`.
    let denied_after = denial(&a).is_some_and(|(no, _)| a[..no].iter().all(|w| is_filler(w)))
        || a.first().is_some_and(|w| is_copula(w))
            && a.iter()
                .take(3)
                .position(|w| is_no(w))
                .is_some_and(|no| a.get(no + 1).is_some_and(|w| checks(w)));
    denied_before
        || denied_after
        || wants_a_test(&b, &a)
        || state_of_a_test(&b)
        || state_of_a_test(&a)
        || used_to(&b)
        || is_elsewhere(after)
}

/// The words of a remark, in lower case.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '’' | '-' | '_')))
        .map(|w| w.trim_matches(['-', '\'']))
        .filter(|w| !w.is_empty())
        .map(|w| w.replace('’', "'").to_lowercase())
        .collect()
}

/// `TODO` anywhere, `todo:`, `todo(name):`.
fn to_do(text: &str) -> bool {
    const MARKS: &[&str] = &["TODO", "FIXME", "XXX", "TBD", "WIP", "HACK"];
    if text
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|w| MARKS.contains(&w))
    {
        return true;
    }
    let lower = text.trim_start_matches(['@', '-', ' ']).to_lowercase();
    ["todo", "fixme", "wip", "tbd"].iter().any(|m| {
        lower.strip_prefix(m).is_some_and(|r| {
            r.is_empty()
                || r.starts_with(':')
                || r.starts_with('(') && r.split_once(')').is_some_and(|(_, r)| r.starts_with(':'))
        })
    })
}

fn is_no(w: &str) -> bool {
    w.ends_with("n't") || matches!(w, "not" | "no" | "never" | "cannot" | "nothing" | "nor")
}

/// Words that say what became of a test, and of much else.
fn is_state(w: &str) -> bool {
    matches!(
        w,
        "missing"
            | "removed"
            | "deleted"
            | "dropped"
            | "gone"
            | "moved"
            | "pending"
            | "blocked"
            | "postponed"
            | "deferred"
            | "later"
            | "next"
            | "skip"
            | "skips"
            | "skipped"
            | "ignored"
            | "excluded"
            | "disable"
            | "disabled"
            | "commented"
            | "broken"
            | "flaky"
            | "obsolete"
            | "outdated"
            | "unfinished"
            | "incomplete"
            | "unimplemented"
            | "untested"
            | "uncovered"
            | "elsewhere"
            | "scope"
            | "todo"
            | "wip"
    )
}

fn is_copula(w: &str) -> bool {
    matches!(
        w,
        "is" | "are" | "was" | "were" | "been" | "be" | "being" | "has" | "have" | "had"
    ) || matches!(
        w,
        "isn't" | "aren't" | "wasn't" | "weren't" | "hasn't" | "haven't"
    )
}

/// Words that add nothing to a disclaimer.
fn is_filler(w: &str) -> bool {
    is_copula(w) && !is_no(w)
        || w.chars().any(|c| c.is_ascii_digit())
        || matches!(
            w,
            "a" | "an"
                | "the"
                | "this"
                | "that"
                | "these"
                | "those"
                | "here"
                | "there"
                | "it"
                | "its"
                | "we"
                | "i"
                | "you"
                | "do"
                | "does"
                | "did"
                | "of"
                | "for"
                | "to"
                | "in"
                | "on"
                | "by"
                | "at"
                | "from"
                | "out"
                | "and"
                | "or"
                | "but"
                | "also"
                | "still"
                | "now"
                | "yet"
                | "currently"
                | "temporarily"
                | "completely"
                | "entirely"
                | "again"
                | "today"
                | "already"
                | "so"
                | "far"
                | "only"
                | "any"
                | "some"
                | "longer"
                | "moment"
                | "time"
                | "note"
                | "see"
                | "issue"
                | "ticket"
                | "bug"
                | "req"
                | "requirement"
                | "requirements"
                | "rule"
                | "rules"
                | "please"
        )
}

/// `test`, `tested`, `covers`, `coverage`.
fn is_test_word(w: &str) -> bool {
    w.starts_with("cover")
        || matches!(
            w,
            "test"
                | "tests"
                | "tested"
                | "testing"
                | "testcase"
                | "spec"
                | "specs"
                | "suite"
                | "file"
                | "case"
                | "cases"
        )
}

/// What a test does with a requirement, and code with its input.
fn checks(w: &str) -> bool {
    is_test_word(w)
        || [
            "verif",
            "check",
            "exercis",
            "assert",
            "validat",
            "implement",
        ]
        .iter()
        .any(|s| w.starts_with(s))
}

/// Nothing but a denial: `Disabled: @req(X)`, `@req(X) not yet`.
fn says_only_that(b: &[String], a: &[String]) -> bool {
    let all = || b.iter().chain(a);
    all().any(|w| is_state(w) || is_no(w))
        && all().all(|w| is_state(w) || is_no(w) || is_filler(w) || checks(w))
        // `@req(X) disabled until the sandbox is back`
        || {
            let from = a.iter().take_while(|w| is_filler(w)).count();
            a.get(from).is_some_and(|w| is_state(w))
                && a.get(from + 1).is_some_and(|w| {
                    matches!(w.as_str(), "until" | "because" | "since" | "due" | "pending")
                })
        }
}

/// `See also @req(X)`, `(cf. @req(X))`, `Depends on @req(X)`: the clause
/// before the tag only leads to it.
fn points_at(before: &str) -> bool {
    const SPLITS: [char; 6] = ['(', ',', ':', ';', '–', '—'];
    let open = before.trim_end_matches([':', ' ']);
    let clause = open.rsplit(SPLITS).next().unwrap_or(open);
    if clause.contains(')') {
        return false;
    }
    let ws = words(clause);
    let points = |w: &str| {
        matches!(
            w,
            "see"
                | "cf"
                | "compare"
                | "unlike"
                | "related"
                | "formerly"
                | "previously"
                | "was"
                | "depends"
                | "blocks"
                | "replaces"
        )
    };
    let lead = ws.iter().any(|w| points(w))
        && ws.iter().all(|w| {
            points(w)
                || is_filler(w) && !w.contains(|c: char| c.is_ascii_digit())
                || is_test_word(w)
        });
    // `See the refund rules of @req(X)`
    let see = ws
        .first()
        .is_some_and(|w| matches!(w.as_str(), "see" | "cf"))
        && ws.last().is_some_and(|w| {
            matches!(
                w.as_str(),
                "of" | "in" | "for" | "to" | "the" | "and" | "also"
            )
        });
    lead || see
}

/// Words that say nothing without the tag behind them: `everything except`.
/// `is refused without @req(X)` cannot be a sentence of its own.
fn needs_object(b: &[String]) -> bool {
    let Some((last, rest)) = b.split_last() else {
        return false;
    };
    match last.as_str() {
        "except" | "excluding" | "without" | "lacks" | "unlike" | "than" | "skips" | "ignores"
        | "no" => true,
        // `whether it is paid or not @req(X)`
        "not" => rest.last().is_none_or(|w| w != "or"),
        _ => false,
    }
}

/// A `no` or `not` that is about a test, and the word that says so.
fn denial(ws: &[String]) -> Option<(usize, usize)> {
    ws.iter().enumerate().find_map(|(i, w)| {
        if matches!(w.as_str(), "untested" | "uncovered") {
            return Some((i, i));
        }
        if !is_no(w) {
            return None;
        }
        (i + 1..ws.len().min(i + 4))
            .find(|k| is_about_tests(ws, *k))
            .map(|k| (i, k))
    })
}

/// `test`, but not `test data` or `case numbers`.
fn is_about_tests(ws: &[String], at: usize) -> bool {
    let w = ws[at].as_str();
    if w.starts_with("cover") || w == "tested" {
        return true;
    }
    matches!(w, "test" | "tests" | "testing" | "spec" | "specs")
        && ws.get(at + 1).is_none_or(|n| is_filler(n) || is_state(n))
}

/// `Add a test for @req(X)`, `We still need a test for @req(X)`,
/// `@req(X) should be tested`.
fn wants_a_test(b: &[String], a: &[String]) -> bool {
    let test_after =
        |ws: &[String], i: usize| (i + 1..ws.len().min(i + 6)).find(|k| is_about_tests(ws, *k));
    let first = |ws: &[String]| ws.iter().position(|w| !is_filler(w));
    [b, a].iter().any(|ws| {
        first(ws).is_some_and(|i| {
            matches!(ws[i].as_str(), "add" | "write" | "restore") && test_after(ws, i).is_some()
        })
    }) || b.iter().enumerate().any(|(i, w)| {
        matches!(w.as_str(), "need" | "needs" | "missing" | "lacks")
            && test_after(b, i).is_some_and(|k| b[k + 1..].iter().all(|w| is_filler(w)))
    }) || first(a).is_some_and(|i| match a[i].as_str() {
        "need" | "needs" | "missing" | "lacks" => test_after(a, i).is_some(),
        "should" | "must" => a[i + 1..]
            .iter()
            .find(|w| !is_filler(w))
            .is_some_and(|w| w == "tested" || w == "covered"),
        _ => false,
    })
}

/// `the refund test is disabled`, `test missing`.
fn state_of_a_test(ws: &[String]) -> bool {
    ws.iter().enumerate().any(|(i, w)| {
        if !matches!(w.as_str(), "test" | "tests" | "spec" | "specs") {
            return false;
        }
        let rest = &ws[i + 1..];
        let filler = rest.iter().take_while(|w| is_filler(w)).count();
        rest.get(filler).is_some_and(|w| is_state(w))
            // `Test disabled accounts` is what the test does.
            && (filler > 0 && is_copula(&rest[0]) || rest.len() == filler + 1)
    })
}

/// `Used to cover @req(X)`.
fn used_to(b: &[String]) -> bool {
    b.windows(3)
        .any(|w| w[0] == "used" && w[1] == "to" && (w[2] == "test" || w[2] == "cover"))
}

/// `@req(X) is covered in refund_test.go`, `(moved to the e2e suite)`.
fn is_elsewhere(after: &str) -> bool {
    let a = words(after);
    let about = match a.first().map(String::as_str) {
        Some("is" | "are" | "was" | "were" | "has") => {
            a.iter().take(4).any(|w| checks(w) || w == "moved")
        }
        Some(w) => matches!(w, "lives" | "moved" | "tested" | "covered"),
        None => false,
    };
    let mut place = after
        .split_whitespace()
        .skip_while(|w| !matches!(*w, "in" | "to"))
        .skip(1)
        .take(4);
    let is_test = |w: &str| {
        let lower = w.to_lowercase();
        ["test", "spec", "suite", "e2e"]
            .iter()
            .any(|t| lower.contains(t))
            || w.trim_end_matches(['.', ')', ','])
                .contains(['_', '/', '.'])
    };
    about && (a.iter().any(|w| w == "elsewhere") || place.any(is_test))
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
            let ids = ids_of(&text[from..from + len]);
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
