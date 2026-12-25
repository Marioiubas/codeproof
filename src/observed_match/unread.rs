//! Whether a result that no test of the source explains can be that of a test
//! which was not observed.
//!
//! The rule: "never observed running" needs the whole name that a runner
//! gives the test. Where a part of it is not written in the source, its
//! title, the suite around it or the name that it is displayed by, a result
//! that nothing explains can be its own.

use super::{Seen, Tree, can_print, class_parts, is_script, squeeze};
use crate::language::Language;
use crate::model::TestCase;
use regex::Regex;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// The most of these results that are held against each test. Of more nobody
/// can say that none is of a test whose name is not known.
const MOST: usize = 1000;

/// How much work goes into holding results against titles, counted in looks at
/// 64 letters: some seconds. What is not looked at can be of any such test.
const MOST_WORK: usize = 4_000_000;

/// The results that no test of the source explains.
pub(super) struct Unread<'r, 's> {
    all: Vec<&'r Seen<'s>>,
    /// The suites and the title of each, as one text.
    texts: Vec<String>,
    /// The classes that have a test of the source.
    classes: HashSet<&'r str>,
    formats: &'r [String],
    /// The files that choose other names for all their tests.
    renamed: RefCell<HashMap<&'r str, bool>>,
    /// See [`MOST_WORK`].
    work: Cell<usize>,
}

impl<'r, 's> Unread<'r, 's> {
    pub fn new(all: Vec<&'r Seen<'s>>, tests: &'r [TestCase], formats: &'r [String]) -> Self {
        let text = |r: &&Seen<'_>| {
            let around = r.suites.iter().chain(r.within).map(String::as_str);
            squeeze(&around.chain([r.name]).collect::<Vec<_>>().join(" "))
        };
        let classes = match all.is_empty() {
            true => HashSet::new(),
            false => tests
                .iter()
                .flat_map(|t| t.scope.iter().map(String::as_str))
                .collect(),
        };
        Self {
            texts: all.iter().take(MOST).map(text).collect(),
            all,
            classes,
            formats,
            renamed: RefCell::default(),
            work: Cell::default(),
        }
    }

    /// Why `tests[i]`, which was not observed, can be one of them.
    pub fn why(
        &self,
        i: usize,
        test: &'r TestCase,
        lang: Option<Language>,
        tree: &Tree<'_>,
    ) -> Option<String> {
        if self.all.is_empty() || !can_print(self.formats, lang) {
            return None;
        }
        let unknown = match is_script(lang) {
            true => tree.titles()?.unwritten(i)?,
            false => {
                let lang = lang?;
                let mut renamed = self.renamed.borrow_mut();
                let of_all = renamed
                    .entry(&test.file)
                    .or_insert_with(|| renames_all(&test.file, lang, tree));
                match of_all {
                    true => DISPLAYED,
                    false => unwritten(test, lang, tree)?,
                }
            }
        };
        let is_past = || self.work.get() > MOST_WORK;
        let mut can_be = self.texts.iter().zip(&self.all).filter(|(text, r)| {
            if is_past() {
                return false;
            }
            // A title can begin at each word of the text.
            let words = 1 + text.bytes().filter(|b| *b == b' ').count();
            self.work
                .set(self.work.get() + 16 + words * text.len() / 64);
            !is_past()
                && self.is_there(r, test, lang, tree)
                && match is_script(lang) {
                    true => tree.titles().is_none_or(|t| t.ends_like(i, text)),
                    // These put the name of a function before what they add.
                    false if matches!(lang, Some(Language::Python | Language::Rust)) => {
                        r.name.contains(test.name.as_str())
                    }
                    false => true,
                }
        });
        let such = match can_be.next() {
            Some((_, r)) => format!(", such as `{}`,", shortened(r.name)),
            None if self.all.len() > MOST || is_past() => String::new(),
            None => return None,
        };
        Some(format!(
            "{unknown}, so CodeProof does not know the name that it is reported by, and the results have some that no test of the source explains{such} which can be of it. Write its whole name out in the source"
        ))
    }

    /// Whether the file or the class that `r` names can be that of `test`.
    fn is_there(
        &self,
        r: &Seen<'_>,
        test: &TestCase,
        lang: Option<Language>,
        tree: &Tree<'_>,
    ) -> bool {
        let around = || r.within.iter().chain(r.suites).map(String::as_str);
        let named = Some(r.file)
            .filter(|f| !f.is_empty())
            .or_else(|| around().find(|w| super::is_js_file(w)));
        if is_script(lang) {
            // Another file can call a function that makes the test.
            return named.is_none_or(|f| {
                let of = tree.meant(f, true);
                let of: HashSet<&str> = of.iter().map(|&f| tree.files()[f].as_str()).collect();
                tree.titles().is_none_or(|t| t.is_from(&test.file, &of))
            });
        }
        if let Some(file) = named {
            return tree.is_meant(file, &test.file);
        }
        let said = class_parts(r.within);
        let stem = test.file.rsplit('/').next().unwrap_or_default();
        let stem = stem.split('.').next().unwrap_or_default();
        said.is_empty()
            || said
                .iter()
                .any(|c| *c == stem || test.scope.iter().any(|s| s == c))
            || !said.iter().any(|c| self.classes.contains(c))
    }
}

