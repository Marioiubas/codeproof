//! Skips in outputs that do not name the tests that passed: the verbose
//! lines of unittest and Minitest, RSpec's list of pending examples, and the
//! count in a summary.

use super::is_module;
use super::places::has_subtests;
use crate::analyzer::ScannedFile;
use crate::analyzer::subtests::Focus;
use crate::config::RequirementSpec;
use crate::language::Language;
use crate::matcher;
use crate::model::{RunSkips, SkipNote, TestCase, TestKind};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// Reads what a runner printed.
pub(crate) fn read(stdout: &str, stderr: &str) -> RunSkips {
    let mut out = RunSkips::default();
    for text in [stdout, stderr] {
        read_into(text, &mut out);
    }
    out
}

fn read_into(text: &str, out: &mut RunSkips) {
    static UNITTEST: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^\s*(\w+) \(([\w.<>]+)\)(?: \[(.*)\])?(?: \((.*)\))?(?: \.\.\. (.*))?$")
    });
    static MINITEST: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(\S.*)#(test_.*) = [\d.]+ s = ([SEF.])$"));
    static MINITEST_SUM: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^\d+ (?:runs|tests), .*\b(\d+) skips$"));
    static UNITTEST_SUM: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(?:OK|FAILED|NO TESTS RAN) \((?:.*, )?skipped=(\d+)[,)]"));
    static PYTEST_SUM: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^=*\s?(?:\d+ \w+, )*(\d+) skipped(?:, .*)? in \d[\d.]*s"));
    static RSPEC_AT: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^\s+# (?:\./)?(\S+_spec\.rb):(\d+)$"));
    // The test that unittest has begun a line for.
    let mut open: Option<(String, String)> = None;
    let mut pending = false;
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(c) = UNITTEST.captures(line) {
            let at = (c[2].to_string(), c[1].to_string());
            let title = c.get(3).or(c.get(4)).map(|m| m.as_str().to_string());
            match c.get(5).map(|m| m.as_str()) {
                Some(said) if said.starts_with("skipped") => {
                    out.named.push(SkipNote::unittest(&at.0, &at.1, title));
                    open = None;
                }
                Some("ok") => {
                    out.passed.insert(at.1);
                    open = None;
                }
                // Its docstring comes next, or what it prints.
                _ => open = Some(at),
            }
        } else if let Some(c) = MINITEST.captures(line) {
            match &c[3] {
                "S" => out.named.push(SkipNote {
                    class: c[1].rsplit("::").next().unwrap_or(&c[1]).to_string(),
                    name: c[2].to_string(),
                    ..SkipNote::default()
                }),
                "." => drop(out.passed.insert(c[2].to_string())),
                _ => {}
            }
        } else if let Some((said, (class, name))) =
            line.rsplit_once(" ... ").map(|(_, s)| s).zip(open.clone())
        {
            if said.starts_with("skipped") {
                out.named.push(SkipNote::unittest(&class, &name, None));
            } else if said == "ok" {
                out.passed.insert(name);
            }
            open = None;
        } else if let Some(c) = [&MINITEST_SUM, &UNITTEST_SUM, &PYTEST_SUM]
            .iter()
            .find_map(|r| r.captures(line))
        {
            out.counted += c[1].parse::<usize>().unwrap_or(0);
            out.summaries += 1;
        } else if line.starts_with("Pending: ") {
            pending = true;
        } else if line == "Failures:" || line.starts_with("Finished in ") {
            pending = false;
        } else if pending && let Some(c) = RSPEC_AT.captures(line) {
            out.named.push(SkipNote {
                file: c[1].to_string(),
                line: c[2].parse().ok(),
                ..SkipNote::default()
            });
        }
    }
}

/// What the skips of a run say of a mapped test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Skipped {
    /// The runner names it, or the subtest that the tag is about.
    Named(String),
    /// Each test that can skip was skipped, and it is one.
    Counted,
    /// It can be one of those that were skipped.
    Perhaps,
}

