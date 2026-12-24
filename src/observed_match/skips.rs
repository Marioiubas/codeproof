//! Skips in outputs that do not name the tests that passed: the verbose
//! lines of unittest and Minitest, RSpec's list of pending examples, and the
//! count in a summary.

use super::places::{self, has_subtests};
use super::{Matches, is_module, squeeze};
use crate::analyzer::ScannedFile;
use crate::analyzer::subtests::Focus;
use crate::config::RequirementSpec;
use crate::language::Language;
use crate::matcher;
use crate::model::{ObservedTests, RunSkips, SkipNote, TestCase, TestKind};
use crate::observed::Observation;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
        let [by_node, printed] = crate::results_import::on_console(text);
        let listed = super::node_spec::read(text).or(by_node);
        out.listed = out.listed.or(listed);
        out.printed = out.printed.or(printed);
    }
    out
}

fn read_into(text: &str, out: &mut RunSkips) {
    static UNITTEST: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^\s*([\w.]+) \(([\w.<>]+)\)(?: \[(.*)\])?(?: \((.*)\))?(?: \.\.\. (.*))?$")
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
    // The test that unittest has begun a line for. One whose end is not
    // found may have passed.
    let mut open: Option<(String, String)> = None;
    let mut pending = false;
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(c) = UNITTEST.captures(line) {
            out.passed.extend(open.take().map(|(_, name)| name));
            let at = (c[2].to_string(), c[1].to_string());
            let title = c.get(3).or(c.get(4)).map(|m| m.as_str().to_string());
            match c.get(5).map(|m| m.as_str()) {
                Some(said) if said.starts_with("skipped") => {
                    out.named.push(SkipNote::unittest(&at.0, &at.1, title));
                }
                Some("ok") => {
                    out.ok.insert(at.1.clone());
                    out.passed.insert(at.1);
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
                out.ok.insert(name.clone());
                out.passed.insert(name);
            }
            open = None;
        } else if let Some(c) = [&MINITEST_SUM, &UNITTEST_SUM, &PYTEST_SUM]
            .iter()
            .find_map(|r| r.captures(line))
        {
            out.counted += c[1].parse::<usize>().unwrap_or(0);
            out.summaries += 1;
            out.by_unittest |= UNITTEST_SUM.is_match(line);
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
    out.passed.extend(open.map(|(_, name)| name));
}

/// What the skips of a run say of a mapped test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Skipped {
    /// The runner names it, or the subtest that the tag is about.
    Named(String),
    /// A test of its name was skipped, and another one was not.
    Shared,
    /// Each test that can skip was skipped, and it is one.
    Counted,
    /// It can be one of those that were skipped.
    Perhaps,
}

/// What a run's skips say of `test` for `spec`.
pub(crate) fn of(
    skips: &RunSkips,
    can: &CanSkip,
    tests: &[TestCase],
    focuses: &[Focus],
    test: &TestCase,
    spec: &RequirementSpec,
) -> Option<Skipped> {
    for listed in can.listed.iter().filter(|l| l.covers(test)) {
        let (said, why) = listed.matches.for_requirement(test, spec);
        if said == Observation::Passed {
            return None;
        }
        // Another runner of the same command can still tell of it below.
        if let Some(skipped) = listed.of(test, said, why) {
            return Some(skipped);
        }
    }
    let named: Vec<&SkipNote> = can.notes(test).map(|i| &skips.named[i]).collect();
    if named.iter().any(|n| n.subtest.is_none()) && !can.passed_elsewhere(skips, test) {
        return Some(Skipped::Named("the runner says that it was skipped".into()));
    }
    if !skips.ok.contains(&test.name) && can.in_a_subtest.contains(&key_of(test)) {
        let why = "the runner says that its only subtest was skipped, and it checks nothing else";
        return Some(Skipped::Named(why.into()));
    }
    // A subtest: it matters to the tag that is about it.
    // The source's names of Python's subtests have no brackets.
    let plain = |s: &str| squeeze(&s.replace(['[', ']'], " "));
    let subtests: BTreeSet<String> = named
        .iter()
        .filter_map(|n| n.subtest.as_deref().map(plain))
        .collect();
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
                Some(Some(name)) => subtests.contains(&plain(name)),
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
    let fewest = can.fewest.get(&(language, skips.by_unittest));
    let all = fewest.is_some_and(|n| skips.counted >= *n) && skips.summaries == 1;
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
        "setUpModule" => {
            let module = match note.module.as_str() {
                "" => note.class.clone(),
                package => format!("{package}.{}", note.class),
            };
            return !module.is_empty() && is_file_of(&test.file, &module);
        }
        _ => {}
    }
    let name = numbered(&note.name);
    same_module && note.class == last && (note.name == test.name || name == Some(&test.name))
}