fn shortened(name: &str) -> String {
    match name.char_indices().nth(80) {
        Some((at, _)) => format!("{}…", &name[..at]),
        None => name.to_string(),
    }
}

/// What says how a test is called, or that it is one, and changes nothing
/// about its name. Every other one can.
fn is_plain(name: &str, args: &str, lang: Language) -> bool {
    const JAVA: &[&str] = &[
        "Test",
        "ParameterizedTest",
        "RepeatedTest",
        "Disabled",
        "Ignore",
        "Tag",
        "Tags",
        "Timeout",
        "Order",
        "Nested",
        "Override",
        "SuppressWarnings",
        "ExtendWith",
        "CsvSource",
        "CsvFileSource",
        "ValueSource",
        "MethodSource",
        "EnumSource",
        "NullSource",
        "EmptySource",
        "NullAndEmptySource",
        "ArgumentsSource",
        "Throws",
        "Transactional",
    ];
    const CSHARP: &[&str] = &[
        "Fact",
        "Theory",
        "Test",
        "TestCase",
        "TestMethod",
        "DataTestMethod",
        "InlineData",
        "DataRow",
        "MemberData",
        "ClassData",
        "Trait",
        "Category",
        "TestCategory",
        "Ignore",
        "Timeout",
        "Explicit",
        "Author",
        "Description",
        "Priority",
        "Owner",
        "Order",
    ];
    const PYTHON: &[&str] = &[
        "pytest.mark.",
        "unittest.skip",
        "skip",
        "unittest.expectedFailure",
        "expectedFailure",
        "mock.patch",
        "unittest.mock.patch",
        "patch",
        "staticmethod",
        "classmethod",
        "override_settings",
        "tag",
    ];
    const RUST: &[&str] = &[
        "test",
        "tokio::test",
        "async_std::test",
        "actix_rt::test",
        "actix_web::test",
        "ignore",
        "should_panic",
        "cfg",
        "cfg_attr",
        "allow",
        "expect",
        "doc",
        "inline",
        "serial",
        "serial_test::serial",
        "traced_test",
        "tracing_test::traced_test",
    ];
    match lang {
        Language::Java | Language::Kotlin if name == "DisplayName" => {
            let text = args
                .trim()
                .strip_prefix('"')
                .and_then(|a| a.strip_suffix('"'));
            text.is_some_and(|t| !t.contains(['"', '\\', '$']))
        }
        Language::Java | Language::Kotlin => {
            let last = name.rsplit(['.', ':']).next().unwrap_or(name);
            let is_if = last.starts_with("Enabled") || last.starts_with("Disabled");
            (JAVA.contains(&last) || is_if) && !args.contains("ame =") && !args.contains("ame=")
        }
        Language::CSharp => CSHARP.contains(&name) && !args.contains("Name"),
        Language::Python => PYTHON.iter().any(|known| match known.ends_with('.') {
            true => name.starts_with(known),
            false => {
                name == *known
                    || name.starts_with(&format!("{known}."))
                    || name == format!("{known}If")
                    || name == format!("{known}Unless")
            }
        }),
        Language::Rust => RUST.contains(&name),
        _ => true,
    }
}

