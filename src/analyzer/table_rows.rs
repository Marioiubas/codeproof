//! The tags that stand on a row of a test's table: `[InlineData(2, 4)]`,
//! `#[test_case(2 => 4)]`, `"2, 4"` in a `@CsvSource`.
//!
//! Such a tag is about its row alone. The results are asked for the row only
//! when they have a skipped one: see `observed_match::subtests`.

use super::ScannedFile;
use super::csharp::Mark;
use super::inert::Span;
use super::subtests::{Checks, Focus, Row, Unread};
use super::tags::Tags;
use crate::language::Language;
use crate::model::{TestCase, TestKind};
use crate::walk::{Visit, preorder};
use regex::Regex;
use std::collections::{HashMap, HashSet};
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
}

/// A row as it is read, with how many marks it has.
struct Read {
    case: Case,
    marks: usize,
    unsure: bool,
    /// `[MemberData(nameof(Rows))]`: one attribute for rows that are written
    /// elsewhere, and no other on its line.
    elsewhere: bool,
    /// It has a function without an assertion: `"full" to { refund(5) }`.
    has_function: bool,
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

/// The tags on rows in `file`, for those of its tests that have a table.
pub(super) fn read(file: &ScannedFile, tests: &[TestCase], of: &[usize]) -> Vec<Focus> {
    let tables = |&&i: &&usize| tests[i].kind == TestKind::Parameterised;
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
    for &i in of.iter().filter(tables) {
        let (rows, tagged) = tags.on_rows(&tests[i]);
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
        let mut table = Table {
            unsure: maybe,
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
        let table = Arc::new(table);
        let alone = cases.len() == 1;
        for (row, ids) in tagged {
            let Some(read) = cases.remove(&row).or_else(|| Some(of_row(row)?.1)) else {
                continue;
            };
            // Such a tag is about the whole test.
            if alone && read.elsewhere && !read.case.skipped {
                continue;
            }
            let runs = given_to.get(&(tests[i].line - 1)).map(|to| {
                let at = starts[row] + lines[row].len() - lines[row].trim_start().len();
                (*to, (at, starts[row] + lines[row].len()))
            });
            // Kotlin: `= listOf(…).map { (n, run) -> dynamicTest(n) { run() } }`.
            let checks = match read.has_function && of_functions {
                true => Checks::Unknown(Unread::Body),
                false => Checks::Found,
            };
            let case = Case {
                table: table.clone(),
                runs,
                checks,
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
                elsewhere: false,
                has_function: ["{", "->", "::"].iter().any(|f| text.contains(f))
                    && !["assert", "should"].iter().any(|a| text.contains(a)),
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
        elsewhere: matches!(starts[..], [(_, _, true)]),
        has_function: false,
    })
}
