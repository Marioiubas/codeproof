//! The tags that stand on a row of a test's table: `[InlineData(2, 4)]`,
//! `#[test_case(2 => 4)]`, `"2, 4"` in a `@CsvSource`.
//!
//! Such a tag is about its row alone. One above the first attribute, where
//! that gives a row, can be about the test as well, and asks for both: the
//! test, and that this row is not seen to be left out. What the results say of
//! the row, and of one that they do not name: see `observed_match::subtests`.

use super::ScannedFile;
use super::csharp::Mark;
use super::inert::Span;
use super::subtests::{Checks, Focus, Row, Unread};
use super::tags::{OnRow, Tags};
use crate::language::Language;
use crate::model::{TestCase, TestKind};
use crate::walk::{Visit, preorder};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::{Arc, LazyLock};
use tree_sitter::Node;

/// The row that a tag stands on.
#[derive(Debug, Clone)]
pub(crate) struct Case {
    pub line: usize,
    /// What it gives to the test, as [`words`]: none when that is not read, as
    /// with `[MemberData]`.
    pub words: Vec<String>,
    /// `Skip = "later"`, `=> ignore`: it never runs.
    pub skipped: bool,
    /// The tag is above something among the rows that is not read as one.
    pub unread: bool,
    /// The tag stands above all attributes of the test, and this row is the
    /// first: it may be about the test. Where it has to stand for that. Only
    /// what is seen of the row counts then.
    pub or_test: Option<&'static str>,
    /// The number of the row, where it is in the names of the results: that of
    /// rstest (`case_2`) and test_case (`test_case_2_part`).
    pub number: Option<usize>,
    pub table: Arc<Table>,
    /// JavaScript: the function that each row is given to, and the bytes of
    /// this one, where what the row has can be a function: `['full', () => …]`.
    pub runs: Option<(Span, Span)>,
    /// What is known of the checks of `runs` for this row.
    pub checks: Checks,
}

/// The rows of a table.
#[derive(Debug, Default)]
pub(crate) struct Table {
    /// The words of each that is marked as skipped, but not of those that some
    /// runners leave out.
    pub marked: Vec<Vec<String>>,
    /// A mark has a condition, is in a part that may not be compiled, or skips
    /// rows that are not in the source.
    pub unsure: bool,
    /// The words of each row, when all of them are compiled.
    pub known: HashSet<Vec<String>>,
    /// Each row that is written: its line and its words.
    pub rows: Vec<(usize, Vec<String>)>,
    /// Each of them has the number that its results have.
    pub by_number: bool,
    /// It has rows that are not in it: `[MemberData]`, `@MethodSource`,
    /// `...more`.
    pub elsewhere: bool,
    /// Its rows can be called by their number: `refunds %#`.
    pub numbered: bool,
}

/// A row as it is read, with how many marks it has.
struct Read {
    case: Case,
    marks: usize,
    unsure: bool,
    /// How many lines it has.
    height: usize,
    /// `[MemberData(nameof(Rows))]`: one attribute for rows that are written
    /// elsewhere, and no other on its line.
    elsewhere: bool,
    /// It has a function without an assertion: `"full" to { refund(5) }`.
    has_function: bool,
    /// Another one is on its line.
    shares: bool,
}

impl Read {
    /// A line among the rows that is not known to be one.
    fn unread(row: usize) -> Self {
        Self {
            case: Case {
                line: row + 1,
                words: Vec::new(),
                skipped: false,
                unread: true,
                or_test: None,
                number: None,
                table: Arc::default(),
                runs: None,
                checks: Checks::Found,
            },
            marks: 0,
            unsure: false,
            height: 1,
            elsewhere: false,
            has_function: false,
            shares: false,
        }
    }
}

/// What a tag stands above.
enum Below {
    Row(usize),
    Other(usize),
    /// What makes the test: `[Theory]`, its function, `@CsvSource`.
    Test,
}