/// What a run's skips say of `test` for `spec`.
pub(crate) fn of(
    skips: &RunSkips,
    can: &CanSkip,
    root: &Path,
    tests: &[TestCase],
    focuses: &[Focus],
    test: &TestCase,
    spec: &RequirementSpec,
) -> Option<Skipped> {
    let named: Vec<&SkipNote> = skips.named.iter().filter(|n| is_of(n, test)).collect();
    if named.iter().any(|n| n.subtest.is_none()) && !passed_elsewhere(skips, tests, test) {
        return Some(Skipped::Named("the runner says that it was skipped".into()));
    }
    // A subtest: it matters to the tag that is about it.
    let subtests: BTreeSet<&str> = named.iter().filter_map(|n| n.subtest.as_deref()).collect();
    if !subtests.is_empty()
        && let Some(ids) = matcher::only_tags(test, spec)
    {
        let about = focuses.iter().filter(|f| {
            let t = &tests[f.test];
            (t.line, &t.file) == (test.line, &test.file)
                && ids.iter().any(|id| id.eq_ignore_ascii_case(&f.id))
        });
        for f in about {
            let is_skipped = |s: &crate::analyzer::subtests::Subtest| match s.path.last() {
                Some(Some(name)) => subtests.contains(name.as_str()),
                _ => false,
            };
            if !f.of.is_empty() && f.of.iter().all(is_skipped) {
                return Some(Skipped::Named(
                    "the runner says that the subtest the tag is about was skipped".into(),
                ));
            }
        }
    }
    if !skips.named.is_empty() || skips.counted == 0 {
        return None;
    }
    let language = Language::from_path(Path::new(&test.file))?;
    if !can.tests.contains(&(test.file.clone(), test.line)) {
        return None;
    }
    let mut most = Some(0);
    for t in tests.iter().filter(|t| {
        Language::from_path(Path::new(&t.file)) == Some(language)
            && (t.skipped || can.tests.contains(&(t.file.clone(), t.line)))
    }) {
        // One that can be counted more than once says nothing.
        let several = t.kind == TestKind::Parameterised
            || t.scope.iter().any(|c| can.bases.contains(c))
            || (language == Language::Python && has_subtests(Some(root), t));
        most = most.filter(|_| !several).map(|n: usize| n + 1);
    }
    let all = most.is_some_and(|n| skips.counted >= n) && skips.summaries == 1;
    Some(if all {
        Skipped::Counted
    } else {
        Skipped::Perhaps
    })
}

/// Whether the runner says of `test` what the note says.
fn is_of(note: &SkipNote, test: &TestCase) -> bool {
    if let Some(line) = note.line {
        return line == test.line
            && (test.file == note.file || test.file.ends_with(&format!("/{}", note.file)));
    }
    let class = test.scope.last().map_or("", String::as_str);
    let last = class.rsplit("::").next().unwrap_or(class);
    let same_module = note.module.is_empty() || is_module(&test.file, &note.module);
    // `setUpClass (m.TestA)`, `setUpModule (m)`.
    match note.name.as_str() {
        "setUpClass" => return same_module && note.class == last,
        "setUpModule" => return is_module(&test.file, &note.class) && !note.class.is_empty(),
        _ => {}
    }
    // minitest/spec: `test_0001_adds two`.
    let name = note.name.strip_prefix("test_").and_then(|n| {
        let (number, rest) = n.split_once('_')?;
        (number.len() == 4 && number.chars().all(|c| c.is_ascii_digit())).then_some(rest)
    });
    same_module && note.class == last && (note.name == test.name || name == Some(&test.name))
}

/// Whether a class without a test of its own by that name passed it: it has
/// the test from this one.
fn passed_elsewhere(skips: &RunSkips, tests: &[TestCase], test: &TestCase) -> bool {
    skips.passed.contains(&test.name) && tests.iter().filter(|t| t.name == test.name).count() == 1
}

/// Which tests have something in the source that can skip them when they
/// run: in the body, a hook, a fixture, or a class they inherit.
#[derive(Default)]
pub(crate) struct CanSkip {
    tests: BTreeSet<(String, usize)>,
    /// Classes that others inherit from.
    bases: BTreeSet<String>,
}