/// Whether `file` is the module `module`, by its whole name.
fn is_file_of(file: &str, module: &str) -> bool {
    let path = file.strip_suffix(".py").unwrap_or(file);
    let path = path.strip_suffix("/__init__").unwrap_or(path);
    let module = module.replace('.', "/");
    path.strip_suffix(module.as_str())
        .is_some_and(|before| before.is_empty() || before.ends_with('/'))
}

/// Which tests have something in the source that can skip them when they
/// run: in the body, a hook, a fixture, or a class they inherit.
#[derive(Default)]
pub(crate) struct CanSkip {
    tests: BTreeSet<Test>,
    /// The fewest skips that can be all of them, by the language and whether
    /// unittest counts. None where one test can be counted several times.
    fewest: HashMap<(Language, bool), usize>,
    /// The tests by name, and the notes of a run that can be about each.
    names: BTreeMap<String, usize>,
    notes: BTreeMap<Test, Vec<usize>>,
    /// Tests of unittest that do nothing but open one subtest, which was
    /// skipped.
    in_a_subtest: BTreeSet<Test>,
    /// What node lists, and then what others printed.
    listed: Vec<Listed>,
}

/// What results that only tell of skips say of each test.
struct Listed {
    /// Only what node wrote itself can tell that a test ran.
    by_node: bool,
    matches: Matches,
    /// The same for a JUnit report of node, where a result is only of a test
    /// in just the suites that the report gives.
    exact: Option<Matches>,
    complete: bool,
    /// The names that were skipped, and with what is around them.
    skipped: HashSet<String>,
    gone: HashSet<Vec<String>>,
    /// What had something in it that ran.
    live: HashSet<Vec<String>>,
}

impl Listed {
    fn new(
        by_node: bool,
        obs: &ObservedTests,
        root: &Path,
        command: Option<&str>,
        tests: &[TestCase],
        focuses: &[Focus],
    ) -> Self {
        let mut skipped: HashSet<String> = obs.ignored.iter().map(|n| squeeze(n)).collect();
        // Those without a place are in nothing.
        let placed: HashSet<&str> = obs.located.iter().map(|r| r.name.as_str()).collect();
        let alone = obs.ignored.iter().filter(|n| !placed.contains(n.as_str()));
        let mut gone: HashSet<Vec<String>> = alone.map(|n| vec![squeeze(n)]).collect();
        let mut live = HashSet::new();
        for r in &obs.located {
            let mut path: Vec<String> = r.suites.iter().map(|s| squeeze(s)).collect();
            if r.outcome == "ignored" {
                skipped.insert(squeeze(&r.name));
                path.push(squeeze(&r.name));
                gone.insert(path);
            } else {
                while !path.is_empty() && live.insert(path.clone()) {
                    path.pop();
                }
            }
        }
        // A run that passed and lists a failure did not count it: the test
        // went on after its `skip()`, or is still to be done.
        let mut obs = obs.clone();
        skipped.extend(obs.failed.iter().map(|n| squeeze(n)));
        obs.ignored.append(&mut obs.failed);
        for r in &mut obs.located {
            if r.outcome == "failed" {
                skipped.insert(squeeze(&r.name));
                r.outcome = "ignored".to_string();
            }
        }
        let obs = &obs;
        let exact = (by_node && obs.formats != ["tap"]).then(|| {
            let obs = ObservedTests {
                formats: vec!["tap".to_string()],
                ..obs.clone()
            };
            super::match_listed(Some(root), command, &obs, tests, focuses, false)
        });
        Self {
            by_node,
            exact,
            matches: super::match_listed(Some(root), command, obs, tests, focuses, obs.complete),
            complete: obs.complete,
            skipped,
            gone,
            live,
        }
    }

    /// Whether the results can be about `test`. Those that are read here are
    /// node's: a JUnit document that a program in another language prints can
    /// be what it was asked to write.
    fn covers(&self, test: &TestCase) -> bool {
        super::is_script(Language::from_path(Path::new(&test.file)))
    }