/// An attribute that makes a test.
static MAKES: LazyLock<Regex> = LazyLock::new(|| {
    let name = r"(?i)(?:^#?\[|[,:.])\s*\w*(?:test|theory|fact|testmethod)(?:attribute)?\s*[(,\]]";
    Regex::new(name).expect("a pattern")
});

/// The next row below a tag, behind blank lines, comments, conditions and
/// attributes that give no values. An attribute like `[LoadTest]` is one of
/// these where the test is `made` above it, by `[Theory]`.
fn below_tag(language: Language, lines: &[&str], rows: RangeInclusive<usize>, made: bool) -> Below {
    let attributes = matches!(language, Language::CSharp | Language::Rust);
    let mut row = *rows.start();
    while row <= *rows.end() {
        let line = lines.get(row).map_or("", |l| l.trim());
        if case(language, lines, row).is_some() {
            return Below::Row(row);
        }
        row += if line.is_empty() || line.starts_with("//") {
            1
        } else if line.starts_with("/*") {
            let end = lines[row..].iter().position(|l| l.contains("*/"));
            end.unwrap_or(0) + 1
        } else if attributes && line.starts_with(['#', '[']) && (made || !MAKES.is_match(line)) {
            // An attribute goes on until its brackets are closed.
            1 + match line.contains('[') {
                true => code(lines, row).trim_end().matches('\n').count(),
                false => 0,
            }
        } else if attributes || line.starts_with('@') {
            return Below::Test;
        } else {
            return Below::Other(row);
        };
    }
    Below::Test
}

/// A character of code, or a text with its quotes.
pub(super) enum Piece {
    Code(char),
    Text(String),
}

/// What `code` consists of, without its comments. A text ends with its line,
/// but for C#'s `@"…"`.
pub(super) fn pieces(code: impl Iterator<Item = char>) -> impl Iterator<Item = Piece> {
    let mut code = code.peekable();
    let mut before = [' '; 2];
    std::iter::from_fn(move || {
        let c = code.next()?;
        let verbatim = before == ['@', '$'] || before[1] == '@';
        before = [before[1], c];
        match (c, code.peek()) {
            ('/', Some('/')) => {
                while code.next_if(|c| *c != '\n').is_some() {}
                Some(Piece::Code(' '))
            }
            ('/', Some('*')) => {
                code.next();
                while let Some(c) = code.next() {
                    if c == '*' && code.next_if_eq(&'/').is_some() {
                        break;
                    }
                }
                Some(Piece::Code(' '))
            }
            ('"' | '\'' | '`', _) => {
                let mut text = c.to_string();
                while let Some(d) = code.next_if(|d| verbatim || *d != '\n') {
                    text.push(d);
                    if d == c {
                        break;
                    }
                    if d == '\\' && !verbatim {
                        text.extend(code.next());
                    }
                }
                Some(Piece::Text(text))
            }
            _ => Some(Piece::Code(c)),
        }
    })
}

/// The code of the row that begins on `row`, to the end of the line on which
/// its brackets are closed.
fn code(lines: &[&str], row: usize) -> String {
    let lines = lines.iter().skip(row).take(LONGEST);
    let (mut out, mut depth) = (String::new(), 0_usize);
    for piece in pieces(lines.flat_map(|l| l.trim().chars().chain(['\n']))) {
        match piece {
            Piece::Text(text) => out.push_str(&text),
            Piece::Code(c) => {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth = depth.saturating_sub(1),
                    '\n' if depth == 0 => break,
                    _ => {}
                }
                out.push(c);
            }
        }
    }
    out
}

