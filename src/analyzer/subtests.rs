//! Which subtests a tag in the body of a test is about.
//!
//! One test function can run several subtests (`t.Run`, `t.test`, `subTest`,
//! `dynamicTest`), and a tag on one of them is not about the others: that the
//! test passed does not say that this one ran. The names are read here, as
//! far as the source writes them; [`crate::observed_match`] looks for them in
//! the results.

use super::inert::{Span, callee, named};
use super::reading::Reading;
use super::subtest_bodies::{Body, Expr, read as read_expr};
use super::subtest_checks::{self as checks, Code, Helpers};
use super::subtest_held::Held;
use super::subtest_judge::{Judge, Known, Lookup, MOST_CALLS, MOST_OF_FILE, Of};
use super::tags::Tags;
use super::{Again, ScannedFile, node_text};
use crate::language::Language;
use crate::model::TestCase;
use crate::walk::{Visit, preorder};
use regex::Regex;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use tree_sitter::Node;

use super::subtest_handed::Starters;

pub(crate) use super::subtest_handed::Handed;

/// A requirement that a tag in the body of a test gives to its subtests.
#[derive(Debug, Clone)]
pub(crate) struct Focus {
    /// The test, by its place in the list.
    pub test: usize,
    pub id: String,
    /// The subtests that the tag can be about: one of them has to have run.
    pub of: Arc<[Subtest]>,
    /// What the table row says that the tag stands on.
    pub row: Row,
    /// The names of all the subtests of the test that the source writes.
    pub written: Arc<Vec<Path>>,
}

/// The name of a subtest below those of the subtests around it, `None` where
/// that is computed.
pub(crate) type Path = Vec<Option<String>>;

/// What the row of a table says of the name of its subtest.
#[derive(Debug, Clone, Default)]
pub(crate) enum Row {
    /// It is this one.
    Named(Arc<str>),
    /// A subtest with one of these names is the row's: no other row has the
    /// string, and no other table of the test gives names. That there is
    /// none says nothing.
    Has(Arc<[String]>),
    /// The test runs its rows itself, and has no subtests.
    Case(Arc<super::table_rows::Case>),
    /// The tag is on a fuzz target of Go's, on this line, which checks nothing
    /// without an input; and whether it surely has one.
    Inputs(usize, bool),
    /// The tag is on a line that leaves it to a function to start the subtest.
    Handed(Arc<Handed>),
    #[default]
    Unknown,
}

#[derive(Debug, Clone)]
pub(crate) struct Subtest {
    pub line: usize,
    pub path: Path,
    /// Its place among the subtests that the test returns, when each is
    /// written once: JUnit reports `payments()[2]`.
    pub nth: Option<usize>,
    pub checks: Checks,
    /// The same without its own subtests, when it has some.
    pub outside: Option<Checks>,
    /// The source can skip it when it runs.
    pub may_skip: bool,
}

/// Whether something that a subtest runs can fail it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Checks {
    /// A check was found.
    Found,
    /// Nothing can, for certain.
    Nothing,
    /// It is not known, and the report says why.
    Unknown(Unread),
}

/// What of a subtest was not followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unread {
    /// The function that it runs.
    Body,
    /// This, in it or in what it calls.
    Within(String),
    /// This assertion, in this file, which is no test code by its path: a
    /// helper of the tests, or what they test and only checks its input.
    Beside(String, String),
    /// It runs more than is looked at: more than so many functions or calls.
    TooMuch(String),
}

/// How a subtest gets its name where it is not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Named<'s> {
    /// `c.name`, `c["name"]`
    Field(&'s str),
    /// `name`
    Variable(&'s str),
}

/// The same with the text around it: `"pay: " + c.name`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct By<'s> {
    named: Named<'s>,
    before: String,
    after: String,
}

/// A subtest as the syntax gives it.
struct Found<'s> {
    row: usize,
    /// The rows and bytes of the whole call or block.
    end_row: usize,
    span: Span,
    name: Option<String>,
    by: Option<By<'s>>,
    body: Body<'s>,
    /// The one around it, by its place in the list.
    parent: Option<usize>,
}

/// A tag, before it is known what its subtests check.
struct Mark {
    test: usize,
    /// The row of a table that it stands on.
    on: Option<Span>,
    ids: Vec<String>,
    of: Vec<(usize, Subtest)>,
    row: Row,
    written: Arc<Vec<Path>>,
    /// The bytes of the test.
    span: Span,
}

/// A tag that may be about a subtest which another function starts.
struct HandedMark {
    test: usize,
    line: usize,
    ids: Vec<String>,
    written: Arc<Vec<Path>>,
    calls: super::subtest_handed::Calls,
}

/// The tags of a file, and what is needed to judge their subtests.
#[derive(Default)]
struct Marked<'s> {
    marks: Vec<Mark>,
    /// The tags on a line that calls something, and has no subtest itself.
    handed: Vec<HandedMark>,
    /// The bodies of the subtests of the file.
    bodies: Vec<Body<'s>>,
    file: FileCode<'s>,
}