/// A class of a file: its rows from 1, its name and what it inherits.
struct Class<'a> {
    name: &'a str,
    of: Vec<&'a str>,
    rows: (usize, usize),
    file: &'a str,
}

impl CanSkip {
    /// Reads the Python and Ruby files of a project, whose plain outputs
    /// count skips.
    pub fn read(files: &[ScannedFile], tests: &[TestCase]) -> Self {
        static PYTHON: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\bskipTest\(|\bSkipTest\b|\bimportorskip\b|\bskipif\b|\bskipIf\b|\bskipUnless\b|\bpytest\.skip\b|\.mark\.skip\b|\bunittest\.skip\b|^\s*skip\(|^\s*@skip",
            )
        });
        static RUBY: LazyLock<Regex> = LazyLock::new(|| {
            regex(r"(?:^|[\s;{(&|])(?:skip|pending|omit)\b(?:\s*$|\s*[\x22'(:}]|\s+\S)")
        });
        let mut by_file: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
        for t in tests {
            by_file.entry(&t.file).or_default().push(t);
        }
        let none = Vec::new();
        let mut out = Self::default();
        let mut classes: Vec<Class<'_>> = Vec::new();
        let mut open: Vec<&str> = Vec::new();
        for f in files {
            let skips = match f.language {
                Language::Python => &*PYTHON,
                Language::Ruby => &*RUBY,
                _ => continue,
            };
            let of = by_file.get(f.rel_path.as_str()).unwrap_or(&none);
            let lines: Vec<&str> = f.source.lines().collect();
            let from = classes.len();
            classes.extend(classes_of(&f.rel_path, &lines));
            let support = !of.is_empty()
                || f.language == Language::Python
                || f.rel_path
                    .split('/')
                    .any(|p| matches!(p, "test" | "spec" | "tests"));
            if !support {
                continue;
            }
            for (i, line) in lines.iter().enumerate() {
                if line.trim_start().starts_with('#') || !skips.is_match(line) {
                    continue;
                }
                let mut row = i + 1;
                let inside = of.iter().filter(|t| (t.line..=t.end_line).contains(&row));
                let mut mine = inside.peekable();
                if mine.peek().is_some() {
                    out.tests.extend(mine.map(|t| (t.file.clone(), t.line)));
                    continue;
                }
                // A decorator is about what comes after it.
                if line.trim_start().starts_with('@') {
                    let next = lines[i..].iter().position(|l| {
                        ["def ", "async ", "class "]
                            .iter()
                            .any(|w| l.trim_start().starts_with(w))
                    });
                    row += next.unwrap_or(0);
                    let mut mine = of
                        .iter()
                        .filter(|t| (i + 1..=row).contains(&t.line))
                        .peekable();
                    if mine.peek().is_some() {
                        out.tests.extend(mine.map(|t| (t.file.clone(), t.line)));
                        continue;
                    }
                }
                let around = classes[from..]
                    .iter()
                    .filter(|c| (c.rows.0..=c.rows.1).contains(&row))
                    .max_by_key(|c| c.rows.0);
                match around {
                    Some(c) => {
                        out.tests.extend(tests_in(of, c.rows));
                        if !c.name.is_empty() {
                            open.push(c.name);
                        }
                    }
                    // For every test of the file, or of the language.
                    None if of.is_empty() => {
                        let same = tests.iter().filter(|t| {
                            Language::from_path(Path::new(&t.file)) == Some(f.language)
                        });
                        out.tests.extend(same.map(|t| (t.file.clone(), t.line)));
                    }
                    None => out.tests.extend(tests_in(of, (1, lines.len()))),
                }
            }
        }
        // Those that inherit a class which can skip.
        let mut heirs: BTreeMap<&str, Vec<&Class<'_>>> = BTreeMap::new();
        for c in &classes {
            for base in &c.of {
                heirs.entry(base).or_default().push(c);
                out.bases.insert((*base).to_string());
            }
        }
        let mut done: BTreeSet<&str> = BTreeSet::new();
        while let Some(name) = open.pop() {
            if !done.insert(name) {
                continue;
            }
            for c in heirs.get(name).into_iter().flatten() {
                let of = by_file.get(c.file).unwrap_or(&none);
                out.tests.extend(tests_in(of, c.rows));
                open.push(c.name);
            }
        }
        out
    }
}