    /// Whether node lists what `spec` asks of `test`, as passed or skipped.
    fn names(&self, test: &TestCase, spec: &RequirementSpec) -> bool {
        self.by_node
            && self.covers(test)
            && matches!(
                self.exact
                    .as_ref()
                    .unwrap_or(&self.matches)
                    .for_requirement(test, spec)
                    .0,
                Observation::Passed | Observation::Ignored
            )
    }

    /// Refuses only what was skipped: that a test is not among the results
    /// can be for want of its title.
    fn of(&self, test: &TestCase, said: Observation, why: Option<String>) -> Option<Skipped> {
        let named = |why: &str| Some(Skipped::Named(why.to_string()));
        if said == Observation::Ignored {
            let why = why.as_deref();
            return named(why.unwrap_or("the runner says that it was skipped"));
        }
        let name = squeeze(&test.name);
        let pattern = super::title_pattern(test);
        let scope: Vec<String> = test.scope.iter().map(|s| squeeze(s)).collect();
        let whole = |path: &[String]| {
            self.gone.contains(path) && (pattern.is_none() || !self.live.contains(path))
        };
        if (1..=scope.len()).any(|n| whole(&scope[..n])) {
            return named("the runner says that the suite around it was skipped");
        }
        if said == Observation::Ambiguous {
            let fits = |p: &Vec<String>| self.skipped.iter().any(|n| super::fits_pattern(n, p));
            return (self.skipped.contains(&name) || pattern.as_ref().is_some_and(fits))
                .then_some(Skipped::Shared);
        }
        // A subtest that is not there, where its siblings are.
        why.filter(|_| self.complete).map(Skipped::Named)
    }
}

/// A test by its file and line.
type Test = (String, usize);

fn key_of(t: &TestCase) -> Test {
    (t.file.clone(), t.line)
}

/// A class of a file: its rows from 1, its name and what it inherits.
struct Class<'a> {
    name: &'a str,
    of: Vec<&'a str>,
    rows: (usize, usize),
    file: &'a str,
}

/// What a skip that stands in no test is counted for once.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Once {
    /// A module that is loaded: every runner.
    Module,
    /// `setUpModule` and `setUpClass`: unittest alone.
    SetUpModule,
    SetUpClass,
}

impl CanSkip {
    /// Whether node's listing on the console names what `spec` asks of
    /// `test`, as passed or skipped.
    pub fn is_listed(&self, test: &TestCase, spec: &RequirementSpec) -> bool {
        self.listed.iter().any(|l| l.names(test, spec))
    }

    /// Reads what the notes of a run can be about, and for a run that only
    /// counts its skips the Python and Ruby files of the project.
    pub fn read(
        skips: &RunSkips,
        root: &Path,
        command: Option<&str>,
        files: &[ScannedFile],
        tests: &[TestCase],
        focuses: &[Focus],
    ) -> Self {
        let mut out = Self {
            listed: [(true, &skips.listed), (false, &skips.printed)]
                .into_iter()
                .filter_map(|(by_node, obs)| {
                    let obs = obs.as_ref()?;
                    Some(Listed::new(by_node, obs, root, command, tests, focuses))
                })
                .collect(),
            ..Self::default()
        };
        for t in tests {
            *out.names.entry(t.name.clone()).or_default() += 1;
        }
        if !skips.named.is_empty() {
            out.read_notes(skips, tests);
            out.read_subtests(skips, root, tests);
            out.read_heirs(skips, files, tests);
        } else if skips.counted > 0 {
            out.read_source(files, tests);
            // Pytest counts one that is skipped like any other test.
            if tests
                .iter()
                .any(|t| language_of(t) == Some(Language::Python))
                && skips_a_doctest(root, files)
            {
                out.fewest.retain(|(l, _), _| *l != Language::Python);
            }
        }
        out
    }