/// What a file says of its subtests and of the calls in it.
#[derive(Default)]
pub(super) struct FileCode<'s> {
    pub code: Code<'s>,
    /// The bytes of each subtest, and of those in it.
    pub spans: Vec<(Span, Vec<Span>)>,
}

/// [`FileCode`] of a file that has no tag on a subtest.
pub(super) fn read_code(file: &ScannedFile) -> FileCode<'_> {
    let Ok(tree) = super::parse_guarded(file.language, &file.source) else {
        return FileCode::default();
    };
    let (subtests, _, code) = scan(
        file.language,
        tree.root_node(),
        &file.source,
        &BTreeSet::new(),
    );
    let spans = with_inner(&subtests);
    FileCode { code, spans }
}

/// The bytes of each subtest, and of those directly in it.
fn with_inner(subtests: &[Found<'_>]) -> Vec<(Span, Vec<Span>)> {
    let mut out: Vec<(Span, Vec<Span>)> = subtests.iter().map(|s| (s.span, Vec::new())).collect();
    for s in subtests {
        if let Some(p) = s.parent {
            out[p].1.push(s.span);
        }
    }
    out
}

/// The tags of `files` that are about subtests of `tests`. The files that
/// have some, and those that they call, are read once more, to see what they
/// check.
pub(crate) fn read(
    files: &[ScannedFile],
    tests: &[TestCase],
    again: &dyn Fn() -> Again,
) -> Vec<Focus> {
    let mut by_file: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, t) in tests.iter().enumerate() {
        if !t.requirement_ids.is_empty() && !t.skipped {
            by_file.entry(t.file.as_str()).or_default().push(i);
        }
    }
    let with_rows = |f: &&ScannedFile| by_file.contains_key(f.rel_path.as_str());
    let with_rows: Vec<&ScannedFile> = files.iter().filter(with_rows).collect();
    let jobs = super::default_analysis_options().jobs;
    let mut out: Vec<Focus> = super::par_map(&with_rows, jobs, |f| {
        super::table_rows::read(f, tests, &by_file[f.rel_path.as_str()])
    })
    .into_iter()
    .flatten()
    .collect();
    for f in files.iter().filter(|f| f.source.contains("testing.F")) {
        let of = by_file.get(f.rel_path.as_str()).into_iter().flatten();
        let targets = super::go::fuzz_targets(f);
        for &test in of {
            let line = tests[test].line;
            let Some(&seeded) = targets.get(&line) else {
                continue;
            };
            out.extend(tests[test].requirement_ids.iter().map(|id| Focus {
                test,
                id: id.clone(),
                of: Arc::new([]),
                row: Row::Inputs(line, seeded),
                written: Arc::default(),
            }));
        }
    }
    // The rows of `test.each` that may have functions, by their files.
    let mut rows: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in out.iter().enumerate() {
        if matches!(&f.row, Row::Case(case) if case.runs.is_some()) {
            rows.entry(tests[f.test].file.as_str()).or_default().push(i);
        }
    }
    // One of these can call a function of another that starts subtests.
    let mut with_some: Vec<Language> = Vec::new();
    for f in files {
        if !with_some.contains(&f.language) && starts_subtests(f.language, &f.source) {
            with_some.push(f.language);
        }
    }
    let related = super::subtest_handed::related;
    let open: Vec<(usize, &ScannedFile, &Vec<usize>)> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            with_some.iter().any(|l| related(*l, f.language))
                || rows.contains_key(f.rel_path.as_str())
        })
        .filter_map(|(i, f)| Some((i, f, by_file.get(f.rel_path.as_str())?)))
        .collect();
    let mut found = super::par_map(&open, jobs, |(_, f, of)| of_file(f, tests, of));
    out.extend(handed(files, &open, &mut found));
    let with: Vec<(usize, &ScannedFile)> = open
        .iter()
        .zip(&found)
        .filter(|((_, f, _), found)| {
            !found.marks.is_empty() || rows.contains_key(f.rel_path.as_str())
        })
        .map(|((i, f, _), _)| (*i, *f))
        .collect();
    if with.is_empty() {
        return out;
    }
    let again = again();
    let readings: Vec<OnceCell<Option<Reading>>> = files.iter().map(|_| OnceCell::new()).collect();
    let read = super::par_map(&with, jobs, |(_, f)| again.read(f));
    for ((i, _), read) in with.iter().zip(read) {
        let _ = readings[*i].set(read);
    }
    let codes: Vec<OnceCell<FileCode<'_>>> = files.iter().map(|_| OnceCell::new()).collect();
    let by_path: HashMap<&str, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.rel_path.as_str(), i))
        .collect();
    let mut marked = Vec::new();
    for ((i, f, _), found) in open.iter().zip(found) {
        if !found.marks.is_empty() {
            let _ = codes[*i].set(found.file);
        }
        marked.push((*i, *f, found.marks, found.bodies));
    }
    // What the files define is read when a function is first looked up.
    let index = again.packages.symbol_index();
    let languages: Vec<Language> = with.iter().map(|(_, f)| f.language).collect();
    let calls = OnceCell::new();
    let nearest = OnceCell::new();
    let definitions = OnceCell::new();
    let lookup = || Lookup {
        definitions: definitions.get_or_init(|| {
            let calls = calls.get_or_init(|| super::read_definitions(files, &languages, jobs));
            let nearest =
                nearest.get_or_init(|| super::as_nearest(calls, index, &Default::default()));
            crate::dataflow::nearest::Definitions::new(nearest, super::has_other_jvm(files))
        }),
    };
    let judge = Judge {
        files,
        codes: &codes,
        by_path,
        readings: &readings,
        read: &|file| again.read(file),
        index,
        asserts: RefCell::default(),
        handed: RefCell::default(),
        depth: Cell::new(0),
        by_row: Cell::new(false),
        lookup: &lookup,
        found: OnceCell::new(),
        share: Cell::new(MOST_CALLS),
        packages: OnceCell::new(),
        changed: RefCell::default(),
        lost: RefCell::default(),
        links: Default::default(),
    };
    let mut helpers: Vec<(Language, Helpers<'_>)> = Vec::new();
    for (i, f, marks, bodies) in &mut marked {
        let of_rows = rows.get(f.rel_path.as_str()).map_or(0, Vec::len);
        let of_marks = marks
            .iter()
            .flat_map(|m| m.of.iter().map(|(n, _)| (*n, m.on)));
        let all = of_rows + of_marks.collect::<HashSet<_>>().len();
        judge.share.set(MOST_CALLS.min(MOST_OF_FILE / all.max(1)));
        if !helpers.iter().any(|(l, _)| *l == f.language) {
            helpers.push((
                f.language,
                Helpers::new(f.language, files, &index.test_code),
            ));
        }
        let helpers = helpers.iter().find(|(l, _)| *l == f.language);
        // Where nothing is known, nothing is held against them.
        if let Some((_, helpers)) = helpers.filter(|_| judge.reading(*i).is_some()) {
            for &r in rows.get(f.rel_path.as_str()).into_iter().flatten() {
                let Row::Case(case) = &mut out[r].row else {
                    continue;
                };
                if let Some((span, row)) = case.runs {
                    let of = Of {
                        file: *i,
                        span,
                        inner: &[],
                        body: &Body::Here,
                        test: span,
                        row: Some(row),
                    };
                    Arc::make_mut(case).checks = judge.known(helpers, of).checks;
                }
            }
            let spans = &judge.code(*i).spans;
            // Several tags can be about one subtest.
            let mut known: HashMap<(usize, Option<Span>), Known> = HashMap::new();
            for m in marks.iter_mut() {
                for (n, s) in &mut m.of {
                    let (span, inner) = &spans[*n];
                    let is = known.entry((*n, m.on)).or_insert_with(|| {
                        judge.known(
                            helpers,
                            Of {
                                file: *i,
                                span: *span,
                                inner,
                                body: &bodies[*n],
                                test: m.span,
                                row: m.on,
                            },
                        )
                    });
                    s.checks = is.checks.clone();
                    s.outside = is.outside.clone();
                    s.may_skip |= is.may_skip;
                }
            }
        }
        for m in marks.drain(..) {
            let of: Arc<[Subtest]> = m.of.into_iter().map(|(_, s)| s).collect();
            out.extend(m.ids.into_iter().map(|id| Focus {
                test: m.test,
                id,
                of: of.clone(),
                row: m.row.clone(),
                written: m.written.clone(),
            }));
        }
    }
    out
}