/// Whether a line of a table without attributes gives values alone, as its
/// last row does: `2` of a `@ValueSource`, `"2, 4"`, `[2, 4]`, `Kind.EUR`. The
/// name of a test comes with its function.
fn is_values(code: &str) -> bool {
    let code = code.trim().trim_end_matches(',').trim_end();
    let is_value = |c: char| c.is_alphanumeric() || "_\"'`)]}".contains(c);
    code.ends_with(is_value)
        && !["=>", "->", "function"].iter().any(|w| code.contains(w))
        && (code.starts_with(|c: char| c.is_ascii_digit() || "-\"'`([{".contains(c))
            || code
                .chars()
                .all(|c| c.is_alphanumeric() || "._".contains(c)))
}

/// The last part of each constant among `words`: `currency.eur` is reported as
/// `EUR`.
pub(crate) fn last_parts(words: &[String]) -> Vec<String> {
    let last = |w: &String| match w.rsplit_once('.') {
        Some((of, last)) if of.starts_with(char::is_alphabetic) => last.to_string(),
        _ => w.clone(),
    };
    words.iter().map(last).collect()
}

/// The values of a case as every runner writes them: without quotes, and
/// the names of the parameters (`n: 2`, `n=2`).
pub(crate) fn words(text: &str) -> Vec<String> {
    static LABEL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"([(,\[]\s*|^)[A-Za-z_]\w*\s*[:=]\s*").expect("a pattern"));
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:\B-)?[\p{L}\p{N}.]+").expect("a pattern"));
    let text = LABEL.replace_all(text, "$1");
    WORD.find_iter(&text)
        .map(|w| w.as_str().to_lowercase())
        .collect()
}

/// So many characters of a row, or of a loop, are looked at.
const LONGEST_ROW: usize = 2000;

/// The tags on rows of Go's that their own loop leaves out: `skip: true` in the
/// row, and `if c.skip { continue }` in each loop over the table. No result
/// says so of a loop that starts no subtests.
fn left_out(file: &ScannedFile, tests: &[TestCase], of: &[usize]) -> Vec<Focus> {
    let source = file.source.as_str();
    let mut out = Vec::new();
    if !source.contains("continue") {
        return out;
    }
    let Ok(tree) = super::parse_guarded(file.language, source) else {
        return out;
    };
    let own: Vec<TestCase> = of.iter().map(|&i| tests[i].clone()).collect();
    let marks = Tags::new(file.language, tree.root_node(), source).statements_inside(&own);
    let tagged: HashSet<usize> = marks.iter().map(|(_, row, _)| *row).collect();
    // What is looked for begins it.
    let text = |n: Node<'_>| -> String {
        let all = super::node_text(n, source).chars().take(LONGEST_ROW);
        all.filter(|c| !c.is_whitespace()).collect()
    };
    let mut rows: HashMap<usize, Node<'_>> = HashMap::new();
    // Each loop: where it begins, what it goes over, and `c.skip`.
    let mut loops: Vec<(usize, (usize, String), Option<String>)> = Vec::new();
    preorder(tree.root_node(), |n, _| {
        let row = n.start_position().row;
        if matches!(n.kind(), "literal_element" | "keyed_element") && tagged.contains(&row) {
            rows.entry(row).or_insert(n);
        }
        let is_loop = n.kind() == "for_statement";
        let clause = n.named_child(0).filter(|_| is_loop);
        if let Some(over) = clause.and_then(|c| c.child_by_field_name("right")) {
            let given = clause.and_then(|c| c.child_by_field_name("left"));
            let given = given.map(text).unwrap_or_default();
            let given = given.rsplit(',').next().unwrap_or("");
            let body = n.child_by_field_name("body").map(text).unwrap_or_default();
            let field = body.strip_prefix(&format!("{{if{given}."));
            let field = field.and_then(|f| f.split_once("{continue}"));
            loops.push((row, (over.id(), text(over)), field.map(|f| f.0.to_string())));
        }
        Visit::Descend
    });
    for (t, row, ids) in marks {
        let Some(at) = rows.get(&row) else { continue };
        let table = super::subtests::table_around(*at, source);
        let name = table.and_then(|t| super::subtests::table_name(t, source));
        let is_over = |(id, text): &(usize, String)| {
            Some(*id) == table.map(|t| t.id()) || Some(text.as_str()) == name
        };
        let first = loops.partition_point(|(at, ..)| *at < own[t].line);
        let mut over = (loops[first..].iter())
            .take_while(|(at, ..)| *at < own[t].end_line)
            .filter(|(_, over, _)| is_over(over))
            .peekable();
        let code = text(*at);
        let sets = |f: &str| {
            let is = |by: char| code.contains(&format!("{by}{f}:true"));
            is('{') || is(',')
        };
        if over.peek().is_none() || !over.all(|(_, _, f)| f.as_deref().is_some_and(sets)) {
            continue;
        }
        let mut case = Read::unread(row).case;
        (case.skipped, case.unread) = (true, false);
        let case = Arc::new(case);
        out.extend(ids.into_iter().map(|id| Focus {
            test: of[t],
            id,
            of: Arc::new([]),
            row: Row::Case(case.clone()),
            written: Arc::default(),
        }));
    }
    out
}