fn tests_in(of: &[&TestCase], (from, to): (usize, usize)) -> Vec<(String, usize)> {
    of.iter()
        .filter(|t| (from..=to).contains(&t.line))
        .map(|t| (t.file.clone(), t.line))
        .collect()
}

/// The classes, modules and groups of a file, by their indentation.
fn classes_of<'a>(file: &'a str, lines: &[&'a str]) -> Vec<Class<'a>> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"^(\s*)(?:(?:class|module)\s+([\w:]+)\s*(?:\(([^)]*)\)|<\s*([\w:]+))?|(?:RSpec\.)?(?:describe|context)\b)",
        )
    });
    static INCLUDE: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^\s*(?:include|prepend|extend)\s+([\w:]+)"));
    let mut out: Vec<Class<'a>> = Vec::new();
    // Those that are not closed yet, with their indentation.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (i, line) in lines.iter().copied().enumerate() {
        let text = line.trim_start();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let indent = line.len() - text.len();
        while open.last().is_some_and(|(at, _)| indent <= *at) {
            let (_, c) = open.pop().expect("just seen");
            out[c].rows.1 = i;
        }
        if let Some(c) = HEAD.captures(line) {
            let last = |s: &'a str| s.rsplit([':', '.']).next().unwrap_or(s).trim();
            let get = |n: usize| c.get(n).map(|m| &line[m.range()]);
            open.push((indent, out.len()));
            out.push(Class {
                name: get(2).map_or("", last),
                of: get(3)
                    .or(get(4))
                    .into_iter()
                    .flat_map(|b| b.split(','))
                    .map(last)
                    .filter(|b| !b.is_empty())
                    .collect(),
                rows: (i + 1, lines.len()),
                file,
            });
        } else if let (Some(c), Some((_, at))) = (INCLUDE.captures(line), open.last()) {
            let name = c.get(1).map_or("", |m| &line[m.range()]);
            out[*at].of.push(name.rsplit("::").next().unwrap_or(name));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_are_read_from_plain_and_verbose_outputs() {
        let named = |text: &str| -> Vec<String> {
            let all = read(text, "").named;
            all.iter()
                .map(|n| {
                    let sub = n.subtest.as_deref().unwrap_or("-");
                    format!("{}|{}|{}|{}|{sub}", n.module, n.class, n.name, n.file)
                })
                .collect()
        };
        for (text, said) in [
            ("test_a (m.T.test_a) ... skipped 'x'", "m|T|test_a||-"),
            ("test_a (p.m.T) ... skipped 'x'", "p.m|T|test_a||-"),
            (
                "test_a (m.T.test_a)\nIt works. ... skipped 'x'",
                "m|T|test_a||-",
            ),
            ("  test_a (m.T.test_a) [b] ... skipped 'x'", "m|T|test_a||b"),
            ("setUpClass (m.T) ... skipped 'x'", "m|T|setUpClass||-"),
            ("A::PayTest#test_a = 0.00 s = S", "|PayTest|test_a||-"),
            (
                "Pending: (x)\n\n  1) Pay a\n     # no db\n     # ./spec/a_spec.rb:9\n",
                "|||spec/a_spec.rb|-",
            ),
        ] {
            assert_eq!(named(text), [said], "{text}");
        }
        for text in [
            "test_a (m.T.test_a) ... ok",
            "PayTest#test_a = 0.00 s = .",
            "     # ./spec/a_spec.rb:9",
        ] {
            assert!(named(text).is_empty(), "{text}");
        }
        for (text, n) in [
            ("OK (skipped=2)", 2),
            ("FAILED (failures=1, skipped=3)", 3),
            ("3 runs, 2 assertions, 0 failures, 0 errors, 1 skips", 1),
            ("====== 1 passed, 4 skipped in 0.01s ======", 4),
            ("1 passed, 1 skipped in 0.01s", 1),
            ("OK", 0),
        ] {
            assert_eq!(read(text, "").counted, n, "{text}");
        }
    }
}