/// The tags that are about a subtest which another function starts.
fn handed(
    files: &[ScannedFile],
    open: &[(usize, &ScannedFile, &Vec<usize>)],
    found: &mut [Marked<'_>],
) -> Vec<Focus> {
    let mut out = Vec::new();
    let mut starters: Vec<(Language, Starters)> = Vec::new();
    let of_language = |language: Language| -> BTreeSet<usize> {
        let own = open.iter().zip(&*found);
        own.filter(|((_, f, _), m)| f.language == language && !m.handed.is_empty())
            .map(|((i, ..), _)| *i)
            .collect()
    };
    for (_, f, _) in open {
        if !starters.iter().any(|(l, _)| *l == f.language) {
            let own = of_language(f.language);
            if !own.is_empty() {
                starters.push((f.language, Starters::read(files, f.language, &own)));
            }
        }
    }
    for ((i, f, _), marked) in open.iter().zip(found) {
        let Some((_, starters)) = starters.iter().find(|(l, _)| *l == f.language) else {
            continue;
        };
        for m in marked.handed.drain(..) {
            let Some(of) = starters.handed(files, *i, m.line, &m.calls) else {
                continue;
            };
            let row = Row::Handed(Arc::new(of));
            out.extend(m.ids.into_iter().map(|id| Focus {
                test: m.test,
                id,
                of: Arc::new([]),
                row: row.clone(),
                written: m.written.clone(),
            }));
        }
    }
    out
}

/// Whether a text can have subtests: a look at it, before it is parsed.
pub(super) fn starts_subtests(language: Language, source: &str) -> bool {
    let any = |words: &[&str]| words.iter().any(|w| source.contains(w));
    match language {
        Language::Go => any(&[".Run("]),
        Language::JavaScript | Language::TypeScript | Language::Tsx => any(&[".test("]),
        Language::Python => any(&[".subTest(", "subtests.test("]),
        Language::Java | Language::Kotlin => any(&["dynamicTest"]),
        _ => false,
    }
}

/// The subtests of one test: their places, and what several tags share.
struct OfTest {
    all: std::ops::Range<usize>,
    paths: Vec<Path>,
    written: Arc<Vec<Path>>,
    /// Each is written once: not in a loop, or in a stream that is mapped.
    once: bool,
}

/// The tags of one file.
fn of_file<'s>(file: &'s ScannedFile, tests: &[TestCase], of_tests: &[usize]) -> Marked<'s> {
    let source = file.source.as_str();
    let mut out = Marked::default();
    let Ok(tree) = super::parse_guarded(file.language, source) else {
        return out;
    };
    let root = tree.root_node();
    let tags = Tags::new(file.language, root, source);
    let own: Vec<TestCase> = of_tests.iter().map(|&i| tests[i].clone()).collect();
    let marks = tags.statements_inside(&own);
    if marks.is_empty() {
        return out;
    }
    let rows: BTreeSet<usize> = marks.iter().map(|(_, row, _)| *row).collect();
    let (subtests, nodes, code) = scan(file.language, root, source, &rows);
    out.file = FileCode {
        code,
        spans: with_inner(&subtests),
    };
    let lines: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let start_of = |row: usize| lines.get(row).copied().unwrap_or(source.len());
    let mut known: HashMap<usize, OfTest> = HashMap::new();
    let mut tables: HashMap<(usize, Option<usize>), Table> = HashMap::new();
    for (t, row, ids) in marks {
        let test = &own[t];
        let (first, last) = (test.line - 1, test.end_line.max(test.line) - 1);
        let mine = known
            .entry(t)
            .or_insert_with(|| of_test(&subtests, first, last));
        let node = nodes.get(&row).copied();
        if let Some(n) = node
            && let Some(whole) = function_around(n, first)
            && let Some(calls) = super::subtest_handed::calls(
                file.language,
                n,
                table_around(n, source),
                whole,
                source,
            )
        {
            out.handed.push(HandedMark {
                test: of_tests[t],
                line: row + 1,
                ids: ids.clone(),
                written: mine.written.clone(),
                calls,
            });
        }
        if mine.all.is_empty() {
            continue;
        }
        let at = Asked {
            subtests: &subtests,
            all: mine.all.clone(),
            code: &out.file.code,
            source,
        };
        let Some((chosen, row, on)) = at.about(row, node, &mut tables) else {
            continue;
        };
        let of = chosen.iter().map(|&i| {
            let s = &subtests[i];
            let subtest = Subtest {
                line: s.row + 1,
                path: mine.paths[i - mine.all.start].clone(),
                nth: mine.once.then(|| i - mine.all.start),
                checks: Checks::Unknown(Unread::Body),
                outside: None,
                may_skip: can_skip(&source[s.span.0..s.span.1]),
            };
            (i, subtest)
        });
        out.marks.push(Mark {
            test: of_tests[t],
            on,
            ids,
            of: of.collect(),
            row,
            written: mine.written.clone(),
            span: (start_of(first), start_of(last + 1)),
        });
    }
    out.bodies = subtests.into_iter().map(|s| s.body).collect();
    out
}