    fn read_notes(&mut self, skips: &RunSkips, tests: &[TestCase]) {
        // By the line or the name; a note on a class or module by neither.
        let mut lines: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut names: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut around: BTreeMap<(&str, &str, &str), usize> = BTreeMap::new();
        for (i, n) in skips.named.iter().enumerate() {
            match (n.line, n.name.as_str()) {
                (Some(line), _) => lines.entry(line).or_default().push(i),
                (None, "setUpClass" | "setUpModule") => {
                    around.entry((&n.name, &n.module, &n.class)).or_insert(i);
                }
                (None, name) => {
                    names.entry(name).or_default().push(i);
                    // minitest/spec: `test_0001_adds two`.
                    if let Some(title) = numbered(name) {
                        names.entry(title).or_default().push(i);
                    }
                }
            }
        }
        // Many tests are in one class of one file.
        let mut places: BTreeMap<(&str, Option<&String>), Vec<usize>> = BTreeMap::new();
        for t in tests {
            let place = (t.file.as_str(), t.scope.last());
            let of_place = places.entry(place).or_insert_with(|| {
                let of = around.values().copied();
                of.filter(|&i| is_of(&skips.named[i], t)).collect()
            });
            let near = lines
                .get(&t.line)
                .into_iter()
                .chain(names.get(t.name.as_str()));
            let mut of: Vec<usize> = near
                .flatten()
                .copied()
                .filter(|&i| is_of(&skips.named[i], t))
                .collect();
            of.extend(of_place.iter());
            if !of.is_empty() {
                self.notes.insert((t.file.clone(), t.line), of);
            }
        }
    }

    /// unittest does not list a subtest that passed: only where there is no
    /// more than the one that was skipped is it known that nothing ran.
    fn read_subtests(&mut self, skips: &RunSkips, root: &Path, tests: &[TestCase]) {
        if skips.named.iter().all(|n| n.subtest.is_none()) {
            return;
        }
        let texts = places::Texts::new(Some(root));
        for t in tests {
            let of_subtest = |i: usize| skips.named[i].subtest.is_some();
            if language_of(t) == Some(Language::Python)
                && self.notes(t).any(of_subtest)
                && places::is_one_subtest(&texts, t)
            {
                self.in_a_subtest.insert(key_of(t));
            }
        }
    }