const DISPLAYED: &str = "an annotation or a setting chooses the name that it is displayed by";

/// Whether something in the file, or a setting of its module, chooses the
/// names of all tests in it.
fn renames_all(file: &str, lang: Language, tree: &Tree<'_>) -> bool {
    let words: &[&str] = match lang {
        Language::Java | Language::Kotlin => &["DisplayNameGenerat", "ParameterizedClass"],
        Language::Python => &[
            "parameterized_class",
            "ddt",
            "setattr(",
            "__name__ =",
            "__qualname__",
        ],
        _ => return false,
    };
    let text = tree.texts.get(file);
    if words.iter().any(|w| text.whole.contains(w)) {
        return true;
    }
    let module = file.split_once("src/test/").map(|(module, _)| module);
    lang != Language::Python
        && module.is_some_and(|m| {
            let set = format!("{m}src/test/resources/junit-platform.properties");
            tree.texts.get(&set).whole.contains("displayname.generator")
        })
}

/// What the source of a test does not say about the name that a runner gives
/// it, for people.
fn unwritten(test: &TestCase, lang: Language, tree: &Tree<'_>) -> Option<&'static str> {
    static RUBY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r##"^\s*(?:def\s|(?:it|specify|example|scenario|test|should)\b\s*\(?\s*(?:"[^"#\\]*"|'[^'\\]*'))"##)
            .expect("a valid pattern")
    });
    static NOTES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)(?:@|^\s*#?\[|,\s*)([A-Za-z_][\w.:]*)").expect("a valid pattern")
    });
    let text = tree.texts.get(&test.file);
    if text.whole.is_empty() {
        return None;
    }
    if lang == Language::Ruby {
        let is_written = RUBY.is_match(text.lines(test.line, test.line))
            && test.scope.iter().all(|s| !s.contains("#{"));
        return (!is_written).then_some(
            "its description or that of a group around it is put together when it runs",
        );
    }
    // The notes above the function, and those that are counted to it.
    let is_end = |line: &str| {
        let line = line.trim();
        let begins = ["def ", "class ", "async def "]
            .iter()
            .any(|s| line.starts_with(s));
        line.is_empty() || line.ends_with(['{', '}', ';']) || begins && lang == Language::Python
    };
    let mut from = test.line;
    while from > 1 && test.line - from < 60 && !is_end(text.lines(from - 1, from - 1)) {
        from -= 1;
    }
    let to = (test.line..=test.end_line.max(test.line))
        .take(60)
        .find(|&l| text.lines(l, l).contains(test.name.as_str()))
        .unwrap_or(test.line);
    let notes: String = text
        .lines(from, to)
        .lines()
        .filter(|l| {
            let l = l.trim_start();
            let is_comment = l.starts_with("//") || l.starts_with('*') || l.starts_with("/*");
            !is_comment && !(l.starts_with('#') && !l.starts_with("#["))
        })
        .map(|l| format!("{l}\n"))
        .collect();
    let bracketed = matches!(lang, Language::CSharp | Language::Rust);
    for found in NOTES.captures_iter(&notes) {
        let sign = found[0].trim_start().chars().next().unwrap_or_default();
        // `@Test` in Java, `[Test]` in C#; `[Fact, Trait("a", "b")]`.
        if bracketed == (sign == '@')
            || !bracketed && sign != '@'
            || bracketed && sign == ',' && lang == Language::Rust
        {
            continue;
        }
        let after = &notes[found.get(0).map_or(0, |m| m.end())..];
        let args = after.strip_prefix('(').map_or("", inside);
        // An argument of the attribute before.
        if sign == ',' && !after.starts_with(['(', ']']) {
            continue;
        }
        if !is_plain(&found[1], args, lang) {
            return Some(DISPLAYED);
        }
    }
    None
}

/// The text up to the bracket that closes the one before it.
fn inside(text: &str) -> &str {
    let (mut depth, mut quote) = (1usize, false);
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' if quote => drop(chars.next()),
            '"' => quote = !quote,
            '(' if !quote => depth += 1,
            ')' if !quote => {
                depth -= 1;
                if depth == 0 {
                    return &text[..i];
                }
            }
            _ => {}
        }
    }
    text
}