/// What holds `n` and starts on `row`, or below it: its test.
fn function_around(n: Node<'_>, row: usize) -> Option<Node<'_>> {
    let mut at = n;
    while let Some(p) = at.parent().filter(|p| p.start_position().row >= row) {
        at = p;
    }
    (at.id() != n.id()).then_some(at)
}

fn of_test(subtests: &[Found<'_>], first: usize, last: usize) -> OfTest {
    let from = subtests.partition_point(|s| s.row < first);
    let to = subtests.partition_point(|s| s.row <= last);
    let all = from..to.max(from);
    let mut paths: Vec<Path> = Vec::with_capacity(all.len());
    for i in all.clone() {
        let above = subtests[i].parent.filter(|p| all.contains(p));
        let mut path = above.map_or_else(Vec::new, |p| paths[p - from].clone());
        path.push(subtests[i].name.clone());
        paths.push(path);
    }
    let named = |p: &&Path| p.iter().all(Option::is_some);
    OfTest {
        once: paths.iter().all(|p| p.len() == 1 && p[0].is_some()),
        written: Arc::new(paths.iter().filter(named).cloned().collect()),
        all,
        paths,
    }
}

/// The subtests that are made from a table, and how often each string is in
/// it: none when others of the test have a computed name too.
struct Table {
    made: Vec<usize>,
    strings: HashMap<String, usize>,
}

/// What a tag of one test can be about.
struct Asked<'a, 's> {
    subtests: &'a [Found<'s>],
    all: std::ops::Range<usize>,
    code: &'a Code<'s>,
    source: &'s str,
}

impl Asked<'_, '_> {
    /// Which of the subtests a tag is about whose statement is on `row`, and
    /// what the table row says that it is, with where that stands. `None` for
    /// the whole test.
    fn about(
        &self,
        row: usize,
        node: Option<Node<'_>>,
        tables: &mut HashMap<(usize, Option<usize>), Table>,
    ) -> Option<(Vec<usize>, Row, Option<Span>)> {
        let subtests = self.subtests;
        let place = |at: usize| at.clamp(self.all.start, self.all.end);
        // The one it stands on, or in.
        let before = place(subtests.partition_point(|s| s.row <= row));
        let mut around = before.checked_sub(1).filter(|i| self.all.contains(i));
        while let Some(i) = around.filter(|&i| subtests[i].end_row < row) {
            around = subtests[i].parent.filter(|p| self.all.contains(p));
        }
        let within = |i: &usize| around.is_none() || subtests[*i].parent == around;
        let on = place(subtests.partition_point(|s| s.row < row))..before;
        if !on.is_empty() {
            // The outermost: `t.Run("a", …)` with others on its line.
            let first = subtests[on.start].parent;
            let on = on.filter(|&i| subtests[i].parent == first);
            return Some((on.collect(), Row::Unknown, None));
        }
        // A statement that runs some: a loop, a block.
        if let Some(n) = node {
            let (from, to) = (n.start_byte(), n.end_byte());
            let held = place(subtests.partition_point(|s| s.span.0 < from))
                ..place(subtests.partition_point(|s| s.span.0 < to));
            let held: Vec<usize> = held.filter(within).collect();
            if !held.is_empty() {
                return Some((held, Row::Unknown, None));
            }
            // A row of the table that they are made from.
            if let Some(table) = table_around(n, self.source) {
                let Table { made, strings } = tables
                    .entry((table.id(), around))
                    .or_insert_with(|| self.made_from(table, n, &within));
                if !made.is_empty() {
                    let by = subtests[made[0]].by.as_ref();
                    let same = made.iter().all(|&i| subtests[i].by.as_ref() == by);
                    let at = subtests[made[0]].span.0;
                    let name = by.filter(|_| same).and_then(|by| {
                        let code = self.code;
                        let name = code.name_in_row(n, table, by.named, at, self.source)?;
                        Some(format!("{}{name}{}", by.before, by.after).into())
                    });
                    // Another string of the row can be that of any subtest.
                    let has = || {
                        let mut all = strings_in(n, self.source);
                        all.retain(|s| strings.get(s) == Some(&1));
                        Row::Has(all.into())
                    };
                    let name = name.map_or_else(has, Row::Named);
                    return Some((made.clone(), name, Some((from, to))));
                }
            }
        }
        around.map(|i| (vec![i], Row::Unknown, None))
    }

    /// The subtests with computed names that are made from `table`.
    fn made_from(&self, table: Node<'_>, row: Node<'_>, within: &dyn Fn(&usize) -> bool) -> Table {
        let named_by = table_name(table, self.source);
        let from_table = |i: &usize| {
            let s = &self.subtests[*i];
            s.name.is_none()
                && statement_around(row, s.span, self.source).is_some_and(|before| {
                    before.0 <= table.start_byte() && table.end_byte() <= s.span.0
                        || named_by.is_some_and(|v| {
                            // `t.test(cases[i].name, …)` names it itself.
                            let call = &self.source[s.span.0..s.span.1];
                            let body = ["=>", "func", "lambda"].iter().filter_map(|b| call.find(b));
                            let title = body.min().unwrap_or(call.len());
                            has_word(&self.source[before.0..before.1], v)
                                || has_word(&call[..title], v)
                        })
                })
        };
        let all = self.all.clone();
        let made: Vec<usize> = all.clone().filter(within).filter(from_table).collect();
        let mut strings: HashMap<String, usize> = HashMap::new();
        let computed = all.filter(|&i| self.subtests[i].name.is_none()).count();
        if !made.is_empty() && computed == made.len() {
            for s in strings_in(table, self.source) {
                *strings.entry(s).or_default() += 1;
            }
        }
        Table { made, strings }
    }
}

/// The subtests of a file in document order, what begins on each of `rows`
/// (the outermost node that is no block), and the calls of the file.
fn scan<'t, 's>(
    language: Language,
    root: Node<'t>,
    source: &'s str,
    rows: &BTreeSet<usize>,
) -> (Vec<Found<'s>>, BTreeMap<usize, Node<'t>>, Code<'s>) {
    let mut subtests: Vec<Found<'s>> = Vec::new();
    let mut nodes: BTreeMap<usize, Node<'t>> = BTreeMap::new();
    let mut code = Code::default();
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
        code.note(language, n, source);
        if let Some((title, body)) = subtest(language, n, source, &code) {
            while open
                .last()
                .is_some_and(|&i| subtests[i].span.1 <= n.start_byte())
            {
                open.pop();
            }
            let by = title.as_ref().err().cloned().flatten();
            subtests.push(Found {
                row,
                end_row: n.end_position().row,
                span: (n.start_byte(), n.end_byte()),
                name: title.ok(),
                by,
                body,
                parent: open.last().copied(),
            });
            open.push(subtests.len() - 1);
        }
        Visit::Descend
    });
    code.finish();
    code.note_aliases(language, root, source);
    code.held = Held::read(language, root, source, &code);
    (subtests, nodes, code)
}