    /// The notes on a class that has its tests from another: when no test of
    /// that name passed anywhere, none of them ran.
    fn read_heirs(&mut self, skips: &RunSkips, files: &[ScannedFile], tests: &[TestCase]) {
        // The tests by their class, and by their class and name.
        let mut of_class: HashMap<&str, Vec<&TestCase>> = HashMap::new();
        let mut of_name: HashMap<(&str, &str), Vec<&TestCase>> = HashMap::new();
        for t in tests {
            let Some(class) = t.scope.last() else {
                continue;
            };
            of_class.entry(class).or_default().push(t);
            of_name.entry((class, &t.name)).or_default().push(t);
        }
        // One with a name that several classes have is not known.
        let mut bases: HashMap<&str, Option<Vec<&str>>> = HashMap::new();
        for f in files {
            if !matches!(f.language, Language::Python | Language::Ruby) {
                continue;
            }
            let lines: Vec<&str> = f.source.lines().collect();
            for c in classes_of(&f.rel_path, &lines) {
                let of = bases.entry(c.name);
                of.and_modify(|b| *b = None).or_insert(Some(c.of));
            }
        }
        let above = |class: &'_ str| {
            let mut all: Vec<&str> = Vec::new();
            let mut open = vec![bases.get_key_value(class)];
            while let Some(next) = open.pop().filter(|_| all.len() < 64) {
                let Some((name, Some(of))) = next else {
                    continue;
                };
                if !all.contains(name) {
                    all.push(name);
                    open.extend(of.iter().map(|b| bases.get_key_value(b)));
                }
            }
            all.into_iter().skip(1).collect::<Vec<&str>>()
        };
        let mut known: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut done: HashSet<&str> = HashSet::new();
        for (i, note) in skips.named.iter().enumerate() {
            let class = note.class.as_str();
            if class.is_empty() || note.subtest.is_some() || note.name == "setUpModule" {
                continue;
            }
            let above = known.entry(class).or_insert_with(|| above(class));
            let whole = note.name == "setUpClass";
            // The class has a test of its own by that name.
            if !whole && of_name.contains_key(&(class, &note.name)) {
                continue;
            }
            for base in above.iter() {
                let of = if whole {
                    let new = done.insert(base);
                    of_class.get(base).filter(|_| new)
                } else {
                    of_name.get(&(*base, &note.name))
                };
                for t in of.into_iter().flatten() {
                    if !skips.passed.contains(&t.name) {
                        let of = self.notes.entry((t.file.clone(), t.line));
                        of.or_insert_with(|| vec![i]);
                    }
                }
            }
        }
    }

    fn notes(&self, test: &TestCase) -> impl Iterator<Item = usize> + '_ {
        let of = self.notes.get(&(test.file.clone(), test.line));
        of.into_iter().flatten().copied()
    }

    /// Whether a class without a test of its own by that name passed it: it
    /// has the test from this one.
    fn passed_elsewhere(&self, skips: &RunSkips, test: &TestCase) -> bool {
        skips.passed.contains(&test.name) && self.names.get(&test.name) == Some(&1)
    }

    fn read_source(&mut self, files: &[ScannedFile], tests: &[TestCase]) {
        static PYTHON: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\bskipTest\(|\bSkipTest\b|\bimportorskip\b|\bskipif\b|\bskipIf\b|\bskipUnless\b|\bpytest\.skip\b|\.mark\.skip\b|\bunittest\.skip\b|^\s*skip\(|^\s*@skip",
            )
        });
        static RUBY: LazyLock<Regex> = LazyLock::new(|| {
            regex(r"(?:^|[\s;{(&|])(?:skip|pending|omit)\b(?:\s*$|\s*[\x22'(:}]|\s+\S)")
        });
        // What skips where it stands, and is no condition for a test.
        static AT_ONCE: LazyLock<Regex> = LazyLock::new(|| {
            regex(
                r"\braise\b.*\bSkipTest\b|\bskipTest\(|\bimportorskip\(|\bpytest\.skip\(|^\s*skip\(",
            )
        });
        static CALLS: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(\w+)\("));
        let mut by_file: BTreeMap<&str, Vec<&TestCase>> = BTreeMap::new();
        for t in tests {
            by_file.entry(&t.file).or_default().push(t);
        }
        let none = Vec::new();
        let read = |f: &ScannedFile| matches!(f.language, Language::Python | Language::Ruby);
        // Functions that skip who calls them: `need_db()`.
        let mut helpers: BTreeSet<&str> = BTreeSet::new();
        let mut defs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for f in files.iter().filter(|f| f.language == Language::Python) {
            let def = innermost_defs(&f.source);
            for (line, def) in f.source.lines().zip(&def) {
                let is_test = def.starts_with("test") || def.starts_with("setUp");
                if !def.is_empty() && !is_test && AT_ONCE.is_match(line) {
                    helpers.insert(def);
                }
            }
            defs.insert(&f.rel_path, def);
        }
        let mut classes: Vec<Class<'_>> = Vec::new();
        let mut open: Vec<&str> = Vec::new();
        // The tests that one count covers.
        let mut modules: BTreeMap<(&str, bool), Vec<Test>> = BTreeMap::new();
        let mut set_ups: BTreeSet<usize> = BTreeSet::new();
        // The languages that a skip outside their tests is about.
        let mut whole: HashSet<Language> = HashSet::new();
        for f in files.iter().filter(|f| read(f)) {
            let python = f.language == Language::Python;
            let skips = if python { &*PYTHON } else { &*RUBY };
            let of = by_file.get(f.rel_path.as_str()).unwrap_or(&none);
            let lines: Vec<&str> = f.source.lines().collect();
            let from = classes.len();
            classes.extend(classes_of(&f.rel_path, &lines));
            let support = !of.is_empty()
                || python
                || f.rel_path
                    .split('/')
                    .any(|p| matches!(p, "test" | "spec" | "tests"));
            if !support {
                continue;
            }
            let around = innermost(lines.len(), classes[from..].iter().map(|c| c.rows));
            let inside = innermost(lines.len(), of.iter().map(|t| (t.line, t.end_line)));
            let def = defs.get(f.rel_path.as_str());
            // Rows whose tests can all be skipped.
            let mut places: BTreeSet<(usize, usize)> = BTreeSet::new();
            for (i, line) in lines.iter().enumerate() {
                let text = line.trim_start();
                if text.starts_with('#') {
                    continue;
                }
                let mut row = i + 1;
                // One skip for a class or a module.
                let once = def.and_then(|def| {
                    let once = match def.get(i).copied()? {
                        "setUpClass" => Once::SetUpClass,
                        "setUpModule" => Once::SetUpModule,
                        "" if around[row].is_none() => Once::Module,
                        _ => return None,
                    };
                    let mut called = CALLS.captures_iter(line).map(|c| c.extract::<1>().1[0]);
                    let is = !text.starts_with("def ")
                        && (AT_ONCE.is_match(line) || called.any(|n| helpers.contains(n)));
                    is.then_some(once)
                });
                if let Some(once) = once.filter(|_| !of.is_empty()) {
                    let place = match (once, around[row]) {
                        (Once::SetUpClass, Some(c)) => {
                            set_ups.insert(from + c);
                            open.push(classes[from + c].name);
                            classes[from + c].rows
                        }
                        (once, _) => {
                            let all = || tests_in(of, (1, lines.len()));
                            modules
                                .entry((&f.rel_path, once == Once::Module))
                                .or_insert_with(all);
                            (1, lines.len())
                        }
                    };
                    places.insert(place);
                    continue;
                }
                // `from unittest import SkipTest` skips nothing.
                let import = text.starts_with("from ") || text.starts_with("import ");
                if (python && import) || !skips.is_match(line) {
                    continue;
                }
                if let Some(t) = inside[row] {
                    self.tests.insert((of[t].file.clone(), of[t].line));
                    continue;
                }
                // A decorator is about what comes after it.
                if text.starts_with('@') {
                    let next = lines[i..].iter().take(50).position(|l| {
                        ["def ", "async ", "class "]
                            .iter()
                            .any(|w| l.trim_start().starts_with(w))
                    });
                    row += next.unwrap_or(0);
                    if let Some(t) = (i + 1..=row).find_map(|r| inside[r]) {
                        self.tests.insert((of[t].file.clone(), of[t].line));
                        continue;
                    }
                }
                match around[row] {
                    Some(c) => {
                        let c = &classes[from + c];
                        places.insert(c.rows);
                        if !c.name.is_empty() {
                            open.push(c.name);
                        }
                    }
                    // For every test of the file, or of the language.
                    None if of.is_empty() => drop(whole.insert(f.language)),
                    None => drop(places.insert((1, lines.len()))),
                }
            }
            for place in places {
                self.tests.extend(tests_in(of, place));
            }
        }
        let of_whole = tests
            .iter()
            .filter(|t| language_of(t).is_some_and(|l| whole.contains(&l)));
        self.tests
            .extend(of_whole.map(|t| (t.file.clone(), t.line)));
        // Those that inherit a class which can skip.
        let mut heirs: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, c) in classes.iter().enumerate() {
            for base in &c.of {
                heirs.entry(base).or_default().push(i);
            }
        }
        let of_class = |c: &Class<'_>| tests_in(by_file.get(c.file).unwrap_or(&none), c.rows);
        let set_up: BTreeSet<&str> = set_ups.iter().map(|&c| classes[c].name).collect();
        let mut done: BTreeSet<&str> = BTreeSet::new();
        while let Some(name) = open.pop() {
            if !done.insert(name) {
                continue;
            }
            for &i in heirs.get(name).into_iter().flatten() {
                self.tests.extend(of_class(&classes[i]));
                open.push(classes[i].name);
                if set_up.contains(name) {
                    set_ups.insert(i);
                }
            }
        }
        // How few skips can be all of them.
        for language in [Language::Python, Language::Ruby] {
            let mut left: BTreeSet<Test> = BTreeSet::new();
            let mut several = false;
            for t in tests.iter().filter(|t| language_of(t) == Some(language)) {
                let key = (t.file.clone(), t.line);
                if !t.skipped && !self.tests.contains(&key) {
                    continue;
                }
                // One that can be counted more than once says nothing.
                several |= t.kind == TestKind::Parameterised
                    || t.scope.iter().any(|c| heirs.contains_key(c.as_str()));
                left.insert(key);
            }
            // `with self.subTest()` counts each.
            several |= files.iter().filter(|f| f.language == language).any(|f| {
                let of = by_file.get(f.rel_path.as_str()).unwrap_or(&none);
                language == Language::Python
                    && has_subtests(&f.source)
                    && opens_subtests(f, of, &left)
            });
            if several {
                continue;
            }
            for by_unittest in [false, true] {
                let mut left = left.clone();
                let mut n = 0;
                let mut take = |of: &[Test]| {
                    let before = left.len();
                    for t in of {
                        left.remove(t);
                    }
                    n += usize::from(left.len() < before);
                };
                let groups = modules.iter().filter(|((_, any), _)| *any || by_unittest);
                groups.for_each(|(_, of)| take(of));
                for &c in set_ups.iter().filter(|_| by_unittest) {
                    take(&of_class(&classes[c]));
                }
                self.fewest.insert((language, by_unittest), n + left.len());
            }
        }
    }
}

