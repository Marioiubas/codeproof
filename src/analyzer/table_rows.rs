//! The tags that stand on a row of a test's table: `[InlineData(2, 4)]`,
//! `#[test_case(2 => 4)]`, `"2, 4"` in a `@CsvSource`.
//!
//! Such a tag is about its row alone. The results are asked for the row only
//! when they have a skipped one: see `observed_match::subtests`.

use super::ScannedFile;
use super::subtests::{Focus, Row};
use super::tags::Tags;
use crate::language::Language;
use crate::model::{TestCase, TestKind};
use regex::Regex;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

/// The row that a tag stands on.
#[derive(Debug, Clone)]
pub(crate) struct Case {
    pub line: usize,
    /// What it gives to the test, as [`words`]: none when that is not read.
    pub words: Vec<String>,
    /// `Skip = "later"`, `=> ignore`: it never runs.
    pub skipped: bool,
    pub table: Arc<Table>,
}

/// The rows of a table that are marked as skipped.
#[derive(Debug, Default)]
pub(crate) struct Table {
    /// The words of each, but not of those that some runners leave out.
    pub marked: Vec<Vec<String>>,
    /// A mark has a condition, or is in a part that may not be compiled.
    pub unsure: bool,
}

/// A row as it is read, with how many marks it has.
struct Read {
    case: Case,
    marks: usize,
    conditional: bool,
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
        let mut table = Table {
            unsure: rows.clone().any(is_maybe),
            ..Table::default()
        };
        let live = |row: &usize| !lines.get(*row).is_some_and(|l| l.trim().starts_with("//"));
        let mut cases: HashMap<usize, Read> = rows.filter(live).filter_map(of_row).collect();
        for r in cases.values() {
            table.unsure |= r.conditional;
            table
                .marked
                .extend((0..r.marks).map(|_| r.case.words.clone()));
        }
        let table = Arc::new(table);
        for (row, ids) in tagged {
            let Some(read) = cases.remove(&row).or_else(|| Some(of_row(row)?.1)) else {
                continue;
            };
            let case = Case {
                table: table.clone(),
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

/// NUnit: whether the day until which a row is ignored, `2030-01-31`, is
/// still to come. One that is written otherwise may be over.
fn is_to_come(until: &str) -> bool {
    let today = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date();
    let day = until.get(..10);
    let day = day.and_then(|d| d.parse::<jiff::civil::Date>().ok());
    day.is_some_and(|d| d > today)
}

/// The most lines that one row has.
const LONGEST: usize = 40;

/// The row of a table that begins on `row`.
fn case(language: Language, lines: &[&str], row: usize) -> Option<Read> {
    static CSHARP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:InlineData|DataRow|TestCase)(?:Attribute)?\s*\(").expect("a pattern")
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
    static UNTIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\bUntil\s*=\s*"([^"]*)"#).expect("a pattern"));
    let first = lines.get(row)?.trim();
    let text = || {
        let mut out = String::new();
        let mut depth = 0;
        for line in lines.iter().skip(row).take(LONGEST) {
            out.push_str(line.trim());
            depth += line.matches(['(', '[', '{']).count();
            depth = depth.saturating_sub(line.matches([')', ']', '}']).count());
            if depth == 0 {
                break;
            }
            out.push(' ');
        }
        out
    };
    let attribute = match language {
        Language::CSharp => &CSHARP,
        Language::Rust => &RUST,
        _ => {
            let is_call = ["Arguments.", "arguments(", "Arguments("]
                .iter()
                .any(|c| first.starts_with(c));
            return (is_call || super::tags::is_row(first)).then(|| {
                let code = text();
                let code = code.split(" //").next().unwrap_or_default();
                let at = code.find('(').filter(|_| is_call).unwrap_or(0);
                Read {
                    case: Case {
                        line: row + 1,
                        words: words(&code[at..]),
                        skipped: false,
                        table: Arc::default(),
                    },
                    marks: 0,
                    conditional: false,
                }
            });
        }
    };
    if !attribute.is_match(first) {
        return None;
    }
    let text = text();
    let starts: Vec<(usize, usize)> = attribute
        .find_iter(&text)
        .map(|m| (m.start(), m.end()))
        .collect();
    let ends = starts.iter().skip(1).map(|s| s.0).chain([text.len()]);
    let each = starts.iter().zip(ends).map(|(s, end)| &text[s.0..end]);
    let (mut skipped, mut marks, mut conditional) = (true, 0, false);
    for a in each {
        let is = match language {
            Language::CSharp => super::csharp::is_row_skipped(a),
            // Not in the name of the case, a text.
            _ => IGNORED.is_match(&TEXT.replace_all(a, "")),
        };
        // One that is skipped only under a condition may run.
        let until = UNTIL.captures(a).map(|c| is_to_come(&c[1]));
        let may_run = a.contains("SkipUnless") || a.contains("SkipWhen") || until == Some(false);
        skipped &= is && !may_run;
        // What is behind `//` is no mark, and not each runner reports an
        // explicit one.
        let live = a.split("//").next().unwrap_or(a);
        let is = is && (language != Language::CSharp || super::csharp::is_row_skipped(live));
        marks += usize::from(is && !a.contains("Explicit"));
        conditional |= is
            && ["SkipUnless", "SkipWhen", "Until"]
                .iter()
                .any(|w| a.contains(w));
    }
    // Of two on one line, nobody knows which is meant.
    let words = match &starts[..] {
        [(_, from)] => {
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
        case: Case {
            line: row + 1,
            words,
            skipped,
            table: Arc::default(),
        },
        marks,
        conditional,
    })
}