/// The name of a subtest, or how it is computed.
type Title<'s> = Result<String, Option<By<'s>>>;

fn title<'s>(n: Node<'_>, source: &'s str) -> Title<'s> {
    literal(n, source).ok_or_else(|| {
        let (inner, before, after) = without_text(n, source);
        let named = named_by(inner, source)?;
        Some(By {
            named,
            before,
            after,
        })
    })
}

/// What stands between the texts of `"pay: " + c.name`, `` `pay: ${name}` ``
/// or `f"pay: {name}"`, and those.
fn without_text<'t>(n: Node<'t>, source: &str) -> (Node<'t>, String, String) {
    let (mut n, mut before, mut after) = (n, String::new(), String::new());
    for _ in 0..4 {
        let parts = named(n);
        match (n.kind(), &parts[..]) {
            ("binary_expression" | "binary_operator", [left, right])
                if source
                    .get(left.end_byte()..right.start_byte())
                    .map(str::trim)
                    == Some("+") =>
            {
                if let Some(text) = literal(*left, source) {
                    before.push_str(&text);
                    n = *right;
                } else if let Some(text) = literal(*right, source) {
                    after.insert_str(0, &text);
                    n = *left;
                } else {
                    break;
                }
            }
            ("template_string" | "string", _) => {
                let is_open =
                    |c: &&Node<'_>| matches!(c.kind(), "template_substitution" | "interpolation");
                let mut open = parts.iter().filter(is_open);
                let (Some(one), None) = (open.next(), open.next()) else {
                    break;
                };
                let text = node_text(n, source);
                let from = one.start_byte() - n.start_byte();
                let to = one.end_byte() - n.start_byte();
                let start = text[..from].trim_start_matches(|c: char| c.is_ascii_alphabetic());
                let quotes = ["\"\"\"", "'''", "\"", "'", "`"];
                let quote = quotes.into_iter().find(|q| start.starts_with(q));
                let inside = named(*one);
                let (Some(quote), [inner], false) = (quote, &inside[..], text.contains('\\'))
                else {
                    break;
                };
                before.push_str(&start[quote.len()..]);
                after.insert_str(0, text[to..].strip_suffix(quote).unwrap_or_default());
                n = *inner;
            }
            _ => break,
        }
    }
    (n, before, after)
}