/// Whether a doctest of the project says that it is to be skipped.
fn skips_a_doctest(root: &Path, files: &[ScannedFile]) -> bool {
    static SKIPS: LazyLock<Regex> = LazyLock::new(|| regex(r"#\s*doctest:.*\+SKIP\b"));
    let is_text = |p: &Path| {
        let ext = p.extension().and_then(|e| e.to_str());
        matches!(ext, Some("txt" | "rst" | "md"))
    };
    let mut sources = files.iter().filter(|f| f.language == Language::Python);
    sources.any(|f| SKIPS.is_match(&f.source))
        || places::files(root, is_text)
            .iter()
            .filter_map(|f| places::read(root, f))
            .any(|text| SKIPS.is_match(&text))
}

fn language_of(t: &TestCase) -> Option<Language> {
    Language::from_path(Path::new(&t.file))
}

/// Whether one of the tests `of` a file that are in `wanted` has subtests.
fn opens_subtests(f: &ScannedFile, of: &[&TestCase], wanted: &BTreeSet<Test>) -> bool {
    let lines: Vec<&str> = f.source.lines().collect();
    let inside = innermost(lines.len(), of.iter().map(|t| (t.line, t.end_line)));
    lines.iter().zip(&inside[1..]).any(|(line, t)| {
        t.is_some_and(|t| wanted.contains(&(of[t].file.clone(), of[t].line))) && has_subtests(line)
    })
}