/// The tags on rows in `file`, for those of its tests that have a table.
pub(super) fn read(file: &ScannedFile, tests: &[TestCase], of: &[usize]) -> Vec<Focus> {
    let tables = |&&i: &&usize| tests[i].kind == TestKind::Parameterised;
    if file.language == Language::Go {
        return left_out(file, tests, of);
    }
    let mut out = Vec::new();
    if !of.iter().any(|i| tables(&i)) || file.language == Language::Python {
        return out;
    }
    let Ok(tree) = super::parse_guarded(file.language, &file.source) else {
        return out;
    };
    let tags = Tags::new(file.language, tree.root_node(), &file.source);
    let lines: Vec<&str> = file.source.lines().collect();
    let given_to = rows_given_to(file, tree.root_node());
    let of_functions = file.source.contains("dynamicTest");
    let starts: Vec<usize> = std::iter::once(0)
        .chain(file.source.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    // Java's `@CsvSource` gives a table, no row.
    let place = match file.language {
        Language::CSharp => Some(
            "above the attribute that makes the test (`[Test]`, `[Theory]`, `[TestMethod]`), or directly above the method",
        ),
        Language::Rust => Some("below the rows, directly above the function"),
        _ => None,
    };
    for &i in of.iter().filter(tables) {
        // Above `[Theory, InlineData(2, 4)]` it is above the test.
        let is_case = |row: usize| {
            place.is_some()
                && lines.get(row).is_some_and(|l| !MAKES.is_match(l.trim()))
                && case(file.language, &lines, row).is_some()
        };
        let (rows, tagged) = tags.on_rows(&tests[i], is_case);
        if tagged.is_empty() {
            continue;
        }
        let of_row = |row| Some((row, case(file.language, &lines, row)?));
        let is_maybe = |row: usize| {
            let parts = ["/*", "*/", "#if", "#el", "#endif", "cfg(", "cfg_attr("];
            let line = lines
                .get(row)
                .copied()
                .unwrap_or_default()
                .replace("# ", "#");
            parts.iter().any(|p| line.contains(p))
        };
        let mut cases: HashMap<usize, Read> = rows.clone().filter_map(of_row).collect();
        let maybe = rows.clone().any(is_maybe);
        let has = |marks: &[&str]| {
            let code = rows.clone().filter_map(|r| lines.get(r));
            let mut code = code.filter(|l| !l.trim_start().starts_with("//"));
            code.any(|l| marks.iter().any(|m| l.contains(m)))
        };
        let mut table = Table {
            unsure: maybe,
            elsewhere: has(ELSEWHERE),
            numbered: has(NUMBERS),
            // One that is not read, or that shares its line, would have one.
            by_number: file.language == Language::Rust
                && !has(&["/*", "cfg_attr("])
                && cases.values().all(|r| !r.shares),
            ..Table::default()
        };
        for r in cases.values() {
            table.unsure |= r.unsure;
            let words = &r.case.words;
            table.marked.extend((0..r.marks).map(|_| words.clone()));
            if !maybe && !words.is_empty() {
                table.known.extend([last_parts(words), words.clone()]);
            }
        }
        let mut numbers: HashMap<usize, usize> = HashMap::new();
        // A line of a row is none of its own.
        let mut below = 0;
        for row in rows.clone() {
            if let Some(read) = cases.get(&row).filter(|_| row >= below) {
                table.rows.push((read.case.line, read.case.words.clone()));
                below = row + read.height;
                if table.by_number {
                    numbers.insert(read.case.line, table.rows.len());
                }
            }
        }
        let table = Arc::new(table);
        let alone = cases.len() == 1;
        let last = cases.keys().copied().max().unwrap_or(0);
        let makes = |l: &str| l.starts_with(['#', '[']) && MAKES.is_match(l);
        let maker = rows
            .clone()
            .find(|r| lines.get(*r).is_some_and(|l| makes(l.trim())));
        for OnRow { row, ids, or_test } in tagged {
            let made = maker.is_some_and(|m| m < row);
            let read = match below_tag(file.language, &lines, row..=*rows.end(), made) {
                Below::Row(row) => cases.remove(&row).or_else(|| Some(of_row(row)?.1)),
                // Among the rows, and above one that is not read.
                Below::Other(row) if row < last => Some(Read::unread(row)),
                // About the whole test, as a tag above it.
                _ => None,
            };
            let Some(read) = read else {
                continue;
            };
            // Such a tag is about the whole test.
            if alone && read.elsewhere && !read.case.skipped {
                continue;
            }
            // The row that was found, not the comment or attribute at the tag.
            let row = read.case.line - 1;
            let to = given_to.get(&(tests[i].line - 1));
            let runs = to.filter(|_| !read.case.unread).map(|to| {
                let at = starts[row] + lines[row].len() - lines[row].trim_start().len();
                (*to, (at, starts[row] + lines[row].len()))
            });
            // Kotlin: `= listOf(…).map { (n, run) -> dynamicTest(n) { run() } }`.
            let checks = match read.has_function && of_functions {
                true => Checks::Unknown(Unread::Body),
                false => Checks::Found,
            };
            let case = Case {
                number: numbers.get(&read.case.line).copied(),
                table: table.clone(),
                runs,
                checks,
                or_test: place.filter(|_| or_test),
                ..read.case
            };
            let case = Arc::new(case);
            out.extend(ids.into_iter().map(|id| Focus {
                test: i,
                id,
                of: Arc::new([]),
                row: Row::Case(case.clone()),
                written: Arc::default(),
            }));
        }
    }
    out
}

/// JavaScript: the function that `test.each([…])("…", (row) => …)` gives its
/// rows to, by the row on which the call begins.
fn rows_given_to(file: &ScannedFile, root: Node<'_>) -> HashMap<usize, Span> {
    let mut out = HashMap::new();
    if !super::subtest_bodies::is_script(file.language) {
        return out;
    }
    preorder(root, |n, _| {
        if let Some((_, to)) = super::subtest_bodies::each_table(n, &file.source) {
            let row = n.start_position().row;
            out.entry(row).or_insert((to.start_byte(), to.end_byte()));
        }
        Visit::Descend
    });
    out
}

/// Where a table has rows from another place.
const ELSEWHERE: &[&str] = &[
    "MemberData",
    "ClassData",
    "TestCaseSource",
    "DynamicData",
    "MethodSource",
    "FieldSource",
    "EnumSource",
    "ArgumentsSource",
    "CsvFileSource",
    "...",
];

/// What a title has for the number of its row.
const NUMBERS: &[&str] = &["%#", "%$", "$#", "{index}"];

/// The most lines that one row has.
const LONGEST: usize = 40;

/// The row of a table that begins on `row`.
fn case(language: Language, lines: &[&str], row: usize) -> Option<Read> {
    static CSHARP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:InlineData|DataRow|TestCase|(MemberData|ClassData|TestCaseSource|DynamicData))(?:Attribute)?(?:<[^()]*>)?\s*[(,\]]").expect("a pattern")
    });
    static RUST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"#\[\s*(?:[\w:]*::)?(?:test_case|case)(?:::\w+)?\s*\(").expect("a pattern")
    });
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r",\s*[A-Z]\w*\s*=[^=>]").expect("a pattern"));
    static IGNORED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"=>\s*(?:ignore|inconclusive)\b").expect("a pattern"));
    static TEXT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""(?:[^"\\]|\\.)*""#).expect("a pattern"));
    let text = code(lines, row);
    let first = text.lines().next()?;
    let row = |words, skipped| Case {
        line: row + 1,
        words,
        skipped,
        unread: false,
        or_test: None,
        number: None,
        table: Arc::default(),
        runs: None,
        checks: Checks::Found,
    };
    let attribute = match language {
        Language::CSharp => &CSHARP,
        Language::Rust => &RUST,
        _ => {
            let is_call = ["Arguments.", "arguments(", "Arguments("]
                .iter()
                .any(|c| first.starts_with(c));
            let at = text.find('(').filter(|_| is_call).unwrap_or(0);
            return (is_call || super::tags::is_row(first) || is_values(&text)).then(|| Read {
                case: row(words(&text[at..]), false),
                marks: 0,
                unsure: false,
                height: text.matches('\n').count() + 1,
                elsewhere: false,
                has_function: ["{", "->", "::"].iter().any(|f| text.contains(f))
                    && !["assert", "should"].iter().any(|a| text.contains(a)),
                shares: false,
            });
        }
    };
    if !attribute.is_match(first) {
        return None;
    }
    // Where each begins and ends, and whether its rows are elsewhere.
    let starts: Vec<(usize, usize, bool)> = attribute
        .captures_iter(&text)
        .filter_map(|c| {
            let all = c.get(0)?;
            let elsewhere = language == Language::CSharp && c.get(1).is_some();
            Some((all.start(), all.end(), elsewhere))
        })
        .collect();
    let ends = starts.iter().skip(1).map(|s| s.0).chain([text.len()]);
    let (mut skipped, mut marks, mut unsure) = (true, 0, false);
    for (&(from, _, elsewhere), end) in starts.iter().zip(ends) {
        let a = &text[from..end];
        let mark = match language {
            Language::CSharp => super::csharp::mark(a),
            // Not in the name of the case, a text.
            _ if IGNORED.is_match(&TEXT.replace_all(a, "")) => Mark::Always,
            _ => Mark::No,
        };
        skipped &= mark == Mark::Always;
        // Not each runner reports an explicit one.
        marks += usize::from(mark != Mark::No && !a.contains("Explicit"));
        unsure |= mark == Mark::Sometimes || elsewhere && mark != Mark::No;
    }
    // Of two on one line, nobody knows which is meant.
    let words = match &starts[..] {
        [(_, from, false)] => {
            let args = &text[*from..];
            let args = &args[..args.rfind(')').unwrap_or(args.len())];
            // `; "two"` is the name of the case.
            let name = (language == Language::Rust)
                .then(|| args.rsplit_once(';'))
                .flatten();
            let own = NAMED.find(args).filter(|_| language == Language::CSharp);
            words(name.map_or(&args[..own.map_or(args.len(), |m| m.start())], |(_, n)| n))
        }
        _ => Vec::new(),
    };
    Some(Read {
        case: row(words, skipped),
        marks,
        unsure,
        height: text.matches('\n').count() + 1,
        elsewhere: matches!(starts[..], [(_, _, true)]),
        has_function: false,
        shares: starts.len() > 1,
    })
}