/// The field or variable that `n` is.
fn named_by<'s>(n: Node<'_>, source: &'s str) -> Option<Named<'s>> {
    // `c.name`, not `c.of.name`.
    let plain = |n: &Node<'_>| n.named_child(0).is_some_and(|o| o.kind() == "identifier");
    let last = |field: &str| {
        let name = n.child_by_field_name(field).filter(|_| plain(&n))?;
        Some(super::inert::tail(name, source))
    };
    match n.kind() {
        "identifier" => Some(Named::Variable(super::inert::tail(n, source))),
        "selector_expression" => last("field").map(Named::Field),
        "member_expression" => last("property").map(Named::Field),
        "attribute" => last("attribute").map(Named::Field),
        "subscript" | "subscript_expression" | "index_expression" if plain(&n) => {
            let key = n
                .child_by_field_name("subscript")
                .or_else(|| n.child_by_field_name("index"))?;
            literal(key, source)?;
            let key = super::inert::tail(key, source);
            Some(Named::Field(key.trim_matches(['"', '\''])))
        }
        _ => None,
    }
}

/// Whether `n` runs a subtest: its name, and what it runs. Many
/// things have a method `Run` or `test`: only what is surely the handle of a
/// test, or is given a function that takes one, runs a subtest.
fn subtest<'s>(
    language: Language,
    n: Node<'_>,
    source: &'s str,
    code: &Code<'s>,
) -> Option<(Title<'s>, Body<'s>)> {
    if language == Language::Python {
        return python_subtest(n, source);
    }
    if !matches!(n.kind(), "call_expression" | "method_invocation") {
        return None;
    }
    let mut f = callee(n)?;
    // Kotlin's `dynamicTest("a") { … }` calls a call.
    let head = (language == Language::Kotlin && f.kind() == "call_expression").then_some(f);
    if let Some(call) = head {
        f = callee(call)?;
    }
    let called = if n.kind() == "method_invocation" {
        node_text(n.child_by_field_name("name")?, source)
    } else {
        super::inert::tail(f, source)
    };
    let (object, method) = called.rsplit_once('.').unwrap_or(("", called));
    let args = n.child_by_field_name("arguments").or_else(|| {
        named(head.unwrap_or(n)).into_iter().find(|c| {
            matches!(
                c.kind(),
                "value_arguments" | "call_suffix" | "annotated_lambda"
            )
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
    let body = |a: Node<'_>| match is_function(&a) {
        true => Body::Here,
        false => Body::Given(read_expr(language, a, source, 0)),
    };
    match language {
        Language::Go if method == "Run" && !object.is_empty() && given.len() == 2 => {
            let parameters = given[1].child_by_field_name("parameters").map(named);
            let handle = |p: &Node<'_>| checks::is_handle(*p, source);
            let of_test = code.handles.contains(object)
                || object.ends_with(".T()")
                || parameters.as_ref().is_some_and(|p| p.iter().any(handle));
            // `s.Run("a", func() {…})` of testify, and `s.Run("a", s.refund)`
            // in a method of that `s`.
            let of_suite = match parameters {
                Some(p) => code.suites.contains(object) && p.is_empty(),
                None => code.is_receiver(object, n.start_byte()),
            };
            (of_test || of_suite)
                .then(|| (title(given[0], source).map(|s| go_name(&s)), body(given[1])))
        }
        Language::JavaScript | Language::TypeScript | Language::Tsx
            if method == "test" && !object.is_empty() =>
        {
            let (first, last) = (*given.first()?, *given.last()?);
            let of_test = code.handles.contains(object);
            // `/a/.test(text)` takes no function.
            let here = given.iter().any(is_function);
            if !of_test && !(here && code.parameters.contains(object)) {
                return None;
            }
            // `t.test(refund)` has the name of the function.
            let title = match first.kind() {
                "identifier" if given.len() == 1 => Ok(node_text(first, source).to_string()),
                _ if given.len() == 1 && literal(first, source).is_none() => Err(None),
                _ if is_function(&first) => Err(None),
                _ => title(first, source),
            };
            let body = match (here, literal(last, source)) {
                (true, _) => Body::Here,
                // `t.test("refund")` runs nothing.
                (_, Some(_)) => Body::Given(Expr::Data),
                _ => body(last),
            };
            Some((title, body))
        }
        Language::Java if method == "dynamicTest" => {
            let last = given.last().filter(|_| given.len() > 1);
            Some((title(*given.first()?, source), body(*last?)))
        }
        Language::Kotlin if method == "dynamicTest" => {
            // The call of the name alone is no subtest: the whole is.
            if head.is_none() && args.kind() == "value_arguments" && given.len() < 2 {
                return None;
            }
            // `c.name` too, and the last of `displayName = c.name`.
            let mut first = args;
            loop {
                first = match first.kind() {
                    "call_suffix" | "value_arguments" => named(first).into_iter().next()?,
                    "value_argument" => named(first).pop()?,
                    "annotated_lambda" => return None,
                    _ => break,
                };
            }
            // `dynamicTest("a", ::refund)`; most have a block behind them.
            let handed = (head.is_none() && given.len() > 1)
                .then(|| given.last().and_then(|a| named(*a).pop()))
                .flatten();
            let body = handed.map_or(Body::Here, |a| match a.kind() {
                "callable_reference" | "identifier" | "simple_identifier" => body(a),
                // The grammar's `this::refund`.
                "navigation_expression" => body(a),
                _ => Body::Here,
            });
            Some((title(first, source), body))
        }
        _ => None,
    }
}

/// `with self.subTest("a"):`, `with subtests.test(msg="a", i=1):`.
fn python_subtest<'s>(n: Node<'_>, source: &'s str) -> Option<(Title<'s>, Body<'s>)> {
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
        Some(m) => title(m, source),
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
            .map(|all| all.join(", "))
            .ok_or(None),
    };
    // Where one ends that has a bracket too many, the output does not show.
    let name = name.and_then(|n| if balanced(&n) { Ok(n) } else { Err(None) });
    Some((
        name.map(|n| n.replace(['[', ']'], " ").trim().to_string()),
        Body::Here,
    ))
}

fn balanced(name: &str) -> bool {
    let mut depth = [0i32; 2];
    name.chars().all(|c| {
        match c {
            '[' => depth[0] += 1,
            ']' => depth[0] -= 1,
            '(' => depth[1] += 1,
            ')' => depth[1] -= 1,
            _ => {}
        }
        depth.iter().all(|d| *d >= 0)
    }) && depth == [0; 2]
}

/// `name=value` among the arguments of a call.
fn keyword<'t, 's>(a: &Node<'t>, source: &'s str) -> Option<(&'s str, Node<'t>)> {
    let key = a.child_by_field_name("name")?;
    Some((node_text(key, source), a.child_by_field_name("value")?))
}

/// The string that `n` is, when it is nothing else.
pub(super) fn literal(n: Node<'_>, source: &str) -> Option<String> {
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
    let bare = text.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    if text[..text.len() - bare.len()].contains(['b', 'B']) {
        // `b"…"` is written as `b'…'`.
        return None;
    }
    let text = bare;
    let quote = text.chars().next()?;
    let raw = quote == '`' && n.kind() == "raw_string_literal";
    // One quote, or three: `"say \"hi\""` ends in one of its own.
    let three = [quote; 3].iter().collect::<String>();
    let ends = if text.len() >= 6 && text.starts_with(&three) {
        &three[..]
    } else {
        &three[..quote.len_utf8()]
    };
    let text = text.strip_prefix(ends)?;
    let text = text.strip_suffix(ends).unwrap_or(text);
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

/// The name that Go gives a subtest: white space becomes `_`, and what does
/// not print is escaped.
pub(crate) fn go_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let code = u32::from(c);
        let hidden = c.is_control()
            || matches!(code, 0xAD | 0x61C | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
                | 0x2060..=0x206F | 0xE000..=0xF8FF | 0xFEFF | 0xFFF0..=0xFFFB | 0xE0000..=0x10FFFF);
        if c.is_whitespace() {
            out.push('_');
        } else if !hidden {
            out.push(c);
        } else {
            match c {
                '\u{7}' => out.push_str("\\a"),
                '\u{8}' => out.push_str("\\b"),
                _ if code < 0x80 => out.push_str(&format!("\\x{code:02x}")),
                _ if code > 0xFFFF => out.push_str(&format!("\\U{code:08x}")),
                _ => out.push_str(&format!("\\u{code:04x}")),
            }
        }
    }
    out
}