/// The place of the innermost of `spans` around each row, which are counted
/// from 1.
fn innermost(rows: usize, spans: impl Iterator<Item = (usize, usize)>) -> Vec<Option<usize>> {
    let mut all: Vec<(usize, usize, usize)> = spans
        .zip(0..)
        .map(|((from, to), i)| (from, to, i))
        .collect();
    // One that begins with another and is longer is around it.
    all.sort_by_key(|&(from, to, _)| (from, std::cmp::Reverse(to)));
    let mut all = all.into_iter().peekable();
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut out = vec![None; rows + 1];
    for (row, out) in out.iter_mut().enumerate().skip(1) {
        while let Some((_, to, i)) = all.next_if(|s| s.0 <= row) {
            open.push((to, i));
        }
        while open.last().is_some_and(|(to, _)| *to < row) {
            open.pop();
        }
        *out = open.last().map(|(_, i)| *i);
    }
    out
}

/// The function that each line of a Python file is in, `""` for none.
fn innermost_defs(source: &str) -> Vec<&str> {
    static DEF: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(?:async\s+)?def\s+(\w+)"));
    let mut open: Vec<(usize, &str)> = Vec::new();
    let mut out = Vec::new();
    for line in source.lines() {
        let text = line.trim_start();
        if !text.is_empty() && !text.starts_with(['#', ')']) {
            let indent = line.len() - text.len();
            while open.last().is_some_and(|(at, _)| indent <= *at) {
                open.pop();
            }
            if let Some(c) = DEF.captures(line) {
                open.push((indent, c.get(1).map_or("", |m| &line[m.range()])));
            }
        }
        out.push(open.last().map_or("", |(_, name)| name));
    }
    out
}

/// `adds two` of `test_0001_adds two`, as minitest/spec names a method.
fn numbered(name: &str) -> Option<&str> {
    let (number, rest) = name.strip_prefix("test_")?.split_once('_')?;
    (number.len() == 4 && number.chars().all(|c| c.is_ascii_digit())).then_some(rest)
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
            // `class TestA:` ends in a colon, `Pay::TestA` has some inside.
            let last = |s: &'a str| {
                let s = s.trim_end_matches(':');
                s.rsplit([':', '.']).next().unwrap_or(s).trim()
            };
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
            ("setUpModule (m) ... skipped 'x'", "|m|setUpModule||-"),
            (
                "p.test_m (unittest.loader.ModuleSkipped.p.test_m) ... skipped 'x'",
                "|p.test_m|setUpModule||-",
            ),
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