pub(super) fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let name = |c: char| c.is_alphanumeric() || c == '_';
        !text[..at].chars().next_back().is_some_and(name)
            && !text[at + word.len()..].chars().next().is_some_and(name)
    })
}

/// The table that a row is one of: the outermost list or map around it.
fn table_around<'t>(n: Node<'t>, source: &str) -> Option<Node<'t>> {
    let mut table = None;
    let mut at = n.parent();
    while let Some(p) = at {
        match p.kind() {
            "composite_literal" | "array" | "object" | "list" | "tuple" | "dictionary" | "set"
            | "array_initializer" | "collection_literal" => table = Some(p),
            "argument_list" | "value_arguments" if lists_what_it_is_given(p, source) => {
                table = Some(p);
            }
            k if k.contains("statement") || k.contains("block") => {
                break;
            }
            _ => {}
        }
        at = p.parent();
    }
    table
}

/// Java and Kotlin: whether these are the arguments of `List.of(…)`,
/// `listOf(…)` and the like.
fn lists_what_it_is_given(args: Node<'_>, source: &str) -> bool {
    let mut call = args.parent();
    if call.is_some_and(|c| c.kind() == "call_suffix") {
        call = call.and_then(|c| c.parent());
    }
    let name = call.and_then(|c| {
        c.child_by_field_name("name")
            .or_else(|| c.named_child(0).filter(|_| c.kind() == "call_expression"))
    });
    let known = [
        "of",
        "asList",
        "listOf",
        "arrayOf",
        "setOf",
        "sequenceOf",
        "ofEntries",
        "mapOf",
    ];
    name.is_some_and(|n| {
        known.contains(
            &super::inert::tail(n, source)
                .rsplit('.')
                .next()
                .unwrap_or(""),
        )
    })
}

/// The variable that holds a table.
pub(super) fn table_name<'s>(table: Node<'_>, source: &'s str) -> Option<&'s str> {
    let mut at = table.parent();
    while let Some(p) = at {
        // `List.of(…)` has a name of its own.
        let is_call = p.kind() == "method_invocation";
        let left = ["left", "name", "pattern"]
            .iter()
            .filter(|_| !is_call)
            .find_map(|f| p.child_by_field_name(f))
            .or_else(|| {
                // Kotlin: `val cases = listOf(…)`.
                let of = p
                    .named_child(0)
                    .filter(|_| p.kind() == "property_declaration");
                let mut all = of.into_iter().flat_map(|_| super::inert::named(p));
                all.find(|c| c.kind() == "variable_declaration")?
                    .named_child(0)
            })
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
pub(super) fn statement_around(near: Node<'_>, span: Span, source: &str) -> Option<Span> {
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
pub(super) fn can_skip(text: &str) -> bool {
    static SKIPS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bskip|\.skip|\bassum(e|ing)\w*\(|\bimportorskip\b|\btodo\b")
            .expect("a valid pattern")
    });
    SKIPS.is_match(text)
}
